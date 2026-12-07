//! `diescope calibrate` end to end on the fake device (`DIESCOPE_TEST=fake-device`),
//! which judges a recording of a real run's loads instead of launching kernels. Runs
//! anywhere, without a GPU. Each test is named for the scenario in
//! `docs/features/calibration/` it covers.

mod common;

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

fn files(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

#[test]
fn a_run_whose_counters_read_their_work_passes_and_exits_0() {
    let o = calibrate("full_pass", &[]).output().unwrap();
    assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
    let out = stdout(&o);
    for want in ["FP32: pass", "DRAM: pass"] {
        assert!(out.lines().any(|l| l == want), "{out}");
    }
    let last = out.lines().last().unwrap();
    assert!(last.starts_with("Calibration record: "), "{out}");
}

#[test]
fn units_with_no_workload_are_listed_as_not_calibrated() {
    let out = stdout(&calibrate("full_pass", &[]).output().unwrap());
    for name in ["Tensor", "Load/store", "L2"] {
        assert!(out.contains(&format!("{name}: not calibrated\n")), "{out}");
    }
}

#[test]
fn a_recording_with_no_int_loads_leaves_int_logic_not_calibrated() {
    let o = calibrate("full_pass", &[]).output().unwrap();
    assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
    assert!(stdout(&o).contains("Int/logic: not calibrated\n"));
}

#[test]
fn fp32_must_reach_90_percent_at_full_load() {
    let out = stdout(&calibrate("full_pass", &[]).output().unwrap());
    assert!(out.contains("FP32 ceiling: 97.7%; minimum: 90%\n"), "{out}");
}

#[test]
fn fp32_must_read_its_work_within_the_larger_of_1_percent_and_0_1_points_at_every_load() {
    let o = calibrate("quick_fp32_fail", &[]).output().unwrap();
    let out = stdout(&o);
    assert_eq!(o.status.code(), Some(1), "{out}");
    assert!(out.contains("FP32: fail\n"), "{out}");
    assert!(
        out.contains(
            "FP32 at 46 SMs: 92.15%; work implies: 96.55%; tolerance: 0.97 points; clock: 2426 MHz\n"
        ),
        "{out}"
    );
}

#[test]
fn fp32_is_inconclusive_when_its_blocks_ran_for_under_99_percent_of_the_work_window() {
    let o = calibrate("full_inconclusive", &[]).output().unwrap();
    let out = stdout(&o);
    assert_eq!(o.status.code(), Some(1), "{out}");
    assert!(out.contains("FP32: inconclusive\n"), "{out}");
    assert!(
        out.contains("FP32 block coverage at 142 SMs: 89.5%; minimum: 99%\n"),
        "{out}"
    );
}

#[test]
fn dram_must_reach_80_percent_at_full_load() {
    let out = stdout(&calibrate("full_pass", &[]).output().unwrap());
    assert!(out.contains("DRAM ceiling: 92.1%; minimum: 80%\n"), "{out}");
}

#[test]
fn the_peak_dram_implies_must_agree_within_3_percent_across_loads() {
    let out = stdout(&calibrate("full_pass", &[]).output().unwrap());
    assert!(
        out.contains("DRAM implied peak spread: 1.1% at 6251 MHz; maximum: 3%\n"),
        "{out}"
    );
}

#[test]
fn dram_passes_with_block_coverage_under_99_percent() {
    let record = scratch("dram-coverage").join("cal.json");
    calibrate("full_pass", &["--out", record.to_str().unwrap()])
        .output()
        .unwrap();
    let r = json(&record);
    let dram = unit(&r, "DRAM");
    assert_eq!(dram["verdict"], "pass");
    assert!(dram["loads"][0]["coverage"].as_f64().unwrap() < 0.99);
}

#[test]
fn counters_that_read_while_the_gpu_idled_make_dram_inconclusive() {
    let o = calibrate("full_inconclusive", &[]).output().unwrap();
    let out = stdout(&o);
    assert_eq!(o.status.code(), Some(1), "{out}");
    assert!(out.contains("DRAM: inconclusive\n"), "{out}");
    assert!(
        out.contains(
            "DRAM counter window at 142 SMs: 0.15% longer than the work window; maximum: 0.1%\n"
        ),
        "{out}"
    );
}

#[test]
fn the_record_keeps_dram_loads_with_their_implied_peak() {
    let record = scratch("dram-loads").join("cal.json");
    calibrate("full_pass", &["--out", record.to_str().unwrap()])
        .output()
        .unwrap();
    let r = json(&record);
    let loads = unit(&r, "DRAM")["loads"].as_array().unwrap();
    assert_eq!(loads.len(), 7);
    for l in loads {
        for key in [
            "counter_pct",
            "implied_peak_bytes_per_s",
            "mem_clock_min_mhz",
        ] {
            assert!(l[key].is_number(), "{l}");
        }
        assert!(l.get("implied_pct").is_none(), "{l}");
    }
}

#[test]
fn load_store_must_reach_the_ceiling_and_says_its_peak() {
    let out = stdout(&calibrate("gb205_full", &[]).output().unwrap());
    for want in [
        "Load/store: pass",
        "Load/store ceiling: 99.8%; minimum: 90%",
        "Load/store peak: 0.50 warp instructions per SM per cycle",
    ] {
        assert!(out.lines().any(|l| l.trim() == want), "{want}\n{out}");
    }
}

#[test]
fn the_peak_load_store_implies_must_agree_within_3_percent_across_loads() {
    let out = stdout(&calibrate("gb205_full", &[]).output().unwrap());
    assert!(
        out.contains("Load/store implied peak spread: 0.1% across 2711 to 2794 MHz, each load at its own clock; maximum: 3%\n"),
        "{out}"
    );
}

#[test]
fn tensor_must_reach_the_ceiling_and_says_its_peak() {
    let out = stdout(&calibrate("gb205_full", &[]).output().unwrap());
    for want in [
        "Tensor: pass",
        "Tensor ceiling: 99.9%; minimum: 90%",
        "Tensor peak: 4.00 active cycles per SM per cycle",
        "Tensor counted over launched at 46 SMs: 1.00; tolerance: 1%",
    ] {
        assert!(out.lines().any(|l| l.trim() == want), "{want}\n{out}");
    }
}

#[test]
fn the_peak_tensor_implies_must_agree_within_3_percent_across_loads() {
    let out = stdout(&calibrate("gb205_full", &[]).output().unwrap());
    assert!(
        out.contains("Tensor implied peak spread: 0.1% across 2685 to 2794 MHz, each load at its own clock; maximum: 3%\n"),
        "{out}"
    );
}

#[test]
fn the_record_keeps_each_tensor_load_with_its_counts_and_implied_peak() {
    let record = scratch("tensor-loads").join("cal.json");
    calibrate("gb205_full", &["--out", record.to_str().unwrap()])
        .output()
        .unwrap();
    let r = json(&record);
    let loads = unit(&r, "Tensor")["loads"].as_array().unwrap();
    assert_eq!(loads.len(), 4);
    let count = "sm__pipe_tensor_cycles_active_realtime.sum";
    for l in loads {
        for key in [count, &format!("{count}.peak_sustained_elapsed")] {
            assert!(l["count_rates"][key].is_number(), "{l}");
        }
        assert!(l["implied_peak_cycles_per_sm_cycle"].is_number(), "{l}");
    }
}

#[test]
fn l2_must_reach_the_ceiling_and_count_its_sectors() {
    let out = stdout(&calibrate("gb205_full", &[]).output().unwrap());
    for want in [
        "L2: pass 80.7% (ceiling 75, set from the run; peak unconfirmed)",
        "L2 ceiling: 80.7%; minimum: 75% (set from the run; peak unconfirmed)",
        "L2 counted over launched at 46 SMs: 1.00; tolerance: 1%",
        "L2 DRAM bytes at 46 SMs: 0.0% of the sectors' bytes; maximum: 1%",
    ] {
        assert!(out.lines().any(|l| l.trim() == want), "{want}\n{out}");
    }
}

#[test]
fn the_peak_l2_implies_must_agree_within_3_percent_across_loads() {
    let out = stdout(&calibrate("gb205_full", &[]).output().unwrap());
    let want = "L2 implied peak spread: 0.1%; maximum: 3%";
    assert!(out.lines().any(|l| l.trim() == want), "{out}");
}

#[test]
fn the_record_keeps_each_l2_load_with_its_counts_and_implied_peak() {
    let record = scratch("l2-loads").join("cal.json");
    calibrate("gb205_full", &["--out", record.to_str().unwrap()])
        .output()
        .unwrap();
    let r = json(&record);
    let loads = unit(&r, "L2")["loads"].as_array().unwrap();
    assert_eq!(loads.len(), 4);
    for l in loads {
        for key in [
            "lts__t_sectors.sum",
            "lts__t_sectors.sum.peak_sustained_elapsed",
            "lts__cycles_elapsed.sum",
            "dram__bytes.sum",
        ] {
            assert!(l["count_rates"][key].is_number(), "{l}");
        }
        assert!(l["implied_peak_over_elapsed"].is_number(), "{l}");
    }
}

#[test]
fn the_record_writes_the_compute_capability_beside_the_sms_and_lanes() {
    for (recording, cc) in [("gb205_full", [12, 0]), ("full_pass", [8, 6])] {
        let record = scratch(&format!("cc-{recording}")).join("cal.json");
        calibrate(recording, &["--out", record.to_str().unwrap()])
            .output()
            .unwrap();
        let r = json(&record);
        assert_eq!(r["compute_capability"], serde_json::json!(cc));
        assert!(r["sms"].is_u64() && r["fp32_lanes_per_sm"].is_u64());
    }
}

#[test]
fn an_8_9_recording_with_the_second_versions_tensor_counts_passes_tensor() {
    let out = stdout(&calibrate("gb205_loads_as_ada", &[]).output().unwrap());
    assert!(out.lines().any(|l| l == "Tensor: pass"), "{out}");
    assert!(
        out.contains("Tensor ceiling: 99.9%; minimum: 90%\n"),
        "{out}"
    );
}

#[test]
fn a_12_0_device_is_judged_by_every_row() {
    let out = stdout(&calibrate("gb205_full", &[]).output().unwrap());
    for line in [
        "FP32 ceiling: 97.6%; minimum: 90%",
        "DRAM ceiling: 80.7%; minimum: 80%",
        "Int/logic ceiling: 98.6%; minimum: 90%",
        "Load/store ceiling: 99.8%; minimum: 90%",
        "Tensor ceiling: 99.9%; minimum: 90%",
        "L2 ceiling: 80.7%; minimum: 75% (set from the run; peak unconfirmed)",
    ] {
        assert!(out.contains(&format!("{line}\n")), "{line}\n{out}");
    }
}

#[test]
fn a_7_5_device_skips_int_logic_and_judges_fp32_by_its_row() {
    let o = calibrate("gb205_loads_as_7_5", &[]).output().unwrap();
    assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
    let out = stdout(&o);
    let why = "Int/logic: not calibrated; no measured workload for Ampere (compute capability 7.5)";
    assert!(out.contains(&format!("{why}\n")), "{out}");
    assert!(out.contains("FP32 ceiling: 97.6%; minimum: 90%\n"), "{out}");
    assert!(out.lines().any(|l| l == "FP32: pass"), "{out}");
}

#[test]
fn a_recorded_a10_run_is_judged_by_every_8_6_row_including_the_alu_peak() {
    let record = scratch("a10").join("cal.json");
    let o = calibrate("ga10x_a10", &["--out", record.to_str().unwrap()])
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(0), "{}{}", stdout(&o), stderr(&o));
    let r = json(&record);
    for name in ["FP32", "DRAM", "Int/logic", "Load/store", "Tensor", "L2"] {
        assert_eq!(unit(&r, name)["verdict"], "pass", "{name}");
    }
    let int = unit(&r, "Int/logic");
    assert_eq!(int["alu_peak_per_sm"], 64);
    assert_eq!(int["loads"].as_array().unwrap().len(), 4);
    let l2 = unit(&r, "L2");
    let full = l2["loads"][0]["counter_pct"].as_f64().unwrap();
    assert!((full - 61.72).abs() < 0.01, "{full}");
    assert_eq!(l2["peak_unconfirmed"], true);
    assert!((l2["ceiling_pct"].as_f64().unwrap() - 61.72).abs() < 0.01);
}

