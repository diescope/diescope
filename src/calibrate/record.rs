//! The calibration record: what it holds, where it goes and how it is written.

use super::judge::{self, Geometry, Point, Verdict};
use super::kernels::WORKLOADS;
use super::live::UnitRun;
use super::rig::Steps;
#[cfg(any(target_os = "macos", test))]
use crate::collect::apple::calibrate::{self as apple, Done, Outcome, COPY_NAMES};
use crate::collect::Layout;
use anyhow::{bail, Context, Result};
use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// The record's format. Schema 5 adds each load's `count_rates`,
/// 7 each unit's `peak_unconfirmed`.
const SCHEMA: u32 = 7;

/// What every unit without a workload says.
const NO_WORKLOAD: &str = "calibrate has no workload for this unit";

/// What a record holds. No hostname, user, GPU UUID or serial.
#[derive(Serialize)]
pub(super) struct Record {
    kind: &'static str,
    schema: u32,
    method: u32,
    pub(super) quick: bool,
    date: String,
    diescope: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    commit: Option<&'static str>,
    pub(super) gpu: GpuInfo,
    /// The GPU's compute capability, (major, minor): the row of `kernels::MEASURED` its
    /// units were judged by. NVIDIA's.
    #[serde(skip_serializing_if = "Option::is_none")]
    compute_capability: Option<(i32, i32)>,
    /// The SMs and FP32 lanes per SM that each load's implied reading is over.
    #[serde(skip_serializing_if = "Option::is_none")]
    sms: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    fp32_lanes_per_sm: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sampling: Option<Steps>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) hotspot_limit: Option<String>,
    pub(super) units: Vec<UnitEntry>,
    /// What the Mac known-load check adds to the record.
    #[serde(skip_serializing_if = "Option::is_none")]
    known_load: Option<Value>,
}

/// The GPU a record is for, as a report names it.
#[derive(Serialize, Clone)]
pub(super) struct GpuInfo {
    pub(super) name: String,
    pub(super) driver: Option<String>,
    pub(super) chip: String,
    pub(super) unit_table: String,
}

/// A unit of the table, with the verdict and loads calibrate gave it.
#[derive(Serialize)]
pub(super) struct UnitEntry {
    pub(super) name: String,
    key: String,
    /// How the unit is read, as `report.json` writes it, so `run` can match a record to
    /// a report unit by unit.
    recipe: Option<Value>,
    /// What the verdict read where it is not the recipe: L2's sector count over its peak,
    /// times a scale. Lookup matches `recipe` alone.
    #[serde(skip_serializing_if = "Option::is_none")]
    calibrated_recipe: Option<Value>,
    pub(super) verdict: Verdict,
    pub(super) ceiling_pct: Option<f64>,
    /// The unit's ceiling was set from the run; its peak is unconfirmed.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(super) peak_unconfirmed: bool,
    /// The ALU peak in thread-instructions per SM per cycle that the unit's implied
    /// readings are over, so a reader can recompute them from the loads (Int/logic only).
    #[serde(skip_serializing_if = "Option::is_none")]
    alu_peak_per_sm: Option<u32>,
    pub(super) reasons: Vec<String>,
    pub(super) checks: Vec<String>,
    loads: Vec<Value>,
}

/// A load's measured numbers, with what its work implies, under the unit's name for it.
#[derive(Serialize)]
struct Load {
    #[serde(flatten)]
    point: Point,
    #[serde(flatten)]
    implied: Option<BTreeMap<&'static str, f64>>,
}

/// What a record is made from.
pub(super) struct Input<'a> {
    pub(super) gpu: GpuInfo,
    pub(super) layout: &'a Layout,
    pub(super) quick: bool,
    pub(super) steps: Steps,
    pub(super) geometry: Geometry,
    pub(super) runs: Vec<UnitRun>,
    pub(super) heat_limit: Option<String>,
}

