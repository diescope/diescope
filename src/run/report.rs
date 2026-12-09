//! `diescope run --report DIR`: the run as four files, for people and scripts.
//!
//! - `report.json`: what ran, on what, and the run's results, at full precision.
//! - `samples.csv`: each chip sample's values, with times in seconds from the run's start.
//! - `gpu_util.csv`: each usable GPU-Util span, cut to the run and timed the same way.
//! - `chart.csv`: the bins `diescope view` draws from the two CSVs, one row per bin.

use super::render::Measured;
use super::Exit;
use crate::calibrate::lookup::Found;
use crate::collect::{self, Identity, Layout, Recipe, Sample, UtilSource, UtilSpan};
use crate::fsutil::write_atomic;
use crate::metrics;
use crate::view::chart_csv;
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::fmt::Write as _;
use std::path::Path;

/// The layout of `report.json`, which changes when a field's name or meaning does.
pub(crate) const SCHEMA: u32 = 1;
/// The method version a calibration record names.
pub(crate) const METHOD: u32 = 1;

/// Everything one report needs, gathered by `run`.
pub(super) struct Input<'a> {
    pub(super) measured: &'a Measured<'a>,
    pub(super) exit: Exit,
    /// The signal that stopped the run before the command ended on its own, if one did.
    pub(super) stopped: Option<i32>,
    pub(super) identity: &'a Identity,
    pub(super) chip_source: &'a str,
    pub(super) interval_ms: u64,
    /// Where the interval is a clock count, what it came to.
    pub(super) interval_ms_measured: Option<f64>,
    pub(super) gpu_util_source: &'a str,
    pub(super) t_start: u64,
    pub(super) t_end: u64,
    pub(super) samples: &'a [Sample],
    pub(super) util: &'a [UtilSpan],
    /// What `gpu_util.csv` calls a span's source.
    pub(super) util_label: &'a dyn Fn(UtilSource) -> &'static str,
    /// The calibration label that applies to the measured GPU.
    pub(super) calibration: &'a Found,
}

/// Makes sure `dir` can hold the report before the command runs, so a long measurement is
/// never lost to a folder that can't be written. Creates `dir` if it's missing and refuses
/// one that isn't empty. Returns whether it created `dir`.
pub(super) fn prepare_dir(dir: &Path) -> Result<bool> {
    match std::fs::read_dir(dir) {
        Ok(mut entries) => {
            if entries.next().is_some() {
                bail!(
                    "{} exists and isn't empty. Use a new folder or an empty one.",
                    dir.display()
                );
            }
            Ok(false)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            std::fs::create_dir_all(dir)
                .with_context(|| format!("could not create {}", dir.display()))?;
            Ok(true)
        }
        Err(e) => Err(e).with_context(|| format!("could not read {}", dir.display())),
    }
}

/// Writes the report's files into `dir`, which `prepare_dir` made ready. `chart.csv` is cut
/// from the two CSVs already on disk, and `report.json` goes last, so a folder that holds it
/// holds the rest.
pub(super) fn write(dir: &Path, r: &Input) -> Result<()> {
    let put = |name: &str, text: String| {
        let path = dir.join(name);
        write_atomic(&path, text).with_context(|| format!("could not write {}", path.display()))
    };

    put("samples.csv", samples_csv(r))?;
    put("gpu_util.csv", gpu_util_csv(r))?;

    let chart = chart_csv(dir, r.measured.elapsed_ns, !r.measured.chip_reads)
        .with_context(|| format!("could not write {}", dir.join("chart.csv").display()))?;
    put("chart.csv", chart)?;

    put("report.json", report_json(r)?)
}

fn secs(r: &Input, t_ns: u64) -> f64 {
    t_ns.saturating_sub(r.t_start) as f64 / 1e9
}

