//! The verdict on Tensor, judged the DRAM way. The counter reads the cycles the tensor
//! pipes were busy, and no document gives their peak in them, so the peak each load
//! implies must agree across loads and the full load must reach the ceiling. A load's work
//! is the pipe-cycles its MMAs launched (`per_step` of its `kernels::MEASURED` row), the unit
//! the counter's count is in, so the count must equal it.

use super::{judge_counted, Counted, Geometry, Judged, Point};

pub(in crate::calibrate) use super::implied_peak;

pub(in crate::calibrate) const UNIT: &str = "Tensor";

/// The record's name for a load's implied peak.
pub(in crate::calibrate) const IMPLIED: &str = "implied_peak_cycles_per_sm_cycle";

pub(in crate::calibrate) fn judge(points: &[Point], g: Geometry) -> Judged {
    let counted = Counted {
        unit: UNIT,
        count: g.tensor[0],
        peak: g.tensor[1],
        cycles: "sm__cycles_elapsed.sum",
        per: "active cycles",
    };
    judge_counted(&counted, points, g)
}

#[cfg(test)]
mod tests;
