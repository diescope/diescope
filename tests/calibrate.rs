//! `diescope calibrate` end to end on the fake device (`DIESCOPE_TEST=fake-device`),
//! which judges a recording of a real run's loads instead of launching kernels. Runs
//! anywhere, without a GPU. Each test is named for the scenario in
//! `docs/features/calibration/` it covers.

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

/// A new empty folder, unique per call, since tests run in parallel.
fn scratch(name: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("diescope-cal-{}-{name}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// `diescope calibrate ARGS` on the fake device, judging `recording`, with no data folder
/// in the environment unless the caller sets one.
fn calibrate(recording: &str, args: &[&str]) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_diescope"));
    c.arg("calibrate")
        .args(args)
        .env("DIESCOPE_TEST", "fake-device")
        .env("DIESCOPE_CALIBRATE_RECORDING", recording)
        .env_remove("XDG_DATA_HOME")
        .env("HOME", scratch("home"));
    c
}

fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

fn json(path: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn unit<'a>(record: &'a Value, name: &str) -> &'a Value {
    record["units"]
        .as_array()
        .unwrap()
        .iter()
        .find(|u| u["name"] == name)
        .unwrap()
}

/// FNV-1a over `bytes`: a digest that stays the same across Rust releases.
fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)
    })
}

#[test]
fn the_recorded_gb205_l1_run_passes_l1_and_keeps_its_wavefront_counts() {
    let record = scratch("gb205-l1").join("cal.json");
    let o = calibrate("gb205_l1", &["--out", record.to_str().unwrap()])
        .output()
        .unwrap();
    let out = stdout(&o);
    assert_eq!(o.status.code(), Some(1), "{out}{}", stderr(&o));
    assert!(out.lines().any(|l| l == "L1: pass"), "{out}");
    assert!(out.contains("Int/logic: inconclusive\n"), "{out}");
    let r = json(&record);
    assert_eq!(unit(&r, "L1")["verdict"], "pass");
    for l in unit(&r, "L1")["loads"].as_array().unwrap() {
        let rates = &l["count_rates"];
        assert!(
            rates["l1tex__data_pipe_lsu_wavefronts.sum"].is_number(),
            "{l}"
        );
    }
}

#[test]
fn the_recorded_seven_unit_gb205_run_passes_every_unit_and_exits_0() {
    let record = scratch("gb205-full-l1").join("cal.json");
    let o = calibrate("gb205_full_l1", &["--out", record.to_str().unwrap()])
        .output()
        .unwrap();
    let out = stdout(&o);
    assert_eq!(o.status.code(), Some(0), "{out}{}", stderr(&o));
    for name in ["Tensor", "FP32", "Int/logic", "Load/store", "L1", "DRAM"] {
        assert!(out.lines().any(|l| l == format!("{name}: pass")), "{out}");
    }
    assert!(out.lines().any(|l| l.starts_with("L2: pass")), "{out}");
    let head = "Calibration mode: full; eligible for validation: true; L2 peak unconfirmed\n";
    assert!(out.contains(head), "{out}");
    let r = json(&record);
    let verdicts: Vec<&str> = (r["units"].as_array().unwrap().iter())
        .map(|u| u["verdict"].as_str().unwrap())
        .collect();
    assert_eq!(verdicts, ["pass"; 7]);
}

#[test]
fn the_recorded_b300_run_judges_each_unit_by_its_measured_row() {
    let record = scratch("gb110-b300").join("cal.json");
    let o = calibrate("gb110_b300", &["--out", record.to_str().unwrap()])
        .output()
        .unwrap();
    let out = stdout(&o);
    assert_eq!(o.status.code(), Some(1), "{out}{}", stderr(&o));
    for name in ["FP32", "Int/logic", "Load/store"] {
        assert!(out.lines().any(|l| l == format!("{name}: pass")), "{out}");
    }
    assert!(
        out.lines()
            .any(|l| l == "L2: pass 57.1% (ceiling 55, set from the run; peak unconfirmed)"),
        "{out}"
    );
    assert!(out.lines().any(|l| l == "Tensor: fail"), "{out}");
    assert!(
        out.contains("Tensor counted over launched at 148 SMs: 1.33; tolerance: 1%"),
        "{out}"
    );
    assert!(
        out.contains("Tensor peak: 4.00 active cycles per SM per cycle"),
        "{out}"
    );
    assert!(out.lines().any(|l| l == "DRAM: fail"), "{out}");
    assert!(out.contains("DRAM ceiling: 71.9%; minimum: 80%"), "{out}");
    assert!(
        out.contains(
            "L1: not calibrated
"
        ),
        "{out}"
    );
    assert!(!out.contains("copied from Hopper"), "{out}");
    let r = json(&record);
    assert_eq!(unit(&r, "L1")["verdict"], "not_calibrated");
    assert_eq!(unit(&r, "Tensor")["verdict"], "fail");
}

