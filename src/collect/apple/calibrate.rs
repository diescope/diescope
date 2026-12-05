//! `diescope calibrate` on a Mac: runs a GPU load whose work Diescope counts itself under
//! `run --counters xctrace` and checks the report against it.
//!
//! The load is `load.swift`, embedded and compiled with `swiftc` when the check runs, so
//! the crate links no Metal bindings. Three runs, three kinds of verdict:
//!
//! 1. FP32 at full duty reads the load's own FLOP count, within `max(1.5 points, 5%)`.
//! 2. The step edge: the first bin above half the full-duty row count (F32's `samples` in
//!    counters.csv, over every bin, kept or not) starts within one 100 ms bin of the
//!    load's own step time on the run's clock.
//! 3. The idle level: IOReport intervals before the step are powered under 5%, and every
//!    counter bin has FP32 under 0.1%.
//!
//! Half duty is reported and not gated; a run whose kept bins cover too few whole seconds
//! reports that. The check tests FP32 at the load's measured throughput, 84% of peak on
//! the M4 Max; it does not establish peak throughput.
//!
//! The judging works on text: the load's output and the report folder's `report.json`,
//! `samples.csv`, `counters.csv` and `gpu_util.csv`, so tests run on
//! recorded files. Only `measure` needs a Mac.

use crate::calibrate::judge;
use anyhow::{bail, Context, Result};
use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

/// The load's source, compiled with `swiftc` at run time.
pub(crate) const LOAD_SOURCE: &str = include_str!("load.swift");

