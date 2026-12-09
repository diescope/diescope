use super::*;

#[test]
fn the_ptx_declares_the_entry_and_one_fma_per_chain_per_unrolled_step() {
    let ptx = fp32_ptx();
    assert!(ptx.contains(&format!(".visible .entry {ENTRY}(")));
    let loop_fmas = ptx.matches("fma.rn.f32 %f1, %f1,").count();
    assert_eq!(loop_fmas, UNROLL as usize);
    assert_eq!(FLOPS_PER_PASS, u64::from(CHAINS * UNROLL * 2));
}

#[test]
fn a_zeroed_stamp_has_no_span_and_a_written_one_decodes() {
    let s = stamps(&[10, 20, 3, 0, 0, 10, 20, 4, !50, 90]);
    assert_eq!((s[0].first_start_ns, s[0].last_end_ns), (None, None));
    assert_eq!(
        (s[1].first_start_ns, s[1].last_end_ns),
        (Some(50), Some(90))
    );
    assert_eq!(s[1].smid, 4);
}

#[test]
fn the_new_units_have_rows_on_gb205_ga10x_ga100_gh100_ada_and_gb100() {
    for unit in ["Int/logic", "Load/store", "Tensor", "L2"] {
        let on: Vec<_> = (MEASURED.iter())
            .filter(|m| m.unit == unit && !matches!(m.on, On::Table(_)))
            .map(|m| match m.on {
                On::Cc(major, minor) => (major, minor),
                On::EveryFp32Cc | On::Table(_) => panic!("{unit} is not keyed by a cc"),
            })
            .collect();
        assert_eq!(
            on,
            [(12, 0), (8, 6), (8, 0), (9, 0), (8, 9), (10, 0), (10, 3)],
            "{unit}"
        );
    }
}

#[test]
fn fp32_and_dram_are_measured_on_every_compute_capability_with_a_lane_count() {
    for unit in ["FP32", "DRAM"] {
        let rows: Vec<_> = MEASURED.iter().filter(|m| m.unit == unit).collect();
        assert!(matches!(
            rows[..],
            [Measured {
                on: On::EveryFp32Cc,
                ..
            }]
        ));
    }
}

#[test]
fn the_rows_carry_the_ceilings_the_judges_held() {
    let ceiling = |unit| {
        MEASURED
            .iter()
            .find(|m| m.unit == unit)
            .unwrap()
            .ceiling_pct
    };
    for (unit, pct) in [
        ("FP32", 90.0),
        ("DRAM", 80.0),
        ("Int/logic", 90.0),
        ("Load/store", 90.0),
        ("Tensor", 90.0),
        ("L2", 75.0),
    ] {
        assert_eq!(ceiling(unit), pct, "{unit}");
    }
}

#[test]
fn gb205s_rows_count_what_the_kernels_counted_before_rows_carried_it() {
    let per = |unit| MEASURED.iter().find(|m| m.unit == unit).unwrap().per_step;
    assert_eq!(per("Int/logic"), Some(256.0));
    assert_eq!(per("Tensor"), Some(16.0));
    for unit in ["FP32", "DRAM", "Load/store", "L2"] {
        assert_eq!(per(unit), None, "{unit}");
    }
}

#[test]
fn every_row_cites_where_its_numbers_came_from() {
    for m in &MEASURED {
        let dated = m.set_by.contains("2026-") && !m.set_by.contains("~/");
        let started = m.set_by.starts_with("Starting value") && m.copied_from.is_some();
        assert!(dated || started, "{}: {}", m.unit, m.set_by);
        assert!(!started || !m.set_by.contains("2026-"), "{}", m.unit);
    }
}

#[test]
fn ga10x_starts_from_gb205s_ceilings_and_counts_the_sm_86_loop() {
    let row = |unit| {
        MEASURED
            .iter()
            .find(|m| m.unit == unit && matches!(m.on, On::Cc(8, 6)))
    };
    for (unit, pct, per) in [
        ("Int/logic", 90.0, Some(258.0)),
        ("Load/store", 90.0, None),
        ("Tensor", 90.0, Some(16.0)),
        ("L2", 55.0, None),
    ] {
        let m = row(unit).unwrap();
        assert_eq!((m.ceiling_pct, m.per_step), (pct, per), "{unit}");
    }
}

