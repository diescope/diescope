//! Device-wide GPU counters through CUPTI PM sampling.
//!
//! PM sampling reads hardware counters on a fixed timer for the whole device, from
//! a separate process. It sees every process's kernels and the idle time between
//! them, and needs no injection into the workload. libcupti and libcuda are loaded
//! at runtime so the binary runs on machines without CUDA.
//!
//! Every CUPTI call goes through `call` or `check`, each with its own `// SAFETY:`
//! comment at the call site. After setup, `PmSampler` makes its calls through `Ops`, so
//! tests can replay CUPTI's results without a GPU.

#![deny(unsafe_op_in_unsafe_fn)]

use super::cupti_sys::*;
use super::fixture::{run_limits, Limits, HW_BUFFER_MB};
use crate::collect::{Cadence, Sample};
use crate::env;
use anyhow::{bail, Result};
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::mem::{offset_of, size_of_val, zeroed};
use std::ptr;
use std::sync::Mutex;

/// Zeroed params struct with `structSize` set the way CUPTI's `*_STRUCT_SIZE` macros do.
/// CUPTI reads `structSize` to tell which version of the struct the caller was built
/// against, so these headers work with newer libraries.
macro_rules! params {
    ($t:ident, $last:ident) => {{
        // SAFETY: CUPTI params structs hold only integers, enums generated as newtypes over
        // integers (bindgen's newtype style, cupti/gen.sh), and raw pointers. All zero
        // bits is a valid value for each, and zero is what CUPTI expects in unset fields.
        let mut p: $t = unsafe { zeroed() };
        p.structSize = offset_of!($t, $last) + size_of_val(&p.$last);
        p
    }};
}

mod load;
pub(crate) use load::*;
mod open;
mod ops;
pub(crate) use ops::*;
mod real;
pub(crate) use real::*;

/// The buffers CUPTI keeps pointers into after the call that receives them: `chip_c` and
/// `availability` (host object, from `cuptiProfilerHostInitialize`), `metric_ptrs` and
/// the strings in `metric_names` it points into (host object, from
/// `cuptiProfilerHostConfigAddMetrics`, and sampler object, from
/// `cuptiPmSamplingGetCounterDataSize`), `config` (sampler object, from
/// `cuptiPmSamplingSetConfig`), and `counter_data` (sampler object). Freeing them while an
/// object holds them segfaults inside `libnvperf_host`.
///
/// They are filled in `setup` (`counter_data` on each enable), not changed while an object
/// holds them, and freed only after `Drop` has destroyed both objects. If destroying one
/// fails, they are leaked instead (`PmSampler::fail_closed`).
struct Retained {
    metric_names: Vec<CString>,
    metric_ptrs: Vec<*const c_char>,
    counter_data: Vec<u8>,
    chip_c: CString,
    availability: Vec<u8>,
    config: Vec<u8>,
    /// Lets tests see whether the buffers were freed or leaked: only its drop matters.
    #[cfg(test)]
    #[allow(dead_code)]
    canary: std::rc::Rc<()>,
}

/// Devices whose sampler failed to disable, with the reason. They aren't opened again in
/// this process: the old sampler's state is unknown, and the counters may still be on.
static BROKEN: Mutex<Vec<(usize, String)>> = Mutex::new(Vec::new());

fn broken_reason(device: usize) -> Option<String> {
    let broken = BROKEN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    broken
        .iter()
        .find(|(d, _)| *d == device)
        .map(|(_, r)| r.clone())
}

/// PM sampling on one device.
///
/// A failed disable fails closed: CUPTI may have destroyed the sampler object or not, and
/// may still read the retained buffers. So the object is never passed to CUPTI again, the
/// buffers are leaked rather than freed, and the sampler and its device refuse to sample
/// for the rest of the process, with the reason.
pub(crate) struct PmSampler<O: Ops = Real> {
    ops: O,
    host: HostObject,
    sampler: SamplerObject,
    /// `None` once leaked.
    retained: Option<Retained>,
    /// Why this sampler can't be used, once it can't.
    broken: Option<String>,
    pub(crate) chip: String,
    /// Metrics setup left out because the device can't count them, in the order given.
    pub(crate) left_out: Vec<String>,
    device: usize,
    interval_ns: u64,
    /// Chosen from the chip in `setup`; time until then.
    trigger: Trigger,
    pub(crate) passes: usize,
    running: bool,
    pub(crate) timing_lost: TimingLost,
}

