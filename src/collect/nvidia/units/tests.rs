use super::*;

// The submetric every percent value carries, whatever its rollup (avg, or sum for DRAM
// bytes).
const PCT: &str = ".pct_of_peak_sustained_elapsed";
const PASSES: &str = include_str!("../testdata/pm-passes.txt");
const STATUS: &str = include_str!("../testdata/pm-status.txt");

/// Recorded lines as their first two space-separated fields and the rest.
fn recorded(text: &'static str) -> Vec<(&'static str, &'static str, &'static str)> {
    text.lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
        .map(|l| {
            let mut f = l.splitn(3, ' ');
            (f.next().unwrap(), f.next().unwrap(), f.next().unwrap())
        })
        .collect()
}

/// Every table has a unit per `UNITS` entry and a metric per diagnostic, in the layout's
/// order, and a unit that measures something wider than its name says so in a note that
/// starts with its name.
#[test]
fn every_table_has_a_unit_per_unit_and_a_metric_per_diagnostic() {
    for t in TABLES {
        assert_eq!(t.units.len(), UNITS.len(), "{}", t.arch);
        assert_eq!(t.diagnostics.len(), DIAGNOSTICS.len(), "{}", t.arch);
        // Every metric is a percent of peak but the counts and the byte counters a unit
        // reads as traffic, which are raw.
        let mut raw: Vec<&str> = t.counts.iter().filter_map(|c| metric(&c.recipe)).collect();
        for u in t.units {
            if let Recipe::BytesOverPeak { read, write } = u.recipe {
                raw.extend([read, write]);
            }
        }
        assert!(
            t.metrics()
                .iter()
                .all(|m| m.ends_with(PCT) || raw.contains(m)),
            "{}",
            t.arch
        );
        assert!(t.counts.iter().all(|c| matches!(
            c.recipe,
            Recipe::Count {
                quantity: "bytes",
                ..
            }
        )));
        for (u, (name, kind)) in t.units.iter().zip(UNITS) {
            // A wider unit keeps its place and its kind, and says so.
            assert_eq!(u.kind, *kind, "{} {}", t.arch, u.name);
            assert!(u.name == *name || u.note.is_some(), "{} {}", t.arch, u.name);
            if let Some(n) = u.note {
                assert!(n.starts_with(u.name), "{} {}: {n}", t.arch, u.name);
            }
        }
    }
    // Each table's key picks its layout (`key_for`). The layout says how every value is
    // read, the video engines from NVML.
    for t in TABLES {
        let l = layout_for(Some(t.key));
        assert_eq!(l.chip_units, t.names());
        assert_eq!(l.diagnostics, t.diagnostic_names());
        assert_eq!(l.diagnostics.len(), l.diagnostic_definitions.len());
        assert_eq!(l.diagnostics.len(), l.diagnostic_recipes.len());
        assert_eq!(l.unit_info.len(), l.n_units());
        assert_eq!(
            l.unit_info[UNITS.len()].recipe,
            Some(Recipe::Device {
                tool: "nvml",
                field: "encoder_utilization",
            })
        );
        assert_eq!(l.counts.len(), t.counts.len());
        assert_eq!(
            l.len(),
            t.plan(Some(1e12)).unwrap().values(&[]).len() + VIDEO_UNITS.len()
        );
    }
}

/// Tables are found by NVML's architecture name, which nvml.rs takes from
/// nvml-wrapper's variant names, then by compute capability. Each architecture has one
/// general table, and every key is distinct.
#[test]
fn table_architectures_are_nvml_names() {
    use nvml_wrapper::enums::device::DeviceArchitecture as A;
    let nvml: Vec<String> = [A::Turing, A::Ampere, A::Ada, A::Hopper, A::Blackwell]
        .iter()
        .map(|a| format!("{a:?}"))
        .collect();
    for t in TABLES {
        assert!(nvml.iter().any(|n| n == t.arch), "{}", t.arch);
    }
    for arch in &nvml {
        let general = TABLES
            .iter()
            .filter(|t| t.arch == arch && t.compute.is_empty());
        assert_eq!(general.count(), 1, "{arch}");
    }
    let mut keys: Vec<&str> = TABLES.iter().map(|t| t.key).collect();
    keys.sort_unstable();
    keys.dedup();
    assert_eq!(keys.len(), TABLES.len());
}

