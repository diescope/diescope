//! A load's timing: the clock pairs and batch spans that place its counter window.

use super::batches::{BatchLog, Batches, Drain};
use super::finish::gpu_span;
use super::Stamp;
use anyhow::Result;
use serde::{Deserialize, Serialize};

/// One reading of both clocks around a one-block launch with nothing else queued: the
/// host's `now_ns` before the launch and after it finished, and the block's own
/// `%globaltimer` at its start and end, so the GPU stamps fall between the host times.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub(super) struct ClockPair {
    pub(super) host_before_ns: u64,
    pub(super) host_after_ns: u64,
    pub(super) gpu_start_ns: u64,
    pub(super) gpu_end_ns: u64,
}

/// A load's timing, kept to tell why its counter window and work window differ. Nothing
/// judges by it.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub(in crate::calibrate) struct Timing {
    /// The host's `now_ns` at the load's start: the origin of every host time here.
    pub(super) host_origin_ns: u64,
    /// The GPU's `%globaltimer` at the earliest measured block start: the origin of the
    /// GPU times.
    pub(super) gpu_origin_ns: Option<u64>,
    /// The two clocks read together before the first batch and after the last, outside
    /// the measured window, so each gives their offset to within its own round trip and
    /// the two together show drift. Fewer than two when a reading failed (a note says why).
    pub(super) clock_pairs: Vec<ClockPair>,
    /// Measured batches past the pool, which share one stamps buffer and have no span.
    pub(super) unspanned: usize,
    pub(super) drains: Vec<Drain>,
    pub(super) batches: Vec<BatchLog>,
    /// The most batches the load kept queued behind the one running.
    #[serde(default)]
    pub(super) queue_depth: usize,
    /// Whether the stamps pool held fewer batches than the drains asked for.
    #[serde(default)]
    pub(super) queue_capped: bool,
    /// The largest gap, in microseconds, between one measured batch's GPU end and the
    /// next one's GPU start, where both have a span.
    #[serde(default)]
    pub(super) max_gap_us: Option<u64>,
    /// Which clock set the counter window's start and its end.
    #[serde(default)]
    pub(super) window_from: Anchor,
    #[serde(default)]
    pub(super) window_to: Anchor,
}

/// Where a bound of the counter window came from: the GPU's own stamp of the first
/// measured batch's start or the last one's end, or the time the host saw a batch finish.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq)]
#[serde(rename_all = "snake_case")]
pub(super) enum Anchor {
    #[default]
    Host,
    Gpu,
}

impl Batches {
    /// Moves the counter window onto the GPU's own times (see `Timing::anchored`) and
    /// records which clock set each bound. An error when batches have GPU spans and no
    /// clock pair places them: the host's times are the late ones this replaces, so the
    /// load is refused, not judged on them. `notes` are the load's, for why.
    pub(super) fn anchor_window(&mut self, notes: &[String]) -> Result<()> {
        let Some(host) = self.window else {
            return Ok(());
        };
        let spanned = (self.timing.batches.iter())
            .any(|b| b.steady && (b.gpu_start_us.is_some() || b.gpu_end_us.is_some()));
        if self.timing.clock_offset_ns().is_none() && spanned {
            let why: Vec<&str> = (notes.iter())
                .map(String::as_str)
                .filter(|n| n.starts_with("clock pairing failed"))
                .collect();
            anyhow::bail!(
                "no clock pair was read, so the batches' GPU times can't be placed on the \
                 host's clock: {}",
                why.join("; ")
            );
        }
        let (window, from, to) = self.timing.anchored(host);
        self.window = Some(window);
        self.timing.window_from = from;
        self.timing.window_to = to;
        Ok(())
    }
}

/// The pair from the two host times and the stamp the launch between them wrote.
pub(super) fn pair_of(host_before_ns: u64, host_after_ns: u64, s: &Stamp) -> Result<ClockPair> {
    let (Some(gpu_start_ns), Some(gpu_end_ns)) = (s.first_start_ns, s.last_end_ns) else {
        anyhow::bail!("the launch wrote no timestamps");
    };
    Ok(ClockPair {
        host_before_ns,
        host_after_ns,
        gpu_start_ns,
        gpu_end_ns,
    })
}

/// Microseconds from `from` to `to`.
pub(super) fn us_since(from: u64, to: u64) -> u64 {
    to.saturating_sub(from) / 1000
}