/// A recipe as reports write it.
pub(crate) fn recipe_json(r: &Recipe) -> Value {
    match *r {
        Recipe::Metric(a) => json!({ "metric": a }),
        Recipe::MeanOf(a, b) => json!({ "mean_of": [a, b] }),
        Recipe::Scaled { metric, factor } => json!({ "metric": metric, "times": factor }),
        Recipe::SumOf(a, b) => json!({ "sum_of": [a, b] }),
        Recipe::BytesOverPeak { read, write } => json!({
            "bytes_over_peak": { "read": read, "write": write, "peak": "memory bus width x highest memory clock x 2" }
        }),
        Recipe::GibPerSecOverPeak {
            counter,
            plus,
            peak_gbs,
        } => {
            let mut j =
                json!({ "counter": counter, "peak_gbs": peak_gbs, "gb_per_gib": 1.073_741_824 });
            if let Some(plus) = plus {
                j["plus"] = json!(plus);
            }
            json!({ "gib_per_sec_over_peak": j })
        }
        Recipe::Device { tool, field } => json!({ "device": { "tool": tool, "field": field } }),
        Recipe::Count { metric, quantity } => json!({ "count": metric, "quantity": quantity }),
    }
}

fn units_json(layout: &Layout, s: &metrics::Summary) -> Vec<Value> {
    layout
        .units()
        .enumerate()
        .map(|(i, name)| {
            let info = layout.unit_info.get(i);
            let key = layout.key(name);
            json!({
                "key": key,
                "name": name,
                "class": layout.class(i).name(),
                "meaning": info
                    .and_then(|u| u.meaning)
                    .or_else(|| collect::catalog::kind_of(&key).map(|k| k.meaning)),
                "pct": s.units[i],
                "available": s.available[i],
                "recipe": info.and_then(|u| u.recipe.as_ref().map(recipe_json)),
                "note": info.and_then(|u| u.note),
            })
        })
        .collect()
}

fn diagnostics_json(layout: &Layout, s: &metrics::Summary) -> Vec<Value> {
    layout
        .diagnostics
        .iter()
        .enumerate()
        .map(|(i, name)| {
            json!({
                "key": layout.key(name),
                "name": name,
                "pct": s.diagnostics[i],
                "recipe": layout.diagnostic_recipes.get(i).map(recipe_json),
                "definition": layout.diagnostic_definitions.get(i),
            })
        })
        .collect()
}

fn rates_json(r: &Input, layout: &Layout) -> Vec<Value> {
    let rates = metrics::count_rates(layout, r.samples, r.t_start, r.t_end);
    layout
        .counts
        .iter()
        .zip(rates)
        .map(|(c, per_s)| {
            let quantity = match c.recipe {
                Recipe::Count { quantity, .. } => quantity,
                _ => "",
            };
            json!({ "unit": c.unit, "quantity": quantity, "per_s": per_s })
        })
        .collect()
}

fn report_json(r: &Input) -> Result<String> {
    let m = r.measured;
    let (exit, signal) = match r.exit {
        Exit::Code(c) => (Some(c), None),
        Exit::Signal(s) => (None, Some(s)),
    };
    let summary = m.summary;
    let layout = m.layout;
    let results = json!({
        "die_util_algorithm": crate::dieutil::ALGORITHM,
        "gpu_util_pct": m.gpu_util.mean,
        "gpu_util_coverage": m.gpu_util.coverage,
        "die_util_pct": summary.map(|s| s.die_util),
        "compute_util_pct": summary.and_then(|s| s.compute_util),
        "memory_util_pct": summary.and_then(|s| s.memory_util),
        "engine_util_pct": summary.and_then(metrics::Summary::engine_util),
        "limiting_unit": summary.map(|s| s.limiting_name(layout)),
        "limiting_class": summary.and_then(|s| s.limiting_class(layout)).map(collect::catalog::UnitClass::name),
        "gap_points": summary.and_then(|s| metrics::gap(s.die_util, m.gpu_util)),
        "chip_coverage": summary.map(|s| metrics::chip_coverage(s.covered_ns, m.elapsed_ns)),
        "units": summary.map(|s| units_json(layout, s)),
        "diagnostics": summary.map(|s| diagnostics_json(layout, s)),
        "rates": summary.map(|_| rates_json(r, layout)),
    });
    let id = r.identity;
    let report = json!({
        "schema": SCHEMA,
        "method": METHOD,
        "diescope": { "version": crate::VERSION },
        "created_unix_s": r.t_start / 1_000_000_000,
        "command": m.command.iter().map(|a| without_folders(a)).collect::<Vec<_>>(),
        "exit_code": exit,
        "killed_by_signal": signal,
        "stopped_by_signal": r.stopped,
        "elapsed_s": m.elapsed_ns as f64 / 1e9,
        "gpu": {
            "index": id.index,
            "name": id.name,
            "pci_bus_id": id.pci_bus_id,
            "driver": id.driver,
            "architecture": id.architecture,
            "compute_capability": id.compute_capability.map(|(a, b)| format!("{a}.{b}")),
            "chip": m.chip,
            "unit_table": collect::unit_table(id),
        },
        "measurement": {
            "chip_source": r.chip_source,
            "interval_ms": r.interval_ms,
            "interval_ms_measured": r.interval_ms_measured,
            "gpu_util_source": r.gpu_util_source,
            "gpu_util_note": m.util_note,
        },
        "results": results,
        "calibration": {
            "label": r.calibration.label,
            "record": r.calibration.record,
            "method": r.calibration.method,
        },
        "notes": m.notes,
    });
    let mut text = serde_json::to_string_pretty(&report)?;
    text.push('\n');
    Ok(text)
}

