//! The batch loop, over a `Stage`: the real GPU, or a simulated one.

use super::batches::{BatchLog, Batches, Drain};
use super::timing::us_since;
use super::{Loop, Rig, BATCH_MS};
use crate::calibrate::backend::{Backend, DeviceTimer};
use crate::calibrate::judge::Point;
use crate::collect::Sample;
use crate::time::now_ns;
use anyhow::Result;
use std::collections::VecDeque;

/// Batches kept queued behind the one running, at least.
const QUEUE_DEPTH: usize = 2;

/// How many times the longest counter drain seen the work queued ahead must last.
const DRAIN_COVER: f64 = 2.0;

/// When the batch loop queues, settles and drains.
pub(super) struct Pace {
    pub(super) seconds: f64,
    pub(super) settle_s: f64,
    pub(super) drain_ms: u64,
    /// Stamps buffers the pool holds: the most batches the loop queues ahead.
    pub(super) pool: usize,
}

/// What the batch loop drives: the GPU's queue, the clock and the counters' drain. `Live`
/// is the real one; a test drives the same loop with a simulated GPU.
pub(super) trait Stage {
    fn now_ns(&self) -> u64;
    /// Queues the next batch, measured when `steady` and the `index`th of those, and
    /// returns the work it launched.
    fn queue(&mut self, steady: bool, index: usize) -> Result<f64>;
    /// Waits for the oldest queued batch and returns its GPU time in ms.
    fn wait_oldest(&mut self) -> Result<f64>;
    /// Whether the `n`th oldest queued batch has finished, without waiting.
    fn finished(&mut self, n: usize) -> Result<bool>;
    fn drain(&mut self) -> Result<()>;
    /// Sizes the next batches to `rate` work per ms.
    fn resize(&mut self, rate: f64);
    /// Reads the heat and memory clock into `p` after a measured batch.
    fn watch(&mut self, p: &mut Point);
    fn stop_reason(&self) -> Option<String>;
    /// A batch was reaped, measured or not, with whether more are still queued behind it;
    /// the window's bounds are two of these.
    fn reaped(&mut self, _steady: bool, _queued: bool) {}
}

/// The real GPU and counters behind a `Stage`.
pub(super) struct Live<'r, 'a, 'w, 'f, B: Backend + 'f> {
    pub(super) rig: &'r mut Rig<'a, B>,
    pub(super) work: &'r mut Loop<'w, 'f, B>,
    pub(super) blocks: u32,
    pub(super) pool: &'r [B::Buffer<'a>],
    pub(super) samples: &'r mut Vec<Sample>,
    pub(super) timers: VecDeque<B::Timer<'a>>,
}

impl<'f, B: Backend + 'f> Stage for Live<'_, '_, '_, 'f, B> {
    fn now_ns(&self) -> u64 {
        now_ns()
    }

    fn queue(&mut self, steady: bool, index: usize) -> Result<f64> {
        let stamps = if steady {
            self.rig.steady_buffer(self.pool, index)
        } else {
            self.rig.settle_stamps
        };
        let timer = self.rig.ctx.timer()?;
        timer.start()?;
        let work_done = self.work.queue(self.blocks, self.rig.shared, stamps)?;
        timer.end()?;
        self.timers.push_back(timer);
        Ok(work_done)
    }

    fn wait_oldest(&mut self) -> Result<f64> {
        let timer = self.timers.pop_front().expect("a batch was queued");
        Ok(f64::from(timer.wait()?))
    }

    fn finished(&mut self, n: usize) -> Result<bool> {
        self.timers.get(n).expect("a batch is queued").done()
    }

    fn drain(&mut self) -> Result<()> {
        self.rig.chip.drain(self.samples)
    }

    fn resize(&mut self, rate: f64) {
        self.work.resize(self.blocks, rate);
    }

    fn watch(&mut self, p: &mut Point) {
        let heat = self.rig.heat;
        p.temp_max_c = p.temp_max_c.max(heat.temperature());
        p.mem_clock_reads += 1;
        match heat.memory_clock() {
            Some(mhz) => {
                p.mem_clock_min_mhz = p.mem_clock_min_mhz.min(Some(mhz)).or(Some(mhz));
                p.mem_clock_max_mhz = p.mem_clock_max_mhz.max(Some(mhz));
            }
            None => p.mem_clock_failed += 1,
        }
    }

    fn stop_reason(&self) -> Option<String> {
        self.rig.heat.stop_reason()
    }

    fn reaped(&mut self, steady: bool, queued: bool) {
        if let Some(on_reap) = self.rig.on_reap.as_mut() {
            on_reap(steady, queued);
        }
    }
}

/// A batch the loop queued: its work, whether it is measured and when the host queued it.
struct Queued {
    work: f64,
    steady: bool,
    queued_at: u64,
}

/// The batch loop's state.
struct Run<'s, S: Stage> {
    stage: &'s mut S,
    out: Batches,
    queued: VecDeque<Queued>,
    settle: u64,
    /// The last batch's GPU time, and the shortest measured batch's so far.
    batch_ns: u64,
    shortest_ns: Option<u64>,
    last_done: u64,
}

