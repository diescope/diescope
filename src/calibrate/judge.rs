//! What a load measured, and the verdict a unit's loads give. The rules shared by every
//! unit are here, FP32's too; each other unit's verdict is in `judge/<unit>.rs`.
//!

pub(crate) mod amd;
pub(super) mod dram;
pub(super) mod hbm;
pub(super) mod int;
pub(super) mod l1;
pub(super) mod l2;
pub(super) mod lsu;
pub(super) mod tensor;

use super::kernels::{Measured, On, MEASURED};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// A reading may differ from the one its work implies by this share of it, but never by
/// less than `MIN_TOLERANCE_POINTS` (`RELATIVE_TOLERANCE`).
const RELATIVE_TOLERANCE: f64 = 0.01;
const MIN_TOLERANCE_POINTS: f64 = 0.1;

/// The blocks must run for this share of the work window, or the load isn't the one
/// asked for (`MIN_COVERAGE`).
pub(super) const MIN_COVERAGE: f64 = 0.99;

/// The counter window may run this share longer than the work window before the GPU is
/// taken to have idled while the counters read (`COVERAGE_SLACK`).
const COVERAGE_SLACK: f64 = 0.001;

/// The usable samples must begin and end within this many seconds of the counter window.
/// A source that stops, or starts late, leaves a contiguous gap at an edge; a drain drops
/// one sample (`SAMPLE_MS`, 10 ms) and can land on an edge, so this allows two of them.
pub(super) const MAX_EDGE_GAP_S: f64 = 0.02;

/// Usable samples must cover this share of the counter window. The counters drop one
/// sample per drain (one in ten at `DRAIN_MS` over `SAMPLE_MS`), so about 90% is read.
pub(super) const MIN_SAMPLED: f64 = 0.8;

/// The implied peaks of a unit's loads may vary this share of their median at one clock
/// (`IMPLIED_PEAK_SPREAD`).
pub(crate) const IMPLIED_PEAK_SPREAD: f64 = 0.03;

/// How far the values stray: (max - min) over the median.
pub(crate) fn spread(values: &mut [f64]) -> f64 {
    values.sort_by(f64::total_cmp);
    (values[values.len() - 1] - values[0]) / values[values.len() / 2]
}

/// A counter's count may differ from the work launched by this share.
pub(super) const COUNT_TOLERANCE: f64 = 0.01;

/// A check for each load that sampled `count`: the count over the work launched in the work
/// window, within `COUNT_TOLERANCE` of 1.
pub(super) fn count_checks(
    points: &[Point],
    unit: &str,
    g: Geometry,
    count: &str,
) -> Vec<(bool, String)> {
    summed_checks(points, unit, g, &[count])
}

/// `count_checks` for a unit whose count is the sum of several counters.
pub(super) fn summed_checks(
    points: &[Point],
    unit: &str,
    g: Geometry,
    counts: &[&str],
) -> Vec<(bool, String)> {
    let total = |p: &Point| -> Option<f64> {
        counts
            .iter()
            .map(|c| p.count_rates.get(*c))
            .sum::<Option<f64>>()
    };
    (points.iter())
        .filter(|p| p.work > 0.0)
        .filter_map(|p| Some((p, total(p)? * p.window_s / p.work)))
        .map(|(p, ratio)| {
            let line = format!(
                "{unit} counted over launched {}: {ratio:.2}; tolerance: {:.0}%",
                at(g, p.blocks),
                100.0 * COUNT_TOLERANCE
            );
            ((ratio - 1.0).abs() <= COUNT_TOLERANCE, line)
        })
        .collect()
}

/// The peak a counter is a share of, per SM per cycle, from the load's own peak and
/// elapsed-cycle counts.
pub(super) fn counted_peak(p: &Point, peak: &str, cycles: &str) -> Option<f64> {
    let (peak, cycles) = (p.count_rates.get(peak)?, p.count_rates.get(cycles)?);
    (*cycles > 0.0).then(|| peak / cycles)
}

