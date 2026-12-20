use super::*;
use crate::calibrate::lookup::Found;
use crate::fixtures;
use crate::metrics::{self, UtilWindow};

fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("diescope-report-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// A report folder is made ready before the command runs: a missing one is created, an
/// empty one is taken as it is, and one that holds anything, or isn't a folder, is refused.
#[test]
fn the_folder_is_made_ready_before_the_run() {
    let dir = scratch("prepare");
    assert!(prepare_dir(&dir).unwrap(), "a missing folder is created");
    assert!(dir.is_dir());
    assert!(
        !prepare_dir(&dir).unwrap(),
        "an empty one is taken as it is"
    );
    std::fs::write(dir.join("old.txt"), "x").unwrap();
    let e = prepare_dir(&dir).unwrap_err().to_string();
    assert!(
        e.ends_with("exists and isn't empty. Use a new folder or an empty one."),
        "{e}"
    );
    let file = dir.join("old.txt");
    assert!(prepare_dir(&file).is_err(), "a file is not a folder");
    std::fs::remove_dir_all(&dir).unwrap();
}

struct Recorded {
    command: Vec<String>,
    layout: Layout,
    samples: Vec<Sample>,
    util: Vec<UtilSpan>,
    summary: metrics::Summary,
    gpu_util: UtilWindow,
    identity: Identity,
    start: u64,
    end: u64,
}

/// The recorded llama.cpp run, with what a run would have gathered around it.
fn recorded() -> Recorded {
    let layout = fixtures::layout();
    let samples = fixtures::samples(fixtures::LLAMA_SAMPLES);
    let util = fixtures::util(fixtures::LLAMA_UTIL);
    let (start, end) = fixtures::extent(&samples);
    Recorded {
        command: vec!["llama-bench".into(), "-n".into(), "128".into()],
        summary: metrics::summarize(&layout, &samples, start, end).unwrap(),
        gpu_util: metrics::gpu_util_over_samples(&layout, &util, &samples, start, end),
        layout,
        samples,
        util,
        identity: Identity {
            index: 0,
            name: "NVIDIA GeForce RTX 5070 Ti Laptop GPU".into(),
            pci_bus_id: "00000000:01:00.0".into(),
            driver: Some("610.57.04".into()),
            architecture: Some("Blackwell".into()),
            compute_capability: Some((12, 0)),
            memory_peak: Some(672e9),
        },
        start,
        end,
    }
}

fn measured(r: &Recorded) -> Measured<'_> {
    Measured {
        command: &r.command,
        gpu: &r.identity.name,
        chip: "GB205",
        layout: &r.layout,
        elapsed_ns: r.end - r.start,
        gpu_util: r.gpu_util,
        gpu_util_label: crate::run::render::GPU_UTIL,
        chip_reads: true,
        util_note: None,
        summary: Some(&r.summary),
        notes: &[],
        sampler_cpu_s: None,
    }
}

static CALIBRATION: Found = Found {
    note: String::new(),
    label: String::new(),
    record: None,
    method: None,
};

fn input<'a>(r: &'a Recorded, measured: &'a Measured<'a>) -> Input<'a> {
    Input {
        measured,
        exit: Exit::Code(0),
        stopped: None,
        identity: &r.identity,
        chip_source: "cupti-pm",
        interval_ms: 10,
        interval_ms_measured: None,
        gpu_util_source: "nvml-samples",
        t_start: r.start,
        t_end: r.end,
        samples: &r.samples,
        util: &r.util,
        util_label: &|source| match source {
            UtilSource::Samples => "nvml-samples",
            UtilSource::Polls => "nvml-polls",
        },
        calibration: &CALIBRATION,
    }
}

/// `dir` as `run --report` writes it for the recorded llama.cpp run.
pub(crate) fn write_llama(dir: &std::path::Path) {
    let r = recorded();
    std::fs::create_dir_all(dir).unwrap();
    write(dir, &input(&r, &measured(&r))).unwrap();
}