/// FP32 may differ from the load's count by the larger of these.
const TOLERANCE_PT: f64 = 1.5;
const TOLERANCE_REL: f64 = 0.05;
/// Whole seconds of the load the kept bins must cover for the FP32 verdict.
const MIN_SECONDS: usize = 3;
/// FP32 FLOPs a core does a cycle: 128 lanes, 2 FLOPs an FMA.
const FLOPS_PER_CORE_CYCLE: f64 = 256.0;
/// xctrace's counter bin, s.
const BIN_S: f64 = 0.1;
/// Idle: the GPU may be powered at most this share of an IOReport interval before the step,
/// and FP32 may read at most this where the counters have rows. Set from the M4 Max's
/// recorded step run (`src/testdata/m4max_step_*`, 2026-10-15): at most 2.50% powered and 0.0033%
/// FP32, so 2x and 30x those, rounded.
const IDLE_POWERED_MAX_PCT: f64 = 5.0;
const IDLE_FP32_MAX_PCT: f64 = 0.1;
/// Seconds of IOReport intervals before the step that the idle verdict needs, and the
/// full-duty bins for the level.
const MIN_IDLE_S: f64 = 1.0;
const MIN_LEVEL_BINS: usize = 10;
/// The step's load: seconds in all, and of them idle. The capture asked for at 2 s into
/// the run starts about 4 s in (xctrace's start takes 2 s), so the step lands about
/// 1.5 s into the kept bins, with the rest of the 10 s capture at full duty after it.
const STEP_TOTAL_S: f64 = 16.0;
const STEP_IDLE_S: f64 = 5.5;
/// The copy loads' buffer sizes in MiB, each moved both ways at full duty. Both stream
/// well past the cache; no measurement of the cache's size is on file.
const COPY_LOADS: [(u32, &str); 2] = [(2048, "copy_2048"), (1024, "copy_1024")];
/// The copy loads' names, as their verdicts carry them.
pub(crate) const COPY_NAMES: [&str; 2] = [COPY_LOADS[0].1, COPY_LOADS[1].1];
/// Each copy load must read at least this percent of the published peak.
const MEMORY_MIN_PCT: f64 = 80.0;
const CAPTURE_S: &str = "10";
const CAPTURE_AT: &str = "2";

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Outcome {
    Pass,
    Fail,
    CannotCheck,
    /// A number shown, not judged.
    Reported,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct Verdict {
    pub(crate) name: &'static str,
    pub(crate) result: Outcome,
    /// What was measured, what it was held against, the difference and the bound, as the
    /// table shows them; left out where there is none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) measured: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) expected: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) difference: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) bound: Option<String>,
    /// The measured values and bounds, or why the check could not run, stored in the
    /// calibration record.
    pub(crate) detail: String,
    #[serde(serialize_with = "numbers_as_json")]
    pub(crate) numbers: BTreeMap<&'static str, f64>,
    /// Whether this verdict counts toward the exit status.
    pub(crate) gated: bool,
}

/// A figure that isn't available is NaN in `numbers`, and is left out of the record.
fn numbers_as_json<S: serde::Serializer>(
    numbers: &BTreeMap<&'static str, f64>,
    out: S,
) -> std::result::Result<S::Ok, S::Error> {
    out.collect_map(numbers.iter().filter(|(_, v)| v.is_finite()))
}

impl Verdict {
    fn cannot(name: &'static str, gated: bool, why: impl Into<String>) -> Self {
        Verdict {
            name,
            result: Outcome::CannotCheck,
            measured: None,
            expected: None,
            difference: None,
            bound: None,
            detail: format!("can't check: {}", why.into()),
            numbers: BTreeMap::new(),
            gated,
        }
    }

    /// A ran-and-read, ungated run with no reading to show: the reason is the record's.
    fn absent(name: &'static str, why: String) -> Self {
        Verdict {
            result: Outcome::Reported,
            detail: format!("no reading: {why}"),
            ..Verdict::cannot(name, false, "")
        }
    }
}

/// What one run left behind, as text.
pub(crate) struct RunText {
    /// The load's own output: `second=K tflops=X`, `step_epoch=...`.
    pub(crate) load: String,
    pub(crate) report: String,
    pub(crate) samples: String,
    /// The report's `counters.csv`: every counter in every bin, kept or not.
    pub(crate) counters: String,
    /// The report's `gpu_util.csv`: IOReport's powered share by interval, which covers idle
    /// time the counters' bins do not.
    pub(crate) gpu_util: String,
}

/// One 100 ms chip bin of a report's `samples.csv`.
#[derive(Clone, Debug, PartialEq)]
struct Bin {
    start_s: f64,
    end_s: f64,
    fp32_pct: f64,
    powered_pct: f64,
}

fn parse_bins(csv: &str) -> Result<Vec<Bin>> {
    let mut lines = csv.lines();
    let header: Vec<&str> = lines
        .next()
        .context("samples.csv is empty")?
        .split(',')
        .collect();
    let col = |name: &str| {
        header
            .iter()
            .position(|h| *h == name)
            .with_context(|| format!("samples.csv has no {name} column"))
    };
    let (s, e, f, w) = (
        col("t_start_s")?,
        col("t_end_s")?,
        col("fp32_pct")?,
        col("gpu_powered_pct")?,
    );
    let mut bins = Vec::new();
    for (n, line) in lines.enumerate() {
        let cells: Vec<&str> = line.split(',').collect();
        let get = |i: usize| -> Result<f64> {
            cells
                .get(i)
                .and_then(|c| c.parse::<f64>().ok())
                .filter(|v| v.is_finite())
                .with_context(|| format!("samples.csv line {}: not a finite number", n + 2))
        };
        bins.push(Bin {
            start_s: get(s)?,
            end_s: get(e)?,
            fp32_pct: get(f)?,
            powered_pct: get(w)?,
        });
    }
    Ok(bins)
}

/// One 100 ms bin of the F32 counter in a report's `counters.csv`.
#[derive(Clone, Debug, PartialEq)]
struct RowBin {
    start_s: f64,
    /// The counter's `samples` in the bin: how many readings it had, which follows the GPU
    /// being active.
    samples: f64,
}

/// The F32 counter's bins of `counters.csv`, in file order. A bin left out of the report's
/// samples (`reason` `partial_rows` or `outside_run`) is read like any other.
fn parse_f32_rows(csv: &str) -> Result<Vec<RowBin>> {
    let mut lines = csv.lines();
    let header: Vec<&str> = lines
        .next()
        .context("counters.csv is empty")?
        .split(',')
        .collect();
    let col = |name: &str| {
        header
            .iter()
            .position(|h| *h == name)
            .with_context(|| format!("counters.csv has no {name} column"))
    };
    let (t, n, k) = (col("t_start_s")?, col("samples")?, col("counter_name")?);
    let mut bins = Vec::new();
    for (i, line) in lines.enumerate() {
        let cells: Vec<&str> = line.split(',').collect();
        if cells.get(k) != Some(&"F32 Utilization") {
            continue;
        }
        let get = |c: usize| -> Result<f64> {
            cells
                .get(c)
                .and_then(|x| x.parse::<f64>().ok())
                .filter(|v| v.is_finite())
                .with_context(|| format!("counters.csv line {}: not a finite number", i + 2))
        };
        bins.push(RowBin {
            start_s: get(t)?,
            samples: get(n)?,
        });
    }
    Ok(bins)
}

/// One IOReport interval of `gpu_util.csv`: when it ran, the share of it the GPU was
/// powered, and the clock it ran at with the ticks that weigh the clock.
struct Interval {
    start_s: f64,
    end_s: f64,
    powered_pct: Option<f64>,
    clock_mhz: Option<f64>,
    ticks: Option<f64>,
}

fn parse_intervals(csv: &str) -> Result<Vec<Interval>> {
    let mut lines = csv.lines();
    let header: Vec<&str> = lines
        .next()
        .context("gpu_util.csv is empty")?
        .split(',')
        .collect();
    let col = |name: &str| header.iter().position(|h| *h == name);
    let need = |name: &str| col(name).with_context(|| format!("gpu_util.csv has no {name} column"));
    let (s, e, u) = (need("t_start_s")?, need("t_end_s")?, need("gpu_util_pct")?);
    let (clock, ticks) = (col("gpu_clock_mhz"), col("gpu_powered_ticks"));
    lines
        .enumerate()
        .map(|(n, line)| {
            let cells: Vec<&str> = line.split(',').collect();
            let get = |i: usize| -> Result<Option<f64>> {
                match cells.get(i).map(|c| c.trim()) {
                    None | Some("") => Ok(None),
                    Some(c) => (c.parse::<f64>().ok())
                        .filter(|v| v.is_finite())
                        .map(Some)
                        .with_context(|| {
                            format!("gpu_util.csv line {}: not a finite number", n + 2)
                        }),
                }
            };
            let time =
                |i: usize| get(i)?.with_context(|| format!("gpu_util.csv line {}: no time", n + 2));
            Ok(Interval {
                start_s: time(s)?,
                end_s: time(e)?,
                powered_pct: get(u)?,
                clock_mhz: clock.map_or(Ok(None), get)?,
                ticks: ticks.map_or(Ok(None), get)?,
            })
        })
        .collect()
}

/// The load's rate by second of its run, in `unit` (tflops, or gbps for the copy).
fn load_seconds(text: &str, unit: &str) -> BTreeMap<u64, f64> {
    text.lines()
        .filter_map(|l| {
            let rest = l.strip_prefix("second=")?;
            let (k, v) = rest.split_once(&format!(" {unit}="))?;
            Some((k.parse().ok()?, v.parse().ok()?))
        })
        .collect()
}

fn load_value(text: &str, key: &str) -> Option<f64> {
    text.lines()
        .find_map(|l| l.strip_prefix(key)?.strip_prefix('=')?.parse().ok())
}

/// The stretches of the run the report's counters cover, `(start, end)` in run seconds,
/// from `counters.csv`: the bins with `kept` true, joined where they touch. The bins need
/// not be contiguous (a partial or missing bin leaves a gap), so this is read from the
/// bins and not from the report's prose note, which says only what was eligible.
pub(crate) fn kept_intervals(counters: &str) -> std::result::Result<Vec<(f64, f64)>, String> {
    let mut lines = counters.lines();
    let header: Vec<&str> = lines
        .next()
        .ok_or("counters.csv is empty")?
        .split(',')
        .collect();
    let col = |name: &str| {
        header
            .iter()
            .position(|h| *h == name)
            .ok_or(format!("counters.csv has no {name} column"))
    };
    let (s, e, k) = (col("t_start_s")?, col("t_end_s")?, col("kept")?);
    let mut bins: Vec<(f64, f64)> = Vec::new();
    for (i, line) in counters.lines().skip(1).enumerate() {
        let cells: Vec<&str> = line.split(',').collect();
        if cells.get(k) != Some(&"true") {
            continue;
        }
        let get = |c: usize| {
            cells
                .get(c)
                .and_then(|x| x.parse::<f64>().ok())
                .filter(|v| v.is_finite())
                .ok_or(format!("counters.csv line {}: not a finite number", i + 2))
        };
        bins.push((get(s)?, get(e)?));
    }
    bins.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let mut joined: Vec<(f64, f64)> = Vec::new();
    for (lo, hi) in bins {
        match joined.last_mut() {
            Some(last) if lo <= last.1 + 1e-6 => last.1 = last.1.max(hi),
            _ => joined.push((lo, hi)),
        }
    }
    Ok(joined)
}

/// What a report says that the checks use.
#[derive(Debug)]
struct ReportFacts {
    cores: f64,
    /// Where the kept bins lie, in run seconds: not contiguous in general.
    kept: Vec<(f64, f64)>,
    /// The run's t=0 on the wall clock, s: the one origin the load's seconds, the counter
    /// bins and the step are all placed on.
    t_start_unix_s: f64,
}

/// The report's numbers, or why one can't be used, as "the report has no X".
fn read_report(run: &RunText, need_kept: bool) -> std::result::Result<ReportFacts, String> {
    let report: Value =
        serde_json::from_str(&run.report).map_err(|e| format!("report.json: {e}"))?;
    let cores = report["gpu"]["name"].as_str().and_then(|g| {
        let (head, _) = g.split_once("-core GPU)")?;
        head.rsplit('(').next()?.parse::<f64>().ok()
    });
    let cores = cores.filter(|v| v.is_finite() && *v > 0.0);
    let kept = kept_intervals(&run.counters)?;
    let start = report["t_start_unix_ns"].as_u64();
    match (cores, start, !need_kept || !kept.is_empty()) {
        (Some(cores), Some(ns), true) => Ok(ReportFacts {
            cores,
            kept,
            t_start_unix_s: ns as f64 / 1e9,
        }),
        (cores, start, kept_any) => {
            let missing: Vec<&str> = [
                ("core count", cores.is_none()),
                ("t_start_unix_ns", start.is_none()),
                ("kept bins", !kept_any),
            ]
            .iter()
            .filter_map(|(n, m)| m.then_some(*n))
            .collect();
            Err(format!("the report has no usable {}", missing.join(", ")))
        }
    }
}

/// The GPU's mean clock over `spans` (run seconds), from `gpu_util.csv`'s intervals: each
/// interval's clock weighed by its powered ticks inside the spans.
fn judged_clock(intervals: &[Interval], spans: &[(f64, f64)]) -> std::result::Result<f64, String> {
    let (mut weight, mut total) = (0.0, 0.0);
    for i in intervals {
        let (Some(mhz), Some(ticks)) = (i.clock_mhz.filter(|m| *m > 0.0), i.ticks) else {
            continue;
        };
        let len = i.end_s - i.start_s;
        let inside: f64 = (spans.iter())
            .map(|w| (i.end_s.min(w.1) - i.start_s.max(w.0)).max(0.0))
            .sum();
        if len > 0.0 && inside > 0.0 {
            let w = ticks * inside / len;
            weight += w;
            total += w * mhz;
        }
    }
    if weight > 0.0 {
        Ok(total / weight)
    } else {
        Err("gpu_util.csv has no clocked interval inside the judged seconds".into())
    }
}

/// The mean of `column` in `samples.csv` over `spans` (run seconds): the bins whose middle
/// lies inside one, so the reading covers the same seconds as the work. A row whose time or
/// `column` cell is missing or not a finite number is an error naming the row.
fn column_mean(csv: &str, column: &str, spans: &[(f64, f64)]) -> std::result::Result<f64, String> {
    let mut lines = csv.lines();
    let head: Vec<&str> = lines
        .next()
        .ok_or("samples.csv is empty")?
        .split(',')
        .collect();
    let at = |name: &str| {
        head.iter()
            .position(|h| *h == name)
            .ok_or(format!("samples.csv has no {name} column"))
    };
    let (s, e, c) = (at("t_start_s")?, at("t_end_s")?, at(column)?);
    let mut inside = Vec::new();
    for (n, line) in lines.enumerate() {
        let cells: Vec<&str> = line.split(',').collect();
        let cell = |i: usize, name: &str| {
            (cells.get(i).and_then(|v| v.parse::<f64>().ok()))
                .filter(|v| v.is_finite())
                .ok_or(format!(
                    "samples.csv line {}: {name} is not a finite number",
                    n + 2
                ))
        };
        let mid = (cell(s, "t_start_s")? + cell(e, "t_end_s")?) / 2.0;
        let value = cell(c, column)?;
        if spans.iter().any(|w| w.0 <= mid && mid < w.1) {
            inside.push(value);
        }
    }
    match inside.len() {
        0 => Err("samples.csv has no bin inside the judged seconds".into()),
        n => Ok(inside.iter().sum::<f64>() / n as f64),
    }
}

/// The load's whole seconds the kept bins cover: their rates, which seconds they are, and
/// where they lie on the run's clock.
struct Judged {
    rates: BTreeMap<u64, f64>,
    seconds: Vec<u64>,
    spans: Vec<(f64, f64)>,
}

/// Why the load's seconds can't be judged: too few are covered, or an input is wrong.
enum Gap {
    Short(String),
    Input(String),
}

/// The load's whole seconds that the kept bins cover: their rates (in `unit`), which
/// seconds they are, and where those lie on the run's clock. The load's seconds count from
/// its first dispatch, placed on the run's clock through `start_epoch`.
fn judged_seconds(
    run: &RunText,
    facts: &ReportFacts,
    unit: &str,
) -> std::result::Result<Judged, Gap> {
    let rates = load_seconds(&run.load, unit);
    if rates.is_empty() {
        return Err(Gap::Input("the load printed no second= lines".into()));
    }
    if let Some((k, _)) = rates.iter().find(|(_, v)| !v.is_finite()) {
        let why = format!("the load printed a non-finite rate for second {k}");
        return Err(Gap::Input(why));
    }
    let Some(start) = load_value(&run.load, "start_epoch").filter(|s| s.is_finite()) else {
        return Err(Gap::Input("the load printed no finite start_epoch".into()));
    };
    let origin = start - facts.t_start_unix_s;
    // Second 0 holds Metal's start-up; a partly covered second is uncounted.
    let inside: Vec<u64> = rates
        .keys()
        .copied()
        .filter(|&k| {
            let (lo, hi) = (origin + k as f64, origin + (k + 1) as f64);
            k >= 1
                && facts
                    .kept
                    .iter()
                    .any(|w| w.0 <= lo + 1e-6 && hi <= w.1 + 1e-6)
        })
        .collect();
    if inside.len() < MIN_SECONDS {
        return Err(Gap::Short(format!(
            "{} whole seconds of the load covered by kept bins, {MIN_SECONDS} needed",
            inside.len()
        )));
    }
    let spans = (inside.iter())
        .map(|&k| (origin + k as f64, origin + (k + 1) as f64))
        .collect();
    Ok(Judged {
        rates,
        seconds: inside,
        spans,
    })
}

/// FP32 against the load's count, for the full-duty verdict and the half-duty report.
fn fp32_numbers(name: &'static str, gated: bool, run: &RunText) -> Verdict {
    let cannot = |why: String| Verdict::cannot(name, gated, why);
    let facts = match read_report(run, gated) {
        Ok(f) => f,
        Err(why) => return cannot(why),
    };
    let Judged {
        rates,
        seconds: inside,
        spans,
    } = match judged_seconds(run, &facts, "tflops") {
        Ok(j) => j,
        Err(Gap::Short(short)) if !gated => {
            let read = parse_intervals(&run.gpu_util).map(drop);
            return match read.and_then(|()| parse_bins(&run.samples).map(drop)) {
                Ok(()) => Verdict::absent(name, short),
                Err(e) => cannot(format!("{e:#}")),
            };
        }
        Err(Gap::Short(why) | Gap::Input(why)) => return cannot(why),
    };
    let clock = match parse_intervals(&run.gpu_util) {
        Ok(i) => judged_clock(&i, &spans),
        Err(e) => Err(format!("{e:#}")),
    };
    let clock_mhz = match clock {
        Ok(c) => c,
        Err(why) => return cannot(why),
    };
    let fp32_pct = match column_mean(&run.samples, "fp32_pct", &spans) {
        Ok(v) => v,
        Err(why) => return cannot(why),
    };
    let tflops = inside.iter().map(|k| rates[k]).sum::<f64>() / inside.len() as f64;
    let expected = 100.0 * tflops * 1e12 / (facts.cores * FLOPS_PER_CORE_CYCLE * clock_mhz * 1e6);
    let diff = fp32_pct - expected;
    let allowed = TOLERANCE_PT.max(TOLERANCE_REL * expected);
    if ![tflops, expected, diff, allowed]
        .iter()
        .all(|v| v.is_finite())
    {
        return cannot(
            "the numbers give an expected FP32 that isn't finite (a clock or rate out of range)"
                .into(),
        );
    }
    let result = match (gated, diff.abs() <= allowed) {
        (false, _) => Outcome::Reported,
        (true, true) => Outcome::Pass,
        (true, false) => Outcome::Fail,
    };
    Verdict {
        name,
        result,
        measured: Some(format!("{fp32_pct:.2}%")),
        expected: Some(format!("{expected:.2}%")),
        difference: Some(format!("{diff:+.2} points")),
        bound: Some(format!("{allowed:.2} points")),
        detail: format!(
            "FP32 read {:.2}%; the load's count is {expected:.2}% ({tflops:.3} TFLOPS over \
             load seconds {} to {}, of {} cores x 256 FLOPs x {clock_mhz:.0} MHz). Off by \
             {diff:+.2} points; the bound is {allowed:.2}.",
            fp32_pct,
            inside[0],
            inside[inside.len() - 1],
            facts.cores,
        ),
        numbers: BTreeMap::from([
            ("read_pct", fp32_pct),
            ("expected_pct", expected),
            ("diff_points", diff),
            ("bound_points", allowed),
            ("tflops", tflops),
            ("clock_mhz", clock_mhz),
        ]),
        gated,
    }
}

pub(crate) fn judge_full(run: &RunText) -> Verdict {
    fp32_numbers("fp32", true, run)
}

pub(crate) fn judge_half(run: &RunText) -> Verdict {
    fp32_numbers("half_duty", false, run)
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    let n = v.len();
    if n % 2 == 1 {
        v[n / 2]
    } else {
        (v[n / 2 - 1] + v[n / 2]) / 2.0
    }
}

/// The step run's two verdicts: the edge, then the idle level.
pub(crate) fn judge_step(run: &RunText) -> [Verdict; 2] {
    let both = |why: String| {
        [
            Verdict::cannot("edge", true, why.clone()),
            Verdict::cannot("idle", true, why),
        ]
    };
    let facts = match read_report(run, true) {
        Ok(f) => f,
        Err(why) => return both(why),
    };
    let bins = match parse_bins(&run.samples) {
        Ok(b) => b,
        Err(e) => return both(format!("{e:#}")),
    };
    let intervals = match parse_intervals(&run.gpu_util) {
        Ok(i) => i,
        Err(e) => return both(format!("{e:#}")),
    };
    let Some(epoch) = load_value(&run.load, "step_epoch") else {
        return both("the load printed no step_epoch".into());
    };
    let t0 = facts.t_start_unix_s;
    let step = epoch - t0;
    let idle_v = judge_idle(
        step,
        load_value(&run.load, "start_epoch").map(|e| e - t0),
        &bins,
        &intervals,
    );
    let both = |why: String| [Verdict::cannot("edge", true, why), idle_v.clone()];
    let rows = match parse_f32_rows(&run.counters) {
        Ok(r) => r,
        Err(e) => return both(format!("{e:#}")),
    };
    let plateau: Vec<f64> = rows
        .iter()
        .filter(|b| b.start_s >= step + 1.0)
        .map(|b| b.samples)
        .collect();
    if plateau.len() < MIN_LEVEL_BINS {
        return both(format!(
            "{} bins after the step, {MIN_LEVEL_BINS} needed to find the full-duty level \
             (the step was {step:.2} s into the run; the kept bins run {:.1} to {:.1} s)",
            plateau.len(),
            facts.kept.first().map_or(0.0, |w| w.0),
            facts.kept.last().map_or(0.0, |w| w.1)
        ));
    }
    let level = median(plateau);
    let half = level / 2.0;
    let Some(edge_bin) = rows.iter().find(|b| b.samples > half) else {
        return both(format!(
            "no bin above half the full-duty row count ({level:.0} samples)"
        ));
    };
    let started_late = rows.first() == Some(edge_bin) && edge_bin.start_s > step + BIN_S;
    let edge = if started_late {
        Verdict::cannot(
            "edge",
            true,
            format!(
                "the capture's first bin ({:.2} s) is already above half the row count; the \
                 step was {step:.2} s into the run",
                edge_bin.start_s
            ),
        )
    } else {
        let off = edge_bin.start_s - step;
        let ok = off.abs() <= BIN_S + 1e-9;
        Verdict {
            name: "edge",
            result: if ok { Outcome::Pass } else { Outcome::Fail },
            measured: Some(format!("{:.3} s", edge_bin.start_s)),
            expected: Some(format!("{step:.3} s")),
            difference: Some(format!("{off:+.3} s")),
            bound: Some(format!("{BIN_S} s")),
            detail: format!(
                "Full-duty F32 samples per bin: {level:.0}. Edge threshold: {half:.0}. First bin \
                 start: {:.3} s. Step time: {step:.3} s. Difference: {off:+.3} s. Bound: \
                 {BIN_S} s.",
                edge_bin.start_s
            ),
            numbers: BTreeMap::from([
                ("step_s", step),
                ("edge_bin_start_s", edge_bin.start_s),
                ("off_s", off),
                ("level_samples", level),
                ("bound_s", BIN_S),
            ]),
            gated: true,
        }
    };
    [edge, idle_v]
}

/// The idle verdict: IOReport's powered share over the intervals from the load's start to
/// the step, and FP32 and the powered share in the counter bins that ended by the step.
/// Idle power-state residency uses IOReport intervals. Idle FP32 uses available counter bins.
fn judge_idle(step: f64, load_start: Option<f64>, bins: &[Bin], intervals: &[Interval]) -> Verdict {
    let Some(load_start) = load_start else {
        return Verdict::cannot("idle", true, "the load printed no start_epoch");
    };
    let idle: Vec<(&Interval, f64)> = (intervals.iter())
        .filter(|i| i.start_s >= load_start && i.end_s <= step)
        .filter_map(|i| Some((i, i.powered_pct?)))
        .collect();
    let seconds: f64 = idle.iter().map(|(i, _)| i.end_s - i.start_s).sum();
    if seconds < MIN_IDLE_S {
        return Verdict::cannot(
            "idle",
            true,
            format!(
                "{seconds:.2} s of IOReport intervals between the load's start and the step, \
                 {MIN_IDLE_S} s needed (the load started {load_start:.2} s into the run; the step \
                 was {step:.2} s)"
            ),
        );
    }
    let max_powered = idle.iter().map(|(_, p)| *p).fold(f64::MIN, f64::max);
    let rows: Vec<&Bin> = bins.iter().filter(|b| b.end_s <= step).collect();
    let max_fp32 = rows.iter().map(|b| b.fp32_pct).fold(f64::MIN, f64::max);
    let max_counter_powered = rows.iter().map(|b| b.powered_pct).fold(f64::MIN, f64::max);
    let bins_powered = max_counter_powered >= 100.0;
    let fp32_ok = rows.is_empty() || (max_fp32 < IDLE_FP32_MAX_PCT && !bins_powered);
    let ok = max_powered < IDLE_POWERED_MAX_PCT && fp32_ok;
    let fp32_text = if rows.is_empty() {
        "no counter bins before the step, so IOReport only was checked".to_string()
    } else if bins_powered {
        format!(
            "a counter bin with the GPU powered 100% of it, max {max_fp32:.4}% FP32 in {} bins",
            rows.len()
        )
    } else {
        format!("max {max_fp32:.4}% FP32 in {} bins", rows.len())
    };
    let bin_powered_text = if rows.is_empty() {
        String::new()
    } else {
        format!(" Maximum idle-bin gpu_powered_pct: {max_counter_powered:.2}%. Bound: under 100%.")
    };
    let mut numbers = BTreeMap::from([
        ("intervals", idle.len() as f64),
        ("seconds", seconds),
        ("max_powered_pct", max_powered),
        ("counter_bins", rows.len() as f64),
        ("powered_bound_pct", IDLE_POWERED_MAX_PCT),
        ("fp32_bound_pct", IDLE_FP32_MAX_PCT),
    ]);
    if !rows.is_empty() {
        numbers.insert("max_fp32_pct", max_fp32);
        numbers.insert("max_counter_powered_pct", max_counter_powered);
    }
    Verdict {
        name: "idle",
        result: if ok { Outcome::Pass } else { Outcome::Fail },
        measured: Some(format!("max {max_powered:.2}% powered, {fp32_text}")),
        expected: None,
        difference: None,
        bound: Some(format!(
            "powered under {IDLE_POWERED_MAX_PCT}%, FP32 under {IDLE_FP32_MAX_PCT}%"
        )),
        detail: format!(
            "Over {} IOReport intervals ({seconds:.2} s) between the load's start and the step, \
             the GPU was powered at most {max_powered:.2}% of an interval; the bound is under \
             {IDLE_POWERED_MAX_PCT}%. FP32 read {fp32_text}; the bound is under \
             {IDLE_FP32_MAX_PCT}%, and no counter bin may be powered 100% of it.{bin_powered_text}",
            idle.len()
        ),
        numbers,
        gated: true,
    }
}

/// 0 when every gated verdict passed, 1 when one failed, else 2 when one couldn't be made.
pub(crate) fn exit_status(verdicts: &[Verdict]) -> u8 {
    let gated = || verdicts.iter().filter(|v| v.gated);
    if gated().any(|v| v.result == Outcome::Fail) {
        1
    } else if gated().any(|v| v.result == Outcome::CannotCheck) {
        2
    } else {
        0
    }
}

fn result_word(o: Outcome) -> &'static str {
    match o {
        Outcome::Pass => "pass",
        Outcome::Fail => "fail",
        Outcome::CannotCheck => "can't check",
        Outcome::Reported => "reported",
    }
}

