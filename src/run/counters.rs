use crate::collect::{self, Layout, Sample};
use anyhow::Result;
use std::time::{Duration, Instant};

/// How often the run drains the chip counters while the command runs, in ms. The
/// counters size their buffer to it. Each drain's first sample reads unreliably, so the
/// chip source drops it: about 1% of samples at 1 s drains.
pub(super) const DRAIN_MS: u64 = 1000;

/// How long the run's drains can stall without losing sample timing, in ms. `run`
/// measures one command on one GPU, so tolerance to a stopped or starved process
/// matters more than memory: 10 s is about 27 MB on GB205 at 10 ms. Chosen, not
/// measured.
pub(super) const HOLD_MS: u64 = 10_000;

/// How the run reads the chip counters.
pub(super) fn cadence(interval_ms: u64) -> collect::Cadence {
    collect::Cadence {
        interval_ms,
        drain_ms: DRAIN_MS,
        hold_ms: HOLD_MS,
    }
}

/// Whether the counters are due a drain: once every `DRAIN_MS`, whatever the loop's pace.
pub(super) struct DrainGate {
    last: Instant,
}

impl DrainGate {
    pub(super) fn new(start: Instant) -> Self {
        DrainGate { last: start }
    }

    /// True once `DRAIN_MS` has passed since the last drain, and counts this one.
    pub(super) fn due(&mut self, now: Instant) -> bool {
        let due = now.saturating_duration_since(self.last) >= Duration::from_millis(DRAIN_MS);
        if due {
            self.last = now;
        }
        due
    }
}

/// Engine readings taken each pass of the loop, kept until the samples they belong to
/// are drained.
#[derive(Default)]
pub(super) struct EngineReads {
    reads: Vec<(u64, Vec<Option<f64>>)>,
}

impl EngineReads {
    pub(super) fn push(&mut self, t_ns: u64, readings: Vec<Option<f64>>) {
        self.reads.push((t_ns, readings));
    }

    /// Fills each sample's engine values from the first reading taken at or after its end,
    /// or the latest one, then lets go of readings no later sample can need.
    pub(super) fn fill(&mut self, layout: &Layout, samples: &mut [Sample]) {
        let Some(last) = self.reads.last() else {
            return;
        };
        let latest = last.1.clone();
        for s in samples.iter_mut() {
            let reading = (self.reads.iter())
                .find(|(t, _)| *t >= s.end_ns)
                .map_or(&latest, |(_, r)| r);
            collect::with_engines(layout, std::slice::from_mut(s), reading);
        }
        if let Some(end) = samples.iter().map(|s| s.end_ns).max() {
            // Later samples end after these, so their reading is at or after this one.
            let keep = self.reads.iter().position(|(t, _)| *t >= end);
            match keep {
                Some(i) => {
                    self.reads.drain(..i);
                }
                None => {
                    let n = self.reads.len() - 1;
                    self.reads.drain(..n);
                }
            }
        }
    }
}

/// The chip counters as `run` uses them. Every call that can hand back samples, `set` and
/// `drain`, takes them the same way: the engines' readings go in. Holding the counters
/// here means no sample can skip that step.
pub(super) struct Counters {
    chip: Box<dyn collect::ChipSource>,
    layout: Layout,
    /// The engines are read every pass and the counters drained every `DRAIN_MS`, so each
    /// sample takes the engine reading from just after it.
    engine_reads: EngineReads,
}

impl Counters {
    pub(super) fn new(chip: Box<dyn collect::ChipSource>, layout: Layout) -> Self {
        Counters {
            chip,
            layout,
            engine_reads: EngineReads::default(),
        }
    }

    /// Whether the chip source ever yields samples (`ChipSource::reads_counters`).
    pub(super) fn reads(&self) -> bool {
        self.chip.reads_counters()
    }

    pub(super) fn layout(&self) -> &Layout {
        &self.layout
    }

    /// Turns the counters on, or off for good: leaving `on` appends the samples still
    /// buffered to `samples`.
    pub(super) fn set(&mut self, on: bool, samples: &mut Vec<Sample>) -> Result<()> {
        let before = samples.len();
        let result = self.chip.set(on, !on, samples);
        self.engine_reads.fill(&self.layout, &mut samples[before..]);
        result
    }

    pub(super) fn drain(&mut self, samples: &mut Vec<Sample>) -> Result<()> {
        let before = samples.len();
        let result = self.chip.drain(samples);
        self.engine_reads.fill(&self.layout, &mut samples[before..]);
        result
    }

    /// The engines' readings at `t_ns`, for samples ending at or before it. A source that
    /// yields no samples keeps none, as nothing would ever drain them.
    pub(super) fn read_engines(&mut self, t_ns: u64, readings: Vec<Option<f64>>) {
        if self.chip.reads_counters() {
            self.engine_reads.push(t_ns, readings);
        }
    }
}

/// The rest of the chip source (its name, notes, and end) is read through as it is.
impl std::ops::Deref for Counters {
    type Target = dyn collect::ChipSource;
    fn deref(&self) -> &Self::Target {
        &*self.chip
    }
}

impl std::ops::DerefMut for Counters {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut *self.chip
    }
}

#[cfg(test)]
mod tests;
