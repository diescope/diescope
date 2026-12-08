use super::child::{serve_on, FakeChip};
use super::*;
use std::os::unix::process::ExitStatusExt as _;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

#[test]
fn a_death_says_what_ended_the_sampler_and_what_it_was_doing() {
    let sig = |s| Some(ExitStatus::from_raw(s));
    assert_eq!(
        death_note(sig(8), Some("draining the counters")),
        "chip counters stopped: the sampler was killed by signal 8 (SIGFPE) while draining the counters"
    );
    assert_eq!(
        death_note(sig(64), None),
        "chip counters stopped: the sampler was killed by signal 64"
    );
    assert_eq!(
        death_note(sig(3 << 8), None),
        "chip counters stopped: the sampler exited with status 3"
    );
    assert!(death_note(None, None).contains("unknown"));
    assert_eq!(
        timing_note(1, 30, Some(64)).as_deref(),
        Some("counter buffer filled (room for 64 samples); 30 samples lost their timing")
    );
    assert_eq!(timing_note(0, 0, Some(64)), None);
}

#[test]
fn the_child_reads_back_the_arguments_it_was_given() {
    let c = Cadence {
        interval_ms: 10,
        drain_ms: 100,
        hold_ms: 10_000,
    };
    let a = Args::parse(
        Args::for_device("0000:01:00.0", Some("Blackwell"), c, 13, Some(320e9)).into_iter(),
    )
    .unwrap();
    assert_eq!(
        a,
        Args {
            bus_id: "0000:01:00.0".into(),
            arch: Some("Blackwell".into()),
            cadence: Some(c),
            values: 13,
            memory_peak: Some(320e9),
            ..Args::default()
        }
    );
    // Without a peak, none is sent.
    let args = Args::for_device("0000:01:00.0", None, c, 13, None);
    assert!(!args.contains(&"--memory-peak".to_string()));
    assert_eq!(Args::parse(args.into_iter()).unwrap().memory_peak, None);
    let e = Args::parse(["--frobnicate".to_string()].into_iter()).unwrap_err();
    assert_eq!(e.to_string(), "unknown sampler option '--frobnicate'");
    for h in ["--help", "-h"] {
        let e = Args::parse([h.to_string()].into_iter()).unwrap_err();
        assert!(e.to_string().contains("internal"), "{e}");
    }
    let e = Args::parse(["--values".to_string()].into_iter()).unwrap_err();
    assert_eq!(e.to_string(), "--values needs a value");
    let a = Args::parse(
        ["--fake", "0", "--fake-value", "42.5"]
            .into_iter()
            .map(String::from),
    )
    .unwrap();
    assert_eq!((a.fake, a.fake_value), (Some(0), Some(42.5)));
}

/// A child for tests: a thread serving a fake over two pipes, and its process stand-in.
/// `done` is set when the thread ends, however it ends; `killed` when the parent kills
/// it. A crash ends the thread, which the stand-in reports as SIGFPE.
struct FakeProc {
    done: Arc<AtomicBool>,
    killed: Arc<AtomicBool>,
    /// Stuck in the kernel: a kill doesn't end it.
    stuck: bool,
}

impl Proc for FakeProc {
    fn kill(&mut self) {
        self.killed.store(true, Ordering::SeqCst);
    }
    fn try_wait(&mut self) -> Option<ExitStatus> {
        if self.done.load(Ordering::SeqCst) {
            return Some(ExitStatus::from_raw(8));
        }
        (self.killed.load(Ordering::SeqCst) && !self.stuck).then(|| ExitStatus::from_raw(9))
    }
}

struct SetOnDrop(Arc<AtomicBool>);
impl Drop for SetOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

/// Ends the serving thread as a crash ends the child, without the panic message.
fn crash() {
    std::panic::resume_unwind(Box::new("the fake crashed"));
}

struct Fake {
    chip: Result<ChildChip>,
    done: Arc<AtomicBool>,
    killed: Arc<AtomicBool>,
}

fn fake(
    setup: impl FnOnce(&mut FakeChip) + Send + 'static,
    values: usize,
    timeout: Duration,
) -> Fake {
    fake_with(setup, values, timeout, &["fake"], false)
}

