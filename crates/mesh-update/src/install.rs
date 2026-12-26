//! Puts new programs in the place of the old ones, so that at every moment there is one that runs.
//!
//! The new files are complete and on the disk, in a hidden folder beside the old ones, before anything
//! is replaced; from there each only has to be renamed. `i7mesh-mcp` goes first and `i7mesh` last: an
//! update that is cut off between them leaves the old i7mesh, which offers the update again.
//!
//! Windows does not let a running program be replaced, but it can be renamed. There the old one steps
//! aside as `i7mesh.old-0.1.56.exe`, which still runs, and puts itself back if its place is empty at its
//! next start. It cannot be deleted before it ends, so a later start does that.

use crate::{Platform, UpdateError, Version};
use std::fs::{self, File, TryLockError};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime};
use tempfile::TempDir;

const STAGING: &str = ".i7mesh-update-";
const LOCK: &str = "lock";
const OLD: &str = ".old-";

/// How a file takes the place of one that may be running.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Way {
    /// In one step. What runs keeps the old file.
    Replace,
    /// The old one is renamed first.
    StepAside,
}

impl Way {
    pub const fn of(platform: Platform) -> Self {
        if platform.exe.is_empty() { Way::Replace } else { Way::StepAside }
    }
}

/// The folder for new files while they are made. It goes with the value.
pub(crate) struct Staging {
    /// Held as long as the folder is used, so that nobody takes it for a leftover. Closed first, since
    /// Windows does not remove a folder with an open file.
    _lock: File,
    dir: TempDir,
}

impl Staging {
    pub fn new(beside: &Path) -> Result<Self, UpdateError> {
        if leftovers(beside).iter().any(|d| in_use(d)) {
            return Err(UpdateError::Taken);
        }
        let denied = |e: io::Error| match e.kind() {
            ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem => UpdateError::NotWritable(beside.display().to_string()),
            _ => UpdateError::Io(format!("{}: {e}", beside.display())),
        };
        let dir = tempfile::Builder::new().prefix(STAGING).tempdir_in(beside).map_err(denied)?;
        let lock = File::create_new(dir.path().join(LOCK)).map_err(denied)?;
        lock.try_lock().map_err(|e| UpdateError::Io(e.to_string()))?;
        // Of two that begin at the same moment, each sees the other here at the latest.
        if leftovers(beside).iter().any(|d| d != dir.path() && in_use(d)) {
            return Err(UpdateError::Taken);
        }
        Ok(Staging { _lock: lock, dir })
    }
    pub fn path(&self) -> &Path {
        self.dir.path()
    }
}

/// Staging folders, of a program that runs or of one that was cut off.
fn leftovers(dir: &Path) -> Vec<PathBuf> {
    let named = |e: &fs::DirEntry| e.file_name().to_str().is_some_and(|n| n.starts_with(STAGING));
    fs::read_dir(dir).into_iter().flatten().flatten().filter(named).map(|e| e.path()).collect()
}

fn in_use(staging: &Path) -> bool {
    match File::open(staging.join(LOCK)) {
        Ok(f) => matches!(f.try_lock_shared(), Err(TryLockError::WouldBlock)),
        // Made this moment, and about to get its lock. One that could not be removed whole, because Windows
        // had a file in it open, is not empty.
        Err(_) => {
            let made = fs::metadata(staging).and_then(|m| m.modified()).ok();
            let new = made.and_then(|t| SystemTime::now().duration_since(t).ok()).is_some_and(|d| d < Duration::from_secs(60));
            new && fs::read_dir(staging).is_ok_and(|mut d| d.next().is_none())
        }
    }
}

/// Another program, such as a virus scanner, may hold a new file for a moment.
fn rename(from: &Path, to: &Path) -> io::Result<()> {
    let mut tries = 0;
    loop {
        match fs::rename(from, to) {
            Err(e) if cfg!(windows) && e.kind() == ErrorKind::PermissionDenied && tries < 15 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(200));
            }
            r => return r,
        }
    }
}

