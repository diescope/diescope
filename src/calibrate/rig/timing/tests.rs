//! Tests of the clock pairs, batch spans and the anchored counter window.

use super::*;
use crate::calibrate::judge::Point;
use crate::calibrate::rig::tests::{blocks_span, recorded, recorded_a100_load};

#[test]
fn a_timing_log_gives_each_measured_batch_its_gpu_span_from_the_earliest_start() {
    let mut t = Timing {
        drains: vec![Drain {
            start_us: 100_000,
            duration_us: 20_000,
        }],
        batches: vec![
            log_span(false, None),
            log_span(true, None),
            log_span(true, None),
        ],
        ..Timing::default()
    };
    let first = vec![blocks_span(0, 5_000_000, 25_000_000, 1)];
    let second = vec![blocks_span(0, 26_000_000, 46_000_000, 1)];
    t.add_gpu(&[first, second], 2);
    assert_eq!(t.gpu_origin_ns, Some(5_000_000));
    let spans: Vec<_> = (t.batches.iter())
        .map(|b| (b.gpu_start_us, b.gpu_end_us))
        .collect();
    assert_eq!(
        spans,
        [
            (None, None),
            (Some(0), Some(20_000)),
            (Some(21_000), Some(41_000))
        ]
    );
    assert_eq!(t.max_gap_us, Some(1_000));
    let json = serde_json::to_string(&t).unwrap();
    assert_eq!(serde_json::from_str::<Timing>(&json).unwrap(), t);
}

#[test]
fn a_point_without_timing_serializes_without_it_and_one_with_it_reads_back() {
    let bare = serde_json::to_value(Point::default()).unwrap();
    assert!(bare.get("timing").is_none());
    let p = Point {
        timing: Some(Timing::default()),
        ..Point::default()
    };
    let back: Point = serde_json::from_value(serde_json::to_value(&p).unwrap()).unwrap();
    assert_eq!(back, p);
}

#[test]
fn batches_past_the_pool_share_a_buffer_and_get_no_span() {
    let mut t = Timing {
        batches: vec![log_span(true, None); 3],
        ..Timing::default()
    };
    let own = vec![blocks_span(0, 1_000_000, 2_000_000, 1)];
    let shared = vec![blocks_span(0, 3_000_000, 9_000_000, 1)];
    t.add_gpu(&[own.clone(), own, shared], 2);
    let ends: Vec<_> = t.batches.iter().map(|b| b.gpu_end_us).collect();
    assert_eq!(ends, [Some(1_000), Some(1_000), None]);
}

#[test]
fn a_clock_pair_brackets_the_gpu_stamps_with_the_host_times() {
    let s = blocks_span(0, 7_000, 9_000, 1);
    let pair = pair_of(1_000, 20_000, &s).unwrap();
    assert_eq!(
        pair,
        ClockPair {
            host_before_ns: 1_000,
            host_after_ns: 20_000,
            gpu_start_ns: 7_000,
            gpu_end_ns: 9_000,
        }
    );
}

#[test]
fn a_launch_that_wrote_no_timestamps_is_no_pair() {
    let none = Stamp {
        first_start_ns: None,
        last_end_ns: None,
        ..blocks_span(0, 0, 0, 0)
    };
    let e = pair_of(1, 2, &none).unwrap_err();
    assert!(e.to_string().contains("no timestamps"), "{e}");
}

fn placed_timing(last_span: Option<(u64, u64)>) -> Timing {
    Timing {
        gpu_origin_ns: Some(500_000_000),
        clock_pairs: vec![ClockPair {
            host_before_ns: 10_000,
            host_after_ns: 10_100,
            gpu_start_ns: 1_000,
            gpu_end_ns: 1_100,
        }],
        batches: vec![
            log_span(false, None),
            log_span(true, Some((0, 19_996))),
            log_span(true, last_span),
        ],
        ..Timing::default()
    }
}

#[test]
fn a_host_done_20_ms_after_the_gpu_start_leaves_the_window_at_the_gpu_start() {
    let t = placed_timing(Some((2_480_000, 2_500_000)));
    let late = (520_009_000, 3_000_050_000);
    let (window, from, to) = t.anchored(late);
    assert_eq!(window, (500_009_000, 3_000_009_000));
    assert_eq!((from, to), (Anchor::Gpu, Anchor::Gpu));
}

