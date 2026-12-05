use super::*;
use crate::collect::UtilSource;
use crate::fixtures;

/// What a recorded run prints, as `report` builds it over the recording's own window.
fn printed(samples_csv: &str, util_csv: &str, notes: &[String]) -> String {
    let layout = fixtures::layout();
    let samples = fixtures::samples(samples_csv);
    let util = fixtures::util(util_csv);
    let (start, end) = fixtures::extent(&samples);
    let summary = metrics::summarize(&layout, &samples, start, end);
    let gpu_util = metrics::gpu_util_over_samples(&layout, &util, &samples, start, end);
    let command = vec!["llama-bench".to_string(), "-n".into(), "128".into()];
    report(&Measured {
        command: &command,
        gpu: "NVIDIA GeForce RTX 5070 Ti Laptop GPU",
        chip: "GB205",
        layout: &layout,
        elapsed_ns: end - start,
        gpu_util,
        gpu_util_label: GPU_UTIL,
        chip_reads: true,
        libraries: &[],
        util_note: None,
        summary: summary.as_ref(),
        notes,
        sampler_cpu_s: Some(1.5),
    })
}

/// The headline a recorded llama.cpp run printed: nvidia-smi's number against the chip's.
#[test]
fn the_recorded_llama_run_shows_the_gap() {
    let text = printed(fixtures::LLAMA_SAMPLES, fixtures::LLAMA_UTIL, &[]);
    for row in [
        "  GPU-Util (nvidia-smi)        91.7%\n",
        "  DIE-Util (diescope)          52.1%    limiting unit: Load/store (compute-limited)\n",
        "  Utilization gap              39.6 percentage points\n",
    ] {
        assert!(text.contains(row), "{row:?} not in\n{text}");
    }
    assert!(
        text.contains("diescope: 'llama-bench -n 128' ran "),
        "{text}"
    );
    assert!(text.contains(" on NVIDIA GeForce RTX 5070 Ti Laptop GPU (GB205)\n"));
    assert!(text.contains("Unit throughput, % of peak (time-weighted)"));
    assert!(text.contains("  Diagnostics\n"));
    assert!(text.contains("  Sampler CPU: 1.50 s\n"));
}

/// A video encode: the encoder is saturated and the compute and memory system isn't, so
/// the encoder has its own line and the headline says DIE-Util is small.
#[test]
fn a_saturated_video_engine_has_its_own_line() {
    let text = printed(fixtures::NVENC_SAMPLES, fixtures::NVENC_UTIL, &[]);
    assert!(
        text.contains("  GPU-Util (nvidia-smi)         8.4%\n"),
        "{text}"
    );
    assert!(
        text.contains("  DIE-Util (diescope)           4.2%"),
        "{text}"
    );
    assert!(
        text.contains("  Engines                      93.7%    Video encode\n"),
        "{text}"
    );
}

#[test]
fn display_marks_traces_and_rounds() {
    assert_eq!(display(0.0), "0.0");
    assert_eq!(display(0.04), "<0.1");
    assert_eq!(display(0.05), "0.1");
    assert_eq!(display(99.96), "100.0");
    assert_eq!(display(-91.04), "-91.0");
    assert_eq!(display(-0.04), "0.0");
    assert_eq!(display(f64::NAN), "NaN");
}

/// With no chip samples the run says so on the DIE-Util row and keeps GPU-Util.
#[test]
fn no_samples_is_na_with_a_reason() {
    let layout = fixtures::layout();
    let command = vec!["true".to_string()];
    let text = report(&Measured {
        command: &command,
        gpu: "GPU",
        chip: "GB205",
        layout: &layout,
        elapsed_ns: 2_000_000_000,
        gpu_util: UtilWindow {
            mean: Some(10.0),
            coverage: 1.0,
        },
        gpu_util_label: GPU_UTIL,
        chip_reads: true,
        libraries: &[],
        util_note: None,
        summary: None,
        notes: &["chip counters stopped: the sampler was killed by signal 8 (SIGFPE)".into()],
        sampler_cpu_s: None,
    });
    assert!(
        text.contains("  GPU-Util (nvidia-smi)        10.0%\n"),
        "{text}"
    );
    assert!(
        text.contains("  DIE-Util (diescope)           n/a    no chip samples in the run\n"),
        "{text}"
    );
    assert!(text
        .contains("  Note: chip counters stopped: the sampler was killed by signal 8 (SIGFPE).\n"));
}

