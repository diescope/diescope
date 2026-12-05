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

#[test]
fn every_mi300x_percentage_is_the_shipped_calc_over_the_kept_inputs() {
    use crate::collect::amd::units::{values_over, COUNTERS};
    let v: Value = serde_json::from_str(include_str!("../testdata/mi300x_full.json")).unwrap();
    let cus = v["sms"].as_f64().unwrap();
    for (key, at) in [
        ("matrix_loads", 0),
        ("vector_loads", 1),
        ("l2_loads", 2),
        ("lds_loads", 3),
    ] {
        for l in v[key].as_array().unwrap() {
            let s = l["window_s"].as_f64().unwrap();
            let mut raw = vec![0.0; COUNTERS.len()];
            let clocks = l["clock_mhz"].as_f64().unwrap() * 1e6 * s * 8.0;
            raw[COUNTERS.iter().position(|n| *n == "GRBM_COUNT").unwrap()] = clocks;
            for (name, rate) in l["count_rates"].as_object().unwrap() {
                let at = COUNTERS.iter().position(|n| n == name).unwrap();
                raw[at] = rate.as_f64().unwrap() * s;
            }
            let got = values_over(&raw, cus, (s * 1e9) as u64)[at];
            let want = l["counter_pct"].as_f64().unwrap();
            assert!(
                (got - want).abs() < 1e-5,
                "{key} {}: {got} vs {want}",
                l["blocks"]
            );
        }
    }
}

#[test]
fn every_mi300x_hbm_percentage_is_the_shipped_accumulator_over_its_endpoints() {
    use crate::collect::amd::smi::accumulated;
    let v: Value = serde_json::from_str(include_str!("../testdata/mi300x_full.json")).unwrap();
    let ends = |l: &Value, key: &str| {
        let e = l[key].as_array().unwrap();
        (e[0].as_u64().unwrap() as u32, e[1].as_u64().unwrap())
    };
    let loads = v["hbm_loads"].as_array().unwrap();
    assert_eq!(loads.len(), 4);
    for l in loads {
        let got = accumulated(ends(l, "mem_acc_before"), ends(l, "mem_acc_after")).unwrap();
        let want = l["counter_pct"].as_f64().unwrap();
        assert!(
            (got - want).abs() < 5e-4,
            "{}: {got} vs {want}",
            l["blocks"]
        );
    }
}

fn mi300x_with(key: &str, value: Value) -> String {
    let mut v: Value = serde_json::from_str(include_str!("../testdata/mi300x_full.json")).unwrap();
    v[key] = value;
    v.to_string()
}

#[test]
fn a_recording_with_both_a_compute_capability_and_a_table_is_refused_naming_both() {
    let text = mi300x_with("compute_capability", serde_json::json!([9, 0]));
    let e = parse(&text).err().expect("an error").to_string();
    assert_eq!(e, "the recording has both compute_capability and table");
}

#[test]
fn an_nvidia_recording_without_lanes_is_the_missing_field_error_not_zero() {
    let e = parse(&without("fp32_lanes_per_sm"))
        .err()
        .expect("an error")
        .to_string();
    assert_eq!(e, "missing field `fp32_lanes_per_sm`");
}

#[test]
fn the_judges_count_vector_in_instructions_and_l2_in_requests() {
    use crate::calibrate::kernels::amd::AMD_WORKLOADS;
    let w = |u: &str| AMD_WORKLOADS.iter().find(|w| w.unit == u).unwrap();
    let flops = w("Vector").work(304, 0, 1).unwrap();
    assert_eq!(w("Vector").events(flops), 304.0 * 16.0 * 32.0 * 8.0);
    let bytes = w("L2").work(304, 0, 1).unwrap();
    assert_eq!(w("L2").events(bytes), 304.0 * 8192.0);
    assert_eq!(w("LDS").events(bytes), bytes);
}

#[test]
fn a_vector_load_in_instructions_not_flops_fails_the_count_check() {
    let mut v: Value = serde_json::from_str(include_str!("../testdata/mi300x_full.json")).unwrap();
    for l in v["vector_loads"].as_array_mut().unwrap() {
        let work = l["work"].as_f64().unwrap() / 128.0;
        l["work"] = work.into();
    }
    let runs = parse(&v.to_string())
        .unwrap()
        .runs("gfx942", Default::default())
        .unwrap();
    let vector = runs.iter().find(|r| r.unit == judge::amd::VECTOR).unwrap();
    assert_eq!(
        vector.judged.verdict,
        Verdict::Fail,
        "{:?}",
        vector.judged.reasons
    );
}

fn mi300x_runs(edit: impl Fn(&mut Value)) -> Vec<crate::calibrate::live::UnitRun> {
    let mut v: Value = serde_json::from_str(include_str!("../testdata/mi300x_full.json")).unwrap();
    edit(&mut v);
    parse(&v.to_string())
        .unwrap()
        .runs("gfx942", Default::default())
        .unwrap()
}

fn hbm_of(runs: &[crate::calibrate::live::UnitRun]) -> &crate::calibrate::judge::Judged {
    &runs
        .iter()
        .find(|r| r.unit == judge::hbm::UNIT)
        .unwrap()
        .judged
}

