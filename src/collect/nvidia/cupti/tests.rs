use super::*;
use std::cell::RefCell;
use std::collections::{HashSet, VecDeque};
use std::rc::Rc;

/// What the fake CUPTI saw and will do. Shared, so a test can read it after the
/// sampler that owns the fake is dropped.
#[derive(Default)]
struct Script {
    /// Calls that fail, with the code each returns, once per entry; every other call
    /// succeeds.
    fail: RefCell<Vec<(&'static str, CUptiResult)>>,
    log: RefCell<Vec<String>>,
    objects: RefCell<usize>,
    destroyed: RefCell<HashSet<usize>>,
    /// What each decode reports, in order, as (overflow, full, completed samples).
    /// Once these run out, decodes find nothing.
    decodes: RefCell<VecDeque<(bool, bool, usize)>>,
    /// Completed samples in the image since the last decode, and decodes so far.
    completed: RefCell<usize>,
    batch: RefCell<u64>,
    /// The trigger each `set_config` got.
    triggers: RefCell<Vec<Trigger>>,
}

/// Replays CUPTI result codes from a `Script`. Panics if a destroyed object is passed
/// again: the use-after-free the real CUPTI wouldn't catch.
struct Fake(Rc<Script>);

impl Fake {
    fn on<T>(&self, what: &'static str, object: *mut T) -> Result<()> {
        let addr = object.addr();
        assert!(
            !self.0.destroyed.borrow().contains(&addr),
            "{what} got destroyed object {addr:#x}"
        );
        self.0.log.borrow_mut().push(format!("{what} {addr:#x}"));
        let mut fail = self.0.fail.borrow_mut();
        if let Some(i) = fail.iter().position(|(f, _)| *f == what) {
            let (_, rc) = fail.remove(i);
            let name = match rc {
                CUptiResult::CUPTI_ERROR_UNKNOWN => "CUPTI_ERROR_UNKNOWN",
                CUptiResult::CUPTI_ERROR_OUT_OF_MEMORY => "CUPTI_ERROR_OUT_OF_MEMORY",
                _ => "CUPTI error",
            };
            let message = format!("{what}: {name} ({})", rc.0);
            return Err(CuptiError { rc, message }.into());
        }
        Ok(())
    }

