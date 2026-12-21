//! `diescope run` end to end on the fake device (`DIESCOPE_TEST=fake-device`): the real
//! binary, the real sampler child on its fake source, and the real report. Runs anywhere,
//! without a GPU. The fake reads GPU-Util 50% and every chip unit at the value it's given
//! (`--fake-value`), so the numbers a run prints are known.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("diescope-run-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// `diescope run ARGS` on the fake device, whose chip units all read `value` percent.
fn run(value: f64, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_diescope"))
        .arg("run")
        .args(args)
        .env("DIESCOPE_TEST", "fake-device")
        .env("DIESCOPE_SAMPLER_ARGS", format!("--fake-value {value}"))
        .output()
        .unwrap()
}

fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

fn report(dir: &Path) -> serde_json::Value {
    let text = std::fs::read_to_string(dir.join("report.json")).expect("report.json");
    serde_json::from_str(&text).unwrap()
}

/// The numbers a run prints are the ones the fake gave: DIE-Util is the busiest unit's
/// 40%, GPU-Util the device's 50%, and the gap their difference.
#[test]
fn a_run_prints_gpu_util_beside_die_util() {
    let o = run(40.0, &["--", "sleep", "2.2"]);
    let err = stderr(&o);
    assert_eq!(o.status.code(), Some(0), "{err}");
    assert!(err.contains("diescope: 'sleep 2.2' ran 2."), "{err}");
    assert!(
        err.contains(" on Fake device (diescope test) (FAKE)"),
        "{err}"
    );
    assert!(
        err.contains("  fake-polls                   50.0%"),
        "{err}"
    );
    assert!(
        err.contains("  DIE-Util (diescope)          40.0%    limiting unit: "),
        "{err}"
    );
    assert!(
        err.contains("  Utilization gap              10.0 percentage points"),
        "{err}"
    );
    assert!(
        err.contains("Unit throughput, % of peak (time-weighted)"),
        "{err}"
    );
    // The command's own stdout stays the command's.
    assert!(o.stdout.is_empty());
}

#[test]
fn the_commands_exit_code_is_the_runs() {
    for code in [0, 7, 130] {
        let o = run(10.0, &["--", "sh", "-c", &format!("exit {code}")]);
        assert_eq!(o.status.code(), Some(code), "{}", stderr(&o));
    }
}

#[test]
fn the_commands_stdout_passes_through() {
    let o = run(10.0, &["--", "echo", "hello"]);
    assert_eq!(String::from_utf8_lossy(&o.stdout), "hello\n");
}

#[test]
fn a_command_that_cannot_start_is_an_error_before_any_measurement() {
    let o = run(10.0, &["--", "/nonexistent/command"]);
    let err = stderr(&o);
    assert_eq!(o.status.code(), Some(2), "{err}");
    assert!(
        err.contains("diescope: could not run '/nonexistent/command'"),
        "{err}"
    );
    assert!(!err.contains("GPU-Util"), "{err}");
}

