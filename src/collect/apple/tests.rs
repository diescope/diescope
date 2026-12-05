use super::*;

#[test]
fn the_m4_max_name_has_its_cores() {
    let n = names(Some("Apple M4 Max\n"), Some(40));
    assert_eq!(n.gpu, "Apple M4 Max (40-core GPU)");
    assert_eq!(n.chip.as_deref(), Some("Apple M4 Max"));
}

#[test]
fn no_core_count_names_the_chip() {
    let n = names(Some("Apple M1 Ultra"), None);
    assert_eq!(
        (n.gpu.as_str(), n.chip.as_deref()),
        ("Apple M1 Ultra", Some("Apple M1 Ultra"))
    );
}

#[test]
fn no_brand_leaves_the_chip_out() {
    assert_eq!(names(None, Some(8)).gpu, "Apple GPU (8-core GPU)");
    assert_eq!(
        names(Some("  "), None),
        Names {
            gpu: "Apple GPU".into(),
            chip: None,
            cores: None
        }
    );
}

#[test]
fn the_family_is_the_class_suffix() {
    assert_eq!(architecture("AGXAcceleratorG16X").as_deref(), Some("G16X"));
    assert_eq!(architecture("IntelAccelerator"), None);
}

/// Hands out the intervals it was given, then fails.
struct Scripted(std::vec::IntoIter<Result<ioreport::Interval, String>>);

impl Intervals for Scripted {
    fn read(&mut self) -> anyhow::Result<ioreport::Interval> {
        self.0
            .next()
            .unwrap_or_else(|| Err("IOReport gave no sample".into()))
            .map_err(|e| anyhow::anyhow!(e))
    }
}

const BASE: u64 = 1_000_000_000;

/// Time in the units the memory traffic tests count in (one per 100 µs), as run ns.
fn at(units: u64) -> u64 {
    BASE + (units - 1_000) * 100_000
}

fn interval(residency: [u64; 3]) -> ioreport::Interval {
    ioreport::Interval {
        dt_ns: 100_000_000,
        residency: residency.to_vec(),
        gpu_mj: Some(5000.0),
        energy_mj: None,
        ..Default::default()
    }
}

fn scripted(ivs: Vec<Result<ioreport::Interval, String>>) -> collect::Gpu {
    let n = names(Some("Apple M4 Max"), Some(40));
    gpu_from(
        n,
        Some("macOS 27.0.1".into()),
        Some("G16X".into()),
        vec![0, 400, 1200],
        Scripted(ivs.into_iter()),
    )
}

#[test]
fn the_gpu_is_named_with_its_chip_and_driver() {
    let gpu = scripted(Vec::new());
    let id = gpu.device.identity();
    assert_eq!(id.name, "Apple M4 Max (40-core GPU)");
    assert_eq!(id.driver.as_deref(), Some("macOS 27.0.1"));
    assert_eq!(id.architecture.as_deref(), Some("G16X"));
}

#[test]
fn the_mac_opens_chip_counters_that_read_nothing() {
    let gpu = scripted(Vec::new());
    let chip = gpu
        .open_chip(collect::Cadence {
            interval_ms: 10,
            drain_ms: 1000,
            hold_ms: 10_000,
        })
        .unwrap();
    assert!(!chip.reads_counters());
    assert_eq!(chip.chip(), "Apple M4 Max");
    assert_eq!(chip.label(), "off");
}

#[test]
fn the_first_read_marks_the_start_and_each_later_one_is_a_span() {
    let mut gpu = scripted(vec![
        Ok(interval([0, 0, 1])),
        Ok(interval([50, 0, 50])),
        Ok(interval([0, 0, 1])),
    ]);
    let mut out = Vec::new();
    gpu.device.read_util(at(1_000), &mut out);
    assert!(out.is_empty());
    assert!(!gpu.device.util_reaches(at(1_000)));
    gpu.device.read_util(at(2_000), &mut out);
    assert_eq!(out.len(), 1);
    assert_eq!(
        (out[0].start_ns, out[0].end_ns, out[0].value),
        (at(1_000), at(2_000), 50.0)
    );
    assert_eq!(gpu.device.util_label(out[0].source), "ioreport-gpuph");
    assert!(gpu.device.util_reaches(at(2_000)));
    assert!(!gpu.device.util_reaches(at(2_000) + 1));
}

