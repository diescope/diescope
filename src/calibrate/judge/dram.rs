//! The verdict on DRAM: the ceiling at full load, and the peak each load implies.

use super::{
    ceiling, silent_reads, spread, unusable, Geometry, Judged, Point, IMPLIED_PEAK_SPREAD,
};

pub(in crate::calibrate) const UNIT: &str = "DRAM";

/// The record's name for a load's implied peak.
pub(in crate::calibrate) const IMPLIED: &str = "implied_peak_bytes_per_s";

/// The bytes per second of DRAM peak that `p`'s counter implies: bytes moved over the work
/// window, over the counter's share.
pub(in crate::calibrate) fn implied_peak(p: &Point) -> Option<f64> {
    let share = p.counter_pct? / 100.0;
    (share > 0.0 && p.window_s > 0.0).then(|| p.work / p.window_s / share)
}

/// Why `p`'s memory clock can't be taken as steady: some of its reads failed.
fn clock_unread(p: &Point) -> Option<String> {
    (p.mem_clock_failed > 0).then(|| {
        format!(
            "DRAM memory clock at {} SMs: {} of {} reads failed",
            p.blocks, p.mem_clock_failed, p.mem_clock_reads
        )
    })
}

/// The memory clock `p` held, when NVML's lowest and highest reading agree.
fn steady_mhz(p: &Point) -> Option<u32> {
    match (p.mem_clock_min_mhz, p.mem_clock_max_mhz) {
        (Some(lo), Some(hi)) if lo == hi => Some(lo),
        _ => None,
    }
}

/// The spread of the implied peaks over the loads at the steady memory clock most loads
/// ran at (the higher on a tie), with that clock; `None` below two such loads.
fn peak_spread(points: &[Point]) -> Option<(f64, u32)> {
    let steady: Vec<(u32, f64)> = (points.iter())
        .filter_map(|p| Some((steady_mhz(p)?, implied_peak(p)?)))
        .collect();
    let at = |mhz| steady.iter().filter(move |(m, _)| *m == mhz);
    let clock = (steady.iter())
        .map(|(m, _)| *m)
        .max_by_key(|&m| (at(m).count(), m))?;
    let mut peaks: Vec<f64> = at(clock).map(|(_, v)| *v).collect();
    if peaks.len() < 2 {
        return None;
    }
    Some((spread(&mut peaks), clock))
}

/// The verdict on DRAM: inconclusive when a load can't be judged, or fewer than two ran at
/// one steady memory clock and nothing else failed; else a fail when a load that moved bytes reads nothing, the
/// counter misses the ceiling at full load (the first point) or the implied peaks spread
/// too far; else a pass. Blocks that ran for part of the window don't make a load
/// unusable: bytes and the counter's share shrink together over the same window.
pub(in crate::calibrate) fn judge(points: &[Point], g: Geometry) -> Judged {
    let min = match ceiling(UNIT, g) {
        Ok(min) => min,
        Err(missing) => return missing,
    };
    let full = points.first().and_then(|p| p.counter_pct);
    let blocked: Vec<String> = (points.iter())
        .flat_map(|p| {
            unusable(p, UNIT, g, None)
                .into_iter()
                .chain(clock_unread(p))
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
    let ceiling = full.map(|c| {
        let line = format!("DRAM ceiling: {c:.1}%; minimum: {min:.0}%");
        (c >= min, line)
    });
    let mut all: Vec<(bool, String)> = silent_reads(points, UNIT, g)
        .into_iter()
        .chain(ceiling)
        .collect();
    match peak_spread(points) {
        Some((spread, mhz)) => {
            let line = format!(
                "DRAM implied peak spread: {:.1}% at {mhz} MHz; maximum: {:.0}%",
                100.0 * spread,
                100.0 * IMPLIED_PEAK_SPREAD
            );
            all.push((spread <= IMPLIED_PEAK_SPREAD, line));
        }
        None if all.iter().all(|(ok, _)| *ok) => {
            let why = "DRAM implied peak: fewer than 2 loads at one steady memory clock";
            return Judged::unjudged(vec![why.to_string()], full);
        }
        None => {}
    }
    Judged::decided(all, full)
}