/// GA100 and GA102 are both Ampere to NVML; compute capability picks GA100's table, and
/// anything else, or no compute capability, the general one.
#[test]
fn compute_capability_picks_the_table() {
    let key = |arch, cc| key_for(Some(arch), cc);
    assert_eq!(key("Ampere", Some((8, 0))), Some("Ampere GA100"));
    assert_eq!(key("Ampere", Some((8, 6))), Some("Ampere"));
    // GA10B (Orin) is 8.7: Ampere's general table.
    assert_eq!(key("Ampere", Some((8, 7))), Some("Ampere"));
    assert_eq!(key("Ada", Some((8, 9))), Some("Ada"));
    assert_eq!(key("Hopper", Some((9, 1))), Some("Hopper"));
    assert_eq!(key("Ampere", None), Some("Ampere"));
    assert_eq!(key("Hopper", Some((9, 0))), Some("Hopper"));
    assert_eq!(key("Blackwell", Some((12, 0))), Some("Blackwell"));
    assert_eq!(key("Blackwell", Some((10, 0))), Some("Blackwell GB100"));
    assert_eq!(key("Blackwell", Some((10, 3))), Some("Blackwell GB100"));
    for chip in ["GB100", "GB102", "GB110", "GB112"] {
        assert_eq!(table_for(chip).unwrap().key, "Blackwell GB100", "{chip}");
    }
    assert_eq!(key("Volta", Some((7, 0))), None);
    assert_eq!(key_for(None, Some((8, 0))), None);
    // Each key's layout is its table's.
    let ga100 = layout_for(key("Ampere", Some((8, 0))));
    assert_eq!(
        ga100.diagnostics,
        table_for("GA100").unwrap().diagnostic_names()
    );
}

/// A diagnostic may be left out only when nothing else reads its metric: Hopper's FMA
/// halves make its FP32 unit, so they stay.
#[test]
fn only_diagnostics_nothing_else_reads_are_optional() {
    let names =
        |t: &UnitTable| -> Vec<&str> { t.optional_diagnostics().iter().map(|d| d.0).collect() };
    let ga100 = table_for("GA100").unwrap();
    assert_eq!(names(ga100), ga100.diagnostic_names());
    let hopper = names(table_for("GH100").unwrap());
    assert!(!hopper.contains(&"FMA heavy") && !hopper.contains(&"FMA lite"));
    for t in TABLES {
        let units: Vec<(&str, Recipe)> = t.units.iter().map(|u| (u.name, u.recipe)).collect();
        let needed = Plan::new(&units, &[], t.counts, Some(1.0)).unwrap();
        for (name, m) in t.optional_diagnostics() {
            assert!(!needed.metrics().contains(&m), "{} {name}", t.key);
        }
    }
}

#[test]
fn values_follow_the_layout() {
    // Turing: one metric per value, but L1, the wavefront counter doubled, and DRAM, which
    // two byte counters make: a share of the peak over the sample's span.
    let t = table_for("TU104").unwrap().plan(Some(1e12)).unwrap();
    assert_eq!(t.metrics().len(), 10);
    let mut raw: Vec<f64> = (0..10).map(f64::from).collect();
    // 300 GB read and 100 GB written in 1 s, of a peak of 1 TB/s.
    raw[6] = 3e11;
    raw[7] = 1e11;
    let v = t.values_over(&raw, Some(1_000_000_000));
    assert_eq!(v, [0.0, 1.0, 2.0, 3.0, 8.0, 5.0, 40.0, 8.0, 9.0]);
    // Blackwell: one metric per value too, FP32 the whole pipe's; the halves are
    // diagnostics, then DRAM throughput, then the DRAM byte count.
    let b = table_for("GB205").unwrap().plan(Some(1e12)).unwrap();
    assert_eq!(b.metrics().len(), 13);
    let raw: Vec<f64> = (0..13).map(f64::from).collect();
    assert_eq!(b.values(&raw), raw);
    // A broken or missing value stays NaN.
    let mut broken = raw.clone();
    broken[1] = f64::NAN;
    assert!(b.values(&broken)[1].is_nan());
    let v = b.values(&raw[..1]);
    assert_eq!(v.len(), 13);
    assert!(v[1].is_nan());
}

