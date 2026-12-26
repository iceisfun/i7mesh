//! Copies of unsaved work, for after a crash.
//!
//! While a scene has changes, a copy of it is written every few minutes to a folder beside the
//! settings. The file of the person is never touched. Saving, or closing the program properly,
//! removes the copy, so what is found at a start is from a program that did not end by itself.
//!
//! Each running program has an id with three files: `<id>.lock`, locked while it runs; `<id>.i7mesh`,
//! the copy; `<id>.json`, what it is a copy of. The last one is written last and makes the copy count.

use crate::Shell;
use crate::commands::{Stamp, io, stamp};
use crate::dialogs::Dialog;
use egui::Context;
use mesh_scene::{CommandError, CommandOutcome, Document};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::fs::{File, TryLockError};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Default)]
pub(crate) struct Recovery {
    /// `None` keeps no copies.
    own: Option<Own>,
    found: Vec<Found>,
}

struct Own {
    dir: PathBuf,
    id: String,
    /// Held for as long as the program runs.
    _lock: File,
    /// The content of the last copy, if there is one.
    copied: Option<Document>,
    /// When the changes that are not in a copy began, by the clock of the interface.
    since: Option<f64>,
    writing: Option<Receiver<Result<(), String>>>,
    /// The last attempt failed; it is said once.
    failed: bool,
    /// Recovered copies that go as soon as there is a copy or a file with their content.
    retire: Vec<PathBuf>,
}

/// What a copy is a copy of.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct About {
    file: Option<PathBuf>,
    /// The state of the file at that time: seconds, nanoseconds, bytes.
    stamp: Option<(u64, u32, u64)>,
    /// Seconds since 1970.
    time: u64,
    objects: usize,
}

/// A copy that a program left behind.
#[derive(Clone, Debug)]
pub(crate) struct Found {
    pub id: String,
    dir: PathBuf,
    about: About,
}

impl Found {
    fn path(&self) -> PathBuf {
        self.dir.join(format!("{}.i7mesh", self.id))
    }
    pub fn title(&self) -> String {
        let name = self.about.file.as_ref().and_then(|f| f.file_name());
        let name = name.map_or("Untitled".into(), |n| n.to_string_lossy());
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let minutes = now.saturating_sub(self.about.time) / 60;
        let ago = match minutes {
            0..=1 => "just now".to_owned(),
            2..=119 => format!("{minutes} minutes ago"),
            120..=2879 => format!("{} hours ago", minutes / 60),
            _ => format!("{} days ago", minutes / 1440),
        };
        let objects = self.about.objects;
        format!("{name}, {objects} {}, {ago}", if objects == 1 { "object" } else { "objects" })
    }
    pub fn about(&self) -> String {
        self.about.file.as_ref().map_or_else(|| "Never saved to a file".to_owned(), |f| f.display().to_string())
    }
}

fn to_parts((time, bytes): Stamp) -> Option<(u64, u32, u64)> {
    let t = time.duration_since(UNIX_EPOCH).ok()?;
    Some((t.as_secs(), t.subsec_nanos(), bytes))
}

fn remove(copy: &Path) {
    // The description first: without it the rest does not count.
    for kind in ["json", "i7mesh", "lock"] {
        let _ = std::fs::remove_file(copy.with_extension(kind));
    }
}

fn write(doc: &Document, about: &About, copy: &Path) -> Result<(), String> {
    mesh_store::save(doc, copy).map_err(|e| e.to_string())?;
    let text = serde_json::to_vec(about).map_err(|e| e.to_string())?;
    let json = copy.with_extension("json");
    let part = copy.with_extension("json-part");
    std::fs::write(&part, text).and_then(|()| std::fs::rename(&part, &json)).map_err(|e| e.to_string())
}