/// Calls at 100 and 200 ms that sample at 110 and 230 ms read 2.4 J over 120 ms: 20 W,
/// not the 24 W of dividing by the 100 ms between the calls.
#[test]
fn a_slow_read_moves_the_span_to_its_samples_and_keeps_the_power() {
    let ms = 1_000_000;
    let first = ioreport::Interval {
        taken_after_ns: 10 * ms,
        ..interval([0, 0, 1])
    };
    let second = ioreport::Interval {
        dt_ns: 120 * ms,
        taken_after_ns: 30 * ms,
        gpu_mj: Some(2400.0),
        ..interval([50, 0, 50])
    };
    let mut gpu = scripted(vec![Ok(first), Ok(second)]);
    let mut out = Vec::new();
    let t0 = BASE;
    gpu.device.read_util(t0 + 100 * ms, &mut out);
    gpu.device.read_util(t0 + 200 * ms, &mut out);
    assert_eq!(
        (out[0].start_ns, out[0].end_ns),
        (t0 + 110 * ms, t0 + 230 * ms)
    );
    let c = gpu
        .device
        .clock_power_over(t0 + 110 * ms, t0 + 230 * ms)
        .unwrap();
    assert!((c.power_w.unwrap() - 20.0).abs() < 1e-9, "{c:?}");
    assert_eq!(c.time_coverage, 1.0);
}

#[test]
fn the_clock_and_power_come_from_the_spans_in_the_window() {
    let mut gpu = scripted(vec![Ok(interval([0, 0, 1])), Ok(interval([50, 0, 50]))]);
    let mut out = Vec::new();
    let (t0, t1) = (1_000_000_000, 1_100_000_000);
    gpu.device.read_util(t0, &mut out);
    gpu.device.read_util(t1, &mut out);
    let c = gpu.device.clock_power_over(t0, t1).unwrap();
    assert_eq!(c.clock_mhz, Some(1200.0));
    assert!((c.power_w.unwrap() - 50.0).abs() < 1e-9);
    assert_eq!(gpu.device.clock_power_over(0, 500), None);
}

/// A failed read, whichever way it failed, costs the stretch it covers and the interval
/// after it: the first good read only sets the baseline, and the next books a span from
/// its own start, whether or not the reader's baseline moved on the failure.
#[test]
fn a_failed_read_costs_the_stretch_and_the_interval_after_it() {
    let failures = [
        "IOReport gave no sample",
        "IOReport gave no delta",
        "IOReport's delta has no GPU Stats / GPUPH channel",
    ];
    for why in failures {
        let two_intervals = ioreport::Interval {
            gpu_mj: Some(10_000.0),
            ..interval([0, 0, 200])
        };
        let ivs = vec![
            Ok(interval([0, 0, 1])),
            Err(why.to_string()),
            Ok(two_intervals),
            Ok(interval([0, 0, 100])),
        ];
        let mut gpu = scripted(ivs);
        let mut out = Vec::new();
        let ms = 1_000_000;
        for t in [1000, 1100, 1200, 1300] {
            gpu.device.read_util(t * ms, &mut out);
        }
        assert_eq!(out.len(), 1, "{why}");
        assert_eq!((out[0].start_ns, out[0].end_ns), (1200 * ms, 1300 * ms));
        let c = gpu.device.clock_power_over(1000 * ms, 1300 * ms).unwrap();
        assert!((c.power_w.unwrap() - 50.0).abs() < 1e-9, "{why}: {c:?}");
        assert_eq!(gpu.device.util_error(), None, "{why}");
    }
}

