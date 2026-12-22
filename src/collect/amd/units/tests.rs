use super::calc::*;
use super::*;
use crate::collect::catalog::UnitClass;

const MI300X: &str = "AMD Instinct MI300X";
const CUS: f64 = 304.0;
const XCDS: f64 = crate::collect::amd::chips::MI300X.xcds;

fn values_over(raw: &[f64], cus: f64, span_ns: u64) -> Vec<f64> {
    super::calc::values_over(&crate::collect::amd::chips::MI300X, raw, cus, span_ns)
}

fn ns(seconds: &str) -> u64 {
    (seconds.parse::<f64>().unwrap() * 1e9).round() as u64
}

/// The cumulative reads that give a run's `samples.csv` rows: each row's counter
/// increases are what its recorded percents need over its span (the unit math run
/// backwards, on `CUS`), summed into totals in `COUNTERS` order. One read before the
/// first row, one after each. Each is (ns on the run's clock, totals).
pub(in crate::collect::amd) fn reads(csv: &str) -> Vec<(u64, Vec<f64>)> {
    let mut lines = csv.lines();
    let head: Vec<&str> = lines.next().unwrap().split(',').collect();
    let mut out: Vec<(u64, Vec<f64>)> = Vec::new();
    for line in lines {
        let f: Vec<&str> = line.split(',').collect();
        let col = |name: &str| -> f64 {
            f[head.iter().position(|h| *h == name).unwrap()]
                .parse()
                .unwrap()
        };
        let (t0, t1) = (ns(f[0]), ns(f[1]));
        if out.is_empty() {
            out.push((t0, vec![0.0; COUNTERS.len()]));
        }
        let span = (t1 - t0) as f64 / 1e9;
        let grbm = col("clock_vs_rated_pct") / 100.0 * 2.1e9 * span * XCDS;
        let per_cu = |pct: f64, rate: f64| pct / 100.0 * rate * CUS * grbm / XCDS;
        let mut d = vec![0.0; COUNTERS.len()];
        let mut put = |name: &str, v: f64| d[COUNTERS.iter().position(|c| *c == name).unwrap()] = v;
        put("GRBM_COUNT", grbm);
        put("GRBM_GUI_ACTIVE", col("gpu_busy_pct") / 100.0 * grbm);
        put("SQ_VALU_MFMA_BUSY_CYCLES", per_cu(col("tensor_pct"), 4.0));
        put("SQ_ACTIVE_INST_VALU", per_cu(col("fp32_pct"), 1.63));
        put("SQ_LDS_IDX_ACTIVE", per_cu(col("lds_pct"), 1.0));
        put("SQ_BUSY_CU_CYCLES", per_cu(col("cu_busy_pct"), 1.0));
        put(
            "SQ_INSTS_VALU_FMA_F32",
            per_cu(col("fp32_instructions_pct"), 1.0),
        );
        // The run holds percents; these counts are made up to give l2_pct.
        let l2 = col("l2_pct") / 100.0 * 128.0 * 128.0 * grbm / XCDS;
        put("TCP_TCC_READ_REQ", l2 / 192.0);
        put("TCP_TCC_WRITE_REQ", l2 / 192.0);
        put(
            "TCC_EA0_RDREQ",
            col("dram_l2_to_fabric_pct") / 100.0 * 5.3e12 * span / 64.0,
        );
        let last = out.last().unwrap().1.clone();
        out.push((t1, last.iter().zip(&d).map(|(a, b)| a + b).collect()));
    }
    out
}

/// The time-weighted mean over a run of what `f` takes from each sample's
/// `values_over`: the whole run, idle ends included.
fn run_mean(csv: &str, f: impl Fn(&[f64]) -> f64) -> f64 {
    let (mut sum, mut time) = (0.0, 0.0);
    for w in reads(csv).windows(2) {
        let d: Vec<f64> = w[1].1.iter().zip(&w[0].1).map(|(b, a)| b - a).collect();
        let span = w[1].0 - w[0].0;
        let values = sample_values(values_over(&d, CUS, span), Some(0.0)).unwrap();
        sum += f(&values) * span as f64;
        time += span as f64;
    }
    sum / time
}

fn near(got: f64, want: f64, what: &str) {
    assert!(
        (got - want).abs() <= 0.1,
        "{what}: {got}, want {want} ± 0.1"
    );
}

