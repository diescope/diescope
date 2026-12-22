use super::super::sdk::tests::{fake, fake_sdk, FAKE};
use super::*;
use crate::collect::amd::units::tests::reads;
use crate::collect::amd::units::{DIAGNOSTICS, UNITS};
use std::sync::atomic::AtomicUsize;

const CUS: f64 = 304.0;

/// `samples.csv`'s layout over 40 rows: 10 idle rows (the GPU 36.5% busy, every counter
/// unit 0) then 30 busy rows. `replay` starts at read 30, so a test has 10 reads to
/// take: a baseline, samples, a restart, a stop or a failed read, each with an HBM row.
const SYNTHETIC: &str = "\
t_start_s,t_end_s,die_util_pct,tensor_pct,fp32_pct,l2_pct,lds_pct,dram_pct,gpu_busy_pct,cu_busy_pct,fp32_instructions_pct,dram_l2_to_fabric_pct,clock_vs_rated_pct
0.01,0.02,0,0,0,0,0,0,36.5,0,0,0,12.0
0.02,0.03,0,0,0,0,0,0,36.5,0,0,0,12.0
0.03,0.04,0,0,0,0,0,0,36.5,0,0,0,12.0
0.04,0.05,0,0,0,0,0,0,36.5,0,0,0,12.0
0.05,0.06,0,0,0,0,0,0,36.5,0,0,0,12.0
0.06,0.07,0,0,0,0,0,0,36.5,0,0,0,12.0
0.07,0.08,0,0,0,0,0,0,36.5,0,0,0,12.0
0.08,0.09,0,0,0,0,0,0,36.5,0,0,0,12.0
0.09,0.10,0,0,0,0,0,0,36.5,0,0,0,12.0
0.10,0.11,0,0,0,0,0,0,36.5,0,0,0,12.0
0.11,0.12,63.25,0,63.25,0,0,0,100,94.5,51.5,1e-05,89.5
0.12,0.13,63.5,0,63.5,0,0,0,100,94.75,51.5,1e-05,89.5
0.13,0.14,63.0,0,63.0,0,0,0,100,94.5,51.5,1e-05,89.5
0.14,0.15,63.25,0,63.25,0,0,0,100,94.75,51.5,1e-05,89.5
0.15,0.16,63.5,0,63.5,0,0,0,100,94.5,51.5,1e-05,89.5
0.16,0.17,63.0,0,63.0,0,0,0,100,94.75,51.5,1e-05,89.5
0.17,0.18,63.25,0,63.25,0,0,0,100,94.5,51.5,1e-05,89.5
0.18,0.19,63.5,0,63.5,0,0,0,100,94.75,51.5,1e-05,89.5
0.19,0.20,63.0,0,63.0,0,0,0,100,94.5,51.5,1e-05,89.5
0.20,0.21,63.25,0,63.25,0,0,0,100,94.75,51.5,1e-05,89.5
0.21,0.22,63.5,0,63.5,0,0,0,100,94.5,51.5,1e-05,89.5
0.22,0.23,63.0,0,63.0,0,0,0,100,94.75,51.5,1e-05,89.5
0.23,0.24,63.25,0,63.25,0,0,0,100,94.5,51.5,1e-05,89.5
0.24,0.25,63.5,0,63.5,0,0,0,100,94.75,51.5,1e-05,89.5
0.25,0.26,63.0,0,63.0,0,0,0,100,94.5,51.5,1e-05,89.5
0.26,0.27,63.25,0,63.25,0,0,0,100,94.75,51.5,1e-05,89.5
0.27,0.28,63.5,0,63.5,0,0,0,100,94.5,51.5,1e-05,89.5
0.28,0.29,63.0,0,63.0,0,0,0,100,94.75,51.5,1e-05,89.5
0.29,0.30,63.25,0,63.25,0,0,0,100,94.5,51.5,1e-05,89.5
0.30,0.31,63.5,0,63.5,0,0,0,100,94.75,51.5,1e-05,89.5
0.31,0.32,63.0,0,63.0,0,0,0,100,94.5,51.5,1e-05,89.5
0.32,0.33,63.25,0,63.25,0,0,0,100,94.75,51.5,1e-05,89.5
0.33,0.34,63.5,0,63.5,0,0,0,100,94.5,51.5,1e-05,89.5
0.34,0.35,63.0,0,63.0,0,0,0,100,94.75,51.5,1e-05,89.5
0.35,0.36,63.25,0,63.25,0,0,0,100,94.5,51.5,1e-05,89.5
0.36,0.37,63.5,0,63.5,0,0,0,100,94.75,51.5,1e-05,89.5
0.37,0.38,63.0,0,63.0,0,0,0,100,94.5,51.5,1e-05,89.5
0.38,0.39,63.25,0,63.25,0,0,0,100,94.75,51.5,1e-05,89.5
0.39,0.40,63.5,0,63.5,0,0,0,100,94.5,51.5,1e-05,89.5
0.40,0.41,63.0,0,63.0,0,0,0,100,94.75,51.5,1e-05,89.5
";

