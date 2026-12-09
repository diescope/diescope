//! The verdict on Load/store, judged the DRAM way: no document gives the LSU pipe's peak,
//! so the peak each load implies must agree across loads, the full load must reach the
//! ceiling, and the counter's own count must equal the warp instructions launched.

use super::{judge_counted, Counted, Geometry, Judged, Point};

pub(in crate::calibrate) use super::implied_peak;

pub(in crate::calibrate) const UNIT: &str = "Load/store";

/// The record's name for a load's implied peak.
pub(in crate::calibrate) const IMPLIED: &str = "implied_peak_per_sm_cycle";

const COUNTED: Counted = Counted {
    unit: UNIT,
    counts: &["sm__inst_executed_pipe_lsu.sum"],
    peak: Some([
        "sm__inst_executed_pipe_lsu.sum.peak_sustained_elapsed",
        "sm__cycles_elapsed.sum",
    ]),
    per: "warp instructions",
};

pub(in crate::calibrate) fn judge(points: &[Point], g: Geometry) -> Judged {
    judge_counted(&COUNTED, points, g)
}

#[cfg(test)]
mod tests;
