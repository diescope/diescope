//! The GPU's heat, read through NVML: when it may start a load and when a load must stop.

use anyhow::{Context, Result};
use nvml_wrapper::bitmasks::device::ThrottleReasons;
use nvml_wrapper::enum_wrappers::device::{Clock, TemperatureSensor, TemperatureThreshold};
use nvml_wrapper::Device;
use std::time::Duration;

/// Before a load starts, the GPU must be this far under its slowdown temperature, when it
/// reports one (`START_MARGIN_C`).
const START_MARGIN_C: u32 = 10;

/// How long to wait for that.
const COOL_WAIT: Duration = Duration::from_secs(60);

/// A load stops when the GPU comes this close to its slowdown temperature
/// (`STOP_MARGIN_C`).
const STOP_MARGIN_C: u32 = 5;

/// One GPU's temperature and clock limits.
pub(super) struct Heat<'n> {
    dev: Device<'n>,
    slowdown_c: Option<u32>,
}

impl<'n> Heat<'n> {
    pub(super) fn new(nvml: &'n nvml_wrapper::Nvml, index: u32) -> Result<Self> {
        let dev = nvml
            .device_by_index(index)
            .context("could not open the GPU in NVML")?;
        let slowdown_c = dev
            .temperature_threshold(TemperatureThreshold::Slowdown)
            .ok();
        Ok(Heat { dev, slowdown_c })
    }

    pub(super) fn temperature(&self) -> Option<u32> {
        self.dev.temperature(TemperatureSensor::Gpu).ok()
    }

    /// The memory clock now, in MHz.
    pub(super) fn memory_clock(&self) -> Option<u32> {
        self.dev.clock_info(Clock::Memory).ok()
    }

    /// Why a load must stop now, if it must.
    pub(super) fn stop_reason(&self) -> Option<String> {
        stop_reason(
            self.dev.current_throttle_reasons().ok(),
            self.temperature(),
            self.slowdown_c,
        )
    }

    /// Waits, up to `COOL_WAIT`, until the GPU may start a load: the reason when it
    /// still may not, so the load is never started.
    pub(super) fn wait_cool(&self) -> Option<String> {
        let slowdown = self.slowdown_c?;
        let second = Duration::from_secs(1);
        cool_down(
            || self.temperature(),
            slowdown,
            || std::thread::sleep(second),
        )
    }
}

/// Reads the temperature once a `pause`, for up to `COOL_WAIT` seconds, until the GPU may
/// start a load.
fn cool_down(
    mut temp: impl FnMut() -> Option<u32>,
    slowdown_c: u32,
    mut pause: impl FnMut(),
) -> Option<String> {
    for _ in 0..COOL_WAIT.as_secs() {
        if cool_enough(temp(), slowdown_c) {
            return None;
        }
        pause();
    }
    still_hot(temp(), slowdown_c)
}

/// Why a load must stop: NVML reports a thermal slowdown, or the GPU is within
/// `STOP_MARGIN_C` of its slowdown temperature. Power-cap limits don't stop a load,
/// since laptops are always capped.
fn stop_reason(
    throttle: Option<ThrottleReasons>,
    temp_c: Option<u32>,
    slowdown_c: Option<u32>,
) -> Option<String> {
    let hot = ThrottleReasons::SW_THERMAL_SLOWDOWN | ThrottleReasons::HW_THERMAL_SLOWDOWN;
    if throttle.is_some_and(|t| t.intersects(hot)) {
        return Some("the GPU slowed its clocks for heat".into());
    }
    let (t, s) = (temp_c?, slowdown_c?);
    (t + STOP_MARGIN_C >= s)
        .then(|| format!("the GPU reached {t} °C, near its {s} °C slowdown point"))
}

/// An unreadable temperature doesn't hold a load up; the stop check still runs during it.
fn cool_enough(temp_c: Option<u32>, slowdown_c: u32) -> bool {
    temp_c.is_none_or(|t| t + START_MARGIN_C <= slowdown_c)
}

/// Why a GPU that waited `COOL_WAIT` may still not start a load.
fn still_hot(temp_c: Option<u32>, slowdown_c: u32) -> Option<String> {
    let t = temp_c.filter(|_| !cool_enough(temp_c, slowdown_c))?;
    Some(format!(
        "GPU at {t} °C after {} s; needed {} °C or less",
        COOL_WAIT.as_secs(),
        slowdown_c - START_MARGIN_C
    ))
}

#[cfg(test)]
mod tests;