pub(crate) fn render(verdicts: &[Verdict]) -> String {
    let header = [
        "Check",
        "Result",
        "Measured",
        "Expected",
        "Difference",
        "Bound",
    ];
    let rows: Vec<[String; 6]> = verdicts
        .iter()
        .map(|v| {
            [
                v.name.to_string(),
                result_word(v.result).to_string(),
                v.measured.clone().unwrap_or_default(),
                v.expected.clone().unwrap_or_default(),
                v.difference.clone().unwrap_or_default(),
                v.bound.clone().unwrap_or_default(),
            ]
        })
        .collect();
    let widths: Vec<usize> = (0..6)
        .map(|c| {
            rows.iter()
                .map(|r| r[c].chars().count())
                .chain([header[c].len()])
                .max()
                .unwrap_or(0)
        })
        .collect();
    let line = |cells: Vec<&str>| {
        let cells: Vec<String> = cells
            .iter()
            .zip(&widths)
            .map(|(c, w)| format!("{c:<w$}"))
            .collect();
        format!("{}\n", cells.join("  ").trim_end())
    };
    let mut s = line(header.to_vec());
    for r in &rows {
        s += &line(r.iter().map(String::as_str).collect());
    }
    let said = |v: &&Verdict| {
        v.result == Outcome::CannotCheck || (v.result == Outcome::Reported && v.measured.is_none())
    };
    for v in verdicts.iter().filter(said) {
        let _ = writeln!(s, "{}: {}", v.name, v.detail);
    }
    if let Some(max) = verdicts
        .iter()
        .find(|v| v.name == "idle")
        .and_then(|v| v.numbers.get("max_counter_powered_pct"))
    {
        let _ = write!(
            s,
            "\nMaximum idle-bin gpu_powered_pct: {max:.2}%. Bound: under 100%.\n"
        );
    }
    s
}

