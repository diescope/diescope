use super::super::counting::{Counting, Slot};
use super::*;
use crate::collect::amd::chips::MI300X as CHIP;
use crate::collect::amd::units::{DIAGNOSTICS, UNITS};
use crate::collect::{ChipSource, Sample};
use anyhow::bail;
use std::sync::atomic::{AtomicU64, Ordering};

const MI300X: &str = "AMD Instinct MI300X";

/// Which call of the fake fails, and how a read comes back short.
#[derive(Default, Clone, Copy)]
struct Fails {
    start: bool,
    stop: bool,
    read: bool,
    drop_last: bool,
}

struct Ramp {
    reads: AtomicU64,
    fails: Fails,
}

impl Counting for Ramp {
    fn start(&self) -> Result<()> {
        if self.fails.start {
            bail!("rocprofiler_start_context: failed (6)");
        }
        Ok(())
    }
    fn stop(&self) -> Result<()> {
        if self.fails.stop {
            bail!("rocprofiler_stop_context: failed (7)");
        }
        Ok(())
    }
    fn read(&self, _n: u64) -> Result<Vec<(u64, f64)>> {
        if self.fails.read {
            bail!("rocprofiler_sample_device_counting_service: failed (9)");
        }
        std::thread::sleep(Duration::from_micros(200));
        let k = self.reads.fetch_add(1, Ordering::SeqCst) as f64 + 1.0;
        let mut got: Vec<(u64, f64)> = (0..COUNTERS.len() as u64)
            .map(|id| (id, (id as f64 + 1.0) * 100.0 * k))
            .collect();
        if self.fails.drop_last {
            got.pop();
        }
        Ok(got)
    }
}

fn ramp_chip() -> RocprofChip {
    failing_chip(Fails::default())
}

fn failing_chip(fails: Fails) -> RocprofChip {
    let slots = (0..COUNTERS.len())
        .map(|i| Slot {
            id: i as u64,
            at: i,
            instances: 1,
        })
        .collect();
    let hbm = Hbm {
        read: Box::new(|| Ok(10.0)),
        restart: Box::new(|| {}),
        note: "HBM source: test",
    };
    let ramp = Ramp {
        reads: AtomicU64::new(0),
        fails,
    };
    RocprofChip::with_counts(
        Box::new(ramp),
        slots,
        304.0,
        hbm,
        &CHIP,
        "1.1.0".into(),
        Duration::from_millis(1),
        count_positions().unwrap(),
    )
}