/// Inputs `p` lacks or can't use, as report lines for `unit`: each of `counts` (the
/// counter's count, its peak and the elapsed cycles) must have been read over the whole
/// counter window, and the peak and the cycles must be finite and above zero.
pub(super) fn count_problems(p: &Point, unit: &str, g: Geometry, counts: [&str; 3]) -> Vec<String> {
    read_problems(p, unit, g, &counts, 1)
}

/// Problems with each of `counts`: it must be read over the whole counter window and
/// finite, and above zero from the `positive_from`th on.
pub(super) fn read_problems(
    p: &Point,
    unit: &str,
    g: Geometry,
    counts: &[&str],
    positive_from: usize,
) -> Vec<String> {
    let here = at(g, p.blocks);
    let mut lines = Vec::new();
    for (i, &m) in counts.iter().enumerate() {
        match (p.count_rates.get(m), p.count_shortfalls.get(m)) {
            (_, Some(why)) => lines.push(format!("{unit} {here}: the count {m}: {why}")),
            (None, None) => lines.push(format!("{unit} {here}: the count {m} is missing")),
            (Some(v), None) => {
                let must_be_positive = i >= positive_from;
                if !v.is_finite() || (must_be_positive && *v <= 0.0) {
                    let need = if must_be_positive {
                        "finite and above 0"
                    } else {
                        "finite"
                    };
                    lines.push(format!(
                        "{unit} {here}: the count {m} reads {v}; it must be {need}"
                    ));
                }
            }
        }
    }
    lines
}

/// What the judge of a unit that counts its own work needs from the unit: its counters'
/// counts (summed), and where the unit has a peak twin, that count's peak and the SM
/// cycles, as the calibrate pass samples them, and what its peak counts per SM per cycle.
pub(super) struct Counted<'a> {
    pub(super) unit: &'static str,
    pub(super) counts: &'a [&'a str],
    /// The peak twin and the elapsed cycles; `None` where the unit has no such counter.
    pub(super) peak: Option<[&'a str; 2]>,
    pub(super) per: &'static str,
}

/// The work per SM per cycle that `p`'s counter implies: the work launched over the SM
/// cycles the work window ran, over the counter's share, in the unit the work counts.
pub(super) fn implied_peak(p: &Point, g: Geometry) -> Option<f64> {
    let share = p.counter_pct? / 100.0;
    let cycles = f64::from(g.sms) * p.clock_mhz? * 1e6 * p.window_s;
    (share > 0.0 && cycles > 0.0).then(|| p.work / cycles / share)
}

/// The spread of the implied peaks, with the clock the loads ran at: each load's peak is
/// per cycle at its own SM clock, which boost varies, so the line gives the clocks' range
/// and says so, or the one clock when they agree.
fn spread_line(unit: &str, points: &[Point], g: Geometry) -> Option<(bool, String)> {
    let min_sms = measured_on(unit, g.cc, g.table).map_or(1, |m| m.spread_min_sms);
    let at: Vec<(f64, f64)> = (points.iter())
        .filter(|p| p.blocks >= min_sms)
        .filter_map(|p| Some((implied_peak(p, g)?, p.clock_mhz?)))
        .collect();
    if at.len() < 2 {
        return None;
    }
    let s = spread(&mut at.iter().map(|(v, _)| *v).collect::<Vec<_>>());
    let lo = at.iter().map(|(_, c)| *c).fold(f64::INFINITY, f64::min);
    let hi = at.iter().map(|(_, c)| *c).fold(0.0, f64::max);
    let clocks = if format!("{lo:.0}") == format!("{hi:.0}") {
        format!("at {lo:.0} MHz")
    } else {
        format!("across {lo:.0} to {hi:.0} MHz, each load at its own clock")
    };
    let left_out = if min_sms > 1 {
        format!(
            "; loads under {min_sms} {}s left out: their clock disagrees with the counters'",
            g.block()
        )
    } else {
        String::new()
    };
    let line = format!(
        "{unit} implied peak spread: {:.1}% {clocks}; maximum: {:.0}%{left_out}",
        100.0 * s,
        100.0 * IMPLIED_PEAK_SPREAD
    );
    Some((s <= IMPLIED_PEAK_SPREAD, line))
}

