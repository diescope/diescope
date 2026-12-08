use super::*;
use crate::calibrate::record::{self, GpuInfo, Input};
use crate::calibrate::recording;
use crate::collect::nvidia::units::TABLES;

fn record(text: &str, quick: bool) -> Record {
    let r = recording::parse(text).unwrap();
    let geometry = r.geometry(crate::calibrate::judge::FIRST_VERSION);
    let table = TABLES.iter().find(|t| t.key == "Ampere").unwrap();
    let layout = table.layout();
    let gpu = GpuInfo {
        name: "n".into(),
        driver: None,
        chip: r.chip.clone(),
        unit_table: "Ampere".into(),
    };
    let input = Input {
        gpu,
        layout: &layout,
        quick,
        steps: crate::calibrate::rig::FULL,
        geometry,
        runs: r
            .runs("Ampere", crate::calibrate::judge::FIRST_VERSION)
            .unwrap(),
        heat_limit: None,
    };
    record::build(input, 0)
}

#[test]
fn a_report_lists_every_unit_with_its_verdict() {
    let text = render(&record(include_str!("../testdata/full_pass.json"), false));
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(
        lines[0],
        "Calibration mode: full; eligible for validation: true"
    );
    for want in ["FP32: pass", "DRAM: pass", "Tensor: not calibrated"] {
        assert!(lines.contains(&want), "{text}");
    }
}

#[test]
fn a_quick_report_says_it_is_not_eligible() {
    let text = render(&record(
        include_str!("../testdata/quick_fp32_fail.json"),
        true,
    ));
    assert!(text.starts_with("Calibration mode: quick; eligible for validation: false\n"));
}

#[test]
fn a_unit_not_calibrated_for_a_reason_says_it_on_its_line() {
    let mut r = record(include_str!("../testdata/full_pass.json"), false);
    let u = r.units.iter_mut().find(|u| u.name == "Int/logic").unwrap();
    let why = "no measured workload for Hopper".to_string();
    u.checks = vec![why];
    let text = render(&r);
    assert!(text.contains("Int/logic: not calibrated; no measured workload for Hopper\n"));
    assert!(text.contains("Tensor: not calibrated\n"));
}

fn l2_inconclusive(drop_count: bool) -> Record {
    let mut v: serde_json::Value =
        serde_json::from_str(include_str!("../testdata/gb205_full.json")).unwrap();
    let loads = v["l2_loads"].as_array_mut().unwrap();
    if drop_count {
        let rates = loads[1]["count_rates"].as_object_mut().unwrap();
        rates.remove("lts__t_sectors.sum.peak_sustained_elapsed");
    } else {
        loads.truncate(1);
    }
    record(&v.to_string(), false)
}

#[test]
fn an_inconclusive_l2_keeps_its_flag_in_the_record_and_the_report() {
    for (name, drop_count) in [("a missing count", true), ("one usable load", false)] {
        let r = l2_inconclusive(drop_count);
        let v = serde_json::to_value(&r).unwrap();
        let units = v["units"].as_array().unwrap();
        let l2 = units.iter().find(|u| u["name"] == "L2").unwrap();
        assert_eq!(l2["verdict"], "inconclusive", "{name}");
        assert_eq!(l2["peak_unconfirmed"], true, "{name}");
        let text = render(&r);
        let want = "L2: inconclusive 80.7% (ceiling 75, set from the run; peak unconfirmed)";
        assert!(text.lines().any(|l| l == want), "{name}\n{text}");
    }
}
