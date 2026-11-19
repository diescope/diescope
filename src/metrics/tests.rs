use super::*;
use crate::collect::catalog::UnitClass;

use crate::collect::nvidia::units::{self, UNITS};
use crate::collect::UtilSource;

fn layout() -> Layout {
    units::layout()
}

const ENC: usize = UNITS.len();
const DEC: usize = UNITS.len() + 1;
const MS: u64 = 1_000_000;

/// A sample from `start_ms` to `end_ms` with every unit at 0 except those given.
/// Diagnostics are 0.
fn sample(start_ms: u64, end_ms: u64, set: &[(usize, f64)]) -> Sample {
    let mut values = vec![0.0; layout().len()];
    for &(i, v) in set {
        values[i] = v;
    }
    Sample {
        start_ns: start_ms * MS,
        end_ns: end_ms * MS,
        values,
    }
}

fn util(start_ms: u64, end_ms: u64, value: f64) -> UtilSpan {
    UtilSpan {
        start_ns: start_ms * MS,
        end_ns: end_ms * MS,
        value,
        source: UtilSource::Samples,
    }
}

/// A diagnostic the device's counter availability refused reads NaN in every sample.
/// The samples stay: DIE-Util and the units come out, and only that
/// diagnostic has no reading. A NaN chip unit still drops its sample.
#[test]
fn a_blank_diagnostic_keeps_its_samples() {
    let l = layout();
    let d = l.diagnostic_range();
    assert!(d.len() >= 2, "the test needs two diagnostics");
    let blank = |mut s: Sample| {
        s.values[d.start] = f64::NAN;
        s.values[d.start + 1] = 0.5;
        s
    };
    let samples = vec![
        blank(sample(0, 10, &[(0, 40.0)])),
        blank(sample(10, 20, &[(0, 60.0)])),
    ];
    assert_eq!(span(&l, &samples[0], 0, u64::MAX), Some((0, 10 * MS)));
    let s = summarize(&l, &samples, 0, u64::MAX).expect("a summary");
    assert!((s.die_util - 50.0).abs() < 1e-9, "{}", s.die_util);
    assert_eq!(s.units[0], Some(50.0));
    assert_eq!(s.diagnostics[0], None);
    assert_eq!(s.diagnostics[1], Some(0.5));
    assert_eq!(s.covered_ns, 20 * MS);

    let mut broken = blank(sample(0, 10, &[(0, 40.0)]));
    broken.values[1] = f64::NAN;
    assert_eq!(span(&l, &broken, 0, u64::MAX), None);
}