impl<S: Stage> Run<'_, S> {
    fn enqueue(&mut self) -> Result<()> {
        let at = self.stage.now_ns();
        let steady = at >= self.settle;
        let work = self.stage.queue(steady, self.out.steady)?;
        self.out.steady += usize::from(steady);
        self.queued.push_back(Queued {
            work,
            steady,
            queued_at: at,
        });
        Ok(())
    }

    /// Waits for the oldest queued batch and books it, resizing the next ones when
    /// `queuing`. Returns when the host saw it finish, or `None` with nothing queued.
    fn reap(&mut self, queuing: bool, p: &mut Point) -> Result<Option<u64>> {
        let Some(q) = self.queued.pop_front() else {
            return Ok(None);
        };
        let ms = self.stage.wait_oldest()?;
        if ms.is_finite() && ms > 0.0 {
            self.batch_ns = (ms * 1e6) as u64;
            if q.steady {
                let shortest = self
                    .shortest_ns
                    .map_or(self.batch_ns, |s| s.min(self.batch_ns));
                self.shortest_ns = Some(shortest);
            }
        }
        let done = self.stage.now_ns();
        self.stage.reaped(q.steady, !self.queued.is_empty());
        let t0 = self.out.timing.host_origin_ns;
        self.out.timing.batches.push(BatchLog {
            steady: q.steady,
            queued_us: us_since(t0, q.queued_at),
            done_us: us_since(t0, done),
            gpu_start_us: None,
            gpu_end_us: None,
        });
        let rate = self.out.record(q.steady, q.work, ms, done, self.last_done);
        if let Some(rate) = rate.filter(|_| queuing) {
            self.stage.resize(rate);
        }
        if q.steady {
            self.stage.watch(p);
        }
        self.last_done = done;
        Ok(Some(done))
    }

    /// Before a drain: books the batches the GPU has finished, which the driver says
    /// without blocking, then queues more until the work still unfinished covers
    /// `DRAIN_COVER` times the longest drain so far, or the pool can hold no more. That
    /// work counts every unfinished batch but the running one at the shortest measured
    /// batch's time, so it never overstates it however the batches' lengths change.
    fn top_up(&mut self, longest_ns: u64, pool: usize, p: &mut Point) -> Result<()> {
        while !self.queued.is_empty() && self.stage.finished(0)? {
            self.reap(true, p)?;
        }
        let need = (DRAIN_COVER * longest_ns as f64) as u64;
        let each = self.shortest_ns.unwrap_or(self.batch_ns);
        while (self.queued.len().saturating_sub(1) as u64).saturating_mul(each) < need {
            if self.queued.len() >= pool.max(QUEUE_DEPTH) {
                self.out.timing.queue_capped = true;
                break;
            }
            self.enqueue()?;
        }
        let depth = self.queued.len();
        self.out.timing.queue_depth = self.out.timing.queue_depth.max(depth);
        Ok(())
    }
}

/// Queues batches for `pace.seconds`, keeping `QUEUE_DEPTH` behind the one running, and
/// drains the counters every `drain_ms` while queuing, so their buffer can't fill. Before a
/// drain it queues enough that the GPU has work through it (`Run::top_up`). It doesn't
/// drain once queuing has stopped: a drain could outlast the last batch and leave the GPU
/// idle inside the counter window.
pub(super) fn run_batches<S: Stage>(stage: &mut S, pace: Pace, p: &mut Point) -> Result<Batches> {
    let t0 = stage.now_ns();
    let mut out = Batches::default();
    out.timing.host_origin_ns = t0;
    let mut run = Run {
        stage,
        out,
        queued: VecDeque::new(),
        settle: t0 + (pace.settle_s * 1e9) as u64,
        batch_ns: (BATCH_MS * 1e6) as u64,
        shortest_ns: None,
        last_done: t0,
    };
    let end = t0 + (pace.seconds * 1e9) as u64;
    let (mut last_drain, mut longest_ns, mut queuing) = (t0, 0, true);
    loop {
        if queuing {
            run.enqueue()?;
        }
        if queuing && run.queued.len() <= QUEUE_DEPTH {
            continue;
        }
        let Some(done) = run.reap(queuing, p)? else {
            return Ok(run.out);
        };
        if queuing && done.saturating_sub(last_drain) >= pace.drain_ms * 1_000_000 {
            run.top_up(longest_ns, pace.pool, p)?;
            let began = run.stage.now_ns();
            run.stage.drain()?;
            let took = run.stage.now_ns().saturating_sub(began);
            longest_ns = longest_ns.max(took);
            run.out.timing.drains.push(Drain {
                start_us: us_since(t0, began),
                duration_us: took / 1000,
            });
            last_drain = done;
        }
        if queuing {
            p.stopped = run.stage.stop_reason();
            queuing = p.stopped.is_none() && done < end;
        }
    }
}

#[cfg(test)]
mod tests;
