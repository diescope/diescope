//! Small time helpers: nanosecond conversions.

use anyhow::{Context, Result};
use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) fn now_ns() -> u64 {
    ns_since_epoch(SystemTime::now())
}

/// `t` as nanoseconds since the Unix epoch. A clock set before 1970 reads as 0: a wrong
/// clock must not stop a run.
fn ns_since_epoch(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64)
}

/// Milliseconds to nanoseconds. Rejects values that overflow u64 nanoseconds, so later
/// arithmetic can't wrap.
pub(crate) fn ms_to_ns(ms: u64) -> Result<u64> {
    ms.checked_mul(1_000_000)
        .with_context(|| format!("{ms} ms is too large: it overflows in nanoseconds"))
}
