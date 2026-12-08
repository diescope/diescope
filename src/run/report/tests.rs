use super::*;
use crate::calibrate::lookup::Found;
use crate::fixtures;
use crate::metrics::{self, UtilWindow};
use crate::run::render;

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
        gpu_util_label: render::GPU_UTIL,
        chip_reads: true,
        util_note: None,
        summary: Some(&r.summary),
        notes: &[],
        sampler_cpu_s: None,
        libraries: &[],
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
        discarded: &[],
        util: &r.util,
        util_label: &|source| match source {
            UtilSource::Samples => "nvml-samples",
            UtilSource::Polls => "nvml-polls",
        },
        calibration: &CALIBRATION,
        clock_power: None,
        memory_traffic: None,
        traffic_rows: &[],
        spans: &[],
        counter_rows: &[],
        diagnostics: &[],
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
    assert_eq!(j["schema"], 2);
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

#[path = "../../../tests/common/mod.rs"]
mod common;

/// The recorded llama.cpp run's report folder: the files written and each one's digest,
/// with the crate version masked, as they were before the Mac and AMD hooks existed.
#[test]
fn an_nvidia_report_folder_is_byte_identical_to_before_the_hooks() {
    let dir = scratch("unchanged");
    write_llama(&dir);
    let mut names: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    let got: Vec<(String, u64)> = names
        .into_iter()
        .map(|n| {
            let text = std::fs::read_to_string(dir.join(&n)).unwrap();
            let text = text.replace(crate::VERSION, "V");
            (n, common::fnv(text.as_bytes()))
        })
        .collect();
    let want: Vec<(String, u64)> = vec![
        ("chart.csv".to_string(), 9589931446073267895),
        ("gpu_util.csv".to_string(), 7127613800689474930),
        ("report.json".to_string(), 72871312123507397),
        ("samples.csv".to_string(), 9176903832691996691),
    ];
    assert_eq!(got, want);
}

fn mac_span(start_ns: u64, end_ns: u64, gpu_mj: Option<f64>) -> collect::Span {
    collect::Span {
        start_ns,
        end_ns,
        mhz_ticks: 1000.0 * 50.0,
        covered: 50,
        powered: 50,
        gpu_mj,
        energy_mj: None,
    }
}

/// Clock, power, traffic, libraries and the start time appear only where a source gave them.
#[test]
fn a_source_with_clock_power_and_traffic_adds_optional_fields() {
    let r = recorded();
    let m = measured(&r);
    let plain = json_of(&input(&r, &m));
    for key in ["gpu_clock_mhz", "gpu_power_w", "memory_traffic_gbs"] {
        assert!(plain["results"].get(key).is_none(), "{key}");
    }
    assert!(plain.get("t_start_unix_ns").is_none());
    assert!(plain["measurement"].get("libraries").is_none());

    let libs = [("amd_smi", "26.2.2".to_string())];
    let with_libs = Measured {
        libraries: &libs,
        ..measured(&r)
    };
    let j = json_of(&Input {
        clock_power: Some(collect::ClockPower {
            clock_mhz: Some(1000.0),
            power_w: Some(12.5),
            time_coverage: 1.0,
            clock_coverage: 1.0,
        }),
        memory_traffic: Some(collect::MemoryTraffic {
            gbs: 100.0,
            resolution_gbs: 16.0,
            peak_gbs: Some(400.0),
        }),
        ..input(&r, &with_libs)
    });
    assert_eq!(j["results"]["gpu_clock_mhz"], 1000.0);
    assert_eq!(j["results"]["gpu_power_w"], 12.5);
    assert_eq!(j["results"]["memory_traffic_gbs"], 100.0);
    assert_eq!(j["results"]["memory_traffic_share_pct"], 25.0);
    assert_eq!(j["t_start_unix_ns"], r.start);
    assert_eq!(j["measurement"]["libraries"]["amd_smi"], "26.2.2");
}