/// The copies in a folder whose program does not run any more.
fn search(dir: &Path) -> Vec<Found> {
    let mut found = Vec::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = e.path();
        let Some(id) = path.file_stem().and_then(|s| s.to_str()).map(str::to_owned) else { continue };
        match path.extension().and_then(|x| x.to_str()) {
            Some("json") if !is_alive(&path) && path.with_extension("i7mesh").is_file() => {
                let about = std::fs::read(&path).ok().and_then(|t| serde_json::from_slice(&t).ok()).unwrap_or_default();
                found.push(Found { id, dir: dir.to_owned(), about });
            }
            // From a program that had nothing to keep.
            Some("lock") if !path.with_extension("json").exists() && !is_alive(&path) => remove(&path),
            _ => {}
        }
    }
    found.sort_by_key(|f| std::cmp::Reverse(f.about.time));
    found
}

fn is_alive(copy: &Path) -> bool {
    let Ok(lock) = File::open(copy.with_extension("lock")) else { return false };
    // A shared lock is enough to ask, and two programs that start together do not mislead each other.
    matches!(lock.try_lock_shared(), Err(TryLockError::WouldBlock))
}

impl Own {
    fn new(dir: &Path) -> Result<Self, std::io::Error> {
        std::fs::create_dir_all(dir)?;
        let id = Document::new().scene_id.simple().to_string();
        let lock = File::create_new(dir.join(format!("{id}.lock")))?;
        lock.try_lock()?;
        let dir = dir.to_owned();
        Ok(Own { dir, id, _lock: lock, copied: None, since: None, writing: None, failed: false, retire: Vec::new() })
    }

    fn path(&self) -> PathBuf {
        self.dir.join(format!("{}.i7mesh", self.id))
    }

    /// What was recovered is safe elsewhere now.
    fn let_go(&mut self) {
        self.retire.drain(..).for_each(|p| remove(&p));
    }
}

impl Drop for Own {
    /// The program ends by itself. After a panic everything stays.
    fn drop(&mut self) {
        if std::thread::panicking() {
            return;
        }
        if let Some(w) = self.writing.take() {
            let _ = w.recv();
        }
        remove(&self.path());
    }
}

impl Shell {
    /// Keeps copies of unsaved work in this folder from now on, and looks for those of a program that
    /// did not end properly. Returns how many there are.
    pub fn enable_recovery(&mut self, dir: &Path) -> Result<usize, String> {
        self.recovery.found = search(dir);
        self.recovery.own = Some(Own::new(dir).map_err(|e| format!("{}: {e}", dir.display()))?);
        Ok(self.recovery.found.len())
    }

    /// The program ends by itself; its copy is of no use any more.
    pub fn end_recovery(&mut self) {
        self.recovery.own = None;
    }

    /// Asks about the copies that were found, unless there are none.
    pub fn offer_recovery(&mut self) {
        if !self.recovery.found.is_empty() && self.dialog.is_none() {
            self.dialog = Some(Dialog::Recover);
        }
    }

    pub(crate) fn recovered(&self) -> &[Found] {
        &self.recovery.found
    }

    pub(crate) fn recovered_dto(&self) -> Value {
        let of = |f: &Found| json!({"id": f.id, "title": f.title(), "file": f.about.file, "time": f.about.time});
        json!({"copies": self.recovery.found.iter().map(of).collect::<Vec<_>>()})
    }

    fn find_recovered(&self, id: &str) -> Result<Found, CommandError> {
        let bad = || CommandError::BadParameter { name: "id".into(), problem: "is not a copy of unsaved work".into() };
        self.recovery.found.iter().find(|f| f.id == id).cloned().ok_or_else(bad)
    }

