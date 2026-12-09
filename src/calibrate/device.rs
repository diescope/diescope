//! The GPU's heat, read through NVML: when it may start a load and when a load must stop.

use super::backend::Thermal;
use super::thermal::{self, cool_down};
use anyhow::{Context, Result};
use nvml_wrapper::bitmasks::device::ThrottleReasons;
use nvml_wrapper::enum_wrappers::device::{Clock, TemperatureSensor, TemperatureThreshold};
use nvml_wrapper::Device;
use std::cell::RefCell;
use std::time::{Duration, Instant};

const HOT: ThrottleReasons =
    ThrottleReasons::SW_THERMAL_SLOWDOWN.union(ThrottleReasons::HW_THERMAL_SLOWDOWN);

/// A thermal flag stops a load once it has held on every read for this long.
const WINDOW: Duration = Duration::from_millis(500);

/// A thermal flag stops a load at once when the SM clock is under this share of the load's
/// first clock.
const CLOCK_FLOOR_PCT: u32 = 90;

const POLL: Duration = Duration::from_millis(50);

/// One GPU's temperature and clock limits.
pub(super) struct Heat<'n> {
    dev: Device<'n>,
    slowdown_c: Option<u32>,
    load: RefCell<Load>,
}

impl<'n> Heat<'n> {
    pub(super) fn new(nvml: &'n nvml_wrapper::Nvml, index: u32) -> Result<Self> {
        let dev = nvml
            .device_by_index(index)
            .context("could not open the GPU in NVML")?;
        let slowdown_c = dev
            .temperature_threshold(TemperatureThreshold::Slowdown)
            .ok();
        Ok(Heat {
            dev,
            slowdown_c,
            load: RefCell::new(Load::new()),
        })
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
        let reading = Reading {
            mask: self.dev.current_throttle_reasons().ok(),
            sm_mhz: self.dev.clock_info(Clock::SM).ok(),
            temp_c: self.temperature(),
        };
        let mut load = self.load.borrow_mut();
        let at = load.origin.elapsed();
        load.watch
            .observe(at, &reading)
            .or_else(|| thermal::near_limit(reading.temp_c, self.slowdown_c, "slowdown point"))
    }

    /// Waits, up to `thermal::COOL_WAIT`, until the GPU may start a load: the reason when it
    /// still may not, so the load is never started. The thermal flags must also have read
    /// clear for a full `WINDOW`; when that fails at the cap the next load carries a note.
    fn wait_cool(&self) -> Result<Option<String>> {
        let began = Instant::now();
        if let Some(slowdown) = self.slowdown_c {
            let second = Duration::from_secs(1);
            let why = cool_down(
                || Ok(self.temperature()),
                slowdown,
                || std::thread::sleep(second),
            )?;
            if why.is_some() {
                return Ok(why);
            }
        }
        let budget = thermal::COOL_WAIT.saturating_sub(began.elapsed());
        let outcome = wait_clear(
            || {
                let t = (self.dev.current_throttle_reasons())
                    .context("could not read the GPU's throttle reasons from NVML")?;
                Ok(t.intersects(HOT))
            },
            std::thread::sleep,
            budget,
        )?;
        let mut load = Load::new();
        let cap = thermal::COOL_WAIT.as_secs();
        match outcome {
            Cleared::Window => {}
            Cleared::StillSet => load.notes.push(format!(
                "the GPU's thermal slowdown flag was still set after {cap} s of waiting"
            )),
            Cleared::Short => load.notes.push(format!(
                "the GPU's thermal slowdown flag never read clear for {} ms in {cap} s of waiting",
                WINDOW.as_millis()
            )),
        }
        *self.load.borrow_mut() = load;
        Ok(None)
    }

    fn take_notes(&self) -> Vec<String> {
        let mut load = self.load.borrow_mut();
        let mut notes = std::mem::take(&mut load.notes);
        notes.extend(load.watch.notes());
        notes
    }
}

/// How the wait for the thermal flag to clear ended.
#[derive(Debug, PartialEq)]
enum Cleared {
    Window,
    StillSet,
    Short,
}

/// Polls `hot` every `POLL`, for up to `budget`, until it has read clear for `WINDOW`
/// counted from its first clear read. At the cap, `StillSet` says the last read was hot and
/// `Short` that it was clear but the window was not full.
fn wait_clear(
    mut hot: impl FnMut() -> Result<bool>,
    mut pause: impl FnMut(Duration),
    budget: Duration,
) -> Result<Cleared> {
    let mut waited = Duration::ZERO;
    let mut clear_since: Option<Duration> = None;
    loop {
        let is_hot = hot()?;
        if is_hot {
            clear_since = None;
        } else if waited - *clear_since.get_or_insert(waited) >= WINDOW {
            return Ok(Cleared::Window);
        }
        if waited >= budget {
            return Ok(if is_hot {
                Cleared::StillSet
            } else {
                Cleared::Short
            });
        }
        pause(POLL);
        waited += POLL;
    }
}

/// What the GPU is doing in one read.
struct Reading {
    mask: Option<ThrottleReasons>,
    sm_mhz: Option<u32>,
    temp_c: Option<u32>,
}

/// One load's heat state: its clock and flag history, and the notes it has earned.
struct Load {
    origin: Instant,
    watch: Watch,
    notes: Vec<String>,
}

impl Load {
    fn new() -> Self {
        Load {
            origin: Instant::now(),
            watch: Watch::default(),
            notes: Vec::new(),
        }
    }
}

/// The thermal flag's history through one load.
#[derive(Default)]
struct Watch {
    first_mhz: Option<Option<u32>>,
    hot_since: Option<Duration>,
    transient: u32,
}

impl Watch {
    /// Why the load must stop for heat at `at` into it: the flag has held on every read for
    /// `WINDOW`, or it comes with an SM clock under `CLOCK_FLOOR_PCT` of the first read's.
    /// A read with the flag that stops nothing is counted.
    fn observe(&mut self, at: Duration, r: &Reading) -> Option<String> {
        let first = *self.first_mhz.get_or_insert(r.sm_mhz);
        let Some(mask) = r.mask.filter(|m| m.intersects(HOT)) else {
            self.hot_since = None;
            return None;
        };
        let since = *self.hot_since.get_or_insert(at);
        let dropped =
            (first.zip(r.sm_mhz)).is_some_and(|(first, now)| now * 100 < first * CLOCK_FLOOR_PCT);
        if !dropped && at.saturating_sub(since) < WINDOW {
            self.transient += 1;
            return None;
        }
        Some(stop_text(mask, first, r))
    }

    /// What the load's flag reads earned a note for.
    fn notes(&self) -> Vec<String> {
        let mut notes = Vec::new();
        if self.transient > 0 {
            notes.push(format!(
                "the thermal slowdown flag was read set {} times without stopping the load",
                self.transient
            ));
        }
        if self.first_mhz == Some(None) {
            notes.push(
                "the SM clock was unreadable at the load's first batch; the clock-drop rule was off"
                    .into(),
            );
        }
        notes
    }
}

/// The one line a heat stop prints: the first clause, then what the GPU reported.
fn stop_text(mask: ThrottleReasons, first_mhz: Option<u32>, r: &Reading) -> String {
    let mut seen = vec![format!("mask {:#x}", mask.bits())];
    if let Some((first_mhz, now)) = first_mhz.zip(r.sm_mhz) {
        seen.push(format!("{first_mhz} to {now} MHz"));
    }
    if let Some(t) = r.temp_c {
        seen.push(format!("core {t} °C"));
    }
    format!("the GPU slowed its clocks for heat ({})", seen.join(", "))
}

#[cfg(test)]
mod tests;
