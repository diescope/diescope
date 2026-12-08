use super::*;
use crate::calibrate::recording;

fn load(text: &str) -> (Vec<Point>, Geometry) {
    let r = recording::parse(text).unwrap();
    (
        r.loads("fp32_loads").unwrap(),
        r.geometry(crate::calibrate::judge::FIRST_VERSION),
    )
}

fn full_pass() -> (Vec<Point>, Geometry) {
    load(include_str!("../testdata/full_pass.json"))
}

#[test]
fn full_pass_reads_its_work_and_passes() {
    let (points, g) = full_pass();
    let j = judge(&points, g);
    assert_eq!(j.verdict, Verdict::Pass);
    assert!(j.reasons.is_empty());
    assert!(j
        .checks
        .contains(&"FP32 ceiling: 97.7%; minimum: 90%".to_string()));
    assert_eq!(j.checks.len(), 5);
}

#[test]
fn a_reading_off_its_work_by_more_than_the_tolerance_fails() {
    let (points, g) = load(include_str!("../testdata/quick_fp32_fail.json"));
    let j = judge(&points, g);
    assert_eq!(j.verdict, Verdict::Fail);
    assert!(j.reasons.contains(
        &"FP32 at 46 SMs: 92.15%; work implies: 96.55%; tolerance: 0.97 points; clock: 2426 MHz"
            .to_string()
    ));
}

#[test]
fn blocks_running_under_99_percent_make_fp32_inconclusive() {
    let (points, g) = load(include_str!("../testdata/full_inconclusive.json"));
    let j = judge(&points, g);
    assert_eq!(j.verdict, Verdict::Inconclusive);
    assert_eq!(
        j.reasons[0],
        "FP32 block coverage at 142 SMs: 89.5%; minimum: 99%"
    );
    assert_eq!(j.reasons.len(), 2);
}

#[test]
fn a_counter_window_over_a_tenth_of_a_percent_longer_is_inconclusive() {
    let (mut points, g) = full_pass();
    points[1].counter_window_s = Some(points[1].window_s * 1.0015);
    let j = judge(&points, g);
    assert_eq!(j.verdict, Verdict::Inconclusive);
    assert_eq!(
        j.reasons,
        ["FP32 counter window at 36 SMs: 0.15% longer than the work window; maximum: 0.1%"]
    );
}

#[test]
fn a_missed_ceiling_at_full_load_fails_though_the_work_agrees() {
    let (mut points, g) = full_pass();
    let work = points[0].work * 0.8;
    points[0].work = work;
    points[0].counter_pct = points[0].counter_pct.map(|c| c * 0.8);
    let j = judge(&points, g);
    assert_eq!(j.verdict, Verdict::Fail);
    assert_eq!(j.reasons, ["FP32 ceiling: 78.1%; minimum: 90%"]);
}

#[test]
fn a_load_with_no_counter_samples_is_inconclusive_and_says_so() {
    let (mut points, g) = full_pass();
    points[2].counter_pct = None;
    assert_eq!(
        judge(&points, g).reasons,
        ["FP32 at 18 SMs: too few counter samples"]
    );
}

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

fn reasons_of(change: impl FnOnce(&mut Vec<Point>)) -> Vec<String> {
    let (mut points, g) = full_pass();
    change(&mut points);
    let j = judge(&points, g);
    assert_eq!(j.verdict, Verdict::Inconclusive);
    j.reasons
}

#[test]
fn a_load_that_stopped_for_heat_is_inconclusive_and_says_why() {
    let r = reasons_of(|p| p[1].stopped = Some("the GPU slowed its clocks for heat".into()));
    assert_eq!(
        r,
        ["FP32 at 36 SMs: the load stopped: the GPU slowed its clocks for heat"]
    );
}

#[test]
fn a_counter_window_shorter_than_the_work_window_is_inconclusive() {
    let r = reasons_of(|p| p[0].counter_window_s = Some(p[0].window_s * 0.99));
    assert_eq!(
        r,
        ["FP32 counter window at 72 SMs: 1.00% shorter than the work window; maximum: 0.1%"]
    );
}

#[test]
fn a_load_without_block_timestamps_is_inconclusive() {
    let r = reasons_of(|p| p[3].coverage = None);
    assert_eq!(r, ["FP32 at 1 SMs: the kernels' timestamps are missing"]);
}

#[test]
fn stamps_covering_more_than_the_whole_window_are_inconclusive() {
    let r = reasons_of(|p| p[0].coverage = Some(1.05));
    assert_eq!(
        r,
        ["FP32 at 72 SMs: the blocks' stamps cover 105.0% of the work window, more than all of it"]
    );
}

#[test]
fn two_blocks_sharing_an_sm_are_inconclusive() {
    let r = reasons_of(|p| p[2].smids_distinct = false);
    assert_eq!(r, ["FP32 at 18 SMs: two blocks shared an SM"]);
}

#[test]
fn a_counter_buffer_that_filled_is_inconclusive() {
    let note = "counter buffer filled; 12 samples lost their timing";
    let r = reasons_of(|p| p[0].notes.push(note.into()));
    assert_eq!(r, [format!("FP32 at 72 SMs: the {note}")]);
}