/// L1 is the LSU data pipe's wavefronts as a share of their peak, which 64- and 128-bit
/// loads reach on an RTX A5500 (GA102): 99.85% under 128-bit shared-memory loads, what
/// Nsight Compute's L1/TEX throughput read. On a Tesla T4 (Turing) every load and store
/// tested topped out at half that peak, 49.75%, while L1/TEX throughput read 99.5%, so
/// Turing's L1 is the counter doubled.
#[test]
fn l1_is_the_data_pipe_wavefronts_doubled_on_turing() {
    const WAVEFRONTS: &str = "l1tex__data_pipe_lsu_wavefronts.avg.pct_of_peak_sustained_elapsed";
    let l1 = UNITS.iter().position(|(n, _)| *n == "L1").unwrap();
    for t in TABLES {
        let plan = t.plan(Some(1e12)).unwrap();
        let mut raw = vec![0.0; plan.metrics().len()];
        let at = plan.metrics().iter().position(|m| *m == WAVEFRONTS);
        raw[at.unwrap_or_else(|| panic!("{}: no L1 wavefronts", t.key))] = 49.75;
        let read = plan.values_over(&raw, Some(1_000_000_000))[l1];
        let want = if t.arch == "Turing" { 99.5 } else { 49.75 };
        assert_eq!(read, want, "{}", t.key);
    }
}

/// A table that reads a unit as traffic can't open without the GPU's peak memory bandwidth,
/// and says why; the others don't need it.
#[test]
fn only_turing_needs_the_memory_peak() {
    for t in TABLES {
        let wants = t.arch == "Turing";
        let e = t.plan(None);
        assert_eq!(e.is_err(), wants, "{}", t.key);
        if wants {
            assert_eq!(
                e.err().unwrap(),
                "DRAM: the GPU's peak memory bandwidth isn't known"
            );
        }
    }
}

/// CUPTI's host API, recorded (cupti/README.md): on every chip a table lists, the
/// table's exact metrics, rollup and submetric included, fit one pass. CUPTI rejects an
/// unknown name there, so this also checks every name on every chip. A table change
/// fails here until the answers are recorded again.
#[test]
fn every_table_fits_one_pass_on_every_chip_it_lists() {
    let recorded = recorded(PASSES);
    for t in TABLES {
        for chip in t.chips {
            let (_, passes, metrics) = recorded
                .iter()
                .find(|(c, ..)| c == chip)
                .unwrap_or_else(|| panic!("{chip}: not recorded; see cupti/README.md"));
            assert_eq!(
                *metrics,
                t.metrics().join(","),
                "{chip}: table changed since recorded"
            );
            assert_eq!(*passes, "1", "{chip} ({}): passes", t.arch);
        }
    }
}

/// And each exact name on its own: valid, and not marked DEPRECATED, on every chip.
#[test]
fn every_metric_is_current_on_every_chip_it_lists() {
    let recorded = recorded(STATUS);
    for t in TABLES {
        for chip in t.chips {
            for m in t.metrics() {
                let status = recorded
                    .iter()
                    .find(|(c, _, n)| c == chip && *n == m)
                    .map(|(_, s, _)| *s)
                    .unwrap_or_else(|| panic!("{chip} {m}: not recorded; see cupti/README.md"));
                assert_eq!(status, "ok", "{chip} ({}): {m}", t.arch);
            }
        }
    }
}

/// The calibrate pass's L1 counts are recorded valid on every chip the tables list.
#[test]
fn the_l1_calibrate_counts_are_current_on_every_chip() {
    let recorded = recorded(STATUS);
    for t in TABLES {
        let l1: Vec<&str> = (t.calibrate_counts().iter())
            .filter(|c| c.unit == "l1")
            .filter_map(|c| metric(&c.recipe))
            .collect();
        assert_eq!(l1.len(), 2, "{}", t.arch);
        for chip in t.chips {
            for m in &l1 {
                let seen = recorded.iter().find(|(c, _, n)| c == chip && n == m);
                assert_eq!(seen.map(|(_, s, _)| *s), Some("ok"), "{chip}: {m}");
            }
        }
    }
}