#[test]
fn a_recorded_gb205_run_passes_and_keeps_its_buffer_bytes_and_copies() {
    let record = scratch("gb205").join("cal.json");
    let o = calibrate("gb205_full", &["--out", record.to_str().unwrap()])
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(0), "{}{}", stdout(&o), stderr(&o));
    let r = json(&record);
    for name in ["FP32", "DRAM", "Int/logic", "Load/store", "Tensor", "L2"] {
        assert_eq!(unit(&r, name)["verdict"], "pass");
    }
    let lsu = unit(&r, "Load/store")["loads"].as_array().unwrap();
    for l in lsu {
        assert!(
            l["count_rates"]["sm__inst_executed_pipe_lsu.sum"].is_number(),
            "{l}"
        );
    }
    for l in unit(&r, "DRAM")["loads"].as_array().unwrap() {
        assert!(l["buffer_bytes"].as_u64().unwrap() >= 256 << 20, "{l}");
        assert!(l["passes"].as_u64().unwrap() > 0, "{l}");
    }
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
fn recordings_with_no_l1_loads_leave_l1_not_calibrated_and_say_nothing_more() {
    for name in [
        "gb205_full",
        "ga10x_a10",
        "ga100_full",
        "gh100_full",
        "ad10x_full",
    ] {
        let out = stdout(&calibrate(name, &[]).output().unwrap());
        assert!(out.contains("L1: not calibrated\n"), "{name}\n{out}");
        assert!(!out.contains("not calibrated: L1"), "{name}");
    }
}

