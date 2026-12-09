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
            chip: None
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

/// Time in units of 100 µs counted from 1000, as run ns: `at(1_000)` is `BASE`.
fn at(units: u64) -> u64 {
    BASE + (units - 1_000) * 100_000
}

fn interval(residency: [u64; 3]) -> ioreport::Interval {
    ioreport::Interval {
        dt_ns: 100_000_000,
        residency: residency.to_vec(),
        ..Default::default()
    }
}

fn scripted(ivs: Vec<Result<ioreport::Interval, String>>) -> collect::Gpu {
    let n = names(Some("Apple M4 Max"), Some(40));
    gpu_from(
        n,
        Some("macOS 27.0.1".into()),
        Some("G16X".into()),
        vec![0, 389, 1296],
        Scripted(ivs.into_iter()),
    )
}

/// Reads one baseline and then each of `ivs`, 100 ms apart from `BASE`.
fn spans_of(ivs: Vec<[u64; 3]>) -> Vec<UtilSpan> {
    let mut all = vec![Ok(interval([0, 0, 1]))];
    all.extend(ivs.iter().map(|r| Ok(interval(*r))));
    let mut gpu = scripted(all);
    let mut out = Vec::new();
    for n in 0..=ivs.len() as u64 {
        gpu.device.read_util(BASE + n * 100_000_000, &mut out);
    }
    out
}

/// Each interval read leaves a span clocked by the chip's frequency table.
#[test]
fn each_interval_read_leaves_a_clocked_span() {
    let mut gpu = scripted(vec![Ok(interval([0, 0, 1])), Ok(interval([0, 100, 100]))]);
    let mut out = Vec::new();
    for n in 0..2u64 {
        gpu.device.read_util(BASE + n * 100_000_000, &mut out);
    }
    let [s] = gpu.device.spans() else {
        panic!("{:?}", gpu.device.spans())
    };
    assert_eq!((s.covered, s.powered), (200, 200));
    assert_eq!(s.mhz_ticks, 389.0 * 100.0 + 1296.0 * 100.0);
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
fn the_mac_names_gpu_util_for_ioreport() {
    assert_eq!(
        scripted(Vec::new()).device.gpu_util_label(),
        "GPU-Util (IOReport)"
    );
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

/// A read whose GPUPH residency is 70 ticks off and 30 in powered states reads 30%, and
/// the share is over all the interval's ticks, whichever powered state they were in.
#[test]
fn residency_in_powered_states_over_all_residency_is_gpu_util() {
    let spans = spans_of(vec![[70, 0, 30], [50, 25, 25], [0, 0, 100], [100, 0, 0]]);
    let values: Vec<f64> = spans.iter().map(|s| s.value).collect();
    assert_eq!(values, [30.0, 50.0, 100.0, 0.0]);
}

/// A slow read ends its span at the closing sample, 30 ms after the call, and starts it
/// where the samples' own 120 ms began: from 110 ms to 230 ms, not from the 100 ms call.
#[test]
fn a_slow_read_moves_the_span_to_its_samples() {
    let ms = 1_000_000;
    let first = ioreport::Interval {
        taken_after_ns: 10 * ms,
        ..interval([0, 0, 1])
    };
    let second = ioreport::Interval {
        dt_ns: 120 * ms,
        taken_after_ns: 30 * ms,
        ..interval([50, 0, 50])
    };
    let mut gpu = scripted(vec![Ok(first), Ok(second)]);
    let mut out = Vec::new();
    gpu.device.read_util(BASE + 100 * ms, &mut out);
    gpu.device.read_util(BASE + 200 * ms, &mut out);
    assert_eq!(
        (out[0].start_ns, out[0].end_ns),
        (BASE + 110 * ms, BASE + 230 * ms)
    );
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
        let ivs = vec![
            Ok(interval([0, 0, 1])),
            Err(why.to_string()),
            Ok(interval([0, 0, 200])),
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
        assert_eq!(gpu.device.util_error(), None, "{why}");
    }
}

/// Reads that fail after a usable interval do not fail the run: the reading stands, and
/// the device says how many reads were lost and why. With no usable interval the run
/// fails, and there is no dropout note.
#[test]
fn a_dropout_after_a_reading_is_a_note_and_not_an_error() {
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
    assert_eq!(out.len(), 1);
    assert_eq!(gpu.device.util_error(), None);
    assert_eq!(
        gpu.device.util_notes(),
        ["2 IOReport reads failed during the run; the last: IOReport gave no sample"]
    );
    let mut none = scripted(vec![Ok(interval([0, 0, 1])), lost()]);
    none.device.read_util(BASE, &mut out);
    none.device.read_util(BASE + 100_000_000, &mut out);
    assert!(none.device.util_error().is_some());
    assert!(none.device.util_notes().is_empty());
}
