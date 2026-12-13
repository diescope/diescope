//! Int/logic's peak and the reading its work implies. The verdict is `judge::judge_pipe`,
//! the one FP32 is judged by.

use super::{judge_pipe, Geometry, Judged, Point};

pub(in crate::calibrate) const UNIT: &str = "Int/logic";

/// Thread instructions the ALU pipe retires per SM per cycle on compute capability `cc`,
/// from its Int/logic row in `kernels::MEASURED`; `None` until a run measures it.
pub(in crate::calibrate) fn alu_peak(cc: (i32, i32)) -> Option<u32> {
    super::measured(UNIT, cc)?.alu_peak
}

/// The verdict: inconclusive, naming the missing peak, where none is measured, since no
/// reading can be implied; else `judge_pipe`'s.
pub(in crate::calibrate) fn judge(points: &[Point], g: Geometry) -> Judged {
    if g.alu_peak.is_none() {
        let why = format!(
            "{UNIT}: the ALU peak is not measured for compute capability {}.{}",
            g.cc.0, g.cc.1
        );
        return Judged::unjudged(vec![why], None);
    }
    judge_pipe(UNIT, points, g, implied_pct)
}

/// The ALU counter reading `p`'s work implies: instructions over the pipe's peak per SM
/// per cycle, over every SM's elapsed cycles in the window.
pub(in crate::calibrate) fn implied_pct(p: &Point, g: Geometry) -> Option<f64> {
    let peak = f64::from(g.alu_peak?) * f64::from(g.sms) * p.clock_mhz? * 1e6;
    Some(100.0 * p.work / (peak * p.window_s))
}

#[cfg(test)]
mod tests;
