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

const CLOCK_MHZ: f64 = 2100.0;
const MATRIX_FLOPS_PER_CU_CLOCK: f64 = crate::collect::amd::chips::MI300X.matrix_flops;
const LDS_BYTES_PER_CU_CLOCK: f64 = crate::collect::amd::chips::MI300X.lds_bytes;

/// A one-second load on `cus` of the 304 CUs, each doing `per_cu_clock` of the work a clock,
/// against a peak of `peak` a CU a clock: the counter reads the share of all CUs' peak the
/// work fills, less `slack` points at full load.
fn point(cus: u32, per_cu_clock: f64, peak: f64, counted: Option<&[&str]>) -> Point {
    let clocks = CLOCK_MHZ * 1e6;
    let work = per_cu_clock * f64::from(cus) * clocks;
    let capacity = peak * 304.0 * clocks;
    let mut p = Point {
        blocks: cus,
        window_s: 1.0,
        counter_window_s: Some(1.0),
        work,
        counter_pct: Some(100.0 * work / capacity),
        clock_mhz: Some(CLOCK_MHZ),
        coverage: Some(0.999),
        smids_distinct: true,
        ..Point::default()
    };
    if let Some([only]) = counted {
        p.count_rates.insert((*only).to_string(), work);
    }
    if let Some([first, second]) = counted {
        p.count_rates.insert((*first).to_string(), work * 2.0 / 3.0);
        p.count_rates
            .insert((*second).to_string(), work * 2.0 / 3.0);
    }
    p
}

const CUS: [u32; 4] = [304, 152, 76, 4];

/// Loads that fill 97.6% of `peak` on every CU.
fn pipe_loads(peak: f64) -> Vec<Point> {
    let counts = [
        "SQ_VALU_MFMA_BUSY_CYCLES",
        "SQ_LDS_IDX_ACTIVE",
        "SQ_LDS_BANK_CONFLICT",
    ];
    let mut points = CUS.map(|c| point(c, peak * 0.976, peak, None)).to_vec();
    for p in &mut points {
        for c in counts {
            p.count_rates.insert(c.to_string(), 1.0);
        }
    }
    points
}

#[test]
fn matrix_reading_the_flops_launched_passes_and_a_stray_load_fails() {
    let j = judge_matrix(&pipe_loads(MATRIX_FLOPS_PER_CU_CLOCK), G);
    assert_eq!(j.verdict, Verdict::Pass, "{:?}", j.reasons);
    assert_eq!(j.checks[0], "Matrix ceiling: 97.6%; minimum: 90%");
    let mut points = pipe_loads(MATRIX_FLOPS_PER_CU_CLOCK);
    points[1].counter_pct = Some(40.0);
    let j = judge_matrix(&points, G);
    assert_eq!(j.verdict, Verdict::Fail);
    assert!(j.reasons[0].starts_with("Matrix at 152 CUs: 40.00%; work implies: 48.80%"));
}

#[test]
fn lds_is_judged_against_128_bytes_a_cu_a_clock() {
    let j = judge_lds(&pipe_loads(LDS_BYTES_PER_CU_CLOCK), G);
    assert_eq!(j.verdict, Verdict::Pass, "{:?}", j.reasons);
    let j = judge_lds(&pipe_loads(MATRIX_FLOPS_PER_CU_CLOCK), G);
    assert_eq!(j.verdict, Verdict::Fail);
}

#[test]
fn lds_at_93_percent_fails_the_ceiling_of_95_and_at_96_passes() {
    use crate::calibrate::judge::measured_on;
    let row = measured_on(LDS, (0, 0), Some("gfx942")).unwrap();
    assert_eq!(row.ceiling_pct, 95.0);
    let at = |share: f64| {
        let mut points = pipe_loads(LDS_BYTES_PER_CU_CLOCK);
        for p in &mut points {
            let scale = share / 97.6;
            p.work *= scale;
            p.counter_pct = p.counter_pct.map(|c| c * scale);
        }
        judge_lds(&points, G).verdict
    };
    assert_eq!(at(93.0), Verdict::Fail);
    assert_eq!(at(96.0), Verdict::Pass);
}

#[test]
fn vector_counting_its_work_and_reaching_the_ceiling_passes() {
    let c = Some(VECTOR_COUNTED.counts);
    let points: Vec<Point> = CUS.map(|n| point(n, 1.63, 1.63, c)).to_vec();
    let j = judge_vector(&points, G);
    assert_eq!(j.verdict, Verdict::Pass, "{:?}", j.reasons);
    assert!(j.checks.contains(
        &"Vector (FP32, int) counted over launched at 304 CUs: 1.00; tolerance: 1%".to_string()
    ));
}

#[test]
fn vector_counting_five_percent_over_its_work_fails() {
    let c = Some(VECTOR_COUNTED.counts);
    let mut points: Vec<Point> = CUS.map(|n| point(n, 1.63, 1.63, c)).to_vec();
    for p in &mut points {
        *p.count_rates.get_mut(VECTOR_COUNTED.counts[0]).unwrap() *= 1.05;
    }
    let j = judge_vector(&points, G);
    assert_eq!(j.verdict, Verdict::Fail);
}

#[test]
fn l2_counts_requests_against_its_own_ceiling() {
    let c = Some(L2_COUNTED.counts);
    let points: Vec<Point> = CUS.map(|n| point(n, 0.75, 1.0, c)).to_vec();
    let j = judge_l2(&points, G);
    assert_eq!(j.verdict, Verdict::Pass, "{:?}", j.reasons);
    let low: Vec<Point> = CUS.map(|n| point(n, 0.5, 1.0, c)).to_vec();
    assert_eq!(judge_l2(&low, G).verdict, Verdict::Fail);
}

