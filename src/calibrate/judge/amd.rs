//! The verdicts on an MI300X's four counter units. Matrix and LDS have documented peaks,
//! so each is judged as a pipe: the reading must match the work launched over the peak.
//! Vector and L2 have none, so they are judged the DRAM way: the counter's count must
//! equal the work, and the peak each load implies must agree across loads. A `Point`'s
//! SMs are the GPU's CUs.

use super::{
    hbm, judge_counted, judge_pipe, measured_on, read_problems, Counted, Geometry, Judged, Point,
};
use crate::calibrate::kernels::amd::{AmdWorkload, AMD_WORKLOADS};
use crate::collect::amd::units::{L2_READ_BYTES, L2_WRITE_BYTES};
use crate::collect::catalog;

pub(in crate::calibrate) const MATRIX: &str = "Matrix";
pub(in crate::calibrate) const VECTOR: &str = "Vector (FP32, int)";
pub(in crate::calibrate) const L2: &str = "L2";
pub(in crate::calibrate) const LDS: &str = "LDS";

/// The record's names for a load's implied peak, which name the numerator.
const VECTOR_IMPLIED: &str = "implied_instructions_per_cu_clock";
const L2_IMPLIED: &str = "implied_requests_per_cu_clock";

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

/// The counters a pipe unit's loads must carry, read over the whole counter window.
const MATRIX_COUNTS: [&str; 1] = ["SQ_VALU_MFMA_BUSY_CYCLES"];
const LDS_COUNTS: [&str; 2] = ["SQ_LDS_IDX_ACTIVE", "SQ_LDS_BANK_CONFLICT"];

/// `judge_pipe`, once every load carries `counts` as read: a load without them is
/// inconclusive, naming the count.
fn judge_carried(unit: &str, counts: &[&str], points: &[Point], g: Geometry) -> Option<Judged> {
    let lines: Vec<String> = (points.iter())
        .flat_map(|p| read_problems(p, unit, g, counts, counts.len()))
        .collect();
    let full = points.first().and_then(|p| p.counter_pct);
    (!lines.is_empty()).then(|| Judged::unjudged(lines, full))
}

/// The counts the gfx942 judges require, by the slug of the unit they judge: what a
/// calibrate sample must carry for any of these to reach a verdict.
pub(crate) const REQUIRED_COUNTS: [(&str, &[&str]); 4] = [
    (catalog::FP32.slug, VECTOR_COUNTED.counts),
    (catalog::L2.slug, L2_COUNTED.counts),
    (catalog::TENSOR.slug, &MATRIX_COUNTS),
    (catalog::LDS.slug, &LDS_COUNTS),
];

pub(in crate::calibrate) fn judge_matrix(points: &[Point], g: Geometry) -> Judged {
    let judged = judge_carried(MATRIX, &MATRIX_COUNTS, points, g)
        .unwrap_or_else(|| judge_pipe(MATRIX, points, g, matrix_implied));
    marked(MATRIX, g, judged)
}

pub(in crate::calibrate) fn judge_lds(points: &[Point], g: Geometry) -> Judged {
    let judged = judge_carried(LDS, &LDS_COUNTS, points, g)
        .unwrap_or_else(|| judge_pipe(LDS, points, g, lds_implied));
    marked(LDS, g, judged)
}

pub(in crate::calibrate) fn judge_vector(points: &[Point], g: Geometry) -> Judged {
    marked(VECTOR, g, judge_counted(&VECTOR_COUNTED, points, g))
}

pub(in crate::calibrate) fn judge_l2(points: &[Point], g: Geometry) -> Judged {
    let mut reads = points.to_vec();
    for p in &mut reads {
        if let Some(writes) = p.count_rates.get_mut(L2_COUNTED.counts[1]) {
            *writes *= L2_WRITE_BYTES / L2_READ_BYTES;
        }
    }
    marked(L2, g, judge_counted(&L2_COUNTED, &reads, g))
}

pub(in crate::calibrate) fn judge_hbm(points: &[Point], g: Geometry) -> Judged {
    marked(hbm::UNIT, g, hbm::judge(points, g))
}

/// One gfx942 unit's judgement: where its loads sit in a recording, its verdict, and what a
/// load implies under the record's name for it.
pub(in crate::calibrate) struct Judge {
    pub(in crate::calibrate) unit: &'static str,
    /// The workload whose kernel makes this unit's loads.
    pub(in crate::calibrate) workload: &'static AmdWorkload,
    pub(in crate::calibrate) recording_key: &'static str,
    pub(in crate::calibrate) judge: fn(&[Point], Geometry) -> Judged,
    pub(in crate::calibrate) implied: fn(&Point, Geometry) -> Option<(&'static str, f64)>,
}

impl Judge {
    /// `p` with its work in the events this unit's judge counts: what the judge reads, and
    /// what the record's implied peak is over.
    pub(in crate::calibrate) fn counted(&self, p: &Point) -> Point {
        Point {
            work: self.workload.events(p.work),
            ..p.clone()
        }
    }
}

/// The units in the order `units::UNITS` lists them.
pub(in crate::calibrate) const JUDGES: [Judge; 5] = [
    Judge {
        unit: MATRIX,
        workload: &AMD_WORKLOADS[0],
        recording_key: "matrix_loads",
        judge: judge_matrix,
        implied: |p, g| Some(("implied_pct", matrix_implied(p, g)?)),
    },
    Judge {
        unit: VECTOR,
        workload: &AMD_WORKLOADS[1],
        recording_key: "vector_loads",
        judge: judge_vector,
        implied: |p, g| Some((VECTOR_IMPLIED, super::implied_peak(p, g)?)),
    },
    Judge {
        unit: L2,
        workload: &AMD_WORKLOADS[2],
        recording_key: "l2_loads",
        judge: judge_l2,
        implied: |p, g| Some((L2_IMPLIED, super::implied_peak(p, g)?)),
    },
    Judge {
        unit: LDS,
        workload: &AMD_WORKLOADS[3],
        recording_key: "lds_loads",
        judge: judge_lds,
        implied: |p, g| Some(("implied_pct", lds_implied(p, g)?)),
    },
    Judge {
        unit: hbm::UNIT,
        workload: &AMD_WORKLOADS[4],
        recording_key: "hbm_loads",
        judge: judge_hbm,
        implied: |p, g| Some((super::dram::IMPLIED, hbm::implied(p, g)?)),
    },
];

#[cfg(test)]
mod tests;
