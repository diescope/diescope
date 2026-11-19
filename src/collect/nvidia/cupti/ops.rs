use super::*;

pub(crate) type SamplerObject = *mut CUpti_PmSampling_Object;
pub(crate) type HostObject = *mut CUpti_Profiler_Host_Object;

/// What one decode left in the counter data image.
pub(crate) struct Decoded {
    /// The hardware buffer overflowed, so samples were lost.
    pub(super) overflow: bool,
    /// The image filled up before the hardware buffer was empty, so decode again.
    pub(super) full: bool,
}

/// The CUPTI calls a `PmSampler` makes after setup. They are what its state depends on,
/// so tests replay their results with a fake instead of a GPU.
///
/// # Safety
///
/// For every method taking one: `sampler` must come from `enable` and not have been
/// passed to `disable` yet, and `host` must be the live host object from setup. Buffers
/// CUPTI retains (see `PmSampler`) must outlive the object that retains them.
pub(crate) trait Ops {
    /// Enables PM sampling on `device` and returns the new sampler object.
    fn enable(&self, device: usize) -> Result<SamplerObject>;

    /// Retains `config`.
    unsafe fn set_config(
        &self,
        sampler: SamplerObject,
        config: &[u8],
        trigger: Trigger,
    ) -> Result<()>;

    /// The counter data image size for `metrics`. Retains `metrics`.
    unsafe fn counter_data_size(
        &self,
        sampler: SamplerObject,
        metrics: &mut [*const c_char],
    ) -> Result<usize>;

    unsafe fn init_counter_data(&self, sampler: SamplerObject, data: &mut [u8]) -> Result<()>;

    unsafe fn start(&self, sampler: SamplerObject) -> Result<()>;

    unsafe fn stop(&self, sampler: SamplerObject) -> Result<()>;

    /// Destroys `sampler`. NVIDIA documents disable as destroying the object, and says
    /// nothing of its state when disable fails, so `sampler` must never be passed to
    /// CUPTI again either way.
    unsafe fn disable(&self, sampler: SamplerObject) -> Result<()>;

    unsafe fn decode(&self, sampler: SamplerObject, data: &mut [u8]) -> Result<Decoded>;

    /// Samples completed in a decoded image.
    fn completed(&self, data: &[u8]) -> Result<usize>;

    /// Sample `index` of a decoded image, which must be below `completed`.
    unsafe fn sample(
        &self,
        sampler: SamplerObject,
        host: HostObject,
        data: &[u8],
        index: usize,
        metrics: &[*const c_char],
    ) -> Result<Sample>;

    /// Destroys `host`. As with `disable`, never passed to CUPTI again either way.
    unsafe fn host_deinit(&self, host: HostObject) -> Result<()>;
}

pub(crate) fn decoded(overflow: u8, stop_reason: CUpti_PmSampling_DecodeStopReason) -> Decoded {
    Decoded {
        overflow: overflow != 0,
        full: stop_reason
            == CUpti_PmSampling_DecodeStopReason::CUPTI_PM_SAMPLING_DECODE_STOP_REASON_COUNTER_DATA_FULL,
    }
}

/// Why a drain failed when the hardware buffer overflowed, with the setting that raises
/// it, since the fix is a larger buffer.
pub(super) const OVERFLOWED: &str = "PM sampling hardware buffer overflowed; samples were lost \
    (a larger buffer may help: set DIESCOPE_CUPTI_HW_BUFFER_MB)";

/// Drain periods the counter data image holds, so one late drain doesn't fill it.
/// Chosen, not measured.
pub(super) const IMAGE_DRAIN_PERIODS: u64 = 3;
/// The fewest and most samples it holds. 4096 was the fixed size before (about 112 MB
/// on GB205 with eight metrics).
pub(super) const IMAGE_MIN_SAMPLES: u64 = 64;
pub(super) const IMAGE_MAX_SAMPLES: u64 = 4096;

