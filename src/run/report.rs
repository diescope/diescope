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
pub(crate) const SCHEMA: u32 = 2;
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
    /// The samples the run did not summarize, each with its reason; none are in `samples`.
    pub(super) discarded: &'a [super::capture::Discard],
    pub(super) util: &'a [UtilSpan],
    /// What `gpu_util.csv` calls a span's source.
    pub(super) util_label: &'a dyn Fn(UtilSource) -> &'static str,
    /// The calibration label that applies to the measured GPU.
    pub(super) calibration: &'a Found,
    /// The GPU's mean clock and power over the run, where the device reads them.
    pub(super) clock_power: Option<collect::ClockPower>,
    /// The memory traffic over the run, where the device reads it.
    pub(super) memory_traffic: Option<collect::MemoryTraffic>,
    /// The DCS histogram of each interval; empty when the device has no such channel.
    pub(super) traffic_rows: &'a [collect::TrafficRow],
    /// The intervals that mean comes from; `gpu_util.csv` carries them as columns.
    pub(super) spans: &'a [collect::Span],
    /// The chip source's counter table, for `counters.csv`; empty when it has none.
    pub(super) counter_rows: &'a [collect::CounterRow],
    /// The chip source's own files, (name, bytes), kept beside the report.
    pub(super) diagnostics: &'a [(&'static str, Vec<u8>)],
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
/// from the two CSVs already on disk, and `report.json` goes last, after the read-back, so a
/// folder that holds it holds the rest.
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
    if let Some(dcs) = dcs_csv(r) {
        put("dcs.csv", dcs)?;
    }
    if !r.counter_rows.is_empty() {
        put("counters.csv", counters_csv(r))?;
    }
    for (name, bytes) in r.diagnostics {
        let path = dir.join(name);
        write_atomic(&path, bytes)
            .with_context(|| format!("could not write {}", path.display()))?;
    }

    let kept = (!r.counter_rows.is_empty())
        .then_some("counters.csv")
        .into_iter()
        .chain(r.diagnostics.iter().map(|(n, _)| *n));
    read_back(dir, kept)?;
    put("report.json", report_json(r)?)
}

/// Checks that every named file is readable and non-empty. Only a successful check
/// permits deletion of the source records.
fn read_back<'a>(dir: &Path, names: impl Iterator<Item = &'a str>) -> Result<()> {
    for name in names {
        let path = dir.join(name);
        let bytes = std::fs::read(&path)
            .with_context(|| format!("could not read back {}", path.display()))?;
        if bytes.is_empty() {
            bail!("{} is empty after it was written", path.display());
        }
    }
    Ok(())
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

/// Each unit's row. Without a summary every percentage is null: not measured.
fn units_json(layout: &Layout, s: Option<&metrics::Summary>) -> Vec<Value> {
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
                "pct": s.and_then(|s| s.units[i]),
                "available": s.map(|s| s.available[i]),
                "recipe": info.and_then(|u| u.recipe.as_ref().map(recipe_json)),
                "note": info.and_then(|u| u.note),
            })
        })
        .collect()
}