#[test]
fn quick_says_it_is_not_a_calibration() {
    let dir = scratch("quick");
    let out_file = dir.join("q.json");
    let o = calibrate(
        "quick_fp32_fail",
        &["--quick", "--out", out_file.to_str().unwrap()],
    )
    .output()
    .unwrap();
    assert!(
        stdout(&o).contains("Calibration mode: quick; eligible for validation: false\n"),
        "{}",
        stdout(&o)
    );
    assert_eq!(json(&out_file)["quick"], true);
}

#[test]
fn the_record_goes_to_the_data_folder_by_default() {
    let data = scratch("xdg");
    let o = calibrate("full_pass", &[])
        .env("XDG_DATA_HOME", &data)
        .output()
        .unwrap();
    let folder = data.join("diescope/calibrations");
    let found = files(&folder);
    assert_eq!(found.len(), 1, "{found:?}");
    let want = format!("Calibration record: {}\n", folder.join(&found[0]).display());
    assert!(stdout(&o).ends_with(&want), "{}", stdout(&o));
}

#[test]
fn without_xdg_data_home_the_record_goes_under_home() {
    let home = scratch("home2");
    calibrate("full_pass", &[])
        .env("HOME", &home)
        .output()
        .unwrap();
    assert_eq!(
        files(&home.join(".local/share/diescope/calibrations")).len(),
        1
    );
}

