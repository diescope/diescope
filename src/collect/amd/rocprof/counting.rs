//! The counting service, and the reads and samples built on it.

use super::super::chips::Chip;
use super::super::units::{sample_values, values_over, COUNTERS};
use super::sdk::{
    check, Record, Sdk, COUNTER_FLAG_NONE, ERROR_HSA_NOT_LOADED, SET_STATUS, SUCCESS,
};
use crate::collect::Sample;
use anyhow::{bail, Result};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Starting, stopping, and reading the device counting service: the SDK in the child, a
/// fake in tests.
pub(super) trait Counting: Send + Sync {
    fn start(&self) -> Result<()>;
    fn stop(&self) -> Result<()>;
    /// One cumulative read: each record's counter ID and value.
    fn read(&self, n: u64) -> Result<Vec<(u64, f64)>>;
}

/// The SDK's context, configured in `init_tool`.
pub(super) struct SdkCounting {
    pub(super) sdk: &'static Sdk,
    pub(super) ctx: u64,
    pub(super) records: usize,
    pub(super) retry_wait: Duration,
}

impl Counting for SdkCounting {
    fn start(&self) -> Result<()> {
        let s = self.sdk;
        // HSA may still be starting in the SDK; it says so with HSA_NOT_LOADED.
        for i in 0.. {
            SET_STATUS.store(SUCCESS, Ordering::SeqCst);
            let st = unsafe { (s.start_context)(self.ctx) };
            if st == SUCCESS {
                break;
            }
            unsafe { (s.stop_context)(self.ctx) };
            if st != ERROR_HSA_NOT_LOADED || i == 100 {
                check(s, st, "rocprofiler_start_context")?;
            }
            std::thread::sleep(self.retry_wait);
        }
        let set = SET_STATUS.load(Ordering::SeqCst);
        if set != SUCCESS {
            unsafe { (s.stop_context)(self.ctx) };
            check(s, set, "setting the counter config at start")?;
        }
        Ok(())
    }

    fn stop(&self) -> Result<()> {
        check(
            self.sdk,
            unsafe { (self.sdk.stop_context)(self.ctx) },
            "rocprofiler_stop_context",
        )
    }

    fn read(&self, n: u64) -> Result<Vec<(u64, f64)>> {
        let s = self.sdk;
        let mut out = vec![
            Record {
                id: 0,
                counter_value: 0.0,
                rest: [0; 3]
            };
            self.records
        ];
        let mut count = out.len();
        let st = unsafe {
            (s.sample)(
                self.ctx,
                n,
                COUNTER_FLAG_NONE,
                out.as_mut_ptr(),
                &raw mut count,
            )
        };
        check(s, st, "rocprofiler_sample_device_counting_service")?;
        if count == 0 {
            bail!("a counter read returned no records");
        }
        let mut got = Vec::with_capacity(count);
        for r in &out[..count.min(out.len())] {
            let mut id = 0u64;
            check(
                s,
                unsafe { (s.record_counter_id)(r.id, &raw mut id) },
                "rocprofiler_query_record_counter_id",
            )?;
            got.push((id, r.counter_value));
        }
        Ok(got)
    }
}

/// One cumulative read: each counter's total over its instances since `start_context`,
/// in `COUNTERS` order, and the read's
/// midpoint, on the wall clock (a sample's edges) and on a monotonic one (its length, for
/// rates, which a wall-clock step mustn't stretch).
pub(super) struct Read {
    pub(super) mid_ns: u64,
    pub(super) mono_ns: u64,
    pub(super) totals: Vec<f64>,
}

/// Nanoseconds on a monotonic clock, from the first call in this process.
fn mono_ns() -> u64 {
    static T0: OnceLock<Instant> = OnceLock::new();
    T0.get_or_init(Instant::now).elapsed().as_nanos() as u64
}

/// Whether counting is on, and how many times it has started. Its lock is held across
/// every start, stop, and read, so a stop never lands in the middle of a read, and a read
/// never runs on a stopped context.
pub(super) struct Ctl {
    pub(super) on: bool,
    pub(super) epoch: u64,
}

/// What `read_locked` gives: the read's start (wall and monotonic), how long it took,
/// the counters' totals and the HBM reading.
type Locked = (u64, u64, u64, Vec<f64>, HbmRead);

/// One HBM reading and the wall-clock interval it covers: from the end of the reading
/// before it in the same epoch (the accumulator gives the mean since then) to the end of
/// this one. The first reading of an epoch covers its own call.
#[derive(Clone)]
pub(super) struct HbmRead {
    pub(super) start_ns: u64,
    pub(super) end_ns: u64,
    pub(super) value: Result<f64, String>,
}

