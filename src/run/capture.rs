//! An xctrace capture's place in a run: when it starts, and the notes a report carries for
//! it. The capture's own numbers come from the chip source.

use crate::collect::{CaptureFacts, CounterRow, Layout, Sample};
use crate::metrics;
use std::collections::BTreeMap;
use std::time::Duration;

/// The longest `--capture-s`: a trace is large.
pub(super) const MAX_CAPTURE_S: i64 = 20;

/// Why a run stopped during its xctrace capture has no chip numbers.
pub(super) const XCTRACE_CUT_BY_STOP: &str = "Chip counters: none; xctrace capture cut by stop";

/// Whether `--capture-at` should start the capture now: asked for, not started yet, and
/// `at` seconds into the run.
pub(super) fn capture_due(at: Option<f64>, started: bool, elapsed: Duration) -> bool {
    !started && at.is_some_and(|s| elapsed.as_secs_f64() >= s)
}

/// Why there's no DIE-Util when the command ended while xctrace was starting: the run's
/// end is when that was seen, `seen_ns` into it, up to `pause` after the command ended.
pub(super) fn ended_while_starting(seen_ns: u64, pause: Duration) -> String {
    format!(
        "the command ended while xctrace was starting; its end was seen {:.1} s into the \
         run, up to {:.1} s after it came",
        seen_ns as f64 / 1e9,
        pause.as_secs_f64()
    )
}

/// Why a `--capture-at` capture never started: the command ended first, `run_ns` in.
pub(super) fn no_capture_reason(at: f64, run_ns: u64) -> String {
    format!(
        "the xctrace capture was due {at} s into the run, and the command ended at {:.1} s \
         before it started",
        run_ns as f64 / 1e9
    )
}

pub(super) const OUTSIDE_RUN: &str = "outside_run";
pub(super) const UNUSABLE: &str = "unusable_sample";
pub(super) const CUT_BY_SIGNAL: &str = "cut_by_signal";
pub(super) const NOT_SUMMARIZED: &str = "not_summarized";
pub(super) const NO_SAMPLES: &str = "no_samples";
pub(super) const MEAN_NOT_FINITE: &str = "mean_not_finite";
/// The slugs a chip source gives a bin it left out (`CounterRow::left_out`) that the
/// notes name: counters from fewer rings than the chip has, under 95% of their rows, no
/// IOReport, or a unit's counter missing.
pub(super) const INCOMPLETE_RINGS: &str = "incomplete_rings";
pub(super) const PARTIAL_ROWS: &str = "partial_rows";
pub(super) const NO_IOREPORT: &str = "no_ioreport";
pub(super) const MISSING_COUNTER: &str = "missing_counter";

/// A bin the summary does not read, and why, as counters.csv and the notes both say it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Discard {
    pub(super) start_ns: u64,
    pub(super) end_ns: u64,
    pub(super) reason: &'static str,
}

/// How many of `discarded` carry `reason`.
pub(super) fn counted(discarded: &[Discard], reason: &str) -> u64 {
    discarded.iter().filter(|d| d.reason == reason).count() as u64
}

#[derive(Default)]
struct Fate {
    has_sample: bool,
    unusable: bool,
    cut: bool,
    said: Option<&'static str>,
}

/// The order a bin's reasons outrank each other in, whatever the order of its rows.
const PRECEDENCE: [&str; 7] = [
    OUTSIDE_RUN,
    INCOMPLETE_RINGS,
    PARTIAL_ROWS,
    NO_IOREPORT,
    MISSING_COUNTER,
    NO_SAMPLES,
    MEAN_NOT_FINITE,
];

impl Fate {
    fn say(&mut self, reason: &'static str) {
        let rank = |r: &str| {
            PRECEDENCE
                .iter()
                .position(|p| *p == r)
                .unwrap_or(PRECEDENCE.len())
        };
        if self
            .said
            .is_none_or(|s| (rank(reason), reason) < (rank(s), s))
        {
            self.said = Some(reason);
        }
    }
}