#[test]
fn a_run_of_all_zero_residency_has_no_gpu_util_and_says_so() {
    let mut gpu = scripted(vec![
        Ok(interval([0, 0, 1])),
        Ok(interval([0, 0, 0])),
        Ok(interval([0, 0, 0])),
    ]);
    let mut out = Vec::new();
    assert_eq!(gpu.device.util_error(), None);
    for t in [1000, 1100, 1200] {
        gpu.device.read_util(t * 1_000_000, &mut out);
    }
    assert!(out.is_empty());
    let why = gpu.device.util_error().unwrap();
    assert!(why.contains("GPUPH residency was zero"), "{why}");
}

/// One good 100 ms interval in a 10 s window is a tenth of a percent of the run, not 20 W.
#[test]
fn power_over_one_interval_of_a_long_window_has_its_coverage() {
    let mut gpu = scripted(vec![
        Ok(interval([0, 0, 1])),
        Ok(ioreport::Interval {
            gpu_mj: Some(2000.0),
            ..interval([50, 0, 50])
        }),
    ]);
    let mut out = Vec::new();
    let t0 = 1_000_000_000;
    gpu.device.read_util(t0, &mut out);
    gpu.device.read_util(t0 + 100_000_000, &mut out);
    let c = gpu
        .device
        .clock_power_over(t0, t0 + 10_000_000_000)
        .unwrap();
    assert!((c.power_w.unwrap() - 20.0).abs() < 1e-9);
    assert!((c.time_coverage - 0.01).abs() < 1e-9, "{c:?}");
}

/// Only an interval that gave GPU-Util moves the end of the data the run waits for.
#[test]
fn the_end_of_data_moves_only_on_a_usable_interval() {
    let ms = 1_000_000;
    let t = |n: u64| BASE + n * ms;
    let good = || Ok(interval([50, 0, 50]));
    let cases: [(&str, Result<ioreport::Interval, String>); 2] = [
        ("a failed read", Err("IOReport gave no sample".to_string())),
        ("zero residency", Ok(interval([0, 0, 0]))),
    ];
    for (why, after) in cases {
        let mut gpu = scripted(vec![Ok(interval([0, 0, 1])), good(), after]);
        let mut out = Vec::new();
        for n in [0, 100, 200] {
            gpu.device.read_util(t(n), &mut out);
        }
        assert!(gpu.device.util_reaches(t(100)), "{why}");
        assert!(!gpu.device.util_reaches(t(150)), "{why}");
    }
    let mut gpu = scripted(vec![Ok(interval([0, 0, 1]))]);
    gpu.device.read_util(t(0), &mut Vec::new());
    assert!(!gpu.device.util_reaches(t(0)));
}

/// Powered ticks at a frequency the table lacks leave the clock covering part of them.
#[test]
fn the_clock_names_the_share_of_powered_ticks_its_table_covers() {
    let n = names(Some("Apple M4 Max"), Some(40));
    let ivs = vec![Ok(interval([0, 0, 1])), Ok(interval([0, 100, 300]))];
    let mut gpu = gpu_from(n, None, None, vec![0, 400], Scripted(ivs.into_iter()));
    let mut out = Vec::new();
    let t0 = BASE;
    gpu.device.read_util(t0, &mut out);
    gpu.device.read_util(t0 + 100_000_000, &mut out);
    let c = gpu.device.clock_power_over(t0, t0 + 100_000_000).unwrap();
    assert_eq!(c.clock_mhz, Some(400.0));
    assert!((c.clock_coverage - 0.25).abs() < 1e-9, "{c:?}");
}

