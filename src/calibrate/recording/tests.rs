use super::*;
use crate::calibrate::judge::Verdict;
use serde_json::Value;

const GB205: &str = include_str!("../testdata/gb205_full.json");
const GA100: &str = include_str!("../testdata/ga100_full.json");
const GH100: &str = include_str!("../testdata/gh100_full.json");

/// The GB205 recording with `key` removed.
fn without(key: &str) -> String {
    let mut v: Value = serde_json::from_str(GB205).unwrap();
    v.as_object_mut().unwrap().remove(key);
    v.to_string()
}

fn error_of(text: &str) -> String {
    format!(
        "{:#}",
        parse(text)
            .unwrap()
            .runs("Ampere", crate::calibrate::judge::FIRST_VERSION)
            .err()
            .expect("an error")
    )
}

#[test]
fn a_recording_with_every_key_judges_each_unit() {
    let runs = parse(GB205)
        .unwrap()
        .runs("Ampere", crate::calibrate::judge::FIRST_VERSION)
        .unwrap();
    let units: Vec<&str> = runs.iter().map(|r| r.unit).collect();
    assert_eq!(
        units,
        ["FP32", "DRAM", "Int/logic", "Load/store", "Tensor", "L2"]
    );
    assert!(runs.iter().all(|r| r.judged.verdict == Verdict::Pass));
}

#[test]
fn an_a100_recording_passes_all_six_units_on_its_rows() {
    let runs = parse(GA100)
        .unwrap()
        .runs("Ampere", crate::calibrate::judge::FIRST_VERSION)
        .unwrap();
    assert_eq!(runs.len(), 6);
    for r in &runs {
        assert_eq!(
            r.judged.verdict,
            Verdict::Pass,
            "{}: {:?}",
            r.unit,
            r.judged.reasons
        );
    }
}

#[test]
fn a_recording_without_int_loads_leaves_that_unit_out() {
    let runs = parse(&without("int_loads"))
        .unwrap()
        .runs("Ampere", crate::calibrate::judge::FIRST_VERSION)
        .unwrap();
    let units: Vec<&str> = runs.iter().map(|r| r.unit).collect();
    assert_eq!(units, ["FP32", "DRAM", "Load/store", "Tensor", "L2"]);
}

#[test]
fn a_recording_without_lsu_loads_leaves_that_unit_out() {
    let runs = parse(&without("lsu_loads"))
        .unwrap()
        .runs("Ampere", crate::calibrate::judge::FIRST_VERSION)
        .unwrap();
    let units: Vec<&str> = runs.iter().map(|r| r.unit).collect();
    assert_eq!(units, ["FP32", "DRAM", "Int/logic", "Tensor", "L2"]);
}

#[test]
fn a_recording_without_tensor_loads_leaves_that_unit_out() {
    let runs = parse(&without("tensor_loads"))
        .unwrap()
        .runs("Ampere", crate::calibrate::judge::FIRST_VERSION)
        .unwrap();
    let units: Vec<&str> = runs.iter().map(|r| r.unit).collect();
    assert_eq!(units, ["FP32", "DRAM", "Int/logic", "Load/store", "L2"]);
}

#[test]
fn a_recording_without_l1_loads_leaves_that_unit_out() {
    let runs = parse(&without("l1_loads"))
        .unwrap()
        .runs("Ampere", crate::calibrate::judge::FIRST_VERSION)
        .unwrap();
    let units: Vec<&str> = runs.iter().map(|r| r.unit).collect();
    assert_eq!(
        units,
        ["FP32", "DRAM", "Int/logic", "Load/store", "Tensor", "L2"]
    );
}

#[test]
fn a_recording_without_l2_loads_leaves_that_unit_out() {
    let runs = parse(&without("l2_loads"))
        .unwrap()
        .runs("Ampere", crate::calibrate::judge::FIRST_VERSION)
        .unwrap();
    let units: Vec<&str> = runs.iter().map(|r| r.unit).collect();
    assert_eq!(units, ["FP32", "DRAM", "Int/logic", "Load/store", "Tensor"]);
}

#[test]
fn a_recording_without_fp32_loads_is_an_error_naming_the_key() {
    assert_eq!(
        error_of(&without("fp32_loads")),
        "the recording has no \"fp32_loads\""
    );
}

#[test]
fn a_recording_without_dram_loads_is_an_error_naming_the_key() {
    assert_eq!(
        error_of(&without("dram_loads")),
        "the recording has no \"dram_loads\""
    );
}