/// `arg` cut to what follows its last `/`, so no folder above a path's last part reaches
/// the report. The whole argument is cut, not each word in it, because a folder name can
/// hold a space, `=` or `,`. The cut is marked `…/`, so a script cut short doesn't read
/// as a different command.
fn without_folders(arg: &str) -> String {
    match arg.trim_end_matches('/').rsplit_once('/') {
        Some((_, last)) => format!("…/{last}"),
        None => arg.to_string(),
    }
}

fn csv_num(v: f64) -> String {
    if v.is_finite() {
        format!("{v}")
    } else {
        String::new()
    }
}

/// Each usable sample's values, with its DIE-Util as `dieutil::of_sample` gives it: not
/// clamped, so a sample past a unit's peak shows it. Means over samples are clamped to 0
/// to 100. Times are seconds from the run's start, cut to the run.
fn samples_csv(r: &Input) -> String {
    let layout = r.measured.layout;
    let mut o = String::from("t_start_s,t_end_s,die_util_pct");
    for name in layout.units().chain(layout.diagnostics.iter().copied()) {
        let _ = write!(o, ",{}_pct", layout.key(name));
    }
    for c in &layout.counts {
        let quantity = match c.recipe {
            Recipe::Count { quantity, .. } => quantity,
            _ => "count",
        };
        let _ = write!(o, ",{}_{quantity}_per_s", c.unit);
    }
    o.push('\n');
    let shown = layout.diagnostic_range().end;
    for s in r.samples {
        let Some((lo, hi)) = metrics::span(layout, s, r.t_start, r.t_end) else {
            continue;
        };
        let _ = write!(
            o,
            "{},{},{}",
            csv_num(secs(r, lo)),
            csv_num(secs(r, hi)),
            crate::dieutil::of_sample(layout, &s.values).map_or(String::new(), csv_num)
        );
        for v in &s.values[..shown] {
            let _ = write!(o, ",{}", csv_num(*v));
        }
        // Raw counts as rates over the sample, so the column means the same whatever the
        // sample's length. Empty where not counted.
        let len_s = (s.end_ns - s.start_ns) as f64 / 1e9;
        for k in 0..layout.counts.len() {
            let v = s.values.get(shown + k).copied().unwrap_or(f64::NAN);
            let _ = write!(o, ",{}", csv_num(v / len_s));
        }
        o.push('\n');
    }
    o
}

/// The usable GPU-Util spans, cut to the run, each with its own source. Weighted over
/// `samples.csv`'s times, they give `report.json`'s GPU-Util.
fn gpu_util_csv(r: &Input) -> String {
    let mut o = String::from("t_start_s,t_end_s,gpu_util_pct,source\n");
    for u in r.util.iter().filter(|u| u.is_usable()) {
        let (lo, hi) = (u.start_ns.max(r.t_start), u.end_ns.min(r.t_end));
        if hi > lo {
            let _ = writeln!(
                o,
                "{},{},{},{}",
                secs(r, lo),
                secs(r, hi),
                u.value,
                (r.util_label)(u.source)
            );
        }
    }
    o
}

#[cfg(test)]
pub(super) mod tests;