/// Below the coverage gate a result says so up front, before any number.
#[test]
fn a_partial_run_says_partial_first() {
    let layout = fixtures::layout();
    let samples = fixtures::samples(fixtures::LLAMA_SAMPLES);
    let util = fixtures::util(fixtures::LLAMA_UTIL);
    let (start, end) = fixtures::extent(&samples);
    // Twice the run: the samples cover half of it.
    let elapsed = 2 * (end - start);
    let summary = metrics::summarize(&layout, &samples, start, end);
    let gpu_util = metrics::gpu_util_over_samples(&layout, &util, &samples, start, end);
    let command = vec!["x".to_string()];
    let text = report(&Measured {
        command: &command,
        gpu: "GPU",
        chip: "GB205",
        layout: &layout,
        elapsed_ns: elapsed,
        gpu_util,
        gpu_util_label: GPU_UTIL,
        chip_reads: true,
        libraries: &[],
        util_note: None,
        summary: summary.as_ref(),
        notes: &[],
        sampler_cpu_s: None,
    });
    let first = text.lines().nth(1).unwrap();
    assert!(
        first.contains("(GB205), partial (counters covered 49."),
        "{first}"
    );
}

/// A gap needs GPU-Util over most of the chip-sampled time; below the gate the row is n/a
/// and says how much it covers.
#[test]
fn low_gpu_util_coverage_gives_na_gap_with_reason() {
    let layout = fixtures::layout();
    let samples = fixtures::samples(fixtures::LLAMA_SAMPLES);
    let (start, end) = fixtures::extent(&samples);
    let summary = metrics::summarize(&layout, &samples, start, end);
    let command = vec!["x".to_string()];
    let text = report(&Measured {
        command: &command,
        gpu: "GPU",
        chip: "GB205",
        layout: &layout,
        elapsed_ns: end - start,
        gpu_util: UtilWindow {
            mean: Some(80.0),
            coverage: 0.5,
        },
        gpu_util_label: GPU_UTIL,
        chip_reads: true,
        libraries: &[],
        util_note: None,
        summary: summary.as_ref(),
        notes: &[],
        sampler_cpu_s: None,
    });
    let gap = text
        .lines()
        .find(|l| l.contains("Utilization gap"))
        .unwrap();
    assert!(
        gap.ends_with("n/a    GPU-Util covers 50.0% of the sampled time; 90% needed"),
        "{gap}"
    );
}

/// A unit unreadable for part of the run says how much of it was.
#[test]
fn a_partly_available_unit_says_so() {
    let layout = fixtures::layout();
    let mut samples = fixtures::samples(fixtures::LLAMA_SAMPLES);
    let (start, end) = fixtures::extent(&samples);
    // The decoder reads NaN in every other sample.
    let decode = layout.chip_units.len() + 1;
    for s in samples.iter_mut().step_by(2) {
        s.values[decode] = f64::NAN;
    }
    let summary = metrics::summarize(&layout, &samples, start, end);
    let command = vec!["x".to_string()];
    let text = report(&Measured {
        command: &command,
        gpu: "GPU",
        chip: "GB205",
        layout: &layout,
        elapsed_ns: end - start,
        gpu_util: UtilWindow {
            mean: Some(80.0),
            coverage: 1.0,
        },
        gpu_util_label: GPU_UTIL,
        chip_reads: true,
        libraries: &[],
        util_note: None,
        summary: summary.as_ref(),
        notes: &[],
        sampler_cpu_s: None,
    });
    assert!(text.contains("Video decode"), "{text}");
    let line = text.lines().find(|l| l.contains("Video decode")).unwrap();
    assert!(line.contains("available 4"), "{line}");
}

fn span(start_s: f64, end_s: f64, source: UtilSource) -> UtilSpan {
    UtilSpan {
        start_ns: (start_s * 1e9) as u64,
        end_ns: (end_s * 1e9) as u64,
        value: 50.0,
        source,
    }
}

