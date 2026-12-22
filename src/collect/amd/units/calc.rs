//! How an MI300X unit's percent comes from the counters' raw reads. Units, counters and
//! peaks were chosen on known work.

use crate::collect::amd::chips::Chip;

/// The counters one sample reads, all in one pass on gfx942.
pub(crate) const COUNTERS: &[&str] = &[
    "GRBM_COUNT",
    "GRBM_GUI_ACTIVE",
    "SQ_INSTS_VALU_FMA_F32",
    "SQ_INSTS_VALU_ADD_F32",
    "SQ_INSTS_VALU_MUL_F32",
    "SQ_ACTIVE_INST_VALU",
    "SQ_VALU_MFMA_BUSY_CYCLES",
    "SQ_LDS_IDX_ACTIVE",
    "SQ_LDS_BANK_CONFLICT",
    "SQ_BUSY_CU_CYCLES",
    "TCC_EA0_RDREQ",
    "TCC_BUBBLE",
    "TCC_EA0_WRREQ",
    "TCC_EA0_WRREQ_64B",
    "TCP_TCC_READ_REQ",
    "TCP_TCC_WRITE_REQ",
];

pub(crate) const L2_READ_BYTES: f64 = 128.0;
pub(crate) const L2_WRITE_BYTES: f64 = 64.0;

/// A counter and its weight in a unit's sum.
struct Term(&'static str, f64);

/// What a per-clock peak is per.
enum Per {
    Cu,
    Channel,
    Xcd,
}

/// The most a unit can do.
enum Peak {
    /// `rate` a `per` a clock, over `GRBM_COUNT`'s clock per XCD: the live clock, idle
    /// included.
    PerClock(f64, Per),
    /// The chip's vector rate a CU a clock.
    Vector,
    /// The chip's HBM bandwidth.
    Hbm,
    /// The chip's rated clock, on every XCD.
    RatedClock,
}

/// A value as a percent: the weighted counters over the peak.
pub(super) struct Calc(&'static [Term], Peak);

const fn per_cu(terms: &'static [Term], rate: f64) -> Calc {
    Calc(terms, Peak::PerClock(rate, Per::Cu))
}

/// The four counter units' calcs, in `UNITS` order; HBM has none.
pub(super) const UNIT_CALCS: &[Calc] = &[
    per_cu(&[Term("SQ_VALU_MFMA_BUSY_CYCLES", 1.0)], 4.0),
    Calc(&[Term("SQ_ACTIVE_INST_VALU", 1.0)], Peak::Vector),
    Calc(
        &[
            Term("TCP_TCC_READ_REQ", L2_READ_BYTES),
            Term("TCP_TCC_WRITE_REQ", L2_WRITE_BYTES),
        ],
        Peak::PerClock(128.0, Per::Channel),
    ),
    per_cu(
        &[
            Term("SQ_LDS_IDX_ACTIVE", 1.0),
            Term("SQ_LDS_BANK_CONFLICT", -1.0),
        ],
        1.0,
    ),
];

/// Where "CU busy" sits among `DIAGNOSTIC_CALCS`.
const CU_BUSY: usize = 1;

/// The diagnostics' calcs, in `DIAGNOSTICS` order.
pub(super) const DIAGNOSTIC_CALCS: &[Calc] = &[
    Calc(
        &[Term("GRBM_GUI_ACTIVE", 1.0)],
        Peak::PerClock(1.0, Per::Xcd),
    ),
    per_cu(&[Term("SQ_BUSY_CU_CYCLES", 1.0)], 1.0),
    per_cu(
        &[
            Term("SQ_INSTS_VALU_FMA_F32", 1.0),
            Term("SQ_INSTS_VALU_ADD_F32", 1.0),
            Term("SQ_INSTS_VALU_MUL_F32", 1.0),
        ],
        1.0,
    ),
    Calc(
        &[
            Term("TCC_BUBBLE", 64.0),
            Term("TCC_EA0_RDREQ", 64.0),
            Term("TCC_EA0_WRREQ_64B", 32.0),
            Term("TCC_EA0_WRREQ", 32.0),
        ],
        Peak::Hbm,
    ),
    Calc(&[Term("GRBM_COUNT", 1.0)], Peak::RatedClock),
];

impl Calc {
    /// The percent over one sample: `raw` holds each counter's increase in `COUNTERS`
    /// order, `cus` the GPU's CUs, `span_ns` the sample's length. NaN when a counter or
    /// the peak is missing or zero.
    fn percent(&self, chip: &Chip, raw: &[f64], cus: f64, span_ns: u64) -> f64 {
        let at = |name: &str| COUNTERS.iter().position(|c| *c == name).map(|i| raw[i]);
        let sum: Option<f64> = self.0.iter().map(|t| at(t.0).map(|v| v * t.1)).sum();
        let clocks = raw[0] / chip.xcds;
        let secs = |rate: f64| rate * span_ns as f64 / 1e9;
        let peak = match self.1 {
            Peak::Vector => chip.vector_rate * cus * clocks,
            Peak::Hbm => secs(chip.hbm_bytes_per_s),
            Peak::RatedClock => secs(chip.rated_clock_hz) * chip.xcds,
            Peak::PerClock(rate, ref per) => {
                let count = match per {
                    Per::Cu => cus,
                    Per::Channel => chip.l2_channels,
                    Per::Xcd => chip.xcds,
                };
                rate * count * clocks
            }
        };
        match sum {
            Some(s) if peak > 0.0 && s.is_finite() => 100.0 * s / peak,
            _ => f64::NAN,
        }
    }
}

/// Every counter unit's, then every diagnostic's, percent over one sample.
pub(crate) fn values_over(chip: &Chip, raw: &[f64], cus: f64, span_ns: u64) -> Vec<f64> {
    (UNIT_CALCS.iter().chain(DIAGNOSTIC_CALCS))
        .map(|c| c.percent(chip, raw, cus, span_ns))
        .collect()
}

/// CUs busy under this share of clocks are idle.
const IDLE_CU_PCT: f64 = 1.0;

/// A sample's values in layout order from `values_over` (the counter units, then the
/// diagnostics) and the HBM reading, or `None` for a glitch to drop and count: a counter
/// unit over 100% while the CUs were idle, which no work can do. Values aren't clamped:
/// a noisy saturated unit reads over 100% in some samples and under in others, so
/// capping each would bias its mean down. A missing HBM reading is NaN, which marks the
/// sample broken, as any unit's would.
pub(crate) fn sample_values(mut values: Vec<f64>, hbm: Option<f64>) -> Option<Vec<f64>> {
    let n = UNIT_CALCS.len();
    let impossible = values[..n].iter().any(|v| *v > 100.0);
    if impossible && values[n + CU_BUSY] < IDLE_CU_PCT {
        return None;
    }
    values.insert(n, hbm.unwrap_or(f64::NAN));
    Some(values)
}
