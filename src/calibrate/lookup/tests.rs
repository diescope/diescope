use super::*;
use serde_json::json;

fn want() -> Want<'static> {
    let metric = |m: &str| Some(json!({ "metric": m }));
    Want {
        name: "GPU",
        driver: Some("1.2"),
        table: "Ampere".into(),
        known: Vec::new(),
        units: vec![
            ("Tensor", "tensor".into(), metric("t")),
            ("FP32", "fp32".into(), metric("f")),
            ("DRAM", "dram".into(), metric("d")),
        ],
    }
}

fn record(quick: bool, date: &str, verdicts: [&str; 3]) -> Value {
    let unit = |key: &str, metric: &str, verdict: &str| json!({ "key": key, "recipe": { "metric": metric }, "verdict": verdict });
    json!({
        "kind": "calibration", "schema": 7, "quick": quick, "date": date,
        "gpu": { "name": "GPU", "driver": "1.2", "unit_table": "Ampere" },
        "units": [
            unit("tensor", "t", verdicts[0]),
            unit("fp32", "f", verdicts[1]),
            unit("dram", "d", verdicts[2]),
        ],
    })
}

fn folder(files: &[(&str, Value)]) -> std::path::PathBuf {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("diescope-lookup-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for (name, v) in files {
        std::fs::write(dir.join(name), v.to_string()).unwrap();
    }
    dir
}

fn note_of(files: &[(&str, Value)]) -> String {
    let dir = folder(files);
    let out = label(&dir, &want()).note;
    std::fs::remove_dir_all(dir).unwrap();
    out
}

const NC: &str = "not_calibrated";

#[test]
fn a_missing_folder_is_no_record() {
    assert_eq!(
        label(Path::new("/nonexistent/diescope"), &want()).note,
        NONE
    );
}

#[test]
fn a_full_record_with_some_passes_is_partial() {
    let r = record(false, "2026-11-01T00:00:00Z", [NC, "pass", NC]);
    assert_eq!(
        note_of(&[("a.json", r)]),
        "Calibration: partial; pass: FP32; not calibrated: Tensor, DRAM; record: a.json"
    );
}

#[test]
fn a_pass_on_a_ceiling_set_from_the_run_is_validated_with_the_peak_unconfirmed() {
    let mut r = record(false, "2026-11-01T00:00:00Z", ["pass", "pass", "pass"]);
    r["units"][1]["peak_unconfirmed"] = json!(true);
    assert_eq!(
        note_of(&[("a.json", r)]),
        "Calibration: validated, FP32 peak unconfirmed; pass: Tensor, FP32, DRAM; record: a.json"
    );
}

#[test]
fn a_flag_on_a_unit_that_did_not_pass_leaves_the_label_alone() {
    let mut r = record(false, "2026-11-01T00:00:00Z", ["pass", "fail", "pass"]);
    r["units"][1]["peak_unconfirmed"] = json!(true);
    assert!(note_of(&[("a.json", r)]).starts_with("Calibration: partial; pass: Tensor, DRAM;"));
}

#[test]
fn a_full_record_with_every_unit_passing_is_validated() {
    let r = record(false, "2026-11-01T00:00:00Z", ["pass", "pass", "pass"]);
    assert_eq!(
        note_of(&[("a.json", r)]),
        "Calibration: validated; pass: Tensor, FP32, DRAM; record: a.json"
    );
}

#[test]
fn a_quick_record_never_validates() {
    let r = record(true, "2026-11-01T00:00:00Z", ["pass", "pass", "pass"]);
    assert_eq!(
        note_of(&[("q.json", r)]),
        "Calibration: unvalidated; pass: Tensor, FP32, DRAM; record: q.json, quick"
    );
}

#[test]
fn verdict_groups_come_in_the_order_pass_fail_inconclusive_not_calibrated() {
    let r = record(
        false,
        "2026-11-01T00:00:00Z",
        ["inconclusive", "fail", "pass"],
    );
    assert_eq!(
        note_of(&[("a.json", r)]),
        "Calibration: partial; pass: DRAM; fail: FP32; inconclusive: Tensor; record: a.json"
    );
}

#[test]
fn a_record_with_no_pass_is_unvalidated() {
    let r = record(false, "2026-11-01T00:00:00Z", [NC, "inconclusive", NC]);
    assert!(note_of(&[("i.json", r)]).starts_with("Calibration: unvalidated; inconclusive: FP32;"));
}

