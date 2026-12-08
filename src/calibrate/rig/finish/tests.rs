//! Tests of a load's point: the work window, counts, sampling and the recorded A100 load.

use super::*;
use crate::calibrate::judge::{self, Geometry, Verdict};
use crate::calibrate::rig::batches::BatchLog;
use crate::calibrate::rig::tests::{blocks_span, recorded_a100_load};
use crate::calibrate::rig::timing::{Anchor, Timing};
use crate::collect::nvidia::units::TABLES;

fn layout() -> Layout {
    TABLES.iter().find(|t| t.key == "Ampere").unwrap().layout()
}

/// A chip sample of `ms` ms from `at_ms` with FP32 at `fp32` and every other value 0.
fn sample(layout: &Layout, at_ms: u64, ms: u64, fp32: f64) -> Sample {
    let mut values = vec![0.0; layout.len() - layout.engines.len()];
    values[layout.chip_units.iter().position(|n| *n == "FP32").unwrap()] = fp32;
    Sample {
        start_ns: (10_000 + at_ms) * 1_000_000,
        end_ns: (10_000 + at_ms + ms) * 1_000_000,
        values,
    }
}

/// A block's stamps: it ran `ns` at 1024 MHz, inside a launch span of one second.
fn stamp(smid: u64, ns: u64) -> Stamp {
    Stamp {
        cycles: ns * 1024 / 1000,
        ns,
        smid,
        first_start_ns: Some(10_000_000_000),
        last_end_ns: Some(11_000_000_000),
    }
}

fn geometry() -> Geometry {
    Geometry {
        cc: (12, 0),
        table: None,
        sms: 4,
        lanes: 128,
        alu_peak: None,
        tensor: crate::calibrate::judge::FIRST_VERSION,
    }
}

/// `samples` and `work` over a one-second window of four SMs, each busy 0.999 s.
fn finished(layout: &Layout, samples: Vec<Sample>, work: f64) -> Point {
    let batches = Batches {
        window: Some((10_000_000_000, 11_000_000_000)),
        work,
        ..Batches::default()
    };
    let stamps: Vec<Stamp> = (0..4).map(|smid| stamp(smid, 999_000_000)).collect();
    let p = Point {
        blocks: 4,
        ..Point::default()
    };
    finish(p, &batches, &stamps, samples, layout, 1)
}

/// Four SMs at 1024 MHz for one second, as two batches of 500 000 passes: 1.048576e12
/// FLOPs, which is every lane of every SM busy, so the counter should read 100%.
fn one_second_load(from_ms: u64, to_ms: u64) -> (Point, Geometry) {
    let layout = layout();
    let samples = (from_ms / 10..to_ms / 10)
        .map(|i| sample(&layout, i * 10, 10, 100.0))
        .collect();
    (
        finished(&layout, samples, 2.0 * 524_288_000_000.0),
        geometry(),
    )
}

#[test]
fn a_hand_counted_load_reads_back_as_its_work_and_passes() {
    let (p, g) = one_second_load(0, 1000);
    assert_eq!(p.work, 1_048_576_000_000.0);
    assert_eq!(p.window_s, 1.0);
    assert_eq!(p.counter_window_s, Some(1.0));
    assert_eq!(p.sampled_s, Some(1.0));
    assert_eq!(p.clock_mhz, Some(1024.0));
    assert!((p.coverage.unwrap() - 0.999).abs() < 1e-12);
    assert!(p.smids_distinct);
    assert_eq!(p.counter_pct, Some(100.0));
    assert!((judge::implied_pct(&p, g).unwrap() - 100.0).abs() < 1e-9);
    let j = judge::judge(&[p], g);
    assert_eq!(j.verdict, Verdict::Pass, "{:?}", j.reasons);
}

#[test]
fn a_load_reads_its_samples_weighted_by_their_time_not_their_mean() {
    let layout = layout();
    let samples = vec![
        sample(&layout, 0, 300, 90.0),
        sample(&layout, 300, 700, 100.0),
    ];
    let p = finished(&layout, samples, 0.0);
    let weighted = (0.3 * 90.0 + 0.7 * 100.0).to_string();
    assert_eq!(p.counter_pct.unwrap().to_string(), weighted);
    assert_ne!(p.counter_pct, Some(95.0));
    assert_eq!(p.sampled_s, Some(1.0));
}

