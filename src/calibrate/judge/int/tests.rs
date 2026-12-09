use super::*;
use crate::calibrate::judge::Verdict;

const G: Geometry = Geometry {
    cc: (12, 0),
    table: None,
    sms: 10,
    lanes: 128,
    alu_peak: Some(64),
    tensor: crate::calibrate::judge::FIRST_VERSION,
};

/// A load of `blocks` SMs at 1000 MHz for 1 s whose work implies `implied`% and whose
/// counter reads `counter`%.
fn load(blocks: u32, implied: f64, counter: f64) -> Point {
    Point {
        blocks,
        window_s: 1.0,
        counter_window_s: Some(1.0),
        work: implied / 100.0 * 64.0 * f64::from(G.sms) * 1000.0 * 1e6,
        counter_pct: Some(counter),
        clock_mhz: Some(1000.0),
        coverage: Some(1.0),
        smids_distinct: true,
        ..Point::default()
    }
}

#[test]
fn a_full_pipe_reads_100_percent() {
    let got = implied_pct(&load(10, 100.0, 100.0), G).unwrap();
    assert!((got - 100.0).abs() < 1e-9);
}

#[test]
fn a_load_with_no_clock_implies_nothing() {
    assert_eq!(implied_pct(&Point::default(), G), None);
}

#[test]
fn loads_that_read_their_work_pass_with_the_printed_lines() {
    let j = judge(&[load(10, 98.0, 97.9), load(5, 49.0, 49.1)], G);
    assert_eq!(j.verdict, Verdict::Pass);
    assert_eq!(j.checks[0], "Int/logic ceiling: 97.9%; minimum: 90%");
    assert_eq!(
        j.checks[1],
        "Int/logic at 10 SMs: 97.90%; work implies: 98.00%; tolerance: 0.98 points; \
         clock: 1000 MHz"
    );
}

#[test]
fn a_ceiling_under_90_percent_fails() {
    let j = judge(&[load(10, 80.0, 80.0)], G);
    assert_eq!(j.verdict, Verdict::Fail);
    assert_eq!(j.reasons, ["Int/logic ceiling: 80.0%; minimum: 90%"]);
}

#[test]
fn a_reading_off_its_work_fails_at_that_load() {
    let j = judge(&[load(10, 98.0, 98.0), load(5, 49.0, 40.0)], G);
    assert_eq!(j.verdict, Verdict::Fail);
    assert_eq!(j.reasons.len(), 1);
    assert!(j.reasons[0].starts_with("Int/logic at 5 SMs: 40.00%"));
}

#[test]
fn a_load_with_low_block_coverage_is_inconclusive() {
    let mut p = load(10, 98.0, 98.0);
    p.coverage = Some(0.9);
    let j = judge(&[p], G);
    assert_eq!(j.verdict, Verdict::Inconclusive);
    assert_eq!(
        j.reasons,
        ["Int/logic block coverage at 10 SMs: 90.0%; minimum: 99%"]
    );
}

#[test]
fn no_loads_is_inconclusive() {
    assert_eq!(judge(&[], G).verdict, Verdict::Inconclusive);
}

#[test]
fn the_peak_has_a_row_on_12_0_10_x_9_0_8_0_8_6_and_8_9_only() {
    assert_eq!(alu_peak((12, 0)), Some(128));
    assert_eq!(alu_peak((8, 0)), Some(64));
    assert_eq!(alu_peak((8, 6)), Some(64));
    assert_eq!(alu_peak((8, 9)), Some(64));
    assert_eq!(alu_peak((9, 0)), Some(64));
    assert_eq!(alu_peak((10, 0)), Some(64));
    assert_eq!(alu_peak((10, 3)), Some(64));
    for cc in [(7, 5), (10, 1)] {
        assert_eq!(alu_peak(cc), None, "{cc:?}");
    }
}

#[test]
fn a_row_with_no_peak_leaves_the_unit_inconclusive_naming_it_and_the_cc() {
    let g = Geometry {
        cc: (8, 6),
        table: None,
        alu_peak: None,
        tensor: crate::calibrate::judge::FIRST_VERSION,
        ..G
    };
    let j = judge(&[load(10, 98.0, 98.0)], g);
    assert_eq!(j.verdict, Verdict::Inconclusive);
    assert_eq!(
        j.reasons,
        ["Int/logic: the ALU peak is not measured for compute capability 8.6"]
    );
}

#[test]
fn with_no_measured_peak_a_load_implies_nothing() {
    let g = Geometry {
        alu_peak: None,
        tensor: crate::calibrate::judge::FIRST_VERSION,
        ..G
    };
    assert_eq!(implied_pct(&load(10, 98.0, 98.0), g), None);
}