/// GPU-Util that fell back to polling says from when and why; a run that stayed on
/// samples says nothing; samples that stalled before the end say so when coverage shows it.
#[test]
fn polled_gpu_util_says_so() {
    let run = (0, 10_000_000_000);
    let note = |fallback, util: &[UtilSpan], coverage| {
        util_note(fallback, util, run.0, run.1, "nvml-samples", coverage)
    };
    // Never polled and no fallback: nothing to say.
    assert_eq!(
        note(None, &[span(0.0, 10.0, UtilSource::Samples)], 1.0),
        None
    );
    // Polled throughout.
    assert_eq!(
        note(
            Some("the driver lacks nvmlDeviceGetSamples"),
            &[span(0.0, 10.0, UtilSource::Polls)],
            1.0
        )
        .as_deref(),
        Some("polled; the driver lacks nvmlDeviceGetSamples")
    );
    // Samples, then polls from 4 s.
    let mixed = [
        span(0.0, 4.0, UtilSource::Samples),
        span(4.0, 10.0, UtilSource::Polls),
    ];
    assert_eq!(
        note(Some("nvmlDeviceGetSamples kept failing"), &mixed, 1.0).as_deref(),
        Some("nvml-samples, then polled from 4.0 s: nvmlDeviceGetSamples kept failing")
    );
    // Samples stalled and the switch came after the end: coverage tells.
    let stalled = [span(0.0, 6.0, UtilSource::Samples)];
    let reason = crate::collect::nvidia::STALL_REASON;
    assert_eq!(
        note(Some(reason), &stalled, 0.6).as_deref(),
        Some(format!("samples stalled before the end: {reason}").as_str())
    );
    assert_eq!(note(Some(reason), &stalled, 0.95), None);
}

/// GPU-Util is named for the tool whose number it is; any other source keeps nvidia-smi's.
#[test]
fn gpu_util_is_named_for_its_source() {
    assert_eq!(gpu_util_label("amdsmi-polls"), GPU_UTIL_AMD);
    assert_eq!(gpu_util_label("ioreport-gpuph"), GPU_UTIL_IOREPORT);
    assert_eq!(gpu_util_label("nvml-samples"), GPU_UTIL);
    assert_eq!(gpu_util_label(""), GPU_UTIL);
}

/// Traffic reads as a figure with its resolution and share, as "under" below its
/// resolution, or as the reason there is none.
#[test]
fn memory_traffic_reads_as_a_figure_a_bound_or_a_reason() {
    let t = |gbs| {
        traffic_note(&Ok(MemoryTraffic {
            gbs,
            resolution_gbs: 16.0,
            peak_gbs: Some(400.0),
        }))
    };
    assert_eq!(
        t(100.0),
        "memory traffic, whole run (IOReport DCS): 100 GB/s (±16 GB/s), 25% of the published \
         400 GB/s; a diagnostic, not part of DIE-Util"
    );
    assert!(t(10.0).contains("under 32 GB/s, under 8% of the published 400 GB/s"));
    assert_eq!(traffic_note(&Err("no traffic".into())), "no traffic");
}

/// A source that names its libraries has them on a line before the numbers; one that
/// names none prints what it did before.
#[test]
fn libraries_head_the_summary_only_when_named() {
    let layout = Layout::empty();
    let measured = |libraries| Measured {
        command: &[],
        gpu: "g",
        chip: "c",
        layout: &layout,
        elapsed_ns: 1_000_000_000,
        gpu_util: UtilWindow {
            mean: Some(1.0),
            coverage: 1.0,
        },
        gpu_util_label: GPU_UTIL,
        chip_reads: true,
        util_note: None,
        summary: None,
        notes: &[],
        sampler_cpu_s: None,
        libraries,
    };
    let libs = [
        ("amd_smi", "26.2.2".to_string()),
        ("hsa", "1.0".to_string()),
    ];
    assert!(report(&measured(&libs)).contains("\n  Read through: amd_smi 26.2.2, hsa 1.0\n\n"));
    assert!(!report(&measured(&[])).contains("Read through"));
}