#[test]
fn out_names_the_record() {
    let dir = scratch("out");
    let record = dir.join("cal.json");
    let o = calibrate("full_pass", &["--out", record.to_str().unwrap()])
        .env("XDG_DATA_HOME", dir.join("data"))
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
    assert!(record.is_file());
    assert!(!dir.join("data").exists());
}

#[test]
fn a_second_run_replaces_the_first_record_for_the_same_gpu() {
    let data = scratch("twice");
    for _ in 0..2 {
        calibrate("full_pass", &[])
            .env("XDG_DATA_HOME", &data)
            .output()
            .unwrap();
    }
    assert_eq!(files(&data.join("diescope/calibrations")).len(), 1);
}

#[test]
fn the_record_names_what_it_calibrated() {
    let record = scratch("names").join("cal.json");
    calibrate("full_pass", &["--out", record.to_str().unwrap()])
        .output()
        .unwrap();
    let r = json(&record);
    assert_eq!(
        (r["kind"].as_str(), r["schema"].as_u64()),
        (Some("calibration"), Some(7))
    );
    assert_eq!(r["gpu"]["name"], "Fake device (diescope test)");
    assert!(r["gpu"]["driver"].is_null());
    assert_eq!(r["gpu"]["unit_table"], "Ampere");
    assert_eq!(r["quick"], false);
    assert!(r["method"].is_u64());
    assert!(r["date"].as_str().unwrap().ends_with('Z'));
}

#[test]
fn the_record_holds_every_unit_with_its_recipe_and_verdict() {
    let record = scratch("units").join("cal.json");
    calibrate("full_pass", &["--out", record.to_str().unwrap()])
        .output()
        .unwrap();
    let r = json(&record);
    let names: Vec<&str> = r["units"]
        .as_array()
        .unwrap()
        .iter()
        .map(|u| u["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "Tensor",
            "FP32",
            "Int/logic",
            "Load/store",
            "L1",
            "L2",
            "DRAM"
        ]
    );
    for u in r["units"].as_array().unwrap() {
        for key in ["recipe", "verdict", "ceiling_pct", "reasons"] {
            assert!(u.get(key).is_some(), "{u}");
        }
    }
    let fp32 = unit(&r, "FP32");
    assert_eq!(fp32["verdict"], "pass");
    assert!((fp32["ceiling_pct"].as_f64().unwrap() - 97.7).abs() < 0.05);
}

#[test]
fn the_record_keeps_every_loads_numbers() {
    let record = scratch("loads").join("cal.json");
    calibrate("full_pass", &["--out", record.to_str().unwrap()])
        .output()
        .unwrap();
    let r = json(&record);
    let loads = unit(&r, "FP32")["loads"].as_array().unwrap();
    let blocks: Vec<u64> = loads
        .iter()
        .map(|l| l["blocks"].as_u64().unwrap())
        .collect();
    assert_eq!(blocks, [72, 36, 18, 1]);
    for l in loads {
        for key in ["counter_pct", "implied_pct", "clock_mhz"] {
            assert!(l[key].is_f64(), "{l}");
        }
    }
}

#[test]
fn the_record_is_written_whole_or_not_at_all() {
    let dir = scratch("whole");
    let record = dir.join("cal.json");
    std::fs::write(&record, "from an earlier run").unwrap();
    calibrate("full_inconclusive", &["--out", record.to_str().unwrap()])
        .output()
        .unwrap();
    assert_eq!(unit(&json(&record), "FP32")["verdict"], "inconclusive");
    assert_eq!(files(&dir), ["cal.json"]);
}

#[test]
fn calibrate_says_when_home_and_xdg_data_home_are_both_unset() {
    let o = calibrate("full_pass", &[])
        .env_remove("HOME")
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(2));
    assert_eq!(
        stderr(&o).trim_end(),
        "diescope: no folder for the record: HOME and XDG_DATA_HOME are unset, and --out isn't given"
    );
    assert_eq!(stdout(&o), "");
}

#[test]
fn calibrate_names_the_gpus_there_are() {
    let o = calibrate("full_pass", &["--device", "1"]).output().unwrap();
    assert_eq!(o.status.code(), Some(2));
    assert_eq!(
        stderr(&o).trim_end(),
        "diescope: no GPU 1 here; GPUs are numbered 0 to 0"
    );
}