/// `i7mesh.exe` as `i7mesh.old-0.1.56.exe`, under a name that is free.
fn aside(target: &Path, version: &str) -> PathBuf {
    let stem = target.file_stem().unwrap_or_default().to_string_lossy();
    let extension = target.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    let name = |n: u32| match n {
        0 => format!("{stem}{OLD}{version}{extension}"),
        n => format!("{stem}{OLD}{version}-{n}{extension}"),
    };
    (0..).map(|n| target.with_file_name(name(n))).find(|p| fs::symlink_metadata(p).is_err()).unwrap_or_default()
}

/// The place of a program that stepped aside, or `program` itself.
pub(crate) fn home(program: &Path) -> PathBuf {
    let name = program.file_name().unwrap_or_default().to_string_lossy();
    let Some((stem, rest)) = name.split_once(OLD) else { return program.to_owned() };
    let (version, exe) = rest.strip_suffix(".exe").map_or((rest, ""), |v| (v, ".exe"));
    // Exactly the names that `aside` gives; anything else belongs to the person.
    let (version, n) = version.split_once('-').unwrap_or((version, "1"));
    if Version::parse(version).is_none() || n.parse::<u32>().is_err() {
        return program.to_owned();
    }
    program.with_file_name(format!("{stem}{exe}"))
}

/// One file to put in place.
#[derive(Debug)]
pub(crate) struct Swap {
    pub new: PathBuf,
    pub target: PathBuf,
}

/// Puts all files in place, or none. `watch` is called before every step that changes something; when it
/// fails everything stops right there, as if the program had been killed. For tests.
pub(crate) fn swap(all: &[Swap], way: Way, old: &str, watch: &mut dyn FnMut() -> bool) -> Result<(), UpdateError> {
    let killed = || UpdateError::Io("killed".into());
    // Target and the old file.
    let mut done: Vec<(&Swap, Option<PathBuf>)> = Vec::new();
    for s in all {
        let had = s.target.is_file();
        let kept = had.then(|| aside(&s.target, old));
        if cfg!(unix)
            && had
            && let Ok(m) = fs::metadata(&s.target)
        {
            // Whoever could run the old one can run the new one.
            let _ = fs::set_permissions(&s.new, m.permissions());
        }
        let mut one = || -> io::Result<bool> {
            if let Some(kept) = &kept {
                if !watch() {
                    return Ok(false);
                }
                match way {
                    Way::Replace => fs::hard_link(&s.target, kept).or_else(|_| fs::copy(&s.target, kept).map(drop))?,
                    Way::StepAside => rename(&s.target, kept)?,
                }
            }
            if !watch() {
                return Ok(false);
            }
            rename(&s.new, &s.target).map(|()| true).inspect_err(|_| {
                // `Replace` has not touched the target yet.
                if let Some(kept) = &kept {
                    let _ = if way == Way::Replace { fs::remove_file(kept) } else { rename(kept, &s.target) };
                }
            })
        };
        match one() {
            Ok(true) => done.push((s, kept)),
            Ok(false) => return Err(killed()),
            Err(e) => {
                for (s, kept) in done.iter().rev() {
                    match kept {
                        Some(kept) => drop(rename(kept, &s.target)),
                        None => drop(fs::remove_file(&s.target)),
                    }
                }
                return Err(UpdateError::Io(format!("{}: {e}. The old version is still in place", s.target.display())));
            }
        }
    }
    if cfg!(unix)
        && let Some(dir) = all.first().and_then(|s| s.target.parent())
    {
        let _ = File::open(dir).and_then(|d| d.sync_all());
    }
    for kept in done.iter().filter_map(|(_, k)| k.as_ref()) {
        if !watch() {
            return Err(killed());
        }
        // One that runs stays on Windows until `clean_up`.
        let _ = fs::remove_file(kept);
    }
    Ok(())
}

