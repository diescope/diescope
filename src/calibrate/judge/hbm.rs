//! The verdict on HBM, which amd-smi reads from the firmware's accumulator: the ceiling at
//! full load, and the peak each load implies, judged by DRAM's spread rule. amd-smi gives
//! no memory clock, so the loads aren't grouped by one: every load's implied peak counts.

use super::dram::implied_peak;
use super::{
    at, ceiling, silent_reads, spread, unusable, Geometry, Judged, Point, IMPLIED_PEAK_SPREAD,
};
use crate::collect::amd::smi::{accumulated, endpoint, HbmMiss};

/// The accumulator's reading over `p`'s load in percent, or why it has none.
fn reading(p: &Point, g: Geometry) -> Result<f64, String> {
    let here = format!("{UNIT} {}", at(g, p.blocks));
    let before = p
        .mem_acc_before
        .ok_or(format!("{here}: mem_acc_before missing"))?;
    let after = p
        .mem_acc_after
        .ok_or(format!("{here}: mem_acc_after missing"))?;
    let valid = |name: &str, (acc, ticks): (u32, u64)| {
        endpoint(acc, ticks).map_err(|_| format!("{here}: {name} is marked unavailable"))
    };
    let before = valid("mem_acc_before", before)?;
    let after = valid("mem_acc_after", after)?;
    if let Some(window) = p.counter_window_s {
        let span = after.1.saturating_sub(before.1);
        let room = window * 1000.0 + 1.0;
        if span as f64 > room {
            let over = (span as f64 - room).ceil();
            return Err(format!(
                "{here}: endpoints span {span} ms, the window {:.0} ms ({over} ms over): \
                 the final read came after the load",
                window * 1000.0
            ));
        }
    }
    accumulated(before, after).map_err(|miss| match miss {
        HbmMiss::NoTick => format!("{here}: no tick between the endpoints"),
        _ => format!("{here}: the accumulator reads over 100%"),
    })
}

/// The peak `p`'s load implies, in bytes a second, over the accumulator's reading: what
/// the judge compares across loads and the record keeps.
pub(super) fn implied(p: &Point, g: Geometry) -> Option<f64> {
    let counter_pct = reading(p, g).ok()?;
    implied_peak(&Point {
        counter_pct: Some(counter_pct),
        ..p.clone()
    })
}

/// How far the accumulator may stray from the recorded `counter_pct`, in points.
const RECORDED_TOLERANCE: f64 = 0.05;

pub(in crate::calibrate) const UNIT: &str = "HBM";

/// The verdict on HBM: inconclusive when a load can't be judged, or fewer than two loads
/// have an implied peak and nothing else failed; else a fail when a load that moved bytes
/// reads nothing, the accumulator misses the ceiling at full load (the first point) or
/// the implied peaks spread too far; else a pass.
pub(in crate::calibrate) fn judge(points: &[Point], g: Geometry) -> Judged {
    let min = match ceiling(UNIT, g) {
        Ok(min) => min,
        Err(missing) => return missing,
    };
    let full = points.first().and_then(|p| reading(p, g).ok());
    let mut blocked: Vec<String> = points
        .iter()
        .flat_map(|p| unusable(p, UNIT, g, None))
        .collect();
    let readings: Vec<Result<f64, String>> = points.iter().map(|p| reading(p, g)).collect();
    blocked.extend(readings.iter().filter_map(|r| r.clone().err()));
    if points.is_empty() || !blocked.is_empty() {
        let reasons = if blocked.is_empty() {
            vec!["nothing was measured".to_string()]
        } else {
            blocked
        };
        return Judged::unjudged(reasons, full);
    }
    let acc: Vec<f64> = readings.into_iter().flatten().collect();
    let ceiling = acc.first().map(|c| {
        let line = format!("HBM ceiling: {c:.1}%; minimum: {min:.0}%");
        (*c >= min, line)
    });
    let read: Vec<Point> = (points.iter().zip(&acc))
        .map(|(p, x)| Point {
            counter_pct: Some(*x),
            ..p.clone()
        })
        .collect();
    let mut all: Vec<(bool, String)> = silent_reads(&read, UNIT, g)
        .into_iter()
        .chain(ceiling)
        .collect();
    for (p, x) in points.iter().zip(&acc) {
        if let Some(c) = p.counter_pct {
            let line = format!(
                "HBM accumulator {x:.1}% {}; recorded {c:.1}%",
                at(g, p.blocks)
            );
            all.push(((x - c).abs() <= RECORDED_TOLERANCE, line));
        }
    }
    let mut peaks: Vec<f64> = points.iter().filter_map(|p| implied(p, g)).collect();
    if peaks.len() >= 2 {
        let s = spread(&mut peaks);
        let line = format!(
            "HBM implied peak spread: {:.1}%; maximum: {:.0}%",
            100.0 * s,
            100.0 * IMPLIED_PEAK_SPREAD
        );
        all.push((s <= IMPLIED_PEAK_SPREAD, line));
    } else if all.iter().all(|(ok, _)| *ok) {
        let why = "HBM implied peak: fewer than 2 loads with a reading";
        return Judged::unjudged(vec![why.to_string()], full);
    }
    Judged::decided(all, full)
}

#[cfg(test)]
mod tests;
