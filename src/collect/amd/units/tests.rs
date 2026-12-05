use super::calc::*;
use super::*;
use crate::collect::catalog::UnitClass;
use std::collections::HashMap;

const MI300X: &str = "AMD Instinct MI300X";
const CUS: f64 = 304.0;

/// A recording in the probe sampler's long format (sample, `t0_ns`, `t1_ns`,
/// `realtime_ns`, counter, value, instances): cumulative reads, as (realtime ns, values
/// in `COUNTERS` order).
pub(in crate::collect::amd) fn reads(csv: &str) -> Vec<(u64, Vec<f64>)> {
    let mut out: Vec<(u64, Vec<f64>)> = Vec::new();
    let mut last = None;
    for l in csv
        .lines()
        .filter(|l| !l.starts_with('#') && !l.starts_with("sample"))
    {
        let f: Vec<&str> = l.split(',').collect();
        let (n, t): (u64, u64) = (f[0].parse().unwrap(), f[3].parse().unwrap());
        if last != Some(n) {
            out.push((t, vec![f64::NAN; COUNTERS.len()]));
            last = Some(n);
        }
        if let Some(i) = COUNTERS.iter().position(|c| *c == f[4]) {
            out.last_mut().unwrap().1[i] = f[5].parse().unwrap();
        }
    }
    out
}

/// The median of each unit and diagnostic over the reads inside the recording's work
/// window (its `# window:` line), by name: the steady state without launch and drain.
fn medians(csv: &str) -> HashMap<&'static str, f64> {
    let window: Vec<f64> = (csv.lines())
        .find_map(|l| l.strip_prefix("# window: "))
        .map(|w| w.split(' ').map(|v| v.parse().unwrap()).collect())
        .unwrap();
    let inside = |t: u64| (window[0]..=window[1]).contains(&(t as f64 / 1e9));
    let r: Vec<_> = reads(csv).into_iter().filter(|(t, _)| inside(*t)).collect();
    let mut each = vec![Vec::new(); UNIT_CALCS.len() + DIAGNOSTIC_CALCS.len()];
    for w in r.windows(2) {
        let d: Vec<f64> = w[1].1.iter().zip(&w[0].1).map(|(b, a)| b - a).collect();
        for (e, v) in each.iter_mut().zip(values_over(&d, CUS, w[1].0 - w[0].0)) {
            e.push(v);
        }
    }
    let names = (UNITS.iter().map(|u| u.name).take(UNIT_CALCS.len()))
        .chain(DIAGNOSTICS.iter().map(|d| d.0));
    names
        .zip(each.into_iter().map(|mut e| {
            e.sort_by(f64::total_cmp);
            e[e.len() / 2]
        }))
        .collect()
}

fn near(got: f64, want: f64, what: &str) {
    assert!(
        (got - want).abs() <= 0.5,
        "{what}: {got}, want {want} ± 0.5"
    );
}

#[test]
fn known_work_reads_as_its_own_count() {
    const VECTOR: &str = "Vector (FP32, int)";
    near(
        medians(include_str!("../testdata/calib-fma.csv"))[VECTOR],
        99.9,
        "fma",
    );
    near(
        medians(include_str!("../testdata/calib-pk.csv"))[VECTOR],
        57.5,
        "pk",
    );
    near(
        medians(include_str!("../testdata/calib-mfma.csv"))["Matrix"],
        97.5,
        "mfma",
    );
    near(
        medians(include_str!("../testdata/calib-lds.csv"))["LDS"],
        98.0,
        "lds",
    );
    let copy = medians(include_str!("../testdata/calib-copy.csv"));
    near(copy["DRAM (L2 to fabric)"], 69.9, "copy");
}

#[test]
fn an_idle_mi300x_reads_0_on_every_counter_unit() {
    let m = medians(include_str!("../testdata/calib-idle.csv"));
    for u in &UNITS[..UNIT_CALCS.len()] {
        near(m[u.name], 0.0, u.name);
    }
}