/// Counts of the counter data image filling up, over a sampler's life.
///
/// After a fill most decoded samples are untimed, so the chip source's boundary drop
/// (`counters::Screen`) takes a larger share of the timed ones: one per drain, of as few
/// as the image's 64 samples.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct TimingLost {
    /// Decodes that stopped because the image was full.
    pub(crate) fills: u64,
    /// Samples that came out with no duration, which weigh nothing in any average.
    pub(crate) untimed: u64,
}

impl TimingLost {
    /// A line for reports and records, or `None` when nothing was lost. `room` is the
    /// image's size in samples, when known: whether a fill came from a long stall or a
    /// small image depends on it.
    pub(crate) fn note(&self, room: Option<u32>) -> Option<String> {
        crate::collect::sampler::timing_note(self.fills, self.untimed, room)
    }
}

impl<O: Ops> PmSampler<O> {
    fn with_ops(ops: O, device: usize, interval_ns: u64, retained: Retained) -> Self {
        PmSampler {
            ops,
            host: ptr::null_mut(),
            sampler: ptr::null_mut(),
            retained: Some(retained),
            broken: None,
            timing_lost: TimingLost::default(),
            chip: String::new(),
            left_out: Vec::new(),
            device,
            interval_ns,
            trigger: Trigger::Time { ns: interval_ns },
            passes: 0,
            running: false,
        }
    }

    /// Picks the trigger `chip` supports.
    fn choose_trigger(&mut self) {
        self.trigger = Trigger::for_chip(&self.chip, self.interval_ns);
    }

    /// Whether the time between samples can differ from the interval asked for: on the
    /// sys clock trigger it depends on the clock's real rate.
    pub(crate) fn interval_varies(&self) -> bool {
        matches!(self.trigger, Trigger::SysClock { .. })
    }

    /// Errors with the reason once the sampler can't be used: its own disable failed, or
    /// another sampler's on the same device did. PM sampling is device-wide, so either
    /// leaves the device in a state nothing should sample on.
    fn usable(&self) -> Result<()> {
        match self.broken.clone().or_else(|| broken_reason(self.device)) {
            Some(why) => bail!("{why}"),
            None => Ok(()),
        }
    }

    /// After CUPTI failed to destroy an object: leaks the buffers it may still read, and
    /// marks this sampler and its device unusable for the rest of the process.
    fn fail_closed(&mut self, error: &anyhow::Error) {
        // Deliberately leaked: CUPTI may still hold pointers into these. Nobody frees them;
        // the OS reclaims them when the process exits. It's a few hundred KB, once, and
        // only after a CUPTI error.
        if let Some(r) = self.retained.take() {
            std::mem::forget(r);
        }
        let why = format!(
            "chip counters off for the rest of this process after a CUPTI failure; the \
             hardware counters may still be on: {error:#}"
        );
        BROKEN
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push((self.device, why.clone()));
        self.broken = Some(why);
    }

    /// Enables PM sampling on the device. The host object and config image stay set up.
    /// If configuring the new sampler fails, it's disabled again, so a later call starts
    /// clean; if that fails too, the sampler fails closed.
    pub(crate) fn enable(&mut self) -> Result<()> {
        self.usable()?;
        if !self.sampler.is_null() {
            return Ok(());
        }
        self.sampler = self.ops.enable(self.device)?;
        let configured = self.configure();
        if configured.is_err() {
            // The configure error is the one worth reporting.
            let _ = self.disable();
        }
        configured
    }

    /// Configures a newly enabled sampler and sizes its counter data image.
    fn configure(&mut self) -> Result<()> {
        let Some(r) = self.retained.as_mut() else {
            bail!("PM sampler state was released");
        };
        // SAFETY: `sampler` was just enabled. `config` and `metric_ptrs` are retained
        // (see `Retained`).
        unsafe { self.ops.set_config(self.sampler, &r.config, self.trigger)? };
        // SAFETY: as above.
        let size = unsafe {
            self.ops
                .counter_data_size(self.sampler, &mut r.metric_ptrs)?
        };
        // The old image belonged to a sampler already destroyed, so it can go.
        r.counter_data = vec![0u8; size];
        // SAFETY: as above; `counter_data` is retained.
        unsafe {
            self.ops
                .init_counter_data(self.sampler, &mut r.counter_data)
        }
    }