#[test]
fn a_counter_source_that_stops_halfway_makes_the_load_inconclusive() {
    let (p, g) = one_second_load(0, 500);
    assert_eq!(p.sampled_s, Some(0.5));
    let j = judge::judge(&[p], g);
    assert_eq!(j.verdict, Verdict::Inconclusive);
    assert_eq!(
        j.reasons,
        [
            "FP32 samples at 4 SMs: the last ended 0.500 s before the counter window ended; \
             maximum: 0.020 s",
            "FP32 samples at 4 SMs: cover 50.0% of the counter window; minimum: 80%"
        ]
    );
}

#[test]
fn the_gpu_span_is_the_earliest_start_to_the_latest_end() {
    let span = |first, last| Stamp {
        first_start_ns: first,
        last_end_ns: last,
        ..stamp(0, 0)
    };
    assert_eq!(
        gpu_span(&[span(Some(5), Some(9)), span(Some(4), Some(8))]),
        Some((4, 9))
    );
    assert_eq!(
        gpu_span(&[span(Some(5), Some(9)), span(None, Some(8))]),
        None
    );
}

#[test]
fn a_counter_source_that_stops_200_ms_early_is_inconclusive_though_it_covers_80_percent() {
    let (p, g) = one_second_load(0, 800);
    assert_eq!(
        (p.sampled_s, p.head_gap_s, p.tail_gap_s),
        (Some(0.8), Some(0.0), Some(0.2))
    );
    let j = judge::judge(&[p], g);
    assert_eq!(j.verdict, Verdict::Inconclusive);
    assert_eq!(
        j.reasons,
        ["FP32 samples at 4 SMs: the last ended 0.200 s before the counter window ended; maximum: 0.020 s"]
    );
}

#[test]
fn a_counter_source_that_starts_200_ms_late_is_inconclusive() {
    let (p, g) = one_second_load(200, 1000);
    let j = judge::judge(&[p], g);
    assert_eq!(j.verdict, Verdict::Inconclusive);
    assert_eq!(
        j.reasons,
        ["FP32 samples at 4 SMs: the first began 0.200 s after the counter window began; maximum: 0.020 s"]
    );
}

#[test]
fn a_sample_dropped_at_a_drain_on_the_window_edge_is_not_a_dropped_source() {
    let (p, g) = one_second_load(10, 1000);
    assert_eq!(p.head_gap_s, Some(0.01));
    assert_eq!(judge::judge(&[p], g).verdict, Verdict::Pass);
}

/// A one-second load on the Ampere layout with the calibrate counts, 100 samples of 10 ms
/// whose counts `edit` sets: it gets the sample's index and its count values, which are 0
/// to begin with.
fn counted_load(edit: impl Fn(usize, &mut [f64])) -> (Point, Layout) {
    let mut layout = layout();
    let table = TABLES.iter().find(|t| t.key == "Ampere").unwrap();
    layout.counts.extend(table.calibrate_counts());
    let first = layout.diagnostic_range().end - layout.engines.len();
    let samples: Vec<Sample> = (0..100)
        .map(|i| {
            let mut s = sample(&layout, i as u64 * 10, 10, 100.0);
            s.values.resize(layout.len() - layout.engines.len(), 0.0);
            edit(i, &mut s.values[first..]);
            s
        })
        .collect();
    (finished(&layout, samples, 1.0), layout)
}

/// Where a count is among the layout's: the table's DRAM bytes, then the calibrate counts.
fn count_at(layout: &Layout, metric: &str) -> usize {
    let metrics = layout.counts.iter().map(|c| match c.recipe {
        Recipe::Count { metric, .. } => metric,
        _ => "",
    });
    metrics.into_iter().position(|m| m == metric).unwrap()
}

#[test]
fn a_loads_count_rates_are_the_layouts_counts_over_the_counter_window() {
    let (p, layout) = counted_load(|_, v| {
        let at = v.len() - 2;
        v[at] = 5.0;
    });
    assert_eq!(p.unit_readings["FP32"], 100.0);
    assert_eq!(p.unit_readings["Load/store"], 0.0);
    assert_eq!(p.unit_readings.len(), layout.chip_units.len());
    assert_eq!(p.count_rates["sm__cycles_elapsed.sum"], 500.0);
    assert_eq!(p.count_rates["sm__inst_executed_pipe_lsu.sum"], 0.0);
    assert_eq!(p.count_rates.len(), layout.counts.len());
    assert!(p.count_shortfalls.is_empty());
}