#[test]
fn ga100s_rows_hold_their_ceilings_and_count_its_ptxas_mix() {
    let row = |unit| {
        (MEASURED.iter())
            .find(|m| m.unit == unit && matches!(m.on, On::Cc(8, 0)))
            .unwrap()
    };
    for (unit, pct) in [("Int/logic", 90.0), ("Load/store", 90.0), ("Tensor", 90.0)] {
        assert_eq!(row(unit).ceiling_pct, pct, "{unit}");
    }
    assert_eq!(row("L2").ceiling_pct, 40.0);
    assert_eq!(row("Int/logic").per_step, Some(258.0));
    assert_eq!(row("Tensor").per_step, Some(8.0));
}

#[test]
fn only_the_l2_rows_are_marked_peak_unconfirmed() {
    for m in MEASURED.iter().filter(|m| !matches!(m.on, On::Table(_))) {
        assert_eq!(
            m.peak_unconfirmed,
            m.unit == "L2",
            "{} {:?}",
            m.unit,
            m.set_by
        );
    }
}

#[test]
fn hoppers_rows_hold_the_first_runs_values() {
    let row = |unit| {
        (MEASURED.iter())
            .find(|m| m.unit == unit && matches!(m.on, On::Cc(9, 0)))
            .unwrap()
    };
    for (unit, pct) in [
        ("Int/logic", 90.0),
        ("Load/store", 90.0),
        ("Tensor", 90.0),
        ("L2", 60.0),
    ] {
        assert_eq!(row(unit).ceiling_pct, pct, "{unit}");
    }
    assert_eq!(row("Int/logic").per_step, Some(257.0));
    assert_eq!(row("Int/logic").alu_peak, Some(64));
    assert_eq!(row("Tensor").per_step, Some(6.0));
    assert_eq!(row("Load/store").per_step, None);
    assert_eq!(row("L2").per_step, None);
}

#[test]
fn ada_counts_the_loops_counter_and_compare_among_int_logics_instructions() {
    let row = |unit, cc| judge::measured(unit, cc).unwrap().per_step;
    assert_eq!(row("Int/logic", (8, 9)), Some(258.0));
    assert_eq!(row("Tensor", (8, 9)), Some(16.0));
}

#[test]
fn the_b200_l1_row_is_a_starting_value_copied_from_blackwell() {
    let l1 = |cc| {
        (MEASURED.iter())
            .find(|m| m.unit == "L1" && matches!(m.on, On::Cc(a, b) if (a, b) == cc))
            .unwrap()
    };
    let gb205 = l1((12, 0));
    assert_eq!(gb205.copied_from, None);
    let m = l1((10, 0));
    assert_eq!(m.copied_from, Some("Blackwell"));
    assert_eq!(
        (m.ceiling_pct, m.per_step, m.alu_peak, m.spread_min_sms),
        (
            gb205.ceiling_pct,
            gb205.per_step,
            gb205.alu_peak,
            gb205.spread_min_sms
        ),
    );
}

#[test]
fn the_b300_l1_row_is_measured_and_keeps_the_starting_ceiling() {
    let m = MEASURED
        .iter()
        .find(|m| m.unit == "L1" && matches!(m.on, On::Cc(10, 3)))
        .unwrap();
    assert_eq!((m.copied_from, m.ceiling_pct), (None, 90.0));
    assert!(m.set_by.contains("B300 SXM6"), "{}", m.set_by);
}

#[test]
fn the_l40s_l1_row_is_measured_and_keeps_the_starting_ceiling() {
    let m = MEASURED
        .iter()
        .find(|m| m.unit == "L1" && matches!(m.on, On::Cc(8, 9)))
        .unwrap();
    assert_eq!((m.copied_from, m.ceiling_pct), (None, 90.0));
    assert!(m.set_by.contains("L40S"), "{}", m.set_by);
}

#[test]
fn the_a100_l1_row_is_measured_and_keeps_the_starting_ceiling() {
    let m = MEASURED
        .iter()
        .find(|m| m.unit == "L1" && matches!(m.on, On::Cc(8, 0)))
        .unwrap();
    assert_eq!((m.copied_from, m.ceiling_pct), (None, 90.0));
    assert!(m.set_by.contains("A100"), "{}", m.set_by);
}

