//! What happens when the program cannot go on.
//!
//! A panic can be caught, but a program that gets no memory, runs out of stack or breaks inside a graphics
//! driver ends on the spot. So the window belongs to a second process, and the first one does nothing but wait
//! for it. When the second ends by itself, so does the first. When it does not, the first writes down why,
//! and starts it again with a message; the recovery copies are then offered as after any crash.

use std::backtrace::Backtrace;
use std::fmt::Write as _;
use std::fs::{File, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, ExitStatus};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Set for the process with the window. Its value is what to tell the person, or empty.
const CHILD: &str = "I7MESH_WATCHED";
/// Makes the program fail in some way, to see what comes of it: see [`fail_on_purpose`].
const FAIL: &str = "I7MESH_TEST_FAIL";

/// Exit codes of the process with the window.
pub const STARTUP_FAILED: u8 = 3;
pub const PANICKED: u8 = 70;
pub const DEVICE_LOST: u8 = 71;

/// A program that lasted no longer than this is not started again: it would only fail in the same way.
const TOO_SOON: Duration = Duration::from_secs(20);

static LOG: OnceLock<PathBuf> = OnceLock::new();
static DOING: Mutex<String> = Mutex::new(String::new());

/// What the person is to be told at the start, if this is the process with the window.
pub fn message() -> Option<String> {
    std::env::var(CHILD).ok()
}

/// Keeps a program that this one starts from being watched twice, or from not being watched.
pub fn hand_on(next: &mut Command) {
    // On Unix the new program takes the place of this process, and whoever watches this one goes on.
    if cfg!(unix) && message().is_some() {
        next.env(CHILD, "")
    } else {
        next.env_remove(CHILD)
    };
}

/// Where failures are written down.
pub fn open_log(profile: Option<&Path>) {
    let dir = if cfg!(windows) { Some(std::env::temp_dir()) } else { profile.and_then(Path::parent).map(Path::to_owned) };
    let Some(path) = dir.map(|d| d.join("i7mesh-error.log")) else { return };
    if message().is_none() && std::fs::metadata(&path).is_ok_and(|m| m.len() > 1 << 20) {
        let _ = std::fs::remove_file(&path);
    }
    let _ = LOG.set(path);
}

fn log_file() -> Option<File> {
    OpenOptions::new().append(true).create(true).open(LOG.get()?).ok()
}

/// Writes to standard error and to the log.
pub fn log(text: &str) {
    let text = format!("{} i7mesh {}: {text}\n", now(), mesh_control::version());
    let _ = std::io::stderr().write_all(text.as_bytes());
    // There the first process has put the log in the place of standard error.
    if !(cfg!(windows) && message().is_some())
        && let Some(mut f) = log_file()
    {
        let _ = f.write_all(text.as_bytes());
    }
}

/// Remembers what the program is at, for the log.
pub fn doing(text: String) {
    *DOING.lock().unwrap_or_else(PoisonError::into_inner) = text;
}

fn state() -> String {
    // Whoever holds it may be the one that fails.
    let mut s = DOING.try_lock().map(|d| d.clone()).unwrap_or_default();
    if let Some(m) = mesh_core::memory::Memory::now() {
        let text = mesh_core::memory::text;
        let _ = write!(s, "; {} of {} memory free", text(m.free), text(m.total));
    }
    s
}

/// Logs a failure with what the program was at.
pub fn log_failure(text: &str) {
    log(&format!("{text}\n  {}", state()));
}

pub fn log_panics() {
    std::panic::set_hook(Box::new(|p| {
        // A released program does not know the names of its functions.
        let trace = Some(Backtrace::force_capture().to_string()).filter(|t| t.contains("mesh_app"));
        log(&format!("{p}\n  {}\n{}", state(), trace.unwrap_or_default()));
    }));
}

/// `2026-12-31 23:59:58Z`
fn now() -> String {
    let s = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let (days, s) = (s / 86400, s % 86400);
    // Counted from a March 1st, so that a leap day comes last. An era is 400 years.
    let z = days + 719_468;
    let (era, day) = (z / 146_097, z % 146_097);
    let year = (day - day / 1460 + day / 36524 - day / 146_096) / 365;
    let of_year = day - (365 * year + year / 4 - year / 100);
    let m = (5 * of_year + 2) / 153;
    let month = if m < 10 { m + 3 } else { m - 9 };
    let year = year + era * 400 + u64::from(month <= 2);
    let day = of_year - (153 * m + 2) / 5 + 1;
    format!("{year}-{month:02}-{day:02} {:02}:{:02}:{:02}Z", s / 3600, s / 60 % 60, s % 60)
}

/// How the process with the window has ended.
#[derive(Debug, PartialEq, Eq)]
enum Ending {
    /// By itself, or because somebody ended it.
    Meant(u8),
    /// It could not start, and has written down why.
    Startup,
    DeviceLost,
    /// Why, in words.
    Crash(String),
}

fn judge(status: ExitStatus) -> Ending {
    #[cfg(unix)]
    if let Some(signal) = std::os::unix::process::ExitStatusExt::signal(&status) {
        return match signal {
            // Hangup, interrupt, terminate.
            1 | 2 | 15 => Ending::Meant(128 + signal as u8),
            6 => Ending::Crash("it could not go on, most likely because no memory was left (signal 6)".into()),
            9 => Ending::Crash("it was ended by force, as the system does when memory runs out (signal 9)".into()),
            n => Ending::Crash(format!("signal {n}")),
        };
    }
    judge_code(status.code().unwrap_or(0))
}