#[test]
fn calibrate_takes_no_command_to_run() {
    let o = calibrate("full_pass", &["--", "sleep", "1"])
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(2));
    assert_eq!(
        stderr(&o).trim_end(),
        "diescope: calibrate takes no command; got sleep 1"
    );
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
fn the_fake_device_runs_with_both_allow_flags_and_warns_of_nothing() {
    let out = scratch("allow").join("cal.json");
    let o = calibrate(
        "full_pass",
        &[
            "--allow-no-fan",
            "--allow-vm",
            "--out",
            out.to_str().unwrap(),
        ],
    )
    .output()
    .unwrap();
    assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
    assert!(!stderr(&o).contains("--allow-"));
    assert!(out.exists());
}

#[test]
fn an_a100_recording_replays_on_the_ga100_table_and_judges_the_sm_sourced_sectors() {
    let record = scratch("ga100-replay").join("cal.json");
    let out = calibrate("ga100_full", &["--out", record.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}{}", stdout(&out), stderr(&out));
    let r = json(&record);
    assert_eq!(r["gpu"]["unit_table"], "Ampere GA100");
    for name in ["FP32", "DRAM", "Int/logic", "Load/store", "Tensor", "L2"] {
        assert_eq!(unit(&r, name)["verdict"], "pass", "{name}");
    }
    let l2 = unit(&r, "L2");
    assert_eq!(
        l2["recipe"]["metric"],
        "lts__t_sectors.avg.pct_of_peak_sustained_elapsed"
    );
    let peak = "lts__t_sectors_srcunit_tex.sum.peak_sustained_elapsed";
    for l in l2["loads"].as_array().unwrap() {
        assert!(l["count_rates"][peak].is_number(), "{l}");
        let implied = l["implied_peak_over_elapsed"].as_f64().unwrap();
        assert!((implied - 1.0).abs() < 0.001, "{l}");
    }
}

#[test]
fn an_l40s_recording_replays_on_the_ada_table_with_every_unit_passing() {
    let record = scratch("ad10x-replay").join("cal.json");
    let out = calibrate("ad10x_full", &["--out", record.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}{}", stdout(&out), stderr(&out));
    let r = json(&record);
    assert_eq!(r["gpu"]["unit_table"], "Ada");
    for name in ["FP32", "DRAM", "Int/logic", "Load/store", "Tensor", "L2"] {
        assert_eq!(unit(&r, name)["verdict"], "pass", "{name}");
    }
    assert_eq!(unit(&r, "Int/logic")["alu_peak_per_sm"], 64);
    let tensor = unit(&r, "Tensor");
    let v2 = "sm__pipe_tensor_cycles_active_realtime_v2.sum";
    for l in tensor["loads"].as_array().unwrap() {
        assert!(l["count_rates"][v2].is_number(), "{l}");
    }
}

#[test]
fn an_h100_recording_replays_with_every_unit_passing() {
    let record = scratch("gh100-replay").join("cal.json");
    let out = calibrate("gh100_full", &["--out", record.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}{}", stdout(&out), stderr(&out));
    let r = json(&record);
    for name in ["FP32", "DRAM", "Int/logic", "Load/store", "Tensor", "L2"] {
        assert_eq!(unit(&r, name)["verdict"], "pass", "{name}");
    }
    let checks = unit(&r, "Tensor")["checks"].to_string();
    assert!(checks.contains("loads under 28 SMs left out"), "{checks}");
}

#[test]
fn every_full_recording_replays_validated_with_the_l2_peak_unconfirmed() {
    for name in [
        "gb205_full",
        "ga10x_a10",
        "ga100_full",
        "gh100_full",
        "ad10x_full",
    ] {
        let record = scratch(&format!("label-{name}")).join("cal.json");
        let out = calibrate(name, &["--out", record.to_str().unwrap()])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{name}: {}{}",
            stdout(&out),
            stderr(&out)
        );
        let r = json(&record);
        for unit_name in ["FP32", "DRAM", "Int/logic", "Load/store", "Tensor", "L2"] {
            assert_eq!(unit(&r, unit_name)["verdict"], "pass", "{name} {unit_name}");
        }
        assert_eq!(unit(&r, "L1")["verdict"], "not_calibrated", "{name}");
        assert_eq!(
            unit(&r, "L1")["loads"].as_array().unwrap().len(),
            0,
            "{name}"
        );
        assert_eq!(unit(&r, "L2")["peak_unconfirmed"], true, "{name}");
        assert!(
            unit(&r, "Tensor").get("peak_unconfirmed").is_none(),
            "{name}"
        );
        let text = stdout(&out);
        assert!(
            !text.contains("a starting value copied from Blackwell"),
            "{name}"
        );
        let head = "Calibration mode: full; eligible for validation: true; L2 peak unconfirmed\n";
        assert!(text.contains(head), "{name}\n{text}");
    }
}

#[test]
fn every_full_recording_replays_on_its_own_familys_unit_table() {
    for (name, table) in [
        ("gb205_full", "Blackwell"),
        ("ga10x_a10", "Ampere"),
        ("ga100_full", "Ampere GA100"),
        ("gh100_full", "Hopper"),
        ("ad10x_full", "Ada"),
        ("gb205_loads_as_7_5", "Ampere"),
    ] {
        let record = scratch(&format!("table-{name}")).join("cal.json");
        let o = calibrate(name, &["--out", record.to_str().unwrap()])
            .output()
            .unwrap();
        assert!(o.status.success(), "{name}: {}{}", stdout(&o), stderr(&o));
        assert_eq!(json(&record)["gpu"]["unit_table"], table, "{name}");
    }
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

#[test]
fn the_acceptance_command_replays_a_recording_by_path_with_no_other_variable() {
    let out = Command::new(env!("CARGO_BIN_EXE_diescope"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .arg("calibrate")
        .args([
            "--out",
            scratch("accept").join("cal.json").to_str().unwrap(),
        ])
        .env(
            "DIESCOPE_CALIBRATE_RECORDING",
            "src/calibrate/testdata/ga100_full",
        )
        .env_remove("DIESCOPE_TEST")
        .env_remove("XDG_DATA_HOME")
        .env("HOME", scratch("home"))
        .output()
        .unwrap();
    assert!(out.status.success(), "{}{}", stdout(&out), stderr(&out));
    assert!(stdout(&out).contains("Calibration mode: full; eligible for validation: true"));
}

#[test]
fn the_l2_record_names_the_table_recipe_and_the_counter_the_judge_read() {
    for (name, sectors, scale) in [
        ("ga100_full", "lts__t_sectors_srcunit_tex.sum", 1.0),
        ("ga10x_a10", "lts__t_sectors.sum", 0.5),
    ] {
        let record = scratch(&format!("cal-recipe-{name}")).join("cal.json");
        let o = calibrate(name, &["--out", record.to_str().unwrap()])
            .output()
            .unwrap();
        assert!(o.status.success(), "{name}: {}{}", stdout(&o), stderr(&o));
        let l2 = unit(&json(&record), "L2").clone();
        assert_eq!(
            l2["recipe"]["metric"], "lts__t_sectors.avg.pct_of_peak_sustained_elapsed",
            "{name}"
        );
        assert_eq!(l2["calibrated_recipe"]["sectors"], sectors, "{name}");
        assert_eq!(l2["calibrated_recipe"]["scale"], scale, "{name}");
        assert!(
            stdout(&o).contains("eligible for validation: true"),
            "{name}"
        );
    }
}

fn replay_gb100(cc: [u32; 2]) -> (Output, PathBuf) {
    let mut r = json(Path::new("src/calibrate/testdata/gb100_synthetic.json"));
    r["compute_capability"] = serde_json::json!(cc);
    let dir = scratch(&format!("gb100-{}-{}", cc[0], cc[1]));
    let recording = dir.join("recording.json");
    std::fs::write(&recording, r.to_string()).unwrap();
    let record = dir.join("cal.json");
    let o = Command::new(env!("CARGO_BIN_EXE_diescope"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args(["calibrate", "--out", record.to_str().unwrap()])
        .env("DIESCOPE_CALIBRATE_RECORDING", &recording)
        .env_remove("DIESCOPE_TEST")
        .env_remove("XDG_DATA_HOME")
        .env("HOME", scratch("home"))
        .output()
        .unwrap();
    (o, record)
}

#[test]
fn a_synthetic_gb100_recording_is_accepted_and_each_unit_is_judged() {
    for cc in [[10, 0], [10, 3]] {
        let (o, record) = replay_gb100(cc);
        assert!(
            matches!(o.status.code(), Some(0 | 1)),
            "{cc:?}: {}{}",
            stdout(&o),
            stderr(&o)
        );
        let r = json(&record);
        assert_eq!(r["gpu"]["unit_table"], "Blackwell GB100", "{cc:?}");
        for name in ["FP32", "DRAM", "Int/logic", "Load/store", "Tensor", "L2"] {
            assert_ne!(unit(&r, name)["verdict"], "not_calibrated", "{cc:?} {name}");
        }
        assert_eq!(
            unit(&r, "L2")["calibrated_recipe"]["sectors"],
            "lts__t_sectors_srcunit_tex.sum",
            "{cc:?}"
        );
    }
}

#[test]
fn a_7_5_recording_still_skips_every_unit_without_a_row() {
    let o = calibrate("gb205_loads_as_7_5", &[]).output().unwrap();
    let out = stdout(&o);
    for unit in ["Int/logic", "Load/store", "Tensor", "L2"] {
        let why = format!(
            "{unit}: not calibrated; no measured workload for Ampere (compute capability 7.5)"
        );
        assert!(out.contains(&why), "{unit}\n{out}");
    }
}

#[test]
fn a_turing_recording_is_refused_and_writes_no_record() {
    let mut r = json(Path::new("src/calibrate/testdata/gb205_loads_as_7_5.json"));
    r["architecture"] = serde_json::json!("Turing");
    r["chip"] = serde_json::json!("TU104");
    let dir = scratch("turing");
    let recording = dir.join("recording.json");
    std::fs::write(&recording, r.to_string()).unwrap();
    let record = dir.join("cal.json");
    let _ = std::fs::remove_file(&record);
    let o = Command::new(env!("CARGO_BIN_EXE_diescope"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args(["calibrate", "--out", record.to_str().unwrap()])
        .env("DIESCOPE_CALIBRATE_RECORDING", &recording)
        .env_remove("DIESCOPE_TEST")
        .env("HOME", scratch("home"))
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(2), "{}", stdout(&o));
    assert!(
        stderr(&o).contains("calibrate has no workloads for Turing"),
        "{}",
        stderr(&o)
    );
    assert_eq!(stdout(&o), "");
    assert!(!record.exists());
}

#[test]
fn a_gb100_replay_says_its_starting_rows_are_copied_not_measured() {
    let (o, _) = replay_gb100([10, 0]);
    let out = stdout(&o);
    let copied = "a starting value copied from Hopper, not yet measured on this chip";
    assert!(
        out.lines()
            .any(|l| l.starts_with("L2: pass") && l.contains("ceiling 60, ") && l.contains(copied)),
        "{out}"
    );
    assert!(
        out.contains(&format!(
            "L2 ceiling: 80.7%; minimum: 60% ({copied}; peak unconfirmed)"
        )),
        "{out}"
    );
    assert!(!out.contains("set from the run"), "{out}");
    assert!(
        out.lines()
            .any(|l| l.starts_with("Load/store: pass (a starting value copied from Hopper")),
        "{out}"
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
        "ad10x_full",
        "ad10x_full_l1",
        "full_inconclusive",
        "full_pass",
        "ga100_full",
        "ga100_full_l1",
        "ga102_rtx3090_full",
        "ga10x_a10",
        "ga10x_a10_full_l1",
        "ga10x_a10_l1",
        "gb100_synthetic",
        "gb110_b300",
        "gb110_b300_l1",
        "gb202_rtx5090_full",
        "gb205_full",
        "gb205_full_l1",
        "gb205_l1",
        "gb205_loads_as_7_5",
        "gb205_loads_as_ada",
        "gh100_full",
        "gh100_full_l1",
        "quick_fp32_fail",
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
        got.push((recording, common::fnv(text.as_bytes())));
    }
    let want = vec![
        ("ad102_rtx4090_full", 2718323561711366054),
        ("ad10x_full", 10142184119557899926),
        ("ad10x_full_l1", 3610803057607884354),
        ("full_inconclusive", 4136820551180735391),
        ("full_pass", 17763108641978806591),
        ("ga100_full", 16268963917888327695),
        ("ga100_full_l1", 7443211426052254851),
        ("ga102_rtx3090_full", 17572279357839301805),
        ("ga10x_a10", 1759717504271133790),
        ("ga10x_a10_full_l1", 791090548771360831),
        ("ga10x_a10_l1", 10507967944087512719),
        ("gb100_synthetic", 9097946924292133597),
        ("gb110_b300", 14300977339334438046),
        ("gb110_b300_l1", 14694544357509412760),
        ("gb202_rtx5090_full", 1357251132050940840),
        ("gb205_full", 7925751953987240441),
        ("gb205_full_l1", 700967975425558463),
        ("gb205_l1", 6220854355512357367),
        ("gb205_loads_as_7_5", 982320535301350728),
        ("gb205_loads_as_ada", 4857983273283882428),
        ("gh100_full", 10489361911701780738),
        ("gh100_full_l1", 6135334206906346740),
        ("quick_fp32_fail", 14291912975919459541),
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

#[test]
fn the_mi300x_recording_replays_its_recorded_verdicts_by_the_gfx942_table() {
    let out = scratch("mi300x").join("m.json");
    let o = calibrate("mi300x_full", &["--out", out.to_str().unwrap()])
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
    let text = stdout(&o);
    let first = text.lines().next().unwrap();
    assert_eq!(
        first,
        "Calibration mode: full; eligible for validation: true; Vector (FP32, int), HBM peak unconfirmed"
    );
    let line = |n: &str| {
        text.lines()
            .find(|l| l.starts_with(&format!("{n}: ")))
            .unwrap_or_else(|| panic!("{n}\n{text}"))
            .to_string()
    };
    assert!(line("Matrix").starts_with("Matrix: inconclusive (a starting value"));
    assert!(line("Vector (FP32, int)").starts_with(
        "Vector (FP32, int): pass 100.1% (ceiling 95, set from the run; peak unconfirmed)"
    ));
    assert!(line("L2").starts_with("L2: fail 43.7% (ceiling 60, a starting value"));
    assert_eq!(line("LDS"), "LDS: pass");
    assert!(
        line("HBM").starts_with("HBM: pass 72.8% (ceiling 70, set from the run; peak unconfirmed)")
    );
    for coverage in ["304 CUs: 97.1%", "152 CUs: 98.1%", "76 CUs: 98.9%"] {
        let want = format!("  Matrix block coverage at {coverage}; minimum: 99%");
        assert!(text.lines().any(|l| l == want), "{want}\n{text}");
    }
    let record = json(&out);
    assert_eq!(record["gpu"]["unit_table"], "gfx942");
    assert!(record.get("compute_capability").is_none());
    assert!(record.get("fp32_lanes_per_sm").is_none());
    assert_eq!(record["sms"], 304);
    let names: Vec<&str> = record["units"]
        .as_array()
        .unwrap()
        .iter()
        .map(|u| u["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["Matrix", "Vector (FP32, int)", "L2", "LDS", "HBM"]);
    for (name, verdict, unconfirmed) in [
        ("Matrix", "inconclusive", false),
        ("Vector (FP32, int)", "pass", true),
        ("L2", "fail", true),
        ("LDS", "pass", false),
        ("HBM", "pass", true),
    ] {
        let u = unit(&record, name);
        assert_eq!(u["verdict"], verdict, "{name}");
        assert_eq!(
            u["peak_unconfirmed"].as_bool().unwrap_or(false),
            unconfirmed,
            "{name}"
        );
    }
}

#[test]
fn a_recording_with_neither_a_compute_capability_nor_a_table_is_refused() {
    let dir = scratch("neither");
    let path = dir.join("r.json");
    let mut v = json(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src/calibrate/testdata/mi300x_full.json"),
    );
    v.as_object_mut().unwrap().remove("table");
    std::fs::write(&path, v.to_string()).unwrap();
    let o = calibrate(path.to_str().unwrap(), &[]).output().unwrap();
    assert_eq!(o.status.code(), Some(2), "{}", stdout(&o));
    assert!(
        stderr(&o).contains("the recording has no compute_capability"),
        "{}",
        stderr(&o)
    );
}

#[test]
fn the_hbm_record_carries_the_peaks_the_judge_compared() {
    let dir = scratch("mi300x-hbm");
    let mut v = json(&std::path::PathBuf::from(format!(
        "{}/src/calibrate/testdata/mi300x_full.json",
        env!("CARGO_MANIFEST_DIR")
    )));
    v["hbm_loads"][3]["counter_pct"] = 0.90.into();
    let rec = dir.join("rec.json");
    std::fs::write(&rec, v.to_string()).unwrap();
    let out = dir.join("m.json");
    let o = calibrate(rec.to_str().unwrap(), &["--out", out.to_str().unwrap()])
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(1), "{}{}", stdout(&o), stderr(&o));
    let record = json(&out);
    let hbm = record["units"]
        .as_array()
        .unwrap()
        .iter()
        .find(|u| u["name"] == "HBM")
        .unwrap();
    let peaks: Vec<f64> = hbm["loads"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["implied_peak_bytes_per_s"].as_f64().unwrap())
        .collect();
    let spread = (peaks.iter().cloned().fold(0.0, f64::max)
        - peaks.iter().cloned().fold(f64::INFINITY, f64::min))
        / peaks.iter().cloned().fold(0.0, f64::max);
    assert!(spread < 0.001, "{peaks:?}");
    assert!(hbm["checks"].as_array().unwrap().iter().any(|c| c
        .as_str()
        .unwrap()
        .starts_with("HBM implied peak spread: 0.0")));
}

/// The Mac check replayed over the folder `diescope calibrate` left on an M4 Max (lando,
/// 2026-12-05): the Apple module compiles into the binary on macOS only.
#[cfg(target_os = "macos")]
#[test]
fn the_mac_check_judges_the_recorded_lando_run_and_writes_its_record() {
    let proof = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/testdata/m4max_cal_proof");
    let out = scratch("mac").join("cal");
    let recording = format!("apple:{}", proof.display());
    let o = calibrate(&recording, &["--out", out.to_str().unwrap()])
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
    let text = stdout(&o);
    for check in [
        "fp32       pass",
        "edge       pass",
        "copy_2048  reported",
        "memory     pass",
    ] {
        assert!(text.lines().any(|l| l.starts_with(check)), "{text}");
    }
    let record = json(&out.join("calibration.json"));
    for name in ["FP32", "External memory"] {
        let u = unit(&record, name);
        assert_eq!(u["verdict"], "pass", "{u}");
        assert_eq!(u["peak_unconfirmed"], true, "{u}");
    }
    assert_eq!(record["known_load"]["step"]["result"], "pass");
}
