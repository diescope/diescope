//! The GPU's temperature and its limit through amd-smi, with the start and stop margins
//! the NVML heat source of `calibrate` holds a load to. Power and throttle state are not
//! read: their structs are not checked for `libamd_smi` 25 and 26.

use super::{Handle, Smi, TempFn, SUCCESS};
use anyhow::{bail, Context, Result};
use std::time::Duration;

/// `AMDSMI_TEMPERATURE_TYPE_HOTSPOT`, and the `amdsmi_temperature_metric_t` values
/// `AMDSMI_TEMP_CURRENT` and `AMDSMI_TEMP_CRITICAL`, from amdsmi.h.
const HOTSPOT: u32 = 1;
const CURRENT: u32 = 0;
const CRITICAL: u32 = 5;

/// Before a load starts, the GPU must be this far under its limit.
const START_MARGIN_C: u32 = 10;
const COOL_WAIT: Duration = Duration::from_secs(60);
/// A load stops when the GPU comes this close to its limit.
const STOP_MARGIN_C: u32 = 5;

/// Readings amd-smi reports for a missing sensor are 0 or huge; none is a die at these.
const PLAUSIBLE_C: std::ops::RangeInclusive<i64> = 1..=200;

/// One reading of the hotspot sensor in amd-smi's terms: a metric's value, or the
/// error with amd-smi's own text. Behind a trait so tests can replay captures.
pub(crate) trait Raw {
    fn metric(&self, metric: u32) -> Result<i64>;
}

/// One GPU's hotspot sensor through `amdsmi_get_temp_metric`.
pub(crate) struct AmdRaw {
    smi: &'static Smi,
    f: TempFn,
    h: Handle,
}

impl Raw for AmdRaw {
    fn metric(&self, metric: u32) -> Result<i64> {
        let _calls = (self.smi.calls)
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut c = 0i64;
        let status = unsafe { (self.f)(self.h, HOTSPOT, metric, &raw mut c) };
        if status != SUCCESS {
            let text = self.smi.status_name(status);
            bail!("amdsmi_get_temp_metric: {text} (amd-smi status {status})");
        }
        Ok(c)
    }
}

/// The temperature and limit of the GPU, in degrees Celsius, each an error naming the
/// input when it cannot be read.
pub(crate) trait Thermal {
    fn current(&self) -> Result<u32>;
    fn limit(&self) -> Result<u32>;
}

/// The hotspot sensor: amd-smi's readings, kept to what a die can read.
pub(crate) struct Sensor<R = AmdRaw> {
    raw: R,
}

impl<R: Raw> Sensor<R> {
    pub(crate) fn new(raw: R) -> Self {
        Sensor { raw }
    }

    fn read(&self, metric: u32, what: &str) -> Result<u32> {
        let c = self.raw.metric(metric).with_context(|| what.to_string())?;
        if !PLAUSIBLE_C.contains(&c) {
            bail!("{what}: amd-smi read {c} °C, which is not a plausible reading");
        }
        Ok(c as u32)
    }
}

impl<R: Raw> Thermal for Sensor<R> {
    fn current(&self) -> Result<u32> {
        self.read(CURRENT, "hotspot temperature")
    }

    fn limit(&self) -> Result<u32> {
        self.read(CRITICAL, "hotspot critical limit")
    }
}

/// One GPU's temperature and its limit.
pub(crate) struct AmdHeat<T = Sensor> {
    sensor: T,
    limit_c: u32,
}

impl AmdHeat {
    /// The heat of the GPU at amd-smi index `index`. A GPU whose limit amd-smi does not
    /// give is refused: a load there would have no stop point.
    pub(crate) fn new(smi: &'static Smi, index: u32) -> Result<Self> {
        let Some(&(_, h)) = smi.gpus.get(index as usize) else {
            bail!("no AMD GPU {index}: amd-smi lists {}", smi.gpus.len());
        };
        let f = smi
            .temp
            .context("libamd_smi has no amdsmi_get_temp_metric")?;
        Self::with(Sensor::new(AmdRaw { smi, f, h }))
    }
}

impl<T: Thermal> AmdHeat<T> {
    pub(crate) fn with(sensor: T) -> Result<Self> {
        let limit_c = sensor.limit()?;
        if limit_c <= START_MARGIN_C {
            bail!(
                "hotspot critical limit: amd-smi read {limit_c} °C, which leaves no room \
                 for the {START_MARGIN_C} °C start margin"
            );
        }
        Ok(AmdHeat { sensor, limit_c })
    }

    pub(crate) fn temperature(&self) -> Result<u32> {
        self.sensor.current()
    }

    /// Why a load must stop now, if it must. An unreadable temperature is an error.
    pub(crate) fn stop_reason(&self) -> Result<Option<String>> {
        Ok(stop_reason(self.temperature()?, self.limit_c))
    }

    /// Waits, up to `COOL_WAIT`, until the GPU may start a load: the reason when it
    /// still may not. An unreadable temperature is an error.
    pub(crate) fn wait_cool(&self) -> Result<Option<String>> {
        let second = Duration::from_secs(1);
        let temp = || self.temperature();
        cool_down(temp, self.limit_c, || std::thread::sleep(second))
    }
}

fn cool_down(
    mut temp: impl FnMut() -> Result<u32>,
    limit_c: u32,
    mut pause: impl FnMut(),
) -> Result<Option<String>> {
    for _ in 0..COOL_WAIT.as_secs() {
        if cool_enough(temp()?, limit_c) {
            return Ok(None);
        }
        pause();
    }
    Ok(still_hot(temp()?, limit_c))
}

fn stop_reason(temp_c: u32, limit_c: u32) -> Option<String> {
    (temp_c + STOP_MARGIN_C >= limit_c)
        .then(|| format!("the GPU reached {temp_c} °C, near its {limit_c} °C limit"))
}

fn cool_enough(temp_c: u32, limit_c: u32) -> bool {
    temp_c + START_MARGIN_C <= limit_c
}

fn still_hot(temp_c: u32, limit_c: u32) -> Option<String> {
    (!cool_enough(temp_c, limit_c)).then(|| {
        format!(
            "GPU at {temp_c} °C after {} s; needed {} °C or less",
            COOL_WAIT.as_secs(),
            limit_c - START_MARGIN_C
        )
    })
}

#[cfg(test)]
mod tests;
