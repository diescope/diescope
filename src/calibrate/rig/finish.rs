//! A load's point: the stamps' work window and the counter window's readings.

use super::batches::Batches;
use super::timing::ClockPair;
use super::Stamp;
use crate::calibrate::judge;
use crate::calibrate::judge::Point;
use crate::collect::{Layout, Recipe, Sample};
use anyhow::Result;

/// What a kernel's stamp times count: NVIDIA's `%globaltimer` is nanoseconds, and gfx9's
/// `s_memrealtime` is ticks of a constant 100 MHz clock.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::calibrate) enum StampClock {
    GlobalTimer,
    // Read by the gfx942 calibrate path, which is not wired yet.
    #[allow(dead_code)]
    Realtime,
}

impl StampClock {
    /// Nanoseconds in one tick of `Realtime`.
    const REALTIME_NS: u64 = 1_000_000_000 / 100_000_000;

    /// The stamps in a stamps buffer, with their times in nanoseconds.
    pub(in crate::calibrate) fn decode(self, words: &[u64]) -> Vec<Stamp> {
        let mut out = crate::calibrate::kernels::stamps(words);
        if self == StampClock::GlobalTimer {
            return out;
        }
        let scale = |t: u64| t * Self::REALTIME_NS;
        for s in &mut out {
            s.ns = scale(s.ns);
            s.first_start_ns = s.first_start_ns.map(scale);
            s.last_end_ns = s.last_end_ns.map(scale);
        }
        out
    }
}

/// The stamps of each block over all measured batches: cycles and time added up, the
/// earliest start and latest end, and the SM the last batch ran it on.
fn merge_stamps(batches: &[Vec<Stamp>]) -> Vec<Stamp> {
    let mut out: Vec<Stamp> = batches.first().cloned().unwrap_or_default();
    for batch in batches.iter().skip(1) {
        for (m, s) in out.iter_mut().zip(batch) {
            m.cycles += s.cycles;
            m.ns += s.ns;
            m.smid = s.smid;
            m.first_start_ns = [m.first_start_ns, s.first_start_ns]
                .into_iter()
                .flatten()
                .min();
            m.last_end_ns = [m.last_end_ns, s.last_end_ns].into_iter().flatten().max();
        }
    }
    out
}

/// What a load measured, before its point is made.
pub(super) struct Concluded<'a> {
    pub(super) p: Point,
    pub(super) batches: Batches,
    /// The stamps of each measured batch that has a buffer of its own or shares the last.
    pub(super) per_batch: Vec<Vec<Stamp>>,
    /// How many of the first measured batches own their stamps buffer.
    pub(super) owned: usize,
    pub(super) pairs: Vec<ClockPair>,
    pub(super) samples: Vec<Sample>,
    pub(super) layout: &'a Layout,
    pub(super) unit_index: usize,
}

/// The load's point: its batches' GPU spans and the clock pairs go into its timing, the
/// counter window moves onto the GPU's times, and `finish` reads the load from them.
pub(super) fn conclude_load(c: Concluded<'_>) -> Result<Point> {
    let (mut p, mut batches, per_batch) = (c.p, c.batches, c.per_batch);
    let (owned, layout, unit_index) = (c.owned, c.layout, c.unit_index);
    let stamps = merge_stamps(&per_batch);
    batches.timing.clock_pairs = c.pairs;
    batches.timing.add_gpu(&per_batch, owned);
    batches.timing.unspanned = batches.steady - owned;
    batches.anchor_window(&p.notes)?;
    p.timing = Some(std::mem::take(&mut batches.timing));
    Ok(finish(p, &batches, &stamps, c.samples, layout, unit_index))
}