/// The verdict on a unit judged the DRAM way, with a count that must equal its work:
/// inconclusive when a load can't be judged or its counts are missing, or the spread can't
/// be computed and nothing else failed, counts included; else a fail when a load that ran
/// reads nothing, full load misses the ceiling, a count strays from the work launched by
/// over 1%, or the implied peaks spread over 3%; else a pass. Blocks that ran for part of
/// the window don't make a load unusable: work and the counter's share shrink together
/// over the same window.
pub(super) fn judge_counted(c: &Counted<'_>, points: &[Point], g: Geometry) -> Judged {
    let unit = c.unit;
    let min = match ceiling(unit, g) {
        Ok(min) => min,
        Err(missing) => return missing,
    };
    let full = points.first().and_then(|p| p.counter_pct);
    let blocked: Vec<String> = (points.iter())
        .flat_map(|p| {
            let mut keys = c.counts.to_vec();
            keys.extend(c.peak.into_iter().flatten());
            let counts = read_problems(p, unit, g, &keys, c.counts.len());
            unusable(p, unit, g, None).into_iter().chain(counts)
        })
        .collect();
    if points.is_empty() || !blocked.is_empty() {
        let reasons = if blocked.is_empty() {
            vec!["nothing was measured".to_string()]
        } else {
            blocked
        };
        return Judged::unjudged(reasons, full);
    }
    let ceiling = full.map(|v| {
        let line = format!("{unit} ceiling: {v:.1}%; minimum: {min:.0}%");
        (v >= min, line)
    });
    let mut all: Vec<(bool, String)> = silent_reads(points, unit, g);
    all.extend(ceiling);
    let peak = c
        .peak
        .and_then(|[peak, cycles]| counted_peak(points.first()?, peak, cycles));
    if let Some(peak) = peak {
        let line = format!("{unit} peak: {peak:.2} {} per SM per cycle", c.per);
        all.push((true, line));
    }
    let counts = summed_checks(points, unit, g, c.counts);
    match spread_line(unit, points, g) {
        Some(check) => all.push(check),
        None if all.iter().chain(&counts).all(|(ok, _)| *ok) => {
            let why = format!("{unit} implied peak: fewer than 2 loads with a reading");
            return Judged::unjudged(vec![why], full);
        }
        None => {}
    }
    all.extend(counts);
    Judged::decided(all, full)
}

/// A failing line for each load that moved work while its counter read nothing.
pub(super) fn silent_reads(points: &[Point], unit: &str, g: Geometry) -> Vec<(bool, String)> {
    (points.iter())
        .filter(|p| p.work > 0.0)
        .filter_map(|p| Some((p.blocks, p.counter_pct.filter(|c| *c <= 0.0)?)))
        .map(|(blocks, c)| {
            (
                false,
                format!("{unit} {}: {c:.1}% while the work ran", at(g, blocks)),
            )
        })
        .collect()
}

/// A unit's result.
#[derive(Serialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub(super) enum Verdict {
    Pass,
    Fail,
    /// Couldn't be measured cleanly: blocks not running for part of the window, or
    /// the GPU idling while the counters read, for example.
    Inconclusive,
    NotCalibrated,
}

impl Verdict {
    /// The word reports print.
    pub(super) fn label(self) -> &'static str {
        match self {
            Verdict::Pass => "pass",
            Verdict::Fail => "fail",
            Verdict::Inconclusive => "inconclusive",
            Verdict::NotCalibrated => "not calibrated",
        }
    }
}