#[test]
fn a_count_read_in_only_the_first_sample_is_a_shortfall_not_a_rate() {
    let lsu = "sm__inst_executed_pipe_lsu.sum";
    let layout = counted_load(|_, _| {}).1;
    let at = count_at(&layout, lsu);
    let (p, _) = counted_load(|i, v| {
        v[at] = if i == 0 { 7.0 } else { f64::NAN };
    });
    assert!(!p.count_rates.contains_key(lsu));
    let why = "samples cover 1.0% of the counter window; minimum: 80%";
    assert_eq!(p.count_shortfalls[lsu], why);
    assert!(p.notes.contains(&format!("count {lsu}: {why}")));
    let g = geometry();
    let j = judge::lsu::judge(&[p], g);
    assert_eq!(j.verdict, Verdict::Inconclusive);
    assert!(j
        .reasons
        .contains(&format!("Load/store at 4 SMs: the count {lsu}: {why}")));
}

#[test]
fn a_count_that_starts_late_is_a_shortfall_for_its_edge_gap() {
    let lsu = "sm__inst_executed_pipe_lsu.sum";
    let at = count_at(&counted_load(|_, _| {}).1, lsu);
    let (p, _) = counted_load(|i, v| {
        v[at] = if i < 10 { f64::NAN } else { 1.0 };
    });
    assert!(
        p.count_shortfalls[lsu].starts_with("first sample 0.100 s"),
        "{:?}",
        p.count_shortfalls
    );
}

#[test]
fn a_load_missing_a_count_it_does_not_judge_notes_it_and_keeps_its_verdict() {
    let lts = "lts__cycles_elapsed.sum";
    let at = count_at(&counted_load(|_, _| {}).1, lts);
    let (p, _) = counted_load(|_, v| v[at] = f64::NAN);
    assert!(!p.count_rates.contains_key(lts));
    assert_eq!(p.count_shortfalls[lts], "no reading");
    assert!(p.notes.contains(&format!("count {lts}: no reading")));
    let g = geometry();
    let (whole, _) = counted_load(|_, _| {});
    let (kept, was) = (judge::judge(&[p], g), judge::judge(&[whole], g));
    assert_eq!(kept.verdict, was.verdict);
    assert_eq!(kept.checks, was.checks);
}

/// A load with `blank` unit blanked in every second sample: `sampled_s` is the
/// calibrated unit's own coverage, so another unit's blanks don't lower it.
fn blanked_load(blank: usize) -> Point {
    let layout = layout();
    let mut samples: Vec<Sample> = (0..100)
        .map(|i| sample(&layout, i * 10, 10, 100.0))
        .collect();
    for s in samples.iter_mut().step_by(2) {
        s.values[blank] = f64::NAN;
    }
    finished(&layout, samples, 2.0 * 524_288_000_000.0)
}

#[test]
fn a_calibrated_unit_blank_half_the_time_is_sampled_half_the_time() {
    let p = blanked_load(1);
    assert_eq!(p.sampled_s, Some(0.5));
    assert_eq!(p.counter_pct, Some(100.0));
}

/// A load in which the calibrated unit (FP32) is blank in the samples `blank` picks, and
/// the others read throughout.
fn blank_edge(blank: impl Fn(usize) -> bool) -> Point {
    let layout = layout();
    let samples = (0..100)
        .map(|i| {
            let mut s = sample(&layout, i as u64 * 10, 10, 100.0);
            if blank(i) {
                s.values[1] = f64::NAN;
            }
            s
        })
        .collect();
    finished(&layout, samples, 2.0 * 524_288_000_000.0)
}

#[test]
fn a_calibrated_unit_blank_at_the_head_shows_a_head_gap() {
    let p = blank_edge(|i| i < 10);
    assert!(
        (p.head_gap_s.unwrap() - 0.1).abs() < 1e-9,
        "{:?}",
        p.head_gap_s
    );
    assert_eq!(p.tail_gap_s, Some(0.0));
}