/// The GPU a report names, as the record carries it.
pub(crate) struct GpuFacts {
    pub(crate) name: String,
    pub(crate) driver: Option<String>,
    pub(crate) chip: String,
    pub(crate) unit_table: String,
}

/// The FP32 unit as the report reads it, for the record to match unit by unit.
pub(crate) struct UnitFacts {
    pub(crate) name: String,
    pub(crate) key: String,
    pub(crate) recipe: Value,
}

/// What a finished check gives the record.
pub(crate) struct Done {
    pub(crate) gpu: GpuFacts,
    pub(crate) unit: UnitFacts,
    /// The memory unit, when the chip's table has one: then the copy loads ran.
    pub(crate) memory: Option<UnitFacts>,
    pub(crate) verdicts: Vec<Verdict>,
    pub(crate) swiftc_version: String,
}

/// How a check ends: with verdicts, or with an exit status and nothing to record.
pub(crate) type Finished = std::result::Result<Done, u8>;

/// The GPU and FP32 unit the full-duty report names, or the field it lacks.
fn identity(report: &str) -> Result<(GpuFacts, UnitFacts)> {
    let r: Value = serde_json::from_str(report).context("report.json isn't JSON")?;
    let text = |p: &str| r.pointer(p).and_then(Value::as_str).map(String::from);
    let need = |p: &str| text(p).with_context(|| format!("the report has no {p}"));
    let unit = r
        .pointer("/results/units/0")
        .context("the report has no FP32 unit")?;
    let gpu = GpuFacts {
        name: need("/gpu/name")?,
        driver: text("/gpu/driver"),
        chip: need("/gpu/chip")?,
        unit_table: need("/gpu/unit_table")?,
    };
    let unit = UnitFacts {
        name: unit["name"]
            .as_str()
            .context("the FP32 unit has no name")?
            .into(),
        key: unit["key"]
            .as_str()
            .context("the FP32 unit has no key")?
            .into(),
        recipe: unit
            .get("recipe")
            .cloned()
            .context("the FP32 unit has no recipe")?,
    };
    Ok((gpu, unit))
}

