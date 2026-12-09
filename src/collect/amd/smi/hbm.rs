//! The HBM unit's reader: the firmware's accumulator where this library's layout is
//! checked, else `umc_activity`.

use super::{
    EngineUsage, Handle, Smi, Status, METRICS_ACC_COUNTER, METRICS_BUFFER, METRICS_MEM_ACC,
    NA_PERCENT, SUCCESS,
};
use std::ffi::c_void;
use std::sync::Mutex;

/// HBM utilization over the time between two accumulator reads: the firmware adds the
/// percent once a tick, so the sum's increase over the ticks' is the interval's mean. No
/// mean without a tick between them, or for one no tick can give, over 100% plus one
/// tick's rounding, which is what a sum stepping backwards looks like once it wraps. The
/// sum is 32 bits and wraps.
pub(crate) fn accumulated(before: (u32, u64), after: (u32, u64)) -> Result<f64, HbmMiss> {
    let ticks = (after.1.checked_sub(before.1))
        .filter(|t| *t > 0)
        .ok_or(HbmMiss::NoTick)?;
    let mean = after.0.wrapping_sub(before.0) as f64 / ticks as f64;
    if mean > 100.0 + 1.0 / ticks as f64 {
        return Err(HbmMiss::OverBound);
    }
    Ok(mean)
}

/// One step of the accumulator: `now` against the reading before it, which `now` then
/// replaces. A failed read clears the baseline, so the next one has none to difference
/// rather than a mean over two samples.
pub(super) fn step(
    last: &mut Option<(u32, u64)>,
    now: Result<(u32, u64), HbmMiss>,
) -> Result<f64, HbmMiss> {
    let before = std::mem::replace(last, now.ok());
    let now = now?;
    accumulated(before.ok_or(HbmMiss::NoBaseline)?, now)
}

/// Why an HBM read gave no value, for the notes' count of samples dropped for it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum HbmMiss {
    ReadFailed(Status),
    Unavailable,
    NoTick,
    OverBound,
    NoBaseline,
    NoLayout,
}

impl HbmMiss {
    fn why(self, status_name: impl Fn(Status) -> String) -> String {
        match self {
            HbmMiss::ReadFailed(s) => {
                format!("HBM read failed with amd-smi status {}", status_name(s))
            }
            HbmMiss::Unavailable => "HBM marked unavailable by amd-smi".into(),
            HbmMiss::NoTick => "HBM accumulator didn't tick".into(),
            HbmMiss::OverBound => "HBM read over 100%".into(),
            HbmMiss::NoBaseline => "HBM had no earlier reading to compare".into(),
            HbmMiss::NoLayout => "HBM had no known metrics layout".into(),
        }
    }
}

/// Where the HBM unit's readings come from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum HbmSource {
    /// The firmware's accumulator: each sample's own mean.
    Accumulator,
    /// `umc_activity`: a running average at the sample's end, about 100 ms long.
    Umc,
    /// `umc_activity`, because this library version's metrics layout isn't checked.
    UmcUntested,
}

impl Smi {
    /// amd-smi's HBM activity (`umc_activity`), a percent, or why there's none.
    pub(super) fn umc_activity(&self, h: Handle) -> Result<f64, HbmMiss> {
        let _calls = self
            .calls
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // SAFETY: `h` is amd-smi's handle; the out struct is a local.
        let mut u: EngineUsage = unsafe { std::mem::zeroed() };
        let status = unsafe { (self.activity)(h, &raw mut u) };
        if status != SUCCESS {
            return Err(HbmMiss::ReadFailed(status));
        }
        match u.umc_activity {
            NA_PERCENT | u32::MAX => Err(HbmMiss::Unavailable),
            v if v > 100 => Err(HbmMiss::OverBound),
            v => Ok(v as f64),
        }
    }

