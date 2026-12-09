//! The GPU's temperature and its limit through amd-smi, with the start and stop margins
//! the NVML heat source of `calibrate` holds a load to. Power and throttle state are not
//! read: their structs are not checked for `libamd_smi` 25 and 26.

use super::{Handle, Smi, TempFn, SUCCESS};
use crate::calibrate::thermal::{self, START_MARGIN_C};
use anyhow::{bail, Context, Result};
use std::time::Duration;

/// `AMDSMI_TEMPERATURE_TYPE_HOTSPOT`, and the `amdsmi_temperature_metric_t` values
/// `AMDSMI_TEMP_CURRENT` and `AMDSMI_TEMP_CRITICAL`, from amdsmi.h.
const HOTSPOT: u32 = 1;
const CURRENT: u32 = 0;
const CRITICAL: u32 = 5;
const EMERGENCY: u32 = 7;
const MAX: u32 = 1;

/// Limit metrics in the order they are tried, with the name the record gives them.
const LIMITS: [(u32, &str); 3] = [
    (CRITICAL, "critical"),
    (EMERGENCY, "emergency"),
    (MAX, "max"),
];

/// SLOWDOWN_HOTSPOT_TEMPERATURE in AMD SMI virt's `static --limit` sample (110 shutdown).
const GFX942_LIMIT_C: Option<u32> = Some(100);

/// Hotspot throttle limit of the unit table `table`, in °C, with its source.
fn table_limit(table: &str) -> Option<u32> {
    match table {
        "gfx942" => GFX942_LIMIT_C,
        _ => None,
    }
}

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

/// Where a limit came from: an amd-smi metric by name, or the unit table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Source {
    Smi(&'static str),
    Table,
}

impl Source {
    /// Where the limit came from, as every message citing it says it.
    pub(crate) fn from(&self) -> String {
        match self {
            Source::Smi(m) => format!("from amd-smi {}", m.to_uppercase()),
            Source::Table => "from table; amd-smi reports none on this VF".to_string(),
        }
    }
}

/// The temperature and limit of the GPU, in degrees Celsius, each an error naming the
/// input when it cannot be read. A limit amd-smi does not give is an error naming every
/// metric tried.
pub(crate) trait Thermal {
    fn current(&self) -> Result<u32>;
    fn limit(&self) -> Result<(u32, Source)>;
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

    fn limit(&self) -> Result<(u32, Source)> {
        let mut tried = Vec::new();
        for (metric, name) in LIMITS {
            match self.read(metric, name) {
                Ok(c) => return Ok((c, Source::Smi(name))),
                Err(e) => tried.push(format!("{e:#}")),
            }
        }
        bail!(
            "hotspot limit not found in amd-smi; tried {}",
            tried.join("; ")
        )
    }
}

/// One GPU's temperature and its limit.
pub(crate) struct AmdHeat<T = Sensor> {
    sensor: T,
    limit_c: u32,
    source: Source,
}

impl AmdHeat {
    /// The heat of the GPU at amd-smi index `index`, whose unit table is `table`. A GPU
    /// whose limit neither amd-smi nor the table gives is refused: a load there would
    /// have no stop point.
    pub(crate) fn new(smi: &'static Smi, index: u32, table: &str) -> Result<Self> {
        let Some(&(_, h)) = smi.gpus.get(index as usize) else {
            bail!("no AMD GPU {index}: amd-smi lists {}", smi.gpus.len());
        };
        let f = smi
            .temp
            .context("libamd_smi has no amdsmi_get_temp_metric")?;
        Self::with(Sensor::new(AmdRaw { smi, f, h }), table)
    }
}

impl<T: Thermal> AmdHeat<T> {
    pub(crate) fn with(sensor: T, table: &str) -> Result<Self> {
        let (limit_c, source) = match (sensor.limit(), table_limit(table)) {
            (Ok(found), _) => found,
            (Err(_), Some(c)) => (c, Source::Table),
            (Err(e), None) => bail!("no hotspot limit from amd-smi or the table: {e:#}"),
        };
        if limit_c <= START_MARGIN_C {
            bail!(
                "hotspot limit {limit_c} °C {} leaves no room for the {START_MARGIN_C} °C \
                 start margin",
                source.from()
            );
        }
        Ok(AmdHeat {
            sensor,
            limit_c,
            source,
        })
    }

    /// The limit and its source in one line, for the record and every refusal.
    pub(crate) fn cite(&self) -> String {
        format!("hotspot limit {} °C {}", self.limit_c, self.source.from())
    }

    pub(crate) fn temperature(&self) -> Result<u32> {
        self.sensor.current()
    }

    /// Why a load must stop now, if it must. An unreadable temperature is an error.
    pub(crate) fn stop_reason(&self) -> Result<Option<String>> {
        Ok(thermal::near_limit(
            Some(self.temperature()?),
            Some(self.limit_c),
            &format!("hotspot limit {}", self.source.from()),
        ))
    }

    /// Waits, up to `thermal::COOL_WAIT`, until the GPU may start a load: the reason when it
    /// still may not. An unreadable temperature is an error.
    pub(crate) fn wait_cool(&self) -> Result<Option<String>> {
        self.wait_cool_by(|| std::thread::sleep(Duration::from_secs(1)))
    }

    fn wait_cool_by(&self, pause: impl FnMut()) -> Result<Option<String>> {
        let temp = || self.temperature().map(Some);
        let still = thermal::cool_down(temp, self.limit_c, pause)?;
        Ok(still.map(|why| format!("{why}; {}", self.cite())))
    }
}

#[cfg(test)]
mod tests;