/// One good interval, then reads that fail for the rest of a 10 s run: the clock is of
/// a tenth of a second, and the device says so for the report to withhold it.
#[test]
fn a_clock_from_one_interval_of_a_long_run_has_its_time_coverage() {
    let lost = || Err("IOReport gave no sample".to_string());
    let ivs = vec![
        Ok(interval([0, 0, 1])),
        Ok(interval([0, 0, 100])),
        lost(),
        lost(),
    ];
    let mut gpu = scripted(ivs);
    let mut out = Vec::new();
    for n in 0..4 {
        gpu.device.read_util(BASE + n * 100_000_000, &mut out);
    }
    let c = gpu
        .device
        .clock_power_over(BASE, BASE + 10_000_000_000)
        .unwrap();
    assert_eq!(c.clock_mhz, Some(1200.0));
    assert!((c.time_coverage - 0.01).abs() < 1e-9, "{c:?}");
}

#[test]
fn the_clock_over_a_window_with_no_powered_ticks_is_fully_covered() {
    let mut gpu = scripted(vec![Ok(interval([0, 0, 1])), Ok(interval([100, 0, 0]))]);
    let mut out = Vec::new();
    gpu.device.read_util(BASE, &mut out);
    gpu.device.read_util(BASE + 100_000_000, &mut out);
    let c = gpu
        .device
        .clock_power_over(BASE, BASE + 100_000_000)
        .unwrap();
    assert_eq!((c.clock_mhz, c.clock_coverage), (None, 1.0));
}

#[test]
fn a_run_where_every_read_fails_names_the_ioreport_input() {
    let lost = || Err("IOReport's delta has no GPU Stats / GPUPH channel".to_string());
    let mut gpu = scripted(vec![Ok(interval([0, 0, 1])), lost(), lost()]);
    let mut out = Vec::new();
    for t in [1000, 1100, 1200] {
        gpu.device.read_util(t * 1_000_000, &mut out);
    }
    assert!(out.is_empty());
    let why = gpu.device.util_error().unwrap();
    assert!(why.contains("no GPU Stats / GPUPH channel"), "{why}");
}

fn with_dcs(bin: usize) -> ioreport::Interval {
    let mut dcs = vec![0; 32];
    dcs[bin] = 1;
    ioreport::Interval {
        dcs,
        ..interval([0, 0, 1])
    }
}

fn read_all(gpu: &mut collect::Gpu, ivs: usize) {
    let mut out = Vec::new();
    for t in 0..=ivs as u64 {
        gpu.device.read_util(at(1_000 * (t + 1)), &mut out);
    }
}

#[test]
fn memory_traffic_is_the_mean_over_the_window_with_the_published_peak() {
    let mut gpu = scripted(vec![Ok(with_dcs(0)), Ok(with_dcs(13)), Ok(with_dcs(15))]);
    read_all(&mut gpu, 2);
    let t = gpu
        .device
        .memory_traffic_over(at(1_000), at(3_000))
        .unwrap()
        .unwrap();
    assert_eq!(t.gbs, (432.0 + 496.0) / 2.0);
    assert_eq!((t.resolution_gbs, t.peak_gbs), (16.0, Some(546.0)));
}

#[test]
fn a_chip_with_no_published_peak_reports_traffic_without_one() {
    let n = names(Some("Apple M1 Ultra"), Some(64));
    let ivs = vec![Ok(with_dcs(1)), Ok(with_dcs(1))];
    let mut gpu = gpu_from(n, None, None, vec![0, 400], Scripted(ivs.into_iter()));
    read_all(&mut gpu, 1);
    let t = gpu
        .device
        .memory_traffic_over(at(1_000), at(2_000))
        .unwrap()
        .unwrap();
    assert_eq!((t.peak_gbs, t.share_of(t.gbs)), (None, None));
}

#[test]
fn the_m4_max_40_core_peak_is_546() {
    assert_eq!(
        units::published_peak_gbs(Some("Apple M4 Max"), Some(40)),
        Some(546.0)
    );
}