fn judge_code(code: i32) -> Ending {
    // Windows gives the reason as a code with the two highest bits set.
    let reason = match code.cast_unsigned() {
        0xC000_013A | 0x4001_0004 => return Ending::Meant(1),
        0xC000_0005 => "it used memory that is not its own, which is most often the graphics driver",
        0xC000_0017 | 0xC000_012D => "there was no memory left",
        0xC000_00FD => "it ran out of stack",
        0xC000_0409 => "it could not go on, most likely because no memory was left",
        c if c >> 30 == 3 => "Windows ended it",
        _ => {
            return match u8::try_from(code) {
                Ok(STARTUP_FAILED) => Ending::Startup,
                Ok(DEVICE_LOST) => Ending::DeviceLost,
                Ok(PANICKED) => Ending::Crash("an error in the program".into()),
                Ok(c) => Ending::Meant(c),
                Err(_) => Ending::Crash(format!("code {code}")),
            };
        }
    };
    Ending::Crash(format!("{reason} (code {:X})", code.cast_unsigned()))
}

/// Runs the program with these arguments in a process of its own, and again if it crashes. `None` when that is
/// not possible, or when this is that process: then the caller goes on itself.
pub fn watch(args: &[String]) -> Option<ExitCode> {
    if message().is_some() {
        return None;
    }
    // An update puts the new program in the same place.
    let program = std::env::current_exe().ok()?;
    let (mut tell, mut losses, mut first) = (String::new(), 0, true);
    loop {
        let mut c = Command::new(&program);
        c.args(args).env(CHILD, &tell);
        if !first {
            c.env_remove(FAIL);
        }
        if losses > 1 {
            // The last one counts.
            c.args(["--adapter", "software"]);
        }
        if cfg!(windows)
            && let Some(f) = log_file()
        {
            // The last words of a program that gets no memory go there.
            c.stderr(f);
        }
        let start = Instant::now();
        let mut child = match c.spawn() {
            Ok(child) => child,
            Err(_) if first => return None,
            Err(e) => {
                log(&format!("it did not start again: {e}"));
                return Some(ExitCode::FAILURE);
            }
        };
        first = false;
        let ended = child.wait();
        let mut again = start.elapsed() > TOO_SOON;
        let why = match ended.map(judge) {
            Err(_) => return Some(ExitCode::FAILURE),
            Ok(Ending::Meant(code)) => return Some(ExitCode::from(code)),
            Ok(Ending::Startup) => {
                alert("i7mesh could not start.");
                return Some(ExitCode::FAILURE);
            }
            Ok(Ending::DeviceLost) => {
                losses += 1;
                // Once more as it was, and then without the device.
                again |= losses <= 2;
                let device = "The graphics device stopped working, so i7mesh had to start again.";
                let slow = " It draws without the graphics device now, which is slower but always works.";
                format!("{device}{}", if losses > 1 { slow } else { "" })
            }
            Ok(Ending::Crash(why)) => {
                log(&format!("the program ended unexpectedly: {why}"));
                format!("i7mesh ended unexpectedly and was started again. The reason: {why}.")
            }
        };
        if !again {
            alert(&format!(
                "{}\nThat was right after the start, so it was not started again.",
                why.replace(" and was started again", "")
            ));
            return Some(ExitCode::FAILURE);
        }
        tell = match LOG.get() {
            Some(l) => format!("{why}\n\nUnsaved work is offered next, if there was any. Details are in {}", l.display()),
            None => format!("{why}\n\nUnsaved work is offered next, if there was any."),
        };
    }
}

/// Tells the person without a window of the program.
fn alert(text: &str) {
    log(text);
    #[cfg(windows)]
    {
        let log = LOG.get().map_or(String::new(), |l| format!("\n\nDetails are in {}", l.display()));
        let next = "\nUnsaved work, if there was any, is offered at the next start.";
        rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Error)
            .set_title("i7mesh")
            .set_description(format!("{text}{next}{log}"))
            .show();
    }
}

/// Calls `gone` when the process that watches this one has ended. Then nobody waits for this one any more.
pub fn when_alone(gone: impl FnOnce() + Send + 'static) {
    #[cfg(unix)]
    if message().is_some() {
        let first = std::os::unix::process::parent_id();
        std::thread::spawn(move || {
            while std::os::unix::process::parent_id() == first {
                std::thread::sleep(Duration::from_millis(500));
            }
            gone();
        });
    }
    // On Windows a process goes on without the one that started it, and nothing is lost.
    #[cfg(not(unix))]
    drop(gone);
}

/// How to fail, and after how many seconds: `I7MESH_TEST_FAIL=panic:5`.
pub fn fail_on_purpose() -> Option<(String, Duration)> {
    let text = std::env::var(FAIL).ok()?;
    let (how, seconds) = text.split_once(':')?;
    Some((how.to_owned(), Duration::from_secs(seconds.parse().ok()?)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_crash_is_told_from_an_end() {
        assert_eq!(judge_code(0), Ending::Meant(0));
        assert_eq!(judge_code(1), Ending::Meant(1), "the task manager");
        assert_eq!(judge_code(3), Ending::Startup);
        assert_eq!(judge_code(71), Ending::DeviceLost);
        for code in [0xC000_0005_u32, 0xC000_0409, 0xC000_00FD, 0xC000_0374] {
            assert!(matches!(judge_code(code.cast_signed()), Ending::Crash(_)));
        }
        assert_eq!(judge_code(0xC000_013A_u32.cast_signed()), Ending::Meant(1));
    }

    #[test]
    fn the_time_is_readable() {
        let t = now();
        assert!(t.len() == 20 && t.as_str() > "2026" && t.as_str() < "2200", "{t}");
    }
}