    /// Releases PM sampling on the device, so the counters are fully off. The sampler
    /// object is never passed to CUPTI again, whatever disable returns. If it fails, the
    /// sampler fails closed.
    pub(crate) fn disable(&mut self) -> Result<()> {
        // Disabling is what turns the counters off, so it's tried even if stopping
        // failed. The stop error comes first, since it came first.
        let stopped = self.stop();
        if self.sampler.is_null() {
            return stopped;
        }
        let sampler = std::mem::replace(&mut self.sampler, ptr::null_mut());
        self.running = false;
        // SAFETY: `sampler` is live and, having just been taken out of `self`, is passed
        // to disable this once.
        let disabled = unsafe { self.ops.disable(sampler) };
        if let Err(e) = &disabled {
            self.fail_closed(e);
        }
        stopped.and(disabled)
    }

    pub(crate) fn start(&mut self) -> Result<()> {
        self.usable()?;
        if self.sampler.is_null() {
            bail!("PM sampling isn't enabled");
        }
        // SAFETY: `sampler` is live, checked above.
        unsafe { self.ops.start(self.sampler)? };
        self.running = true;
        Ok(())
    }

    /// Stops sampling. Sampling counts as running until CUPTI confirms the stop, so a
    /// failed stop is retried by the next call. Unlike disable, stop leaves the object in
    /// place.
    pub(crate) fn stop(&mut self) -> Result<()> {
        if !self.running || self.sampler.is_null() {
            return Ok(());
        }
        // SAFETY: `sampler` is live, checked above.
        unsafe { self.ops.stop(self.sampler)? };
        self.running = false;
        Ok(())
    }

    /// Decode everything in the hardware buffer and append the completed samples to `out`.
    pub(crate) fn drain(&mut self, out: &mut Vec<Sample>) -> Result<()> {
        if self.sampler.is_null() {
            return Ok(());
        }
        let Some(r) = self.retained.as_mut() else {
            bail!("PM sampler state was released");
        };
        loop {
            // SAFETY: `sampler` is live, checked above; `counter_data` was initialized
            // for it.
            let decoded = match unsafe { self.ops.decode(self.sampler, &mut r.counter_data) } {
                Ok(d) => d,
                // With the KEEP_OLDEST buffer mode set in `configure`, CUPTI reports a
                // full hardware buffer as decode failing with OUT_OF_MEMORY, not as the
                // overflow flag (CUPTI PM sampling API docs). Both are the same loss.
                Err(e) if failed_with(&e, CUptiResult::CUPTI_ERROR_OUT_OF_MEMORY) => Decoded {
                    overflow: true,
                    full: false,
                },
                Err(e) => return Err(e),
            };
            if decoded.overflow {
                // Reset first, so a later drain doesn't decode into this image.
                // SAFETY: as for decode.
                let reset = unsafe {
                    self.ops
                        .init_counter_data(self.sampler, &mut r.counter_data)
                };
                let lost = OVERFLOWED;
                match reset {
                    Ok(()) => bail!("{lost}"),
                    Err(e) => bail!("{lost}, and resetting the counter data failed: {e:#}"),
                }
            }
            for i in 0..self.ops.completed(&r.counter_data)? {
                // SAFETY: `sampler` and `host` are live, and `i` is below the completed
                // count.
                let s = unsafe {
                    self.ops
                        .sample(self.sampler, self.host, &r.counter_data, i, &r.metric_ptrs)?
                };
                if s.start_ns == s.end_ns {
                    self.timing_lost.untimed += 1;
                }
                out.push(s);
            }
            // SAFETY: as for decode.
            unsafe {
                self.ops
                    .init_counter_data(self.sampler, &mut r.counter_data)?
            };
            if !decoded.full {
                return Ok(());
            }
            // The image filled before the hardware buffer was empty. On an RTX 5070 Ti laptop
            // (driver 610.57.04) most samples decoded after this come back with no duration, so
            // they count for nothing (testdata/cupti/README.md). It happens when drains
            // stall for longer than the image holds (`image_samples`).
            self.timing_lost.fills += 1;
        }
    }
}

impl<O: Ops> Drop for PmSampler<O> {
    fn drop(&mut self) {
        // Errors can't be reported from here. A failed disable fails closed.
        let _ = self.disable();
        if self.broken.is_some() {
            // Fail closed: leave the host object alone too, with the buffers it holds.
            return;
        }
        let host = std::mem::replace(&mut self.host, ptr::null_mut());
        if host.is_null() {
            return;
        }
        // SAFETY: `host` is the live host object, taken out of `self`, so passed to
        // deinitialize this once. The buffers it retained are freed only after this, when
        // the fields drop.
        if let Err(e) = unsafe { self.ops.host_deinit(host) } {
            self.fail_closed(&e);
        }
        // The profiler stays up for the other samplers and any later one; see
        // `PROFILER`.
    }
}

#[cfg(test)]
pub(super) mod tests;