#[test]
fn a_record_for_another_setup_is_passed_over() {
    let day = "2026-11-01T00:00:00Z";
    let mut name = record(false, day, [NC, "pass", NC]);
    name["gpu"]["name"] = json!("NVIDIA A10");
    let mut driver = record(false, day, [NC, "pass", NC]);
    driver["gpu"]["driver"] = Value::Null;
    let mut table = record(false, day, [NC, "pass", NC]);
    table["gpu"]["unit_table"] = json!("Ada");
    let mut schema = record(false, day, [NC, "pass", NC]);
    schema["schema"] = json!(3);
    let mut kind = record(false, day, [NC, "pass", NC]);
    kind["kind"] = json!("report");
    let mut recipe = record(false, day, [NC, "pass", NC]);
    recipe["units"][1]["recipe"] = json!({ "metric": "other" });
    for (n, r) in [name, driver, table, schema, kind, recipe]
        .into_iter()
        .enumerate()
    {
        assert_eq!(note_of(&[("x.json", r)]), NONE, "case {n}");
    }
}

#[test]
fn another_recipe_on_a_unit_never_checked_does_not_stop_a_fit() {
    let mut r = record(false, "2026-11-01T00:00:00Z", [NC, "pass", NC]);
    r["units"][0]["recipe"] = json!({ "metric": "other" });
    assert!(note_of(&[("a.json", r)]).starts_with("Calibration: partial"));
}

#[test]
fn a_full_record_wins_over_a_newer_quick_one() {
    let full = record(false, "2026-11-01T00:00:00Z", [NC, "pass", NC]);
    let quick = record(true, "2026-11-02T00:00:00Z", [NC, "pass", NC]);
    let out = note_of(&[("full.json", full), ("quick.json", quick)]);
    assert!(out.ends_with("record: full.json"), "{out}");
}

#[test]
fn the_newest_full_record_wins_whatever_its_name() {
    let old = record(false, "2026-11-01T00:00:00Z", [NC, "pass", NC]);
    let new = record(false, "2026-11-02T00:00:00Z", [NC, "pass", NC]);
    let out = note_of(&[("z-old.json", old), ("a-new.json", new)]);
    assert!(out.ends_with("record: a-new.json"), "{out}");
}

#[test]
fn files_it_must_not_read_are_passed_over() {
    let r = record(false, "2026-11-01T00:00:00Z", [NC, "pass", NC]);
    let dir = folder(&[("real.json", r.clone()), ("a.txt", r.clone())]);
    std::fs::write(dir.join("junk.json"), "not json").unwrap();
    std::os::unix::fs::symlink(dir.join("real.json"), dir.join("link.json")).unwrap();
    std::fs::rename(dir.join("real.json"), dir.join("elsewhere")).unwrap();
    let out = label(&dir, &want()).note;
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(out, NONE);
}

#[test]
fn a_file_over_16_mb_is_passed_over() {
    let r = record(false, "2026-11-01T00:00:00Z", [NC, "pass", NC]).to_string();
    let dir = folder(&[]);
    let padded = format!("{r}{}", " ".repeat(MAX_FILE_BYTES as usize));
    std::fs::write(dir.join("big.json"), padded).unwrap();
    let out = label(&dir, &want()).note;
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(out, NONE);
}

#[test]
fn a_record_with_an_unknown_verdict_is_passed_over_for_an_older_valid_one() {
    let old = record(false, "2026-11-01T00:00:00Z", [NC, "pass", NC]);
    let new = record(false, "2026-11-02T00:00:00Z", [NC, "passed", NC]);
    let out = note_of(&[("old.json", old), ("new.json", new)]);
    assert!(out.ends_with("record: old.json"), "{out}");
}

#[cfg(target_os = "linux")]
#[test]
fn a_file_name_that_is_not_utf8_is_still_read() {
    use std::os::unix::ffi::OsStringExt;
    let dir = folder(&[]);
    let name = OsString::from_vec(b"r\xff.json".to_vec());
    let r = record(false, "2026-11-01T00:00:00Z", [NC, "pass", NC]);
    std::fs::write(dir.join(name), r.to_string()).unwrap();
    let out = label(&dir, &want()).note;
    std::fs::remove_dir_all(dir).unwrap();
    assert!(out.starts_with("Calibration: partial"), "{out}");
    assert!(out.ends_with("record: r\u{fffd}.json"), "{out}");
}