fn json_of(input: &Input) -> Value {
    serde_json::from_str(&report_json(input).unwrap()).unwrap()
}

/// The JSON holds what ran, on what, and the run's results, at full precision.
#[test]
fn report_json_holds_the_run_and_its_numbers() {
    let r = recorded();
    let notes = vec!["a note".to_string()];
    let m = Measured {
        notes: &notes,
        ..measured(&r)
    };
    let j = json_of(&input(&r, &m));
    assert_eq!(
        j["diescope"],
        json!({ "version": env!("CARGO_PKG_VERSION") })
    );
    assert_eq!(j["command"], json!(["llama-bench", "-n", "128"]));
    assert_eq!(j["schema"], 1);
    assert_eq!(j["method"], 1);
    assert_eq!(j["exit_code"], 0);
    assert_eq!(j["killed_by_signal"], Value::Null);
    assert_eq!(j["gpu"]["name"], "NVIDIA GeForce RTX 5070 Ti Laptop GPU");
    assert_eq!(j["gpu"]["compute_capability"], "12.0");
    assert_eq!(j["gpu"]["chip"], "GB205");
    assert_eq!(j["gpu"]["unit_table"], "Blackwell");
    assert_eq!(j["measurement"]["chip_source"], "cupti-pm");
    assert_eq!(j["measurement"]["interval_ms"], 10);
    assert_eq!(j["notes"], json!(["a note"]));

    let res = &j["results"];
    let near = |v: &Value, want: f64| (v.as_f64().unwrap() - want).abs() < 0.05;
    assert!(near(&res["gpu_util_pct"], 91.7), "{res}");
    assert!(near(&res["die_util_pct"], 52.1), "{res}");
    assert!(near(&res["gap_points"], 39.6), "{res}");
    assert_eq!(res["limiting_unit"], "Load/store");
    assert_eq!(res["limiting_class"], "compute");
    assert_eq!(res["die_util_algorithm"], "max-compute-memory");
    // Full precision, not the one decimal the terminal shows.
    assert_ne!(res["die_util_pct"].as_f64().unwrap(), 52.1);

    // Every unit, chip units then engines, keyed by catalog slug, with its recipe.
    let units = res["units"].as_array().unwrap();
    let keys: Vec<&str> = units.iter().map(|u| u["key"].as_str().unwrap()).collect();
    assert_eq!(
        keys,
        [
            "tensor",
            "fp32",
            "int_logic",
            "load_store",
            "l2",
            "dram",
            "video_encode",
            "video_decode"
        ]
    );
    assert_eq!(units[1]["class"], "compute");
    assert!(units[1]["meaning"]
        .as_str()
        .unwrap()
        .starts_with("The pipe that runs 32-bit"));
    assert_eq!(units[5]["class"], "memory");
    assert!(units[1]["recipe"]["metric"]
        .as_str()
        .unwrap()
        .contains("fma"));
    assert_eq!(units[6]["recipe"]["device"]["field"], "encoder_utilization");
    assert!(units[1]["note"]
        .as_str()
        .unwrap()
        .starts_with("FP32: the FMA pipe"));
    assert!(units[0]["note"].is_null());
    let diagnostics = res["diagnostics"].as_array().unwrap();
    assert_eq!(diagnostics[0]["key"], "sm_active");
    assert!(diagnostics[0]["definition"]
        .as_str()
        .unwrap()
        .contains("at least one warp"));
    // DRAM bytes as a rate.
    assert_eq!(res["rates"][0]["unit"], "dram");
    assert!(res["rates"][0]["per_s"].as_f64().unwrap() > 1e9);
}

/// A run killed by a signal records the signal, not an exit code; one stopped by a signal
/// records that too.
#[test]
fn how_the_command_ended_is_recorded() {
    let r = recorded();
    let m = measured(&r);
    let j = json_of(&Input {
        exit: Exit::Signal(15),
        stopped: Some(2),
        interval_ms_measured: Some(10.4),
        ..input(&r, &m)
    });
    assert_eq!(
        (
            &j["exit_code"],
            &j["killed_by_signal"],
            &j["stopped_by_signal"]
        ),
        (&Value::Null, &json!(15), &json!(2))
    );
    assert_eq!(j["measurement"]["interval_ms_measured"], 10.4);
}

