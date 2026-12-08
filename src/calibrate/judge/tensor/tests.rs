use super::*;
use crate::calibrate::judge::Verdict;
use std::collections::BTreeMap;

const COUNT: &str = "sm__pipe_tensor_cycles_active_realtime.sum";
const PEAK: &str = "sm__pipe_tensor_cycles_active_realtime.sum.peak_sustained_elapsed";
const SM_CYCLES: &str = "sm__cycles_elapsed.sum";

const G: Geometry = Geometry {
    cc: (12, 0),
    table: None,
    sms: 46,
    lanes: 128,
    alu_peak: None,
    tensor: crate::calibrate::judge::FIRST_VERSION,
};

/// A one-second load on `blocks` SMs at 2000 MHz in which each busy SM kept its four tensor
/// pipes busy every cycle, against a peak of 4: the counter reads the share of SMs busy.
fn point(blocks: u32) -> Point {
    let work = f64::from(blocks) * 4.0 * 2e9;
    let capacity = 46.0 * 4.0 * 2e9;
    let counts = [(COUNT, work), (PEAK, capacity), (SM_CYCLES, 46.0 * 2e9)];
    Point {
        blocks,
        window_s: 1.0,
        counter_window_s: Some(1.0),
        work,
        counter_pct: Some(100.0 * work / capacity),
        clock_mhz: Some(2000.0),
        coverage: Some(0.999),
        smids_distinct: true,
        count_rates: counts.iter().map(|(k, v)| (k.to_string(), *v)).collect(),
        ..Point::default()
    }
}

fn loads() -> Vec<Point> {
    [46, 23, 11, 1].map(point).to_vec()
}

#[test]
fn loads_that_reach_the_ceiling_and_agree_pass_and_say_the_peak() {
    let j = judge(&loads(), G);
    assert_eq!(j.verdict, Verdict::Pass, "{:?}", j.reasons);
    assert_eq!(j.checks[0], "Tensor ceiling: 100.0%; minimum: 90%");
    assert!(j
        .checks
        .contains(&"Tensor peak: 4.00 active cycles per SM per cycle".to_string()));
    assert!(j
        .checks
        .contains(&"Tensor implied peak spread: 0.0% at 2000 MHz; maximum: 3%".to_string()));
}

#[test]
fn a_full_load_under_the_ceiling_fails() {
    let mut points = loads();
    points[0].counter_pct = Some(89.0);
    let j = judge(&points, G);
    assert_eq!(j.verdict, Verdict::Fail);
    assert!(j
        .reasons
        .contains(&"Tensor ceiling: 89.0%; minimum: 90%".to_string()));
}

#[test]
fn implied_peaks_that_spread_over_3_percent_fail() {
    let mut points = loads();
    points[2].counter_pct = points[2].counter_pct.map(|c| c * 0.9);
    let j = judge(&points, G);
    assert_eq!(j.verdict, Verdict::Fail);
    assert!(
        j.reasons[0].starts_with("Tensor implied peak spread: 11"),
        "{:?}",
        j.reasons
    );
}

#[test]
fn a_load_that_ran_while_its_counter_read_nothing_fails() {
    let mut points = loads();
    points[3].counter_pct = Some(0.0);
    let j = judge(&points, G);
    assert_eq!(j.verdict, Verdict::Fail);
    assert!(j
        .reasons
        .contains(&"Tensor at 1 SMs: 0.0% while the work ran".to_string()));
}

#[test]
fn a_missing_count_makes_the_load_inconclusive_and_names_it() {
    let mut points = loads();
    points[1].count_rates = BTreeMap::new();
    let j = judge(&points, G);
    assert_eq!(j.verdict, Verdict::Inconclusive);
    assert!(j
        .reasons
        .contains(&format!("Tensor at 23 SMs: the count {COUNT} is missing")));
}

#[test]
fn a_missed_ceiling_stays_a_fail_when_one_load_has_a_reading() {
    let mut points = loads();
    points.truncate(1);
    points[0].counter_pct = Some(50.0);
    assert_eq!(judge(&points, G).verdict, Verdict::Fail);
}

#[test]
fn one_load_with_a_good_reading_cannot_show_a_spread_and_is_inconclusive() {
    let mut points = loads();
    points.truncate(1);
    assert_eq!(judge(&points, G).verdict, Verdict::Inconclusive);
}

#[test]
fn blocks_running_for_part_of_the_window_do_not_make_a_load_unusable() {
    let mut points = loads();
    points[0].coverage = Some(0.9);
    assert_ne!(judge(&points, G).verdict, Verdict::Inconclusive);
}

#[test]
fn the_implied_peak_is_per_sm_cycle_whatever_the_clock() {
    let a = point(46);
    let mut b = point(46);
    b.clock_mhz = Some(1000.0);
    b.work /= 2.0;
    assert_eq!(implied_peak(&a, G), implied_peak(&b, G));
}

