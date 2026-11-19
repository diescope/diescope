//! How samples become the run's numbers: DIE-Util and its parts, time-weighted over the
//! chip samples, and GPU-Util over the same time.

use crate::collect::catalog::UnitClass;
use crate::collect::{Layout, Sample, UtilSpan};

pub(crate) struct Summary {
    /// Per sample, the busier of the compute and memory systems; time-weighted. Idle time
    /// between kernels is included, because the counters sample it. Time with no usable
    /// samples is left out, and chip coverage gives its share. Engines don't count. It
    /// can exceed both `compute_util` and `memory_util`, when the limit alternates.
    pub(crate) die_util: f64,
    /// Per sample, the busiest compute unit; time-weighted and clamped like `die_util`.
    /// `None` when the layout has no compute unit.
    pub(crate) compute_util: Option<f64>,
    /// The same for the busiest memory unit.
    pub(crate) memory_util: Option<f64>,
    /// Index of the busiest engine by its time-weighted throughput, among engines that
    /// could be read at all. Beside the headline, never in it.
    pub(crate) engine: Option<usize>,
    /// Chip units, then engines, in `Layout::units()` order. `None` for a unit with no
    /// reading in the window.
    pub(crate) units: Vec<Option<f64>>,
    /// Share of the covered time each unit could be read, 0 to 1, in the same order.
    pub(crate) available: Vec<f64>,
    pub(crate) diagnostics: Vec<Option<f64>>,
    /// Index of the compute or memory unit with the highest time-weighted throughput,
    /// among those available for at least `MIN_LIMITING_AVAILABILITY` of the window. An
    /// engine is never the limiting unit.
    pub(crate) limiting: Option<usize>,
    pub(crate) covered_ns: u64,
}

/// A unit read for only part of the window is averaged over a different stretch of time
/// than the others, so it can't be compared with them to pick the limiting unit.
const MIN_LIMITING_AVAILABILITY: f64 = 0.9;

/// Below this share of chip-sampled time covered by GPU-Util, the gap would compare
/// different windows, so it isn't computed.
pub(crate) const MIN_GPU_UTIL_COVERAGE: f64 = 0.9;

/// Below this share of a run covered by usable chip samples, a result is partial: its
/// chip numbers stand for part of the run only, and it says so up front.
pub(crate) const MIN_CHIP_COVERAGE: f64 = 0.9;

/// The share of a run of `window_ns` that `covered_ns` of usable chip samples cover, 0 to 1.
pub(crate) fn chip_coverage(covered_ns: u64, window_ns: u64) -> f64 {
    if window_ns == 0 {
        0.0
    } else {
        (covered_ns as f64 / window_ns as f64).min(1.0)
    }
}

/// A share as a percent with one decimal, floored: 0.89999 is "89.9%".
pub(crate) fn floored_pct(share: f64) -> String {
    format!("{:.1}%", (share * 1000.0).floor() / 10.0)
}

/// GPU-Util time-weighted over [start, end] from the usable spans, and the share of it they
/// cover: the whole run, not only the time chip samples cover.
pub(crate) fn gpu_util_over_window(util: &[UtilSpan], start: u64, end: u64) -> UtilWindow {
    let (mut sum, mut covered) = (0.0, 0u64);
    for u in util.iter().filter(|u| u.is_usable()) {
        let (lo, hi) = (u.start_ns.max(start), u.end_ns.min(end));
        if hi > lo {
            sum += u.value * (hi - lo) as f64;
            covered += hi - lo;
        }
    }
    let span = end.saturating_sub(start);
    UtilWindow {
        mean: (covered > 0).then(|| sum / covered as f64),
        coverage: if span == 0 {
            0.0
        } else {
            (covered as f64 / span as f64).min(1.0)
        },
    }
}

impl Summary {
    /// The limiting unit's index, when it's meaningfully busy.
    fn limiting_busy(&self) -> Option<usize> {
        self.limiting
            .and_then(|i| Some((i, self.units[i]?)))
            .filter(|(_, v)| *v >= 1.0)
            .map(|(i, _)| i)
    }

    /// The limiting unit's name, or "none" when nothing is meaningfully busy.
    pub(crate) fn limiting_name(&self, layout: &Layout) -> &'static str {
        match self.limiting_busy().and_then(|i| layout.units().nth(i)) {
            Some(name) => name,
            None => "none",
        }
    }

    /// The busiest engine's time-weighted throughput.
    pub(crate) fn engine_util(&self) -> Option<f64> {
        self.units[self.engine?]
    }

    /// The busiest engine's name.
    pub(crate) fn engine_name(&self, layout: &Layout) -> Option<&'static str> {
        layout.units().nth(self.engine?)
    }

    /// The limiting unit's class, "compute" or "memory", when it's meaningfully busy.
    pub(crate) fn limiting_class(&self, layout: &Layout) -> Option<UnitClass> {
        self.limiting_busy().map(|i| layout.class(i))
    }
}