/// HBM over `[from, to]`: the readings' values weighted by how long each one's interval
/// overlaps it. The first failed reading that overlaps gives its reason; `None` when no
/// reading overlaps.
pub(super) fn hbm_over(reads: &[&HbmRead], from: u64, to: u64) -> Option<Result<f64, String>> {
    let (mut sum, mut weight) = (0.0, 0.0);
    for r in reads {
        let overlap = r.end_ns.min(to).saturating_sub(r.start_ns.max(from)) as f64;
        if overlap == 0.0 {
            continue;
        }
        match &r.value {
            Ok(v) => {
                sum += v * overlap;
                weight += overlap;
            }
            Err(why) => return Some(Err(why.clone())),
        }
    }
    (weight > 0.0).then(|| Ok(sum / weight))
}

/// A counter the read asks for: its ID, its place in `COUNTERS`, and the instances a
/// read returns for it.
pub(super) struct Slot {
    pub(super) id: u64,
    pub(super) at: usize,
    pub(super) instances: u64,
}

/// What the sampling thread and the request loop share.
pub(super) struct Shared {
    pub(super) counting: Box<dyn Counting>,
    pub(super) ctl: Mutex<Ctl>,
    /// Counter ID to its slot in `COUNTERS`.
    pub(super) slots: Vec<Slot>,
    /// The GPU's CUs, which the per-CU peaks multiply.
    pub(super) cus: f64,
    pub(super) chip: &'static Chip,
    /// Positions in `COUNTERS` whose increase each sample carries after its values.
    pub(super) counts: Vec<usize>,
    /// amd-smi's HBM activity now: the memory unit, read with every sample.
    pub(super) hbm: Box<dyn Fn() -> Result<f64, String> + Send + Sync>,
    /// Starts HBM's next reading afresh, called as each epoch begins.
    pub(super) hbm_restart: Box<dyn Fn() + Send + Sync>,
    pub(super) state: Mutex<State>,
    /// Why the last read failed, set under the control lock so a stop sees it.
    pub(super) failed: Mutex<Option<String>>,
    /// Steady-clock ms when a read began; -1 when none is in progress.
    pub(super) call_started_ms: AtomicI64,
}

#[derive(Default)]
pub(super) struct State {
    last: Option<(u64, Read)>,
    last_hbm: Option<(u64, HbmRead)>,
    pub(super) pending: Vec<Sample>,
    /// Glitch samples dropped since the last `take_dropped` (`sample_values`), and
    /// samples dropped because HBM couldn't be read.
    pub(super) dropped: u64,
    pub(super) unread: std::collections::BTreeMap<String, u64>,
}

/// A read stuck this long means the SDK is hung waiting on the GPU, which it does with
/// no timeout; the child exits, and the parent says so.
pub(super) const STUCK_MS: i64 = 5000;

pub(super) fn steady_ms() -> i64 {
    static T0: OnceLock<Instant> = OnceLock::new();
    T0.get_or_init(Instant::now).elapsed().as_millis() as i64
}

/// Said when every counter reads zero.
pub(super) const NO_PERMISSION: &str = "rocprofiler-sdk device counting read zero on \
    every counter: it needs SYS_PERFMON (CAP_PERFMON) or root";

/// Whether a read's totals are all zero. A GPU counting with the permission has a clock
/// counter above zero even idle; without it the counters read zero.
pub(super) fn no_counters(totals: &[f64]) -> bool {
    totals.iter().all(|t| *t == 0.0)
}

impl Shared {
    /// Each counter's total over its instances, in `COUNTERS` order. A read that lacks
    /// an instance of a counter would difference into a wrong total, so it is an error
    /// naming each counter and how many of its instances came back.
    fn totals(&self, got: Vec<(u64, f64)>) -> Result<Vec<f64>> {
        let mut totals = vec![0.0; COUNTERS.len()];
        let mut seen = vec![0u64; COUNTERS.len()];
        for (id, value) in got {
            if let Some(s) = self.slots.iter().find(|s| s.id == id) {
                totals[s.at] += value;
                seen[s.at] += 1;
            }
        }
        let short: Vec<String> = (self.slots.iter())
            .filter(|s| seen[s.at] != s.instances)
            .map(|s| format!("{} ({} of {})", COUNTERS[s.at], seen[s.at], s.instances))
            .collect();
        if !short.is_empty() {
            bail!("a counter read was incomplete: {}", short.join(", "));
        }
        Ok(totals)
    }