/// The memory unit the report names, if its table has one.
fn memory_unit(report: &str) -> Option<UnitFacts> {
    let r: Value = serde_json::from_str(report).ok()?;
    let unit = (r["results"]["units"].as_array()?.iter()).find(|u| u["class"] == "memory")?;
    Some(UnitFacts {
        name: unit["name"].as_str()?.into(),
        key: unit["key"].as_str()?.into(),
        recipe: unit.get("recipe")?.clone(),
    })
}

/// One copy load's counter reading against its own bytes, over the whole seconds the kept
/// bins cover. The unit's reading is the production analysis's, from `samples.csv`.
fn judge_copy(name: &'static str, run: &RunText) -> Verdict {
    let cannot = |why: String| Verdict::cannot(name, false, why);
    let facts = match read_report(run, true) {
        Ok(f) => f,
        Err(why) => return cannot(why),
    };
    let Some(unit) = memory_unit(&run.report) else {
        return cannot("the report has no memory unit".into());
    };
    let chip = serde_json::from_str::<Value>(&run.report)
        .ok()
        .and_then(|r| r["gpu"]["chip"].as_str().map(String::from));
    let Some(peak) = super::units::published_peak_gbs(chip.as_deref(), Some(facts.cores as u32))
    else {
        return cannot(format!(
            "no published memory bandwidth for this chip with {} GPU cores",
            facts.cores
        ));
    };
    let Judged {
        rates,
        seconds: inside,
        spans,
    } = match judged_seconds(run, &facts, "gbps") {
        Ok(j) => j,
        Err(Gap::Short(why) | Gap::Input(why)) => return cannot(why),
    };
    let column = format!("{}_pct", unit.key);
    let pct = match column_mean(&run.samples, &column, &spans) {
        Ok(v) => v,
        Err(why) => return cannot(why),
    };
    let wall = inside.iter().map(|k| rates[k]).sum::<f64>() / inside.len() as f64;
    let counter = pct / 100.0 * peak;
    let (implied, diff) = (peak * wall / counter, 100.0 * (counter - wall) / wall);
    if ![wall, counter, implied, diff].iter().all(|v| v.is_finite()) {
        return cannot("the counter or the load read no bytes in the judged seconds".into());
    }
    Verdict {
        name,
        result: Outcome::Reported,
        measured: Some(format!("{counter:.1} GB/s, {pct:.1}% of {peak:.0}")),
        expected: Some(format!("{wall:.1} GB/s")),
        difference: Some(format!("{diff:+.1}%")),
        bound: None,
        detail: format!(
            "{}: {counter:.1} GB/s; published peak: {peak:.0} GB/s; share: {pct:.1}%; load: \
             {wall:.1} GB/s; load seconds: {} to {}; implied peak: {implied:.1} GB/s.",
            unit.name,
            inside[0],
            inside[inside.len() - 1],
        ),
        numbers: BTreeMap::from([
            ("counter_gbs", counter),
            ("counter_pct", pct),
            ("wall_gbs", wall),
            ("diff_pct", diff),
            ("implied_peak_gbs", implied),
            ("peak_gbs", peak),
        ]),
        gated: false,
    }
}

