//! Turning a collector's raw counter values into a sample's values, in the open: each unit
//! and diagnostic by its declared `Recipe`.

use super::{Count, Recipe};

/// How one value is made from the raw values, by index into them.
#[derive(Debug, Clone, Copy)]
enum Combine {
    One(usize),
    Mean(usize, usize),
    /// One value times a factor.
    Scaled(usize, f64),
    /// Bytes read and written over a sample, as a share of what a memory with peak
    /// bandwidth `peak` (bytes per second) could move in the sample's span.
    Traffic {
        read: usize,
        write: usize,
        peak: f64,
    },
}

/// Where each of a layout's values comes from in a raw sample, worked out once per
/// device.
#[derive(Debug)]
pub(crate) struct Plan {
    metrics: Vec<&'static str>,
    units: Vec<Combine>,
    diagnostics: Vec<Combine>,
    counts: Vec<usize>,
}

impl Plan {
    /// The plan for chip units and diagnostics, each a name and its recipe, then `counts`,
    /// each counter sampled once. `memory_peak` is the GPU's peak memory bandwidth, in
    /// bytes per second, for a unit read as traffic. An error names a recipe that can't be
    /// planned: a unit read through the management library, a count that isn't a
    /// `Recipe::Count`, or traffic with no peak to compare it with.
    pub(crate) fn new(
        units: &[(&str, Recipe)],
        diagnostics: &[(&str, Recipe)],
        counts: &[Count],
        memory_peak: Option<f64>,
    ) -> Result<Plan, String> {
        let mut metrics: Vec<&'static str> = Vec::new();
        let mut index = |name: &'static str| match metrics.iter().position(|m| *m == name) {
            Some(i) => i,
            None => {
                metrics.push(name);
                metrics.len() - 1
            }
        };
        let mut combine = |&(name, ref r): &(&str, Recipe)| -> Result<Combine, String> {
            match *r {
                Recipe::Metric(m) => Ok(Combine::One(index(m))),
                Recipe::MeanOf(a, b) => Ok(Combine::Mean(index(a), index(b))),
                Recipe::Scaled { metric, factor } => Ok(Combine::Scaled(index(metric), factor)),
                Recipe::BytesOverPeak { read, write } => {
                    let peak = memory_peak
                        .filter(|p| p.is_finite() && *p > 0.0)
                        .ok_or_else(|| {
                            format!("{name}: the GPU's peak memory bandwidth isn't known")
                        })?;
                    Ok(Combine::Traffic {
                        read: index(read),
                        write: index(write),
                        peak,
                    })
                }
                Recipe::SumOf(..) => Err(format!(
                    "{name}: a counter plan doesn't sum counters ({r:?})"
                )),
                Recipe::GibPerSecOverPeak { .. } => Err(format!(
                    "{name}: a counter plan doesn't convert counters ({r:?})"
                )),
                Recipe::Count { .. } | Recipe::Device { .. } => {
                    Err(format!("{name}: a unit reads percents, not {r:?}"))
                }
            }
        };
        let units = units.iter().map(&mut combine).collect::<Result<_, _>>()?;
        let diagnostics = diagnostics
            .iter()
            .map(&mut combine)
            .collect::<Result<_, _>>()?;
        let counts = (counts.iter())
            .map(|c| match c.recipe {
                Recipe::Count { metric, .. } => Ok(index(metric)),
                ref r => Err(format!("{}: a count is a Recipe::Count, not {r:?}", c.unit)),
            })
            .collect::<Result<_, String>>()?;
        Ok(Plan {
            metrics,
            units,
            diagnostics,
            counts,
        })
    }

    /// The counters to sample, in the order `values` reads them.
    pub(crate) fn metrics(&self) -> &[&'static str] {
        &self.metrics
    }

    /// A sample's values in layout order, minus the engines, from `raw`: one value per
    /// `metrics()` entry. NaN stays NaN, and a missing value is NaN, so a broken reading
    /// is still dropped. A unit read as traffic needs the sample's span, so without one
    /// (`values`) it's NaN.
    pub(crate) fn values_over(&self, raw: &[f64], span_ns: Option<u64>) -> Vec<f64> {
        let get = |i: usize| raw.get(i).copied().unwrap_or(f64::NAN);
        let value = |c: &Combine| match *c {
            Combine::One(a) => get(a),
            // A NaN half makes a NaN mean, so a broken reading is still dropped.
            Combine::Mean(a, b) => (get(a) + get(b)) / 2.0,
            Combine::Scaled(a, factor) => get(a) * factor,
            Combine::Traffic { read, write, peak } => match span_ns.filter(|ns| *ns > 0) {
                Some(ns) => (get(read) + get(write)) / (peak * ns as f64 / 1e9) * 100.0,
                None => f64::NAN,
            },
        };
        (self.units.iter().map(value))
            .chain(self.diagnostics.iter().map(value))
            .chain(self.counts.iter().map(|&c| get(c)))
            .collect()
    }

    /// `values_over` without a span, for plans with no unit that needs one.
    pub(crate) fn values(&self, raw: &[f64]) -> Vec<f64> {
        self.values_over(raw, None)
    }

    /// How many of `values`' first values are chip units, the rest being diagnostics and
    /// counts: the range a chip source's guard reads.
    pub(crate) fn unit_values(&self) -> usize {
        self.units.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two halves of one unit read as their mean, and a NaN half is a NaN mean, never the
    /// other half alone.
    #[test]
    fn mean_of_two_halves() {
        let fp32 = Recipe::MeanOf("heavy", "lite");
        let plan = Plan::new(&[("FP32", fp32)], &[], &[], None).unwrap();
        assert_eq!(plan.metrics(), ["heavy", "lite"]);
        assert_eq!(plan.values(&[90.0, 50.0]), [70.0]);
        assert!(plan.values(&[f64::NAN, 50.0])[0].is_nan());
        assert!(plan.values(&[90.0])[0].is_nan(), "a missing half");
    }

    /// A counter several values read is sampled once, and units come before diagnostics
    /// and counts in a sample.
    #[test]
    fn each_counter_is_sampled_once_in_layout_order() {
        let count = Count {
            unit: "dram",
            recipe: Recipe::Count {
                metric: "bytes",
                quantity: "bytes",
            },
        };
        let plan = Plan::new(
            &[("A", Recipe::Metric("a")), ("B", Recipe::MeanOf("a", "b"))],
            &[("D", Recipe::Metric("b"))],
            &[count],
            None,
        )
        .unwrap();
        assert_eq!(plan.metrics(), ["a", "b", "bytes"]);
        assert_eq!(plan.unit_values(), 2);
        assert_eq!(plan.values(&[10.0, 30.0, 7.0]), [10.0, 20.0, 30.0, 7.0]);
    }

    /// Only percents are planned: a unit read through the management library, or a count
    /// that isn't one, is a mistake in the table.
    #[test]
    fn only_percents_and_counts_are_planned() {
        let device = Recipe::Device {
            tool: "nvml",
            field: "encoder_utilization",
        };
        let e = Plan::new(&[("Video", device)], &[], &[], None).unwrap_err();
        assert!(e.starts_with("Video: a unit reads percents"), "{e}");
        let bad = Count {
            unit: "dram",
            recipe: Recipe::Metric("x"),
        };
        let e = Plan::new(&[], &[], &[bad], None).unwrap_err();
        assert!(e.starts_with("dram: a count is a Recipe::Count"), "{e}");
    }

    /// The recipes that need vendor code are refused whether a unit or a diagnostic names
    /// them, and the error names that input and the recipe.
    #[test]
    fn vendor_recipes_are_refused_as_unit_or_diagnostic() {
        let sum = Recipe::SumOf("a", "b");
        let gib = Recipe::GibPerSecOverPeak {
            counter: "c",
            plus: Some("d"),
            peak_gbs: 100.0,
        };
        let cases = [
            ("FP", sum, "FP: a counter plan doesn't sum counters"),
            ("DRAM", gib, "DRAM: a counter plan doesn't convert counters"),
        ];
        for (name, recipe, want) in cases {
            let one = [(name, recipe)];
            let as_unit = Plan::new(&one, &[], &[], None).unwrap_err();
            let as_diagnostic = Plan::new(&[], &one, &[], None).unwrap_err();
            for e in [as_unit, as_diagnostic] {
                assert!(e.starts_with(want), "{e}");
                assert!(e.contains(&format!("{recipe:?}")), "{e}");
            }
        }
    }

    /// DRAM on Turing: the bytes read and written over a sample, as a share of what the
    /// memory's peak bandwidth could move in the sample's span.
    #[test]
    fn bytes_over_peak_is_the_traffic_share_of_the_sample() {
        let dram = Recipe::BytesOverPeak {
            read: "read",
            write: "write",
        };
        // 320 GB/s, a T4's.
        let plan = Plan::new(&[("DRAM", dram)], &[], &[], Some(320e9)).unwrap();
        assert_eq!(plan.metrics(), ["read", "write"]);
        // In 10 ms the memory could move 3.2 GB; 1.6 GB read and 0.8 GB written is 75%.
        let v = plan.values_over(&[1.6e9, 0.8e9], Some(10_000_000));
        assert!((v[0] - 75.0).abs() < 1e-9, "{v:?}");
        // The same bytes over a span twice as long are half the share.
        let v = plan.values_over(&[1.6e9, 0.8e9], Some(20_000_000));
        assert!((v[0] - 37.5).abs() < 1e-9, "{v:?}");
        // No span, a zero span, a NaN half, or a missing one is no measurement.
        assert!(plan.values(&[1.0, 1.0])[0].is_nan());
        assert!(plan.values_over(&[1.0, 1.0], Some(0))[0].is_nan());
        assert!(plan.values_over(&[f64::NAN, 1.0], Some(10))[0].is_nan());
        assert!(plan.values_over(&[1.0], Some(10))[0].is_nan());
    }

    /// A counter whose peak its unit can't reach reads as a share of what the unit can: L1
    /// on Turing, where the data pipe's wavefronts top out at half CUPTI's peak.
    #[test]
    fn a_scaled_counter_is_a_share_of_what_its_unit_reaches() {
        let l1 = Recipe::Scaled {
            metric: "wavefronts",
            factor: 2.0,
        };
        let plan = Plan::new(&[("L1", l1)], &[], &[], None).unwrap();
        assert_eq!(plan.metrics(), ["wavefronts"]);
        assert_eq!(plan.values(&[49.75]), [99.5]);
        assert!(plan.values(&[f64::NAN])[0].is_nan());
        assert!(plan.values(&[])[0].is_nan(), "a missing value");
    }

    /// Traffic can't be a share of a peak nobody knows: a missing, zero or NaN peak is an
    /// error naming the unit, so the counters don't open with a unit that would read NaN.
    #[test]
    fn traffic_needs_a_peak_to_compare_with() {
        let dram = Recipe::BytesOverPeak {
            read: "read",
            write: "write",
        };
        for peak in [None, Some(0.0), Some(f64::NAN), Some(-1.0)] {
            let e = Plan::new(&[("DRAM", dram)], &[], &[], peak).unwrap_err();
            assert_eq!(
                e, "DRAM: the GPU's peak memory bandwidth isn't known",
                "{peak:?}"
            );
        }
    }
}
