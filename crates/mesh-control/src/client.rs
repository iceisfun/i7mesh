use crate::{ControlError, Method, Request, Response};
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ClientError {
    #[error(transparent)]
    Remote(#[from] ControlError),
    #[error("connection: {0}")]
    Io(#[from] std::io::Error),
    #[error("i7mesh closed the connection")]
    Closed,
    /// The connection is closed as well: a late answer could be taken for that of the next request.
    #[error("i7mesh did not answer within {} s", .0.as_secs_f32())]
    Timeout(Duration),
    #[error("unexpected answer: {0}")]
    Protocol(String),
}

/// The end of what a child wrote to its log.
type Log = Arc<Mutex<VecDeque<String>>>;
const LOG_LINES: usize = 40;

/// A blocking connection. Requests are answered in order, one at a time.
pub struct Client {
    lines: Receiver<std::io::Result<String>>,
    writer: Option<Box<dyn Write + Send>>,
    child: Option<Child>,
    /// The log of the child, and a channel that closes when the log does.
    log: Option<(Log, Receiver<()>)>,
    #[cfg(unix)]
    socket: Option<std::os::unix::net::UnixStream>,
    timeout: Option<Duration>,
    next: u64,
}

impl Client {
    pub fn new(reader: impl Read + Send + 'static, writer: impl Write + Send + 'static) -> Self {
        let (tx, lines) = channel();
        // Reading happens on a thread of its own, because a pipe has no timeout. It ends with the
        // connection.
        std::thread::spawn(move || {
            for line in BufReader::new(reader).lines() {
                let failed = line.is_err();
                if tx.send(line).is_err() || failed {
                    break;
                }
            }
        });
        Client {
            lines,
            writer: Some(Box::new(writer)),
            child: None,
            log: None,
            #[cfg(unix)]
            socket: None,
            timeout: None,
            next: 1,
        }
    }

    /// Starts a private headless i7mesh and talks to it over its standard streams. It ends with this
    /// client. Its log goes to the standard error of this process.
    pub fn spawn(program: &Path, args: &[String]) -> Result<Self, ClientError> {
        let mut child = Command::new(program)
            .args(["--headless", "--control", "stdio"])
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let (Some(input), Some(output), Some(errors)) = (child.stdin.take(), child.stdout.take(), child.stderr.take()) else {
            return Err(ClientError::Closed);
        };
        let (log, (open, closed)) = (Log::default(), channel());
        let copy = log.clone();
        std::thread::spawn(move || {
            pass_on(errors, std::io::stderr(), &copy);
            drop(open);
        });
        let mut client = Self::new(output, input);
        client.child = Some(child);
        client.log = Some((log, closed));
        Ok(client)
    }

    /// Why a child started by [`Client::spawn`] ended: its own error message, or else the end of its
    /// log. Closes the connection.
    pub fn last_words(&mut self) -> Option<String> {
        self.writer = None;
        let (log, closed) = self.log.as_ref()?;
        // The log ends with the program.
        let _ = closed.recv_timeout(Duration::from_secs(2));
        explanation(&log.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// Joins a running i7mesh that was started with `--control unix:<path>`.
    #[cfg(unix)]
    pub fn connect(path: &Path) -> Result<Self, ClientError> {
        let stream = std::os::unix::net::UnixStream::connect(path)?;
        let mut client = Self::new(stream.try_clone()?, stream.try_clone()?);
        client.socket = Some(stream);
        Ok(client)
    }

    /// How long to wait for each answer; forever at first.
    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }

    pub fn call(&mut self, method: Method) -> Result<Value, ClientError> {
        let id = Value::from(self.next);
        self.next += 1;
        let line =
            serde_json::to_string(&Request { id: id.clone(), method }).map_err(|e| ClientError::Protocol(e.to_string()))?;
        let writer = self.writer.as_mut().ok_or(ClientError::Closed)?;
        writeln!(writer, "{line}")?;
        writer.flush()?;
        let answer = match self.timeout {
            None => self.lines.recv().map_err(|_| ClientError::Closed)?,
            Some(t) => match self.lines.recv_timeout(t) {
                Ok(l) => l,
                Err(RecvTimeoutError::Disconnected) => return Err(ClientError::Closed),
                Err(RecvTimeoutError::Timeout) => {
                    self.writer = None;
                    return Err(ClientError::Timeout(t));
                }
            },
        }?;
        let r: Response =
            serde_json::from_str(&answer).map_err(|e| ClientError::Protocol(format!("{e} in {}", answer.trim())))?;
        if r.id != id {
            return Err(ClientError::Protocol(format!("answer {} for request {id}", r.id)));
        }
        Ok(r.into_result()?)
    }

    pub fn get<T: DeserializeOwned>(&mut self, method: Method) -> Result<T, ClientError> {
        serde_json::from_value(self.call(method)?).map_err(|e| ClientError::Protocol(e.to_string()))
    }
}

/// Copies the log of a child to another place, and keeps the end of it.
fn pass_on(errors: impl Read, mut to: impl Write, log: &Log) {
    let mut errors = BufReader::new(errors);
    let mut line = Vec::new();
    while matches!(errors.read_until(b'\n', &mut line), Ok(n) if n > 0) {
        let text = String::from_utf8_lossy(&line).trim_end().to_owned();
        line.clear();
        // Our own log may be closed.
        let _ = writeln!(to, "{text}");
        if !text.is_empty() {
            let mut log = log.lock().unwrap_or_else(PoisonError::into_inner);
            log.push_back(text);
            if log.len() > LOG_LINES {
                log.pop_front();
            }
        }
    }
}

fn explanation(log: &VecDeque<String>) -> Option<String> {
    let own = log.iter().rev().find_map(|l| l.strip_prefix("i7mesh: ")).map(|l| l.trim().to_owned());
    let tail = || log.iter().skip(log.len().saturating_sub(3)).map(String::as_str).collect::<Vec<_>>().join(" ");
    own.or_else(|| Some(tail()).filter(|t| !t.is_empty()))
}

impl Drop for Client {
    fn drop(&mut self) {
        // Closing its input ends a child started by `spawn`.
        self.writer = None;
        #[cfg(unix)]
        if let Some(s) = &self.socket {
            // The reading thread holds the socket too.
            let _ = s.shutdown(std::net::Shutdown::Both);
        }
        if let Some(mut child) = self.child.take() {
            for _ in 0..100 {
                if matches!(child.try_wait(), Ok(Some(_)) | Err(_)) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::Empty;
    use std::os::unix::net::UnixStream;

    #[test]
    fn a_silent_program_times_out_and_is_not_asked_again() {
        let (near, _far) = UnixStream::pair().unwrap();
        let mut c = Client::new(near.try_clone().unwrap(), near).with_timeout(Duration::from_millis(30));
        assert!(matches!(c.call(Method::Hello(Empty {})), Err(ClientError::Timeout(_))));
        assert!(matches!(c.call(Method::Hello(Empty {})), Err(ClientError::Closed)));
    }

    #[test]
    fn the_last_words_are_the_message_of_the_program() {
        let of = |text: &str| {
            let log = Log::default();
            pass_on(text.as_bytes(), std::io::sink(), &log);
            explanation(&log.lock().unwrap())
        };
        let refused = "driver: warning\ni7mesh: settings are ignored\ni7mesh: a.i7mesh: no such file\nusage: i7mesh\n\n";
        assert_eq!(of(refused).unwrap(), "a.i7mesh: no such file");
        assert_eq!(of("one\n\ntwo\npanicked at\nhere").unwrap(), "two panicked at here");
        assert_eq!(of(&format!("{}i7mesh: last\n", "x\n".repeat(1000))).unwrap(), "last");
        assert_eq!(of(" \n"), None);
    }

    #[test]
    fn an_answer_for_another_request_is_refused() {
        let (near, mut far) = UnixStream::pair().unwrap();
        far.write_all(b"{\"id\": 99, \"result\": {}}\n").unwrap();
        let mut c = Client::new(near.try_clone().unwrap(), near);
        assert!(matches!(c.call(Method::Hello(Empty {})), Err(ClientError::Protocol(_))));
        drop(far);
        assert!(matches!(c.call(Method::Hello(Empty {})), Err(ClientError::Closed | ClientError::Io(_))));
    }
}
