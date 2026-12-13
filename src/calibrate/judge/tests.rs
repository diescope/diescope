use super::*;

#[test]
fn the_tolerance_never_falls_below_a_tenth_of_a_point() {
    assert_eq!(tolerance(1.0), 0.1);
    assert!((tolerance(50.0) - 0.5).abs() < 1e-12);
}

#[test]
fn lanes_per_sm_follow_the_compute_capability() {
    assert_eq!(lanes_per_sm(8, 0), Some(64));
    assert_eq!(lanes_per_sm(12, 0), Some(128));
    assert_eq!(lanes_per_sm(6, 1), None);
}

#[test]
fn an_empty_measurement_is_inconclusive() {
    let j = judge(
        &[],
        Geometry {
            cc: (12, 0),
            table: None,
            sms: 4,
            lanes: 128,
            alu_peak: None,
            tensor: crate::calibrate::judge::FIRST_VERSION,
        },
    );
    assert_eq!(j.verdict, Verdict::Inconclusive);
    assert_eq!(j.reasons, ["nothing was measured"]);
}

mod dram_tests {
    use super::*;

    const G: Geometry = Geometry {
        cc: (12, 0),
        table: None,
        sms: 1,
        lanes: 1,
        alu_peak: None,
        tensor: crate::calibrate::judge::FIRST_VERSION,
    };
}

#[test]
fn a_load_keeps_its_buffer_bytes_and_copies_in_the_record() {
    let p = Point {
        passes: Some(1200),
        buffer_bytes: Some(256 << 20),
        ..Point::default()
    };
    let v = serde_json::to_value(&p).unwrap();
    assert_eq!(v["passes"], 1200);
    assert_eq!(v["buffer_bytes"], 256 << 20);
    assert!(v.get("mem_clock_failed").is_none());
}

#[test]
fn a_unit_has_a_ceiling_where_its_workload_was_measured() {
    let at = |unit, cc| measured(unit, cc).map(|m| m.ceiling_pct);
    assert_eq!(at("Int/logic", (12, 0)), Some(90.0));
    assert_eq!(at("L2", (12, 0)), Some(75.0));
    assert_eq!(at("Int/logic", (8, 6)), Some(90.0));
    assert_eq!(at("Int/logic", (7, 5)), None);
    assert_eq!(at("Int/logic", (9, 0)), Some(90.0));
    assert_eq!(at("Tensor", (9, 0)), Some(90.0));
    assert_eq!(at("Int/logic", (8, 9)), Some(90.0));
    assert_eq!(at("FP32", (8, 6)), Some(90.0));
    assert_eq!(at("DRAM", (9, 0)), Some(80.0));
    assert_eq!(at("FP32", (6, 1)), None);
}

#[test]
fn a_missing_row_is_an_inconclusive_verdict_that_names_it() {
    let g = Geometry {
        cc: (7, 5),
        table: None,
        sms: 1,
        lanes: 1,
        alu_peak: None,
        tensor: crate::calibrate::judge::FIRST_VERSION,
    };
    let j = ceiling("L2", g).expect_err("no row");
    assert_eq!(j.verdict, Verdict::Inconclusive);
    assert_eq!(j.reasons, ["L2: no ceiling row for compute capability 7.5"]);
    assert_eq!(ceiling("FP32", g).ok(), Some(90.0));
}
