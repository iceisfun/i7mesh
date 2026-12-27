use crate::OpError;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};

/// Stops a long operation from another thread, and tells how far it is. Clones are the same watch. Once
/// cancelled it stays so. Several operations can use it one after the other; the progress is that of the last one.
#[derive(Clone, Debug, Default)]
pub struct Watch(Arc<State>);

#[derive(Debug, Default)]
struct State {
    cancelled: AtomicBool,
    /// Thousandths.
    progress: AtomicU32,
    /// Checks so far, and the one that cancels, counted from 1.
    #[cfg(test)]
    checks: [AtomicU32; 2],
}

/// The watch was cancelled.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Cancelled;

impl From<Cancelled> for OpError {
    fn from(_: Cancelled) -> Self {
        OpError::Cancelled
    }
}

impl Watch {
    /// The operation ends soon after this with [`OpError::Cancelled`], unless it was done already.
    pub fn cancel(&self) {
        self.0.cancelled.store(true, Relaxed);
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.cancelled.load(Relaxed)
    }

    /// From 0 to 1. It goes in steps, one for each stage, and says nothing about the time that is left.
    pub fn progress(&self) -> f32 {
        self.0.progress.load(Relaxed) as f32 / 1000.0
    }

    /// A stage is done.
    pub(crate) fn reach(&self, progress: f32) -> Result<(), Cancelled> {
        let progress = (progress * 1000.0) as u32;
        if progress == 0 {
            // The next of several operations.
            self.0.progress.store(0, Relaxed);
        }
        // Where a stage is tried again, it does not go back.
        self.0.progress.fetch_max(progress, Relaxed);
        self.check()
    }

    pub(crate) fn check(&self) -> Result<(), Cancelled> {
        #[cfg(test)]
        if self.0.checks[0].fetch_add(1, Relaxed) + 1 == self.0.checks[1].load(Relaxed) {
            self.cancel();
        }
        if self.is_cancelled() { Err(Cancelled) } else { Ok(()) }
    }

    /// For a long loop: looks only now and then. `i` counts the rounds.
    pub(crate) fn every(&self, i: usize) -> Result<(), Cancelled> {
        if i.is_multiple_of(1024) { self.check() } else { Ok(()) }
    }

    #[cfg(test)]
    pub(crate) fn that_cancels_at(check: u32) -> Self {
        let w = Watch::default();
        w.0.checks[1].store(check, Relaxed);
        w
    }
    #[cfg(test)]
    pub(crate) fn checks(&self) -> u32 {
        self.0.checks[0].load(Relaxed)
    }
}
