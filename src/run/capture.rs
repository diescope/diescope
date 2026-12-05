//! An xctrace capture's place in a run: when it starts, and the notes a report carries for
//! it. The capture's own numbers come from the chip source.

use crate::collect::{CaptureFacts, Sample};
use std::time::Duration;

/// The longest `--capture-s`: a trace is large.
pub(super) const MAX_CAPTURE_S: i64 = 20;

/// Why a run stopped during its xctrace capture has no chip numbers.
pub(super) const XCTRACE_CUT_BY_STOP: &str =
    "xctrace capture may be partial after stop; chip numbers unavailable";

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

/// Keeps the samples that lie whole inside the run, from `t_start` to `t_end`, and gives
/// how many it left out: a bin that crosses either bound counts as outside the run.
pub(super) fn within_run(samples: &mut Vec<Sample>, t_start: u64, t_end: u64) -> u64 {
    let before = samples.len();
    samples.retain(|s| s.start_ns >= t_start && s.end_ns <= t_end);
    (before - samples.len()) as u64
}

/// The report's notes for a capture, from its facts and the samples it kept, for a run
/// that began at `t_start` and asked for the capture `requested_s` seconds in.
pub(super) fn notes(
    f: &CaptureFacts,
    kept: &[Sample],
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
    let left = f.outside + f.fewer_rings + f.under_95_pct + f.ioreport_missing;
    vec![
        format!(
            "Chip counters: xctrace capture, experimental; {window}; capture limit: {} s",
            f.limit_s
        ),
        format!(
            "Capture bins left out: {left} of {} ms; outside the run: {}; counter from fewer ring buffers than the chip has: {}; counter under 95% of its rows: {}; IOReport missing: {}",
            f.bin_ms, f.outside, f.fewer_rings, f.under_95_pct, f.ioreport_missing
        ),
        format!(
            "Capture start: requested {requested_s} s; actual {:.1} s; capture limit: {} s. Clock and power sampling pause: {:.1} s",
            s(f.capture_start_ns.saturating_sub(t_start)),
            f.limit_s,
            f.pause.as_secs_f64()
        ),
        format!(
            "Trace stop and save after run: {:.1} s",
            f.trace_stop_save.as_secs_f64()
        ),
        "Measurement slowdown: unmeasured; control run: none".to_string(),
    ]
}

#[cfg(test)]
mod tests;
