use super::*;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

static METRICS_CALLS: AtomicUsize = AtomicUsize::new(0);
static METRICS_FAIL: AtomicBool = AtomicBool::new(false);
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

static ACC: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
static TICKS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

unsafe extern "C" fn metrics_stub(_: Handle, buf: *mut c_void) -> Status {
    METRICS_CALLS.fetch_add(1, Ordering::SeqCst);
    let base = buf as *mut u8;
    unsafe {
        (base.add(METRICS_MEM_ACC) as *mut u32).write_unaligned(ACC.load(Ordering::SeqCst));
        (base.add(METRICS_ACC_COUNTER) as *mut u64).write_unaligned(TICKS.load(Ordering::SeqCst));
    }
    u32::from(METRICS_FAIL.load(Ordering::SeqCst))
}

unsafe extern "C" fn activity_stub(_: Handle, u: *mut EngineUsage) -> Status {
    unsafe { (*u).umc_activity = 37 };
    SUCCESS
}

fn hbm_smi(version: (u32, u32, u32)) -> &'static Smi {
    Box::leak(Box::new(Smi {
        activity: activity_stub,
        metrics: Some(metrics_stub),
        lib_version: version,
        gpus: vec![(0, 1 as Handle)],
        ..super::super::tests::fake_smi()
    }))
}

#[test]
fn an_untested_minor_reads_umc_and_never_the_metrics_struct() {
    let _g = ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    METRICS_FAIL.store(false, Ordering::SeqCst);
    METRICS_CALLS.store(0, Ordering::SeqCst);
    let r = hbm_reader(hbm_smi((26, 3, 0)), 0).expect("umc answers");
    assert_eq!(r.source(), HbmSource::UmcUntested);
    assert_eq!(r.read(), Ok(37.0));
    assert_eq!(METRICS_CALLS.load(Ordering::SeqCst), 0);
}

#[test]
fn libraries_25_and_26_0_read_umc_untested() {
    let _g = ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    METRICS_FAIL.store(false, Ordering::SeqCst);
    for v in [(25, 1, 0), (26, 0, 0)] {
        let r = hbm_reader(hbm_smi(v), 0).expect("umc answers");
        assert_eq!(r.source(), HbmSource::UmcUntested, "{v:?}");
    }
}

#[test]
fn a_tested_minor_reads_the_accumulator() {
    let _g = ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    METRICS_FAIL.store(false, Ordering::SeqCst);
    METRICS_CALLS.store(0, Ordering::SeqCst);
    let r = hbm_reader(hbm_smi((26, 2, 2)), 0).expect("accumulator answers");
    assert_eq!(r.source(), HbmSource::Accumulator);
    assert!(METRICS_CALLS.load(Ordering::SeqCst) > 0);
}

#[test]
fn a_tested_library_whose_metrics_call_fails_falls_back_to_umc() {
    let _g = ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    METRICS_FAIL.store(true, Ordering::SeqCst);
    let r = hbm_reader(hbm_smi((26, 2, 2)), 0).expect("umc answers");
    assert_eq!(r.source(), HbmSource::Umc);
    METRICS_FAIL.store(false, Ordering::SeqCst);
}

#[test]
fn no_reader_when_neither_answers() {
    let smi: &'static Smi = Box::leak(Box::new(Smi {
        gpus: vec![(0, 1 as Handle)],
        ..super::super::tests::fake_smi()
    }));
    assert!(hbm_reader(smi, 0).is_none());
    assert!(hbm_reader(hbm_smi((26, 2, 2)), 5).is_none(), "no such GPU");
}

fn acc_mean(before: (u32, u64), after: (u32, u64)) -> Option<f64> {
    accumulated(before, after).ok()
}