#[test]
fn the_recorded_b300_l1_run_passes_l1_on_its_measured_row() {
    let record = scratch("gb110-b300-l1").join("cal.json");
    let o = calibrate("gb110_b300_l1", &["--out", record.to_str().unwrap()])
        .output()
        .unwrap();
    let out = stdout(&o);
    assert_eq!(o.status.code(), Some(1), "{out}{}", stderr(&o));
    for name in ["FP32", "Int/logic", "Load/store", "L1"] {
        assert!(out.lines().any(|l| l == format!("{name}: pass")), "{out}");
    }
    assert!(
        out.lines()
            .any(|l| l.starts_with("L2: pass 57.1% (ceiling 55")),
        "{out}"
    );
    assert!(out.lines().any(|l| l == "Tensor: fail"), "{out}");
    assert!(out.lines().any(|l| l == "DRAM: fail"), "{out}");
    assert!(
        out.contains("L1 peak: 1.00 wavefronts per SM per cycle"),
        "{out}"
    );
    assert!(!out.contains("copied from"), "{out}");
    let l1 = unit(&json(&record), "L1").clone();
    assert_eq!(l1["verdict"], "pass");
    assert_eq!(l1["loads"].as_array().unwrap().len(), 4);
}

#[test]
fn the_recorded_l40s_l1_run_passes_all_seven_units_and_exits_0() {
    let record = scratch("ad10x-l1").join("cal.json");
    let o = calibrate("ad10x_full_l1", &["--out", record.to_str().unwrap()])
        .output()
        .unwrap();
    let out = stdout(&o);
    assert_eq!(o.status.code(), Some(0), "{out}{}", stderr(&o));
    for name in ["Tensor", "FP32", "Int/logic", "Load/store", "L1", "DRAM"] {
        assert!(out.lines().any(|l| l == format!("{name}: pass")), "{out}");
    }
    assert!(out.lines().any(|l| l.starts_with("L2: pass")), "{out}");
    assert!(
        out.contains("L1 peak: 1.00 wavefronts per SM per cycle"),
        "{out}"
    );
    assert!(!out.contains("copied from"), "{out}");
    let r = json(&record);
    assert_eq!(unit(&r, "L1")["loads"].as_array().unwrap().len(), 4);
}

#[test]
fn the_recorded_a100_l1_run_passes_all_seven_units_and_exits_0() {
    let record = scratch("ga100-l1").join("cal.json");
    let o = calibrate("ga100_full_l1", &["--out", record.to_str().unwrap()])
        .output()
        .unwrap();
    let out = stdout(&o);
    assert_eq!(o.status.code(), Some(0), "{out}{}", stderr(&o));
    for name in ["Tensor", "FP32", "Int/logic", "Load/store", "L1", "DRAM"] {
        assert!(out.lines().any(|l| l == format!("{name}: pass")), "{out}");
    }
    assert!(
        out.lines()
            .any(|l| l == "L2: pass 43.6% (ceiling 40, set from the run; peak unconfirmed)"),
        "{out}"
    );
    assert!(
        out.contains("L1 peak: 1.00 wavefronts per SM per cycle"),
        "{out}"
    );
    assert!(!out.contains("copied from"), "{out}");
    assert_eq!(
        unit(&json(&record), "L1")["loads"]
            .as_array()
            .unwrap()
            .len(),
        4
    );
}

