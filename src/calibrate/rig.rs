//! The measuring rig: batches of a unit's workload queued on the GPU with the counters on,
//! and the windows the blocks' stamps give.
//!
//! Two batches stay queued behind the one running, so the GPU never waits on the host
//! inside the counter window. Batches queued after the settling time are the measured
//! ones; their work window runs from the earliest block start to the latest block end,
//! and the counter window from the first measured batch's GPU start to the last one's
//! GPU end, placed on the host clock by the clock pairs.

mod batches;
pub(super) mod finish;
mod stage;
mod timing;

use super::backend::{Backend, DeviceBuffer, DeviceTimer, Thermal};
use super::judge::Point;
use super::kernels::{self, Pass, Stamp};
use super::launch::Context;
use crate::collect::{ChipSource, Layout, Sample};
use crate::time::now_ns;
use anyhow::Result;
use batches::{Batches, Drain};
use finish::{conclude_load, Concluded};
use stage::{run_batches, Live, Pace};
use std::collections::VecDeque;
pub(super) use timing::Timing;
use timing::{pair_of, us_since, ClockPair};

/// GPU time per batch: short enough to check heat often, long enough that event
/// overhead is negligible.
const BATCH_MS: f64 = 20.0;

/// Stamps buffers a load gets per batch it could hold, at half the sized batch time.
const POOL_BATCH_MS: f64 = BATCH_MS / 2.0;

/// The settings of a measurement, which the record keeps: how often the counters sample
/// and drain while a load runs, in ms, and the seconds a load runs at full load, at the
/// others, and the start left out while clocks and counters settle.
#[derive(Clone, Copy, serde::Serialize)]
pub(super) struct Steps {
    pub(super) sample_ms: u64,
    pub(super) drain_ms: u64,
    pub(super) full_s: f64,
    pub(super) point_s: f64,
    pub(super) settle_s: f64,
}

pub(super) const FULL: Steps = Steps {
    sample_ms: 10,
    drain_ms: 100,
    full_s: 3.0,
    point_s: 2.0,
    settle_s: 0.5,
};
pub(super) const QUICK: Steps = Steps {
    sample_ms: 10,
    drain_ms: 100,
    full_s: 0.8,
    point_s: 0.6,
    settle_s: 0.2,
};

/// A workload on a loaded module: how many passes a batch makes.
struct Loop<'a, 'f, B: Backend + 'f> {
    f: &'a B::Function<'f>,
    pass: &'a dyn Pass<B>,
    passes: u32,
}

impl<'f, B: Backend + 'f> Loop<'_, 'f, B> {
    /// Queues one batch on `blocks` SMs and returns the work it launched.
    fn queue(&self, blocks: u32, shared: u32, stamps: &B::Buffer<'_>) -> Result<f64> {
        let (pass, passes) = (self.pass, self.passes);
        pass.queue(self.f, blocks, shared, passes, stamps)?;
        Ok(pass.work(blocks, passes))
    }

    /// Sizes a batch to about `BATCH_MS` on `blocks` SMs, by timing one launch.
    fn size(&mut self, ctx: &B, blocks: u32, shared: u32, stamps: &B::Buffer<'_>) -> Result<()> {
        let probe = self.pass.probe_passes();
        self.passes = probe;
        let timer = ctx.timer()?;
        timer.start()?;
        self.queue(blocks, shared, stamps)?;
        let ms = f64::from(timer.stop()?);
        let passes = f64::from(probe) * BATCH_MS / ms.max(0.01);
        self.passes = (passes as u32).clamp(1, self.pass.max_passes());
        Ok(())
    }

    /// Sizes the next batches to about `BATCH_MS` at `work_per_ms`.
    fn resize(&mut self, blocks: u32, work_per_ms: f64) {
        let passes = work_per_ms * BATCH_MS / self.pass.work_per_pass(blocks);
        self.passes = (passes.round() as u32).clamp(1, self.pass.max_passes());
    }
}