impl Timing {
    /// The host time less the GPU time, in ns, averaged over the clock pairs: each pair's
    /// midpoints agree to within its round trip. `None` with no pair.
    pub(super) fn clock_offset_ns(&self) -> Option<i128> {
        let sum: i128 = (self.clock_pairs.iter())
            .map(|p| {
                let host = i128::from(p.host_before_ns) + i128::from(p.host_after_ns);
                host - i128::from(p.gpu_start_ns) - i128::from(p.gpu_end_ns)
            })
            .sum();
        let n = i128::try_from(self.clock_pairs.len()).ok()?;
        (n > 0).then(|| sum / (2 * n))
    }

    /// The largest gap from one measured batch's GPU end to the next one's GPU start,
    /// between adjacent batches that both have a span. `None` without such a pair.
    pub(super) fn largest_gap_us(&self) -> Option<u64> {
        let spans: Vec<Option<(u64, u64)>> = (self.batches.iter())
            .filter(|b| b.steady)
            .map(|b| Some((b.gpu_start_us?, b.gpu_end_us?)))
            .collect();
        (spans.windows(2))
            .filter_map(|w| Some(w[1]?.0.saturating_sub(w[0]?.1)))
            .max()
    }

    /// The counter window with each bound on the GPU's time where its batch has a span:
    /// `host`'s start becomes the first measured batch's GPU start and its end the last
    /// one's GPU end, on the host clock. A bound whose batch has no span, or a window the
    /// GPU times would invert, keeps `host`'s time, as does a load with no spans to place.
    pub(super) fn anchored(&self, host: (u64, u64)) -> ((u64, u64), Anchor, Anchor) {
        let kept = (host, Anchor::Host, Anchor::Host);
        let (Some(offset), Some(origin)) = (self.clock_offset_ns(), self.gpu_origin_ns) else {
            return kept;
        };
        let place = |us: u64| {
            let ns = i128::from(origin) + i128::from(us) * 1000 + offset;
            u64::try_from(ns).ok()
        };
        let steady: Vec<&BatchLog> = self.batches.iter().filter(|b| b.steady).collect();
        let first = steady.first().and_then(|b| place(b.gpu_start_us?));
        let last = steady.last().and_then(|b| place(b.gpu_end_us?));
        let from = first.unwrap_or(host.0);
        let to = last.unwrap_or(host.1);
        if to <= from {
            return kept;
        }
        let anchor = |gpu: Option<u64>| gpu.map_or(Anchor::Host, |_| Anchor::Gpu);
        ((from, to), anchor(first), anchor(last))
    }

    /// The counter window on the host's clock alone: from the host's reap of the batch
    /// before the first measured one to its reap of the last. `None` with no measured batch.
    #[cfg(test)]
    pub(in crate::calibrate) fn host_window_ns(&self) -> Option<(u64, u64)> {
        let first = self.batches.iter().position(|b| b.steady)?;
        let last = self.batches.iter().rposition(|b| b.steady)?;
        let at = |us: u64| self.host_origin_ns + us * 1000;
        let from = match first.checked_sub(1) {
            Some(before) => at(self.batches[before].done_us),
            None => self.host_origin_ns,
        };
        Some((from, at(self.batches[last].done_us)))
    }

    /// The counter window the load was judged over, on the host's clock: from the end of
    /// the batch before the first measured one to the end of the last, with each bound on
    /// the GPU's time where it has a span (`anchored`). `None` with no measured batch.
    #[cfg(test)]
    pub(in crate::calibrate) fn counter_window_ns(&self) -> Option<(u64, u64)> {
        Some(self.anchored(self.host_window_ns()?).0)
    }

    /// Gives the first `owned` measured batches, in order, the span of their own blocks,
    /// from the earliest start among them; a batch past them shares a buffer and has none.
    pub(super) fn add_gpu(&mut self, per_batch: &[Vec<Stamp>], owned: usize) {
        let spans: Vec<Option<(u64, u64)>> =
            per_batch.iter().take(owned).map(|s| gpu_span(s)).collect();
        let Some(origin) = spans.iter().flatten().map(|(from, _)| *from).min() else {
            return;
        };
        self.gpu_origin_ns = Some(origin);
        let steady = self.batches.iter_mut().filter(|b| b.steady);
        for (b, span) in steady.zip(&spans) {
            b.gpu_start_us = span.map(|(from, _)| us_since(origin, from));
            b.gpu_end_us = span.map(|(_, to)| us_since(origin, to));
        }
        self.max_gap_us = self.largest_gap_us();
    }
}

#[cfg(test)]
mod tests;