#[test]
fn a_calibrated_recipe_beside_the_recipe_leaves_the_label_alone() {
    let mut r = record(false, "2026-11-01T00:00:00Z", ["pass", "pass", "pass"]);
    r["units"][2]["calibrated_recipe"] = json!({ "sectors": "s", "peak": "p", "scale": 0.5 });
    assert!(note_of(&[("r.json", r)]).starts_with("Calibration: validated"));
}

fn with_l1(verdict: Option<&str>) -> String {
    let mut w = want();
    w.units
        .push(("L1", "l1".into(), Some(json!({ "metric": "l" }))));
    let mut r = record(false, "2026-11-01T00:00:00Z", ["pass", "pass", "pass"]);
    if let Some(v) = verdict {
        let unit = json!({ "key": "l1", "recipe": { "metric": "l" }, "verdict": v });
        r["units"].as_array_mut().unwrap().push(unit);
    }
    let dir = folder(&[("a.json", r)]);
    let out = label(&dir, &w).note;
    std::fs::remove_dir_all(dir).unwrap();
    out
}

#[test]
fn a_record_with_no_l1_verdict_keeps_its_label_without_l1() {
    assert_eq!(
        with_l1(None),
        "Calibration: validated; pass: Tensor, FP32, DRAM; record: a.json"
    );
}

#[test]
fn a_record_with_an_l1_verdict_lists_l1_with_the_other_units() {
    assert_eq!(
        with_l1(Some("pass")),
        "Calibration: validated; pass: Tensor, FP32, DRAM, L1; record: a.json"
    );
    assert_eq!(
        with_l1(Some("fail")),
        "Calibration: partial; pass: Tensor, FP32, DRAM; fail: L1; record: a.json"
    );
}

/// The label of the record `calibrate` builds from recording `name` on table `key`.
fn label_of_recording(name: &str, key: &str) -> String {
    use crate::calibrate::record::{build, GpuInfo, Input};
    let table = crate::collect::nvidia::units::table_by_key(Some(key)).unwrap();
    let layout = table.layout();
    let tensor = table.tensor_counts();
    let r = crate::calibrate::recording::load(name).unwrap();
    let gpu = GpuInfo {
        name: "GPU".into(),
        driver: Some("1.2".into()),
        chip: r.chip.clone(),
        unit_table: key.into(),
    };
    let input = Input {
        gpu,
        layout: &layout,
        quick: false,
        steps: crate::calibrate::rig::FULL,
        geometry: r.geometry(tensor),
        runs: r.runs(key, tensor).unwrap(),
        heat_limit: None,
    };
    let record = serde_json::to_value(build(input, 1_764_900_000)).unwrap();
    let units = layout.chip_units.iter().enumerate().map(|(i, name)| {
        let recipe = crate::run::recipe_json(layout.unit_info[i].recipe.as_ref().unwrap());
        (*name, layout.key(name), Some(recipe))
    });
    let w = Want {
        name: "GPU",
        driver: Some("1.2"),
        table: key.into(),
        known: Vec::new(),
        units: units.collect(),
    };
    let dir = folder(&[("a.json", record)]);
    let note = label(&dir, &w).note;
    std::fs::remove_dir_all(dir).unwrap();
    note
}

#[test]
fn the_record_calibrate_writes_for_the_seven_unit_gb205_run_reads_validated_with_l1() {
    assert_eq!(
        label_of_recording("gb205_full_l1", "Blackwell"),
        "Calibration: validated, L2 peak unconfirmed; pass: Tensor, FP32, Int/logic, \
         Load/store, L1, L2, DRAM; record: a.json"
    );
}

#[test]
fn the_record_with_no_l1_verdict_keeps_its_label_and_never_says_not_calibrated() {
    let note = label_of_recording("ga10x_a10_l1", "Ampere");
    assert_eq!(
        note,
        "Calibration: validated, L2 peak unconfirmed; pass: Tensor, FP32, Int/logic, \
         Load/store, L2, DRAM; record: a.json"
    );
    assert!(!note.contains("not calibrated"), "{note}");
}