/// A run without chip samples has the numbers it has and nulls for the rest.
#[test]
fn a_run_without_chip_samples_has_nulls() {
    let r = recorded();
    let m = Measured {
        elapsed_ns: 1_000_000_000,
        gpu_util: UtilWindow {
            mean: Some(12.0),
            coverage: 1.0,
        },
        summary: None,
        ..measured(&r)
    };
    let j = json_of(&Input {
        exit: Exit::Code(1),
        samples: &[],
        ..input(&r, &m)
    });
    assert_eq!(j["exit_code"], 1);
    assert_eq!(j["results"]["gpu_util_pct"], 12.0);
    for key in [
        "die_util_pct",
        "gap_points",
        "limiting_unit",
        "units",
        "rates",
    ] {
        assert!(j["results"][key].is_null(), "{key}");
    }
}

/// samples.csv has the times in seconds from the run's start, DIE-Util per sample, then a
/// column per unit and diagnostic, and the DRAM bytes as a rate.
#[test]
fn samples_csv_has_a_row_per_usable_sample() {
    let r = recorded();
    let m = measured(&r);
    let csv = samples_csv(&input(&r, &m));
    let mut lines = csv.lines();
    assert_eq!(
        lines.next().unwrap(),
        "t_start_s,t_end_s,die_util_pct,tensor_pct,fp32_pct,int_logic_pct,load_store_pct,l2_pct,\
         dram_pct,video_encode_pct,video_decode_pct,sm_active_pct,occupancy_pct,fma_heavy_pct,\
         fma_lite_pct,dram_throughput_pct,dram_bytes_per_s"
    );
    let rows: Vec<&str> = lines.collect();
    assert_eq!(rows.len(), r.samples.len());
    let first: Vec<&str> = rows[0].split(',').collect();
    assert_eq!(first[0], "0", "times count from the run's start");
    assert_eq!(first.len(), 17);
    // The last row ends at the run's end.
    let last: Vec<&str> = rows.last().unwrap().split(',').collect();
    let end_s: f64 = last[1].parse().unwrap();
    assert!((end_s - (r.end - r.start) as f64 / 1e9).abs() < 1e-6);
}

/// Weighted by their overlap with samples.csv's times, gpu_util.csv's spans give
/// report.json's GPU-Util.
#[test]
fn gpu_util_csv_holds_the_spans_behind_the_runs_gpu_util() {
    let r = recorded();
    let m = measured(&r);
    let input = input(&r, &m);
    let ns = |s: &str| (s.parse::<f64>().unwrap() * 1e9).round() as u64;
    let csv = gpu_util_csv(&input);
    let mut lines = csv.lines();
    assert_eq!(
        lines.next().unwrap(),
        "t_start_s,t_end_s,gpu_util_pct,source"
    );
    let spans: Vec<(u64, u64, f64)> = lines
        .map(|line| {
            let f: Vec<&str> = line.split(',').collect();
            assert_eq!(f[3], "nvml-samples");
            (ns(f[0]), ns(f[1]), f[2].parse().unwrap())
        })
        .collect();
    let chip = samples_csv(&input);
    let (mut sum, mut covered) = (0.0, 0u64);
    for line in chip.lines().skip(1) {
        let mut f = line.split(',');
        let (a, b) = (ns(f.next().unwrap()), ns(f.next().unwrap()));
        for &(lo, hi, value) in &spans {
            let (x, y) = (lo.max(a), hi.min(b));
            if y > x {
                sum += value * (y - x) as f64;
                covered += y - x;
            }
        }
    }
    let want = json_of(&input)["results"]["gpu_util_pct"].as_f64().unwrap();
    let got = sum / covered as f64;
    assert!(
        (got - want).abs() < 1e-6,
        "{got} from the CSVs, {want} in the JSON"
    );
}