/// The memory unit's verdict from its copy loads: the spread of the implied peaks, as
/// `judge::spread` measures it, is within `IMPLIED_PEAK_SPREAD`, and every load reads at
/// least 80% of the published peak. Every load is one `judge_copy` read.
fn judge_memory(loads: &[Verdict]) -> Verdict {
    let mut implied: Vec<f64> = loads
        .iter()
        .map(|l| l.numbers["implied_peak_gbs"])
        .collect();
    let spread = judge::spread(&mut implied);
    let shares = || loads.iter().map(|l| l.numbers["counter_pct"]);
    let lowest = shares().fold(f64::INFINITY, f64::min);
    let ceiling = shares().fold(0.0, f64::max);
    let ok = spread <= judge::IMPLIED_PEAK_SPREAD && lowest >= MEMORY_MIN_PCT;
    let bound = 100.0 * judge::IMPLIED_PEAK_SPREAD;
    Verdict {
        name: "memory",
        result: if ok { Outcome::Pass } else { Outcome::Fail },
        measured: Some(format!(
            "implied peak spread {:.1}%, lowest share {lowest:.1}%",
            100.0 * spread
        )),
        expected: None,
        difference: None,
        bound: Some(format!(
            "spread at most {bound:.0}%, share at least {MEMORY_MIN_PCT:.0}%"
        )),
        detail: format!(
            "Implied peak spread: {:.1}%; maximum: {bound:.0}%; lowest share: {lowest:.1}%; \
             minimum: {MEMORY_MIN_PCT:.0}%.",
            100.0 * spread
        ),
        numbers: BTreeMap::from([
            ("spread_pct", 100.0 * spread),
            ("lowest_pct", lowest),
            ("ceiling_pct", ceiling),
            ("spread_bound_pct", bound),
            ("share_bound_pct", MEMORY_MIN_PCT),
        ]),
        gated: true,
    }
}