#[test]
fn the_judges_follow_the_unit_table() {
    let names: Vec<_> = JUDGES.iter().map(|j| j.unit).collect();
    let table: Vec<_> = crate::collect::amd::units::UNITS
        .iter()
        .map(|u| u.name)
        .collect();
    assert_eq!(names, table);
}

#[test]
fn a_cc_geometry_has_no_amd_row() {
    let g = Geometry {
        table: None,
        cc: (9, 0),
        ..G
    };
    let j = judge_matrix(&pipe_loads(MATRIX_FLOPS_PER_CU_CLOCK), g);
    assert_eq!(j.verdict, Verdict::Inconclusive);
}

#[test]
fn rows_of_one_gfx_target_share_its_per_cu_peaks() {
    for c in CHIPS {
        let g = Geometry {
            table: Some(c.target),
            ..G
        };
        let first = row(g).unwrap();
        assert_eq!(first.matrix_flops, c.matrix_flops, "{}", c.name);
        assert_eq!(first.lds_bytes, c.lds_bytes, "{}", c.name);
    }
    let other = Geometry {
        table: Some("gfx90a"),
        ..G
    };
    let p = &pipe_loads(MATRIX_FLOPS_PER_CU_CLOCK)[0];
    assert!(matrix_implied(p, other).is_none() && lds_implied(p, other).is_none());
}

#[test]
fn l2_sums_its_read_and_write_requests_and_needs_both() {
    let c = Some(L2_COUNTED.counts);
    let mut points: Vec<Point> = CUS.map(|n| point(n, 0.75, 1.0, c)).to_vec();
    let line = "L2 counted over launched at 304 CUs: 1.00; tolerance: 1%".to_string();
    assert!(judge_l2(&points, G).checks.contains(&line));
    for p in &mut points {
        p.count_rates.remove("TCP_TCC_WRITE_REQ");
    }
    let j = judge_l2(&points, G);
    assert_eq!(j.verdict, Verdict::Inconclusive);
    assert!(j
        .reasons
        .iter()
        .any(|r| r.contains("TCP_TCC_WRITE_REQ is missing")));
}

#[test]
fn the_judges_read_no_peak_twin_and_say_no_peak_per_sm_line() {
    assert!(VECTOR_COUNTED.peak.is_none() && L2_COUNTED.peak.is_none());
    let c = Some(VECTOR_COUNTED.counts);
    let points: Vec<Point> = CUS.map(|n| point(n, 1.63, 1.63, c)).to_vec();
    let j = judge_vector(&points, G);
    assert!(j.checks.iter().all(|l| !l.contains("per SM per cycle")));
}

#[test]
fn each_judge_holds_the_workload_that_makes_its_loads() {
    let units: Vec<_> = JUDGES.iter().map(|j| j.workload.unit).collect();
    assert_eq!(units, ["Matrix", "Vector", "L2", "LDS", "HBM"]);
}

#[test]
fn a_pipe_load_without_its_counts_is_inconclusive_naming_the_count() {
    let mut points = pipe_loads(MATRIX_FLOPS_PER_CU_CLOCK);
    points[1].count_rates.remove("SQ_VALU_MFMA_BUSY_CYCLES");
    let j = judge_matrix(&points, G);
    assert_eq!(j.verdict, Verdict::Inconclusive);
    assert_eq!(
        j.reasons,
        ["Matrix at 152 CUs: the count SQ_VALU_MFMA_BUSY_CYCLES is missing"]
    );
    let mut points = pipe_loads(LDS_BYTES_PER_CU_CLOCK);
    points[2].count_rates.remove("SQ_LDS_BANK_CONFLICT");
    points[2]
        .count_shortfalls
        .insert("SQ_LDS_IDX_ACTIVE".into(), "no reading".into());
    let j = judge_lds(&points, G);
    assert_eq!(j.verdict, Verdict::Inconclusive);
    assert_eq!(
        j.reasons,
        [
            "LDS at 76 CUs: the count SQ_LDS_IDX_ACTIVE: no reading",
            "LDS at 76 CUs: the count SQ_LDS_BANK_CONFLICT is missing"
        ]
    );
}

#[test]
fn a_sample_from_the_calibrate_layout_gives_every_judge_a_verdict() {
    use crate::collect::amd::rocprof::calibrate_layout;
    use crate::collect::Recipe;
    let layout = calibrate_layout(Some("gfx942"), "AMD Instinct MI300X");
    let keys: Vec<&str> = (layout.counts.iter())
        .filter_map(|c| match c.recipe {
            Recipe::Count { metric, .. } => Some(metric),
            _ => None,
        })
        .collect();
    let carried = |mut p: Point| {
        for k in &keys {
            p.count_rates.insert((*k).to_string(), p.work / 2.0);
        }
        p
    };
    let loads = |peak: f64| {
        CUS.map(|c| carried(point(c, peak * 0.976, peak, None)))
            .to_vec()
    };
    let judged = [
        judge_matrix(&loads(MATRIX_FLOPS_PER_CU_CLOCK), G),
        judge_lds(&loads(LDS_BYTES_PER_CU_CLOCK), G),
        judge_vector(&loads(1.63), G),
        judge_l2(&loads(1.0), G),
    ];
    for j in judged {
        assert!(
            j.reasons.iter().all(|r| !r.contains("is missing")),
            "{:?}",
            j.reasons
        );
    }
}