/// Each usable span is written cut to the run, with its own source. Open, unreadable and
/// outside spans aren't written.
#[test]
fn gpu_util_csv_writes_each_usable_span_cut_to_the_run() {
    let r = recorded();
    let m = measured(&r);
    let (t0, s) = (r.start, 1_000_000_000);
    let span = |start_ns, end_ns, value, source| UtilSpan {
        start_ns,
        end_ns,
        value,
        source,
    };
    let util = [
        span(t0 - 2 * s, t0 - s, 70.0, UtilSource::Samples),
        span(t0 - s / 2, t0 + s, 10.0, UtilSource::Samples),
        span(t0 + s, t0 + 2 * s, 20.0, UtilSource::Polls),
        span(t0 + 2 * s, t0 + 3 * s, f64::NAN, UtilSource::Samples),
        span(t0 + 2 * s, u64::MAX, 30.0, UtilSource::Samples),
        span(t0 + 3 * s, t0 + 5 * s, 40.0, UtilSource::Polls),
        span(t0 + 5 * s, t0 + 6 * s, 50.0, UtilSource::Samples),
    ];
    let csv = gpu_util_csv(&Input {
        t_end: t0 + 4 * s,
        util: &util,
        ..input(&r, &m)
    });
    assert_eq!(
        csv,
        "t_start_s,t_end_s,gpu_util_pct,source\n0,1,10,nvml-samples\n1,2,20,nvml-polls\n\
         3,4,40,nvml-polls\n"
    );
}

/// The clocked form adds the clock and the ticks to each span's row, and leaves them blank
/// for a span no interval was read for.
#[test]
fn the_clocked_gpu_util_csv_adds_each_intervals_clock_and_ticks() {
    let r = recorded();
    let m = measured(&r);
    let (t0, s) = (r.start, 1_000_000_000);
    let util = |a, b| UtilSpan {
        start_ns: t0 + a * s,
        end_ns: t0 + b * s,
        value: 50.0,
        source: UtilSource::Samples,
    };
    let spans = [crate::collect::Span {
        start_ns: t0,
        end_ns: t0 + s,
        mhz_ticks: 400.0 * 600.0,
        covered: 600,
        powered: 1_000,
    }];
    let csv = gpu_util_clocked_csv(
        &Input {
            util: &[util(0, 1), util(1, 2)],
            ..input(&r, &m)
        },
        &spans,
    );
    assert_eq!(
        csv,
        "t_start_s,t_end_s,gpu_util_pct,source,gpu_clock_mhz,gpu_powered_ticks,\
         gpu_all_powered_ticks\n0,1,50,nvml-samples,400,600,1000\n1,2,50,nvml-samples,,,\n"
    );
}