    /// Destroyed whatever the result, as NVIDIA documents for disable.
    fn destroy<T>(&self, what: &'static str, object: *mut T) -> Result<()> {
        let result = self.on(what, object);
        self.0.destroyed.borrow_mut().insert(object.addr());
        result
    }
}

impl Ops for Fake {
    fn enable(&self, _device: usize) -> Result<SamplerObject> {
        let n = {
            let mut n = self.0.objects.borrow_mut();
            *n += 1;
            *n
        };
        let sampler = ptr::without_provenance_mut(n * 0x100);
        self.on("enable", sampler)?;
        Ok(sampler)
    }
    unsafe fn set_config(&self, s: SamplerObject, _: &[u8], trigger: Trigger) -> Result<()> {
        self.0.triggers.borrow_mut().push(trigger);
        self.on("set_config", s)
    }
    unsafe fn counter_data_size(&self, s: SamplerObject, _: &mut [*const c_char]) -> Result<usize> {
        self.on("counter_data_size", s).map(|_| 64)
    }
    unsafe fn init_counter_data(&self, s: SamplerObject, _: &mut [u8]) -> Result<()> {
        self.on("init_counter_data", s)
    }
    unsafe fn start(&self, s: SamplerObject) -> Result<()> {
        self.on("start", s)
    }
    unsafe fn stop(&self, s: SamplerObject) -> Result<()> {
        self.on("stop", s)
    }
    unsafe fn disable(&self, s: SamplerObject) -> Result<()> {
        self.destroy("disable", s)
    }
    unsafe fn decode(&self, s: SamplerObject, _: &mut [u8]) -> Result<Decoded> {
        self.on("decode", s)?;
        let (overflow, full, completed) =
            self.0.decodes.borrow_mut().pop_front().unwrap_or_default();
        *self.0.completed.borrow_mut() = completed;
        *self.0.batch.borrow_mut() += 1;
        Ok(Decoded { overflow, full })
    }
    fn completed(&self, _: &[u8]) -> Result<usize> {
        self.0.log.borrow_mut().push("completed".into());
        Ok(*self.0.completed.borrow())
    }
    /// Sample `index` of decode number `batch` starts at `batch` s plus `index` × 10 ms
    /// and holds (batch, index), so tests can tell which sample came from where.
    unsafe fn sample(
        &self,
        s: SamplerObject,
        host: HostObject,
        _: &[u8],
        index: usize,
        _: &[*const c_char],
    ) -> Result<Sample> {
        self.on("sample", s)?;
        assert_eq!(host.addr(), HOST, "sample needs the host object");
        assert!(
            index < *self.0.completed.borrow(),
            "sample {index} isn't completed"
        );
        let batch = *self.0.batch.borrow();
        let start_ns = batch * 1_000_000_000 + index as u64 * 10_000_000;
        Ok(Sample {
            start_ns,
            end_ns: start_ns + 10_000_000,
            values: vec![batch as f64, index as f64],
        })
    }
    unsafe fn host_deinit(&self, host: HostObject) -> Result<()> {
        self.destroy("host_deinit", host)
    }
}

const HOST: usize = 0x1;

/// A sampler on a fake that fails `fail`, with a host object, not yet enabled. Its
/// script, and a canary that's freed with the retained buffers. Device numbers must
/// be unique per test, since a failed disable marks its device broken for the whole
/// process.
fn sampler(fail: &[&'static str], device: usize) -> (PmSampler<Fake>, Rc<Script>, Rc<()>) {
    let script = Rc::new(Script {
        fail: RefCell::new(
            fail.iter()
                .map(|f| (*f, CUptiResult::CUPTI_ERROR_UNKNOWN))
                .collect(),
        ),
        ..Default::default()
    });
    let canary = Rc::new(());
    let retained = Retained {
        metric_names: Vec::new(),
        metric_ptrs: Vec::new(),
        counter_data: Vec::new(),
        chip_c: CString::default(),
        availability: Vec::new(),
        config: Vec::new(),
        canary: canary.clone(),
    };
    let mut s = PmSampler::with_ops(Fake(script.clone()), device, 10_000_000, retained);
    s.host = ptr::without_provenance_mut(HOST);
    (s, script, canary)
}

/// Whether the retained buffers are still allocated: freeing them drops the count.
fn leaked(canary: &Rc<()>) -> bool {
    Rc::strong_count(canary) > 1
}

fn calls(script: &Script) -> Vec<String> {
    script.log.borrow().clone()
}

fn enable_calls(object: usize) -> Vec<String> {
    [
        "enable",
        "set_config",
        "counter_data_size",
        "init_counter_data",
    ]
    .iter()
    .map(|c| format!("{c} {object:#x}"))
    .collect()
}

#[test]
fn ga100_configures_the_sys_clock_trigger() {
    let (mut s, script, _) = sampler(&[], 9010);
    s.chip = "GA100".into();
    s.choose_trigger();
    s.enable().unwrap();
    assert_eq!(
        *script.triggers.borrow(),
        [Trigger::SysClock { clocks: 20_000_000 }]
    );
    assert!(s.interval_varies());

    let (mut s, script, _) = sampler(&[], 9011);
    s.chip = "GB205".into();
    s.choose_trigger();
    s.enable().unwrap();
    assert_eq!(
        *script.triggers.borrow(),
        [Trigger::Time { ns: 10_000_000 }]
    );
    assert!(!s.interval_varies());
}

#[test]
fn a_normal_cycle_frees_everything() {
    let (mut s, script, canary) = sampler(&[], 9001);
    s.enable().unwrap();
    s.start().unwrap();
    s.disable().unwrap();
    // Re-enabling makes a new object.
    s.enable().unwrap();
    s.start().unwrap();
    drop(s);
    let mut want = enable_calls(0x100);
    want.extend(["start 0x100", "stop 0x100", "disable 0x100"].map(String::from));
    want.extend(enable_calls(0x200));
    want.extend(
        [
            "start 0x200",
            "stop 0x200",
            "disable 0x200",
            "host_deinit 0x1",
        ]
        .map(String::from),
    );
    assert_eq!(calls(&script), want);
    assert!(!leaked(&canary));
    assert!(broken_reason(9001).is_none());
}

#[test]
fn configure_fails_and_cleanup_fails_then_enable_and_start_refuse() {
    let (mut s, script, canary) = sampler(&["set_config", "disable"], 9002);
    let err = s.enable().unwrap_err().to_string();
    assert!(err.starts_with("set_config:"), "{err}");
    // The cleanup disable failed: never retried, buffers leaked, sampler refuses.
    assert!(leaked(&canary));
    let err = s.enable().unwrap_err().to_string();
    assert!(
        err.starts_with("chip counters off for the rest of this process"),
        "{err}"
    );
    assert!(err.contains("disable: CUPTI_ERROR_UNKNOWN"), "{err}");
    assert!(s.start().is_err());
    drop(s);
    assert_eq!(
        calls(&script),
        ["enable 0x100", "set_config 0x100", "disable 0x100"]
    );
    // The host object holds retained buffers too, so it's left alone.
    assert!(leaked(&canary));
    // And the device isn't opened again, nor the profiler started to name its chip.
    let why = broken_reason(9002).unwrap();
    assert_eq!(chip_name(9002).unwrap_err().to_string(), why);
}

#[test]
fn disable_fails_in_drop_and_the_buffers_are_not_freed() {
    let (mut s, script, canary) = sampler(&["disable"], 9005);
    s.enable().unwrap();
    s.start().unwrap();
    drop(s);
    let mut want = enable_calls(0x100);
    want.extend(["start 0x100", "stop 0x100", "disable 0x100"].map(String::from));
    assert_eq!(calls(&script), want);
    assert!(leaked(&canary));
}

#[test]
fn host_deinit_fails_in_drop_and_the_buffers_are_not_freed() {
    let (s, script, canary) = sampler(&["host_deinit"], 9006);
    drop(s);
    assert_eq!(calls(&script), ["host_deinit 0x1"]);
    assert!(leaked(&canary));
}

#[test]
fn a_failed_stop_is_retried_and_disable_still_runs() {
    let (mut s, script, canary) = sampler(&["stop"], 9007);
    s.enable().unwrap();
    s.start().unwrap();
    let err = s.disable().unwrap_err().to_string();
    assert!(err.starts_with("stop:"), "{err}");
    // Disable ran anyway and succeeded, so the sampler is still usable.
    s.enable().unwrap();
    drop(s);
    let mut want = enable_calls(0x100);
    want.extend(["start 0x100", "stop 0x100", "disable 0x100"].map(String::from));
    want.extend(enable_calls(0x200));
    want.extend(["disable 0x200", "host_deinit 0x1"].map(String::from));
    assert_eq!(calls(&script), want);
    assert!(!leaked(&canary));
}

/// A sampler on device `device`, enabled and started, whose decodes report
/// `decodes`, with its log cleared.
fn sampling(decodes: &[(bool, bool, usize)], device: usize) -> (PmSampler<Fake>, Rc<Script>) {
    let (mut s, script, _) = sampler(&[], device);
    *script.decodes.borrow_mut() = decodes.iter().copied().collect();
    s.enable().unwrap();
    s.start().unwrap();
    script.log.borrow_mut().clear();
    (s, script)
}

/// Each sample as (decode number, index), from the values the fake gave it.
fn which(samples: &[Sample]) -> Vec<(u64, usize)> {
    samples
        .iter()
        .map(|s| (s.values[0] as u64, s.values[1] as usize))
        .collect()
}

#[test]
fn drain_decodes_until_the_image_isnt_full_and_returns_every_sample() {
    // The first decode fills the image with two samples, so drain resets it and
    // decodes again, which finds one more.
    let (mut s, script) = sampling(&[(false, true, 2), (false, false, 1)], 9009);
    let mut out = Vec::new();
    s.drain(&mut out).unwrap();
    assert_eq!(which(&out), [(1, 0), (1, 1), (2, 0)]);
    // Two decodes, one drain call.
    assert_eq!(out[1].start_ns, 1_010_000_000);
    assert_eq!(
        calls(&script),
        [
            "decode 0x100",
            "completed",
            "sample 0x100",
            "sample 0x100",
            "init_counter_data 0x100",
            "decode 0x100",
            "completed",
            "sample 0x100",
            "init_counter_data 0x100",
        ]
    );
    // Appends after what's there, and an empty buffer gives nothing.
    s.drain(&mut out).unwrap();
    assert_eq!(out.len(), 3);
    // The fill is noted once: the counts restart for the next record.
    assert_eq!(
        s.timing_lost,
        TimingLost {
            fills: 1,
            untimed: 0
        }
    );
    assert_eq!(
        s.take_timing_note().as_deref(),
        Some("counter buffer filled; 0 samples lost their timing")
    );
    assert_eq!(s.take_timing_note(), None);
}

#[test]
fn drain_reports_an_overflow_resets_and_evaluates_nothing() {
    let (mut s, script) = sampling(&[(true, false, 3)], 9010);
    let mut out = Vec::new();
    let err = s.drain(&mut out).unwrap_err().to_string();
    assert_eq!(err, OVERFLOWED);
    assert!(out.is_empty());
    assert_eq!(calls(&script), ["decode 0x100", "init_counter_data 0x100"]);
}

#[test]
fn decode_failing_with_out_of_memory_is_the_overflow_and_resets() {
    // How CUPTI reports a full hardware buffer in KEEP_OLDEST mode. After it, the
    // image is reset and the next drain works.
    let (mut s, script) = sampling(&[(false, false, 1)], 9012);
    script
        .fail
        .borrow_mut()
        .push(("decode", CUptiResult::CUPTI_ERROR_OUT_OF_MEMORY));
    let mut out = Vec::new();
    let err = s.drain(&mut out).unwrap_err().to_string();
    assert_eq!(err, OVERFLOWED);
    assert!(out.is_empty());
    s.drain(&mut out).unwrap();
    assert_eq!(out.len(), 1);
    assert_eq!(
        calls(&script),
        [
            "decode 0x100",
            "init_counter_data 0x100",
            "decode 0x100",
            "completed",
            "sample 0x100",
            "init_counter_data 0x100",
        ]
    );
}

// Replays of real CUPTI calls recorded on an RTX 5070 Ti laptop (testdata/cupti/README.md). They
// check what Diescope does with CUPTI's answers, not CUPTI itself.

use crate::collect::nvidia::fixture::Replay;

/// What replaying a recording through `PmSampler` produced.
pub(in crate::collect::nvidia) struct Replayed {
    pub(crate) samples: Vec<Sample>,
    /// Samples each drain call appended, in order.
    pub(crate) drained: Vec<usize>,
    /// Each drain's error, if it had one.
    drain_errors: Vec<String>,
    /// Decodes each drain made.
    decodes_per_drain: Vec<usize>,
    /// Completed counts CUPTI reported, in order.
    completed: Vec<usize>,
    timing_lost: TimingLost,
    metrics: usize,
}

/// Drives a `PmSampler` through `recording`: for each recorded call, the sampler
/// method that makes it. The replay fails if the sampler makes any call the
/// recording doesn't have next, or stops short.
pub(in crate::collect::nvidia) fn replay(recording: &str, device: usize) -> Replayed {
    let replay = Replay::new(recording);
    // The metric names the recording was made with, retained and pointed to as
    // `setup` does, so the replay sees what CUPTI saw.
    let metric_names: Vec<CString> = replay
        .header
        .metrics
        .as_ref()
        .expect("header lacks metrics")
        .iter()
        .map(|m| CString::new(m.as_str()).unwrap())
        .collect();
    let metrics = metric_names.len();
    let metric_ptrs = metric_names.iter().map(|m| m.as_ptr()).collect();
    let retained = Retained {
        metric_names,
        metric_ptrs,
        counter_data: Vec::new(),
        chip_c: CString::default(),
        availability: Vec::new(),
        config: Vec::new(),
        canary: Rc::new(()),
    };
    let interval = replay.header.interval_ns.expect("header lacks interval_ns");
    let chip = replay.header.chip.clone().unwrap_or_default();
    let mut s = PmSampler::with_ops(replay, device, interval, retained);
    s.host = ptr::without_provenance_mut(HOST);
    // As `setup` does, once it knows the chip.
    s.chip = chip;
    s.choose_trigger();
    let mut out = Replayed {
        samples: Vec::new(),
        drained: Vec::new(),
        drain_errors: Vec::new(),
        decodes_per_drain: Vec::new(),
        completed: Vec::new(),
        timing_lost: TimingLost::default(),
        metrics,
    };
    while let Some(call) = s.ops.peek() {
        let before = s.ops.remaining();
        match call.as_str() {
            "enable" => s.enable().unwrap(),
            "start" => s.start().unwrap(),
            "stop" => s.stop().unwrap(),
            "disable" => s.disable().unwrap(),
            "decode" => {
                let decodes = s.ops.decodes.get();
                let had = out.samples.len();
                if let Err(e) = s.drain(&mut out.samples) {
                    out.drain_errors.push(e.to_string());
                }
                out.drained.push(out.samples.len() - had);
                out.decodes_per_drain.push(s.ops.decodes.get() - decodes);
            }
            "host_deinit" => {
                assert_eq!(s.ops.remaining(), 1, "host_deinit is the last call");
                out.completed = s.ops.completed.borrow().clone();
                out.timing_lost = s.timing_lost;
                drop(s);
                return out;
            }
            other => panic!("no sampler method makes {other}"),
        }
        assert!(s.ops.remaining() < before, "{call} consumed nothing");
    }
    panic!("the recording ended without host_deinit");
}

/// CUPTI's sample boundaries jitter: in the normal recording one sample starts 0.4 µs
/// before the one before it ends. Overlaps this small are allowed.
const JITTER_NS: u64 = 1_000;

/// Every sample CUPTI completed came out, each with a value per metric, in order and
/// not overlapping beyond `JITTER_NS`.
fn assert_complete(r: &Replayed) {
    assert_eq!(r.samples.len(), r.completed.iter().sum::<usize>());
    assert!(r.metrics > 0);
    for s in &r.samples {
        assert_eq!(s.values.len(), r.metrics);
        assert!(s.start_ns < s.end_ns);
        assert!(s.values.iter().all(|v| v.is_finite()));
    }
    assert_in_order(&r.samples.iter().collect::<Vec<_>>());
}

fn assert_in_order(samples: &[&Sample]) {
    for w in samples.windows(2) {
        assert!(
            w[0].end_ns <= w[1].start_ns + JITTER_NS,
            "sample at {} overlaps the one before by {} ns",
            w[1].start_ns,
            w[0].end_ns.saturating_sub(w[1].start_ns)
        );
    }
}

/// Each sample starts where the one before ended, within `JITTER_NS`: none lost.
fn assert_no_gaps(r: &Replayed) {
    for w in r.samples.windows(2) {
        assert!(
            w[1].start_ns <= w[0].end_ns + JITTER_NS,
            "{} ns gap before the sample at {}",
            w[1].start_ns - w[0].end_ns,
            w[1].start_ns
        );
    }
}

#[test]
fn replay_normal() {
    let r = replay(include_str!("../testdata/cupti/normal.jsonl"), 9101);
    assert!(r.drain_errors.is_empty(), "{:?}", r.drain_errors);
    assert!(r.samples.len() > 50, "{} samples", r.samples.len());
    assert_complete(&r);
    assert_no_gaps(&r);
    // Nothing filled the image, so each drain decoded once, and there's no note.
    assert!(r.decodes_per_drain.iter().all(|&d| d == 1));
    assert_eq!(r.timing_lost, TimingLost::default());
    assert_eq!(r.timing_lost.note(None), None);
}

#[test]
fn replay_image_full() {
    // Recorded with room for 4 samples, so CUPTI stops with the image full and drain
    // resets it and decodes again until it isn't. Every sample comes out, but on
    // the RTX 5070 Ti laptop (driver 610.57.04) nearly all from the decodes after a reset are
    // untimed: they start and end at one earlier instant (in this recording, one of
    // two times early in the run). Now and then the last sample of such a decode has
    // a real time. Untimed samples carry real counter values, but with no duration
    // they weigh nothing in `summarize`, so a run that fills the image is measured
    // on the samples that kept their times: 233 of 617 here, 38%.
    // Production sizes the image to the caller's cadence (`image_samples`): 10 s
    // for `run`. Draining every second is a sleep, not a limit: a drain that stalls
    // longer (a stopped process, a starved CPU) fills it. So the sampler counts each
    // fill and each untimed sample, and the note, with the image's size, reaches the
    // report and `run`'s output.
    let r = replay(include_str!("../testdata/cupti/image_full.jsonl"), 9102);
    assert!(r.drain_errors.is_empty(), "{:?}", r.drain_errors);
    let fills = include_str!("../testdata/cupti/image_full.jsonl")
        .matches(r#""stop_reason":1"#)
        .count() as u64;
    assert_eq!(
        r.timing_lost,
        TimingLost {
            fills,
            untimed: r.samples.iter().filter(|s| s.start_ns == s.end_ns).count() as u64,
        }
    );
    assert_eq!(
        r.timing_lost.note(None).as_deref(),
        Some("counter buffer filled; 384 samples lost their timing")
    );
    // The real sampler's notes say how big the image was.
    assert_eq!(
        r.timing_lost.note(Some(4)).as_deref(),
        Some("counter buffer filled (room for 4 samples); 384 samples lost their timing")
    );
    assert_eq!(r.samples.len(), r.completed.iter().sum::<usize>());
    assert!(r.completed.iter().all(|&n| n <= 4));
    assert!(r.decodes_per_drain.iter().any(|&d| d > 1));

    // Samples from the decodes after a reset, in each drain.
    let mut after_reset: Vec<&Sample> = Vec::new();
    let mut at = 0;
    let mut decode = 0;
    for &decodes in &r.decodes_per_drain {
        let mut drain_start = None;
        for k in 0..decodes {
            let n = r.completed[decode];
            let batch = &r.samples[at..at + n];
            if k == 0 {
                drain_start = batch.first().map(|s| s.start_ns);
            } else {
                for s in batch.iter().filter(|s| s.start_ns == s.end_ns) {
                    assert!(drain_start.is_none_or(|d| s.start_ns <= d), "stale");
                }
                after_reset.extend(batch);
            }
            at += n;
            decode += 1;
        }
    }
    let (untimed, timed): (Vec<&Sample>, Vec<&Sample>) =
        r.samples.iter().partition(|s| s.start_ns == s.end_ns);
    // Every untimed sample came after a reset, and most of those are untimed.
    assert_eq!(
        untimed.len(),
        after_reset
            .iter()
            .filter(|s| s.start_ns == s.end_ns)
            .count()
    );
    assert!(untimed.len() * 10 >= after_reset.len() * 9);
    // Real values, at least some of the time: the recording ran a GEMM.
    assert!(untimed.iter().any(|s| s.values[0] > 1.0));
    assert_in_order(&timed);
    let timed_ns: u64 = timed.iter().map(|s| s.end_ns - s.start_ns).sum();

    // What that does to the numbers: only the timed samples count. The recording is from
    // before L1 was a unit, so it's read in the layout of then.
    let layout = crate::fixtures::before_l1(super::super::units::layout());
    let mut samples = r.samples;
    crate::collect::with_engines(&layout, &mut samples, &[None, None]);
    let s = crate::metrics::summarize(&layout, &samples, 0, u64::MAX).unwrap();
    assert_eq!(s.covered_ns, timed_ns);
}

#[test]
fn replay_overflow() {
    // CUPTI reports the full hardware buffer as decode failing with OUT_OF_MEMORY.
    // Drain resets the image (the replay checks the order) and reports the loss.
    let r = replay(include_str!("../testdata/cupti/overflow.jsonl"), 9103);
    assert_eq!(r.drain_errors, [OVERFLOWED]);
    assert!(r.samples.is_empty());
}

#[test]
fn replay_stop_reason_other() {
    // At a 1 ms interval, decodes on the RTX 5070 Ti laptop stop with reason 0 ("other"), neither
    // image full nor end of records. Drain treats it like end of records: it stops
    // decoding, and the next drain carries on. No sample goes missing.
    let recording = include_str!("../testdata/cupti/interval_1ms.jsonl");
    assert!(recording.contains(r#""call":"decode","rc":0,"overflow":0,"stop_reason":0"#));
    let r = replay(recording, 9104);
    assert!(r.drain_errors.is_empty(), "{:?}", r.drain_errors);
    assert!(r.decodes_per_drain.iter().all(|&d| d == 1));
    assert_complete(&r);
    assert_no_gaps(&r);
}
