//! AMD chip counters: rocprofiler-sdk's device counting service, in the sampler child
//! (`diescope sampler`). It registers as a tool before HSA starts, builds one counter
//! config for the table's set, starts a context, and reads the cumulative counts on a
//! timer, differencing each read against the one before (`counting`).
//!
//! The SDK takes a tool once per process, so disabling only stops the context; the
//! counters are released when the child exits, and a new source is a new child. Device
//! counting needs `CAP_PERFMON` or root.

use self::counting::{steady_ms, Counting, Ctl, SdkCounting, Shared, Slot, State, STUCK_MS};
use self::sdk::{check, load, sdk, supported, CONFIG};
use super::chips::Chip;
use super::location;
use super::units::{COUNTERS, DIAGNOSTICS, UNITS};
use crate::collect::sampler::Served;
use crate::collect::{ChipSource, Sample};
use anyhow::{bail, Result};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

mod calibrate;
mod counting;
mod sdk;

#[allow(unused_imports)]
pub(crate) use calibrate::{calibrate_layout, open_calibrate};

pub(crate) use sdk::probe as sdk_version;

/// The HBM unit's reader, and the note saying where its readings come from.
pub(crate) struct Hbm {
    pub(crate) read: Box<dyn Fn() -> Result<f64, String> + Send + Sync>,
    /// Called when sampling starts a new epoch, so a reading doesn't span the pause.
    pub(crate) restart: Box<dyn Fn() + Send + Sync>,
    pub(crate) note: &'static str,
}

/// The chip source the child serves.
pub(crate) struct RocprofChip {
    shared: Arc<Shared>,
    chip: String,
    version: String,
    interval: Duration,
    hbm_note: &'static str,
    started: bool,
}

impl RocprofChip {
    /// Opens device counting on the `chip` at `bus_id`, with `cus` compute units,
    /// sampling every `interval`. `hbm` reads amd-smi's HBM utilization, the memory unit.
    pub(crate) fn open(
        bus_id: &str,
        chip: &'static Chip,
        cus: f64,
        interval: Duration,
        hbm: Hbm,
    ) -> Result<Self> {
        Self::open_counted(bus_id, chip, cus, interval, hbm, Vec::new())
    }

    /// `open`, with each sample also carrying the increase of the `COUNTERS` at `counts`.
    fn open_counted(
        bus_id: &str,
        chip: &'static Chip,
        cus: f64,
        interval: Duration,
        hbm: Hbm,
        counts: Vec<usize>,
    ) -> Result<Self> {
        let (domain, loc) = location(bus_id)?;
        let (agent, ctx, version) = load(domain, loc, bus_id, chip)?;
        let s = sdk();
        let all = supported(s, agent)?;
        let mut ids = Vec::new();
        let mut slots = Vec::new();
        let mut records = 0u64;
        for (at, want) in COUNTERS.iter().enumerate() {
            let Some((_, id, instances)) = all.iter().find(|(name, _, _)| name == want) else {
                bail!("{want} isn't a counter on this GPU");
            };
            ids.push(*id);
            slots.push(Slot {
                id: *id,
                at,
                instances: *instances,
            });
            records += instances;
        }
        let mut cfg = 0u64;
        // SAFETY: `ids` holds the counter IDs; one handle is written.
        check(
            s,
            unsafe { (s.create_config)(agent, ids.as_ptr(), ids.len(), &raw mut cfg) },
            "rocprofiler_create_counter_config",
        )?;
        CONFIG.store(cfg, Ordering::SeqCst);
        let counting = Box::new(SdkCounting {
            sdk: s,
            ctx,
            records: records as usize,
            retry_wait: Duration::from_millis(20),
        });
        Ok(Self::with_counts(
            counting, slots, cus, hbm, chip, version, interval, counts,
        ))
    }

