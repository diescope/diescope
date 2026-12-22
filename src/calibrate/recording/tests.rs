use super::*;
use crate::calibrate::judge::Verdict;
use serde_json::Value;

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
    let runs = mi300x_runs(|v| {
        let load = &mut v["hbm_loads"][0];
        load["mem_acc_after"][1] = load["mem_acc_before"][1].clone();
    });
    let j = hbm_of(&runs);
    assert_eq!(j.verdict, Verdict::Inconclusive);
    assert_eq!(j.reasons, ["HBM at 304 CUs: no tick between the endpoints"]);
}

#[test]
fn the_mi300x_recording_replays_the_verdicts_the_box_printed() {
    let got: Vec<(&str, Verdict)> = mi300x_runs(|_| {})
        .iter()
        .map(|r| (r.unit, r.judged.verdict))
        .collect();
    assert_eq!(
        got,
        [
            (judge::amd::MATRIX, Verdict::Inconclusive),
            (judge::amd::VECTOR, Verdict::Pass),
            (judge::amd::L2, Verdict::Fail),
            (judge::amd::LDS, Verdict::Pass),
            (judge::hbm::UNIT, Verdict::Pass),
        ]
    );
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
        let span = last["mem_acc_after"][1].as_u64().unwrap()
            - last["mem_acc_before"][1].as_u64().unwrap();
        last["mem_acc_after"] = last["mem_acc_before"].clone();
        last["mem_acc_after"][1] = (last["mem_acc_before"][1].as_u64().unwrap() + span).into();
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
    let runs = mi300x_runs(|v| {
        let load = &mut v["hbm_loads"][2];
        let before = load["mem_acc_before"][0].as_u64().unwrap();
        load["mem_acc_after"][0] = (before + 1_000_000).into();
    });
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
        let load = &mut v["hbm_loads"][0];
        let before = load["mem_acc_before"][0].as_u64().unwrap();
        load["mem_acc_after"][0] = (before + 177_772).into();
        load["counter_pct"] = 71.3.into();
    });
    let j = hbm_of(&runs);
    assert_eq!(j.verdict, Verdict::Pass, "{:?}", j.reasons);
    let ceiling = j.ceiling_pct.unwrap();
    assert!((ceiling - 177_772.0 / 2_494.0).abs() < 1e-9, "{ceiling}");
    assert_eq!(j.checks[0], "HBM ceiling: 71.3%; minimum: 70%");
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

#[test]
fn l2_weighs_a_recorded_copys_writes_at_half_a_read() {
    let run = crate::calibrate::recording::load("mi300x_full").unwrap();
    let j = &judge::amd::JUDGES[2];
    let copy = &run.loads("hbm_loads").unwrap()[0];
    let count = |k: &str| copy.count_rates[k] * copy.window_s;
    let bytes = 128.0 * count("TCP_TCC_READ_REQ") + 64.0 * count("TCP_TCC_WRITE_REQ");
    let want = format!("304 CUs: {:.2};", bytes / copy.work);
    assert_eq!(want, "304 CUs: 1.00;");
    let loads = run.loads("hbm_loads").unwrap();
    let loads: Vec<_> = loads.iter().map(|p| j.counted(p)).collect();
    let judged = (j.judge)(&loads, run.geometry(Default::default()));
    let checks = judged.checks;
    assert!(checks.iter().any(|l| l.contains(&want)), "{checks:?}");
}