fn read_of(r: &(u64, Vec<f64>)) -> Read {
    Read {
        mid_ns: r.0,
        mono_ns: r.0,
        totals: r.1.clone(),
    }
}

/// The Vector percent of the row `n` (from 0) of `csv`.
fn recorded_vector(csv: &str, n: usize) -> f64 {
    let row = csv.lines().nth(n + 1).unwrap();
    row.split(',').nth(4).unwrap().parse().unwrap()
}

fn at(name: &str) -> usize {
    UNITS.iter().position(|u| u.name == name).unwrap()
}

#[test]
fn a_sample_is_the_difference_of_two_reads() {
    let Some(run) = crate::fixtures::Capture::open(crate::env::AMD_RUN_DIR) else {
        return;
    };
    let csv = run.read("samples.csv");
    let reads = reads(&csv);
    let s = sample_between(CUS, &read_of(&reads[30]), &read_of(&reads[31]), Some(3.0)).unwrap();
    assert_eq!((s.start_ns, s.end_ns), (reads[30].0, reads[31].0));
    let vector = s.values[at("Vector (FP32, int)")];
    assert!(
        (vector - recorded_vector(&csv, 30)).abs() < 1e-6,
        "{vector}"
    );
    assert_eq!(s.values.len(), UNITS.len() + DIAGNOSTICS.len());
    assert_eq!(s.values[at("HBM")], 3.0);
}

#[test]
fn every_peak_comes_from_the_row() {
    let chip = crate::collect::amd::chips::Chip {
        xcds: 4.0,
        l2_channels: 64.0,
        vector_rate: 2.0,
        hbm_bytes_per_s: 1e12,
        rated_clock_hz: 2e9,
        ..crate::collect::amd::chips::MI300X
    };
    let totals = vec![
        4e9, 2e9, 1e10, 2e10, 3e10, 1e11, 1e11, 3e10, 1e10, 8e10, 5e9, 1e9, 5e9, 1e9, 1.6e10,
        1.6e10,
    ];
    let idle = read_of(&(0, vec![0.0; COUNTERS.len()]));
    let busy = read_of(&(1_000_000_000, totals));
    let s = sample_counted(&chip, 100.0, &idle, &busy, Some(7.0), &[]).unwrap();
    let want = [25.0, 50.0, 37.5, 20.0, 7.0, 50.0, 80.0, 60.0, 57.6, 50.0];
    let got: Vec<_> = s.values.iter().map(|v| (v * 10.0).round() / 10.0).collect();
    assert_eq!(got, want);
}