fn diagnostics_json(layout: &Layout, s: Option<&metrics::Summary>) -> Vec<Value> {
    layout
        .diagnostics
        .iter()
        .enumerate()
        .map(|(i, name)| {
            json!({
                "key": layout.key(name),
                "name": name,
                "pct": s.and_then(|s| s.diagnostics[i]),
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

/// The note on a Mac run that read no chip counters.
const NO_CHIP_MAC: &str = "chip counters: none";

/// The note on a run whose GPU energy read 0 while the GPU was powered.
const ZERO_ENERGY: &str = "GPU energy read 0 while the GPU was powered, so no power is reported";

/// Whether the run's GPU energy was 0 throughout, with the GPU powered for part of it.
fn zero_energy(r: &Input) -> bool {
    let zero = r.clock_power.is_some_and(|c| c.power_w == Some(0.0));
    let in_run = |s: &&collect::Span| s.end_ns > r.t_start && s.start_ns < r.t_end;
    zero && r.spans.iter().filter(in_run).any(|s| s.powered > 0)
}

fn report_json(r: &Input) -> Result<String> {
    let m = r.measured;
    let mut notes = m.notes.to_vec();
    if !m.chip_reads && r.gpu_util_source.starts_with("ioreport") {
        notes.push(NO_CHIP_MAC.to_string());
    }
    let zero = zero_energy(r);
    if zero {
        notes.push(ZERO_ENERGY.to_string());
    }
    let (exit, signal) = match r.exit {
        Exit::Code(c) => (Some(c), None),
        Exit::Signal(s) => (None, Some(s)),
    };
    let summary = m.summary;
    let layout = m.layout;
    let rows = summary.is_some() || !m.chip_reads;
    let mut results = json!({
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
        "units": rows.then(|| units_json(layout, summary)),
        "diagnostics": rows.then(|| diagnostics_json(layout, summary)),
        "rates": summary.map(|_| rates_json(r, layout)),
    });
    if let Some(c) = r.clock_power {
        let covered = c.time_coverage >= metrics::MIN_GPU_UTIL_COVERAGE;
        let known = c.clock_coverage >= metrics::MIN_GPU_UTIL_COVERAGE && covered;
        results["gpu_clock_mhz"] = json!(c.clock_mhz.filter(|_| known));
        if c.clock_mhz.is_some() {
            results["gpu_clock_coverage"] = json!(c.clock_coverage);
        }
        results["gpu_power_w"] = json!(c.power_w.filter(|_| !zero && covered));
        if c.power_w.is_some() {
            results["gpu_power_coverage"] = json!(c.time_coverage);
        }
    }
    if let Some(t) = r.memory_traffic {
        results["memory_traffic_gbs"] = json!(t.gbs);
        if let Some(share) = t.share_of(t.gbs) {
            results["memory_traffic_share_pct"] = json!(share);
        }
    }
    let id = r.identity;
    let mut report = json!({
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
        "notes": notes,
    });
    if r.clock_power.is_some() {
        report["t_start_unix_ns"] = json!(r.t_start);
    }
    if !m.libraries.is_empty() {
        let libs: serde_json::Map<String, Value> = (m.libraries.iter())
            .map(|(name, version)| ((*name).to_string(), json!(version)))
            .collect();
        report["measurement"]["libraries"] = Value::Object(libs);
    }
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

fn csv_text(s: &str) -> String {
    if s.contains([',', '"', '\n']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

/// Every counter's mean in every bin of the capture, kept or not, with why a bin was left
/// out. Times are seconds from the run's start, negative before it. `mean` is the
/// counter's own, before any powered fraction; `rows` is what the 95% rule reads.
fn counters_csv(r: &Input) -> String {
    let mut o = String::from(
        "t_start_s,t_end_s,counter_id,counter_name,samples,incomplete_samples,mean,kept,reason,rows\n",
    );
    let at = |t: u64| csv_num((i128::from(t) - i128::from(r.t_start)) as f64 / 1e9);
    for c in r.counter_rows {
        let usable = c.mean.filter(|m| m.is_finite());
        let bounds = (c.start_ns, c.end_ns);
        let kept = r.samples.iter().any(|s| (s.start_ns, s.end_ns) == bounds);
        let discard = (r.discarded.iter())
            .find(|d| (d.start_ns, d.end_ns) == bounds)
            .map(|d| d.reason);
        let reasons = [discard];
        let reason = reasons.into_iter().flatten().collect::<Vec<_>>().join(";");
        let _ = writeln!(
            o,
            "{},{},{},{},{},{},{},{},{},{}",
            at(c.start_ns),
            at(c.end_ns),
            c.id,
            csv_text(&c.name),
            c.samples,
            c.incomplete,
            usable.map_or(String::new(), |m| m.to_string()),
            kept,
            reason,
            c.rows
        );
    }
    o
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
/// `samples.csv`'s times, they give `report.json`'s GPU-Util. Where the device reads a
/// clock and power, the readings and the intervals it read are two streams that need not
/// align, and each appears once with its own bounds: an interval and a reading with the
/// same bounds share a row, an interval with no such reading has its GPU-Util and source
/// blank, and a reading with no such interval has its clock, ticks and energy blank. An
/// interval adds its share inside the run: `gpu_clock_mhz`, the mean over
/// the powered ticks the frequency table covers; `gpu_powered_ticks`, those ticks, the
/// clock's weight; `gpu_energy_mj`, from the one channel the whole run reads
/// (`collect::window_channel`); and `gpu_all_powered_ticks`, the ticks in every powered
/// state, covered or not, which decide whether a zero energy is reported (`zero_energy`). The run's power in watts is `sum(gpu_energy_mj) / (1000 *
/// sum(t_end_s - t_start_s))` over the rows that have an interval, null if any of them
/// lacks energy. If the energy is zero
/// throughout a powered run, the report's power is null and the CSV's energy stays 0
/// (`zero_energy`). A stretch with no row is a gap.
fn gpu_util_csv(r: &Input) -> String {
    let mut o = String::from("t_start_s,t_end_s,gpu_util_pct,source");
    let timed = !r.spans.is_empty();
    if timed {
        o.push_str(",gpu_clock_mhz,gpu_powered_ticks,gpu_energy_mj,gpu_all_powered_ticks");
    }
    o.push('\n');
    let energy = collect::window_channel(r.spans, r.t_start, r.t_end);
    let usable = || r.util.iter().filter(|u| u.is_usable());
    let rows = if timed {
        let (mut util, mut spans) = (usable().peekable(), r.spans.iter().peekable());
        let mut rows = Vec::new();
        loop {
            let key = |s: &collect::Span| (s.start_ns, s.end_ns);
            let order = match (util.peek(), spans.peek()) {
                (None, None) => break,
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (Some(u), Some(s)) => (u.start_ns, u.end_ns).cmp(&key(s)),
            };
            let read = (order != std::cmp::Ordering::Greater)
                .then(|| util.next())
                .flatten();
            let span = (order != std::cmp::Ordering::Less)
                .then(|| spans.next())
                .flatten();
            let (start, end) = read.map_or_else(
                || key(span.expect("a span when no reading")),
                |u| (u.start_ns, u.end_ns),
            );
            rows.push((start, end, read, span));
        }
        rows
    } else {
        usable()
            .map(|u| (u.start_ns, u.end_ns, Some(u), None))
            .collect()
    };
    for (start, end, u, span) in rows {
        let (lo, hi) = (start.max(r.t_start), end.min(r.t_end));
        if hi <= lo {
            continue;
        }
        let blank = |v: Option<f64>| v.map_or(String::new(), |v| v.to_string());
        let _ = write!(
            o,
            "{},{},{},{}",
            secs(r, lo),
            secs(r, hi),
            blank(u.map(|u| u.value)),
            u.map_or("", |u| (r.util_label)(u.source))
        );
        if timed && span.is_none() {
            o.push_str(",,,,");
        }
        if let Some(s) = span {
            let share = s.share(r.t_start, r.t_end);
            let clock = (s.covered > 0).then(|| s.mhz_ticks / s.covered as f64);
            let _ = write!(
                o,
                ",{},{},{},{}",
                blank(clock),
                s.covered as f64 * share,
                blank(energy(s).map(|e| e * share)),
                s.powered as f64 * share,
            );
        }
        o.push('\n');
    }
    o
}

/// The DCS histogram of each interval, cut to the run and timed like `gpu_util.csv`: the
/// samples counted in each bin, lowest first; an interval with no samples is all zeros.
/// `report.json`'s `memory_traffic_gbs` recomputes from these rows. `None` when the
/// device has no such channel.
fn dcs_csv(r: &Input) -> Option<String> {
    let width = r.traffic_rows.iter().map(|t| t.bins.len()).max()?;
    let mut o = String::from("t_start_s,t_end_s");
    for i in 1..=width {
        let _ = write!(o, ",{}GB/s", 32 * i);
    }
    o.push('\n');
    for t in r.traffic_rows {
        let (lo, hi) = (t.start_ns.max(r.t_start), t.end_ns.min(r.t_end));
        if hi <= lo {
            continue;
        }
        let _ = write!(o, "{},{}", secs(r, lo), secs(r, hi));
        for i in 0..width {
            let _ = write!(o, ",{}", t.bins.get(i).copied().unwrap_or(0));
        }
        o.push('\n');
    }
    Some(o)
}

#[cfg(test)]
pub(super) mod tests;