/// A folder removed when it goes out of scope.
struct TempDir(PathBuf);

impl TempDir {
    fn new_in(base: &Path) -> Result<Self> {
        let name = format!(
            "diescope-calibrate-{}-{}",
            std::process::id(),
            crate::time::now_ns()
        );
        let path = base.join(name);
        std::fs::create_dir(&path)
            .with_context(|| format!("could not make a temporary folder in {}", base.display()))?;
        Ok(TempDir(path))
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Ctrl-C or SIGTERM ended a run.
#[derive(Debug)]
struct Stopped;

impl std::fmt::Display for Stopped {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("stopped")
    }
}

impl std::error::Error for Stopped {}

/// swiftc's first line of `--version`, or why it isn't there.
fn swiftc_version(swiftc: &str) -> std::result::Result<String, String> {
    let out = Command::new(swiftc)
        .arg("--version")
        .stdin(Stdio::null())
        .output()
        .map_err(|_| "swiftc is unavailable".to_string())?;
    if !out.status.success() {
        return Err(format!("{swiftc} --version failed"));
    }
    let text = String::from_utf8_lossy(&out.stdout);
    Ok(text.lines().next().unwrap_or("").trim().to_string())
}

/// Compiles the embedded load into `dir` and gives its path, or why swiftc couldn't.
fn build_load(swiftc: &str, dir: &Path) -> std::result::Result<PathBuf, String> {
    let (src, bin) = (dir.join("load.swift"), dir.join("load"));
    std::fs::write(&src, LOAD_SOURCE).map_err(|e| format!("could not write the load: {e}"))?;
    let out = Command::new(swiftc)
        .args(["-O", "-o"])
        .arg(&bin)
        .arg(&src)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("could not start swiftc: {e}"))?;
    if out.status.success() {
        return Ok(bin);
    }
    let text = String::from_utf8_lossy(&out.stderr);
    let tail: Vec<&str> = text.lines().rev().take(5).collect();
    let tail: Vec<&str> = tail.into_iter().rev().collect();
    Err(format!(
        "swiftc couldn't build the load: {}",
        tail.join(" | ")
    ))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Case {
    Full,
    Step,
    Half,
    /// The copy load over buffers of this many MiB.
    Copy(u32),
}

impl Case {
    fn name(self) -> String {
        match self {
            Case::Full => "full".into(),
            Case::Step => "step".into(),
            Case::Half => "half".into(),
            Case::Copy(mib) => format!("copy-{mib}"),
        }
    }

