use crate::ControlAddress;
use mesh_control::{ControlError, Request, Response, read_line};
#[cfg(unix)]
use std::io::BufReader;
use std::io::{self, BufRead, Write};
use std::path::Path;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;

/// What a control client sends to the UI thread.
#[derive(Debug)]
pub enum Incoming {
    /// Exactly one response goes back through `reply`.
    Request { client: ClientId, request: Box<Request>, reply: Sender<Response> },
    /// The client is gone and will not finish what it began.
    Left(ClientId),
}

/// Tells the connections of one run apart.
pub type ClientId = u64;

/// Starts reading requests. The receiver disconnects when standard input ends; a socket serves until
/// the program exits. `wake` runs after every request, to bring an idle window back.
pub fn serve(address: &ControlAddress, wake: impl Fn() + Clone + Send + 'static) -> io::Result<Receiver<Incoming>> {
    let (tx, rx) = channel();
    match address {
        ControlAddress::Stdio => {
            thread::Builder::new().name("control".into()).spawn(move || {
                // The end of the input is the normal way to stop.
                let _ = converse(1, io::stdin().lock(), io::stdout(), &tx, &wake);
                drop(tx);
                wake();
            })?;
        }
        ControlAddress::Unix(path) => listen(path, tx, wake)?,
    }
    Ok(rx)
}

fn converse(
    client: ClientId,
    input: impl BufRead,
    output: impl Write,
    tx: &Sender<Incoming>,
    wake: &impl Fn(),
) -> io::Result<()> {
    let r = answer_all(client, input, output, tx, wake);
    if tx.send(Incoming::Left(client)).is_ok() {
        wake();
    }
    r
}

fn answer_all(
    client: ClientId,
    mut input: impl BufRead,
    mut output: impl Write,
    tx: &Sender<Incoming>,
    wake: &impl Fn(),
) -> io::Result<()> {
    while let Some(line) = read_line(&mut input)? {
        let request = match &line {
            Ok(l) if l.trim().is_empty() => continue,
            Ok(l) => Request::parse(l),
            Err(e) => Err((serde_json::Value::Null, ControlError::new("parse", e.as_str()))),
        };
        let response = match request {
            Err((id, e)) => Response::new(id, Err(e)),
            Ok(request) => {
                let (reply, answer) = channel();
                if tx.send(Incoming::Request { client, request: Box::new(request), reply }).is_err() {
                    break;
                }
                wake();
                let Ok(r) = answer.recv() else { break };
                r
            }
        };
        serde_json::to_writer(&mut output, &response)?;
        output.write_all(b"\n")?;
        output.flush()?;
    }
    Ok(())
}

#[cfg(unix)]
fn listen(path: &Path, tx: Sender<Incoming>, wake: impl Fn() + Clone + Send + 'static) -> io::Result<()> {
    use std::os::unix::fs::{FileTypeExt, PermissionsExt};
    use std::os::unix::net::{UnixListener, UnixStream};
    if let Ok(m) = std::fs::symlink_metadata(path) {
        if !m.file_type().is_socket() || UnixStream::connect(path).is_ok() {
            return Err(io::Error::new(io::ErrorKind::AddrInUse, format!("{} is in use", path.display())));
        }
        // Left behind by a program that has ended.
        std::fs::remove_file(path)?;
    }
    let listener = UnixListener::bind(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    thread::Builder::new().name("control".into()).spawn(move || {
        for (client, stream) in (1..).zip(listener.incoming()) {
            let Ok(stream) = stream else { continue };
            let (tx, wake) = (tx.clone(), wake.clone());
            let work = move || {
                if let Ok(input) = stream.try_clone() {
                    let _ = converse(client, BufReader::new(input), stream, &tx, &wake);
                }
            };
            if thread::Builder::new().name("control client".into()).spawn(work).is_err() {
                break;
            }
        }
    })?;
    Ok(())
}

#[cfg(not(unix))]
fn listen(_: &Path, _: Sender<Incoming>, _: impl Fn() + Clone + Send + 'static) -> io::Result<()> {
    Err(io::Error::new(io::ErrorKind::Unsupported, "--control unix: needs a Unix system; use stdio"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytes_that_are_not_text_get_an_answer_and_the_conversation_goes_on() {
        let input: &[u8] = b"\xff\xfe{}\n{\"id\": 7, \"method\": \"hello\"}\r\n\n{\"id\": 8";
        let (tx, rx) = channel();
        let host = thread::spawn(move || {
            let mut left = Vec::new();
            for i in rx {
                match i {
                    Incoming::Request { client, request, reply } => {
                        assert_eq!(client, 3);
                        reply.send(Response::new(request.id, Ok("hi".into()))).unwrap();
                    }
                    Incoming::Left(c) => left.push(c),
                }
            }
            left
        });
        let mut output = Vec::new();
        converse(3, input, &mut output, &tx, &|| ()).unwrap();
        drop(tx);
        assert_eq!(host.join().unwrap(), [3], "the end is told once");
        let lines: Vec<Response> = output.split(|b| *b == b'\n').filter_map(|l| serde_json::from_slice(l).ok()).collect();
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0].error.as_ref().unwrap().code, "parse");
        assert_eq!((&lines[1].id, lines[1].error.is_none()), (&7.into(), true));
        assert_eq!(lines[2].error.as_ref().unwrap().code, "parse", "a last line without an end counts too");
    }
}