#[test]
fn a_calibrated_unit_blank_at_the_tail_shows_a_tail_gap() {
    let p = blank_edge(|i| i >= 90);
    assert!(
        (p.tail_gap_s.unwrap() - 0.1).abs() < 1e-9,
        "{:?}",
        p.tail_gap_s
    );
    assert_eq!(p.head_gap_s, Some(0.0));
}

#[test]
fn the_stamps_of_two_batches_merge_into_one_span_with_the_times_added() {
    let a = vec![blocks_span(3, 100, 200, 90), blocks_span(4, 110, 190, 70)];
    let b = vec![blocks_span(5, 300, 400, 80), blocks_span(6, 290, 410, 60)];
    let m = merge_stamps(&[a, b]);
    assert_eq!(
        (m[0].first_start_ns, m[0].last_end_ns),
        (Some(100), Some(400))
    );
    assert_eq!(
        (m[1].first_start_ns, m[1].last_end_ns),
        (Some(110), Some(410))
    );
    assert_eq!((m[0].ns, m[1].cycles, m[1].smid), (170, 130, 6));
    assert_eq!(gpu_span(&m), Some((100, 410)));
}

/// The recorded A100 load as `point` hands it to `conclude_load`: the host's window from
/// the last settling batch's `done` to the last measured one's, a stamp per measured
/// batch from its recorded span (the last shares a buffer when `exhausted`), and chip
/// samples every 10 ms across the GPU's window, each counting 1e7 SM cycles.
fn a100_concluded(exhausted: bool) -> (Concluded<'static>, u64) {
    let rec = recorded_a100_load();
    let origin = rec.gpu_origin_ns.unwrap();
    let host_ns = |us: u64| rec.host_origin_ns + us * 1000;
    let settling = rec.batches.iter().rfind(|b| !b.steady).unwrap();
    let steady: Vec<&BatchLog> = rec.batches.iter().filter(|b| b.steady).collect();
    let host = (
        host_ns(settling.done_us),
        host_ns(steady.last().unwrap().done_us),
    );
    let stamp_of = |b: &BatchLog| Stamp {
        cycles: 1,
        ns: 1,
        smid: 0,
        first_start_ns: Some(origin + b.gpu_start_us.unwrap() * 1000),
        last_end_ns: Some(origin + b.gpu_end_us.unwrap() * 1000),
    };
    let per_batch: Vec<Vec<Stamp>> = steady.iter().map(|b| vec![stamp_of(b)]).collect();
    let owned = steady.len() - usize::from(exhausted);
    let mut layout = layout();
    let table = TABLES.iter().find(|t| t.key == "Ampere").unwrap();
    layout.counts.extend(table.calibrate_counts());
    let first = layout.diagnostic_range().end - layout.engines.len();
    let cycles = count_at(&layout, "sm__cycles_elapsed.sum");
    let gpu_from = host_ns(settling.done_us) - 20_143_044;
    let samples: Vec<Sample> = (0..252)
        .map(|i| {
            let start_ns = gpu_from - 5_000_000 + i * 10_000_000;
            let mut s = sample(&layout, 0, 10, 100.0);
            (s.start_ns, s.end_ns) = (start_ns, start_ns + 10_000_000);
            s.values.resize(layout.len() - layout.engines.len(), 0.0);
            s.values[first + cycles] = 1e7;
            s
        })
        .collect();
    let batches = Batches {
        timing: Timing {
            host_origin_ns: rec.host_origin_ns,
            batches: (rec.batches.iter())
                .map(|b| BatchLog {
                    gpu_start_us: None,
                    gpu_end_us: None,
                    ..b.clone()
                })
                .collect(),
            drains: rec.drains.clone(),
            ..Timing::default()
        },
        steady: steady.len(),
        window: Some(host),
        work: 1.0,
        ..Batches::default()
    };
    let c = Concluded {
        p: Point {
            blocks: 108,
            ..Point::default()
        },
        batches,
        per_batch,
        owned,
        pairs: rec.clock_pairs.clone(),
        samples,
        layout: Box::leak(Box::new(layout)),
        unit_index: 1,
    };
    (c, host.0)
}