    fn load_args(self) -> Vec<String> {
        match self {
            Case::Full => ["fma", "16", "1"].map(String::from).to_vec(),
            Case::Half => ["fma", "16", "0.5"].map(String::from).to_vec(),
            Case::Copy(mib) => ["copy", "16", "1"]
                .map(String::from)
                .into_iter()
                .chain([mib.to_string()])
                .collect(),
            Case::Step => vec![
                "step".into(),
                STEP_TOTAL_S.to_string(),
                STEP_IDLE_S.to_string(),
            ],
        }
    }
}

/// 128 plus SIGHUP, SIGINT or SIGTERM: what `run` exits with when a signal stopped it.
const STOP_EXITS: [u8; 3] = [129, 130, 143];

/// The number in an `ExitCode`, which std only lets us print.
fn exit_number(code: ExitCode) -> Option<u8> {
    let text = format!("{code:?}");
    let digits: String = text
        .trim_end_matches(')')
        .chars()
        .rev()
        .take_while(char::is_ascii_digit)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    digits.parse().ok()
}

/// Runs the load under `run --counters xctrace`, in this process, with the load's output
/// going to `<out>/<case>.load.txt`, and gives what it left. Real work: macOS with Xcode.
#[cfg(target_os = "macos")]
fn measure(case: Case, load: &Path, out: &Path) -> Result<RunText> {
    #[derive(clap::Parser)]
    struct Args {
        #[command(flatten)]
        run: crate::run::Options,
    }
    measure_with(case, load, out, &|args| {
        let argv = std::iter::once("diescope".to_string()).chain(args);
        let parsed = <Args as clap::Parser>::try_parse_from(argv)?;
        crate::run::run(parsed.run)
    })
}

#[cfg(not(target_os = "macos"))]
fn measure(_: Case, _: &Path, _: &Path) -> Result<RunText> {
    bail!("the Mac check runs on macOS only")
}

/// `measure`, with `run` the call that does the run, given `run`'s arguments.
fn measure_with(
    case: Case,
    load: &Path,
    out: &Path,
    run: &dyn Fn(Vec<String>) -> Result<ExitCode>,
) -> Result<RunText> {
    let report_dir = out.join(case.name());
    let load_out = out.join(format!("{}.load.txt", case.name()));
    let mut args: Vec<String> = [
        "--counters",
        "xctrace",
        "--capture-s",
        CAPTURE_S,
        "--capture-at",
        CAPTURE_AT,
        "--report",
    ]
    .map(String::from)
    .into();
    args.push(report_dir.display().to_string());
    args.extend(
        [
            "--",
            "sh",
            "-c",
            "load=$1; out=$2; shift 2; LOAD_PER_SECOND=1 exec \"$load\" \"$@\" >\"$out\" 2>&1",
            "sh",
        ]
        .map(String::from),
    );
    args.push(load.display().to_string());
    args.push(load_out.display().to_string());
    args.extend(case.load_args());
    let exit = run(args)?;
    if exit_number(exit).is_some_and(|n| STOP_EXITS.contains(&n)) {
        return Err(Stopped.into());
    }
    read_run(&report_dir, &load_out)
}

fn read_run(report_dir: &Path, load_out: &Path) -> Result<RunText> {
    let read = |p: PathBuf| {
        std::fs::read_to_string(&p).with_context(|| format!("could not read {}", p.display()))
    };
    Ok(RunText {
        load: read(load_out.to_path_buf())?,
        report: read(report_dir.join("report.json"))?,
        samples: read(report_dir.join("samples.csv"))?,
        counters: read(report_dir.join("counters.csv"))?,
        gpu_util: read(report_dir.join("gpu_util.csv"))?,
    })
}

/// One case's run: what it left, or why that can't be used. A stop is the outer error.
fn run_case(
    case: Case,
    load: &Path,
    out: &Path,
    measure: &dyn Fn(Case, &Path, &Path) -> Result<RunText>,
) -> std::result::Result<std::result::Result<RunText, String>, Stopped> {
    eprintln!("Calibration case: {}", case.name());
    let run = match measure(case, load, out) {
        Ok(r) => r,
        Err(e) if e.is::<Stopped>() => return Err(Stopped),
        Err(e) => return Ok(Err(format!("the {} run failed: {e:#}", case.name()))),
    };
    // The load prints its summary last, so a load that died has none.
    if !run.load.lines().any(|l| l.starts_with("mode=")) {
        let tail = run.load.lines().last().unwrap_or("no output");
        return Ok(Err(format!(
            "the {} load didn't finish: {tail}",
            case.name()
        )));
    }
    Ok(Ok(run))
}

fn cannot_run(why: &str) -> Finished {
    eprintln!("diescope calibrate: can't check: {why}");
    Err(2)
}

fn stopped() -> Finished {
    eprintln!("diescope calibrate: stopped; the reports so far are kept, no record written");
    Err(130)
}

/// Compiles the load, runs the three cases into `out`, judges them and prints the table.
pub(crate) fn check(
    out: &Path,
    swiftc: &str,
    tmp_base: &Path,
    measure: &dyn Fn(Case, &Path, &Path) -> Result<RunText>,
) -> Result<Finished> {
    let version = match swiftc_version(swiftc) {
        Ok(v) => v,
        Err(why) => return Ok(cannot_run(&why)),
    };
    if out.exists() && std::fs::read_dir(out).map_or(true, |mut d| d.next().is_some()) {
        bail!("{} isn't a new or empty folder", out.display());
    }
    std::fs::create_dir_all(out).with_context(|| format!("could not make {}", out.display()))?;
    let tmp = TempDir::new_in(tmp_base)?;
    let load = match build_load(swiftc, &tmp.0) {
        Ok(l) => l,
        Err(why) => return Ok(cannot_run(&why)),
    };
    let Ok(full) = run_case(Case::Full, &load, out, measure) else {
        return Ok(stopped());
    };
    let Ok(step) = run_case(Case::Step, &load, out, measure) else {
        return Ok(stopped());
    };
    let Ok(half) = run_case(Case::Half, &load, out, measure) else {
        return Ok(stopped());
    };
    let mut verdicts = vec![match &full {
        Ok(r) => judge_full(r),
        Err(why) => Verdict::cannot("fp32", true, why),
    }];
    match &step {
        Ok(r) => verdicts.extend(judge_step(r)),
        Err(why) => {
            verdicts.push(Verdict::cannot("edge", true, why));
            verdicts.push(Verdict::cannot("idle", true, why));
        }
    }
    let reading = half.as_ref().map(judge_half);
    verdicts.extend(reading.as_ref().ok().cloned());
    let mut unread = match &reading {
        Err(why) => Some(why.to_string()),
        Ok(v) if v.result == Outcome::CannotCheck => Some(format!("half duty: {}", v.detail)),
        Ok(_) => None,
    };
    let memory = full.as_ref().ok().and_then(|r| memory_unit(&r.report));
    let mut loads = Vec::new();
    for (mib, name) in COPY_LOADS.iter().filter(|_| memory.is_some()) {
        let Ok(copy) = run_case(Case::Copy(*mib), &load, out, measure) else {
            return Ok(stopped());
        };
        match copy.as_ref().map(|r| judge_copy(name, r)) {
            Ok(v) if v.result != Outcome::CannotCheck => loads.push(v),
            Ok(v) => unread = unread.or(Some(format!("{name}: {}", v.detail))),
            Err(why) => unread = unread.or(Some(why.to_string())),
        }
    }
    if memory.is_some() && unread.is_none() {
        let judged = judge_memory(&loads);
        verdicts.extend(loads);
        verdicts.push(judged);
    }
    print!("{}", render(&verdicts));
    if let Some(why) = unread {
        return Ok(cannot_run(&format!("no record: {why}")));
    }
    let identified = full
        .map_err(anyhow::Error::msg)
        .and_then(|r| identity(&r.report));
    match identified {
        Ok((gpu, unit)) => Ok(Ok(Done {
            gpu,
            unit,
            memory,
            verdicts,
            swiftc_version: version,
        })),
        Err(e) => Ok(cannot_run(&format!("no record: {e:#}"))),
    }
}

/// The check judging the run folders `dir` holds, `<case>/` and `<case>.load.txt` as `run`
/// leaves them in `--out`, with no compiler and no load.
pub(crate) fn replay(out: &Path, dir: &Path) -> Result<Finished> {
    let tmp = TempDir::new_in(&std::env::temp_dir())?;
    let swiftc = tmp.0.join("swiftc");
    let script = "#!/bin/sh\necho 'swiftc replay (no compiler)'\n";
    std::fs::write(&swiftc, script)?;
    std::fs::set_permissions(&swiftc, std::os::unix::fs::PermissionsExt::from_mode(0o755))?;
    let read = |case: Case, _: &Path, _: &Path| {
        let name = case.name();
        read_run(&dir.join(&name), &dir.join(format!("{name}.load.txt")))
    };
    check(out, &swiftc.display().to_string(), &tmp.0, &read)
}

/// The check on this Mac, its three or five report folders going to `out`.
pub(crate) fn run(out: &Path) -> Result<Finished> {
    #[cfg(target_os = "macos")]
    if let Err(e) = super::xctrace::xcode() {
        return Ok(cannot_run(&format!("{e:#}")));
    }
    check(out, "swiftc", &std::env::temp_dir(), &measure)
}

#[cfg(test)]
pub(crate) mod tests;