/// At the start of the program: finishes or takes back what an update could not, and removes what it
/// left behind. `program` is this program, both when it is in its place and when it stepped aside.
pub fn clean_up(program: &Path) {
    let main = home(program);
    let Some(dir) = main.parent() else { return };
    let staging = leftovers(dir);
    if staging.iter().any(|d| in_use(d)) {
        return;
    }
    staging.iter().for_each(|d| drop(fs::remove_dir_all(d)));
    let entries = || fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path());
    if !entries().any(|p| home(&p) != p) {
        return;
    }
    // Nobody may begin an update meanwhile.
    let Ok(_alone) = Staging::new(dir) else { return };
    let suffix = if main.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")) { ".exe" } else { "" };
    for target in [main.clone(), dir.join(format!("i7mesh-mcp{suffix}"))] {
        let mut old: Vec<PathBuf> = entries().collect();
        old.retain(|p| *p != target && p.is_file() && home(p) == target);
        old.sort_by_key(|p| fs::metadata(p).and_then(|m| m.modified()).ok());
        if !target.exists()
            && let Some(newest) = old.pop()
        {
            let _ = rename(&newest, &target);
        }
        old.iter().for_each(|p| drop(fs::remove_file(p)));
    }
}

/// Runs a program with `--version` and returns its answer. One that crashes at the start, or belongs to
/// another system, is found out here and not after it has replaced one that works.
pub fn ask_version(program: &Path) -> Result<String, String> {
    let mut command = Command::new(program);
    command.arg("--version").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let until = Instant::now() + Duration::from_secs(30);
    let mut child = loop {
        match command.spawn() {
            // Another thread is just starting a program and still has the file open for writing.
            Err(e) if e.kind() == ErrorKind::ExecutableFileBusy && Instant::now() < until => {
                std::thread::sleep(Duration::from_millis(20));
            }
            r => break r.map_err(|e| e.to_string())?,
        }
    };
    let status = loop {
        match child.try_wait().map_err(|e| e.to_string())? {
            Some(s) => break s,
            None if Instant::now() > until => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("it does not answer".into());
            }
            None => std::thread::sleep(Duration::from_millis(20)),
        }
    };
    if !status.success() {
        return Err(format!("it ended with {status}"));
    }
    let text = child.stdout.take().map(io::read_to_string).transpose().map_err(|e| e.to_string())?;
    Ok(text.unwrap_or_default().trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder() -> TempDir {
        let d = tempfile::tempdir().unwrap();
        fs::create_dir(d.path().join("new")).unwrap();
        for (n, t) in [("i7mesh.exe", "old"), ("i7mesh-mcp.exe", "old"), ("new/i7mesh.exe", "new"), ("new/i7mesh-mcp.exe", "new")]
        {
            fs::write(d.path().join(n), t).unwrap();
        }
        d
    }
    fn swaps(d: &Path) -> [Swap; 2] {
        ["i7mesh-mcp.exe", "i7mesh.exe"].map(|n| Swap { new: d.join("new").join(n), target: d.join(n) })
    }
    fn read(d: &Path) -> [String; 2] {
        ["i7mesh.exe", "i7mesh-mcp.exe"].map(|n| fs::read_to_string(d.join(n)).unwrap_or_default())
    }
    fn files(d: &Path) -> usize {
        fs::read_dir(d).unwrap().filter(|e| e.as_ref().unwrap().path().is_file()).count()
    }

    #[test]
    fn a_swap_that_is_cut_off_anywhere_leaves_programs_that_run() {
        for way in [Way::Replace, Way::StepAside] {
            for steps in 0..=6 {
                let d = folder();
                let mut left = steps;
                let r = swap(&swaps(d.path()), way, "0.1.5", &mut || {
                    left -= 1;
                    left >= 0
                });
                assert_eq!(r.is_ok(), steps == 6, "{way:?} {steps}");
                if way == Way::Replace {
                    assert!(read(d.path()).iter().all(|t| !t.is_empty()), "{steps}: never a gap");
                }
                // The person starts what there is: the program, or the one that stepped aside.
                let main = d.path().join("i7mesh.exe");
                let aside = d.path().join("i7mesh.old-0.1.5.exe");
                let start = if main.exists() { &main } else { &aside };
                assert!(!fs::read_to_string(start).unwrap().is_empty());
                clean_up(start);
                let [main, mcp] = read(d.path());
                assert!(!main.is_empty() && !mcp.is_empty(), "{way:?} {steps}: {main:?} {mcp:?}");
                assert!(main == "old" || mcp == "new", "{way:?} {steps}: a new i7mesh would not offer the update again");
                assert_eq!(files(d.path()), 2, "{way:?} {steps}: nothing is left behind");
            }
        }
    }

    #[test]
    fn a_failure_takes_back_what_was_done() {
        for way in [Way::Replace, Way::StepAside] {
            let d = folder();
            fs::remove_file(d.path().join("new/i7mesh.exe")).unwrap();
            let e = swap(&swaps(d.path()), way, "0.1.5", &mut || true).unwrap_err();
            assert!(e.to_string().contains("still in place"), "{e}");
            assert_eq!((read(d.path()), files(d.path())), (["old".to_owned(), "old".to_owned()], 2), "{way:?}");
            // A program that was not there before is not left there either.
            let d = folder();
            fs::remove_file(d.path().join("new/i7mesh.exe")).unwrap();
            fs::remove_file(d.path().join("i7mesh-mcp.exe")).unwrap();
            swap(&swaps(d.path()), way, "0.1.5", &mut || true).unwrap_err();
            assert_eq!((read(d.path()), files(d.path())), (["old".to_owned(), String::new()], 1), "{way:?}");
        }
    }

    #[test]
    fn names_of_programs_that_stepped_aside() {
        for (name, old) in [("i7mesh.exe", "i7mesh.old-0.1.56.exe"), ("i7mesh", "i7mesh.old-0.1.56")] {
            let d = tempfile::tempdir().unwrap();
            let target = d.path().join(name);
            assert_eq!(aside(&target, "0.1.56"), d.path().join(old));
            fs::write(d.path().join(old), "in use").unwrap();
            let second = aside(&target, "0.1.56");
            assert_ne!(second, d.path().join(old));
            assert_eq!([&target, &second, &d.path().join(old)].map(|p| home(p)), [(); 3].map(|()| target.clone()));
        }
        for own in ["i7mesh.old-backup.exe", "i7mesh.old-0.1.exe", "i7mesh.old-0.1.5-mine", "older"] {
            assert_eq!(home(Path::new(own)), Path::new(own));
        }
    }

    #[test]
    fn a_folder_in_use_is_left_alone_and_a_leftover_goes() {
        let d = folder();
        let s = Staging::new(d.path()).unwrap();
        fs::write(d.path().join("i7mesh.old-0.1.4.exe"), "older").unwrap();
        assert_eq!(Staging::new(d.path()).err(), Some(UpdateError::Taken));
        clean_up(&d.path().join("i7mesh.exe"));
        assert!(s.path().exists() && files(d.path()) == 3, "nobody interferes with an update");
        let path = s.dir.keep();
        // The program was killed: the lock is gone, the folder is not.
        drop(s._lock);
        // A program that another test starts at this moment shares the lock until it runs.
        for _ in 0..100 {
            clean_up(&d.path().join("i7mesh.exe"));
            if !path.exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!path.exists());
        assert_eq!(files(d.path()), 2);
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_of_somebody_else_is_told_as_such() {
        use std::os::unix::fs::PermissionsExt;
        let d = folder();
        fs::set_permissions(d.path(), fs::Permissions::from_mode(0o555)).unwrap();
        let r = Staging::new(d.path()).err();
        fs::set_permissions(d.path(), fs::Permissions::from_mode(0o755)).unwrap();
        // Root may write anywhere.
        assert!(matches!(r, Some(UpdateError::NotWritable(_)) | None), "{r:?}");
    }

    #[cfg(unix)]
    #[test]
    fn programs_that_do_not_run_are_found_out() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let ask = |text: &str| {
            let p = d.path().join("p");
            fs::write(&p, text).unwrap();
            fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
            ask_version(&p)
        };
        assert_eq!(ask("#!/bin/sh\necho i7mesh 0.1.7\n").as_deref(), Ok("i7mesh 0.1.7"));
        assert!(ask("#!/bin/sh\nkill -SEGV $$\n").unwrap_err().contains("ended with"));
        assert!(ask("MZ not for this system").is_err());
    }
}
