//! How much memory this computer can still give.
//!
//! A program in Rust that gets no memory ends at once, without a panic and without a chance to save
//! anything. So whatever may need a lot asks here first.

use sysinfo::{MemoryRefreshKind, Pid, Process, ProcessRefreshKind, ProcessesToUpdate, System};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Memory {
    /// Bytes that this program may use, with those it has.
    pub total: u64,
    /// Bytes that can be had now without pushing out what others use.
    pub free: u64,
}

impl Memory {
    /// Asks the system. That takes a fraction of a millisecond. `None` when it does not say.
    pub fn now() -> Option<Memory> {
        let mut s = System::new().ok()?;
        s.refresh_memory_specifics(MemoryRefreshKind::everything());
        let mut m = Memory { total: s.total_memory(), free: s.available_memory() };
        if cfg!(windows) && s.used_swap() > 0 {
            // Windows promises no more than memory and page file hold together, also while much of the memory
            // is not in use. This is what is left of that promise.
            m.free = m.free.min(s.free_swap());
        }
        // Linux can give a program less than there is, as containers do.
        let own = Pid::from_u32(std::process::id());
        if cfg!(target_os = "linux") {
            s.refresh_processes_specifics(ProcessesToUpdate::Some(&[own]), false, ProcessRefreshKind::nothing().with_memory());
        }
        if let Some(group) = s.process(own).and_then(Process::cgroup_limits).filter(|g| g.total_memory < m.total) {
            // Its own number of free bytes leaves out what the files take that were read, and that goes when
            // somebody needs it. The other one leaves out what a software graphics device takes.
            let used = group.rss.max(s.process(own).map_or(0, Process::memory));
            m = Memory { total: group.total_memory, free: m.free.min(group.total_memory.saturating_sub(used)) };
        }
        (m.total > 0).then_some(m)
    }

    /// What one piece of work may use: the rest is for the system, other programs, and what an estimate
    /// has missed.
    pub fn to_spend(self) -> u64 {
        self.free.saturating_sub((self.total / 16).clamp(256 << 20, 2 << 30))
    }
}

/// `1.5 GB`, `300 MB`.
pub fn text(bytes: u64) -> String {
    let mb = bytes as f64 / f64::from(1 << 20);
    match mb {
        _ if mb >= 10240.0 => format!("{:.0} GB", mb / 1024.0),
        _ if mb >= 1000.0 => format!("{:.1} GB", mb / 1024.0),
        _ => format!("{:.0} MB", mb.ceil()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_system_answers() {
        let m = Memory::now().unwrap();
        assert!(m.free > 0 && m.free <= m.total && m.to_spend() < m.free, "{m:?}");
        assert_eq!(Memory { total: 1 << 30, free: 100 << 20 }.to_spend(), 0);
        assert_eq!([300 << 20, 1536 << 20, 20 << 30].map(text), ["300 MB", "1.5 GB", "20 GB"]);
    }
}