/// A write that fails leaves no report.json, so a folder that holds one holds the rest.
#[test]
fn a_failed_write_leaves_no_report_json() {
    let r = recorded();
    let m = measured(&r);
    let dir = scratch("failed-write");
    std::fs::create_dir_all(dir.join("gpu_util.csv")).unwrap();
    assert!(write(&dir, &input(&r, &m)).is_err());
    assert!(!dir.join("report.json").exists());
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A reading CUPTI couldn't give is blank in the CSV, and a NaN never reaches the JSON.
#[test]
fn unreadable_values_are_blank_not_nan() {
    assert_eq!(csv_num(f64::NAN), "");
    assert_eq!(csv_num(f64::INFINITY), "");
    assert_eq!(csv_num(1.5), "1.5");
    assert_eq!(json!(f64::NAN), Value::Null);
}

/// A scaled counter names the counter and the factor, so a reader can redo the sum: L1 on
/// Turing is the data pipe's wavefronts times 2.
#[test]
fn a_scaled_recipe_names_its_counter_and_factor() {
    let r = Recipe::Scaled {
        metric: "wavefronts",
        factor: 2.0,
    };
    assert_eq!(
        recipe_json(&r),
        json!({ "metric": "wavefronts", "times": 2.0 })
    );
}

/// A source can sum two counters, and the report names both.
#[test]
fn a_sum_of_recipe_names_both_counters() {
    let r = Recipe::SumOf("fp32", "fp16");
    assert_eq!(recipe_json(&r), json!({ "sum_of": ["fp32", "fp16"] }));
}

/// A bandwidth recipe names its counter, its peak and the GiB to GB factor, and its second
/// counter only where it has one.
#[test]
fn a_gib_per_sec_recipe_names_its_counter_peak_and_factor() {
    let one = Recipe::GibPerSecOverPeak {
        counter: "read",
        plus: None,
        peak_gbs: 400.0,
    };
    assert_eq!(
        recipe_json(&one),
        json!({ "gib_per_sec_over_peak": {
            "counter": "read", "peak_gbs": 400.0, "gb_per_gib": 1.073_741_824
        } })
    );
    let two = Recipe::GibPerSecOverPeak {
        counter: "read",
        plus: Some("write"),
        peak_gbs: 800.0,
    };
    assert_eq!(
        recipe_json(&two)["gib_per_sec_over_peak"]["plus"],
        json!("write")
    );
}

/// A unit a source gives no recipe for writes `null`, a source's own `meaning` replaces the
/// catalog's for that unit, and a unit with none keeps the catalog's text.
#[test]
fn a_unit_can_have_no_recipe_and_its_own_meaning() {
    let mut r = recorded();
    let catalog = json_of(&input(&r, &measured(&r)))["results"]["units"][0]["meaning"].clone();
    r.layout.unit_info[0].recipe = None;
    r.layout.unit_info[0].meaning = Some("The matrix engine.");
    r.layout.unit_info[1].recipe = Some(Recipe::SumOf("a", "b"));
    let j = json_of(&input(&r, &measured(&r)));
    let units = &j["results"]["units"];
    assert!(units[0]["recipe"].is_null());
    assert_eq!(units[0]["meaning"], "The matrix engine.");
    assert_eq!(units[1]["recipe"], json!({ "sum_of": ["a", "b"] }));
    assert!(units[1]["meaning"]
        .as_str()
        .unwrap()
        .starts_with("The pipe"));
    assert!(catalog.as_str().unwrap().contains("Tensor"));
}

/// The calibration block carries the lookup's label, record and method.
#[test]
fn the_calibration_block_is_what_the_lookup_found() {
    let r = recorded();
    let found = Found {
        note: "Calibration: partial".into(),
        label: "partial".into(),
        record: Some("a.json".into()),
        method: Some(1),
    };
    let m = measured(&r);
    let j = json_of(&Input {
        calibration: &found,
        ..input(&r, &m)
    });
    assert_eq!(
        j["calibration"],
        json!({ "label": "partial", "record": "a.json", "method": 1 })
    );
}

/// A chip with no peaks row has no memory unit, so the report's memory share is null.
#[test]
fn a_chip_with_no_peaks_row_has_a_null_memory_util_in_the_report() {
    let names = vec!["F32 Utilization".to_string()];
    let id = (Some("G16X"), Some("Apple M9 Max"), Some(40));
    let table = crate::collect::peaks::pick(None, None).unwrap();
    let (layout, _) = crate::collect::apple::units::layout_in(&table, None, &names, id).unwrap();
    let samples: Vec<_> = (0..10)
        .map(|i| crate::collect::Sample {
            start_ns: i * 100_000_000,
            end_ns: (i + 1) * 100_000_000,
            values: vec![50.0; layout.len()],
        })
        .collect();
    let summary = metrics::summarize(&layout, &samples, 0, 1_000_000_000).unwrap();
    let r = Recorded {
        layout,
        samples,
        summary,
        ..recorded()
    };
    let j = json_of(&input(&r, &measured(&r)));
    assert_eq!(j["results"]["memory_util_pct"], Value::Null);
    assert!(j["results"]["units"]
        .as_array()
        .unwrap()
        .iter()
        .all(|u| u["class"] != "memory"));
}