#[test]
fn the_record_of_the_b300_run_names_its_two_failing_units() {
    let note = label_of_recording("gb110_b300", "Blackwell GB100");
    assert_eq!(
        note,
        "Calibration: partial; pass: FP32, Int/logic, Load/store, L2; fail: Tensor, DRAM; \
         record: a.json"
    );
    assert!(!note.contains("not calibrated"), "{note}");
}

#[test]
fn the_record_of_the_b300_l1_run_lists_l1_among_its_passes() {
    let note = label_of_recording("gb110_b300_l1", "Blackwell GB100");
    assert_eq!(
        note,
        "Calibration: partial; pass: FP32, Int/logic, Load/store, L1, L2; fail: Tensor, DRAM; \
         record: a.json"
    );
}

#[test]
fn the_record_of_the_l40s_l1_run_lists_l1_among_its_passes() {
    assert_eq!(
        label_of_recording("ad10x_full_l1", "Ada"),
        "Calibration: validated, L2 peak unconfirmed; pass: Tensor, FP32, Int/logic, \
         Load/store, L1, L2, DRAM; record: a.json"
    );
}

#[test]
fn the_record_of_the_a100_l1_run_lists_l1_among_its_passes() {
    assert_eq!(
        label_of_recording("ga100_full_l1", "Ampere GA100"),
        "Calibration: validated, L2 peak unconfirmed; pass: Tensor, FP32, Int/logic, \
         Load/store, L1, L2, DRAM; record: a.json"
    );
}

#[test]
fn the_record_of_the_h100_l1_run_lists_l1_among_its_passes() {
    assert_eq!(
        label_of_recording("gh100_full_l1", "Hopper"),
        "Calibration: validated, L2 peak unconfirmed; pass: Tensor, FP32, Int/logic, \
         Load/store, L1, L2, DRAM; record: a.json"
    );
}

#[test]
fn the_record_of_the_a10_l1_run_lists_l1_among_its_passes() {
    assert_eq!(
        label_of_recording("ga10x_a10_full_l1", "Ampere"),
        "Calibration: validated, L2 peak unconfirmed; pass: Tensor, FP32, Int/logic, \
         Load/store, L1, L2, DRAM; record: a.json"
    );
}

/// The record `calibrate` builds from the gfx942 recording, with the layout `run` measures
/// an MI300X by, whose units have no recipe.
fn mi300x_note(edit: impl FnOnce(&mut Value)) -> String {
    use crate::calibrate::record::{build, GpuInfo, Input};
    let layout = crate::collect::amd::units::layout_for(Some("gfx942"), "AMD Instinct MI300X");
    let r = crate::calibrate::recording::load("mi300x_full").unwrap();
    let gpu = GpuInfo {
        name: "AMD Instinct MI300X".into(),
        driver: Some("6.14.14".into()),
        chip: r.chip.clone(),
        unit_table: "gfx942".into(),
    };
    let tensor = Default::default();
    let input = Input {
        gpu,
        layout: &layout,
        quick: false,
        steps: crate::calibrate::rig::FULL,
        geometry: r.geometry(tensor),
        runs: r.runs("gfx942", tensor).unwrap(),
        heat_limit: None,
    };
    let mut record = serde_json::to_value(build(input, 1_764_900_000)).unwrap();
    edit(&mut record);
    let id = Identity {
        index: 0,
        name: "AMD Instinct MI300X".into(),
        pci_bus_id: "0000:05:00.0".into(),
        driver: Some("6.14.14".into()),
        architecture: Some("gfx942".into()),
        compute_capability: None,
        memory_peak: None,
    };
    let dir = folder(&[("m.json", record)]);
    let note = found_in(&dir, &id, &layout).note;
    std::fs::remove_dir_all(dir).unwrap();
    note
}

const M4_INFO: &str = include_str!("../../collect/apple/testdata/m4max_counter_info.xml");

fn recorded_layout(info: &str, family: &str, chip: &str, cores: u32) -> Layout {
    let counters = crate::collect::apple::xctrace_parse::counters(info.as_bytes()).unwrap();
    let names: Vec<String> = counters.iter().map(|c| c.name.clone()).collect();
    crate::collect::apple::units::layout_for(&names, Some(family), Some(chip), Some(cores))
        .unwrap()
        .0
}