/// The part of a sample inside [`t_start`, `t_end`], or `None` if the sample is unusable or
/// falls outside.
pub(crate) fn span(layout: &Layout, s: &Sample, t_start: u64, t_end: u64) -> Option<(u64, u64)> {
    // Rare samples evaluate to NaN, seen once at process exit. Drop them: a chip unit
    // that can't be read says the sample is broken. A NaN engine is different: it marks
    // an unavailable engine, and the sample stays. So does a NaN raw count, which no
    // percentage depends on, and a NaN diagnostic, which marks a diagnostic the device's
    // counter availability refused (an H100 VM's NVLink and PCIe). Each
    // reader skips a non-finite value on its own.
    if s.start_ns == u64::MAX
        || s.end_ns == u64::MAX
        || s.end_ns <= s.start_ns
        || s.values.len() != layout.len()
        || s.values[..layout.chip_units.len()]
            .iter()
            .any(|v| !v.is_finite())
    {
        return None;
    }
    let lo = s.start_ns.max(t_start);
    let hi = s.end_ns.min(t_end);
    (hi > lo).then_some((lo, hi))
}

/// The median length of the usable chip samples, ms, or `None` without any: the interval a
/// clock-count trigger gave. The median, so a drain gap or a partial sample at either end
/// can't move it.
pub(crate) fn median_sample_ms(layout: &Layout, samples: &[Sample]) -> Option<f64> {
    let mut ns: Vec<u64> = (samples.iter())
        .filter(|s| span(layout, s, 0, u64::MAX).is_some())
        .map(|s| s.end_ns - s.start_ns)
        .collect();
    if ns.is_empty() {
        return None;
    }
    ns.sort_unstable();
    let mid = ns.len() / 2;
    let median = if ns.len() % 2 == 1 {
        ns[mid] as f64
    } else {
        (ns[mid - 1] as f64 + ns[mid] as f64) / 2.0
    };
    Some(median / 1e6)
}

/// Each raw count's rate over [`t_start`, `t_end`], per second, in `Layout::counts` order:
/// the count summed over the usable samples, each prorated by the share of its span inside
/// the window, over the time those samples cover. A sample without a reading for the count
/// is left out of both. `None` for a count with no reading in the window. Counted, never a
/// percent times a peak.
pub(crate) fn count_rates(
    layout: &Layout,
    samples: &[Sample],
    t_start: u64,
    t_end: u64,
) -> Vec<Option<f64>> {
    let first = layout.diagnostic_range().end;
    (0..layout.counts.len())
        .map(|k| {
            let (mut total, mut covered) = (0.0, 0u64);
            for s in samples {
                let Some((lo, hi)) = span(layout, s, t_start, t_end) else {
                    continue;
                };
                let Some(v) = s.values.get(first + k).filter(|v| v.is_finite()) else {
                    continue;
                };
                total += v * (hi - lo) as f64 / (s.end_ns - s.start_ns) as f64;
                covered += hi - lo;
            }
            (covered > 0).then(|| total / (covered as f64 / 1e9))
        })
        .collect()
}

/// Time-weighted averages over the part of each sample inside [`t_start`, `t_end`].
/// DIE-Util is computed per sample, then averaged: the busier of the busiest compute unit
/// and the busiest memory unit at that moment. Unavailable units are left out, not
/// counted as zero. Engines are summarized but count toward none of the three. `None` with
/// no usable sample, or when the layout has no compute or memory unit.
pub(crate) fn summarize(
    layout: &Layout,
    samples: &[Sample],
    t_start: u64,
    t_end: u64,
) -> Option<Summary> {
    let n_units = layout.n_units();
    let n = layout.len();
    let mut sums = vec![0f64; n];
    let mut available_ns = vec![0u64; n];
    let (mut die, mut compute, mut memory) = (0f64, 0f64, 0f64);
    let mut total = 0u64;
    for s in samples {
        let Some((lo, hi)) = span(layout, s, t_start, t_end) else {
            continue;
        };
        let w = (hi - lo) as f64;
        total += hi - lo;
        for (i, v) in s.values.iter().enumerate() {
            if !v.is_finite() {
                continue;
            }
            sums[i] += v * w;
            available_ns[i] += hi - lo;
        }
        // A sample with no readable unit counts as idle, against the run.
        let sample = crate::dieutil::of_sample_classes(layout, &s.values);
        die += sample.die_util().unwrap_or(0.0) * w;
        compute += sample.compute.unwrap_or(0.0) * w;
        memory += sample.memory.unwrap_or(0.0) * w;
    }
    if total == 0 {
        return None;
    }
    let avg: Vec<Option<f64>> = sums
        .iter()
        .zip(&available_ns)
        .map(|(s, &a)| (a > 0).then(|| s / a as f64))
        .collect();
    let units = avg[..n_units].to_vec();
    let available: Vec<f64> = available_ns[..n_units]
        .iter()
        .map(|&a| a as f64 / total as f64)
        .collect();
    let limiting = (0..n_units)
        .filter(|&i| layout.class(i) != UnitClass::Engine)
        .filter(|&i| available[i] >= MIN_LIMITING_AVAILABILITY)
        .filter_map(|i| Some((i, units[i]?)))
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i);
    let has = |class| (0..n_units).any(|i| layout.class(i) == class);
    // Without a compute or a memory unit there is no DIE-Util to give: a 0 would feed the
    // gap and headroom as if the chip had idled. No vendor table is like this
    // (`every_table_unit_has_a_class`).
    if !has(UnitClass::Compute) && !has(UnitClass::Memory) {
        return None;
    }
    let mean = |sum: f64| (sum / total as f64).clamp(0.0, 100.0);
    // The first of equal engines, so two idle ones read as the first in the layout.
    let engine = (0..n_units)
        .filter(|&i| layout.class(i) == UnitClass::Engine)
        .filter_map(|i| Some((i, units[i]?)))
        .reduce(|best, e| if e.1 > best.1 { e } else { best })
        .map(|(i, _)| i);
    Some(Summary {
        // The mean is clamped, not each sample (`dieutil::of_sample`): a unit that reads
        // around its peak keeps its mean, so DIE-Util can't read below its limiting
        // unit.
        die_util: mean(die),
        compute_util: has(UnitClass::Compute).then(|| mean(compute)),
        memory_util: has(UnitClass::Memory).then(|| mean(memory)),
        engine,
        units,
        available,
        // A diagnostic from a device tool may be missing from some samples, or all of
        // them (`span`); it's `None` when no sample had it, never 0.
        diagnostics: avg[layout.diagnostic_range()].to_vec(),
        limiting,
        covered_ns: total,
    })
}

