//! The verdict on HBM, which amd-smi reads from the firmware's accumulator: the ceiling at
//! full load, and the peak each load implies, judged by DRAM's spread rule. amd-smi gives
//! no memory clock, so the loads aren't grouped by one: every load's implied peak counts.

use super::dram::implied_peak;
use super::{
    ceiling, silent_reads, spread, unusable, Geometry, Judged, Point, IMPLIED_PEAK_SPREAD,
};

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
    let full = points.first().and_then(|p| p.counter_pct);
    let blocked: Vec<String> = points
        .iter()
        .flat_map(|p| unusable(p, UNIT, None))
        .collect();
    if points.is_empty() || !blocked.is_empty() {
        let reasons = if blocked.is_empty() {
            vec!["nothing was measured".to_string()]
        } else {
            blocked
        };
        return Judged::unjudged(reasons, full);
    }
    let ceiling = full.map(|c| {
        let line = format!("HBM ceiling: {c:.1}%; minimum: {min:.0}%");
        (c >= min, line)
    });
    let mut all: Vec<(bool, String)> = silent_reads(points, UNIT)
        .into_iter()
        .chain(ceiling)
        .collect();
    let mut peaks: Vec<f64> = points.iter().filter_map(implied_peak).collect();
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