#[test]
fn a_recorded_mac_calibration_reads_validated_with_the_peak_unconfirmed() {
    let done = crate::collect::apple::calibrate::tests::recorded_done();
    let record =
        serde_json::to_value(super::super::record::build_apple(&done, 1_760_205_065)).unwrap();
    assert_eq!(record["gpu"]["unit_table"], "xctrace");
    let id = Identity {
        index: 0,
        name: done.gpu.name.clone(),
        pci_bus_id: String::new(),
        driver: done.gpu.driver.clone(),
        architecture: Some("G16X".into()),
        compute_capability: None,
        memory_peak: None,
    };
    assert_eq!(crate::collect::unit_table(&id).as_deref(), Some("xctrace"));
    let layout = recorded_layout(M4_INFO, "G16X", "Apple M4 Max", 40);
    let dir = folder(&[("m.json", record)]);
    let note = found_in(&dir, &id, &layout).note;
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(
        note,
        "Calibration: validated, FP32, External memory peak unconfirmed; pass: FP32, \
         External memory; record: m.json"
    );
}

fn replayed_note(set: &str, chip: (&str, u32), family: &str, layout: &Layout) -> String {
    let done = crate::collect::apple::calibrate::tests::replayed(set);
    let record =
        serde_json::to_value(super::super::record::build_apple(&done, 1_765_000_000)).unwrap();
    let id = Identity {
        index: 0,
        name: done.gpu.name.clone(),
        pci_bus_id: String::new(),
        driver: done.gpu.driver.clone(),
        architecture: Some(family.into()),
        compute_capability: None,
        memory_peak: None,
    };
    assert_eq!(done.gpu.chip, chip.0);
    let dir = folder(&[("m.json", record)]);
    let note = found_in(&dir, &id, layout).note;
    std::fs::remove_dir_all(dir).unwrap();
    note
}

#[test]
fn the_mi300x_record_of_the_box_reads_partial() {
    assert_eq!(
        mi300x_note(|_| {}),
        "Calibration: partial; pass: Vector (FP32, int), LDS, HBM; fail: L2; \
         inconclusive: Matrix; record: m.json"
    );
}

#[test]
fn the_recorded_m4_max_check_reads_validated_with_fp32() {
    let layout = recorded_layout(M4_INFO, "G16X", "Apple M4 Max", 40);
    assert_eq!(
        replayed_note("m4max_cal_proof", ("Apple M4 Max", 40), "G16X", &layout),
        "Calibration: validated, FP32, External memory peak unconfirmed; pass: FP32, \
         External memory; record: m.json"
    );
}

#[test]
fn an_mi300x_record_with_every_unit_passing_reads_validated_with_two_unconfirmed() {
    let note = mi300x_note(|r| {
        r["units"][0]["verdict"] = json!("pass");
        r["units"][2]["verdict"] = json!("pass");
    });
    assert_eq!(
        note,
        "Calibration: validated, Vector (FP32, int), L2, HBM peak unconfirmed; pass: Matrix, \
         Vector (FP32, int), L2, LDS, HBM; record: m.json"
    );
}

#[test]
fn another_unit_table_finds_no_mi300x_record() {
    assert_eq!(
        mi300x_note(|r| r["gpu"]["unit_table"] = json!("Ampere")),
        NONE
    );
}

#[test]
fn the_recorded_m1_ultra_check_reads_validated_with_fp32_fp16() {
    // M1_ULTRA_INFO (xctrace_template tests) is not visible here.
    let names = [
        "ALU Utilization",
        "F32 Utilization",
        "F16 Utilization",
        "Buffer Load Utilization",
        "Buffer Store Utilization",
        "Threadgroup/Imageblock Load Utilization",
        "Threadgroup/Imageblock Store Utilization",
        "GPU Last Level Cache Utilization",
        "GPU Read Bandwidth",
        "GPU Write Bandwidth",
        "MMU Utilization",
    ]
    .map(String::from);
    let (layout, _) = crate::collect::apple::units::layout_for(
        &names,
        Some("G13X"),
        Some("Apple M1 Ultra"),
        Some(48),
    )
    .unwrap();
    assert_eq!(
        replayed_note("m1ultra_cal_proof", ("Apple M1 Ultra", 48), "G13X", &layout),
        "Calibration: validated, FP32+FP16, External memory peak unconfirmed; pass: \
         FP32+FP16, External memory; record: m.json"
    );
}