/// A source that reads no counters lists its units as not measured, with a note on a Mac.
#[test]
fn a_source_without_counters_lists_its_units_unmeasured() {
    let r = recorded();
    let m = Measured {
        summary: None,
        chip_reads: false,
        ..measured(&r)
    };
    let j = json_of(&Input {
        gpu_util_source: "ioreport-gpuph",
        ..input(&r, &m)
    });
    let units = j["results"]["units"].as_array().unwrap();
    assert!(!units.is_empty());
    assert!(units
        .iter()
        .all(|u| u["pct"].is_null() && u["available"].is_null()));
    assert!(j["notes"]
        .as_array()
        .unwrap()
        .contains(&json!("chip counters: none")));
    assert_eq!(j["measurement"]["gpu_util_source"], "ioreport-gpuph");
}

/// Power read over a tenth of the run is no run power: the report names the coverage
/// and holds the watts back.
#[test]
fn power_under_the_coverage_minimum_is_withheld() {
    let r = recorded();
    let m = measured(&r);
    let power = |coverage| {
        let c = collect::ClockPower {
            clock_mhz: Some(1000.0),
            power_w: Some(20.0),
            time_coverage: coverage,
            clock_coverage: 1.0,
        };
        json_of(&Input {
            clock_power: Some(c),
            ..input(&r, &m)
        })
    };
    let low = power(0.01);
    assert!(low["results"]["gpu_power_w"].is_null());
    assert_eq!(low["results"]["gpu_power_coverage"], 0.01);
    let full = power(0.95);
    assert_eq!(full["results"]["gpu_power_w"], 20.0);
    assert_eq!(full["results"]["gpu_power_coverage"], 0.95);
}

/// A clock whose table covers few of the powered ticks is no run clock: the report names
/// the coverage and holds the MHz back.
#[test]
fn a_clock_under_the_coverage_minimum_is_withheld() {
    let r = recorded();
    let m = measured(&r);
    let clock = |coverage| {
        let c = collect::ClockPower {
            clock_mhz: Some(1000.0),
            power_w: Some(20.0),
            time_coverage: 1.0,
            clock_coverage: coverage,
        };
        json_of(&Input {
            clock_power: Some(c),
            ..input(&r, &m)
        })
    };
    let low = clock(0.5);
    assert!(low["results"]["gpu_clock_mhz"].is_null());
    assert_eq!(low["results"]["gpu_clock_coverage"], 0.5);
    let full = clock(1.0);
    assert_eq!(full["results"]["gpu_clock_mhz"], 1000.0);
}

/// Powered intervals received over a tenth of the run are no run clock either.
#[test]
fn a_clock_over_too_little_of_the_run_is_withheld() {
    let r = recorded();
    let m = measured(&r);
    let c = collect::ClockPower {
        clock_mhz: Some(1000.0),
        power_w: None,
        time_coverage: 0.1,
        clock_coverage: 1.0,
    };
    let j = json_of(&Input {
        clock_power: Some(c),
        ..input(&r, &m)
    });
    assert!(j["results"]["gpu_clock_mhz"].is_null());
    assert!(j["results"].get("gpu_clock_time_coverage").is_none());
}

/// A zero GPU energy over a powered run reports no power, and says why.
#[test]
fn zero_energy_over_a_powered_run_reports_no_power() {
    let r = recorded();
    let m = measured(&r);
    let spans = [mac_span(r.start, r.end, Some(0.0))];
    let j = json_of(&Input {
        clock_power: Some(collect::ClockPower {
            clock_mhz: Some(1000.0),
            power_w: Some(0.0),
            time_coverage: 1.0,
            clock_coverage: 1.0,
        }),
        spans: &spans,
        ..input(&r, &m)
    });
    assert!(j["results"]["gpu_power_w"].is_null());
    assert!(j["notes"].as_array().unwrap().contains(&json!(ZERO_ENERGY)));
}