/// A recording in the probe sampler's long format (sample, `t0_ns`, `t1_ns`,
/// `realtime_ns`, counter, value, instances): cumulative reads, as (realtime ns, values
/// in `COUNTERS` order).
fn long_reads(csv: &str) -> Vec<(u64, Vec<f64>)> {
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

/// The samples a recording gives over its work window, as `tick` would book them with
/// `hbm` as the memory unit: each pair of cumulative reads makes one.
fn recorded_samples(csv: &str, hbm: f64, counts: &[usize]) -> Vec<Sample> {
    let window: Vec<f64> = (csv.lines())
        .find_map(|l| l.strip_prefix("# window: "))
        .map(|w| w.split(' ').map(|v| v.parse().unwrap()).collect())
        .unwrap();
    let inside = |t: u64| (window[0]..=window[1]).contains(&(t as f64 / 1e9));
    let reads: Vec<super::super::counting::Read> = long_reads(csv)
        .into_iter()
        .filter(|(t, _)| inside(*t))
        .map(|(t, totals)| super::super::counting::Read {
            mid_ns: t,
            mono_ns: t,
            totals,
        })
        .collect();
    reads
        .windows(2)
        .filter_map(|w| {
            super::super::counting::sample_counted(&CHIP, 304.0, &w[0], &w[1], Some(hbm), counts)
        })
        .collect()
}

fn recorded(csv: &str) -> Vec<Sample> {
    recorded_samples(csv, 70.0, &count_positions().unwrap())
}

#[test]
fn the_layout_adds_the_counts_after_the_diagnostics() {
    let l = calibrate_layout(Some("gfx942"), MI300X);
    let metrics: Vec<&str> = (l.counts.iter())
        .map(|c| match c.recipe {
            Recipe::Count { metric, .. } => metric,
            _ => "",
        })
        .collect();
    assert_eq!(
        metrics,
        [
            "GRBM_COUNT",
            "SQ_ACTIVE_INST_VALU",
            "TCP_TCC_READ_REQ",
            "TCP_TCC_WRITE_REQ",
            "SQ_VALU_MFMA_BUSY_CYCLES",
            "SQ_LDS_IDX_ACTIVE",
            "SQ_LDS_BANK_CONFLICT"
        ]
    );
    assert_eq!(l.len(), UNITS.len() + DIAGNOSTICS.len() + 7);
    assert!(l.diagnostic_range().end == UNITS.len() + DIAGNOSTICS.len());
}

#[test]
fn a_gpu_without_a_table_has_no_counts() {
    let l = calibrate_layout(Some("gfx90a"), "AMD Instinct MI250X");
    assert!(l.counts.is_empty() && l.chip_units.is_empty());
}

#[test]
fn no_count_is_a_peak() {
    assert!(count_metrics()
        .iter()
        .all(|(_, m, _)| !m.contains("peak_sustained")));
}

#[test]
fn a_calibrate_source_serves_the_layouts_values() {
    let chip = ramp_chip();
    let l = calibrate_layout(Some("gfx942"), MI300X);
    assert_eq!(crate::collect::sampler::Served::values(&chip), l.len());
}

#[test]
fn a_fake_read_gives_each_counts_increase() {
    let mut chip = ramp_chip();
    chip.shared.start().unwrap();
    for n in 0..4 {
        chip.shared.tick(n).unwrap();
    }
    let mut out = Vec::new();
    chip.set(false, true, &mut out).unwrap();
    assert!(!out.is_empty());
    let base = UNITS.len() + DIAGNOSTICS.len();
    for s in &out {
        for (k, at) in count_positions().unwrap().into_iter().enumerate() {
            let step = (at as f64 + 1.0) * 100.0;
            assert_eq!(s.values[base + k], step, "{}", count_metrics()[k].1);
        }
    }
}

#[test]
fn recorded_counts_give_rates_over_the_work_window() {
    let l = calibrate_layout(Some("gfx942"), MI300X);
    for csv in [
        include_str!("../../testdata/calib-copy.csv"),
        include_str!("../../testdata/calib-fma.csv"),
    ] {
        let samples = recorded(csv);
        assert!(samples.iter().all(|s| s.values.len() == l.len()));
        let (from, to) = (samples[0].start_ns, samples[samples.len() - 1].end_ns);
        let rates = crate::metrics::count_rates(&l, &samples, from, to);
        assert_eq!(rates.len(), 7);
        assert!(rates
            .iter()
            .all(|r| r.is_some_and(|v| v.is_finite() && v >= 0.0)));
        assert!(rates[0].unwrap() > 0.0);
        let seconds = (to - from) as f64 / 1e9;
        let by_hand: f64 = samples
            .iter()
            .map(|s| s.values[UNITS.len() + DIAGNOSTICS.len()])
            .sum::<f64>()
            / seconds;
        assert!((rates[0].unwrap() - by_hand).abs() / by_hand < 1e-9);
    }
}

#[test]
fn the_recorded_fma_load_counts_valu_and_the_copy_counts_requests() {
    let l = calibrate_layout(Some("gfx942"), MI300X);
    let rate = |csv: &str, k: usize| {
        let s = recorded(csv);
        let (from, to) = (s[0].start_ns, s[s.len() - 1].end_ns);
        crate::metrics::count_rates(&l, &s, from, to)[k].unwrap()
    };
    let fma = include_str!("../../testdata/calib-fma.csv");
    let copy = include_str!("../../testdata/calib-copy.csv");
    assert!(rate(fma, 1) > 10.0 * rate(copy, 1));
    assert!(rate(copy, 2) + rate(copy, 3) > 10.0 * (rate(fma, 2) + rate(fma, 3)));
}

#[test]
fn a_failed_start_is_named() {
    let mut chip = failing_chip(Fails {
        start: true,
        ..Fails::default()
    });
    let e = chip.set(true, false, &mut Vec::new()).unwrap_err();
    assert_eq!(e.to_string(), "rocprofiler_start_context: failed (6)");
}

#[test]
fn a_failed_read_reaches_the_stop_that_follows() {
    let mut chip = failing_chip(Fails {
        read: true,
        ..Fails::default()
    });
    chip.shared.start().unwrap();
    assert!(chip.shared.tick(1).is_err());
    let e = chip.set(false, true, &mut Vec::new()).unwrap_err();
    assert_eq!(
        e.to_string(),
        "rocprofiler_sample_device_counting_service: failed (9)"
    );
}

#[test]
fn a_failed_stop_is_named() {
    let mut chip = failing_chip(Fails {
        stop: true,
        ..Fails::default()
    });
    chip.shared.start().unwrap();
    let e = chip.set(false, true, &mut Vec::new()).unwrap_err();
    assert_eq!(e.to_string(), "rocprofiler_stop_context: failed (7)");
}

#[test]
fn a_read_short_of_a_counter_is_refused_naming_it() {
    let chip = failing_chip(Fails {
        drop_last: true,
        ..Fails::default()
    });
    chip.shared.start().unwrap();
    let e = chip.shared.tick(1).unwrap_err();
    let last = COUNTERS[COUNTERS.len() - 1];
    assert_eq!(
        e.to_string(),
        format!("a counter read was incomplete: {last} (0 of 1)")
    );
}

#[test]
fn a_counter_list_without_a_count_is_refused_naming_it() {
    let without: Vec<&str> = COUNTERS
        .iter()
        .copied()
        .filter(|c| *c != "TCP_TCC_WRITE_REQ")
        .collect();
    let e = positions_in(&without).unwrap_err();
    assert_eq!(
        e.to_string(),
        "TCP_TCC_WRITE_REQ isn't a counter the AMD source reads"
    );
}
