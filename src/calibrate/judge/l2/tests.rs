use super::*;
use crate::calibrate::judge::Verdict;

const G: Geometry = Geometry {
    cc: (12, 0),
    table: None,
    sms: 46,
    lanes: 128,
    alu_peak: None,
    tensor: crate::calibrate::judge::FIRST_VERSION,
};

/// A load of `blocks` SMs that launched `work` sectors in 1 s, the counter reading
/// `pct` of a peak of `peak` sectors, counting `counted`, with DRAM moving `dram` bytes.
fn load(blocks: u32, work: f64, pct: f64, peak: f64, counted: f64, dram: f64) -> Point {
    let rates = [
        (SECTORS, counted),
        (PEAK, peak),
        (DRAM_BYTES, dram),
        (CYCLES, 1e9),
    ];
    Point {
        blocks,
        window_s: 1.0,
        counter_window_s: Some(1.0),
        work,
        counter_pct: Some(pct),
        clock_mhz: Some(2000.0),
        coverage: Some(1.0),
        smids_distinct: true,
        count_rates: rates.iter().map(|(k, v)| (k.to_string(), *v)).collect(),
        ..Point::default()
    }
}

/// Three loads whose counter is `pct` of a peak of 5e8 sectors at full load, with the
/// count and the peak both scaling with the load.
fn loads() -> Vec<Point> {
    vec![
        load(46, 4e8, 80.0, 5e8, 4e8, 0.0),
        load(23, 2e8, 40.0, 5e8, 2e8, 0.0),
        load(11, 1e8, 20.0, 5e8, 1e8, 0.0),
    ]
}

fn lines(j: &Judged) -> Vec<&str> {
    j.checks.iter().map(String::as_str).collect()
}

#[test]
fn loads_that_count_their_work_and_reach_the_ceiling_pass() {
    let j = judge(&loads(), G);
    assert_eq!(j.verdict, Verdict::Pass, "{:?}", j.checks);
    let l = lines(&j);
    assert!(
        l.contains(&"L2 ceiling: 80.0%; minimum: 75% (set from the run; peak unconfirmed)"),
        "{l:?}"
    );
    assert!(l.contains(&"L2 counted over launched at 46 SMs: 1.00; tolerance: 1%"));
    assert!(l.contains(&"L2 implied peak spread: 0.0%; maximum: 3%"));
    assert!(l.contains(&"L2 DRAM bytes at 46 SMs: 0.0% of the sectors' bytes; maximum: 1%"));
}

#[test]
fn a_counter_that_counts_twice_the_work_fails_on_the_count() {
    let mut p = loads();
    for q in &mut p {
        *q.count_rates.get_mut(SECTORS).unwrap() *= 2.0;
        q.counter_pct = q.counter_pct.map(|c| c * 2.0);
    }
    let j = judge(&p, G);
    assert_eq!(j.verdict, Verdict::Fail);
    assert!(j
        .reasons
        .contains(&"L2 counted over launched at 46 SMs: 2.00; tolerance: 1%".to_string()));
}

#[test]
fn a_full_load_under_the_ceiling_fails() {
    let mut p = loads();
    p[0].counter_pct = Some(60.0);
    let j = judge(&p, G);
    assert_eq!(j.verdict, Verdict::Fail);
    assert_eq!(
        j.reasons[0],
        "L2 ceiling: 60.0%; minimum: 75% (set from the run; peak unconfirmed)"
    );
}

#[test]
fn implied_peaks_that_spread_past_three_percent_fail() {
    let mut p = loads();
    p[1].counter_pct = Some(42.0);
    let j = judge(&p, G);
    assert_eq!(j.verdict, Verdict::Fail);
    assert!(
        j.reasons
            .iter()
            .any(|r| r.starts_with("L2 implied peak spread: 4.8%")),
        "{:?}",
        j.reasons
    );
}

#[test]
fn a_working_set_that_spills_to_dram_fails() {
    let mut p = loads();
    p[0].count_rates
        .insert(DRAM_BYTES.into(), 4e8 * 32.0 * 0.02);
    let j = judge(&p, G);
    assert_eq!(j.verdict, Verdict::Fail);
    assert_eq!(
        j.reasons,
        ["L2 DRAM bytes at 46 SMs: 2.0% of the sectors' bytes; maximum: 1%"]
    );
}

#[test]
fn a_load_without_a_count_is_inconclusive_and_names_it() {
    let mut p = loads();
    p[1].count_rates.remove(PEAK);
    let j = judge(&p, G);
    assert_eq!(j.verdict, Verdict::Inconclusive);
    assert!(j.peak_unconfirmed);
    assert_eq!(
        j.reasons,
        [format!("L2 at 23 SMs: the count {PEAK} is missing")]
    );
}

#[test]
fn full_load_needs_the_dram_bytes() {
    let mut p = loads();
    p[0].count_rates.remove(DRAM_BYTES);
    let j = judge(&p, G);
    assert_eq!(j.verdict, Verdict::Inconclusive);
    assert_eq!(
        j.reasons,
        [format!("L2 at 46 SMs: the count {DRAM_BYTES} is missing")]
    );
}

#[test]
fn one_load_cannot_show_a_spread() {
    let j = judge(&loads()[..1], G);
    assert_eq!(j.verdict, Verdict::Inconclusive);
    assert!(j.peak_unconfirmed);
    assert_eq!(j.reasons, ["L2 implied peak: fewer than 2 loads"]);
}

#[test]
fn no_loads_is_inconclusive() {
    assert_eq!(judge(&[], G).verdict, Verdict::Inconclusive);
}

