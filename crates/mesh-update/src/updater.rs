use crate::archive::{unpack, wanted};
use crate::install::{Staging, Swap, Way, home, swap};
use crate::release::PACKAGE_LIMIT;
use crate::{Platform, Release, Source, UpdateError, Version, ask_version};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;

/// What there is to update and from where. Tests make their own.
#[derive(Clone, Debug)]
pub struct Setup {
    pub source: Source,
    /// `None` where nothing is released for.
    pub platform: Option<Platform>,
    /// `None` in a development build, which looks but never installs.
    pub current: Option<Version>,
    /// The running i7mesh; `i7mesh-mcp` lies beside it.
    pub program: PathBuf,
    /// Runs a new program and returns what it says to `--version`: [`ask_version`].
    pub ask: fn(&Path) -> Result<String, String>,
}

impl Setup {
    /// To be called at the start: once the file of a running program has been replaced, the system
    /// does not tell its name any more.
    pub fn of_this_program() -> std::io::Result<Self> {
        Ok(Setup {
            source: Source::of_this_program(),
            platform: Platform::of_this_program(),
            current: Version::of_this_program(),
            program: home(&std::env::current_exe()?),
            ask: ask_version,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    /// Nobody has asked yet.
    Idle,
    Checking,
    /// This is the newest version.
    Current,
    /// There is a newer one, or this is a development build and there is any.
    Available,
    /// Loading, checking or replacing.
    Installing,
    /// The new version starts next time.
    Installed,
    Failed(UpdateError),
}

enum Done {
    Checked(Result<Release, UpdateError>),
    Installed(Result<(), UpdateError>),
}

const WORKING: u8 = 0;
const CANCELLED: u8 = 1;
/// Too late to cancel.
const SWAPPING: u8 = 2;

#[derive(Default)]
struct Progress {
    phase: AtomicU8,
    bytes: AtomicU64,
    /// 0 when it is not known.
    of: AtomicU64,
    /// Here and not on the thread, which may hang in a download: whoever cancels it takes this away, and
    /// the next try is not in its way.
    staging: Mutex<Option<Staging>>,
}

impl Progress {
    fn go_to(&self, phase: u8) -> bool {
        self.phase.compare_exchange(WORKING, phase, Ordering::SeqCst, Ordering::SeqCst).is_ok()
    }
    /// False when it is too late.
    fn cancel(&self) -> bool {
        let done = self.go_to(CANCELLED) || self.cancelled();
        if done {
            self.staging.lock().unwrap_or_else(PoisonError::into_inner).take();
        }
        done
    }
    /// Makes the folder for the new files.
    fn stage(&self, beside: &Path) -> Result<PathBuf, UpdateError> {
        let new = Staging::new(beside)?;
        let path = new.path().to_owned();
        let mut staging = self.staging.lock().unwrap_or_else(PoisonError::into_inner);
        if self.cancelled() {
            return Err(UpdateError::Cancelled);
        }
        *staging = Some(new);
        Ok(path)
    }
    fn cancelled(&self) -> bool {
        self.phase.load(Ordering::SeqCst) == CANCELLED
    }
}

struct Job {
    done: Receiver<Done>,
    progress: Arc<Progress>,
    thread: JoinHandle<()>,
    /// Nobody asked for it, so nobody hears of its failure.
    quiet: bool,
}

/// The state of the update, and the thread that works on it.
pub struct Updater {
    setup: Setup,
    state: State,
    latest: Option<Release>,
    job: Option<Job>,
}

impl Updater {
    pub fn new(setup: Setup) -> Self {
        Updater { setup, state: State::Idle, latest: None, job: None }
    }

    pub fn state(&self) -> &State {
        &self.state
    }
    /// The newest release, once it is known.
    pub fn latest(&self) -> Option<&Release> {
        self.latest.as_ref()
    }
    pub fn setup(&self) -> &Setup {
        &self.setup
    }
    pub fn is_busy(&self) -> bool {
        self.job.is_some()
    }
    /// Bytes loaded, and how many there are.
    pub fn progress(&self) -> Option<(u64, Option<u64>)> {
        let p = &self.job.as_ref()?.progress;
        let of = p.of.load(Ordering::Relaxed);
        Some((p.bytes.load(Ordering::Relaxed), (of > 0).then_some(of)))
    }

    fn start(&mut self, quiet: bool, state: State, work: impl FnOnce(&Progress) -> Done + Send + 'static) {
        let progress = Arc::new(Progress::default());
        let (tx, done) = channel();
        let of = progress.clone();
        let made = std::thread::Builder::new().name("update".into()).spawn(move || {
            let done = work(&of);
            of.staging.lock().unwrap_or_else(PoisonError::into_inner).take();
            let _ = tx.send(done);
        });
        match made {
            Ok(thread) => {
                self.job = Some(Job { done, progress, thread, quiet });
                self.state = state;
            }
            Err(e) => self.state = State::Failed(UpdateError::Io(e.to_string())),
        }
    }

    /// Asks for the newest release. After a quiet check that fails it is as if nothing had happened.
    pub fn check(&mut self, quiet: bool) {
        if let Some(job) = &mut self.job {
            // Somebody asks now while the one from the start is still running.
            job.quiet &= quiet;
            return;
        }
        if self.state == State::Installed {
            return;
        }
        let Some(platform) = self.setup.platform else {
            self.state = if quiet { State::Idle } else { State::Failed(UpdateError::NoPackage) };
            return;
        };
        let source = self.setup.source.clone();
        self.start(quiet, State::Checking, move |_| Done::Checked(source.latest(platform)));
    }

    /// Why the newest release cannot be installed, if it cannot.
    pub fn refusal(&self) -> Option<String> {
        match (&self.latest, self.setup.current) {
            _ if self.is_busy() => Some("The updater is busy".into()),
            _ if self.state == State::Installed => Some("The update is installed; restart i7mesh to use it".into()),
            (_, None) => Some(UpdateError::Development.to_string()),
            (Some(r), Some(now)) if r.version > now => None,
            (None, _) => Some("Check for updates first".into()),
            _ => Some("This is the newest version".into()),
        }
    }

    /// Loads, checks and installs the newest release.
    pub fn install(&mut self) -> Result<(), String> {
        if let Some(why) = self.refusal() {
            return Err(why);
        }
        let (Some(release), Some(platform)) = (self.latest.clone(), self.setup.platform) else {
            return Err(UpdateError::NoPackage.to_string());
        };
        let setup = self.setup.clone();
        self.start(false, State::Installing, move |p| Done::Installed(install(&setup, platform, &release, p)));
        Ok(())
    }

    /// Stops loading. An update that is just being put in place is finished.
    pub fn cancel(&mut self) {
        if let Some(job) = &self.job {
            job.progress.cancel();
        }
    }

    /// Takes the result of the thread, if there is one. True when the state has changed.
    pub fn poll(&mut self) -> bool {
        let Some(job) = &self.job else { return false };
        let done = match job.done.try_recv() {
            Ok(d) => d,
            Err(TryRecvError::Empty) => {
                // A server that hangs must not keep anybody who has cancelled waiting.
                if job.progress.cancelled() {
                    self.job = None;
                    self.settle();
                    return true;
                }
                return false;
            }
            Err(TryRecvError::Disconnected) => Done::Installed(Err(UpdateError::Io("the updater stopped unexpectedly".into()))),
        };
        let quiet = job.quiet;
        self.job = None;
        match done {
            Done::Checked(Ok(r)) => {
                self.latest = Some(r);
                self.settle();
            }
            Done::Installed(Ok(())) => self.state = State::Installed,
            Done::Installed(Err(UpdateError::Cancelled)) => self.settle(),
            Done::Checked(Err(_)) if quiet => self.settle(),
            Done::Checked(Err(e)) | Done::Installed(Err(e)) => self.state = State::Failed(e),
        }
        true
    }

    /// The state that follows from what is known.
    fn settle(&mut self) {
        self.state = match (&self.latest, self.setup.current) {
            (None, _) => State::Idle,
            (Some(r), Some(now)) if r.version <= now => State::Current,
            _ => State::Available,
        };
    }
}

impl Drop for Updater {
    /// The program ends. Files that are just being replaced are finished first; a download is dropped,
    /// and what is left of it goes at the next start.
    fn drop(&mut self) {
        if let Some(job) = self.job.take()
            && !job.progress.cancel()
        {
            let _ = job.thread.join();
        }
    }
}

fn io(e: std::io::Error) -> UpdateError {
    UpdateError::Io(e.to_string())
}

/// Everything from the download to the new programs in their place.
fn install(setup: &Setup, platform: Platform, release: &Release, progress: &Progress) -> Result<(), UpdateError> {
    let current = setup.current.ok_or(UpdateError::Development)?;
    let dir = setup.program.parent().ok_or_else(|| UpdateError::Io("the program is in no folder".into()))?;
    // Before the download: without the right to write here it would be for nothing.
    let staging = progress.stage(dir)?;
    let mut package = File::options()
        .create_new(true)
        .read(true)
        .write(true)
        .open(staging.join(format!("package.{}", platform.extension)))
        .map_err(io)?;
    load(setup, release, &mut package, progress)?;
    package.rewind().map_err(io)?;
    let new = staging.join("new");
    std::fs::create_dir(&new).map_err(io)?;
    unpack(package, platform, &platform.package(release.version), &new)?;
    let [main, mcp, texts @ ..] = wanted(platform);
    for name in [&main, &mcp] {
        let file = new.join(name);
        make_runnable(&file).map_err(io)?;
        let expected = format!("{} {}", name.trim_end_matches(platform.exe), release.version);
        match (setup.ask)(&file) {
            Ok(answer) if answer == expected => {}
            Ok(answer) => return Err(UpdateError::DoesNotRun(format!("{name} says it is {answer:?}"))),
            Err(e) => return Err(UpdateError::DoesNotRun(format!("{name}: {e}"))),
        }
    }
    let mut all = Vec::new();
    for name in texts {
        // They lie beside the programs in a package. Elsewhere such a name belongs to somebody else.
        let (from, to) = (new.join(&name), dir.join(&name));
        let ours = std::fs::read(&to).is_ok_and(|t| t.starts_with(b"i7mesh "));
        if ours && from.is_file() {
            all.push(Swap { new: from, target: to });
        }
    }
    all.push(Swap { new: new.join(&mcp), target: dir.join(&mcp) });
    // Whatever name it was given.
    all.push(Swap { new: new.join(&main), target: setup.program.clone() });
    if !progress.go_to(SWAPPING) {
        return Err(UpdateError::Cancelled);
    }
    swap(&all, Way::of(platform), &current.to_string(), &mut || true)
}

fn load(setup: &Setup, release: &Release, to: &mut File, progress: &Progress) -> Result<(), UpdateError> {
    let (size, mut from) = setup.source.download(release)?;
    progress.of.store(size.unwrap_or(0), Ordering::Relaxed);
    let mut hash = Sha256::new();
    let mut part = vec![0; 64 * 1024];
    let mut total = 0;
    loop {
        if progress.cancelled() {
            return Err(UpdateError::Cancelled);
        }
        let n = from.read(&mut part).map_err(|e| UpdateError::Offline(e.to_string()))?;
        if n == 0 {
            break;
        }
        total += n as u64;
        if total > PACKAGE_LIMIT {
            return Err(UpdateError::BadPackage("it is too large".into()));
        }
        hash.update(&part[..n]);
        to.write_all(&part[..n]).map_err(io)?;
        progress.bytes.store(total, Ordering::Relaxed);
    }
    if hash.finalize().as_slice() == release.sha256 { Ok(()) } else { Err(UpdateError::Checksum) }
}

fn make_runnable(file: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o755))?;
    }
    let _ = file;
    Ok(())
}
