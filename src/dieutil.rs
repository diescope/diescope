//! DIE-Util of one sample, the one place it's computed: the busier of the compute and
//! memory systems at that moment, each as the busiest readable unit of its class, as a
//! percent of its peak. Fixed-function engines don't count. Run summaries and samples.csv
//! take it from here, so they can't drift apart.

use crate::collect::catalog::UnitClass;
use crate::collect::Layout;

/// What reports call this way of computing DIE-Util.
pub(crate) const ALGORITHM: &str = "max-compute-memory";

/// One sample's compute and memory throughput. `None` when no unit of that class could
/// be read: the layout has none, or each one read as unavailable.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SampleUtil {
    pub(crate) compute: Option<f64>,
    pub(crate) memory: Option<f64>,
}

impl SampleUtil {
    /// DIE-Util: the larger of the two. `None` when neither could be read.
    pub(crate) fn die_util(self) -> Option<f64> {
        match (self.compute, self.memory) {
            (Some(c), Some(m)) => Some(c.max(m)),
            (c, m) => c.or(m),
        }
    }
}

/// Compute and memory of one sample's `values` (in `layout` order): each the largest
/// readable value among the units of its class. Engines, diagnostics and counts don't
/// count.
///
/// Not clamped: a noisy unit near its peak reads a little over 100 in some samples and
/// under it in others, and capping each sample would pull its mean down, below the
/// unit's own mean. The clamp to 0 to 100 applies to a published mean (`summarize`).
pub(crate) fn of_sample_classes(layout: &Layout, values: &[f64]) -> SampleUtil {
    let (mut compute, mut memory): (Option<f64>, Option<f64>) = (None, None);
    for (i, v) in values[..layout.n_units().min(values.len())]
        .iter()
        .copied()
        .enumerate()
        .filter(|(_, v)| v.is_finite())
    {
        let slot = match layout.class(i) {
            UnitClass::Compute => &mut compute,
            UnitClass::Memory => &mut memory,
            UnitClass::Engine => continue,
        };
        *slot = Some(slot.map_or(v, |m| m.max(v)));
    }
    SampleUtil { compute, memory }
}