#[test]
fn a_counter_that_counts_twice_its_work_fails_though_its_implied_peak_holds() {
    let mut points = loads();
    for p in &mut points {
        *p.count_rates.get_mut(COUNT).unwrap() *= 2.0;
    }
    let j = judge(&points, G);
    assert_eq!(j.verdict, Verdict::Fail);
    assert!(j
        .reasons
        .contains(&"Tensor counted over launched at 46 SMs: 2.00; tolerance: 1%".to_string()));
    assert!(!j.reasons.iter().any(|l| l.contains("spread")));
}

fn gb205() -> Vec<Point> {
    let r = crate::calibrate::recording::parse(include_str!("../../testdata/gb205_full.json"));
    r.unwrap().loads("tensor_loads").unwrap()
}

#[test]
fn a_gb205_full_load_counts_its_launched_pipe_cycles_and_implies_a_peak_of_four() {
    let full = &gb205()[0];
    let peak = implied_peak(full, G).unwrap();
    assert!((peak - 4.0).abs() < 0.01, "{peak}");
    let checks = crate::calibrate::judge::count_checks(&gb205()[..1], UNIT, G, COUNT);
    assert_eq!(
        checks[0].1,
        "Tensor counted over launched at 46 SMs: 1.00; tolerance: 1%"
    );
}

#[test]
fn the_recorded_gb205_loads_pass() {
    assert_eq!(judge(&gb205(), G).verdict, Verdict::Pass);
}

#[test]
fn a_single_load_with_a_doubled_count_fails_rather_than_reading_inconclusive() {
    let mut points = loads();
    points.truncate(1);
    *points[0].count_rates.get_mut(COUNT).unwrap() *= 2.0;
    let j = judge(&points, G);
    assert_eq!(j.verdict, Verdict::Fail);
    assert!(j
        .reasons
        .contains(&"Tensor counted over launched at 46 SMs: 2.00; tolerance: 1%".to_string()));
}

#[test]
fn the_spread_line_gives_the_clock_range_when_loads_ran_at_different_clocks() {
    let mut points = loads();
    points[1].clock_mhz = Some(2500.0);
    points[1].work *= 2500.0 / 2000.0;
    *points[1].count_rates.get_mut(COUNT).unwrap() *= 2500.0 / 2000.0;
    let j = judge(&points, G);
    assert!(
        j.checks.contains(
            &"Tensor implied peak spread: 0.0% across 2000 to 2500 MHz, each load at its own clock; maximum: 3%"
                .to_string()
        ),
        "{:?}",
        j.checks
    );
}

/// `loads()` collected under the second version's names, as the Ada table does.
fn ada_loads() -> Vec<Point> {
    let mut points = loads();
    for p in &mut points {
        p.count_rates = (p.count_rates.iter())
            .map(|(k, v)| (k.replace("realtime.", "realtime_v2."), *v))
            .collect();
    }
    points
}

const COUNT_V2: &str = "sm__pipe_tensor_cycles_active_realtime_v2.sum";

/// Ada's geometry: the unit table names the second version's pair.
fn ada() -> Geometry {
    Geometry {
        cc: (8, 9),
        table: None,
        tensor: [
            COUNT_V2,
            "sm__pipe_tensor_cycles_active_realtime_v2.sum.peak_sustained_elapsed",
        ],
        ..G
    }
}

#[test]
fn loads_collected_under_the_second_versions_names_are_judged_by_them() {
    let j = judge(&ada_loads(), ada());
    assert_eq!(j.verdict, Verdict::Pass, "{:?}", j.reasons);
    assert!(j
        .checks
        .iter()
        .any(|l| l.starts_with("Tensor counted over launched at 46 SMs: 1.00")));
}

#[test]
fn an_ada_load_with_no_tensor_count_names_the_second_versions_count_as_missing() {
    let mut points = ada_loads();
    for p in &mut points {
        p.count_rates = BTreeMap::new();
    }
    let j = judge(&points, ada());
    assert_eq!(j.verdict, Verdict::Inconclusive);
    assert!(j.reasons.contains(&format!(
        "Tensor at 46 SMs: the count {COUNT_V2} is missing"
    )));
}

#[test]
fn an_ada_load_with_one_second_version_name_missing_is_reported_missing() {
    let mut points = ada_loads();
    points[1].count_rates.remove(COUNT_V2);
    let j = judge(&points, ada());
    assert_eq!(j.verdict, Verdict::Inconclusive);
    assert!(j.reasons.contains(&format!(
        "Tensor at 23 SMs: the count {COUNT_V2} is missing"
    )));
}

#[test]
fn an_ada_table_does_not_take_the_first_versions_names() {
    let j = judge(&loads(), ada());
    assert_eq!(j.verdict, Verdict::Inconclusive);
    assert!(j.reasons.contains(&format!(
        "Tensor at 46 SMs: the count {COUNT_V2} is missing"
    )));
}

#[test]
fn a_first_version_table_does_not_take_the_second_versions_names() {
    let j = judge(&ada_loads(), G);
    assert_eq!(j.verdict, Verdict::Inconclusive);
    assert!(j
        .reasons
        .contains(&format!("Tensor at 46 SMs: the count {COUNT} is missing")));
}