#[test]
fn the_recorded_h100_l1_run_passes_all_seven_units_and_exits_0() {
    let record = scratch("gh100_full_l1-l1").join("cal.json");
    let o = calibrate("gh100_full_l1", &["--out", record.to_str().unwrap()])
        .output()
        .unwrap();
    let out = stdout(&o);
    assert_eq!(o.status.code(), Some(0), "{out}{}", stderr(&o));
    for name in ["Tensor", "FP32", "Int/logic", "Load/store", "L1", "DRAM"] {
        assert!(out.lines().any(|l| l == format!("{name}: pass")), "{out}");
    }
    assert!(
        out.lines()
            .any(|l| l == "L2: pass 63.0% (ceiling 60, set from the run; peak unconfirmed)"),
        "{out}"
    );
    assert!(
        out.contains("L1 peak: 1.00 wavefronts per SM per cycle"),
        "{out}"
    );
    assert!(!out.contains("copied from"), "{out}");
    assert_eq!(
        unit(&json(&record), "L1")["loads"]
            .as_array()
            .unwrap()
            .len(),
        4
    );
}

#[test]
fn the_recorded_a10_l1_run_passes_all_seven_units_and_exits_0() {
    let record = scratch("ga10x_a10_full_l1-l1").join("cal.json");
    let o = calibrate("ga10x_a10_full_l1", &["--out", record.to_str().unwrap()])
        .output()
        .unwrap();
    let out = stdout(&o);
    assert_eq!(o.status.code(), Some(0), "{out}{}", stderr(&o));
    for name in ["Tensor", "FP32", "Int/logic", "Load/store", "L1", "DRAM"] {
        assert!(out.lines().any(|l| l == format!("{name}: pass")), "{out}");
    }
    assert!(
        out.lines()
            .any(|l| l == "L2: pass 61.7% (ceiling 55, set from the run; peak unconfirmed)"),
        "{out}"
    );
    assert!(
        out.contains("L1 peak: 1.00 wavefronts per SM per cycle"),
        "{out}"
    );
    assert!(!out.contains("copied from"), "{out}");
    assert_eq!(
        unit(&json(&record), "L1")["loads"]
            .as_array()
            .unwrap()
            .len(),
        4
    );
}

#[test]
fn the_consumer_card_recordings_replay_their_recorded_verdicts() {
    let cards = [
        (
            "ad102_rtx4090_full",
            "Ada",
            "L2: pass 80.7% (ceiling 70, set from the run; peak unconfirmed)",
        ),
        (
            "gb202_rtx5090_full",
            "Blackwell",
            "L2: pass 77.7% (ceiling 75, set from the run; peak unconfirmed)",
        ),
        (
            "ga102_rtx3090_full",
            "Ampere",
            "L2: pass 71.2% (ceiling 55, set from the run; peak unconfirmed)",
        ),
    ];
    for (name, table, l2) in cards {
        let record = scratch(&format!("consumer-{name}")).join("cal.json");
        let o = calibrate(name, &["--out", record.to_str().unwrap()])
            .output()
            .unwrap();
        let out = stdout(&o);
        assert_eq!(o.status.code(), Some(0), "{name}: {out}{}", stderr(&o));
        let head = "Calibration mode: full; eligible for validation: true; L2 peak unconfirmed\n";
        assert!(out.starts_with(head), "{name}\n{out}");
        for unit_name in ["Tensor", "FP32", "Int/logic", "Load/store", "L1", "DRAM"] {
            assert!(
                out.lines().any(|l| l == format!("{unit_name}: pass")),
                "{name} {unit_name}\n{out}"
            );
        }
        assert!(out.lines().any(|l| l == l2), "{name}\n{out}");
        let r = json(&record);
        assert_eq!(r["gpu"]["unit_table"], table, "{name}");
        assert_eq!(unit(&r, "L2")["peak_unconfirmed"], true, "{name}");
        assert_eq!(
            unit(&r, "L1")["loads"].as_array().unwrap().len(),
            4,
            "{name}"
        );
    }
}

