//! One load's batches: what each logged, and the work and window the measured ones sum to.

use super::timing::Timing;
use serde::{Deserialize, Serialize};

/// One counter drain, on the host's clock, from the load's start.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub(super) struct Drain {
    pub(super) start_us: u64,
    pub(super) duration_us: u64,
}

/// One batch: when the host queued it and saw it finish, from the load's start, and for
/// a measured batch its blocks' earliest start and latest end on the GPU's clock, from
/// the earliest measured start. The two clocks share no origin.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub(super) struct BatchLog {
    pub(super) steady: bool,
    pub(super) queued_us: u64,
    pub(super) done_us: u64,
    pub(super) gpu_start_us: Option<u64>,
    pub(super) gpu_end_us: Option<u64>,
}

/// What one load's measured batches did inside the counter window.
#[derive(Default)]
pub(super) struct Batches {
    pub(super) timing: Timing,
    /// Measured batches queued, each with its own stamps buffer while the pool lasts.
    pub(super) steady: usize,
    pub(super) window: Option<(u64, u64)>,
    pub(super) work: f64,
    /// The fastest rate a settling batch ran at, in work per ms of GPU time.
    pub(super) fastest_settle: Option<f64>,
}

impl Batches {
    /// Books a batch the host saw finish at `done`, the one before it at `last_done`. A
    /// measured batch extends the window and adds its work. A settling batch returns the
    /// rate to size the next ones by: the fastest any has run at, so one slowed by a clock
    /// dip can't make every measured batch short.
    pub(super) fn record(
        &mut self,
        steady: bool,
        work: f64,
        ms: f64,
        done: u64,
        last_done: u64,
    ) -> Option<f64> {
        if steady {
            let start = self.window.map_or(last_done, |(s, _)| s);
            self.window = Some((start, done));
            self.work += work;
            return None;
        }
        let rate = work / ms;
        if rate.is_finite() && rate > 0.0 {
            self.fastest_settle = Some(self.fastest_settle.map_or(rate, |f| f.max(rate)));
        }
        self.fastest_settle
    }
}

#[cfg(test)]
mod tests;