/// Spans make `gpu_util.csv` carry clock, ticks and energy columns, and the DCS rows go to
/// `dcs.csv` cut to the run.
#[test]
fn spans_and_traffic_rows_add_their_columns_and_file() {
    let r = recorded();
    let m = measured(&r);
    let spans = [mac_span(r.start, r.start + 500_000_000, Some(200.0))];
    let rows = [collect::TrafficRow {
        start_ns: r.start,
        end_ns: r.start + 500_000_000,
        bins: vec![3, 1],
    }];
    let i = Input {
        spans: &spans,
        traffic_rows: &rows,
        util: &[],
        ..input(&r, &m)
    };
    let csv = gpu_util_csv(&i);
    let mut lines = csv.lines();
    assert_eq!(
        lines.next(),
        Some("t_start_s,t_end_s,gpu_util_pct,source,gpu_clock_mhz,gpu_powered_ticks,gpu_energy_mj,gpu_all_powered_ticks")
    );
    assert_eq!(lines.next(), Some("0,0.5,,,1000,50,200,50"));
    let dcs = dcs_csv(&i).unwrap();
    assert_eq!(dcs, "t_start_s,t_end_s,32GB/s,64GB/s\n0,0.5,3,1\n");
    assert!(dcs_csv(&input(&r, &m)).is_none());
}

/// The energy channel is `GPU` unless it never moved while `GPU Energy` did.
#[test]
fn the_window_reads_one_energy_channel() {
    let mut a = mac_span(0, 10, Some(0.0));
    a.energy_mj = Some(5.0);
    assert_eq!(collect::window_channel(&[a], 0, 10)(&a), Some(5.0));
    let mut b = mac_span(0, 10, Some(7.0));
    b.energy_mj = Some(5.0);
    assert_eq!(collect::window_channel(&[b], 0, 10)(&b), Some(7.0));
}

/// Two spans no frequency table covers read the same clock and energy, but only the one
/// with powered ticks has its zero energy withheld, and the CSV tells them apart.
#[test]
fn powered_ticks_outside_the_table_are_kept_beside_the_covered_ones() {
    let r = recorded();
    let m = measured(&r);
    let zero = |powered| collect::Span {
        covered: 0,
        mhz_ticks: 0.0,
        powered,
        ..mac_span(r.start, r.end, Some(0.0))
    };
    let power = |span: &[collect::Span]| {
        let i = Input {
            clock_power: Some(collect::ClockPower {
                clock_mhz: None,
                power_w: Some(0.0),
                time_coverage: 1.0,
                clock_coverage: 1.0,
            }),
            spans: span,
            util: &[],
            ..input(&r, &m)
        };
        let csv = gpu_util_csv(&i);
        (csv.lines().nth(1).unwrap().to_string(), json_of(&i))
    };
    let (row0, j0) = power(&[zero(0)]);
    let (row50, j50) = power(&[zero(50)]);
    assert!(row0.ends_with(",,0,0,0"), "{row0}");
    assert!(row50.ends_with(",,0,0,50"), "{row50}");
    assert_eq!(j0["results"]["gpu_power_w"], 0.0);
    assert!(j50["results"]["gpu_power_w"].is_null());
}

/// The GPU-Util readings and the clock spans of a source need not align: every reading and
/// every span is written once with its own bounds, so the headline GPU-Util replays from
/// the file, and a span a reading only overlaps does not take it.
#[test]
fn misaligned_readings_and_spans_replay_the_headline_from_the_csv() {
    let r = recorded();
    let m = measured(&r);
    let at = |ms: u64| r.start + ms * 1_000_000;
    let reading = |from, to, value| collect::UtilSpan {
        start_ns: at(from),
        end_ns: at(to),
        value,
        source: UtilSource::Samples,
    };
    let spans = [
        mac_span(at(0), at(100), Some(1.0)),
        mac_span(at(100), at(200), Some(1.0)),
        mac_span(at(200), at(300), Some(1.0)),
    ];
    let util = [
        reading(0, 50, 9.0),
        reading(50, 100, 8.0),
        reading(100, 250, 20.0),
        reading(250, 300, 30.0),
    ];
    let i = Input {
        spans: &spans,
        util: &util,
        t_end: at(300),
        ..input(&r, &m)
    };
    let csv = gpu_util_csv(&i);
    let cells = |l: &str| l.split(',').map(str::to_string).collect::<Vec<_>>();
    let (mut sum, mut width) = (0.0, 0.0);
    let mut rows = 0;
    for line in csv.lines().skip(1) {
        let c = cells(line);
        let (lo, hi): (f64, f64) = (c[0].parse().unwrap(), c[1].parse().unwrap());
        if let Ok(v) = c[2].parse::<f64>() {
            sum += v * (hi - lo);
            width += hi - lo;
        }
        rows += 1;
    }
    let headline = metrics::gpu_util_over_window(&util, r.start, at(300))
        .mean
        .unwrap();
    assert!((sum / width - headline).abs() < 1e-9, "{csv}");
    assert_eq!(rows, 7, "{csv}");
    let first = cells(csv.lines().nth(1).unwrap());
    assert_eq!(first[2], "9");
    let span_only = cells(csv.lines().nth(2).unwrap());
    assert_eq!((span_only[2].as_str(), span_only[4].as_str()), ("", "1000"));
}