/// DIE-Util of one sample: the larger of its compute and memory throughput. `None` when no
/// compute or memory unit could be read.
pub(crate) fn of_sample(layout: &Layout, values: &[f64]) -> Option<f64> {
    of_sample_classes(layout, values).die_util()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures;

    /// Blackwell's layout: Tensor, FP32, Int/logic, Load/store (compute), L2, DRAM
    /// (memory), then the two video engines.
    fn at(layout: &Layout, set: &[(&str, f64)]) -> Vec<f64> {
        let mut v = vec![0.0; layout.len()];
        for (name, value) in set {
            let i = layout.units().position(|u| u == *name).unwrap();
            v[i] = *value;
        }
        v
    }

    /// Compute is the busiest readable compute unit, Memory the busiest memory unit, and
    /// DIE-Util the larger; engines, diagnostics and counts never count; unreadable units
    /// are left out, not read as 0; readings past the peak or below zero stay as read.
    #[test]
    fn the_busiest_readable_compute_or_memory_unit() {
        let layout = fixtures::layout();
        let units = layout.n_units();
        let v = at(&layout, &[("FP32", 40.0), ("L2", 25.0)]);
        let s = of_sample_classes(&layout, &v);
        assert_eq!((s.compute, s.memory), (Some(40.0), Some(25.0)));
        assert_eq!(of_sample(&layout, &v), Some(40.0));
        // Memory can be the larger.
        let v = at(&layout, &[("FP32", 40.0), ("DRAM", 70.0)]);
        assert_eq!(of_sample(&layout, &v), Some(70.0));
        // An engine at 90 is not in any of the three.
        let mut v = at(&layout, &[("FP32", 40.0), ("Video encode", 90.0)]);
        let s = of_sample_classes(&layout, &v);
        assert_eq!((s.compute, s.memory), (Some(40.0), Some(0.0)));
        assert_eq!(of_sample(&layout, &v), Some(40.0));
        // A diagnostic or count above every unit doesn't count either.
        v[units] = 99.0;
        *v.last_mut().unwrap() = 5e9;
        assert_eq!(of_sample(&layout, &v), Some(40.0));
        // Readings past the peak or below zero aren't clamped here.
        let v = at(&layout, &[("FP32", 104.0)]);
        assert_eq!(of_sample(&layout, &v), Some(104.0));
        let negative: Vec<f64> = (0..layout.len()).map(|_| -1.0).collect();
        assert_eq!(of_sample(&layout, &negative), Some(-1.0));
        // Nothing readable: no value.
        let none: Vec<f64> = (0..layout.len()).map(|_| f64::NAN).collect();
        assert_eq!(of_sample(&layout, &none), None);
        assert_eq!(of_sample(&layout, &[]), None);
    }

    /// A class with no readable unit is `None`, and DIE-Util is the other class's value.
    #[test]
    fn a_missing_class_leaves_the_other() {
        let layout = fixtures::layout();
        let mut v = at(&layout, &[("FP32", 40.0), ("L2", 25.0)]);
        for name in ["L2", "DRAM"] {
            let i = layout.units().position(|u| u == name).unwrap();
            v[i] = f64::NAN;
        }
        let s = of_sample_classes(&layout, &v);
        assert_eq!((s.compute, s.memory), (Some(40.0), None));
        assert_eq!(s.die_util(), Some(40.0));
    }

    /// A run's DIE-Util, Compute and Memory are these, time-weighted over the samples
    /// `summarize` admits and clamped to 0 to 100. DIE-Util is the mean of the larger of
    /// the two, so it is above both means when the limit alternates.
    #[test]
    fn summaries_average_them() {
        use crate::collect::Sample;
        use crate::metrics::{span, summarize};
        let check = |layout: &Layout, samples: &[Sample]| {
            let s = summarize(layout, samples, 0, u64::MAX - 1).unwrap();
            let (mut die, mut compute, mut memory, mut total) = (0.0, 0.0, 0.0, 0.0);
            for x in samples {
                let Some((lo, hi)) = span(layout, x, 0, u64::MAX - 1) else {
                    continue;
                };
                let w = (hi - lo) as f64;
                let u = of_sample_classes(layout, &x.values);
                die += u.die_util().unwrap_or(0.0) * w;
                compute += u.compute.unwrap_or(0.0) * w;
                memory += u.memory.unwrap_or(0.0) * w;
                total += w;
            }
            let mean = |sum: f64| (sum / total).clamp(0.0, 100.0);
            for (want, got) in [
                (mean(die), Some(s.die_util)),
                (mean(compute), s.compute_util),
                (mean(memory), s.memory_util),
            ] {
                assert!((want - got.unwrap()).abs() < 1e-9, "{want} vs {got:?}");
            }
            s
        };
        let layout = fixtures::layout();
        let mut samples = fixtures::samples(fixtures::LLAMA_SAMPLES);
        let s = check(&layout, &samples);
        // The recording alternates between the two, so DIE-Util is above both means.
        assert!(s.die_util > s.compute_util.unwrap().max(s.memory_util.unwrap()));
        // A sample with nothing readable is broken, and both leave it out.
        samples[3].values.fill(f64::NAN);
        check(&layout, &samples);
        // An engine's reading changes none of the three, and has its own value.
        let nvenc = fixtures::samples(fixtures::NVENC_SAMPLES);
        let s = check(&layout, &nvenc);
        assert!(s.engine_util().unwrap() > 90.0 && s.die_util < 10.0);
        // A layout with only engines has no compute or memory, so no DIE-Util: it's
        // unavailable, not 0, which would feed the gap and headroom as an idle chip.
        let mut engines = Layout::empty();
        engines.engines = vec!["Video encode", "Video decode"];
        let sample = |start: u64, values: [f64; 2]| Sample {
            start_ns: start,
            end_ns: start + 10,
            values: values.to_vec(),
        };
        let both = [
            sample(0, [40.0, f64::NAN]),
            sample(10, [f64::NAN, f64::NAN]),
        ];
        assert_eq!(of_sample(&engines, &both[0].values), None);
        assert!(summarize(&engines, &both, 0, u64::MAX - 1).is_none());
    }

    /// A unit that reads around its peak keeps its mean: samples aren't capped, so
    /// DIE-Util matches the limiting unit instead of reading below it. Only the mean is
    /// clamped, and only past 0 to 100.
    #[test]
    fn a_noisy_saturated_unit_keeps_its_mean() {
        use crate::collect::Sample;
        use crate::metrics::summarize;
        let mut layout = Layout::empty();
        layout.chip_units = vec!["Tensor"];
        let run = |values: &[f64]| {
            let samples: Vec<Sample> = (0u64..)
                .zip(values)
                .map(|(i, &v)| Sample {
                    start_ns: i * 10,
                    end_ns: i * 10 + 10,
                    values: vec![v],
                })
                .collect();
            summarize(&layout, &samples, 0, u64::MAX - 1).unwrap()
        };
        // 104 and 88: the unit's mean is 96, and so is DIE-Util. Capping each sample
        // would have given 94.
        let s = run(&[104.0, 88.0]);
        assert!((s.die_util - 96.0).abs() < 1e-9, "{}", s.die_util);
        assert!((s.units[0].unwrap() - s.die_util).abs() < 1e-9);
        assert!((s.compute_util.unwrap() - 96.0).abs() < 1e-9);
        // A mean past the peak is clamped to it.
        assert!((run(&[104.0, 102.0]).die_util - 100.0).abs() < 1e-9);
    }
}