#[test]
fn a_unit_over_100_with_idle_cus_is_a_glitch() {
    let idle = Read {
        mid_ns: 1,
        mono_ns: 1,
        totals: vec![0.0; COUNTERS.len()],
    };
    let mut busy = Read {
        mid_ns: 100_000_001,
        mono_ns: 100_000_001,
        totals: vec![0.0; COUNTERS.len()],
    };
    let slot = |n: &str| COUNTERS.iter().position(|c| *c == n).unwrap();
    busy.totals[slot("GRBM_COUNT")] = 8e7;
    busy.totals[slot("SQ_ACTIVE_INST_VALU")] = 1e11;
    assert!(sample_between(CUS, &idle, &busy, Some(0.0)).is_none());
    busy.totals[slot("SQ_BUSY_CU_CYCLES")] = 1e11;
    assert!(sample_between(CUS, &idle, &busy, Some(0.0)).is_some());
}

#[test]
fn cu_busy_is_where_the_glitch_check_looks() {
    assert_eq!(DIAGNOSTICS[1].0, "CU busy");
}

/// Hands out the recorded reads in order, two instance records to each counter, split unevenly, and differently for even and odd counters.
struct Replay {
    reads: Vec<(u64, Vec<f64>)>,
    next: AtomicUsize,
    started: AtomicUsize,
    fail: bool,
    omit: Option<usize>,
    drop_one: Option<usize>,
}