#[test]
fn the_recorded_a10_run_with_no_l1_loads_passes_six_units_and_exits_0() {
    let record = scratch("ga10x-a10-l1").join("cal.json");
    let o = calibrate("ga10x_a10_l1", &["--out", record.to_str().unwrap()])
        .output()
        .unwrap();
    let out = stdout(&o);
    assert_eq!(o.status.code(), Some(0), "{out}{}", stderr(&o));
    for name in ["Tensor", "FP32", "Int/logic", "Load/store", "DRAM"] {
        assert!(out.lines().any(|l| l == format!("{name}: pass")), "{out}");
    }
    assert!(out.lines().any(|l| l.starts_with("L2: pass")), "{out}");
    assert!(
        out.contains(
            "L1: not calibrated
"
        ),
        "{out}"
    );
    let r = json(&record);
    assert_eq!(unit(&r, "L1")["verdict"], "not_calibrated");
    let passes = (r["units"].as_array().unwrap().iter())
        .filter(|u| u["verdict"] == "pass")
        .count();
    assert_eq!(passes, 6);
}

#[test]
fn help_says_when_to_use_each_allow_flag() {
    let o = Command::new(env!("CARGO_BIN_EXE_diescope"))
        .args(["calibrate", "--help"])
        .output()
        .unwrap();
    let help = stdout(&o);
    assert!(help.contains("--allow-no-fan") && help.contains("agreed thermal margin"));
    assert!(help.contains("--allow-vm") && help.contains("host admin's agreement"));
}

#[test]
fn version_prints_the_release_number_alone() {
    let o = Command::new(env!("CARGO_BIN_EXE_diescope"))
        .arg("--version")
        .output()
        .unwrap();
    assert_eq!(
        stdout(&o),
        format!("diescope {}\n", env!("CARGO_PKG_VERSION"))
    );
}

/// Each NVIDIA recording's whole calibration record, digested after the three fields that
/// differ from run to run (`date`, `diescope` and `commit`) are set to fixed values, as it
/// was before the Mac and AMD hooks and the rig backend existed. The two compact
/// recordings, which calibrate refuses, are in the next test.
#[test]
fn every_replayable_recording_is_byte_identical_to_before_the_hooks() {
    let recordings = [
        "ad102_rtx4090_full",
        "ad10x_full_l1",
        "ga100_full_l1",
        "ga102_rtx3090_full",
        "ga10x_a10_full_l1",
        "ga10x_a10_l1",
        "gb110_b300",
        "gb110_b300_l1",
        "gb202_rtx5090_full",
        "gb205_full_l1",
        "gb205_l1",
        "gh100_full_l1",
    ];
    let mut got = Vec::new();
    for recording in recordings {
        let record = scratch("unchanged").join("cal.json");
        calibrate(recording, &["--out", record.to_str().unwrap()])
            .output()
            .unwrap();
        let mut r = json(&record);
        for field in ["date", "diescope", "commit"] {
            r[field] = "fixed".into();
        }
        let text = serde_json::to_string(&r).unwrap();
        got.push((recording, fnv(text.as_bytes())));
    }
    let want = vec![
        ("ad102_rtx4090_full", 2718323561711366054),
        ("ad10x_full_l1", 3610803057607884354),
        ("ga100_full_l1", 7443211426052254851),
        ("ga102_rtx3090_full", 17572279357839301805),
        ("ga10x_a10_full_l1", 791090548771360831),
        ("ga10x_a10_l1", 10507967944087512719),
        ("gb110_b300", 14300977339334438046),
        ("gb110_b300_l1", 14694544357509412760),
        ("gb202_rtx5090_full", 1357251132050940840),
        ("gb205_full_l1", 700967975425558463),
        ("gb205_l1", 6220854355512357367),
        ("gh100_full_l1", 6135334206906346740),
    ];
    assert_eq!(got, want);
}

/// The compact GB205 recordings hold `l1_loads` only: calibrate refuses them, naming the
/// load it misses, and writes no record.
#[test]
fn the_compact_recordings_are_refused_naming_the_missing_load() {
    for recording in ["gb205_l1_run2", "gb205_l1_run3"] {
        let record = scratch("compact").join("cal.json");
        let o = calibrate(recording, &["--out", record.to_str().unwrap()])
            .output()
            .unwrap();
        assert_eq!(o.status.code(), Some(2), "{recording}: {}", stderr(&o));
        assert!(
            stderr(&o).contains("the recording has no \"fp32_loads\""),
            "{recording}: {}",
            stderr(&o)
        );
        assert!(!record.exists(), "{recording}");
    }
}