#[test]
fn samples_covering_under_80_percent_of_the_window_are_inconclusive() {
    let r = reasons_of(|p| p[0].sampled_s = Some(p[0].counter_window_s.unwrap() * 0.5));
    assert_eq!(
        r,
        ["FP32 samples at 72 SMs: cover 50.0% of the counter window; minimum: 80%"]
    );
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
    use super::super::dram;
    use super::*;

    fn loads(text: &str) -> Vec<Point> {
        let r = recording::parse(text).unwrap();
        r.loads("dram_loads").unwrap()
    }

    fn pass() -> Vec<Point> {
        loads(include_str!("../testdata/full_pass.json"))
    }

    const G: Geometry = Geometry {
        cc: (12, 0),
        table: None,
        sms: 1,
        lanes: 1,
        alu_peak: None,
        tensor: crate::calibrate::judge::FIRST_VERSION,
    };

    #[test]
    fn full_pass_dram_reads_above_the_ceiling_with_a_steady_peak() {
        let j = dram::judge(&pass(), G);
        assert_eq!(j.verdict, Verdict::Pass);
        assert_eq!(
            j.checks,
            [
                "DRAM ceiling: 92.1%; minimum: 80%",
                "DRAM implied peak spread: 1.1% at 6251 MHz; maximum: 3%"
            ]
        );
    }

    #[test]
    fn a_ceiling_under_80_percent_fails() {
        let mut points = pass();
        points[0].counter_pct = Some(79.9);
        let j = dram::judge(&points, G);
        assert_eq!(j.verdict, Verdict::Fail);
        assert_eq!(j.reasons[0], "DRAM ceiling: 79.9%; minimum: 80%");
    }

    #[test]
    fn a_counter_that_does_not_scale_with_the_bytes_fails_the_spread() {
        let mut points = pass();
        points[3].counter_pct = points[3].counter_pct.map(|c| c * 0.9);
        let j = dram::judge(&points, G);
        assert_eq!(j.verdict, Verdict::Fail);
        assert!(
            j.reasons[0].starts_with("DRAM implied peak spread: 12"),
            "{:?}",
            j.reasons
        );
    }

    #[test]
    fn a_load_at_another_memory_clock_is_left_out_of_the_spread() {
        let mut points = pass();
        points[1].counter_pct = points[1].counter_pct.map(|c| c * 0.5);
        points[1].mem_clock_max_mhz = Some(7000);
        assert_eq!(dram::judge(&points, G).verdict, Verdict::Pass);
    }

    #[test]
    fn fewer_than_two_loads_at_one_steady_clock_is_inconclusive() {
        let mut points = pass();
        points.truncate(1);
        let j = dram::judge(&points, G);
        assert_eq!(j.verdict, Verdict::Inconclusive);
        assert_eq!(
            j.reasons,
            ["DRAM implied peak: fewer than 2 loads at one steady memory clock"]
        );
    }

    #[test]
    fn a_missed_ceiling_stays_a_fail_when_the_spread_cannot_be_computed() {
        let mut points = pass();
        points.truncate(1);
        points[0].counter_pct = Some(50.0);
        let j = dram::judge(&points, G);
        assert_eq!(j.verdict, Verdict::Fail);
        assert_eq!(j.reasons, ["DRAM ceiling: 50.0%; minimum: 80%"]);
    }

    #[test]
    fn loads_that_all_read_nothing_fail() {
        let mut points = pass();
        for p in &mut points {
            p.counter_pct = Some(0.0);
        }
        let j = dram::judge(&points, G);
        assert_eq!(j.verdict, Verdict::Fail);
        assert_eq!(j.reasons.len(), 8);
    }

    #[test]
    fn a_load_whose_memory_clock_reads_fail_after_the_first_is_inconclusive() {
        let mut points = pass();
        points[2].mem_clock_reads = 40;
        points[2].mem_clock_failed = 39;
        let j = dram::judge(&points, G);
        assert_eq!(j.verdict, Verdict::Inconclusive);
        assert_eq!(
            j.reasons,
            ["DRAM memory clock at 16 SMs: 39 of 40 reads failed"]
        );
    }

    #[test]
    fn a_load_that_moved_bytes_and_read_nothing_fails() {
        let mut points = pass();
        points[2].counter_pct = Some(0.0);
        let j = dram::judge(&points, G);
        assert_eq!(j.verdict, Verdict::Fail);
        assert_eq!(j.reasons[0], "DRAM at 16 SMs: 0.0% while the work ran");
    }

    #[test]
    fn a_counter_window_over_a_tenth_of_a_percent_longer_is_inconclusive() {
        let points = loads(include_str!("../testdata/full_inconclusive.json"));
        let j = dram::judge(&points, G);
        assert_eq!(j.verdict, Verdict::Inconclusive);
        assert_eq!(
            j.reasons,
            ["DRAM counter window at 142 SMs: 0.15% longer than the work window; maximum: 0.1%"]
        );
    }

    #[test]
    fn blocks_running_under_99_percent_do_not_make_dram_inconclusive() {
        let points = pass();
        assert!(points[0].coverage.unwrap() < 0.99);
        assert_ne!(dram::judge(&points, G).verdict, Verdict::Inconclusive);
    }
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