#[test]
fn a_count_read_over_part_of_the_window_is_inconclusive_and_says_why() {
    let mut p = loads();
    p[2].count_shortfalls
        .insert(SECTORS.into(), "read over 80% of the window".into());
    let j = judge(&p, G);
    assert_eq!(j.verdict, Verdict::Inconclusive);
    assert_eq!(
        j.reasons,
        [format!(
            "L2 at 11 SMs: the count {SECTORS}: read over 80% of the window"
        )]
    );
}

#[test]
fn a_peak_count_that_is_zero_or_not_finite_is_inconclusive_naming_the_input() {
    for bad in [0.0, f64::NAN, f64::INFINITY] {
        let mut p = loads();
        p[1].count_rates.insert(PEAK.into(), bad);
        let j = judge(&p, G);
        assert_eq!(j.verdict, Verdict::Inconclusive, "{bad}");
        assert_eq!(
            j.reasons,
            [format!(
                "L2 at 23 SMs: the count {PEAK} reads {bad}; it must be finite and above 0"
            )]
        );
    }
}

const GA100: Geometry = Geometry {
    cc: (8, 0),
    table: None,
    sms: 108,
    ..G
};

/// `loads()` as a GA100 counts them: the SM-sourced sectors read what was launched, and
/// the plain count reads `plain` times that, for the sectors that cross the partitions.
fn ga100_loads(plain: f64) -> Vec<Point> {
    let mut p = loads();
    for q in &mut p {
        let rates = &mut q.count_rates;
        let (sectors, peak) = (rates[SECTORS], rates[PEAK]);
        rates.insert(TEX_SECTORS.to_string(), sectors);
        rates.insert(TEX_PEAK.to_string(), peak);
        rates.insert(SECTORS.to_string(), sectors * plain);
    }
    p
}

#[test]
fn compute_capability_8_0_is_judged_on_the_sm_sourced_sectors() {
    let j = judge(&ga100_loads(1.45), GA100);
    assert_eq!(j.verdict, Verdict::Pass, "{:?}", j.checks);
    assert!(lines(&j).contains(&"L2 counted over launched at 46 SMs: 1.00; tolerance: 1%"));
    let plain = judge(&ga100_loads(1.45), G);
    assert_eq!(plain.verdict, Verdict::Fail, "{:?}", plain.checks);
    assert!(
        plain.reasons.iter().any(|r| r.contains("1.45")),
        "{:?}",
        plain.reasons
    );
}

#[test]
fn a_ga100_load_without_the_sm_sourced_count_is_inconclusive_naming_it() {
    let mut p = ga100_loads(1.0);
    p[0].count_rates.remove(TEX_SECTORS);
    let j = judge(&p, GA100);
    assert_eq!(j.verdict, Verdict::Inconclusive);
    assert!(
        j.reasons.iter().any(|r| r.contains(TEX_SECTORS)),
        "{:?}",
        j.reasons
    );
}

const GH100: Geometry = Geometry {
    cc: (9, 0),
    table: None,
    sms: 132,
    ..G
};

#[test]
fn compute_capability_9_0_is_judged_on_the_sm_sourced_sectors() {
    let j = judge(&ga100_loads(1.45), GH100);
    assert_eq!(j.verdict, Verdict::Pass, "{:?}", j.checks);
    assert!(lines(&j).contains(&"L2 counted over launched at 46 SMs: 1.00; tolerance: 1%"));
}

#[test]
fn the_reading_comes_from_the_sector_count_over_its_peak() {
    let mut p = load(46, 4e8, 0.0, 5e8, 4e8, 0.0);
    read_counts(&mut p, G);
    assert_eq!(p.counter_pct, Some(80.0));
    assert_eq!(p.unit_readings["L2"], 80.0);
}

#[test]
fn ga10x_reads_half_the_count_over_cupti_s_peak() {
    let mut p = load(72, 4e8, 0.0, 5e8, 4e8, 0.0);
    read_counts(&mut p, Geometry { cc: (8, 6), ..G });
    assert_eq!(p.counter_pct, Some(40.0));
}

#[test]
fn ga100_reads_the_sectors_the_sms_sent() {
    let mut p = load(108, 4e8, 0.0, 5e8, 9e8, 0.0);
    p.count_rates.insert(TEX_SECTORS.into(), 4e8);
    p.count_rates.insert(TEX_PEAK.into(), 5e8);
    read_counts(&mut p, Geometry { cc: (8, 0), ..G });
    assert_eq!(p.counter_pct, Some(80.0));
}

#[test]
fn a_load_without_the_peak_count_keeps_its_reading() {
    let mut p = load(46, 4e8, 55.0, 5e8, 4e8, 0.0);
    p.count_rates.remove(PEAK);
    read_counts(&mut p, G);
    assert_eq!(p.counter_pct, Some(55.0));
}

#[test]
fn the_counts_the_judge_reads_are_the_ones_each_table_samples() {
    use crate::collect::nvidia::units::TABLES;
    for (key, cc) in [
        ("Ampere GA100", (8, 0)),
        ("Hopper", (9, 0)),
        ("Blackwell", (12, 0)),
        ("Ampere", (8, 6)),
    ] {
        let table = TABLES.iter().find(|t| t.key == key).unwrap();
        let sampled: Vec<&str> = (table.calibrate_counts().iter())
            .filter_map(|c| match c.recipe {
                crate::collect::Recipe::Count { metric, .. } => Some(metric),
                _ => None,
            })
            .collect();
        let (sectors, peak) = sector_counts(cc);
        assert!(
            sampled.contains(&sectors) && sampled.contains(&peak),
            "{key}"
        );
    }
}