/// How many samples the counter data image should hold for `cadence`:
/// `IMAGE_DRAIN_PERIODS` drains' worth, and at least the caller's `hold_ms`, within the
/// floor and ceiling. A drain that stalls longer fills it, which the sampler counts and
/// notes (`TimingLost`).
pub(crate) fn image_samples(cadence: Cadence) -> u32 {
    let interval = cadence.interval_ms.max(1);
    let per_drains = IMAGE_DRAIN_PERIODS
        .saturating_mul(cadence.drain_ms)
        .div_ceil(interval);
    let per_hold = cadence.hold_ms.div_ceil(interval);
    // Within u32 by the ceiling.
    per_drains
        .max(per_hold)
        .clamp(IMAGE_MIN_SAMPLES, IMAGE_MAX_SAMPLES) as u32
}

/// When CUPTI takes a sample.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Trigger {
    /// Every `ns` nanoseconds, from a fixed-frequency source.
    Time { ns: u64 },
    /// Every `clocks` cycles of the GPU's sys clock.
    SysClock { clocks: u64 },
}

/// The sys clock rate assumed when turning an interval into sys clocks. CUPTI doesn't
/// report the rate. Assuming it high means a slower real clock makes samples longer,
/// never more frequent than the counter data image is sized for (`image_samples`), so
/// the image can't overfill. Each sample's start and end still come from its own
/// timestamps, so no time is miscounted.
pub(super) const SYSCLK_HZ_ASSUMED: u64 = 2_000_000_000;

impl Trigger {
    /// The trigger `chip` supports, for samples every `interval_ns`. CUPTI's header says
    /// the time trigger is not supported on Turing or GA100 (`cupti_pmsampling.h`), and
    /// GA100 returns `CUPTI_ERROR_NOT_SUPPORTED` for it, so those use the sys clock.
    pub(super) fn for_chip(chip: &str, interval_ns: u64) -> Trigger {
        if chip.starts_with("TU") || chip == "GA100" {
            let clocks = u128::from(interval_ns) * u128::from(SYSCLK_HZ_ASSUMED) / 1_000_000_000;
            Trigger::SysClock {
                clocks: u64::try_from(clocks).unwrap_or(u64::MAX).max(1),
            }
        } else {
            Trigger::Time { ns: interval_ns }
        }
    }

    /// A note for readers when CUPTI samples on the sys clock, whose interval is only
    /// approximate in time.
    pub(crate) fn note(&self) -> Option<String> {
        match *self {
            Trigger::Time { .. } => None,
            Trigger::SysClock { clocks } => {
                let ms = clocks as f64 * 1e3 / SYSCLK_HZ_ASSUMED as f64;
                let ghz = SYSCLK_HZ_ASSUMED as f64 / 1e9;
                Some(format!(
                    "CUPTI samples on the GPU's sys clock on this chip, because Turing and \
                     GA100 can't sample on a timer. It samples every {clocks} sys clocks, \
                     about {ms} ms if the sys clock runs at the assumed {ghz} GHz. Each \
                     sample's length comes from its own timestamps."
                ))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turing_and_ga100_sample_on_the_sys_clock() {
        for chip in ["TU102", "TU104", "TU117", "GA100"] {
            assert!(
                matches!(
                    Trigger::for_chip(chip, 10_000_000),
                    Trigger::SysClock { .. }
                ),
                "{chip}"
            );
        }
        for chip in ["GA102", "GA107", "AD102", "GH100", "GB205", ""] {
            assert_eq!(
                Trigger::for_chip(chip, 10_000_000),
                Trigger::Time { ns: 10_000_000 },
                "{chip}"
            );
        }
    }

    /// The image holds three drains of samples, or the caller's hold where that's more,
    /// within a floor and a ceiling.
    #[test]
    fn the_image_holds_three_drains_and_the_callers_hold() {
        let c = |interval_ms, drain_ms, hold_ms| {
            image_samples(Cadence {
                interval_ms,
                drain_ms,
                hold_ms,
            })
        };
        // Three drains: 10 ms samples, a 1 s drain, a 1 s hold.
        assert_eq!(c(10, 1000, 1000), 300);
        // run: 10 ms samples drained every second, holding 10 s. The hold sets it.
        assert_eq!(c(10, 1000, 10_000), 1000);
        // run at 1 ms: the ceiling, about 4 s.
        assert_eq!(c(1, 1000, 10_000), 4096);
        // The floor, and numbers that would overflow.
        assert_eq!(c(1000, 100, 1000), 64);
        assert_eq!(c(10, u64::MAX, 0), 4096);
    }
}
