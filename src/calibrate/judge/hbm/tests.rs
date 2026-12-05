use super::*;
use crate::calibrate::judge::Verdict;

const G: Geometry = Geometry {
    cc: (0, 0),
    table: Some("gfx942"),
    sms: 304,
    lanes: 0,
    alu_peak: None,
    tensor: crate::calibrate::judge::FIRST_VERSION,
};

/// A one-second copy at `share` percent of a 5.3 TB/s figure.
fn point(blocks: u32, share: f64) -> Point {
    Point {
        blocks,
        window_s: 1.0,
        counter_window_s: Some(1.0),
        work: share / 100.0 * 5.3e12,
        counter_pct: Some(share),
        mem_acc_before: Some((1000, 5000)),
        mem_acc_after: Some((1000 + (share * 1000.0).round() as u32, 6000)),
        clock_mhz: Some(2100.0),
        coverage: Some(0.999),
        smids_distinct: true,
        ..Point::default()
    }
}

fn loads(shares: &[f64]) -> Vec<Point> {
    let blocks = [304, 152, 76, 4];
    shares
        .iter()
        .zip(blocks)
        .map(|(s, b)| point(b, *s))
        .collect()
}

#[test]
fn loads_that_reach_the_ceiling_and_imply_one_peak_pass() {
    let j = judge(&loads(&[71.2, 35.6, 17.8, 1.0]), G);
    assert_eq!(j.verdict, Verdict::Pass, "{:?}", j.reasons);
    assert_eq!(j.checks[0], "HBM ceiling: 71.2%; minimum: 65%");
    assert!(j
        .checks
        .contains(&"HBM implied peak spread: 0.0%; maximum: 3%".to_string()));
}

#[test]
fn a_full_load_under_the_ceiling_fails() {
    let j = judge(&loads(&[60.0, 30.0, 15.0, 1.0]), G);
    assert_eq!(j.verdict, Verdict::Fail);
    assert_eq!(j.reasons, ["HBM ceiling: 60.0%; minimum: 65%"]);
}

#[test]
fn implied_peaks_that_spread_over_3_percent_fail() {
    let mut points = loads(&[71.2, 35.6, 17.8, 1.0]);
    points[1].work *= 1.10;
    let j = judge(&points, G);
    assert_eq!(j.verdict, Verdict::Fail);
    assert!(
        j.reasons[0].starts_with("HBM implied peak spread: "),
        "{:?}",
        j.reasons
    );
}

#[test]
fn one_load_cannot_show_a_spread_and_reads_inconclusive() {
    let j = judge(&loads(&[71.2]), G);
    assert_eq!(j.verdict, Verdict::Inconclusive);
    assert_eq!(
        j.reasons,
        ["HBM implied peak: fewer than 2 loads with a reading"]
    );
}

#[test]
fn a_load_that_moved_bytes_while_the_unit_read_nothing_fails() {
    let mut points = loads(&[71.2, 35.6, 17.8, 1.0]);
    points[2].counter_pct = Some(0.0);
    points[2].mem_acc_after = Some((1000, 6000));
    let j = judge(&points, G);
    assert_eq!(j.verdict, Verdict::Fail);
    assert!(j
        .reasons
        .contains(&"HBM at 76 CUs: 0.0% while the work ran".to_string()));
}

#[test]
fn a_gpu_with_no_hbm_row_is_inconclusive_naming_the_missing_row() {
    let g = Geometry {
        table: None,
        cc: (9, 0),
        ..G
    };
    let j = judge(&loads(&[71.2, 35.6]), g);
    assert_eq!(j.verdict, Verdict::Inconclusive);
    assert_eq!(
        j.reasons,
        ["HBM: no ceiling row for compute capability 9.0"]
    );
}

#[test]
fn a_load_without_an_endpoint_is_inconclusive_naming_it() {
    let mut points = loads(&[71.2, 35.6, 17.8, 1.0]);
    points[1].mem_acc_after = None;
    points[2].mem_acc_before = None;
    let j = judge(&points, G);
    assert_eq!(j.verdict, Verdict::Inconclusive);
    assert_eq!(
        j.reasons,
        [
            "HBM at 152 CUs: mem_acc_after missing",
            "HBM at 76 CUs: mem_acc_before missing"
        ]
    );
}

#[test]
fn endpoints_with_the_same_ticks_are_inconclusive_naming_it() {
    let mut points = loads(&[71.2, 35.6, 17.8, 1.0]);
    points[0].mem_acc_after = Some((72200, 5000));
    let j = judge(&points, G);
    assert_eq!(j.verdict, Verdict::Inconclusive);
    assert_eq!(j.reasons, ["HBM at 304 CUs: no tick between the endpoints"]);
}

#[test]
fn endpoints_spanning_past_the_window_are_inconclusive_naming_the_excess() {
    let mut points = loads(&[71.2, 35.6, 17.8, 1.0]);
    points[0].mem_acc_after = Some((72200, 6030));
    let j = judge(&points, G);
    assert_eq!(j.verdict, Verdict::Inconclusive);
    assert_eq!(
        j.reasons,
        ["HBM at 304 CUs: endpoints span 1030 ms, the window 1000 ms (29 ms over): the final read came after the load"]
    );
}

#[test]
fn a_fractional_window_is_not_rounded_up_to_make_room() {
    let mut points = loads(&[71.2, 35.6, 17.8, 1.0]);
    points[0].counter_window_s = Some(1.0001);
    points[0].mem_acc_after = Some((72207, 6002));
    let j = judge(&points, G);
    assert_eq!(j.verdict, Verdict::Inconclusive, "{:?}", j.reasons);
    assert_eq!(
        j.reasons,
        ["HBM at 304 CUs: endpoints span 1002 ms, the window 1000 ms (1 ms over): the final read came after the load"]
    );
}

#[test]
fn endpoints_one_tick_past_the_window_still_pass() {
    let mut points = loads(&[71.2, 35.6, 17.8, 1.0]);
    points[0].mem_acc_after = Some((72271, 6001));
    let j = judge(&points, G);
    assert_eq!(j.verdict, Verdict::Pass, "{:?}", j.reasons);
}

#[test]
fn the_accumulator_is_the_reading_and_a_recorded_figure_off_it_fails() {
    let mut points = loads(&[71.2, 35.6, 17.8, 1.0]);
    points[1].counter_pct = Some(36.0);
    let j = judge(&points, G);
    assert_eq!(j.verdict, Verdict::Fail);
    assert_eq!(
        j.reasons,
        ["HBM accumulator 35.6% at 152 CUs; recorded 36.0%"]
    );
}