/// The load's point from what it measured: the blocks' stamps give the GPU's work window,
/// and `metrics::summarize`, which `run` reads its numbers with, gives the unit's counter
/// over the host's counter window, with the time its usable samples cover.
fn finish(
    mut p: Point,
    b: &Batches,
    stamps: &[Stamp],
    mut samples: Vec<Sample>,
    layout: &Layout,
    unit_index: usize,
) -> Point {
    let cycles: u64 = stamps.iter().map(|s| s.cycles).sum();
    let busy_ns: u64 = stamps.iter().map(|s| s.ns).sum();
    let mut smids: Vec<u64> = stamps.iter().map(|s| s.smid).collect();
    smids.sort_unstable();
    smids.dedup();
    p.smids_distinct = smids.len() == stamps.len();
    p.clock_mhz = (busy_ns > 0).then(|| cycles as f64 / busy_ns as f64 * 1000.0);
    p.work = b.work;
    let Some((from, to)) = b.window else {
        return p;
    };
    let span = gpu_span(stamps).unwrap_or((from, to));
    let window_ns = span.1.saturating_sub(span.0);
    p.window_s = window_ns as f64 / 1e9;
    p.counter_window_s = Some(to.saturating_sub(from) as f64 / 1e9);
    if window_ns > 0 && p.blocks > 0 {
        p.coverage = Some(busy_ns as f64 / f64::from(p.blocks) / window_ns as f64);
    }
    // Engine slots read as unavailable, which the counter's summary leaves out.
    crate::collect::with_engines(layout, &mut samples, &vec![None; layout.engines.len()]);
    if let Some(summary) = crate::metrics::summarize(layout, &samples, from, to) {
        p.counter_pct = summary.units[unit_index];
        let readings = layout.chip_units.iter().zip(&summary.units);
        for (name, reading) in readings {
            if let Some(v) = reading {
                p.unit_readings.insert((*name).to_string(), *v);
            }
        }
        p.sampled_s = Some(summary.covered_ns as f64 * summary.available[unit_index] / 1e9);
    }
    let rates = crate::metrics::count_rates(layout, &samples, from, to);
    for (k, (count, rate)) in layout.counts.iter().zip(rates).enumerate() {
        let Recipe::Count { metric, .. } = count.recipe else {
            continue;
        };
        match (rate, count_shortfall(layout, &samples, k, from, to)) {
            (Some(rate), None) => {
                p.count_rates.insert(metric.to_string(), rate);
            }
            (_, why) => {
                let why = why.unwrap_or_else(|| "no reading".to_string());
                p.notes.push(format!("count {metric}: {why}"));
                p.count_shortfalls.insert(metric.to_string(), why);
            }
        }
    }
    let usable = |s: &Sample| {
        (s.values.get(unit_index).is_some_and(|v| v.is_finite()))
            .then(|| crate::metrics::span(layout, s, from, to))
            .flatten()
    };
    let first = samples.iter().filter_map(usable).map(|(lo, _)| lo).min();
    let last = samples.iter().filter_map(usable).map(|(_, hi)| hi).max();
    p.head_gap_s = first.map(|lo| (lo - from) as f64 / 1e9);
    p.tail_gap_s = last.map(|hi| (to - hi) as f64 / 1e9);
    p
}

/// Why count `k` can't stand for the whole counter window [`from`, `to`], by the rules the
/// unit's counter is held to: the samples that read it cover at least `MIN_SAMPLED` of the
/// window, and begin and end within `MAX_EDGE_GAP_S` of it. `None` when it can.
fn count_shortfall(
    layout: &Layout,
    samples: &[Sample],
    k: usize,
    from: u64,
    to: u64,
) -> Option<String> {
    let at = layout.diagnostic_range().end + k;
    let read: Vec<(u64, u64)> = (samples.iter())
        .filter(|s| s.values.get(at).is_some_and(|v| v.is_finite()))
        .filter_map(|s| crate::metrics::span(layout, s, from, to))
        .collect();
    let (Some(first), Some(last)) = (
        read.iter().map(|(lo, _)| *lo).min(),
        read.iter().map(|(_, hi)| *hi).max(),
    ) else {
        return Some("no reading".to_string());
    };
    let window = to.saturating_sub(from) as f64 / 1e9;
    let covered = read.iter().map(|(lo, hi)| hi - lo).sum::<u64>() as f64 / 1e9;
    let (head, tail) = ((first - from) as f64 / 1e9, (to - last) as f64 / 1e9);
    let max = judge::MAX_EDGE_GAP_S;
    if covered < window * judge::MIN_SAMPLED {
        let share = 100.0 * covered / window;
        let min = 100.0 * judge::MIN_SAMPLED;
        return Some(format!(
            "samples cover {share:.1}% of the counter window; minimum: {min:.0}%"
        ));
    }
    if head > max || tail > max {
        return Some(format!("first sample {head:.3} s and last {tail:.3} s from the window's edges; maximum: {max:.3} s"));
    }
    None
}

/// The span the launches ran over on the GPU's clock: the earliest block start to the
/// latest block end. `None` unless every block wrote both.
pub(super) fn gpu_span(stamps: &[Stamp]) -> Option<(u64, u64)> {
    let mut span: Option<(u64, u64)> = None;
    for s in stamps {
        let (from, to) = (s.first_start_ns?, s.last_end_ns?);
        span = Some(span.map_or((from, to), |(a, b)| (a.min(from), b.max(to))));
    }
    span.filter(|(from, to)| to > from)
}

#[cfg(test)]
mod tests;
