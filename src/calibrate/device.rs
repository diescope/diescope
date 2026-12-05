//! The GPU's heat, read through NVML: when it may start a load and when a load must stop.

use super::backend::Thermal;
use super::thermal::{self, cool_down};
use anyhow::{Context, Result};
use nvml_wrapper::bitmasks::device::ThrottleReasons;
use nvml_wrapper::enum_wrappers::device::{Clock, TemperatureSensor, TemperatureThreshold};
use nvml_wrapper::Device;
use std::time::Duration;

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
}

impl Thermal for Heat<'_> {
    fn temperature(&self) -> Option<u32> {
        self.dev.temperature(TemperatureSensor::Gpu).ok()
    }

    /// The memory clock now, in MHz.
    fn memory_clock(&self) -> Option<u32> {
        self.dev.clock_info(Clock::Memory).ok()
    }

    /// Why a load must stop now, if it must.
    fn stop_reason(&self) -> Option<String> {
        stop_reason(
            self.dev.current_throttle_reasons().ok(),
            self.temperature(),
            self.slowdown_c,
        )
    }

    /// Waits, up to `thermal::COOL_WAIT`, until the GPU may start a load: the reason when it
    /// still may not, so the load is never started.
    fn wait_cool(&self) -> Result<Option<String>> {
        let Some(slowdown) = self.slowdown_c else {
            return Ok(None);
        };
        let second = Duration::from_secs(1);
        cool_down(
            || Ok(self.temperature()),
            slowdown,
            || std::thread::sleep(second),
        )
    }
}

/// Why a load must stop: NVML reports a thermal slowdown, or the GPU is within
/// `thermal::STOP_MARGIN_C` of its slowdown temperature. Power-cap limits don't stop a load,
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
    thermal::near_limit(temp_c, slowdown_c, "slowdown point")
}

#[cfg(test)]
mod tests;