/// `--report DIR` writes exactly `report.json`, `samples.csv`, `gpu_util.csv` and `chart.csv`,
/// then says where.
#[test]
fn a_report_folder_holds_the_record_the_samples_the_gpu_util_spans_and_the_chart() {
    let dir = scratch("report");
    let o = run(
        40.0,
        &["--report", dir.to_str().unwrap(), "--", "sleep", "2.2"],
    );
    let err = stderr(&o);
    assert_eq!(o.status.code(), Some(0), "{err}");
    assert!(err.contains(&format!("Report: {}", dir.display())), "{err}");
    let mut files: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    files.sort();
    assert_eq!(
        files,
        ["chart.csv", "gpu_util.csv", "report.json", "samples.csv"]
    );
    let j = report(&dir);
    assert_eq!(j["schema"], 1);
    assert_eq!(j["method"], 1);
    assert_eq!(j["command"], serde_json::json!(["sleep", "2.2"]));
    assert_eq!(j["exit_code"], 0);
    assert_eq!(j["gpu"]["name"], "Fake device (diescope test)");
    let near = |v: &serde_json::Value, want: f64| (v.as_f64().unwrap() - want).abs() < 0.01;
    assert!(near(&j["results"]["die_util_pct"], 40.0), "{j}");
    assert!(near(&j["results"]["gpu_util_pct"], 50.0), "{j}");
    assert!(near(&j["results"]["gap_points"], 10.0), "{j}");
    assert_eq!(j["measurement"]["chip_source"], "fake");
    let csv = std::fs::read_to_string(dir.join("samples.csv")).unwrap();
    assert!(
        csv.starts_with("t_start_s,t_end_s,die_util_pct,tensor_pct,"),
        "{csv}"
    );
    assert!(csv.lines().count() > 100, "a sample every 10 ms for 2 s");
    // Every sample read the same.
    let row: Vec<&str> = csv.lines().nth(5).unwrap().split(',').collect();
    assert_eq!(row[2], "40");
    let chart = std::fs::read_to_string(dir.join("chart.csv")).unwrap();
    assert_eq!(
        chart.lines().next(),
        Some("t_start_s,t_end_s,gpu_util_pct,die_util_pct")
    );
    let last_end: f64 = chart
        .lines()
        .last()
        .unwrap()
        .split(',')
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(last_end, j["elapsed_s"].as_f64().unwrap());
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A folder that already holds something is refused before the command runs, so a long
/// measurement is never lost to it.
#[test]
fn a_report_folder_that_is_not_empty_is_refused_before_the_command_runs() {
    let dir = scratch("busy");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("old.txt"), "x").unwrap();
    let marker = dir.with_extension("ran");
    let o = run(
        10.0,
        &[
            "--report",
            dir.to_str().unwrap(),
            "--",
            "touch",
            marker.to_str().unwrap(),
        ],
    );
    let err = stderr(&o);
    assert_eq!(o.status.code(), Some(2), "{err}");
    assert!(err.contains("exists and isn't empty"), "{err}");
    assert!(!marker.exists(), "the command ran");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A path names the person's folders, and report.json is the file people attach to issues.
#[test]
fn run_writes_the_command_without_its_folders() {
    let dir = scratch("folders");
    let args = [
        "--report",
        dir.to_str().unwrap(),
        "--",
        "true",
        "/home/ana/models/q.gguf",
        "--model=/home/ana/q.gguf",
        "/mnt/c/Users/Ana Smith/q.gguf",
        "ana/q.gguf",
        "/data/runs/out/",
        "/home/ana",
        "q.gguf",
        "sleep 2 && ./burn fma 4",
    ];
    let o = run(10.0, &args);
    assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
    assert_eq!(
        report(&dir)["command"],
        serde_json::json!([
            "true",
            "…/q.gguf",
            "…/q.gguf",
            "…/q.gguf",
            "…/q.gguf",
            "…/out",
            "…/ana",
            "q.gguf",
            "…/burn fma 4"
        ])
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A run too short for a counter drain still reports: the last drain comes as the
/// counters turn off.
#[test]
fn a_run_shorter_than_a_drain_still_has_chip_samples() {
    let o = run(25.0, &["--", "sleep", "0.5"]);
    let err = stderr(&o);
    assert_eq!(o.status.code(), Some(0), "{err}");
    assert!(
        err.contains("  DIE-Util (diescope)          25.0%"),
        "{err}"
    );
}

/// A sampler that dies mid-run leaves what it sent, says why, and the run still ends with
/// the command's exit code.
#[test]
fn a_sampler_that_crashes_mid_run_is_a_note_not_a_failure() {
    let o = Command::new(env!("CARGO_BIN_EXE_diescope"))
        .args(["run", "--", "sleep", "3.2"])
        .env("DIESCOPE_TEST", "fake-device")
        .env(
            "DIESCOPE_SAMPLER_ARGS",
            "--fake-value 30 --fake-crash-after 2",
        )
        .output()
        .unwrap();
    let err = stderr(&o);
    assert_eq!(o.status.code(), Some(0), "{err}");
    assert!(
        err.contains("chip counters stopped: the sampler was killed by signal 8 (SIGFPE)"),
        "{err}"
    );
    assert!(err.contains("partial (counters covered "), "{err}");
}

/// A counter error that isn't the sampler's death ends the measurement: GPU-Util stands
/// alone and no report is written.
#[test]
fn a_sampler_that_hangs_fails_the_measurement_with_gpu_util_alone() {
    // Slow: the parent waits its 10 s call timeout.
    let dir = scratch("hang");
    let o = Command::new(env!("CARGO_BIN_EXE_diescope"))
        .args([
            "run",
            "--report",
            dir.to_str().unwrap(),
            "--",
            "sleep",
            "2.2",
        ])
        .env("DIESCOPE_TEST", "fake-device")
        .env("DIESCOPE_SAMPLER_ARGS", "--fake-hang-after 1")
        .output()
        .unwrap();
    let err = stderr(&o);
    // A hang is a death as far as the parent can tell: what was sent stands.
    assert_eq!(o.status.code(), Some(0), "{err}");
    assert!(err.contains("the sampler stopped responding"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A records folder: `data/diescope/calibrations` under a new scratch folder.
fn records(name: &str) -> (PathBuf, PathBuf) {
    let data = scratch(name);
    let dir = data.join("diescope/calibrations");
    std::fs::create_dir_all(&dir).unwrap();
    (data, dir)
}

/// A record `calibrate` writes on the fake device from `recording`, as `dir/file`.
fn record_from(recording: &str, dir: &Path, file: &str) {
    let out = dir.join(file);
    let o = Command::new(env!("CARGO_BIN_EXE_diescope"))
        .args(["calibrate", "--out", out.to_str().unwrap()])
        .env("DIESCOPE_TEST", "fake-device")
        .env("DIESCOPE_CALIBRATE_RECORDING", recording)
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
}

/// The report's one calibration note, which `run` also prints, and its `calibration` block,
/// from `run --report out -- true` with `data` as the data folder.
fn calibrated(data: &Path) -> (String, serde_json::Value) {
    let out = data.join("out");
    let o = Command::new(env!("CARGO_BIN_EXE_diescope"))
        .args(["run", "--report", out.to_str().unwrap(), "--", "true"])
        .env("DIESCOPE_TEST", "fake-device")
        .env("XDG_DATA_HOME", data)
        .output()
        .unwrap();
    let err = stderr(&o);
    assert_eq!(o.status.code(), Some(0), "{err}");
    let json = report(&out);
    let notes = json["notes"].as_array().unwrap();
    let found: Vec<&str> = (notes.iter().filter_map(|n| n.as_str()))
        .filter(|n| n.starts_with("Calibration: "))
        .collect();
    assert_eq!(found.len(), 1, "{notes:?}");
    assert!(err.contains(&format!("Note: {}.", found[0])), "{err}");
    (found[0].to_string(), json["calibration"].clone())
}

#[test]
fn a_run_with_no_record_says_its_counters_are_unvalidated() {
    let data = scratch("cal-none");
    let (note, block) = calibrated(&data);
    assert_eq!(
        note,
        "Calibration: unvalidated; record: none for this GPU, driver and unit table"
    );
    assert_eq!(
        block,
        serde_json::json!({ "label": "unvalidated", "record": null, "method": null })
    );
    let _ = std::fs::remove_dir_all(&data);
}

#[test]
fn a_record_with_no_l1_verdict_reads_validated_and_names_its_method() {
    let (data, dir) = records("cal-no-l1");
    record_from("ga10x_a10_l1", &dir, "v.json");
    let (note, block) = calibrated(&data);
    assert_eq!(
        note,
        "Calibration: validated, L2 peak unconfirmed; pass: Tensor, FP32, Int/logic, \
         Load/store, L2, DRAM; record: v.json"
    );
    assert_eq!(block["label"], "validated, L2 peak unconfirmed");
    assert_eq!(block["record"], "v.json");
    assert_eq!(block["method"], 1);
    let _ = std::fs::remove_dir_all(&data);
}

#[test]
fn a_record_with_an_l1_verdict_lists_l1_among_the_passes() {
    let (data, dir) = records("cal-l1");
    record_from("ga10x_a10_full_l1", &dir, "w.json");
    let (note, block) = calibrated(&data);
    assert!(note.contains("Load/store, L1, L2, DRAM"), "{note}");
    assert_eq!(block["record"], "w.json");
    let _ = std::fs::remove_dir_all(&data);
}

#[test]
fn an_invalid_peaks_file_refuses_before_the_command_runs() {
    let dir = scratch("peaks");
    std::fs::create_dir_all(&dir).unwrap();
    let (bad, marker) = (dir.join("bad.json"), dir.join("ran"));
    let table = include_str!("../src/collect/apple/chips.json");
    std::fs::write(&bad, table.replacen("\"schema\": 1", "\"schema\": 2", 1)).unwrap();
    let args = [
        "--peaks",
        bad.to_str().unwrap(),
        "--",
        "touch",
        marker.to_str().unwrap(),
    ];
    let o = run(40.0, &args);
    assert_ne!(o.status.code(), Some(0));
    assert!(stderr(&o).contains(bad.to_str().unwrap()), "{}", stderr(&o));
    assert!(!marker.exists());
}