/// The one place a bin's fate is decided. Every bin of the capture, from a sample (kept
/// or taken back by a signal in `cut`) or a counter row, is kept or discarded once. A
/// discarded bin has the first reason that holds: outside the run (`t_start` to `t_end`,
/// by its bounds or by the source's say), unusable by `metrics::span`'s rule, cut by a
/// signal, the source's own reason, a counter with no mean or a mean that is not finite,
/// or no sample emitted. The kept samples and this
/// record are all the summary, counters.csv and the notes read.
pub(super) fn eligible(
    layout: &Layout,
    samples: &mut Vec<Sample>,
    cut: &[Sample],
    rows: &[CounterRow],
    (t_start, t_end): (u64, u64),
) -> Vec<Discard> {
    let mut bins: BTreeMap<(u64, u64), Fate> = BTreeMap::new();
    for (s, taken) in samples
        .iter()
        .map(|s| (s, false))
        .chain(cut.iter().map(|s| (s, true)))
    {
        let fate = bins.entry((s.start_ns, s.end_ns)).or_default();
        fate.has_sample = true;
        fate.cut |= taken;
        fate.unusable |= metrics::span(layout, s, 0, u64::MAX).is_none();
    }
    let needed: Vec<&str> = (layout.unit_info.iter())
        .filter_map(|u| u.recipe.as_ref())
        .flat_map(crate::collect::Recipe::counters)
        .collect();
    for r in rows {
        let fate = bins.entry((r.start_ns, r.end_ns)).or_default();
        let mean = match r.mean {
            _ if !needed.contains(&r.name.as_str()) => None,
            None => Some(NO_SAMPLES),
            Some(m) if !m.is_finite() => Some(MEAN_NOT_FINITE),
            Some(_) => None,
        };
        for reason in r.left_out.into_iter().chain(mean) {
            fate.say(reason);
        }
    }
    let mut out = Vec::new();
    for (&(start_ns, end_ns), f) in &bins {
        let reason = if start_ns < t_start || end_ns > t_end || f.said == Some(OUTSIDE_RUN) {
            OUTSIDE_RUN
        } else if f.unusable {
            UNUSABLE
        } else if f.cut {
            CUT_BY_SIGNAL
        } else if let Some(said) = f.said {
            said
        } else if !f.has_sample {
            NOT_SUMMARIZED
        } else {
            continue;
        };
        out.push(Discard {
            start_ns,
            end_ns,
            reason,
        });
    }
    samples.retain(|s| {
        !out.iter()
            .any(|d| (d.start_ns, d.end_ns) == (s.start_ns, s.end_ns))
    });
    out
}

/// The note that counts the bins left out by reason, from the record alone; `bin_ms` is
/// the capture's bin length where its facts are known.
pub(super) fn left_out_note(discarded: &[Discard], bin_ms: Option<u64>) -> String {
    let n = |reason| counted(discarded, reason);
    let of = bin_ms.map_or(String::new(), |ms| format!(" of {ms} ms"));
    format!(
        "Capture bins left out: {}{of}; outside the run: {}; unusable sample: {}; cut by signal: {}; counter from fewer ring buffers than the chip has: {}; counter under 95% of its rows: {}; IOReport missing: {}; counter missing: {}; counter with no mean: {}; counter mean not finite: {}; no sample emitted: {}",
        discarded.len(),
        n(OUTSIDE_RUN),
        n(UNUSABLE),
        n(CUT_BY_SIGNAL),
        n(INCOMPLETE_RINGS),
        n(PARTIAL_ROWS),
        n(NO_IOREPORT),
        n(MISSING_COUNTER),
        n(NO_SAMPLES),
        n(MEAN_NOT_FINITE),
        n(NOT_SUMMARIZED)
    )
}

/// The report's notes for a capture, from its facts and the samples it kept, for a run
/// that began at `t_start` and asked for the capture `requested_s` seconds in.
pub(super) fn notes(
    f: &CaptureFacts,
    kept: &[Sample],
    discarded: &[Discard],
    t_start: u64,
    requested_s: f64,
) -> Vec<String> {
    let s = |ns: u64| ns as f64 / 1e9;
    let after = |t: u64| s(t.saturating_sub(f.capture_start_ns));
    let window = match (
        kept.iter().map(|k| k.start_ns).min(),
        kept.iter().map(|k| k.end_ns).max(),
    ) {
        (Some(a), Some(b)) => format!(
            "window: {:.1} to {:.1} s after the counters started",
            after(a),
            after(b)
        ),
        _ => "no bin counted".to_string(),
    };
    vec![
        format!(
            "Chip counters: xctrace capture, experimental, undocumented counter path; {window}; capture limit: {} s",
            f.limit_s
        ),
        left_out_note(discarded, Some(f.bin_ms)),
        format!(
            "Capture start: requested {requested_s} s; actual {:.1} s; capture limit: {} s; IOReport pause: {:.1} s",
            (i128::from(f.capture_start_ns) - i128::from(t_start)) as f64 / 1e9,
            f.limit_s,
            f.pause.as_secs_f64()
        ),
    ]
}

#[cfg(test)]
mod tests;
