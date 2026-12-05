//! The verdicts on an MI300X's four counter units. Matrix and LDS have documented peaks,
//! so each is judged as a pipe: the reading must match the work launched over the peak.
//! Vector and L2 have none, so they are judged the DRAM way: the counter's count must
//! equal the work, and the peak each load implies must agree across loads. A `Point`'s
//! SMs are the GPU's CUs.

use super::{hbm, judge_counted, judge_pipe, measured_on, Counted, Geometry, Judged, Point};

pub(in crate::calibrate) const MATRIX: &str = "Matrix";
pub(in crate::calibrate) const VECTOR: &str = "Vector (FP32, int)";
pub(in crate::calibrate) const L2: &str = "L2";
pub(in crate::calibrate) const LDS: &str = "LDS";

/// The record's name for a load's implied peak.
pub(in crate::calibrate) const IMPLIED: &str = "implied_peak_per_cu_clock";

/// Matrix's documented peak on gfx942: FP16 FLOPs per CU per clock, from AMD's CDNA3
/// white paper.
const MATRIX_FLOPS_PER_CU_CLOCK: f64 = 2048.0;

/// LDS's peak on gfx942: bytes per CU per clock, rocprof-compute's figure.
const LDS_BYTES_PER_CU_CLOCK: f64 = 128.0;

const VECTOR_COUNTED: Counted = Counted {
    unit: VECTOR,
    counts: &["SQ_ACTIVE_INST_VALU"],
    peak: None,
    per: "vector instructions",
};

const L2_COUNTED: Counted = Counted {
    unit: L2,
    counts: &["TCP_TCC_READ_REQ", "TCP_TCC_WRITE_REQ"],
    peak: None,
    per: "requests",
};

/// The reading `p`'s work implies, a percent of `per_cu_clock` over every CU's clocks in
/// the work window.
fn implied_over(p: &Point, g: Geometry, per_cu_clock: f64) -> Option<f64> {
    let peak = per_cu_clock * f64::from(g.sms) * p.clock_mhz? * 1e6;
    Some(100.0 * p.work / (peak * p.window_s))
}

fn matrix_implied(p: &Point, g: Geometry) -> Option<f64> {
    implied_over(p, g, MATRIX_FLOPS_PER_CU_CLOCK)
}

fn lds_implied(p: &Point, g: Geometry) -> Option<f64> {
    implied_over(p, g, LDS_BYTES_PER_CU_CLOCK)
}

/// `judged`, marked when the unit's row on `g`'s table says its ceiling was set from the
/// run, so a pass on it reads "peak unconfirmed".
fn marked(unit: &str, g: Geometry, mut judged: Judged) -> Judged {
    judged.peak_unconfirmed = measured_on(unit, g.cc, g.table).is_some_and(|m| m.peak_unconfirmed);
    judged
}

pub(in crate::calibrate) fn judge_matrix(points: &[Point], g: Geometry) -> Judged {
    marked(MATRIX, g, judge_pipe(MATRIX, points, g, matrix_implied))
}

pub(in crate::calibrate) fn judge_lds(points: &[Point], g: Geometry) -> Judged {
    marked(LDS, g, judge_pipe(LDS, points, g, lds_implied))
}

pub(in crate::calibrate) fn judge_vector(points: &[Point], g: Geometry) -> Judged {
    marked(VECTOR, g, judge_counted(&VECTOR_COUNTED, points, g))
}

pub(in crate::calibrate) fn judge_l2(points: &[Point], g: Geometry) -> Judged {
    marked(L2, g, judge_counted(&L2_COUNTED, points, g))
}

pub(in crate::calibrate) fn judge_hbm(points: &[Point], g: Geometry) -> Judged {
    marked(hbm::UNIT, g, hbm::judge(points, g))
}

/// One gfx942 unit's judgement: where its loads sit in a recording, its verdict, and what a
/// load implies under the record's name for it.
pub(in crate::calibrate) struct Judge {
    pub(in crate::calibrate) unit: &'static str,
    pub(in crate::calibrate) recording_key: &'static str,
    pub(in crate::calibrate) judge: fn(&[Point], Geometry) -> Judged,
    pub(in crate::calibrate) implied: fn(&Point, Geometry) -> Option<(&'static str, f64)>,
}

/// The units in the order `units::UNITS` lists them.
pub(in crate::calibrate) const JUDGES: [Judge; 5] = [
    Judge {
        unit: MATRIX,
        recording_key: "matrix_loads",
        judge: judge_matrix,
        implied: |p, g| Some(("implied_pct", matrix_implied(p, g)?)),
    },
    Judge {
        unit: VECTOR,
        recording_key: "vector_loads",
        judge: judge_vector,
        implied: |p, g| Some((IMPLIED, super::implied_peak(p, g)?)),
    },
    Judge {
        unit: L2,
        recording_key: "l2_loads",
        judge: judge_l2,
        implied: |p, g| Some((IMPLIED, super::implied_peak(p, g)?)),
    },
    Judge {
        unit: LDS,
        recording_key: "lds_loads",
        judge: judge_lds,
        implied: |p, g| Some(("implied_pct", lds_implied(p, g)?)),
    },
    Judge {
        unit: hbm::UNIT,
        recording_key: "hbm_loads",
        judge: judge_hbm,
        implied: |p, _| Some((super::dram::IMPLIED, super::dram::implied_peak(p)?)),
    },
];

#[cfg(test)]
mod tests;