/// The GB205 recording as a GPU of compute capability `major.minor`.
fn as_cc(major: i32, minor: i32) -> Recording {
    let mut v: Value = serde_json::from_str(GB205).unwrap();
    v["compute_capability"] = serde_json::json!([major, minor]);
    parse(&v.to_string()).unwrap()
}

#[test]
fn a_12_0_recording_is_judged_by_every_row() {
    let runs = as_cc(12, 0)
        .runs("Blackwell", crate::calibrate::judge::FIRST_VERSION)
        .unwrap();
    assert!(runs.iter().all(|r| r.judged.verdict == Verdict::Pass));
}

#[test]
fn a_7_5_recording_skips_the_units_measured_elsewhere_with_the_existing_line() {
    let runs = as_cc(7, 5)
        .runs("Turing", crate::calibrate::judge::FIRST_VERSION)
        .unwrap();
    let why = "no measured workload for Turing (compute capability 7.5)";
    for r in &runs {
        match r.unit {
            "FP32" | "DRAM" => assert_eq!(r.judged.verdict, Verdict::Pass, "{}", r.unit),
            _ => {
                assert_eq!(r.judged.verdict, Verdict::NotCalibrated, "{}", r.unit);
                assert_eq!(r.judged.reasons, [why]);
                assert!(r.points.is_empty());
            }
        }
    }
}

#[test]
fn a_recording_without_a_compute_capability_is_an_error_naming_it() {
    let text = without("compute_capability");
    let e = parse(&text).err().expect("an error").to_string();
    assert!(e.contains("compute_capability"), "{e}");
}

#[test]
fn a_recording_whose_compute_capability_has_no_lane_count_is_an_error_naming_it() {
    let mut v: Value = serde_json::from_str(GB205).unwrap();
    v["compute_capability"] = serde_json::json!([6, 1]);
    let e = error_of(&v.to_string());
    assert!(e.contains("compute_capability 6.1"), "{e}");
}

fn tensor_of(text: &str) -> crate::calibrate::judge::Judged {
    let runs = parse(text)
        .unwrap()
        .runs("Hopper", crate::calibrate::judge::FIRST_VERSION)
        .unwrap();
    runs.into_iter()
        .find(|r| r.unit == "Tensor")
        .unwrap()
        .judged
}

#[test]
fn an_h100_recording_passes_every_unit_with_the_one_sm_tensor_load_left_out() {
    let runs = parse(GH100)
        .unwrap()
        .runs("Hopper", crate::calibrate::judge::FIRST_VERSION)
        .unwrap();
    assert_eq!(runs.len(), 6);
    for r in &runs {
        assert_eq!(
            r.judged.verdict,
            Verdict::Pass,
            "{}: {:?}",
            r.unit,
            r.judged.checks
        );
    }
    let tensor = tensor_of(GH100);
    let spread = tensor.checks.iter().find(|c| c.contains("spread")).unwrap();
    assert!(spread.contains("loads under 28 SMs left out"), "{spread}");
}

#[test]
fn the_one_sm_tensor_load_fails_the_spread_where_a_row_leaves_none_out() {
    let mut v: Value = serde_json::from_str(GH100).unwrap();
    v["compute_capability"] = serde_json::json!([12, 0]);
    let tensor = tensor_of(&v.to_string());
    assert_eq!(tensor.verdict, Verdict::Fail, "{:?}", tensor.checks);
    assert!(tensor.reasons.iter().any(|r| r.contains("spread")));
}

#[test]
fn a_table_the_rows_do_not_name_is_refused_naming_it() {
    let mut v: serde_json::Value =
        serde_json::from_str(include_str!("../testdata/mi300x_full.json")).unwrap();
    v["table"] = serde_json::json!("gfx90a");
    let e = parse(&v.to_string()).err().unwrap().to_string();
    assert_eq!(e, "the recording's table \"gfx90a\" has no rows");
}

#[test]
fn a_table_recording_without_a_unit_key_names_the_key() {
    let mut v: serde_json::Value =
        serde_json::from_str(include_str!("../testdata/mi300x_full.json")).unwrap();
    v.as_object_mut().unwrap().remove("hbm_loads");
    let r = parse(&v.to_string()).unwrap();
    let e = r
        .runs("gfx942", Default::default())
        .err()
        .unwrap()
        .to_string();
    assert_eq!(e, "the recording has no \"hbm_loads\"");
}
