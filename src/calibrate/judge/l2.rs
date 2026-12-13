//! The verdict on L2: the ceiling at full load, the sectors counted against the sectors
//! launched, the peak each load implies, and that nothing spilled to DRAM.
//!
//! L2 is judged the DRAM way (`judge/dram.rs`), but its peak is a count over the L2's
//! own elapsed cycles, which the SM's stamps don't see, so the spread has no clock.

use super::{
    ceiling, count_checks, count_problems, silent_reads, spread, unusable, Geometry, Judged, Point,
    IMPLIED_PEAK_SPREAD,
};

pub(in crate::calibrate) const UNIT: &str = "L2";

/// DRAM may move at most this share of the bytes the sectors carry at full load, or the
/// working set spilled and DRAM did the work.
const SPILL_SHARE: f64 = 0.01;

/// Bytes in one L2 sector.
const SECTOR_BYTES: f64 = 32.0;

/// The record's name for a load's implied peak.
pub(in crate::calibrate) const IMPLIED: &str = "implied_peak_over_elapsed";

const SECTORS: &str = "lts__t_sectors.sum";
const PEAK: &str = "lts__t_sectors.sum.peak_sustained_elapsed";
/// On an A100 the plain count measured about 1.45 times the sectors launched and the
/// SM-sourced count 1.00.
const TEX_SECTORS: &str = "lts__t_sectors_srcunit_tex.sum";
const TEX_PEAK: &str = "lts__t_sectors_srcunit_tex.sum.peak_sustained_elapsed";

/// The sector count and its peak that compute capability `cc` is judged on.
fn sector_counts(cc: (i32, i32)) -> (&'static str, &'static str) {
    if matches!(cc, (8, 0) | (9, 0) | (10, 0) | (10, 3)) {
        (TEX_SECTORS, TEX_PEAK)
    } else {
        (SECTORS, PEAK)
    }
}
/// CUPTI's L2 peak on GA102 is 1 sector per slice per L2 cycle where it is 2 on the other
/// chips measured, so the GA10x reading is half the count over CUPTI's peak.
const GA10X_PEAK_SCALE: f64 = 0.5;
const DRAM_BYTES: &str = "dram__bytes.sum";
const CYCLES: &str = "lts__cycles_elapsed.sum";

/// The count `metric` took over `p`'s work window.
fn count(p: &Point, metric: &str) -> Option<f64> {
    Some(p.count_rates.get(metric)? * p.window_s)
}

/// Sets `p`'s L2 reading from the sector count and its peak that `g.cc` is judged on, as a
/// percent: the reading the recordings carry, which the run's own L2 recipe may not give.
pub(in crate::calibrate) fn read_counts(p: &mut Point, g: Geometry) {
    let (sectors, peak) = sector_counts(g.cc);
    let (Some(s), Some(k)) = (p.count_rates.get(sectors), p.count_rates.get(peak)) else {
        return;
    };
    if *k > 0.0 {
        let scale = if g.cc == (8, 6) {
            GA10X_PEAK_SCALE
        } else {
            1.0
        };
        let pct = 100.0 * s / k * scale;
        p.counter_pct = Some(pct);
        p.unit_readings.insert(UNIT.to_string(), pct);
    }
}

/// What the L2 verdict read, beside the table's recipe: the sector count over its peak, as
/// a percent times `scale`.
pub(in crate::calibrate) fn calibrated_recipe(cc: (i32, i32)) -> serde_json::Value {
    let (sectors, peak) = sector_counts(cc);
    let scale = if cc == (8, 6) { GA10X_PEAK_SCALE } else { 1.0 };
    serde_json::json!({ "sectors": sectors, "peak": peak, "scale": scale })
}

/// The peak sectors the counter implies, over the L2's elapsed peak count: sectors
/// launched over the counter's share, over the peak count of the window. Is 1 when the
/// counter counts what was launched.
pub(in crate::calibrate) fn implied_peak(p: &Point, g: Geometry) -> Option<f64> {
    let share = p.counter_pct? / 100.0;
    let peak = count(p, sector_counts(g.cc).1)?;
    (share > 0.0 && peak > 0.0).then(|| p.work / share / peak)
}