impl Counting for Replay {
    fn start(&self) -> Result<()> {
        self.started.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
    fn stop(&self) -> Result<()> {
        Ok(())
    }
    fn read(&self, _n: u64) -> Result<Vec<(u64, f64)>> {
        if self.fail {
            bail!("rocprofiler_sample_device_counting_service: failed");
        }
        let i = self.next.fetch_add(1, Ordering::SeqCst);
        let mut out = Vec::new();
        for (c, v) in self.reads[i].1.iter().enumerate() {
            if self.omit != Some(c) {
                let first = if c % 2 == 0 { 0.25 } else { 0.5 };
                out.push((c as u64, v * first));
                if self.drop_one != Some(c) {
                    out.push((c as u64, v * (1.0 - first)));
                }
            }
        }
        Ok(out)
    }
}

fn shared(replay: Replay, hbm: Result<f64, String>) -> Shared {
    Shared {
        counting: Box::new(replay),
        ctl: Mutex::new(Ctl {
            on: false,
            epoch: 0,
        }),
        counts: Vec::new(),
        slots: (0..COUNTERS.len())
            .map(|i| Slot {
                id: i as u64,
                at: i,
                instances: 2,
            })
            .collect(),
        cus: CUS,
        chip: &crate::collect::amd::chips::MI300X,
        hbm: Box::new(move || hbm.clone()),
        hbm_restart: Box::new(|| {}),
        state: Mutex::new(State::default()),
        failed: Mutex::new(None),
        call_started_ms: AtomicI64::new(-1),
    }
}

fn replay(fail: bool) -> Replay {
    Replay {
        reads: reads(SYNTHETIC),
        next: AtomicUsize::new(30),
        started: AtomicUsize::new(0),
        fail,
        omit: None,
        drop_one: None,
    }
}

fn tick_after(s: &Shared) {
    std::thread::sleep(Duration::from_millis(2));
    s.tick(0).unwrap();
}

#[test]
fn the_first_read_is_a_baseline_and_the_next_makes_a_sample() {
    let s = shared(replay(false), Ok(7.0));
    s.start().unwrap();
    tick_after(&s);
    assert!(s.state.lock().unwrap().pending.is_empty());
    tick_after(&s);
    let st = s.state.lock().unwrap();
    assert_eq!(st.pending.len(), 1);
    assert_eq!(st.pending[0].values[at("HBM")], 7.0);
}

#[test]
fn a_restart_makes_the_next_read_a_new_baseline() {
    let s = shared(replay(false), Ok(1.0));
    s.start().unwrap();
    tick_after(&s);
    s.stop().unwrap();
    s.start().unwrap();
    tick_after(&s);
    assert!(s.state.lock().unwrap().pending.is_empty());
    assert_eq!(s.ctl.lock().unwrap().epoch, 2);
}

#[test]
fn a_stopped_context_is_not_read() {
    let s = shared(replay(true), Ok(1.0));
    s.tick(0).unwrap();
    s.start().unwrap();
    s.stop().unwrap();
    s.tick(0).unwrap();
}

#[test]
fn a_failed_read_is_an_error() {
    let s = shared(replay(true), Ok(1.0));
    s.start().unwrap();
    assert!(s.tick(0).unwrap_err().to_string().contains("failed"));
}

#[test]
fn a_sample_without_its_hbm_reading_is_dropped_and_counted_by_why() {
    let s = shared(replay(false), Err("amd-smi: busy".into()));
    s.start().unwrap();
    tick_after(&s);
    tick_after(&s);
    let st = s.state.lock().unwrap();
    assert!(st.pending.is_empty());
    assert_eq!(st.unread["amd-smi: busy"], 1);
}

fn counter(name: &str) -> usize {
    COUNTERS.iter().position(|c| *c == name).unwrap()
}

#[test]
fn instances_of_a_counter_are_summed() {
    let s = shared(replay(false), Ok(0.0));
    s.start().unwrap();
    tick_after(&s);
    tick_after(&s);
    let st = s.state.lock().unwrap();
    let vector = st.pending[0].values[at("Vector (FP32, int)")];
    assert!(
        (vector - recorded_vector(SYNTHETIC, 30)).abs() < 1e-6,
        "{vector}"
    );
}

#[test]
fn a_read_missing_a_counter_is_an_error_naming_it() {
    let mut r = replay(false);
    r.omit = Some(counter("SQ_BUSY_CU_CYCLES"));
    let s = shared(r, Ok(0.0));
    s.start().unwrap();
    let e = s.tick(0).unwrap_err().to_string();
    assert_eq!(
        e,
        "a counter read was incomplete: SQ_BUSY_CU_CYCLES (0 of 2)"
    );
    assert!(s.state.lock().unwrap().pending.is_empty());
}

#[test]
fn a_read_missing_an_instance_is_an_error_naming_the_counter() {
    let mut r = replay(false);
    r.drop_one = Some(counter("SQ_ACTIVE_INST_VALU"));
    let s = shared(r, Ok(0.0));
    s.start().unwrap();
    let e = s.tick(0).unwrap_err().to_string();
    assert_eq!(
        e,
        "a counter read was incomplete: SQ_ACTIVE_INST_VALU (1 of 2)"
    );
}

fn counting(sdk: &'static Sdk) -> SdkCounting {
    SdkCounting {
        sdk,
        ctx: 11,
        records: 8,
        retry_wait: Duration::ZERO,
    }
}

#[test]
fn a_start_that_never_finds_hsa_gives_up_and_stops_each_try() {
    let _g = fake();
    FAKE.lock().unwrap().start = ERROR_HSA_NOT_LOADED;
    let e = counting(fake_sdk()).start().unwrap_err().to_string();
    assert_eq!(e, "rocprofiler_start_context: FAKE (22)");
    let f = FAKE.lock().unwrap();
    assert_eq!((f.starts, f.stops), (101, 101));
}

#[test]
fn a_start_failing_otherwise_stops_once() {
    let _g = fake();
    FAKE.lock().unwrap().start = 3;
    let e = counting(fake_sdk()).start().unwrap_err().to_string();
    assert_eq!(e, "rocprofiler_start_context: FAKE (3)");
    let f = FAKE.lock().unwrap();
    assert_eq!((f.starts, f.stops), (1, 1));
}

#[test]
fn a_rejected_counter_config_stops_the_context() {
    let _g = fake();
    FAKE.lock().unwrap().set = 4;
    let e = counting(fake_sdk()).start().unwrap_err().to_string();
    assert_eq!(e, "setting the counter config at start: FAKE (4)");
    assert_eq!(FAKE.lock().unwrap().stops, 1);
}

#[test]
fn a_started_context_stops_and_a_stop_failure_is_named() {
    let _g = fake();
    let c = counting(fake_sdk());
    c.start().unwrap();
    c.stop().unwrap();
    FAKE.lock().unwrap().stop = 6;
    let e = c.stop().unwrap_err().to_string();
    assert_eq!(e, "rocprofiler_stop_context: FAKE (6)");
}

#[test]
fn a_read_with_no_records_is_an_error() {
    let _g = fake();
    let e = counting(fake_sdk()).read(0).unwrap_err().to_string();
    assert_eq!(e, "a counter read returned no records");
}

#[test]
fn a_failed_sample_or_record_lookup_is_named() {
    let _g = fake();
    FAKE.lock().unwrap().count = 2;
    FAKE.lock().unwrap().id_status = 9;
    let e = counting(fake_sdk()).read(0).unwrap_err().to_string();
    assert_eq!(e, "rocprofiler_query_record_counter_id: FAKE (9)");
    FAKE.lock().unwrap().sample = 8;
    let e = counting(fake_sdk()).read(0).unwrap_err().to_string();
    assert_eq!(e, "rocprofiler_sample_device_counting_service: FAKE (8)");
}

#[test]
fn a_read_gives_each_records_counter_and_value() {
    let _g = fake();
    FAKE.lock().unwrap().count = 4;
    let got = counting(fake_sdk()).read(0).unwrap();
    assert_eq!(got, vec![(0, 1.0), (0, 2.0), (1, 3.0), (1, 4.0)]);
}

#[test]
fn a_stop_waits_for_the_sample_its_read_made() {
    use std::sync::{mpsc, Arc};
    let (in_hbm, hbm_seen) = mpsc::channel::<()>();
    let (go, gate) = mpsc::channel::<()>();
    let gate = Mutex::new(gate);
    let calls = AtomicUsize::new(0);
    let mut sh = shared(replay(false), Ok(1.0));
    sh.hbm = Box::new(move || {
        if calls.fetch_add(1, Ordering::SeqCst) == 1 {
            in_hbm.send(()).unwrap();
            gate.lock().unwrap().recv().unwrap();
        }
        Ok(1.0)
    });
    let s = Arc::new(sh);
    s.start().unwrap();
    tick_after(&s);
    std::thread::sleep(Duration::from_millis(2));
    let ticker = {
        let s = Arc::clone(&s);
        std::thread::spawn(move || s.tick(0).unwrap())
    };
    hbm_seen.recv().unwrap();
    let held = s.state.lock().unwrap();
    let (done, stopped) = mpsc::channel::<()>();
    let stopper = {
        let s = Arc::clone(&s);
        std::thread::spawn(move || {
            s.stop().unwrap();
            done.send(()).unwrap();
        })
    };
    go.send(()).unwrap();
    assert!(stopped.recv_timeout(Duration::from_millis(300)).is_err());
    drop(held);
    stopper.join().unwrap();
    ticker.join().unwrap();
    assert_eq!(s.state.lock().unwrap().pending.len(), 1);
}

const MS: u64 = 1_000_000;

/// HBM reads that follow each 8 ms counter call of a 10 ms cadence, each the mean since
/// the one before, for HBM busy only from 14 to 18 ms.
fn hbm_reads_for_burst() -> Vec<HbmRead> {
    let busy = |from: u64, to: u64| {
        let overlap = to.min(18).saturating_sub(from.max(14));
        Ok(100.0 * overlap as f64 / (to - from) as f64)
    };
    let ends = [8, 18, 28, 38];
    let mut start = 0;
    ends.iter()
        .map(|&end| {
            let read = HbmRead {
                start_ns: (10 + start) * MS,
                end_ns: (10 + end) * MS,
                value: busy(start, end),
            };
            start = end;
            read
        })
        .collect()
}

#[test]
fn hbm_busy_only_from_14_to_18_ms_lands_in_the_counter_intervals_it_overlaps() {
    let reads = hbm_reads_for_burst();
    let all: Vec<&HbmRead> = reads.iter().collect();
    let over = |from: u64, to: u64| {
        hbm_over(&all, (10 + from) * MS, (10 + to) * MS)
            .unwrap()
            .unwrap()
    };
    let (first, second, third) = (over(4, 14), over(14, 24), over(24, 34));
    assert!((first - 24.0).abs() < 1e-9, "{first}");
    assert!((second - 16.0).abs() < 1e-9, "{second}");
    assert_eq!(third, 0.0);
    assert!(
        first < 40.0,
        "the reading taken at 18 ms isn't stamped on 4 to 14"
    );
    assert!(((first + second) * 10.0 - 400.0).abs() < 1e-9, "HBM's mass");
}

#[test]
fn a_failed_hbm_read_that_overlaps_names_its_reason_and_one_that_doesnt_does_not() {
    let mut reads = hbm_reads_for_burst();
    reads[2].value = Err("amd-smi gave no HBM reading".into());
    let all: Vec<&HbmRead> = reads.iter().collect();
    let over = |from: u64, to: u64| hbm_over(&all, (10 + from) * MS, (10 + to) * MS).unwrap();
    assert_eq!(over(14, 24), Err("amd-smi gave no HBM reading".into()));
    assert!(over(4, 14).is_ok());
    assert!(hbm_over(&all, 0, 5 * MS).is_none(), "no reading overlaps");
}

#[test]
fn each_hbm_read_covers_the_time_since_the_one_before() {
    let s = shared(replay(false), Ok(7.0));
    s.start().unwrap();
    tick_after(&s);
    let first = s.state.lock().unwrap().last_hbm.clone().unwrap().1;
    tick_after(&s);
    let second = s.state.lock().unwrap().last_hbm.clone().unwrap().1;
    assert!(first.start_ns <= first.end_ns);
    assert_eq!(second.start_ns, first.end_ns);
    assert!(second.end_ns > second.start_ns);
}

#[test]
fn every_new_epoch_restarts_the_hbm_baseline() {
    let restarts = std::sync::Arc::new(AtomicUsize::new(0));
    let seen = std::sync::Arc::clone(&restarts);
    let mut s = shared(replay(false), Ok(1.0));
    s.hbm_restart = Box::new(move || {
        seen.fetch_add(1, Ordering::SeqCst);
    });
    s.start().unwrap();
    s.start().unwrap();
    assert_eq!(
        restarts.load(Ordering::SeqCst),
        1,
        "already on: no new epoch"
    );
    s.stop().unwrap();
    s.start().unwrap();
    assert_eq!(restarts.load(Ordering::SeqCst), 2);
}

#[test]
fn a_counter_valid_run_never_reads_all_zero_but_a_run_without_permission_does() {
    let Some(run) = crate::fixtures::Capture::open(crate::env::AMD_RUN_DIR) else {
        return;
    };
    let csv = run.read("samples.csv");
    let reads = reads(&csv);
    assert!(
        no_counters(&reads[0].1),
        "the baseline before the first row"
    );
    assert!(reads[1..].iter().all(|r| !no_counters(&r.1)));
    assert!(no_counters(&vec![0.0; COUNTERS.len()]));
}

#[test]
fn a_read_of_zeros_is_an_error_naming_the_permission() {
    let mut r = replay(false);
    r.reads = vec![(1, vec![0.0; COUNTERS.len()]); 40];
    let s = shared(r, Ok(1.0));
    s.start().unwrap();
    let e = s.tick(0).unwrap_err().to_string();
    assert_eq!(e, NO_PERMISSION);
    assert!(e.contains("SYS_PERFMON"));
    assert_eq!(s.failed.lock().unwrap().as_deref(), Some(NO_PERMISSION));
}