#[test]
fn a_last_batch_past_the_pool_keeps_the_host_end_and_says_so() {
    let t = placed_timing(None);
    let (window, from, to) = t.anchored((520_009_000, 3_000_050_000));
    assert_eq!(window, (500_009_000, 3_000_050_000));
    assert_eq!((from, to), (Anchor::Gpu, Anchor::Host));
}

#[test]
fn a_load_with_spans_and_no_clock_pair_is_refused_naming_the_pair() {
    let mut timing = placed_timing(Some((2_480_000, 2_500_000)));
    timing.clock_pairs.clear();
    let mut b = Batches {
        timing,
        window: Some((520_009_000, 3_000_050_000)),
        ..Batches::default()
    };
    let notes = ["clock pairing failed: the launch wrote no timestamps".to_string()];
    let e = b.anchor_window(&notes).unwrap_err().to_string();
    assert!(e.contains("no clock pair was read"), "{e}");
    assert!(e.contains("the launch wrote no timestamps"), "{e}");
    assert_eq!(b.window, Some((520_009_000, 3_000_050_000)));
}

#[test]
fn a_load_with_no_spans_and_no_pair_keeps_the_host_window() {
    let mut b = Batches {
        window: Some((520_009_000, 3_000_050_000)),
        ..Batches::default()
    };
    b.anchor_window(&[]).unwrap();
    assert_eq!(b.window, Some((520_009_000, 3_000_050_000)));
    assert_eq!(b.timing.window_from, Anchor::Host);
    assert_eq!(b.timing.window_to, Anchor::Host);
}

#[test]
fn gpu_bounds_that_would_invert_the_window_keep_the_host_window() {
    let t = placed_timing(Some((0, 0)));
    let host = (520_009_000, 3_000_050_000);
    assert_eq!(t.anchored(host), (host, Anchor::Host, Anchor::Host));
}

#[test]
fn the_offset_averages_the_clock_pairs() {
    let mut t = placed_timing(None);
    assert_eq!(t.clock_offset_ns(), Some(9_000));
    t.clock_pairs.push(ClockPair {
        host_before_ns: 20_000,
        host_after_ns: 20_100,
        gpu_start_ns: 1_000,
        gpu_end_ns: 1_100,
    });
    assert_eq!(t.clock_offset_ns(), Some(14_000));
}

#[test]
fn the_a100_tensor_load_has_its_window_start_at_the_gpu_start() {
    let t: Timing = recorded_a100_load();
    let host_ns = |us: u64| t.host_origin_ns + us * 1000;
    let settling = t.batches.iter().rfind(|b| !b.steady).unwrap();
    let last = t.batches.iter().rfind(|b| b.steady).unwrap();
    let host = (host_ns(settling.done_us), host_ns(last.done_us));
    let ((from, to), at_from, at_to) = t.anchored(host);
    assert_eq!((at_from, at_to), (Anchor::Gpu, Anchor::Gpu));
    let late_ms = (host.0 - from) as f64 / 1e6;
    assert!((20.0..20.3).contains(&late_ms), "{late_ms}");
    let window_ms = (to - from) as f64 / 1e6;
    assert!((2503.0..2504.0).contains(&window_ms), "{window_ms}");
}

#[test]
fn the_recorded_l40s_load_has_its_largest_steady_gap_pinned() {
    let t = recorded(include_str!("../../testdata/l40s_tensor_load0_timing.json"));
    assert_eq!(t.largest_gap_us(), Some(20_114));
}

#[test]
fn the_largest_gap_skips_a_pair_with_a_missing_span_not_the_rest() {
    let spans = [Some((0, 20)), None, Some((50, 70)), Some((100, 120))];
    let mut t = Timing {
        batches: (std::iter::once(log_span(false, None)))
            .chain(spans.iter().map(|s| log_span(true, *s)))
            .collect(),
        ..Timing::default()
    };
    assert_eq!(t.largest_gap_us(), Some(30));
    t.batches.truncate(2);
    assert_eq!(t.largest_gap_us(), None);
}

fn log_span(steady: bool, span: Option<(u64, u64)>) -> BatchLog {
    BatchLog {
        steady,
        queued_us: 0,
        done_us: 0,
        gpu_start_us: span.map(|s| s.0),
        gpu_end_us: span.map(|s| s.1),
    }
}