/// Inputs `p` lacks or can't use: the shared rule over the sector count, its peak and the
/// L2's elapsed cycles, and at full load DRAM's bytes, where the spill check reads them.
fn missing(p: &Point, g: Geometry, full: bool) -> Vec<String> {
    let (sectors, peak) = sector_counts(g.cc);
    let mut lines = count_problems(p, UNIT, g, [sectors, peak, CYCLES]);
    if full {
        let dram = count_problems(p, UNIT, g, [DRAM_BYTES, peak, CYCLES]);
        lines.extend(dram.into_iter().filter(|l| l.contains(DRAM_BYTES)));
    }
    lines
}

/// The check that DRAM moved under `SPILL_SHARE` of the bytes the sectors carry at `p`, the
/// full load.
fn spill_check(p: &Point, dram: f64) -> (bool, String) {
    let share = dram / (p.work * SECTOR_BYTES);
    let line = format!(
        "L2 DRAM bytes at {} SMs: {:.1}% of the sectors' bytes; maximum: {:.0}%",
        p.blocks,
        100.0 * share,
        100.0 * SPILL_SHARE
    );
    (share <= SPILL_SHARE, line)
}

/// An inconclusive verdict that keeps the row's flag.
fn unjudged(reasons: Vec<String>, full: Option<f64>, peak_unconfirmed: bool) -> Judged {
    Judged {
        peak_unconfirmed,
        ..Judged::unjudged(reasons, full)
    }
}

/// The verdict on L2: inconclusive when a load can't be judged or lacks a count; else a
/// fail when a load that launched sectors counts none, the counter misses the ceiling at
/// full load (the first point), a load's count is off, the implied peaks spread too far
/// or DRAM moved bytes at full load; else a pass.
pub(in crate::calibrate) fn judge(points: &[Point], g: Geometry) -> Judged {
    let min = match ceiling(UNIT, g) {
        Ok(min) => min,
        Err(missing) => return missing,
    };
    let unconfirmed = super::measured_on(UNIT, g.cc, g.table).is_some_and(|m| m.peak_unconfirmed);
    let full = points.first().and_then(|p| p.counter_pct);
    let blocked: Vec<String> = (points.iter().enumerate())
        .flat_map(|(i, p)| {
            unusable(p, UNIT, g, None)
                .into_iter()
                .chain(missing(p, g, i == 0))
        })
        .collect();
    if points.is_empty() || !blocked.is_empty() {
        let reasons = if blocked.is_empty() {
            vec!["nothing was measured".to_string()]
        } else {
            blocked
        };
        return unjudged(reasons, full, unconfirmed);
    }
    let dram = count(&points[0], DRAM_BYTES).expect("missing() checked the DRAM count");
    let mut all: Vec<(bool, String)> = silent_reads(points, UNIT, g);
    if let Some(c) = full {
        let copied = super::measured_on(UNIT, g.cc, g.table).and_then(|m| m.copied_from);
        let note = match (unconfirmed, copied) {
            (true, Some(from)) => format!(" (a starting value copied from {from}, not yet measured on this chip; peak unconfirmed)"),
            (true, None) => " (set from the run; peak unconfirmed)".to_string(),
            _ => String::new(),
        };
        let line = format!("L2 ceiling: {c:.1}%; minimum: {min:.0}%{note}");
        all.push((c >= min, line));
    }
    let counts = count_checks(points, UNIT, g, sector_counts(g.cc).0);
    let spill = spill_check(&points[0], dram);
    let mut peaks: Vec<f64> = points.iter().filter_map(|p| implied_peak(p, g)).collect();
    if peaks.len() >= 2 {
        let s = spread(&mut peaks);
        let line = format!(
            "L2 implied peak spread: {:.1}%; maximum: {:.0}%",
            100.0 * s,
            100.0 * IMPLIED_PEAK_SPREAD
        );
        all.push((s <= IMPLIED_PEAK_SPREAD, line));
    } else if all.iter().chain(&counts).chain([&spill]).all(|(ok, _)| *ok) {
        let why = "L2 implied peak: fewer than 2 loads".to_string();
        return unjudged(vec![why], full, unconfirmed);
    }
    all.extend(counts);
    all.push(spill);
    Judged {
        peak_unconfirmed: unconfirmed,
        ..Judged::decided(all, full)
    }
}

#[cfg(test)]
mod tests;