#[test]
fn chips_without_a_table_are_refused_plainly() {
    for chip in ["GV100", "TU116"] {
        let e = table_for(chip).unwrap_err().to_string();
        assert!(
            e.starts_with(&format!(
                "Diescope has no unit counters for the {chip} chip yet"
            )),
            "{e}"
        );
    }
    let e = table_for("GV100").unwrap_err().to_string();
    assert!(e.contains("Turing (TU102, TU104, TU106)"), "{e}");
}

#[test]
fn calibrate_counts_follow_the_tables_own() {
    for t in TABLES {
        let extra = t.calibrate_counts();
        let n = if matches!(t.key, "Ampere GA100" | "Hopper" | "Blackwell GB100") {
            11
        } else {
            10
        };
        assert_eq!(extra.len(), n, "{}", t.key);
        let plain = t.plan(Some(1e12)).unwrap();
        let with = t.plan_with(Some(1e12), extra).unwrap();
        assert_eq!(with.metrics().len(), plain.metrics().len() + n, "{}", t.key);
        let raw: Vec<f64> = (0..with.metrics().len()).map(|i| i as f64).collect();
        assert_eq!(with.values(&raw).len(), plain.values(&raw).len() + n);
        let metrics: Vec<&str> = extra
            .iter()
            .filter_map(|c| match c.recipe {
                Recipe::Count { metric, .. } => Some(metric),
                _ => None,
            })
            .collect();
        let (sectors, peak) = if matches!(t.key, "Ampere GA100" | "Hopper" | "Blackwell GB100") {
            (
                "lts__t_sectors_srcunit_tex.sum",
                "lts__t_sectors_srcunit_tex.sum.peak_sustained_elapsed",
            )
        } else {
            (
                "lts__t_sectors.sum",
                "lts__t_sectors.sum.peak_sustained_elapsed",
            )
        };
        for m in [
            "sm__inst_executed_pipe_lsu.sum",
            "sm__inst_executed_pipe_lsu.sum.peak_sustained_elapsed",
            "l1tex__data_pipe_lsu_wavefronts.sum",
            "l1tex__data_pipe_lsu_wavefronts.sum.peak_sustained_elapsed",
            sectors,
            peak,
            "lts__t_sectors.sum",
            "sm__cycles_elapsed.sum",
            "lts__cycles_elapsed.sum",
        ] {
            assert!(metrics.contains(&m), "{}: {m}", t.key);
        }
        assert!(!metrics.contains(&"lts__t_sectors_srcunit_ltcfabric.sum"));
        let v2 = metrics.iter().filter(|m| m.contains("_v2")).count();
        assert_eq!(v2, if t.key == "Ada" { 2 } else { 0 }, "{}", t.key);
    }
}

/// A metric's base name: the rollups CUPTI takes on it (`.sum`, `.avg`, `.peak_...`) off.
fn base_name(metric: &str) -> &str {
    metric.split('.').next().unwrap()
}

#[test]
fn hoppers_counters_are_all_in_gh100s_pm_sampling_list() {
    let allowed: Vec<&str> =
        include_str!("../../../calibrate/testdata/gh100_pm_sampling_metrics.txt")
            .lines()
            .collect();
    let t = TABLES.iter().find(|t| t.key == "Hopper").unwrap();
    let plan = t.plan_with(Some(1e12), t.calibrate_counts()).unwrap();
    for m in plan.metrics() {
        assert!(allowed.contains(&base_name(m)), "{m}");
    }
}

/// Every count calibrate adds to the GB100 table is recorded current on each of its chips,
/// by CUPTI's host API with no GPU.
#[test]
fn gb100_calibrate_counts_are_current_on_every_chip_it_lists() {
    let recorded = recorded(STATUS);
    let t = TABLES.iter().find(|t| t.key == "Blackwell GB100").unwrap();
    for chip in t.chips {
        for c in t.calibrate_counts() {
            let Recipe::Count { metric, .. } = c.recipe else {
                continue;
            };
            let status = recorded
                .iter()
                .find(|(ch, _, n)| ch == chip && *n == metric)
                .map(|(_, s, _)| *s)
                .unwrap_or_else(|| panic!("{chip} {metric}: not recorded"));
            assert_eq!(status, "ok", "{chip}: {metric}");
        }
    }
}