#[test]
fn a_recording_without_an_hbm_endpoint_is_inconclusive_naming_it() {
    let runs = mi300x_runs(|v| {
        let load = &mut v["hbm_loads"][1].as_object_mut().unwrap();
        load.remove("mem_acc_after");
    });
    let j = hbm_of(&runs);
    assert_eq!(j.verdict, Verdict::Inconclusive);
    assert_eq!(j.reasons, ["HBM at 152 CUs: mem_acc_after missing"]);
}

#[test]
fn an_hbm_recording_with_identical_ticks_is_inconclusive_naming_it() {
    let runs = mi300x_runs(|v| v["hbm_loads"][0]["mem_acc_after"][1] = 5_000_000.into());
    let j = hbm_of(&runs);
    assert_eq!(j.verdict, Verdict::Inconclusive);
    assert_eq!(j.reasons, ["HBM at 304 CUs: no tick between the endpoints"]);
}

#[test]
fn the_mi300x_recording_replays_every_unit_as_a_pass() {
    for r in mi300x_runs(|_| {}) {
        assert_eq!(r.judged.verdict, Verdict::Pass, "{}", r.unit);
    }
}

#[test]
fn a_recording_whose_matrix_or_lds_load_lacks_its_counts_is_inconclusive() {
    for (key, unit, count) in [
        (
            "matrix_loads",
            judge::amd::MATRIX,
            "SQ_VALU_MFMA_BUSY_CYCLES",
        ),
        ("lds_loads", judge::amd::LDS, "SQ_LDS_IDX_ACTIVE"),
    ] {
        let runs = mi300x_runs(|v| {
            v[key][0].as_object_mut().unwrap().remove("count_rates");
        });
        let j = &runs.iter().find(|r| r.unit == unit).unwrap().judged;
        assert_eq!(j.verdict, Verdict::Inconclusive, "{unit}");
        assert!(j.reasons[0].contains(count), "{:?}", j.reasons);
    }
}

#[test]
fn an_hbm_load_the_accumulator_read_nothing_on_fails_whatever_it_recorded() {
    let runs = mi300x_runs(|v| {
        let last = &mut v["hbm_loads"][3];
        last["counter_pct"] = 0.04.into();
        last["mem_acc_after"] = last["mem_acc_before"].clone();
        last["mem_acc_after"][1] = 5_002_000.into();
    });
    let j = hbm_of(&runs);
    assert_eq!(j.verdict, Verdict::Fail);
    assert!(
        j.reasons
            .iter()
            .any(|r| r.contains("0.0% while the work ran")),
        "{:?}",
        j.reasons
    );
}

#[test]
fn an_hbm_accumulator_over_100_percent_is_inconclusive_naming_it() {
    let runs = mi300x_runs(|v| v["hbm_loads"][2]["mem_acc_after"][0] = 2_000_000.into());
    let j = hbm_of(&runs);
    assert_eq!(j.verdict, Verdict::Inconclusive);
    assert_eq!(
        j.reasons,
        ["HBM at 76 CUs: the accumulator reads over 100%"]
    );
}

#[test]
fn a_recording_with_no_hbm_loads_is_inconclusive_with_nothing_measured() {
    let runs = mi300x_runs(|v| v["hbm_loads"] = serde_json::json!([]));
    let j = hbm_of(&runs);
    assert_eq!(j.verdict, Verdict::Inconclusive);
    assert_eq!(j.reasons, ["nothing was measured"]);
}

#[test]
fn the_hbm_ceiling_stated_and_saved_is_the_accumulators_not_the_stored_figure() {
    let runs = mi300x_runs(|v| {
        v["hbm_loads"][0]["mem_acc_after"][0] = 1_142_480.into();
        v["hbm_loads"][0]["counter_pct"] = 71.28.into();
    });
    let j = hbm_of(&runs);
    assert_eq!(j.verdict, Verdict::Pass, "{:?}", j.reasons);
    let ceiling = j.ceiling_pct.unwrap();
    assert!((ceiling - 71.24).abs() < 1e-9, "{ceiling}");
    assert_eq!(j.checks[0], "HBM ceiling: 71.2%; minimum: 65%");
}

#[test]
fn an_hbm_endpoint_amd_smi_marks_unavailable_is_inconclusive_naming_it() {
    let runs = mi300x_runs(|v| {
        v["hbm_loads"][0]["mem_acc_before"][0] = 4_294_967_295u32.into();
        v["hbm_loads"][0]["mem_acc_after"] = serde_json::json!([142_399, 5_002_000]);
    });
    let j = hbm_of(&runs);
    assert_eq!(j.verdict, Verdict::Inconclusive);
    assert_eq!(
        j.reasons,
        ["HBM at 304 CUs: mem_acc_before is marked unavailable"]
    );
    let runs = mi300x_runs(|v| {
        v["hbm_loads"][1]["mem_acc_after"][1] = u64::MAX.into();
    });
    assert_eq!(
        hbm_of(&runs).reasons,
        ["HBM at 152 CUs: mem_acc_after is marked unavailable"]
    );
}
