use super::*;
use crate::calibrate::judge::Verdict;
use std::collections::BTreeMap;

const COUNT: &str = COUNTED.counts[0];
const PEAK: &str = match COUNTED.peak {
    Some([peak, _]) => peak,
    None => "",
};
const SM_CYCLES: &str = match COUNTED.peak {
    Some([_, cycles]) => cycles,
    None => "",
};

const G: Geometry = Geometry {
    cc: (12, 0),
    table: None,
    sms: 46,
    lanes: 128,
    alu_peak: None,
    tensor: crate::calibrate::judge::FIRST_VERSION,
};

/// A one-second load on `blocks` SMs at 2000 MHz in which each busy SM moved one L1
/// wavefront a cycle, against a peak of 1: the counter reads the share of SMs busy.
fn point(blocks: u32) -> Point {
    let work = f64::from(blocks) * 2e9;
    let capacity = 46.0 * 2e9;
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
fn loads_that_count_their_work_and_reach_the_ceiling_pass_and_say_the_peak() {
    let points = loads();
    let j = judge(&points, G);
    assert_eq!(j.verdict, Verdict::Pass, "{:?}", j.reasons);
    assert_eq!(j.checks[0], "L1 ceiling: 100.0%; minimum: 90%");
    assert!(j
        .checks
        .contains(&"L1 peak: 1.00 wavefronts per SM per cycle".to_string()));
    assert!(j
        .checks
        .contains(&"L1 implied peak spread: 0.0% at 2000 MHz; maximum: 3%".to_string()));
}

#[test]
fn a_counter_that_counts_twice_its_work_fails_though_its_implied_peak_holds() {
    let mut points = loads();
    for p in &mut points {
        let c = p.count_rates.get_mut(COUNT).unwrap();
        *c *= 2.0;
    }
    let j = judge(&points, G);
    assert_eq!(j.verdict, Verdict::Fail);
    assert!(j
        .reasons
        .contains(&"L1 counted over launched at 46 SMs: 2.00; tolerance: 1%".to_string()));
    assert!(!j
        .checks
        .iter()
        .any(|l| l.contains("spread") && j.reasons.contains(l)));
}

#[test]
fn a_full_load_under_the_ceiling_fails() {
    let mut points = loads();
    points[0].counter_pct = Some(89.0);
    let j = judge(&points, G);
    assert_eq!(j.verdict, Verdict::Fail);
    assert!(j
        .reasons
        .contains(&"L1 ceiling: 89.0%; minimum: 90%".to_string()));
}

#[test]
fn implied_peaks_that_spread_over_3_percent_fail() {
    let mut points = loads();
    points[2].counter_pct = points[2].counter_pct.map(|c| c * 0.9);
    let j = judge(&points, G);
    assert_eq!(j.verdict, Verdict::Fail);
    assert!(
        j.reasons[0].starts_with("L1 implied peak spread: 11"),
        "{:?}",
        j.reasons
    );
}

#[test]
fn a_zero_cycle_count_makes_the_load_inconclusive_and_names_it() {
    let mut points = loads();
    points[0].count_rates.insert(SM_CYCLES.to_string(), 0.0);
    let j = judge(&points, G);
    assert_eq!(j.verdict, Verdict::Inconclusive);
    assert_eq!(
        j.reasons,
        [format!(
            "L1 at 46 SMs: the count {SM_CYCLES} reads 0; it must be finite and above 0"
        )]
    );
}

#[test]
fn a_zero_peak_count_makes_the_load_inconclusive_and_names_it() {
    let mut points = loads();
    points[0].count_rates.insert(PEAK.to_string(), 0.0);
    let j = judge(&points, G);
    assert_eq!(j.verdict, Verdict::Inconclusive);
    assert!(j.reasons[0].contains(PEAK), "{:?}", j.reasons);
}

#[test]
fn a_pass_always_says_the_peak() {
    let j = judge(&loads(), G);
    assert_eq!(j.verdict, Verdict::Pass);
    assert!(j.checks.iter().any(|l| l.starts_with("L1 peak: ")));
}

#[test]
fn a_count_with_a_recorded_shortfall_makes_the_load_inconclusive() {
    let mut points = loads();
    points[1].count_rates.remove(COUNT);
    points[1]
        .count_shortfalls
        .insert(COUNT.to_string(), "no reading".to_string());
    let j = judge(&points, G);
    assert_eq!(j.verdict, Verdict::Inconclusive);
    assert_eq!(
        j.reasons,
        [format!("L1 at 23 SMs: the count {COUNT}: no reading")]
    );
}

#[test]
fn a_missing_count_makes_the_load_inconclusive_and_names_it() {
    let mut points = loads();
    points[1].count_rates = BTreeMap::new();
    let j = judge(&points, G);
    assert_eq!(j.verdict, Verdict::Inconclusive);
    assert!(j
        .reasons
        .contains(&format!("L1 at 23 SMs: the count {COUNT} is missing")));
}

#[test]
fn a_missed_ceiling_stays_a_fail_when_one_load_has_a_reading() {
    let mut points = loads();
    points.truncate(1);
    points[0].counter_pct = Some(50.0);
    let j = judge(&points, G);
    assert_eq!(j.verdict, Verdict::Fail);
}

#[test]
fn one_load_with_a_good_reading_cannot_show_a_spread_and_is_inconclusive() {
    let mut points = loads();
    points.truncate(1);
    let j = judge(&points, G);
    assert_eq!(j.verdict, Verdict::Inconclusive);
}

#[test]
fn blocks_running_for_part_of_the_window_do_not_make_a_load_unusable() {
    let mut points = loads();
    points[0].coverage = Some(0.9);
    assert_ne!(judge(&points, G).verdict, Verdict::Inconclusive);
}

#[test]
fn the_implied_peak_is_per_sm_cycle_whatever_the_clock() {
    let g = G;
    let a = point(46);
    let mut b = point(46);
    b.clock_mhz = Some(1000.0);
    b.work /= 2.0;
    b.counter_pct = a.counter_pct;
    assert_eq!(implied_peak(&a, g), implied_peak(&b, g));
}

fn gb205() -> Vec<Point> {
    let r = crate::calibrate::recording::parse(include_str!("../../testdata/gb205_l1.json"));
    r.unwrap().loads("l1_loads").unwrap()
}

#[test]
fn the_recorded_gb205_loads_pass_at_one_wavefront_per_sm_cycle() {
    let j = judge(&gb205(), G);
    assert_eq!(j.verdict, Verdict::Pass, "{:?}", j.reasons);
    assert!(j
        .checks
        .contains(&"L1 peak: 1.00 wavefronts per SM per cycle".to_string()));
    assert!(j
        .checks
        .iter()
        .any(|l| l.starts_with("L1 implied peak spread: 0.1% across 2584 to 2794 MHz")));
}

fn run_loads(text: &str) -> Vec<Point> {
    let r = crate::calibrate::recording::parse(text).unwrap();
    r.loads("l1_loads").unwrap()
}

#[test]
fn the_three_recorded_gb205_runs_read_99_78_to_99_81_and_each_passes() {
    let runs = [
        (include_str!("../../testdata/gb205_l1.json"), 99.8114),
        (include_str!("../../testdata/gb205_l1_run2.json"), 99.7936),
        (include_str!("../../testdata/gb205_l1_run3.json"), 99.7761),
    ];
    for (text, want) in runs {
        let points = run_loads(text);
        let full = points[0].counter_pct.unwrap();
        assert!((full - want).abs() < 0.0005, "{full}");
        let j = judge(&points, G);
        assert_eq!(j.verdict, Verdict::Pass, "{:?}", j.reasons);
        assert!(j
            .checks
            .contains(&"L1 peak: 1.00 wavefronts per SM per cycle".to_string()));
        assert!(j
            .checks
            .iter()
            .any(|l| l.contains("implied peak spread: 0.")));
    }
}

#[test]
fn the_recorded_gb205_loads_with_their_counts_doubled_fail() {
    let mut points = gb205();
    for p in &mut points {
        *p.count_rates.get_mut(COUNT).unwrap() *= 2.0;
    }
    let j = judge(&points, G);
    assert_eq!(j.verdict, Verdict::Fail);
    assert!(j
        .reasons
        .contains(&"L1 counted over launched at 46 SMs: 2.00; tolerance: 1%".to_string()));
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
        .contains(&"L1 counted over launched at 46 SMs: 2.00; tolerance: 1%".to_string()));
}

#[test]
fn the_unit_is_named_l1_and_counts_wavefronts() {
    assert_eq!(UNIT, "L1");
    assert_eq!(COUNTED.per, "wavefronts");
    assert!(COUNTED.counts[0].contains("l1tex__data_pipe_lsu_wavefronts"));
}
