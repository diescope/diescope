//! The verdict on L1, judged the Load/store way: no document gives the data path's peak
//! on every chip, so the peak each load implies must agree across loads, the full load
//! must reach the ceiling, and the counter's own count must equal the wavefronts launched.

use super::{judge_counted, Counted, Geometry, Judged, Point};

pub(in crate::calibrate) use super::lsu::IMPLIED;

pub(in crate::calibrate) use super::implied_peak;

pub(in crate::calibrate) const UNIT: &str = "L1";

const COUNTED: Counted = Counted {
    unit: UNIT,
    counts: &["l1tex__data_pipe_lsu_wavefronts.sum"],
    peak: Some([
        "l1tex__data_pipe_lsu_wavefronts.sum.peak_sustained_elapsed",
        "sm__cycles_elapsed.sum",
    ]),
    per: "wavefronts",
};

pub(in crate::calibrate) fn judge(points: &[Point], g: Geometry) -> Judged {
    judge_counted(&COUNTED, points, g)
}

#[cfg(test)]
mod tests;