/// One load level, as measured: the GPU's own timestamps and the counter's reading.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub(super) struct Point {
    /// SMs given work, one block each.
    pub(super) blocks: u32,
    /// The work window in seconds, on the GPU's clock: the earliest block start to the
    /// latest block end. The work and the readings it implies are over it.
    pub(super) window_s: f64,
    /// The counter window in seconds, on the host's clock, when it was measured.
    #[serde(default)]
    pub(super) counter_window_s: Option<f64>,
    /// The seconds the usable chip samples cover inside the counter window.
    #[serde(default)]
    pub(super) sampled_s: Option<f64>,
    /// How long after the counter window began the first usable sample did, and how long
    /// before it ended the last one did, in seconds.
    #[serde(default)]
    pub(super) head_gap_s: Option<f64>,
    #[serde(default)]
    pub(super) tail_gap_s: Option<f64>,
    /// The drains and batches of the load on the host's clock, and the batches' spans on
    /// the GPU's. Diagnostic: a recording without it replays the same.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) timing: Option<super::rig::Timing>,
    /// The work launched in the window: FLOPs for FP32, bytes moved for DRAM.
    pub(super) work: f64,
    /// Every chip unit's counter over the counter window, in percent, by unit name: what
    /// each unit read while this unit's workload ran.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) unit_readings: BTreeMap<String, f64>,
    /// Why a raw count can't be taken as read over the counter window, by metric name: no
    /// reading, or too little of the window covered, or a gap at an edge. Such a count is
    /// left out of `count_rates`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) count_shortfalls: BTreeMap<String, String>,
    /// Each raw count's rate over the counter window, per second, by metric name: the
    /// table's own and the calibrate pass's (the `.sum` counts, their
    /// `.sum.peak_sustained_elapsed` and the elapsed cycles).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) count_rates: BTreeMap<String, f64>,
    /// The unit's counter, time-weighted over the counter window, in percent.
    pub(super) counter_pct: Option<f64>,
    /// HBM's accumulator before and after the load, as (`mem_activity_acc`, ticks): the
    /// reading HBM is judged by.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) mem_acc_before: Option<(u32, u64)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) mem_acc_after: Option<(u32, u64)>,
    /// The shader clock the blocks ran at, in MHz: their cycles over their time.
    pub(super) clock_mhz: Option<f64>,
    /// The share of the work window the blocks were running, by their own stamps.
    pub(super) coverage: Option<f64>,
    /// Every block ran on its own SM.
    pub(super) smids_distinct: bool,
    #[serde(default)]
    pub(super) temp_max_c: Option<u32>,
    /// The lowest and highest memory clock NVML reported over the load, in MHz.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) mem_clock_min_mhz: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) mem_clock_max_mhz: Option<u32>,
    /// How many times the memory clock was read over the load, and how many reads failed.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub(super) mem_clock_reads: u32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub(super) mem_clock_failed: u32,
    /// Passes of the workload the measured batches completed: loop iterations for FP32,
    /// copies for DRAM.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) passes: Option<u64>,
    /// Bytes in each buffer the workload moves, when it has buffers to size.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) buffer_bytes: Option<u64>,
    /// The counters' notes for the load, for example that their buffer filled.
    #[serde(default)]
    pub(super) notes: Vec<String>,
    /// Why the load stopped early, if it did.
    #[serde(default)]
    pub(super) stopped: Option<String>,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