#[test]
fn the_vector_unit_and_cu_busy_over_a_counter_valid_run() {
    let Some(run) = crate::fixtures::Capture::open(crate::env::AMD_RUN_DIR) else {
        return;
    };
    let csv = run.read("samples.csv");
    let die_util = |v: &[f64]| v[..UNITS.len()].iter().copied().fold(0.0, f64::max);
    let cu_busy = |v: &[f64]| v[UNITS.len() + 1];
    near(run_mean(&csv, die_util), 61.0, "DIE-Util");
    near(run_mean(&csv, |v| v[1]), 61.0, "Vector");
    near(run_mean(&csv, cu_busy), 91.3, "CU busy");
}

#[test]
fn the_run_rows_follow_the_layout_columns() {
    let Some(run) = crate::fixtures::Capture::open(crate::env::AMD_RUN_DIR) else {
        return;
    };
    let csv = run.read("samples.csv");
    let l = layout_for(Some("gfx942"), MI300X);
    let keys: Vec<String> = ["die_util"]
        .into_iter()
        .map(String::from)
        .chain(l.chip_units.iter().map(|u| l.key(u)))
        .chain(l.diagnostics.iter().map(|d| l.key(d)))
        .collect();
    let head: Vec<&str> = csv.lines().next().unwrap().split(',').collect();
    let want: Vec<String> = keys.iter().map(|k| format!("{k}_pct")).collect();
    assert_eq!(&head[2..], want, "columns after the two times");
}

#[test]
fn a_gpu_idle_at_the_start_of_a_run_reads_0_on_every_counter_unit() {
    let Some(run) = crate::fixtures::Capture::open(crate::env::AMD_RUN_DIR) else {
        return;
    };
    let csv = run.read("samples.csv");
    let mut idle = 0;
    for w in reads(&csv).windows(2) {
        let d: Vec<f64> = w[1].1.iter().zip(&w[0].1).map(|(b, a)| b - a).collect();
        let v = values_over(&d, CUS, w[1].0 - w[0].0);
        if v[UNIT_CALCS.len() + 1] == 0.0 {
            idle += 1;
            for (u, got) in UNITS.iter().zip(&v[..UNIT_CALCS.len()]) {
                near(*got, 0.0, u.name);
            }
        }
    }
    assert!(idle > 0, "the run has idle samples");
}

fn l2_of(counter: &str) -> f64 {
    let mut raw = vec![0.0; COUNTERS.len()];
    raw[0] = XCDS * 100.0;
    raw[COUNTERS.iter().position(|c| *c == counter).unwrap()] = 128.0 * 100.0;
    values_over(&raw, CUS, 1)[2]
}

#[test]
fn l2_reads_alone_weigh_128_bytes() {
    near(l2_of("TCP_TCC_READ_REQ"), 100.0, "L2");
}

#[test]
fn l2_writes_alone_weigh_64_bytes() {
    near(l2_of("TCP_TCC_WRITE_REQ"), 50.0, "L2");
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
    let meanings: Vec<_> = l.unit_info.iter().map(|i| i.meaning).collect();
    assert_eq!(meanings[0], Some(MATRIX_MEANING));
    assert!(meanings[1..].iter().all(Option::is_none));
}

#[test]
fn only_a_rows_part_has_a_table() {
    assert!(has_table(Some("gfx942"), "AMD Instinct MI300X VF"));
    for (arch, name) in [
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
fn an_mi325x_reads_memory_against_6_tb_a_second() {
    let mut raw = vec![0.0; COUNTERS.len()];
    raw[COUNTERS.iter().position(|c| *c == "TCC_EA0_RDREQ").unwrap()] = 4.6875e10;
    let chip = &crate::collect::amd::chips::MI325X;
    let v = super::calc::values_over(chip, &raw, CUS, 1_000_000_000);
    near(v[UNIT_CALCS.len() + 3], 50.0, "DRAM");
}

#[test]
fn an_mi355x_reads_against_its_own_peaks() {
    let mut raw = vec![0.0; COUNTERS.len()];
    let mut put = |name: &str, v: f64| raw[COUNTERS.iter().position(|c| *c == name).unwrap()] = v;
    put("GRBM_COUNT", 6_954_244_938.0);
    put("SQ_ACTIVE_INST_VALU", 419_431_251_968.0);
    put("TCC_EA0_RDREQ", 2.668_756_25e10);
    let chip = &crate::collect::amd::chips::MI355X;
    let v = super::calc::values_over(chip, &raw, 256.0, 427_001_000);
    near(v[1], 100.0, "Vector");
    near(v[UNIT_CALCS.len() + 3], 50.0, "DRAM");
    near(v[UNIT_CALCS.len() + 4], 84.8, "Clock");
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