#[test]
fn the_accumulator_reads_each_intervals_mean() {
    type Row = (u64, u32, u64, f64);
    assert_eq!(acc_mean((100, 10), (400, 13)), Some(100.0));
    assert_eq!(acc_mean((u32::MAX - 9, 10), (40, 11)), Some(50.0), "wraps");
    assert_eq!(acc_mean((100, 10), (100, 10)), None);
    assert_eq!(acc_mean((100, 10), (100, 9)), None);
    let rows: Vec<Row> = include_str!("../../testdata/amdsmi-copy-acc.csv")
        .lines()
        .filter(|l| !l.starts_with('#'))
        .map(|l| {
            let f: Vec<&str> = l.split(',').collect();
            (
                f[0].parse().unwrap(),
                f[1].parse().unwrap(),
                f[2].parse().unwrap(),
                f[3].parse().unwrap(),
            )
        })
        .collect();
    let means: Vec<(&Row, f64)> = (rows.windows(2))
        .filter_map(|w| {
            let m = acc_mean((w[0].1, w[0].2), (w[1].1, w[1].2))?;
            Some((&w[1], m))
        })
        .collect();
    let busy: Vec<f64> = means.iter().map(|(_, m)| *m).filter(|m| *m > 1.0).collect();
    assert!(!busy.is_empty());
    for m in &busy {
        assert!((60.0..=75.0).contains(m), "{m}");
    }
    let (end, _) = means.iter().find(|(_, m)| *m > 60.0).unwrap();
    assert!(end.3 < 40.0, "umc_activity {}", end.3);
    assert_eq!(acc_mean((1000, 10), (999, 20)), None);
    assert_eq!(acc_mean((0, 10), (1002, 20)), None);
    assert_eq!(acc_mean((0, 10), (1000, 20)), Some(100.0));
}

#[test]
fn a_run_of_reads_gives_each_its_own_reason() {
    use HbmMiss::*;
    let reads = [
        Ok((0, 0)),
        Ok((500, 10)),
        Ok((1000, 20)),
        Err(ReadFailed(16)),
        Err(ReadFailed(16)),
        Err(Unavailable),
        Ok((5000, 70)),
        Ok((5500, 80)),
    ];
    let mut last = None;
    let got: Vec<_> = reads.into_iter().map(|r| step(&mut last, r)).collect();
    assert_eq!(
        got,
        [
            Err(NoBaseline),
            Ok(50.0),
            Ok(50.0),
            Err(ReadFailed(16)),
            Err(ReadFailed(16)),
            Err(Unavailable),
            Err(NoBaseline),
            Ok(50.0),
        ]
    );
}

#[test]
fn a_missing_mean_says_why() {
    assert_eq!(accumulated((100, 10), (100, 10)), Err(HbmMiss::NoTick));
    assert_eq!(accumulated((1000, 10), (999, 20)), Err(HbmMiss::OverBound));
    let name = |s| format!("AMDSMI_STATUS_BUSY, code {s}");
    assert_eq!(
        HbmMiss::ReadFailed(16).why(name),
        "HBM read failed with amd-smi status AMDSMI_STATUS_BUSY, code 16"
    );
    assert_eq!(
        HbmMiss::NoBaseline.why(name),
        "HBM had no earlier reading to compare"
    );
}

#[test]
fn a_restart_leaves_no_mean_over_the_pause() {
    let _g = ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    METRICS_FAIL.store(false, Ordering::SeqCst);
    let at = |acc: u32, ticks: u64| {
        ACC.store(acc, Ordering::SeqCst);
        TICKS.store(ticks, Ordering::SeqCst);
    };
    at(0, 0);
    let r = hbm_reader(hbm_smi((26, 2, 2)), 0).expect("accumulator answers");
    assert_eq!(r.read(), Err(HbmMiss::NoBaseline.why(|s| s.to_string())));
    at(500, 10);
    assert_eq!(r.read(), Ok(50.0));
    at(510, 1010);
    r.restart();
    assert_eq!(
        r.read(),
        Err("HBM had no earlier reading to compare".to_string()),
        "the pause's near-idle mean isn't reported as the first sample's"
    );
    at(1010, 1020);
    assert_eq!(r.read(), Ok(50.0));
    at(0, 0);
}

#[test]
fn without_a_restart_the_first_read_after_a_pause_spans_it() {
    let _g = ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    METRICS_FAIL.store(false, Ordering::SeqCst);
    ACC.store(0, Ordering::SeqCst);
    TICKS.store(0, Ordering::SeqCst);
    let r = hbm_reader(hbm_smi((26, 2, 2)), 0).unwrap();
    let _ = r.read();
    ACC.store(500, Ordering::SeqCst);
    TICKS.store(10, Ordering::SeqCst);
    assert_eq!(r.read(), Ok(50.0));
    ACC.store(510, Ordering::SeqCst);
    TICKS.store(1010, Ordering::SeqCst);
    assert_eq!(r.read(), Ok(0.01), "a mean over the whole pause");
    ACC.store(0, Ordering::SeqCst);
    TICKS.store(0, Ordering::SeqCst);
}