/// The GPU's facts a judgement needs.
#[derive(Clone, Copy)]
pub(super) struct Geometry {
    /// The compute capability, (major, minor); (0, 0) for a GPU keyed by `table`.
    pub(super) cc: (i32, i32),
    /// The unit table a GPU without a compute capability is keyed by (`On::Table`).
    pub(super) table: Option<&'static str>,
    pub(super) sms: u32,
    pub(super) lanes: u32,
    /// Thread instructions the ALU pipe retires per SM per cycle, from the compute
    /// capability's Int/logic row (`int::alu_peak`), where a run measured it.
    pub(super) alu_peak: Option<u32>,
    /// The names of Tensor's count and its peak, from the selected unit table's
    /// `calibrate_counts` (`UnitTable::tensor_counts`).
    pub(super) tensor: [&'static str; 2],
}

impl Geometry {
    /// What this GPU's blocks run on: SMs, or CUs on a GPU keyed by a unit table.
    pub(super) fn block(self) -> &'static str {
        if self.table.is_some() {
            "CU"
        } else {
            "SM"
        }
    }

    /// One of them, with its article.
    fn one(self) -> &'static str {
        if self.table.is_some() {
            "a CU"
        } else {
            "an SM"
        }
    }
}

/// "at 304 CUs": where a load ran, in `g`'s block unit.
pub(super) fn at(g: Geometry, blocks: u32) -> String {
    format!("at {blocks} {}s", g.block())
}

/// The first version's Tensor count names, for tests.
#[cfg(test)]
pub(super) const FIRST_VERSION: [&str; 2] = [
    "sm__pipe_tensor_cycles_active_realtime.sum",
    "sm__pipe_tensor_cycles_active_realtime.sum.peak_sustained_elapsed",
];

/// The row of `kernels::MEASURED` that says `unit` was measured on compute capability `cc`.
pub(super) fn measured(unit: &str, cc: (i32, i32)) -> Option<&'static Measured> {
    measured_on(unit, cc, None)
}

/// The row that says `unit` was measured on `table`, for a GPU with one, else on `cc`.
pub(super) fn measured_on(
    unit: &str,
    cc: (i32, i32),
    table: Option<&str>,
) -> Option<&'static Measured> {
    let on = |m: &&Measured| match (m.on, table) {
        (On::Table(name), Some(table)) => name == table,
        (On::Table(_), None) | (_, Some(_)) => false,
        (On::Cc(major, minor), None) => (major, minor) == cc,
        (On::EveryFp32Cc, None) => lanes_per_sm(cc.0, cc.1).is_some(),
    };
    MEASURED.iter().filter(|m| m.unit == unit).find(on)
}

/// The minimum `unit` must read at full load on `g`'s compute capability, or the verdict
/// that names the missing row.
pub(super) fn ceiling(unit: &str, g: Geometry) -> Result<f64, Judged> {
    measured_on(unit, g.cc, g.table)
        .map(|m| m.ceiling_pct)
        .ok_or_else(|| {
            let why = match g.table {
                Some(table) => format!("{unit}: no ceiling row for the {table} table"),
                None => format!(
                    "{unit}: no ceiling row for compute capability {}.{}",
                    g.cc.0, g.cc.1
                ),
            };
            Judged::unjudged(vec![why], None)
        })
}

/// FP32 lanes per SM, by compute capability.
pub(super) fn lanes_per_sm(major: i32, minor: i32) -> Option<u32> {
    match (major, minor) {
        (7, 5) | (8, 0) => Some(64),
        (8, 6..=9) | (9, 0) | (10, _) | (12, _) => Some(128),
        _ => None,
    }
}

/// The counter reading `p`'s work implies: work over the pipe's peak per SM per cycle
/// (lanes times 2), over every SM's elapsed cycles in the window.
pub(super) fn implied_pct(p: &Point, g: Geometry) -> Option<f64> {
    let peak = f64::from(g.lanes) * 2.0 * f64::from(g.sms) * p.clock_mhz? * 1e6;
    Some(100.0 * p.work / (peak * p.window_s))
}

fn tolerance(expected: f64) -> f64 {
    (RELATIVE_TOLERANCE * expected).max(MIN_TOLERANCE_POINTS)
}