#[test]
fn an_unknown_chip_or_core_count_has_no_peak() {
    assert_eq!(
        units::published_peak_gbs(Some("Apple M1 Ultra"), Some(64)),
        None
    );
    assert_eq!(
        units::published_peak_gbs(Some("Apple M4 Max"), Some(32)),
        None
    );
    assert_eq!(units::published_peak_gbs(None, Some(40)), None);
}

#[test]
fn an_m4_max_with_32_cores_reports_traffic_without_a_peak() {
    let n = names(Some("Apple M4 Max"), Some(32));
    let ivs = vec![Ok(with_dcs(1)), Ok(with_dcs(1))];
    let mut gpu = gpu_from(n, None, None, vec![0, 400], Scripted(ivs.into_iter()));
    read_all(&mut gpu, 1);
    let t = gpu
        .device
        .memory_traffic_over(at(1_000), at(2_000))
        .unwrap()
        .unwrap();
    assert_eq!(t.share_of(t.gbs), None);
}

fn empty_dcs() -> ioreport::Interval {
    ioreport::Interval {
        dcs: vec![0; 32],
        ..interval([0, 0, 1])
    }
}

#[test]
fn a_dcs_channel_that_counted_nothing_is_said_so() {
    let mut gpu = scripted(vec![Ok(empty_dcs()), Ok(empty_dcs())]);
    read_all(&mut gpu, 1);
    let said = gpu
        .device
        .memory_traffic_over(at(1_000), at(2_000))
        .unwrap();
    assert_eq!(said, Err(NO_DCS_SAMPLES.to_string()));
}

#[test]
fn an_absent_dcs_channel_is_said_once_and_leaves_the_run_unchanged() {
    let mut gpu = scripted(vec![Ok(interval([0, 0, 1])), Ok(interval([50, 0, 50]))]);
    let mut out = Vec::new();
    gpu.device.read_util(at(1_000), &mut out);
    gpu.device.read_util(at(2_000), &mut out);
    assert_eq!(out.len(), 1);
    let said = gpu
        .device
        .memory_traffic_over(at(1_000), at(2_000))
        .unwrap();
    assert_eq!(said, Err(NO_DCS.to_string()));
    assert!(gpu.device.traffic_rows().is_empty());
}

#[test]
fn a_run_with_valid_and_empty_intervals_reports_none_under_90_percent() {
    let mut gpu = scripted(vec![
        Ok(empty_dcs()),
        Ok(with_dcs(1)),
        Ok(empty_dcs()),
        Ok(empty_dcs()),
    ]);
    read_all(&mut gpu, 3);
    let said = gpu
        .device
        .memory_traffic_over(at(1_000), at(4_000))
        .unwrap()
        .unwrap_err();
    assert_eq!(
        said,
        "no memory traffic: IOReport's DCS histogram covered 33.3% of the run, under the 90% needed"
    );
}

#[test]
fn a_run_with_valid_and_absent_intervals_reports_none_under_90_percent() {
    let mut gpu = scripted(vec![
        Ok(with_dcs(1)),
        Ok(with_dcs(1)),
        Ok(interval([0, 0, 1])),
        Ok(interval([0, 0, 1])),
    ]);
    read_all(&mut gpu, 3);
    let said = gpu
        .device
        .memory_traffic_over(at(1_000), at(4_000))
        .unwrap()
        .unwrap_err();
    assert!(said.contains("covered 33.3%"), "{said}");
}

#[test]
fn a_run_with_nearly_all_intervals_valid_reports_its_figure() {
    let mut ivs: Vec<_> = (0..10).map(|_| Ok(with_dcs(1))).collect();
    ivs.push(Ok(empty_dcs()));
    let mut gpu = scripted(ivs);
    read_all(&mut gpu, 10);
    let t = gpu
        .device
        .memory_traffic_over(at(1_000), at(11_000))
        .unwrap()
        .unwrap();
    assert_eq!(t.gbs, 48.0);
}