/// The record: each unit with a workload with its verdict and loads, every other unit not
/// calibrated.
pub(super) fn build(input: Input<'_>, now_s: u64) -> Record {
    let Input {
        gpu,
        layout,
        quick,
        steps,
        geometry,
        runs,
        heat_limit,
    } = input;
    let units = layout
        .chip_units
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let recipe = layout
                .unit_info
                .get(i)
                .and_then(|u| u.recipe.as_ref().map(crate::run::recipe_json));
            let mut entry = UnitEntry {
                name: (*name).to_string(),
                key: layout.key(name),
                recipe,
                calibrated_recipe: None,
                verdict: Verdict::NotCalibrated,
                ceiling_pct: None,
                peak_unconfirmed: false,
                alu_peak_per_sm: None,
                reasons: vec![NO_WORKLOAD.to_string()],
                checks: Vec::new(),
                loads: Vec::new(),
            };
            let run = runs.iter().find(|r| r.unit == *name);
            let work = implied_of(name, geometry);
            if let (Some(run), Some(implied)) = (run, work) {
                entry.verdict = run.judged.verdict;
                entry.ceiling_pct = run.judged.ceiling_pct;
                entry.peak_unconfirmed = run.judged.peak_unconfirmed;
                if geometry.table.is_none() && *name == judge::int::UNIT {
                    entry.alu_peak_per_sm = geometry.alu_peak;
                }
                if geometry.table.is_none() && *name == judge::l2::UNIT {
                    entry.calibrated_recipe = Some(judge::l2::calibrated_recipe(geometry.cc));
                }
                entry.reasons = run.judged.reasons.clone();
                entry.checks = run.judged.checks.clone();
                entry.loads = (run.points.iter())
                    .map(|p| Load {
                        implied: implied(p).map(|(k, v)| BTreeMap::from([(k, v)])),
                        point: p.clone(),
                    })
                    .filter_map(|l| serde_json::to_value(l).ok())
                    .collect();
            }
            entry
        })
        .collect();
    Record {
        kind: "calibration",
        schema: SCHEMA,
        method: crate::run::METHOD,
        quick,
        date: utc(now_s),
        diescope: crate::VERSION,
        commit: crate::COMMIT,
        gpu,
        compute_capability: geometry.table.is_none().then_some(geometry.cc),
        sms: Some(geometry.sms),
        fp32_lanes_per_sm: geometry.table.is_none().then_some(geometry.lanes),
        sampling: Some(steps),
        hotspot_limit: heat_limit,
        units,
        known_load: None,
    }
}

type Implied = Box<dyn Fn(&Point) -> Option<(&'static str, f64)>>;

/// What a load of `unit` implies, under the record's name for it: by the table's judges for
/// a GPU keyed by one, over the work as they count it, else by the unit's workload.
fn implied_of(unit: &str, geometry: Geometry) -> Option<Implied> {
    if geometry.table.is_some() {
        let j = judge::amd::JUDGES.iter().find(|j| j.unit == unit)?;
        return Some(Box::new(move |p| (j.implied)(&j.counted(p), geometry)));
    }
    let w = WORKLOADS.iter().find(|w| w.unit == unit)?;
    Some(Box::new(move |p| (w.implied)(p, geometry)))
}

#[cfg(any(target_os = "macos", test))]
/// The record of a Mac known-load check: an FP32 entry and, where the chip's table has a
/// memory unit, its entry, each passing when every verdict it rests on passed. The record
/// never says a load reached the chip's peak.
pub(super) fn build_apple(done: &Done, now_s: u64) -> Record {
    let named = |name: &str| done.verdicts.iter().find(|v| v.name == name);
    let step = |name: &str| named(name).and_then(|v| serde_json::to_value(v).ok());
    let entry = |unit: &apple::UnitFacts, gated: &[&str], loads: &[&str], ceiling: Option<f64>| {
        let judged: Vec<&apple::Verdict> = gated.iter().filter_map(|n| named(n)).collect();
        let any = |o: Outcome| judged.iter().any(|v| v.result == o);
        let verdict = match (any(Outcome::Fail), any(Outcome::CannotCheck)) {
            (true, _) => Verdict::Fail,
            (false, true) => Verdict::Inconclusive,
            _ => Verdict::Pass,
        };
        let said = |pass: bool| -> Vec<String> {
            (judged.iter())
                .filter(|v| (v.result == Outcome::Pass) == pass)
                .map(|v| format!("{}: {}", v.name, v.detail))
                .collect()
        };
        UnitEntry {
            name: unit.name.clone(),
            key: unit.key.clone(),
            recipe: Some(unit.recipe.clone()),
            calibrated_recipe: None,
            verdict,
            ceiling_pct: ceiling,
            peak_unconfirmed: true,
            alu_peak_per_sm: None,
            reasons: said(false),
            checks: said(true),
            loads: (loads.iter().filter_map(|n| step(n))).collect(),
        }
    };
    let number = |name: &str, key: &str| named(name).and_then(|v| v.numbers.get(key).copied());
    let mut units = vec![entry(
        &done.unit,
        &["fp32", "edge", "idle"],
        &["fp32", "half_duty"],
        number("fp32", "read_pct"),
    )];
    if let Some(memory) = &done.memory {
        let loads = COPY_NAMES;
        units.push(entry(
            memory,
            &["memory"],
            &loads,
            number("memory", "ceiling_pct"),
        ));
    }
    Record {
        kind: "calibration",
        schema: SCHEMA,
        method: crate::run::METHOD,
        quick: false,
        date: utc(now_s),
        diescope: crate::VERSION,
        commit: crate::COMMIT,
        gpu: GpuInfo {
            name: done.gpu.name.clone(),
            driver: done.gpu.driver.clone(),
            chip: done.gpu.chip.clone(),
            unit_table: done.gpu.unit_table.clone(),
        },
        compute_capability: None,
        sms: None,
        fp32_lanes_per_sm: None,
        sampling: None,
        hotspot_limit: None,
        units,
        known_load: Some(serde_json::json!({
            "swiftc_version": done.swiftc_version,
            "establishes_peak": false,
            "step": step("edge"),
            "idle": step("idle"),
        })),
    }
}

/// "L2 peak unconfirmed": the units named, or `None` when no name is given.
pub(super) fn unconfirmed(names: &[&str]) -> Option<String> {
    (!names.is_empty()).then(|| format!("{} peak unconfirmed", names.join(", ")))
}

impl Record {
    /// The GPU's compute capability.
    pub(super) fn cc(&self) -> (i32, i32) {
        self.compute_capability.unwrap_or_default()
    }

    /// The unit table the units were judged by, for a GPU with no compute capability.
    pub(super) fn table(&self) -> Option<&'static str> {
        match self.compute_capability {
            None => super::kernels::table_name(&self.gpu.unit_table),
            Some(_) => None,
        }
    }

    /// The units that passed on a ceiling set from the run.
    pub(super) fn unconfirmed(&self) -> Vec<&str> {
        (self.units.iter())
            .filter(|u| u.verdict == Verdict::Pass && u.peak_unconfirmed)
            .map(|u| u.name.as_str())
            .collect()
    }

    /// Whether every unit calibrate checked passed.
    pub(super) fn passed(&self) -> bool {
        (self.units.iter()).all(|u| matches!(u.verdict, Verdict::Pass | Verdict::NotCalibrated))
    }
}