/// A unit's verdict, with the checks behind it.
pub(super) struct Judged {
    pub(super) verdict: Verdict,
    /// One line per check that decided, or per reason the loads can't be judged.
    pub(super) reasons: Vec<String>,
    /// Every check, as the report prints it.
    pub(super) checks: Vec<String>,
    pub(super) ceiling_pct: Option<f64>,
    /// The unit's ceiling was set from the run (`Measured::peak_unconfirmed`).
    pub(super) peak_unconfirmed: bool,
}

impl Judged {
    /// A unit whose loads can't be judged: inconclusive, with `reasons`.
    pub(super) fn unjudged(reasons: Vec<String>, ceiling_pct: Option<f64>) -> Judged {
        Judged {
            verdict: Verdict::Inconclusive,
            checks: reasons.clone(),
            reasons,
            ceiling_pct,
            peak_unconfirmed: false,
        }
    }

    /// A pass when every check held, else a fail naming the checks that didn't.
    pub(super) fn decided(all: Vec<(bool, String)>, ceiling_pct: Option<f64>) -> Judged {
        let failed: Vec<String> = (all.iter())
            .filter(|(ok, _)| !ok)
            .map(|(_, line)| line.clone())
            .collect();
        let verdict = if failed.is_empty() {
            Verdict::Pass
        } else {
            Verdict::Fail
        };
        Judged {
            verdict,
            reasons: failed,
            checks: all.into_iter().map(|(_, line)| line).collect(),
            ceiling_pct,
            peak_unconfirmed: false,
        }
    }

    /// A unit with no verdict, for `why`: its workload isn't measured on this GPU.
    pub(super) fn not_calibrated(why: String) -> Judged {
        Judged {
            verdict: Verdict::NotCalibrated,
            checks: vec![why.clone()],
            reasons: vec![why],
            ceiling_pct: None,
            peak_unconfirmed: false,
        }
    }

    /// A unit whose loads stopped on an error: inconclusive, with the error.
    pub(super) fn stopped(why: String) -> Judged {
        Judged::unjudged(vec![why], None)
    }
}

/// Why `p` can't be judged, as report lines for `unit`. Blocks that ran for under
/// `min_coverage` of the work window are a reason only when it is given.
pub(super) fn unusable(
    p: &Point,
    unit: &str,
    g: Geometry,
    min_coverage: Option<f64>,
) -> Vec<String> {
    let here = format!("{unit} {}:", at(g, p.blocks));
    let mut lines = Vec::new();
    if let Some(why) = &p.stopped {
        lines.push(format!("{here} the load stopped: {why}"));
    }
    if p.counter_pct.is_none() {
        lines.push(format!("{here} too few counter samples"));
    }
    if let Some(fill) = p
        .notes
        .iter()
        .find(|n| n.starts_with("counter buffer filled"))
    {
        lines.push(format!("{here} the {fill}"));
    }
    if !p.smids_distinct {
        lines.push(format!("{here} two blocks shared {}", g.one()));
    }
    match (p.coverage, p.clock_mhz) {
        (Some(c), Some(_)) if c > 1.0 + COVERAGE_SLACK => lines.push(format!(
            "{here} the blocks' stamps cover {:.1}% of the work window, more than all of it",
            100.0 * c
        )),
        (Some(c), Some(_)) if min_coverage.is_some_and(|m| c < m) => lines.push(format!(
            "{unit} block coverage {}: {:.1}%; minimum: {:.0}%",
            at(g, p.blocks),
            100.0 * c,
            100.0 * MIN_COVERAGE
        )),
        (Some(_), Some(_)) => {}
        _ => lines.push(format!("{here} the kernels' timestamps are missing")),
    }
    if let Some(c) = p.counter_window_s {
        let longer = 100.0 * (c / p.window_s - 1.0);
        let (how, over) = if longer > 0.0 {
            ("longer", longer)
        } else {
            ("shorter", -longer)
        };
        if over > 100.0 * COVERAGE_SLACK {
            lines.push(format!(
                "{unit} counter window {}: {over:.2}% {how} than the work window; \
                 maximum: {:.1}%",
                at(g, p.blocks),
                100.0 * COVERAGE_SLACK
            ));
        }
        let max = MAX_EDGE_GAP_S;
        if let Some(gap) = p.head_gap_s.filter(|x| *x > max) {
            lines.push(format!(
                "{unit} samples {}: the first began {gap:.3} s after the counter window \
                 began; maximum: {max:.3} s",
                at(g, p.blocks)
            ));
        }
        if let Some(gap) = p.tail_gap_s.filter(|x| *x > max) {
            lines.push(format!(
                "{unit} samples {}: the last ended {gap:.3} s before the counter window \
                 ended; maximum: {max:.3} s",
                at(g, p.blocks)
            ));
        }
        if let Some(s) = p.sampled_s.filter(|s| *s < c * MIN_SAMPLED) {
            lines.push(format!(
                "{unit} samples {}: cover {:.1}% of the counter window; minimum: {:.0}%",
                at(g, p.blocks),
                100.0 * s / c,
                100.0 * MIN_SAMPLED
            ));
        }
    }
    lines
}

