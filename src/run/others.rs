//! Other load on the GPU during a run: processes with a compute context on it that are
//! neither diescope nor the command it measures. The chip counters see the whole GPU, so
//! another process's work is in the numbers. A workload's own worker processes, such as
//! Python spawning GPU workers, descend from the command, so they're the command's.

use std::path::Path;

/// How far up a process's parents to look. Real chains are a few deep; this only stops a
/// loop in a malformed /proc.
const MAX_DEPTH: usize = 64;

/// The parent of `pid`, from `{proc}/{pid}/stat`. `None` when it can't be read, as for a
/// process that has exited.
fn parent(proc: &Path, pid: u32) -> Option<u32> {
    // Bytes, not text: the kernel cuts a long command name at 15 bytes, which can split
    // a UTF-8 character, and the line must still read.
    let stat = std::fs::read(proc.join(pid.to_string()).join("stat")).ok()?;
    // "pid (comm) state ppid ...": the command name can hold spaces and ')', so the
    // fields are read after the last ')'.
    let close = stat.iter().rposition(|&b| b == b')')?;
    let rest = std::str::from_utf8(&stat[close + 1..]).ok()?;
    rest.split_whitespace().nth(1)?.parse().ok()
}

/// Whether `pid` is not ours: neither one of `ours` nor a descendant of one, walking up its
/// parents in `proc`. A process whose own stat can't be read, as for one that has exited,
/// can't be placed and isn't counted.
fn is_other(proc: &Path, pid: u32, ours: &[u32]) -> bool {
    if ours.contains(&pid) {
        return false;
    }
    let Some(mut p) = parent(proc, pid) else {
        return false;
    };
    for _ in 0..MAX_DEPTH {
        if ours.contains(&p) {
            return false;
        }
        match parent(proc, p) {
            Some(q) if q != 0 && q != p => p = q,
            _ => return true,
        }
    }
    true
}

/// The most processes besides `ours` seen holding the GPU over a run.
#[derive(Default)]
pub(super) struct Others {
    most: u32,
}

impl Others {
    /// Counts the `holders` that aren't ours, as read from `/proc`. `None` holders, a list
    /// that couldn't be read, count for nothing.
    pub(super) fn observe(&mut self, holders: Option<Vec<u32>>, ours: &[u32]) {
        self.observe_in(Path::new("/proc"), holders, ours);
    }

    fn observe_in(&mut self, proc: &Path, holders: Option<Vec<u32>>, ours: &[u32]) {
        let mut pids = holders.unwrap_or_default();
        pids.sort_unstable();
        pids.dedup();
        let n = pids.iter().filter(|&&p| is_other(proc, p, ours)).count();
        self.most = self.most.max(u32::try_from(n).unwrap_or(u32::MAX));
    }

    /// What a reader should know, when other processes used the GPU.
    pub(super) fn note(&self) -> Option<String> {
        (self.most > 0).then(|| {
            let (n, verb) = match self.most {
                1 => ("1 other process".to_string(), "holds"),
                n => (format!("{n} other processes"), "hold"),
            };
            format!(
                "{n} {verb} a compute context on this GPU during the run; the chip counters \
                 see the whole GPU, so their work is in these numbers"
            )
        })
    }
}

#[cfg(test)]
mod tests;