/// GPU-Util over the chip-sampled time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct UtilWindow {
    /// Time-weighted over the part of the chip-sampled time that GPU-Util spans cover.
    pub(crate) mean: Option<f64>,
    /// That part's share of the chip-sampled time, 0 to 1.
    pub(crate) coverage: f64,
}

/// GPU-Util restricted to the time the chip samples cover inside [`t_start`, `t_end`], so the
/// gap compares the same window. Each span counts in proportion to its overlap with the
/// chip samples. Time no span covers (a failed read, the start of a run) lowers coverage.
pub(crate) fn gpu_util_over_samples(
    layout: &Layout,
    util: &[UtilSpan],
    samples: &[Sample],
    t_start: u64,
    t_end: u64,
) -> UtilWindow {
    let mut chip: Vec<(u64, u64)> = samples
        .iter()
        .filter_map(|s| span(layout, s, t_start, t_end))
        .collect();
    chip.sort_unstable();
    let mut util: Vec<Timed> = (util.iter().filter(|u| u.is_usable()))
        .map(|u| (u.start_ns, u.end_ns, u.value))
        .collect();
    util.sort_unstable_by_key(|u| u.0);
    gpu_util_over(&chip, &util)
}

/// A stretch of time, start and end in ns, and its value.
pub(crate) type Timed = (u64, u64, f64);

/// GPU-Util over the time the `chip` spans cover, each `util` span counting in proportion
/// to its overlap with them. Both are sorted by start.
pub(crate) fn gpu_util_over(chip: &[(u64, u64)], util: &[Timed]) -> UtilWindow {
    let chip_ns: u64 = chip.iter().map(|(lo, hi)| hi - lo).sum();
    let (mut sum, mut total) = (0f64, 0u64);
    let mut first = 0;
    for &(lo, hi) in chip {
        // GPU-Util spans don't overlap each other, so their ends rise with their starts and
        // the ones ending before this chip span can't overlap later ones either.
        while first < util.len() && util[first].1 <= lo {
            first += 1;
        }
        for &(start, end, value) in &util[first..] {
            if start >= hi {
                break;
            }
            let (a, b) = (lo.max(start), hi.min(end));
            if b > a {
                sum += value * (b - a) as f64;
                total += b - a;
            }
        }
    }
    UtilWindow {
        mean: (total > 0).then(|| sum / total as f64),
        coverage: if chip_ns == 0 {
            0.0
        } else {
            total as f64 / chip_ns as f64
        },
    }
}

/// GPU-Util minus DIE-Util, in percentage points, signed: negative when DIE-Util is the
/// larger, as when a video engine's work isn't counted by GPU-Util. `None` without GPU-Util
/// or when GPU-Util covers too little of the chip-sampled time to compare.
pub(crate) fn gap(die_util: f64, gpu_util: UtilWindow) -> Option<f64> {
    gpu_util
        .mean
        .filter(|_| gpu_util.coverage >= MIN_GPU_UTIL_COVERAGE)
        // Adding 0.0 turns -0.0 into 0.0, so a gap of nothing never reads "-0.0".
        .map(|g| g - die_util + 0.0)
}

#[cfg(test)]
mod tests;