    /// The firmware's HBM accumulator and its tick count, from `amdsmi_gpu_metrics_t`.
    pub(super) fn hbm_accumulator(&self, h: Handle) -> Result<(u32, u64), HbmMiss> {
        let metrics = (self.metrics)
            .filter(|_| self.metrics_layout_known())
            .ok_or(HbmMiss::NoLayout)?;
        let _calls = self
            .calls
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut buf = [0u64; METRICS_BUFFER / 8];
        let base = buf.as_mut_ptr() as *mut u8;
        // SAFETY: zeroed, 8-aligned buffer larger than the struct; lock held.
        let status = unsafe { metrics(h, base as *mut c_void) };
        if status != SUCCESS {
            return Err(HbmMiss::ReadFailed(status));
        }
        // SAFETY: both fields lie inside the buffer; reads are unaligned-safe.
        let (acc, ticks) = unsafe {
            (
                (base.add(METRICS_MEM_ACC) as *const u32).read_unaligned(),
                (base.add(METRICS_ACC_COUNTER) as *const u64).read_unaligned(),
            )
        };
        endpoint(acc, ticks)
    }
}

/// An accumulator reading, unless amd-smi marked it unavailable with all ones.
pub(crate) fn endpoint(acc: u32, ticks: u64) -> Result<(u32, u64), HbmMiss> {
    if acc == u32::MAX || ticks == u64::MAX {
        return Err(HbmMiss::Unavailable);
    }
    Ok((acc, ticks))
}

/// Reads HBM utilization for one GPU, for the chip source's sampling thread: each read
/// gives the mean since the one before (the accumulator), or the running average now
/// (`umc_activity`, where the accumulator can't be read).
pub(crate) struct HbmReader {
    smi: &'static Smi,
    /// The handle as a number, so the reader is Send: `Smi` keeps its handles for the
    /// process.
    h: usize,
    source: HbmSource,
    last: Mutex<Option<(u32, u64)>>,
}

impl HbmReader {
    pub(crate) fn source(&self) -> HbmSource {
        self.source
    }

    /// Forgets the reading the next mean would be taken from, so the first read after a
    /// pause has no baseline to difference against, rather than a mean over the pause.
    pub(crate) fn restart(&self) {
        *self
            .last
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    }

    /// The accumulator and its tick count now, whichever source the reader uses: the
    /// endpoints a load's HBM reading is taken between.
    pub(crate) fn accumulator(&self) -> Result<(u32, u64), String> {
        let now = self.smi.hbm_accumulator(self.h as Handle);
        now.map_err(|m| m.why(|s| self.smi.status_name(s)))
    }

    /// HBM utilization in percent, or why there's none.
    pub(crate) fn read(&self) -> Result<f64, String> {
        let h = self.h as Handle;
        let got = match self.source {
            HbmSource::Umc | HbmSource::UmcUntested => self.smi.umc_activity(h),
            HbmSource::Accumulator => {
                let now = self.smi.hbm_accumulator(h);
                let mut last = self
                    .last
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                step(&mut last, now)
            }
        };
        got.map_err(|m| m.why(|s| self.smi.status_name(s)))
    }
}

/// An HBM reader for the GPU at `index`: the accumulator when this library's layout is
/// known and the GPU answers, else `umc_activity` when it answers. `None` when neither does.
pub(crate) fn hbm_reader(smi: &'static Smi, index: u32) -> Option<HbmReader> {
    let h = smi.gpus.get(index as usize)?.1;
    let source = if smi.hbm_accumulator(h).is_ok() {
        HbmSource::Accumulator
    } else if smi.umc_activity(h).is_ok() {
        if smi.metrics.is_some() && !super::metrics_layout_tested(smi.lib_version) {
            HbmSource::UmcUntested
        } else {
            HbmSource::Umc
        }
    } else {
        return None;
    };
    Some(HbmReader {
        smi,
        h: h as usize,
        source,
        last: Mutex::new(None),
    })
}

#[cfg(test)]
mod tests;