#[test]
fn the_h100_and_a10_l1_rows_are_measured_and_keep_the_starting_ceiling() {
    for (cc, chip) in [((9, 0), "H100"), ((8, 6), "A10")] {
        let m = MEASURED
            .iter()
            .find(|m| m.unit == "L1" && matches!(m.on, On::Cc(a, b) if (a, b) == cc))
            .unwrap();
        assert_eq!((m.copied_from, m.ceiling_pct), (None, 90.0), "{cc:?}");
        assert!(m.set_by.contains(chip), "{}", m.set_by);
    }
}

#[test]
fn only_the_b200_l1_row_is_still_copied() {
    let copied: Vec<_> = (MEASURED.iter())
        .filter(|m| m.unit == "L1" && m.copied_from.is_some())
        .map(|m| match m.on {
            On::Cc(a, b) => (a, b),
            On::EveryFp32Cc | On::Table(_) => unreachable!(),
        })
        .collect();
    assert_eq!(copied, [(10, 0)]);
}

#[test]
fn gfx942_has_five_rows_and_every_peak_without_a_document_is_unconfirmed() {
    let rows: Vec<_> = (MEASURED.iter())
        .filter(|m| matches!(m.on, On::Table("gfx942")))
        .map(|m| (m.unit, m.ceiling_pct, m.peak_unconfirmed))
        .collect();
    assert_eq!(
        rows,
        [
            ("Matrix", 90.0, false),
            ("Vector (FP32, int)", 95.0, true),
            ("L2", 60.0, true),
            ("LDS", 95.0, false),
            ("HBM", 70.0, true),
        ]
    );
    let names: Vec<_> = crate::collect::amd::units::UNITS
        .iter()
        .map(|u| u.name)
        .collect();
    assert_eq!(names, rows.iter().map(|r| r.0).collect::<Vec<_>>());
}

#[test]
fn a_table_row_never_answers_a_compute_capability_and_the_reverse() {
    use crate::calibrate::judge::measured_on;
    for cc in [(8, 0), (9, 0), (12, 0), (0, 0)] {
        assert!(measured_on("L2", cc, Some("gfx942")).is_some_and(|m| m.ceiling_pct == 60.0));
        assert!(measured_on("Matrix", cc, None).is_none());
    }
    assert!(measured_on("FP32", (9, 0), Some("gfx942")).is_none());
    assert_eq!(table_name("gfx942"), Some("gfx942"));
    assert_eq!(table_name("gfx90a"), None);
}

#[test]
fn only_the_matrix_and_l2_gfx942_rows_are_still_starting_values() {
    let rows: Vec<_> = (MEASURED.iter())
        .filter(|m| matches!(m.on, On::Table(_)))
        .collect();
    assert_eq!(rows.len(), 5);
    for m in rows {
        let starting = m.set_by.starts_with("Starting value");
        assert_eq!(m.copied_from.is_some(), starting, "{}", m.unit);
        assert_eq!(starting, ["Matrix", "L2"].contains(&m.unit), "{}", m.unit);
    }
}

#[test]
fn every_compute_capability_calibrate_accepts_has_a_row_for_every_workload() {
    let mut accepted = 0;
    for major in 0..20 {
        for minor in 0..10 {
            if crate::calibrate::refuse::family((major, minor)).is_none() {
                continue;
            }
            accepted += 1;
            for w in &WORKLOADS {
                let cc = (major, minor);
                assert!(
                    crate::calibrate::judge::measured(w.unit, cc).is_some(),
                    "{} has no row on {major}.{minor}",
                    w.unit
                );
            }
        }
    }
    assert_eq!(accepted, 7);
}

#[test]
fn every_workload_has_a_row_and_no_row_names_another_unit() {
    for w in &WORKLOADS {
        assert!(MEASURED.iter().any(|m| m.unit == w.unit), "{}", w.unit);
    }
    for m in &MEASURED {
        let workload = WORKLOADS.iter().any(|w| w.unit == m.unit);
        let judged = crate::calibrate::judge::amd::JUDGES
            .iter()
            .any(|j| j.unit == m.unit);
        let table = matches!(m.on, On::Table(_));
        assert!(if table { judged } else { workload }, "{}", m.unit);
    }
}