#[test]
fn a_packed_fma_counts_once_on_vector() {
    let m = medians(include_str!("../testdata/calib-pk.csv"));
    assert!(m["Vector (FP32, int)"] < 60.0);
    assert!(m["FP32 instructions"] < 100.0);
}

#[test]
fn a_missing_counter_reads_nan_not_zero() {
    let mut raw = vec![1.0; COUNTERS.len()];
    raw[5] = f64::NAN;
    assert!(values_over(&raw, CUS, 1)[1].is_nan(), "Vector");
    assert!(
        values_over(&vec![0.0; COUNTERS.len()], CUS, 1)[0].is_nan(),
        "no clock"
    );
}

#[test]
fn each_unit_has_its_key_and_class() {
    let l = layout_for(Some("gfx942"), MI300X);
    let want = [
        ("Matrix", "tensor", UnitClass::Compute),
        ("Vector (FP32, int)", "fp32", UnitClass::Compute),
        ("L2", "l2", UnitClass::Memory),
        ("LDS", "lds", UnitClass::Memory),
        ("HBM", "dram", UnitClass::Memory),
    ];
    assert_eq!(l.n_units(), want.len());
    for (i, (name, key, class)) in want.iter().enumerate() {
        assert_eq!(
            (l.chip_units[i], l.key(name), l.class(i)),
            (*name, key.to_string(), *class)
        );
    }
}

#[test]
fn the_diagnostics_sit_outside_the_units() {
    let l = layout_for(Some("gfx942"), MI300X);
    let keys: Vec<_> = l.diagnostics.iter().map(|d| l.key(d)).collect();
    assert_eq!(
        keys,
        [
            "gpu_busy",
            "cu_busy",
            "fp32_instructions",
            "dram_l2_to_fabric",
            "clock_vs_rated"
        ]
    );
    assert_eq!(l.diagnostic_definitions.len(), keys.len());
    assert_eq!(l.len(), UNITS.len() + DIAGNOSTICS.len());
}

#[test]
fn the_calcs_line_up_with_the_table() {
    assert_eq!(UNIT_CALCS.len() + 1, UNITS.len());
    assert_eq!(DIAGNOSTIC_CALCS.len(), DIAGNOSTICS.len());
    for u in UNITS {
        assert!(u.note.starts_with(u.name), "{}", u.name);
    }
}

#[test]
fn the_units_not_checked_on_known_work_say_so() {
    let unchecked: Vec<_> = (UNITS.iter())
        .filter(|u| u.note.ends_with("Its peak isn't confirmed yet."))
        .map(|u| u.name)
        .collect();
    assert_eq!(unchecked, ["Vector (FP32, int)", "L2"]);
    assert!(UNITS[1]
        .note
        .contains("Each instruction counts once against that rate"));
    let l = layout_for(Some("gfx942"), MI300X);
    assert_eq!(l.unit_info.len(), l.n_units());
    assert!(l
        .unit_info
        .iter()
        .all(|i| i.recipe.is_none() && i.note.is_some()));
}

#[test]
fn only_an_mi300x_on_gfx942_has_a_table() {
    assert!(has_table(Some("gfx942"), "AMD Instinct MI300X VF"));
    for (arch, name) in [
        ("gfx942", "AMD Instinct MI325X"),
        ("gfx942", "AMD Instinct MI300A"),
        ("gfx1100", "AMD Radeon RX 7900"),
        ("gfx90a", "AMD Instinct MI250X"),
    ] {
        assert!(!has_table(Some(arch), name), "{name}");
        assert_eq!(layout_for(Some(arch), name).len(), 0, "{name}");
    }
    assert!(!has_table(None, MI300X));
}

#[test]
fn intervals_under_10_are_refused_on_amd() {
    for ms in [1, 5, 9] {
        assert_eq!(
            check_interval(ms).unwrap_err(),
            format!("--interval-ms needs at least 10 on AMD, got {ms}")
        );
    }
    assert!(check_interval(10).is_ok());
}