/// The GPU, its counters and the buffers one measurement uses.
pub(super) struct Rig<'a, B: Backend = Context> {
    pub(super) ctx: &'a B,
    pub(super) heat: &'a dyn Thermal,
    pub(super) chip: &'a mut dyn ChipSource,
    pub(super) layout: &'a Layout,
    /// The unit measured and where it is among the layout's units.
    pub(super) unit: &'static str,
    pub(super) unit_index: usize,
    pub(super) sms: u32,
    pub(super) shared: u32,
    pub(super) steps: Steps,
    pub(super) settle_stamps: &'a B::Buffer<'a>,
    pub(super) steady_stamps: &'a B::Buffer<'a>,
    /// Called as each batch is reaped, with whether it is a measured one and whether more
    /// are still queued behind it: the moments that bound the counter window (the last
    /// settling batch's and the last measured batch's), for a source that reads something
    /// else at them.
    pub(super) on_reap: Option<&'a mut dyn FnMut(bool, bool)>,
}

/// The loads measured, and why measuring stopped if it did.
pub(super) struct Measured {
    pub(super) points: Vec<Point>,
    pub(super) error: Option<String>,
}

/// Block counts for the loads: all SMs first, then half, a quarter and one.
pub(super) fn block_counts(sms: u32) -> Vec<u32> {
    let mut v = vec![sms, sms / 2, sms / 4, 1];
    v.retain(|&b| b >= 1);
    v.dedup();
    v
}

impl<'a, B: Backend> Rig<'a, B> {
    /// Measures the loop at each block count, full load first. An error leaves the
    /// loads before it, and says why, so the unit can be judged inconclusive.
    pub(super) fn measure(&mut self, f: &B::Function<'_>, pass: &dyn Pass<B>) -> Measured {
        let mut work = Loop { f, pass, passes: 1 };
        let mut points = Vec::new();
        for (i, blocks) in block_counts(self.sms).into_iter().enumerate() {
            let seconds = if i == 0 {
                self.steps.full_s
            } else {
                self.steps.point_s
            };
            match self.heat.wait_cool() {
                Ok(None) => {}
                Ok(Some(why)) => {
                    return Measured {
                        points,
                        error: Some(why),
                    }
                }
                Err(e) => {
                    return Measured {
                        points,
                        error: Some(format!("{e:#}")),
                    }
                }
            }
            crate::collect::say(format!("diescope: {} at {blocks} SMs...", self.unit));
            match self.point(&mut work, blocks, seconds) {
                Ok(p) if p.stopped.is_some() => {
                    points.push(p);
                    break;
                }
                Ok(p) => points.push(p),
                Err(e) => {
                    return Measured {
                        points,
                        error: Some(format!("at {blocks} SMs: {e:#}")),
                    }
                }
            }
        }
        Measured {
            points,
            error: None,
        }
    }