/// Where the record goes: `out`, or a file for this GPU model, driver and unit table in
/// the data folder, so a second run on the same setup replaces the first.
pub(super) fn path(out: Option<&Path>, gpu: &GpuInfo) -> Result<PathBuf> {
    if let Some(out) = out {
        return Ok(out.to_path_buf());
    }
    let dir = data_dir(std::env::var_os("XDG_DATA_HOME"), std::env::var_os("HOME"))?;
    let driver = gpu.driver.as_deref().unwrap_or("unknown-driver");
    let file = [gpu.name.as_str(), driver, gpu.unit_table.as_str()]
        .map(words)
        .join("-");
    Ok(dir.join(format!("{file}.json")))
}

/// `$XDG_DATA_HOME/diescope/calibrations`, or `~/.local/share/diescope/calibrations` when
/// it is unset or empty, as the XDG spec says.
pub(super) fn data_dir(xdg: Option<OsString>, home: Option<OsString>) -> Result<PathBuf> {
    let base = match xdg.filter(|v| !v.is_empty()) {
        Some(dir) => PathBuf::from(dir),
        None => match home.filter(|h| !h.is_empty()) {
            Some(home) => PathBuf::from(home).join(".local/share"),
            None => bail!(
                "no folder for the record: HOME and XDG_DATA_HOME are unset, and --out isn't given"
            ),
        },
    };
    Ok(base.join("diescope/calibrations"))
}

/// `s` in lowercase words joined by dashes.
fn words(s: &str) -> String {
    s.to_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '.')
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

/// Writes `record` to `path` through a temporary file and a rename, so a reader never
/// sees half of one.
pub(super) fn write(path: &Path, record: &Record) -> Result<()> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)
            .with_context(|| format!("could not create {}", dir.display()))?;
    }
    let text = serde_json::to_string_pretty(record)? + "\n";
    crate::fsutil::write_atomic(path, text)
        .with_context(|| format!("could not write {}", path.display()))
}

/// Unix seconds as `YYYY-MM-DDTHH:MM:SSZ`, by the civil-from-days algorithm.
fn utc(secs: u64) -> String {
    let (days, rem) = ((secs / 86_400) as i64 + 719_468, secs % 86_400);
    let era = days.div_euclid(146_097);
    let doe = days.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

#[cfg(test)]
mod tests;