fn fake_with(
    setup: impl FnOnce(&mut FakeChip) + Send + 'static,
    values: usize,
    timeout: Duration,
    labels: &[&'static str],
    stuck: bool,
) -> Fake {
    let (done, killed) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    let (req_r, req_w) = std::io::pipe().unwrap();
    let (resp_r, resp_w) = std::io::pipe().unwrap();
    let flag = done.clone();
    std::thread::spawn(move || {
        let _done = SetOnDrop(flag);
        let mut f = FakeChip::new(Some(3), 4, 0);
        f.crash = crash;
        setup(&mut f);
        let mut w = BufWriter::new(resp_w);
        let _ = serve_on(&mut f, BufReader::new(req_r), &mut w);
    });
    let proc = Box::new(FakeProc {
        done: done.clone(),
        killed: killed.clone(),
        stuck,
    });
    let chip = ChildChip::connect(proc, Box::new(req_w), resp_r, labels, values, timeout);
    Fake { chip, done, killed }
}

#[test]
fn samples_and_notes_cross_and_survive_a_crash_in_the_child() {
    let f = fake(|f| f.crash_after = Some(2), 4, TIMEOUT);
    let mut c = f.chip.unwrap();
    assert_eq!((c.label(), c.chip()), ("fake", "FAKE"));
    let mut out = Vec::new();
    c.set(true, true, &mut out).unwrap();
    c.drain(&mut out).unwrap();
    assert_eq!(
        c.take_notes(),
        [
            "counter buffer filled (room for 64 samples); 1 samples lost their timing",
            "fake source"
        ]
    );
    c.drain(&mut out).unwrap();
    assert_eq!(out.len(), 6);
    assert_eq!(out[3].values, [200.0, 201.0, 202.0, 203.0]);
    // The third drain crashes the child.
    let e = c.drain(&mut out).unwrap_err();
    let died = e.downcast_ref::<SamplerDied>().expect("a SamplerDied");
    assert_eq!(
        died.0,
        "chip counters stopped: the sampler was killed by signal 8 (SIGFPE) while draining the counters"
    );
    assert_eq!(out.len(), 6);
    // Every call after says the same, and the notes from before the crash remain.
    let e = c.set(false, true, &mut out).unwrap_err();
    assert!(e.downcast_ref::<SamplerDied>().is_some());
    assert_eq!(
        c.take_notes(),
        [
            "counter buffer filled (room for 64 samples); 1 samples lost their timing",
            "fake source"
        ]
    );
    assert_eq!(c.take_notes(), ["fake source"]);
}

/// Drops a source words itself cross with their words, add up until `take_notes`, and
/// restart. Ones that mark the run mark it only past `MARK_SHARE` of the samples.
#[test]
fn noted_drops_reach_the_notes_and_can_mark_the_run() {
    let f = fake(|f| f.noted_per_drain = 1, 4, TIMEOUT);
    let mut c = f.chip.unwrap();
    let mut out = Vec::new();
    c.set(true, true, &mut out).unwrap();
    c.drain(&mut out).unwrap();
    c.drain(&mut out).unwrap();
    // 6 samples sent and 2 dropped: 25%.
    let notes = c.take_notes();
    assert!(notes.contains(&"2 chip samples were dropped by the fake".to_string()));
    assert!(notes.contains(
        &"the chip counters misbehaved on this run: 25.0% of samples were dropped by the fake"
            .to_string()
    ));
    assert!(!c.take_notes().iter().any(|n| n.contains("by the fake")));
    c.drain(&mut out).unwrap();
    assert!(c
        .take_notes()
        .contains(&"1 chip sample was dropped by the fake".to_string()));

    let why = |marks| vec![("misread".to_string(), 1, marks)];
    // 1 in 100 is not over the share; 1 in 99 is.
    assert_eq!(noted_notes(&why(true), 99), ["1 chip sample was misread"]);
    assert_eq!(
        noted_notes(&why(true), 98),
        [
            "1 chip sample was misread",
            "the chip counters misbehaved on this run: 1.0% of samples were misread"
        ]
    );
    // Drops that don't mark aren't in the share: 1 of the 99 the misreads were chosen
    // from marks, with 50 boundary drops besides.
    let both = vec![
        ("at a boundary".to_string(), 50, false),
        why(true).remove(0),
    ];
    assert_eq!(
        noted_notes(&both, 98)[2],
        "the chip counters misbehaved on this run: 1.0% of samples were misread"
    );
    // Drops that don't mark never do, and nothing dropped says nothing.
    assert_eq!(noted_notes(&why(false), 0), ["1 chip sample was misread"]);
    assert!(noted_notes(&[("misread".into(), 0, true)], 0).is_empty());
}

#[test]
fn a_hung_child_is_killed_after_the_timeout() {
    let f = fake(|f| f.hang_after = Some(1), 4, Duration::from_secs(1));
    let mut c = f.chip.unwrap();
    let mut out = Vec::new();
    c.drain(&mut out).unwrap();
    let e = c.drain(&mut out).unwrap_err();
    assert_eq!(
        e.to_string(),
        "chip counters stopped: the sampler stopped responding for 1 s and was ended"
    );
    assert!(f.killed.load(Ordering::SeqCst));
}

#[test]
fn a_sample_of_the_wrong_length_ends_the_child() {
    let f = fake(|f| f.short_after = Some(1), 4, TIMEOUT);
    let mut c = f.chip.unwrap();
    let mut out = Vec::new();
    c.drain(&mut out).unwrap();
    let e = c.drain(&mut out).unwrap_err();
    assert_eq!(
        e.to_string(),
        "chip counters stopped: the sampler sent a sample with 3 values, not 4"
    );
    assert!(f.killed.load(Ordering::SeqCst));
    assert_eq!(out.len(), 3);
}

#[test]
fn a_dropped_child_is_asked_to_quit_and_not_killed() {
    let f = fake(|_| {}, 4, TIMEOUT);
    let c = f.chip.unwrap();
    drop(c);
    assert!(f.done.load(Ordering::SeqCst));
    assert!(!f.killed.load(Ordering::SeqCst));
}

/// The real process handle, on `sh` rather than diescope: wait4 reaps with the status and
/// CPU time, a reaped process is never signalled, and `try_wait` doesn't block.
#[test]
fn the_sampler_process_is_reaped_with_its_status_and_cpu() {
    let sh = |script: &str| SamplerProc {
        child: Command::new("sh").args(["-c", script]).spawn().unwrap(),
        ended: None,
    };
    // SIGTERM, which dumps no core: a test's signal shouldn't look like a crash.
    let mut p = sh("kill -TERM $$");
    let s = p.reap(true).unwrap();
    assert_eq!(s.signal(), Some(15));
    assert!(p.cpu().is_some());
    // Reaped: kill does nothing, and waiting again gives the same status.
    p.kill();
    assert_eq!(p.reap(true).unwrap().signal(), Some(15));
    let mut p = sh("exit 3");
    assert_eq!(p.reap(true).unwrap().code(), Some(3));
    let mut p = sh("sleep 30");
    assert_eq!(p.try_wait(), None);
    assert_eq!(p.cpu(), None);
    p.kill();
    assert_eq!(p.reap(true).unwrap().signal(), Some(9));
}

/// A child stuck in the kernel isn't waited on for ever: the hang is reported after the
/// timeout and the bounded wait for the kill.
#[test]
fn a_child_that_wont_die_is_left_after_a_bounded_wait() {
    let f = fake_with(
        |f| f.hang_after = Some(0),
        4,
        Duration::from_secs(1),
        &["fake"],
        true,
    );
    let mut c = f.chip.unwrap();
    let start = std::time::Instant::now();
    let e = c.drain(&mut Vec::new()).unwrap_err();
    assert!(start.elapsed() < Duration::from_secs(1) + END_WAIT + Duration::from_secs(1));
    assert!(e.to_string().contains("stopped responding"));
    let start = std::time::Instant::now();
    drop(c);
    assert!(start.elapsed() < END_WAIT + Duration::from_secs(1));
}

#[test]
fn a_source_the_caller_doesnt_expect_is_refused() {
    let f = fake_with(|_| {}, 4, TIMEOUT, &["cupti-pm"], false);
    assert_eq!(
        f.chip.err().unwrap().to_string(),
        "the sampler's source is unknown: fake"
    );
}

/// `finish` quits the child for good, keeps its notes, and gives its CPU time, which a
/// stand-in process doesn't have. Calls after fail, and dropping it after is quiet.
#[test]
fn a_finished_child_quits_and_keeps_its_notes() {
    let f = fake(|_| {}, 4, TIMEOUT);
    let mut c = f.chip.unwrap();
    c.drain(&mut Vec::new()).unwrap();
    assert_eq!(c.finish(), None);
    assert!(f.done.load(Ordering::SeqCst));
    assert!(!f.killed.load(Ordering::SeqCst));
    assert!(c.drain(&mut Vec::new()).is_err());
    assert_eq!(
        c.take_notes().last().map(String::as_str),
        Some("fake source")
    );
    assert_eq!(c.finish(), None);
    drop(c);
    assert!(!f.killed.load(Ordering::SeqCst));
}

#[test]
fn the_wrong_value_count_is_refused() {
    let f = fake(|_| {}, 5, TIMEOUT);
    assert_eq!(
        f.chip.err().unwrap().to_string(),
        "the sampler gives 4 values a sample, and the layout has 5"
    );
}

/// The child's stderr reaches the parent's `say`: line by line, a last line without a
/// newline too, and bytes that aren't UTF-8.
#[test]
fn child_stderr_goes_through_say() {
    crate::collect::SAID.with(|s| s.borrow_mut().clear());
    let text: &[u8] = b"cuda: some line\nsecond \xff line\nno newline";
    forward_stderr(text);
    let said = crate::collect::SAID.with(|s| s.borrow().clone());
    assert_eq!(
        said,
        ["cuda: some line", "second \u{fffd} line", "no newline"]
    );
}

#[test]
fn the_cu_count_crosses_to_the_child_and_a_count_too_large_for_it_is_refused() {
    let a = Args::parse(["--cus", "304"].into_iter().map(String::from)).unwrap();
    assert_eq!(a.cus, Some(304));
    assert_eq!(Args::parse(std::iter::empty()).unwrap().cus, None);
    let e = Args::parse(["--cus", "4294967296"].into_iter().map(String::from)).unwrap_err();
    assert_eq!(e.to_string(), "--cus");
    let e = Args::parse(["--cus", "x"].into_iter().map(String::from)).unwrap_err();
    assert_eq!(e.to_string(), "--cus x");
}