    /// One load: batches for `seconds` with the counters on.
    fn point(&mut self, work: &mut Loop<'_, '_, B>, blocks: u32, seconds: f64) -> Result<Point> {
        work.size(self.ctx, blocks, self.shared, self.settle_stamps)?;
        self.settle_stamps.zero()?;
        self.steady_stamps.zero()?;
        let pool = self.stamp_pool(blocks, seconds)?;
        let mut p = Point {
            blocks,
            ..Point::default()
        };
        let mut samples = Vec::new();
        let mut pairs = Vec::new();
        self.clock_pair(work, &mut pairs, &mut p.notes);
        self.chip.set(true, true, &mut samples)?;
        let batches = self.batches(work, blocks, seconds, &pool, &mut p, &mut samples);
        let began = now_ns();
        let stopped = self.chip.set(false, true, &mut samples);
        let ended = now_ns();
        self.clock_pair(work, &mut pairs, &mut p.notes);
        p.notes.extend(self.chip.take_notes());
        p.notes.extend(self.heat.take_notes());
        let mut batches = batches?;
        stopped?;
        batches.timing.drains.push(Drain {
            start_us: us_since(batches.timing.host_origin_ns, began),
            duration_us: us_since(began, ended),
        });
        let owned = batches.steady.min(pool.len());
        let used = batches.steady.min(pool.len() + 1);
        let mut per_batch = Vec::with_capacity(used);
        for j in 0..used {
            let mut words = vec![0u64; blocks as usize * kernels::STAMP_WORDS];
            self.steady_buffer(&pool, j).read_u64s(&mut words)?;
            per_batch.push(B::STAMPS.decode(&words));
        }
        let passes = (batches.work / work.pass.work_per_pass(blocks)).round() as u64;
        let mut p = conclude_load(Concluded {
            p,
            batches,
            per_batch,
            owned,
            pairs,
            samples,
            layout: self.layout,
            unit_index: self.unit_index,
        })?;
        p.passes = Some(passes);
        p.buffer_bytes = work.pass.buffer_bytes();
        Ok(p)
    }

    /// Reads both clocks together: one block of one pass, with nothing queued, between two
    /// host times. A failure is a note, not an error, since nothing judges by it.
    fn clock_pair(
        &self,
        work: &Loop<'_, '_, B>,
        pairs: &mut Vec<ClockPair>,
        notes: &mut Vec<String>,
    ) {
        let read = || -> Result<ClockPair> {
            let one = Loop {
                f: work.f,
                pass: work.pass,
                passes: 1,
            };
            let stamps = self.ctx.alloc(kernels::STAMP_BYTES)?;
            let timer = self.ctx.timer()?;
            let before = now_ns();
            timer.start()?;
            one.queue(1, self.shared, &stamps)?;
            timer.stop()?;
            let after = now_ns();
            let mut words = [0u64; kernels::STAMP_WORDS];
            stamps.read_u64s(&mut words)?;
            pair_of(before, after, &B::STAMPS.decode(&words)[0])
        };
        match read() {
            Ok(pair) => pairs.push(pair),
            Err(e) => notes.push(format!("clock pairing failed: {e:#}")),
        }
    }

    /// Stamps buffers for the measured batches after the first, allocated before any is
    /// queued so no allocation can stall the GPU inside the window.
    fn stamp_pool(&self, blocks: u32, seconds: f64) -> Result<Vec<B::Buffer<'a>>> {
        let n = (seconds * 1000.0 / POOL_BATCH_MS) as usize + 8;
        (0..n)
            .map(|_| self.ctx.alloc(blocks as usize * kernels::STAMP_BYTES))
            .collect()
    }

    /// The stamps buffer of measured batch `j`: the first has `steady_stamps`, the next
    /// the pool's, and any past the pool's end share its last.
    fn steady_buffer<'b>(&'b self, pool: &'b [B::Buffer<'a>], j: usize) -> &'b B::Buffer<'a> {
        match j.checked_sub(1) {
            None => self.steady_stamps,
            Some(k) => &pool[k.min(pool.len() - 1)],
        }
    }

    /// Queues batches for `seconds` (see `run_batches`) on the live GPU and counters.
    fn batches(
        &mut self,
        work: &mut Loop<'_, '_, B>,
        blocks: u32,
        seconds: f64,
        pool: &[B::Buffer<'a>],
        p: &mut Point,
        samples: &mut Vec<Sample>,
    ) -> Result<Batches> {
        let pace = Pace {
            seconds,
            settle_s: self.steps.settle_s,
            drain_ms: self.steps.drain_ms,
            pool: pool.len(),
        };
        let mut live = Live {
            rig: self,
            work,
            blocks,
            pool,
            samples,
            timers: VecDeque::new(),
        };
        run_batches(&mut live, pace, p)
    }
}

#[cfg(test)]
mod tests;