#[test]
fn the_recorded_a100_load_counts_from_the_gpus_start_not_the_late_done() {
    let (c, host_from) = a100_concluded(false);
    let host_to = c.batches.window.unwrap().1;
    let p = conclude_load(c).unwrap();
    let timing = p.timing.as_ref().unwrap();
    assert_eq!(
        (timing.window_from, timing.window_to),
        (Anchor::Gpu, Anchor::Gpu)
    );
    assert_eq!(timing.unspanned, 0);
    let window = p.counter_window_s.unwrap();
    assert!((window - 2.503653).abs() < 1e-6, "{window}");
    let host_window = (host_to - host_from) as f64 / 1e9;
    assert!((host_window - 2.483546).abs() < 1e-6, "{host_window}");
    let sampled = p.sampled_s.unwrap();
    assert!((sampled - window).abs() < 1e-6, "{sampled} {window}");
    assert_eq!(p.head_gap_s, Some(0.0));
    assert!(p.tail_gap_s.unwrap() < 1e-6, "{:?}", p.tail_gap_s);
    let rate = p.count_rates["sm__cycles_elapsed.sum"];
    assert!((rate - 1e9).abs() < 1e3, "{rate}");
}

#[test]
fn a_load_whose_last_batch_has_no_span_ends_at_the_host_done_and_says_so() {
    let (c, host_from) = a100_concluded(true);
    let host_to = c.batches.window.unwrap().1;
    let p = conclude_load(c).unwrap();
    let timing = p.timing.as_ref().unwrap();
    assert_eq!(
        (timing.window_from, timing.window_to),
        (Anchor::Gpu, Anchor::Host)
    );
    assert_eq!(timing.unspanned, 1);
    let window = p.counter_window_s.unwrap();
    let host_window = (host_to - host_from) as f64 / 1e9;
    assert!(
        (window - host_window - 0.020143).abs() < 1e-6,
        "{window} {host_window}"
    );
    assert_eq!(p.head_gap_s, Some(0.0));
}

#[test]
fn a_recorded_load_with_spans_and_no_pair_is_refused_through_the_point_path() {
    let (mut c, _) = a100_concluded(false);
    c.pairs.clear();
    c.p.notes.push("clock pairing failed: no pair".to_string());
    let e = conclude_load(c).err().unwrap().to_string();
    assert!(
        e.contains("no clock pair was read") && e.contains("no pair"),
        "{e}"
    );
}

fn words(first: u64, last: u64) -> Vec<u64> {
    vec![1_000, 1_000, 7, !first, last]
}

#[test]
fn realtime_stamps_at_100_mhz_are_ten_nanoseconds_a_tick() {
    let s = StampClock::Realtime.decode(&words(500, 1500))[0];
    assert_eq!(s.cycles, 1_000);
    assert_eq!(s.ns, 10_000);
    assert_eq!(s.first_start_ns, Some(5_000));
    assert_eq!(s.last_end_ns, Some(15_000));
    assert_eq!(s.smid, 7);
}

#[test]
fn global_timer_stamps_are_already_nanoseconds() {
    let s = StampClock::GlobalTimer.decode(&words(500, 1500))[0];
    assert_eq!(
        (s.ns, s.first_start_ns, s.last_end_ns),
        (1_000, Some(500), Some(1_500))
    );
}

#[test]
fn a_block_that_never_wrote_has_no_span() {
    let s = StampClock::Realtime.decode(&[0, 0, 0, 0, 0])[0];
    assert_eq!((s.first_start_ns, s.last_end_ns), (None, None));
}

#[test]
fn realtime_stamps_through_finish_give_coverage_duration_and_clock() {
    let (busy_ticks, window_ticks) = (9_950_000u64, 10_000_000u64);
    let cycles = 189_050_000u64;
    let mut w = Vec::new();
    for b in 0..304u64 {
        w.extend([cycles, busy_ticks, b, !1_000, 1_000 + window_ticks]);
    }
    let stamps = StampClock::Realtime.decode(&w);
    let batches = Batches {
        window: Some((10_000_000_000, 10_100_000_000)),
        work: 1.0,
        ..Batches::default()
    };
    let p = Point {
        blocks: 304,
        ..Point::default()
    };
    let p = finish(p, &batches, &stamps, Vec::new(), &layout(), 1);
    assert!((p.coverage.unwrap() - 0.995).abs() < 1e-12);
    assert_eq!(p.window_s, 0.1);
    assert!((p.clock_mhz.unwrap() - 1900.0).abs() < 1e-9);
    assert!(p.smids_distinct);
}