/// A source's own meaning for a unit replaces the catalog's for its key; a unit with none
/// keeps the catalog's, so every NVIDIA report reads as before.
#[test]
fn a_units_own_meaning_replaces_the_catalogs_text_for_its_key() {
    let meaning_of = |layout: &Layout, key: &str| {
        let rows = units_json(layout, None);
        let row = rows.iter().find(|u| u["key"] == key).unwrap().clone();
        row["meaning"].as_str().unwrap().to_string()
    };
    let amd = crate::collect::amd::units::layout_for(Some("gfx942"), "AMD Instinct MI300X");
    let matrix = meaning_of(&amd, "tensor");
    assert!(
        matrix.contains("MFMA") && !matrix.contains("Tensor Cores"),
        "{matrix}"
    );
    assert_eq!(
        meaning_of(&amd, "l2"),
        collect::catalog::L2.meaning,
        "units without their own keep the catalog's"
    );
    let nvidia = crate::collect::nvidia::units::layout();
    assert_eq!(
        meaning_of(&nvidia, "tensor"),
        collect::catalog::TENSOR.meaning
    );
}

/// A counter bin is kept exactly when the samples the report summarized hold it; a bin
/// with no mean or a mean that is not finite says so and its mean cell is empty, never NaN,
/// and a bin the run dropped says why: the signal, the run's bounds, or neither.
#[test]
fn a_counter_row_is_kept_when_the_summary_has_its_sample() {
    use crate::collect::CounterRow;
    let r = recorded();
    let ms = 100_000_000;
    let row = |at: u64, mean, left_out| CounterRow {
        start_ns: r.start + at * ms,
        end_ns: r.start + (at + 1) * ms,
        id: 1,
        name: "FP32 active".into(),
        samples: 4,
        incomplete: 0,
        rows: 4,
        mean,
        left_out,
    };
    let rows = [
        row(0, Some(50.0), None),
        row(1, None, None),
        row(2, Some(f64::NAN), None),
        row(3, Some(f64::INFINITY), None),
        row(4, Some(50.0), Some("incomplete_rings")),
        row(5, Some(50.0), None),
    ];
    let layout = &r.layout;
    let sample = |at: u64| Sample {
        start_ns: r.start + at * ms,
        end_ns: r.start + (at + 1) * ms,
        values: (0..layout.len())
            .map(|i| {
                if i < layout.chip_units.len() {
                    50.0
                } else {
                    f64::NAN
                }
            })
            .collect(),
    };
    let measured = measured(&r);
    let table = |stopped: Option<i32>, t_end| {
        use super::super::capture::eligible;
        let (mut kept, cut) = match stopped {
            Some(_) => (Vec::new(), vec![sample(0), sample(5)]),
            None => (vec![sample(0)], Vec::new()),
        };
        let discarded = eligible(&r.layout, &mut kept, &cut, &rows, (r.start, t_end));
        let csv = counters_csv(&Input {
            counter_rows: &rows,
            samples: &kept,
            stopped,
            discarded: &discarded,
            t_end,
            ..input(&r, &measured)
        });
        assert!(!csv.contains("NaN") && !csv.contains("inf"), "{csv}");
        csv.lines()
            .skip(1)
            .map(|l| {
                let c: Vec<_> = l.split(',').collect();
                format!("{}|{}|{}", c[6], c[7], c[8])
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        table(None, r.end),
        [
            "50|true|",
            "|false|no_samples",
            "|false|mean_not_finite",
            "|false|mean_not_finite",
            "50|false|incomplete_rings",
            "50|false|not_summarized",
        ]
    );
    assert_eq!(table(Some(2), r.end)[5], "50|false|cut_by_signal");
    assert_eq!(table(None, r.start + 5 * ms)[5], "50|false|outside_run");
}