/// GPU-Util covering the whole chip-sampled time.
fn full(g: f64) -> UtilWindow {
    UtilWindow {
        mean: Some(g),
        coverage: 1.0,
    }
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

/// GPU-Util over the whole window, and how much of it the readings cover.
#[test]
fn gpu_util_over_the_window() {
    let span = |a: u64, b: u64, value| UtilSpan {
        start_ns: a * MS,
        end_ns: b * MS,
        value,
        source: UtilSource::Samples,
    };
    let w = gpu_util_over_window(&[span(0, 50, 80.0), span(50, 90, 40.0)], 0, 100 * MS);
    assert!((w.mean.unwrap() - (80.0 * 50.0 + 40.0 * 40.0) / 90.0).abs() < 1e-9);
    assert!((w.coverage - 0.9).abs() < 1e-12);
}

/// A rate is the count over the time it covers, with a sample cut by the window
/// counting only its share, and a sample without a count left out.
#[test]
fn count_rates_prorate_clipped_samples() {
    let l = units::layout_for(Some("Blackwell"));
    let at = l.diagnostic_range().end;
    let s = |start: u64, end: u64, bytes: f64| {
        let mut values = vec![10.0; l.len()];
        values[at] = bytes;
        Sample {
            start_ns: start * MS,
            end_ns: end * MS,
            values,
        }
    };
    // 1 MB in each 10 ms sample: 100 MB/s. The window cuts the first in half.
    let samples = [s(0, 10, 1e6), s(10, 20, 1e6), s(20, 30, f64::NAN)];
    let r = count_rates(&l, &samples, 5 * MS, 30 * MS);
    // 0.5 MB + 1 MB over 15 ms; the NaN sample counts neither bytes nor time.
    assert!((r[0].unwrap() - 1.5e6 / 0.015).abs() < 1e-3, "{r:?}");
    assert_eq!(count_rates(&l, &samples[2..], 0, 30 * MS), [None]);
    assert!(count_rates(&units::layout(), &[], 0, 1).is_empty());
}

/// Blackwell: diagnostics come from their own range, never from the raw DRAM byte
/// count after them, and a missing count leaves the sample in.
#[test]
fn raw_counts_are_not_diagnostics_and_may_be_missing() {
    let l = units::layout_for(Some("Blackwell"));
    let d = l.diagnostic_range();
    assert_eq!(l.len(), d.end + 1);
    let mut values = vec![10.0; l.len()];
    values[d.end - 1] = 42.0;
    values[d.end] = 1e9;
    let s = |values: Vec<f64>| Sample {
        start_ns: 0,
        end_ns: 10 * MS,
        values,
    };
    let sum = summarize(&l, &[s(values.clone())], 0, 10 * MS).unwrap();
    assert_eq!(sum.diagnostics.len(), l.diagnostics.len());
    assert_eq!(sum.diagnostics.last(), Some(&Some(42.0)));
    assert!(!l.is_count(d.end - 1) && l.is_count(d.end));
    values[d.end] = f64::NAN;
    let sum = summarize(&l, &[s(values.clone())], 0, 10 * MS).unwrap();
    assert_eq!(sum.covered_ns, 10 * MS);
    assert_eq!(sum.die_util, 10.0);
    // A NaN diagnostic, one the device couldn't count, leaves the sample in too, with
    // no reading for that diagnostic.
    values[d.end - 1] = f64::NAN;
    let sum = summarize(&l, &[s(values.clone())], 0, 10 * MS).unwrap();
    assert_eq!(sum.diagnostics.last(), Some(&None));
    assert_eq!(sum.die_util, 10.0);
    // A NaN chip unit still drops it.
    values[0] = f64::NAN;
    assert!(summarize(&l, &[s(values)], 0, 10 * MS).is_none());
}

#[test]
fn die_util_is_time_weighted_per_sample_max() {
    // 100 ms with DRAM at 60 and tensor at 20, then 300 ms with tensor at 40.
    let samples = [
        sample(0, 100, &[(5, 60.0), (0, 20.0)]),
        sample(100, 400, &[(0, 40.0)]),
    ];
    let s = summarize(&layout(), &samples, 0, 400 * MS).unwrap();
    assert!(close(s.die_util, (60.0 * 100.0 + 40.0 * 300.0) / 400.0));
    // Time-weighted tensor is 35, DRAM 15: tensor limits, though DRAM peaked higher.
    assert!(close(s.units[0].unwrap(), 35.0));
    assert_eq!(s.limiting_name(&layout()), "Tensor");
}

#[test]
fn idle_gaps_count_toward_die_util() {
    let samples = [sample(0, 100, &[(0, 80.0)]), sample(100, 400, &[])];
    let s = summarize(&layout(), &samples, 0, 400 * MS).unwrap();
    assert!(close(s.die_util, 20.0));
}

#[test]
fn samples_are_clipped_to_the_window() {
    let samples = [sample(0, 200, &[(0, 50.0)]), sample(200, 400, &[(0, 10.0)])];
    let s = summarize(&layout(), &samples, 100 * MS, 300 * MS).unwrap();
    assert!(close(s.die_util, 30.0));
    assert_eq!(s.covered_ns, 200 * MS);
}

#[test]
fn unavailable_video_is_excluded_not_zero() {
    // Encoder unavailable in every sample, decoder in the first half only.
    let mut samples = [
        sample(0, 100, &[(0, 30.0), (ENC, f64::NAN), (DEC, f64::NAN)]),
        sample(100, 200, &[(0, 30.0), (ENC, f64::NAN), (DEC, 50.0)]),
    ];
    let s = summarize(&layout(), &samples, 0, 200 * MS).unwrap();
    assert_eq!(s.units[ENC], None);
    assert_eq!(s.available[ENC], 0.0);
    // Averaged over the time it was available, with that time reported.
    assert_eq!(s.units[DEC], Some(50.0));
    assert_eq!(s.available[DEC], 0.5);
    assert_eq!(s.available[0], 1.0);
    // Per sample, DIE-Util uses whatever compute or memory unit could be read at that
    // moment: the decoder's 50 isn't one.
    assert!(close(s.die_util, 30.0));
    // Read for half the window, the decoder's 50 isn't comparable with tensor's 30.
    assert_eq!(s.limiting_name(&layout()), "Tensor");
    assert_eq!(s.covered_ns, 200 * MS);

    // A NaN in a chip unit is a broken sample, and that sample is dropped.
    samples[0].values[0] = f64::NAN;
    let s = summarize(&layout(), &samples, 0, 200 * MS).unwrap();
    assert_eq!(s.covered_ns, 100 * MS);
}

#[test]
fn a_saturated_video_engine_is_beside_the_headline_not_in_it() {
    // A video encode: compute units nearly idle, encoder saturated. DIE-Util reads the
    // compute and memory system, and the encoder is on its own line.
    let samples = [sample(0, 1000, &[(0, 2.0), (ENC, 100.0)])];
    let s = summarize(&layout(), &samples, 0, 1000 * MS).unwrap();
    assert!(close(s.die_util, 2.0));
    assert!(close(s.compute_util.unwrap(), 2.0));
    assert!(close(s.memory_util.unwrap(), 0.0));
    assert!(close(s.engine_util().unwrap(), 100.0));
    assert_eq!(s.engine_name(&layout()), Some("Video encode"));
    assert_eq!(s.limiting_name(&layout()), "Tensor");
    assert_eq!(s.limiting_class(&layout()), Some(UnitClass::Compute));
}

#[test]
fn no_samples_gives_none() {
    assert!(summarize(&layout(), &[], 0, 100 * MS).is_none());
    let outside = [sample(200, 300, &[(0, 50.0)])];
    assert!(summarize(&layout(), &outside, 0, 100 * MS).is_none());
    let w = gpu_util_over_samples(&layout(), &[util(0, 300, 50.0)], &outside, 0, 100 * MS);
    assert_eq!(w.mean, None);
    assert_eq!(w.coverage, 0.0);
}

#[test]
fn gpu_util_uses_only_the_counter_window() {
    // Record interval 0 to 10 s. Counters on from 4 s to 6 s only.
    // GPU-Util is 100 outside the window and 20 inside it.
    let spans: Vec<UtilSpan> = (0..10)
        .map(|i| {
            let inside = (4..6).contains(&i);
            util(i * 1000, (i + 1) * 1000, if inside { 20.0 } else { 100.0 })
        })
        .collect();
    let samples: Vec<_> = (400..600)
        .map(|i| sample(i * 10, (i + 1) * 10, &[(0, 10.0)]))
        .collect();
    let w = gpu_util_over_samples(&layout(), &spans, &samples, 0, 10_000 * MS);
    assert!(close(w.mean.unwrap(), 20.0));
    assert!(close(w.coverage, 1.0));
}

#[test]
fn gpu_util_weights_partial_overlap() {
    // Chip samples cover 500 ms to 1500 ms; GPU-Util is 40 to 1 s, then 80 to 2 s.
    let spans = [util(0, 1000, 40.0), util(1000, 2000, 80.0)];
    let samples = [sample(500, 1500, &[])];
    let w = gpu_util_over_samples(&layout(), &spans, &samples, 0, 2000 * MS);
    assert!(close(w.mean.unwrap(), 60.0));
    // Clipped to a window that only reaches 1250 ms: 500 ms at 40, 250 ms at 80.
    let w = gpu_util_over_samples(&layout(), &spans, &samples, 0, 1250 * MS);
    assert!(close(
        w.mean.unwrap(),
        (40.0 * 500.0 + 80.0 * 250.0) / 750.0
    ));
}

#[test]
fn gpu_util_holes_lower_coverage() {
    // Chip samples cover 0 to 1 s. GPU-Util is missing from 200 to 700 ms.
    let spans = [util(0, 200, 30.0), util(700, 1000, 60.0)];
    let samples = [sample(0, 1000, &[])];
    let w = gpu_util_over_samples(&layout(), &spans, &samples, 0, 1000 * MS);
    assert!(close(w.coverage, 0.5));
    assert!(close(
        w.mean.unwrap(),
        (30.0 * 200.0 + 60.0 * 300.0) / 500.0
    ));
}

// Edge cases for the core math, each with inputs built by hand.

/// Milliseconds as nanoseconds.
fn ms(v: u64) -> u64 {
    v * MS
}

/// A sample with chip unit 0 (Tensor) at `v` and everything else 0.
fn tensor(start_ms: u64, end_ms: u64, v: f64) -> Sample {
    sample(start_ms, end_ms, &[(0, v)])
}

#[test]
fn gpu_util_over_window_of_zero_length_has_no_mean_and_no_coverage() {
    let spans = [util(0, 100, 50.0)];
    let w = gpu_util_over_window(&spans, ms(50), ms(50));
    assert_eq!((w.mean, w.coverage), (None, 0.0));
    // A window that ends before it starts is the same.
    let w = gpu_util_over_window(&spans, ms(60), ms(40));
    assert_eq!((w.mean, w.coverage), (None, 0.0));
}

#[test]
fn gpu_util_over_window_counts_only_the_overlap_at_both_edges() {
    // The window is 50 to 150 ms. Each span is cut to the half inside it.
    let spans = [util(0, 100, 20.0), util(100, 200, 80.0)];
    let w = gpu_util_over_window(&spans, ms(50), ms(150));
    assert_eq!(w.mean, Some(50.0));
    assert_eq!(w.coverage, 1.0);
    // One span cut at the start covers half the window and keeps its own value.
    let w = gpu_util_over_window(&[util(0, 100, 40.0)], ms(50), ms(150));
    assert_eq!(w.mean, Some(40.0));
    assert_eq!(w.coverage, 0.5);
}

#[test]
fn unusable_util_spans_are_skipped_and_lower_coverage() {
    let nan = util(0, 50, f64::NAN);
    let mut open = util(50, 100, 80.0);
    open.end_ns = u64::MAX;
    let zero_length = util(100, 100, 80.0);
    let good = util(100, 200, 40.0);
    let w = gpu_util_over_window(&[nan, open, zero_length, good], 0, ms(200));
    assert_eq!(w.mean, Some(40.0));
    assert_eq!(w.coverage, 0.5);
}

#[test]
fn gpu_util_over_samples_skips_nan_unit_samples_and_unusable_spans() {
    let l = layout();
    let mut broken = tensor(100, 200, 5.0);
    broken.values[3] = f64::NAN;
    let samples = [tensor(0, 100, 5.0), broken];
    let bad = util(100, 200, f64::NAN);
    let spans = [util(0, 100, 30.0), bad];
    let w = gpu_util_over_samples(&l, &spans, &samples, 0, ms(200));
    // The broken sample's 100 ms isn't chip-sampled time, so it isn't in the coverage.
    assert_eq!(w.mean, Some(30.0));
    assert_eq!(w.coverage, 1.0);
}

#[test]
fn summarize_of_a_zero_length_window_is_none() {
    let samples = [tensor(0, 100, 50.0)];
    assert!(summarize(&layout(), &samples, ms(50), ms(50)).is_none());
    assert!(summarize(&layout(), &samples, ms(60), ms(40)).is_none());
}

#[test]
fn a_zero_duration_sample_is_dropped() {
    let l = layout();
    let samples = [tensor(50, 50, 99.0), tensor(50, 100, 20.0)];
    assert_eq!(span(&l, &samples[0], 0, ms(100)), None);
    let s = summarize(&l, &samples, 0, ms(100)).unwrap();
    assert_eq!(s.die_util, 20.0);
    assert_eq!(s.covered_ns, ms(50));
    // A sample that ends before it starts is dropped the same way.
    assert_eq!(span(&l, &tensor(80, 60, 99.0), 0, ms(100)), None);
}

#[test]
fn a_sample_with_an_open_end_or_the_wrong_length_is_dropped() {
    let l = layout();
    let mut open = tensor(0, 100, 50.0);
    open.end_ns = u64::MAX;
    assert_eq!(span(&l, &open, 0, ms(100)), None);
    let mut open_start = tensor(0, 100, 50.0);
    open_start.start_ns = u64::MAX;
    assert_eq!(span(&l, &open_start, 0, u64::MAX), None);
    let mut short = tensor(0, 100, 50.0);
    short.values.pop();
    assert_eq!(span(&l, &short, 0, ms(100)), None);
}

#[test]
fn a_gap_between_samples_is_not_in_the_mean_and_shows_in_covered_ns() {
    // 100 ms with no sample in a 300 ms window.
    let samples = [tensor(0, 100, 80.0), tensor(200, 300, 80.0)];
    let s = summarize(&layout(), &samples, 0, ms(300)).unwrap();
    // A gap is neither busy nor idle: the mean is over the 200 ms the samples cover.
    assert_eq!(s.die_util, 80.0);
    assert_eq!(s.covered_ns, ms(200));
}

#[test]
fn a_nan_chip_unit_drops_the_whole_sample_from_every_reading() {
    // One NaN in one unit of the second sample (Load/store).
    let mut samples = [tensor(0, 100, 40.0), tensor(100, 200, 60.0)];
    samples[1].values[3] = f64::NAN;
    let s = summarize(&layout(), &samples, 0, ms(200)).unwrap();
    assert_eq!(s.covered_ns, ms(100));
    assert_eq!(s.die_util, 40.0);
    assert_eq!(s.units[0], Some(40.0));
    assert_eq!(s.available, vec![1.0; s.available.len()]);
}

#[test]
fn a_unit_just_under_1_percent_is_not_limiting() {
    let l = layout();
    let s = summarize(&l, &[tensor(0, 100, 0.99)], 0, ms(100)).unwrap();
    assert_eq!(s.limiting_name(&l), "none");
    assert_eq!(s.limiting_class(&l), None);
    let s = summarize(&l, &[tensor(0, 100, 1.0)], 0, ms(100)).unwrap();
    assert_eq!(s.limiting_name(&l), "Tensor");
}

/// A share is floored to the tenth, so full coverage never reads higher than it was.
#[test]
fn floored_pct_floors_and_does_not_clamp() {
    assert_eq!(floored_pct(0.0), "0.0%");
    assert_eq!(floored_pct(0.5), "50.0%");
    assert_eq!(floored_pct(0.8999), "89.9%");
    assert_eq!(floored_pct(0.999_999), "99.9%");
    assert_eq!(floored_pct(1.0), "100.0%");
    assert_eq!(floored_pct(0.0004), "0.0%");
}

/// The gap is GPU-Util minus DIE-Util, signed, and only when GPU-Util covers enough of the
/// chip-sampled time to compare.
#[test]
fn the_gap_is_gpu_util_minus_die_util() {
    assert_eq!(gap(54.0, full(85.0)), Some(31.0));
    // DIE-Util above GPU-Util, as for work GPU-Util doesn't count: negative.
    assert_eq!(gap(100.0, full(9.0)), Some(-91.0));
    // Never "-0.0".
    assert!(gap(50.0, full(50.0)).unwrap().is_sign_positive());
    let thin = UtilWindow {
        mean: Some(80.0),
        coverage: 0.89,
    };
    assert_eq!(gap(50.0, thin), None);
    let none = UtilWindow {
        mean: None,
        coverage: 0.0,
    };
    assert_eq!(gap(50.0, none), None);
}

/// Chip coverage is the usable samples' share of the run, and a run is partial below the
/// gate.
#[test]
fn chip_coverage_is_a_share_of_the_run() {
    assert_eq!(chip_coverage(45 * MS, 100 * MS), 0.45);
    assert_eq!(chip_coverage(5, 0), 0.0);
    assert_eq!(chip_coverage(120, 100), 1.0);
    assert!(chip_coverage(89_999, 100_000) < MIN_CHIP_COVERAGE);
    assert!(chip_coverage(90, 100) >= MIN_CHIP_COVERAGE);
}

/// The headline numbers as `diescope run` printed them for each recording (one decimal),
/// recomputed from the recorded samples and GPU-Util spans.
#[test]
fn recorded_runs_reproduce_their_headlines() {
    let l = crate::fixtures::layout();
    for (samples, util, gpu, die, gap_pts, limiting) in [
        (
            crate::fixtures::LLAMA_SAMPLES,
            crate::fixtures::LLAMA_UTIL,
            91.7,
            52.1,
            39.6,
            "Load/store",
        ),
        (
            crate::fixtures::NVENC_SAMPLES,
            crate::fixtures::NVENC_UTIL,
            8.4,
            4.2,
            4.2,
            "DRAM",
        ),
    ] {
        let (samples, util) = (
            crate::fixtures::samples(samples),
            crate::fixtures::util(util),
        );
        let s = summarize(&l, &samples, 0, u64::MAX - 1).unwrap();
        let w = gpu_util_over_samples(&l, &util, &samples, 0, u64::MAX - 1);
        assert!(w.coverage >= MIN_GPU_UTIL_COVERAGE, "{}", w.coverage);
        let one_decimal = |v: f64| (v * 10.0).round() / 10.0;
        assert_eq!(one_decimal(w.mean.unwrap()), gpu);
        assert_eq!(one_decimal(s.die_util), die);
        assert_eq!(one_decimal(gap(s.die_util, w).unwrap()), gap_pts);
        assert_eq!(s.limiting_name(&l), limiting);
    }
}