    pub(super) fn start(&self) -> Result<()> {
        let mut c = self
            .ctl
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if c.on {
            return Ok(());
        }
        self.counting.start()?;
        (self.hbm_restart)();
        c.epoch += 1;
        c.on = true;
        Ok(())
    }

    pub(super) fn stop(&self) -> Result<()> {
        let mut c = self
            .ctl
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !c.on {
            return Ok(());
        }
        c.on = false;
        self.counting.stop()
    }

    /// Takes a read, if counting is on, and books the sample since the last read in this
    /// epoch.
    /// One read and the HBM reading after it, with the control lock held by the caller.
    fn read_locked(&self, n: u64) -> Result<Locked> {
        let (t0, m0) = (crate::time::now_ns(), mono_ns());
        self.call_started_ms.store(steady_ms(), Ordering::SeqCst);
        let got = self.counting.read(n);
        self.call_started_ms.store(-1, Ordering::SeqCst);
        let took = mono_ns().saturating_sub(m0);
        let totals = self.totals(got?)?;
        if no_counters(&totals) {
            bail!("{NO_PERMISSION}");
        }
        self.call_started_ms.store(steady_ms(), Ordering::SeqCst);
        let h0 = crate::time::now_ns();
        let value = (self.hbm)();
        let hbm = HbmRead {
            start_ns: h0,
            end_ns: crate::time::now_ns(),
            value,
        };
        self.call_started_ms.store(-1, Ordering::SeqCst);
        Ok((t0, m0, took, totals, hbm))
    }

    pub(super) fn tick(&self, n: u64) -> Result<()> {
        let c = self
            .ctl
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !c.on {
            return Ok(());
        }
        let epoch = c.epoch;
        let got = self.read_locked(n);
        if let Err(e) = &got {
            *self
                .failed
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(format!("{e:#}"));
        }
        let (t0, m0, took, totals, hbm) = got?;
        let r = Read {
            mid_ns: t0.saturating_add(took / 2),
            mono_ns: m0 + took / 2,
            totals,
        };
        let mut st = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut hbm = hbm;
        let prev = st.last_hbm.take().filter(|(e, _)| *e == epoch).map(|p| p.1);
        if let Some(p) = &prev {
            hbm.start_ns = p.end_ns.min(hbm.start_ns);
        }
        if let Some((e, last)) = &st.last {
            if *e == epoch && r.mid_ns > last.mid_ns && r.mono_ns > last.mono_ns {
                let reads: Vec<&HbmRead> = prev.iter().chain([&hbm]).collect();
                let over = hbm_over(&reads, last.mid_ns, r.mid_ns);
                let value = over.as_ref().and_then(|o| o.as_ref().ok().copied());
                match (
                    over,
                    sample_counted(self.chip, self.cus, last, &r, value, &self.counts),
                ) {
                    (Some(Err(why)), Some(_)) => *st.unread.entry(why).or_default() += 1,
                    (None, Some(_)) => {
                        *st.unread
                            .entry("no HBM reading over the sample".into())
                            .or_default() += 1;
                    }
                    (_, Some(s)) => st.pending.push(s),
                    (_, None) => st.dropped += 1,
                }
            }
        }
        st.last_hbm = Some((epoch, hbm));
        st.last = Some((epoch, r));
        drop(st);
        drop(c);
        Ok(())
    }
}

/// The sample between two cumulative reads: each counter's increase, through the
/// evaluator, with amd-smi's HBM reading as the memory unit (`sample_values`). `None` for
/// a glitch sample.
#[cfg(test)]
pub(super) fn sample_between(cus: f64, a: &Read, b: &Read, hbm: Option<f64>) -> Option<Sample> {
    sample_counted(&super::super::chips::MI300X, cus, a, b, hbm, &[])
}

/// `sample_between`, with the increase of each counter in `counts` (positions in
/// `COUNTERS`) appended to the values, in that order.
pub(super) fn sample_counted(
    chip: &Chip,
    cus: f64,
    a: &Read,
    b: &Read,
    hbm: Option<f64>,
    counts: &[usize],
) -> Option<Sample> {
    let raw: Vec<f64> = b.totals.iter().zip(&a.totals).map(|(y, x)| y - x).collect();
    let span = b.mono_ns.saturating_sub(a.mono_ns);
    let mut values = sample_values(values_over(chip, &raw, cus, span), hbm)?;
    values.extend(counts.iter().map(|i| raw[*i]));
    Some(Sample {
        start_ns: a.mid_ns,
        end_ns: b.mid_ns,
        values,
    })
}

#[cfg(test)]
mod tests;
