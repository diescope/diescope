use super::*;
use std::sync::atomic::AtomicU64;

/// Stands in for the SDK as it behaved: starting a started context fails, reading a
/// stopped one fails, including a stop that lands mid-read, and a start restarts the
/// counts from 0.
struct FakeCounting {
    on: Mutex<bool>,
    reads: AtomicU64,
    fail: bool,
}

impl Counting for FakeCounting {
    fn start(&self) -> Result<()> {
        let mut on = self.on.lock().unwrap();
        if *on {
            bail!("SERVICE_ALREADY_CONFIGURED (15)");
        }
        *on = true;
        self.reads.store(0, Ordering::SeqCst);
        Ok(())
    }
    fn stop(&self) -> Result<()> {
        *self.on.lock().unwrap() = false;
        Ok(())
    }
    fn read(&self, _n: u64) -> Result<Vec<(u64, f64)>> {
        if !*self.on.lock().unwrap() {
            bail!("CONTEXT_NOT_STARTED (11)");
        }
        if self.fail {
            bail!("rocprofiler_sample_device_counting_service: failed");
        }
        std::thread::sleep(Duration::from_micros(200));
        if !*self.on.lock().unwrap() {
            bail!("stopped mid-read");
        }
        let k = self.reads.fetch_add(1, Ordering::SeqCst) as f64;
        Ok((0..COUNTERS.len() as u64)
            .map(|id| (id, k * 1000.0))
            .collect())
    }
}

fn fake_chip(hbm: Option<f64>) -> RocprofChip {
    chip_with(hbm, false)
}

fn chip_with(hbm: Option<f64>, fail: bool) -> RocprofChip {
    let fake = FakeCounting {
        on: Mutex::new(false),
        reads: AtomicU64::new(0),
        fail,
    };
    let slots = (0..COUNTERS.len())
        .map(|i| Slot {
            id: i as u64,
            at: i,
            instances: 1,
        })
        .collect();
    RocprofChip::with(
        Box::new(fake),
        slots,
        304.0,
        Hbm {
            read: Box::new(move || {
                hbm.ok_or("HBM read failed with amd-smi status TEST, code 3".to_string())
            }),
            restart: Box::new(|| {}),
            note: "HBM source: test",
        },
        "gfx942",
        "1.1.0".into(),
        Duration::from_millis(1),
    )
}

#[test]
fn a_missing_hbm_reading_is_dropped_and_counted_by_why() {
    let mut chip = fake_chip(None);
    chip.shared.start().unwrap();
    for n in 0..5 {
        chip.shared.tick(n).unwrap();
    }
    let mut out = Vec::new();
    chip.take_pending(&mut out);
    assert!(out.is_empty());
    let why = "dropped without an HBM reading: HBM read failed with amd-smi status TEST, code 3";
    assert_eq!(
        chip.take_noted(),
        vec![(why.to_string(), 4, true)],
        "the first read is only a baseline"
    );
    assert!(chip.take_noted().is_empty(), "the count restarts");
}

#[test]
fn start_stop_and_reads_never_collide() {
    let chip = fake_chip(Some(20.0));
    let shared = Arc::clone(&chip.shared);
    let ticker = {
        let shared = Arc::clone(&shared);
        std::thread::spawn(move || {
            for n in 0..3000 {
                shared.tick(n)?;
            }
            Ok::<(), anyhow::Error>(())
        })
    };
    for _ in 0..300 {
        shared.start().unwrap();
        shared.start().unwrap();
        std::thread::sleep(Duration::from_micros(300));
        shared.stop().unwrap();
        shared.stop().unwrap();
    }
    ticker.join().unwrap().unwrap();
    shared.start().unwrap();
    for n in 0..5 {
        shared.tick(n).unwrap();
    }
    shared.stop().unwrap();
    let mut out = Vec::new();
    chip.take_pending(&mut out);
    assert!(!out.is_empty());
    for s in &out {
        let units = &s.values[..UNITS.len()];
        assert!(
            units.iter().all(|v| v.is_finite() && *v >= 0.0),
            "a sample spans a restart: {units:?}"
        );
    }
}

#[test]
fn the_source_says_its_label_chip_values_and_notes() {
    let chip = fake_chip(Some(1.0));
    assert_eq!(chip.label(), "rocprofiler-device");
    assert_eq!(chip.chip(), "gfx942");
    assert_eq!(chip.values(), UNITS.len() + DIAGNOSTICS.len());
    let notes = chip.static_notes();
    assert!(notes[0].starts_with("rocprofiler-sdk 1.1.0 device counting"));
    assert_eq!(notes.last().unwrap(), "HBM source: test");
}

/// The samples a recording gives over its work window, as `tick` would book them with
/// `hbm` as the memory unit: each pair of cumulative reads makes one.
pub(crate) fn recorded_samples(csv: &str, hbm: f64, counts: &[usize]) -> Vec<Sample> {
    let window: Vec<f64> = (csv.lines())
        .find_map(|l| l.strip_prefix("# window: "))
        .map(|w| w.split(' ').map(|v| v.parse().unwrap()).collect())
        .unwrap();
    let inside = |t: u64| (window[0]..=window[1]).contains(&(t as f64 / 1e9));
    let reads: Vec<counting::Read> = super::super::units::tests::reads(csv)
        .into_iter()
        .filter(|(t, _)| inside(*t))
        .map(|(t, totals)| counting::Read {
            mid_ns: t,
            mono_ns: t,
            totals,
        })
        .collect();
    reads
        .windows(2)
        .filter_map(|w| counting::sample_counted(304.0, &w[0], &w[1], Some(hbm), counts))
        .collect()
}

#[test]
fn a_recording_gives_samples_over_its_work_window() {
    let samples = recorded_samples(include_str!("../testdata/calib-copy.csv"), 70.0, &[]);
    assert!(samples.len() > 10);
    assert!(samples
        .iter()
        .all(|s| s.values.len() == UNITS.len() + DIAGNOSTICS.len()));
}

#[test]
fn a_read_failure_reaches_a_stop_that_comes_before_any_drain() {
    let mut chip = chip_with(Some(1.0), true);
    chip.shared.start().unwrap();
    assert!(chip.shared.tick(1).is_err());
    let e = chip.set(false, true, &mut Vec::new()).unwrap_err();
    assert_eq!(
        e.to_string(),
        "rocprofiler_sample_device_counting_service: failed"
    );
    assert!(
        chip.drain(&mut Vec::new()).is_ok(),
        "the failure is reported once"
    );
}

#[test]
fn a_stop_with_no_failure_is_clean() {
    let mut chip = fake_chip(Some(1.0));
    chip.shared.start().unwrap();
    chip.shared.tick(1).unwrap();
    chip.set(false, true, &mut Vec::new()).unwrap();
}