/// A reading of the pipe's counter that `p`'s work implies, in percent, under a unit's own
/// peak; `None` when it can't be computed.
pub(super) type Implied = fn(&Point, Geometry) -> Option<f64>;

/// Whether `p`'s counter is within the tolerance of the reading its work implies for
/// `unit`, with the line that says so.
fn work_check(unit: &str, p: &Point, g: Geometry, implied: Implied) -> Option<(bool, String)> {
    let (c, e, clock) = (p.counter_pct?, implied(p, g)?, p.clock_mhz?);
    let tol = tolerance(e);
    let line = format!(
        "{unit} {}: {c:.2}%; work implies: {e:.2}%; tolerance: {tol:.2} points; \
         clock: {clock:.0} MHz",
        at(g, p.blocks)
    );
    Some(((c - e).abs() <= tol, line))
}

/// The verdict on FP32.
pub(super) fn judge(points: &[Point], g: Geometry) -> Judged {
    judge_pipe("FP32", points, g, implied_pct)
}

/// The verdict on a unit read as the share of a pipe's peak that its work implies:
/// inconclusive when a load can't be judged, or its implied reading can't be computed; else
/// a fail when the counter misses the ceiling at full load (the first point) or, at any
/// load, strays from the reading its work implies by more than the tolerance; else a pass.
pub(super) fn judge_pipe(unit: &str, points: &[Point], g: Geometry, implied: Implied) -> Judged {
    let min = match ceiling(unit, g) {
        Ok(min) => min,
        Err(missing) => return missing,
    };
    let full = points.first().and_then(|p| p.counter_pct);
    let mut blocked: Vec<String> = (points.iter())
        .flat_map(|p| unusable(p, unit, g, Some(MIN_COVERAGE)))
        .collect();
    if blocked.is_empty() {
        let no_reading = points.iter().filter(|p| implied(p, g).is_none());
        blocked.extend(no_reading.map(|p| {
            format!(
                "{unit} {}: the reading its work implies can't be computed",
                at(g, p.blocks)
            )
        }));
    }
    if points.is_empty() || !blocked.is_empty() {
        let reasons = if blocked.is_empty() {
            vec!["nothing was measured".to_string()]
        } else {
            blocked
        };
        return Judged::unjudged(reasons, full);
    }
    let ceiling = full.map(|c| {
        let line = format!("{unit} ceiling: {c:.1}%; minimum: {min:.0}%");
        (c >= min, line)
    });
    let work = points
        .iter()
        .filter_map(|p| work_check(unit, p, g, implied));
    let all: Vec<(bool, String)> = ceiling.into_iter().chain(work).collect();
    Judged::decided(all, full)
}

#[cfg(test)]
mod tests;