    #[cfg(test)]
    fn with(
        counting: Box<dyn Counting>,
        slots: Vec<Slot>,
        cus: f64,
        hbm: Hbm,
        chip: &'static Chip,
        version: String,
        interval: Duration,
    ) -> Self {
        Self::with_counts(
            counting,
            slots,
            cus,
            hbm,
            chip,
            version,
            interval,
            Vec::new(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn with_counts(
        counting: Box<dyn Counting>,
        slots: Vec<Slot>,
        cus: f64,
        hbm: Hbm,
        chip: &'static Chip,
        version: String,
        interval: Duration,
        counts: Vec<usize>,
    ) -> Self {
        RocprofChip {
            shared: Arc::new(Shared {
                counting,
                ctl: Mutex::new(Ctl {
                    on: false,
                    epoch: 0,
                }),
                slots,
                cus,
                chip,
                counts,
                hbm: hbm.read,
                hbm_restart: hbm.restart,
                state: Mutex::new(State::default()),
                failed: Mutex::new(None),
                call_started_ms: AtomicI64::new(-1),
            }),
            chip: chip.target.to_string(),
            version,
            interval,
            hbm_note: hbm.note,
            started: false,
        }
    }

    fn spawn_threads(&self) {
        let shared = Arc::clone(&self.shared);
        let interval = self.interval;
        std::thread::spawn(move || {
            let t0 = Instant::now();
            let mut n = 0u64;
            loop {
                n += 1;
                let next = interval.saturating_mul(n.min(u32::MAX as u64) as u32);
                if let Some(wait) = next.checked_sub(t0.elapsed()) {
                    std::thread::sleep(wait);
                }
                if shared.tick(n).is_err() {
                    let _ = shared.stop();
                }
            }
        });
        let shared = Arc::clone(&self.shared);
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_millis(100));
            let t = shared.call_started_ms.load(Ordering::SeqCst);
            if t >= 0 && steady_ms() - t > STUCK_MS {
                eprintln!(
                    "diescope: an AMD counter or amd-smi read has been stuck for over 5 s; \
                     the sampler exits"
                );
                std::process::exit(3);
            }
        });
    }

    /// The sampling thread's read failure, once: it is recorded under the control lock
    /// that `stop` takes, so a stop before any drain still sees it.
    fn failure(&self) -> Result<()> {
        let failed = (self.shared.failed.lock())
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        match failed {
            Some(e) => bail!("{e}"),
            None => Ok(()),
        }
    }

    fn take_pending(&self, out: &mut Vec<Sample>) {
        let mut st = self
            .shared
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        out.append(&mut st.pending);
    }
}

impl ChipSource for RocprofChip {
    fn label(&self) -> &'static str {
        super::units::CHIP_LABEL
    }

    fn chip(&self) -> &str {
        &self.chip
    }

    /// Paused and disabled both stop the context: the SDK keeps the tool for the
    /// process, so the counters are released only when the child exits.
    fn set(&mut self, on: bool, _disable: bool, out: &mut Vec<Sample>) -> Result<()> {
        if on {
            if !self.started {
                self.started = true;
                self.spawn_threads();
            }
            return self.shared.start();
        }
        let stopped = self.shared.stop();
        self.take_pending(out);
        stopped?;
        self.failure()
    }

    fn drain(&mut self, out: &mut Vec<Sample>) -> Result<()> {
        self.take_pending(out);
        self.failure()
    }
}

impl Served for RocprofChip {
    fn values(&self) -> usize {
        UNITS.len() + DIAGNOSTICS.len() + self.shared.counts.len()
    }

    fn room(&self) -> Option<u32> {
        None
    }

    fn static_notes(&self) -> Vec<String> {
        vec![
            format!(
                "rocprofiler-sdk {} device counting: cumulative reads every {} ms, \
                 differenced; a sample's edges are each read's midpoint",
                self.version,
                self.interval.as_millis()
            ),
            "Samples where a unit the CUs drive reads over 100% while the CUs are idle are \
             dropped as glitches, and counted"
                .into(),
            self.hbm_note.into(),
        ]
    }

    fn take_timing(&mut self) -> (u64, u64) {
        (0, 0)
    }

    fn take_noted(&mut self) -> Vec<(String, u64, bool)> {
        let mut st = self
            .shared
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let glitches = std::mem::take(&mut st.dropped);
        let mut out: Vec<(String, u64, bool)> = std::mem::take(&mut st.unread)
            .into_iter()
            .map(|(why, n)| (format!("dropped without an HBM reading: {why}"), n, true))
            .collect();
        if glitches > 0 {
            out.push((
                "dropped as glitches: a unit read over 100% while the CUs were idle".into(),
                glitches,
                true,
            ));
        }
        out
    }
}

#[cfg(test)]
pub(crate) mod tests;