    /// Opens a copy as changes to the file it was made of. The copy stays until its content is safe.
    pub(crate) fn recover(&mut self, id: &str) -> Result<CommandOutcome, CommandError> {
        let f = self.find_recovered(id)?;
        let r = mesh_store::load(&f.path()).map_err(io)?;
        self.engine_mut().load_unsaved(r.document);
        // If the file was written since, saving asks before it is replaced.
        let then = |(s, n, bytes): (u64, u32, u64)| (UNIX_EPOCH + Duration::new(s, n), bytes);
        self.on_disk = f.about.stamp.map(then).or(f.about.file.as_ref().map(|_| (UNIX_EPOCH, 0)));
        self.file.clone_from(&f.about.file);
        self.recovery.found.retain(|x| x.id != id);
        if let Some(own) = &mut self.recovery.own {
            own.retire.push(f.path());
            own.copied = None;
            // At the next occasion, not after the usual time.
            own.since = Some(f64::NEG_INFINITY);
        }
        let name = f.about.file.as_ref().map_or("the scene".to_owned(), |p| p.display().to_string());
        Ok(CommandOutcome::message(format!("Recovered {name}; it is not saved yet")))
    }

    pub(crate) fn discard_recovered(&mut self, id: &str) -> Result<CommandOutcome, CommandError> {
        let f = self.find_recovered(id)?;
        remove(&f.path());
        self.recovery.found.retain(|x| x.id != id);
        Ok(CommandOutcome::message("Deleted the copy"))
    }

    /// Once per frame: writes a copy when it is time, and removes it when it is of no use any more.
    pub(crate) fn keep_recovery_copy(&mut self, ctx: &Context) {
        let Some(own) = &mut self.recovery.own else { return };
        let mut problem = None;
        match own.writing.as_ref().map(Receiver::try_recv) {
            Some(Err(TryRecvError::Empty)) => return ctx.request_repaint_after(Duration::from_millis(200)),
            Some(Ok(Ok(()))) => {
                own.writing = None;
                own.failed = false;
                own.let_go();
            }
            Some(other) => {
                own.writing = None;
                own.copied = None;
                let why = other.map_or_else(|e| e.to_string(), |r| r.err().unwrap_or_default());
                problem =
                    (!std::mem::replace(&mut own.failed, true)).then(|| format!("No recovery copy could be written: {why}"));
            }
            None => {}
        }
        let time = ctx.input(|i| i.time);
        let minutes = self.prefs.autosave_minutes;
        let own = self.recovery.own.as_mut().map(|own| (own, self.file.as_deref(), self.on_disk));
        let Some((own, file, on_disk)) = own else { return };
        let engine = &self.engine;
        if !engine.is_dirty() {
            // Saved, or changes that nobody wanted.
            own.since = None;
            own.let_go();
            if own.copied.take().is_some() {
                let copy = own.path();
                let _ = std::fs::remove_file(copy.with_extension("json"));
                let _ = std::fs::remove_file(copy);
            }
        } else if own.copied.as_ref().is_some_and(|c| c.same_as(&engine.committed().doc)) {
            own.since = None;
        } else if minutes > 0.0 || own.since == Some(f64::NEG_INFINITY) {
            let left = *own.since.get_or_insert(time) + minutes * 60.0 - time;
            if left > 0.0 {
                ctx.request_repaint_after(Duration::from_secs_f64(left.min(86400.0) + 0.01));
            } else {
                own.since = None;
                let doc = engine.committed().doc.clone();
                own.copied = Some(doc.clone());
                let about = About {
                    file: file.map(Path::to_owned),
                    stamp: on_disk.or_else(|| file.and_then(stamp)).and_then(to_parts),
                    time: SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()),
                    objects: doc.nodes().count(),
                };
                let (tx, rx) = channel();
                let (copy, again) = (own.path(), ctx.clone());
                // A large scene takes a while, and the hand must not wait for it.
                std::thread::spawn(move || {
                    let _ = tx.send(write(&doc, &about, &copy));
                    again.request_repaint();
                });
                own.writing = Some(rx);
            }
        }
        if let Some(p) = problem {
            self.warn(p);
        }
    }

    /// Waits for a copy that is being written. For hosts whose time stands still between frames.
    pub fn finish_recovery_copy(&mut self) {
        if let Some(own) = &mut self.recovery.own
            && let Some(w) = own.writing.take()
        {
            let (tx, rx) = channel();
            let _ = tx.send(w.recv().unwrap_or_else(|e| Err(e.to_string())));
            own.writing = Some(rx);
        }
    }
}
