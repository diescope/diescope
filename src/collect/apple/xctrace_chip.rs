use super::units::{self, Powered, Slot};
use super::xctrace_parse::{self, Binned, Counter};
use super::{ioreport, xctrace, xctrace_store, Intervals};
use crate::collect::{CaptureFacts, ChipSource, CounterRow, Sample};
use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub(super) const BIN: Duration = Duration::from_millis(100);

pub(super) struct Read {
    pub(super) counters: Vec<Counter>,
    pub(super) binned: Binned,
    pub(super) start_ns: u64,
    /// Where the counters came from: "store", or "export" when the store was refused.
    pub(super) how: &'static str,
}

pub(super) type Export<'a> = &'a mut dyn FnMut(Option<&str>, &Path) -> Result<()>;

fn read_store(trace: &Path) -> Result<(Vec<Counter>, Binned, u64)> {
    let counters = xctrace_store::counters(trace)?;
    let start = xctrace_store::start_unix_ns(trace)?;
    let binned = xctrace_store::bins(trace, &counters, BIN.as_nanos() as u64)?;
    Ok((counters, binned, start))
}

fn read_export(scratch: &Path, export: Export) -> Result<(Vec<Counter>, Binned, u64)> {
    let (toc, info, values) = (
        scratch.join("toc.xml"),
        scratch.join("info.xml"),
        scratch.join("values.xml"),
    );
    export(None, &toc)?;
    export(Some("gpu-counter-info"), &info)?;
    export(Some("gpu-counter-value"), &values)?;
    let open = |p: &Path| -> Result<_> {
        let file = std::fs::File::open(p).with_context(|| format!("no {}", p.display()))?;
        Ok(std::io::BufReader::new(file))
    };
    let counters = xctrace_parse::counters(open(&info)?)?;
    let binned = xctrace_parse::bins(open(&values)?, &counters, BIN.as_nanos() as u64)?;
    let toc = std::fs::read_to_string(&toc)?;
    let start = xctrace_parse::start_unix_ns(&toc)?;
    Ok((counters, binned, start))
}

fn trusted(binned: &Binned) -> Result<()> {
    if binned.missed_refs > 0 {
        bail!(
            "the xctrace export referred to {} values it hadn't defined, so its counters \
             can't be trusted and there's no DIE-Util",
            binned.missed_refs
        );
    }
    Ok(())
}

pub(super) fn read_capture(trace: &Path, scratch: &Path, export: Export) -> Result<Read> {
    let (counters, binned, start_ns, how) = match read_store(trace) {
        Ok((counters, binned, start)) => (counters, binned, start, "store"),
        Err(refused) => {
            crate::collect::say(format!(
                "diescope: couldn't read the trace's counter store ({refused:#}); exporting it \
                 instead, which takes minutes"
            ));
            let (counters, binned, start) = read_export(scratch, export).with_context(|| {
                format!("the trace's counter store couldn't be read ({refused:#}), nor exported")
            })?;
            (counters, binned, start, "export")
        }
    };
    trusted(&binned)?;
    Ok(Read {
        counters,
        binned,
        start_ns,
        how,
    })
}

fn reused_note(b: &Binned) -> String {
    format!(
        "Late rows left out: {}; samples affected: {}",
        b.reused_index_rows, b.reused_samples
    )
}

pub(super) fn save_note(after_run_s: Option<f64>, read: &str) -> String {
    let save = match after_run_s {
        Some(s) => format!("{s:.1} s after the run"),
        None => "at capture limit, before the run ended".into(),
    };
    format!("xctrace save: {save}; counters read from: {read}")
}

pub(super) struct Converted {
    pub(super) samples: Vec<Sample>,
    pub(super) rows: Vec<CounterRow>,
    pub(super) notes: Vec<String>,
}

/// What the capture alone knows of its bins; which bins count is `run::capture`'s say.
pub(super) struct Shape {
    on_ns: u64,
}

fn bin_notes(odd: (u64, u64, u64)) -> Vec<String> {
    if odd.0 + odd.1 + odd.2 == 0 {
        return Vec::new();
    }
    vec![format!(
        "Malformed rows left out: {} without a value, {} duplicate ring, {} bad ring",
        odd.0, odd.1, odd.2
    )]
}

pub(super) fn to_samples(
    read: &Read,
    slots: &[Slot],
    n_units: usize,
    powered: &[Powered],
    (on_ns, off_ns): (u64, u64),
) -> Result<Converted> {
    let bin_ns = BIN.as_nanos() as u64;
    let window = (on_ns.max(read.start_ns), off_ns);
    let found = units::analyze(
        &read.binned.bins,
        &read.counters,
        slots,
        n_units,
        read.start_ns,
        bin_ns,
        powered,
        window,
    )?;
    let b = &read.binned;
    Ok(Converted {
        samples: found.samples,
        rows: found.rows,
        notes: bin_notes((b.skipped_rows, b.duplicate_rows, b.bad_ring_rows)),
    })
}

pub(super) fn facts(on_ns: u64, pause: Duration, limit_s: u64) -> CaptureFacts {
    CaptureFacts {
        capture_start_ns: on_ns,
        pause,
        limit_s,
        bin_ms: BIN.as_millis() as u64,
    }
}

pub(super) struct Limits {
    pub(super) start: Duration,
    pub(super) save: Duration,
}

#[cfg(target_os = "macos")]
const LIMITS: Limits = Limits {
    start: Duration::from_secs(60),
    save: Duration::from_secs(180),
};

pub(super) type ExportFn = Box<dyn FnMut(Option<&str>, &Path) -> Result<()>>;
pub(super) type Reader = Box<dyn FnMut() -> Option<(u64, f64)> + Send>;
pub(super) type Clock = Arc<dyn Fn() -> u64 + Send + Sync>;

pub(super) struct Parts {
    pub(super) chip: String,
    pub(super) slots: Vec<Slot>,
    pub(super) n_units: usize,
    pub(super) capture: Duration,
    pub(super) scratch: PathBuf,
    pub(super) record: Command,
    pub(super) export: ExportFn,
    pub(super) reader: Reader,
    pub(super) clock: Clock,
    pub(super) limits: Limits,
    pub(super) keep: Option<PathBuf>,
}

struct IoThread {
    stop: Arc<AtomicBool>,
    powered: Arc<Mutex<Vec<Powered>>>,
    handle: std::thread::JoinHandle<()>,
}

pub(super) fn powered_reader(mut intervals: impl Intervals + Send + 'static) -> Reader {
    Box::new(move || {
        let iv = intervals.read().ok()?;
        let reading = ioreport::decode(&iv)?;
        Some((iv.dt_ns, reading.util_pct / 100.0))
    })
}

fn start_powered(mut read: Reader, clock: Clock, every: Duration) -> IoThread {
    let stop = Arc::new(AtomicBool::new(false));
    let powered = Arc::new(Mutex::new(Vec::new()));
    let (s, p) = (stop.clone(), powered.clone());
    let handle = std::thread::spawn(move || {
        while !s.load(Ordering::Relaxed) {
            std::thread::sleep(every);
            let Some((dt_ns, fraction)) = read() else {
                continue;
            };
            let end_ns = clock();
            let mut v = p.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            v.push(Powered {
                start_ns: end_ns.saturating_sub(dt_ns),
                end_ns,
                fraction,
            });
        }
    });
    IoThread {
        stop,
        powered,
        handle,
    }
}

fn stop_powered(io: IoThread) -> Vec<Powered> {
    io.stop.store(true, Ordering::Relaxed);
    let _ = io.handle.join();
    let mut v = io
        .powered
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    std::mem::take(&mut *v)
}

struct Reaped {
    success: bool,
    status: String,
    cpu: Duration,
}

fn cpu_of(r: &libc::rusage) -> Duration {
    let tv =
        |t: libc::timeval| Duration::new(t.tv_sec.max(0) as u64, t.tv_usec.max(0) as u32 * 1000);
    tv(r.ru_utime) + tv(r.ru_stime)
}

fn reap(pid: i32, block: bool) -> Option<Reaped> {
    let mut status: libc::c_int = 0;
    // SAFETY: an all-zero rusage is a valid value of the plain C struct.
    let mut r: libc::rusage = unsafe { std::mem::zeroed() };
    let flags = if block { 0 } else { libc::WNOHANG };
    // SAFETY: `status` and `r` are valid for writes; `pid` is a child of ours.
    let got = unsafe { libc::wait4(pid, &raw mut status, flags, &raw mut r) };
    (got == pid).then(|| Reaped {
        success: libc::WIFEXITED(status) && libc::WEXITSTATUS(status) == 0,
        status: if libc::WIFEXITED(status) {
            format!("exit status {}", libc::WEXITSTATUS(status))
        } else {
            format!("signal {}", libc::WTERMSIG(status))
        },
        cpu: cpu_of(&r),
    })
}

pub(super) struct XctraceChip {
    p: Parts,
    /// The running xctrace and when it said it was recording, on the run's clock.
    child: Option<(Child, u64)>,
    io: Option<IoThread>,
    reader: Option<Reader>,
    done: bool,
    notes: Vec<String>,
    cpu: Option<Duration>,
    pause: Duration,
    shape: Option<Shape>,
    began: Option<Instant>,
    stop_at: Option<Instant>,
    command: String,
    lines: Vec<String>,
    log_bytes: Vec<u8>,
    attempted: bool,
    rows: Vec<CounterRow>,
    good: bool,
    released: bool,
    told: bool,
    moved: Option<PathBuf>,
}

impl XctraceChip {
    pub(super) fn new(mut p: Parts) -> Self {
        let reader = Some(std::mem::replace(&mut p.reader, Box::new(|| None)));
        let command = format!("{:?}", p.record);
        XctraceChip {
            command,
            lines: Vec::new(),
            log_bytes: Vec::new(),
            attempted: false,
            rows: Vec::new(),
            good: false,
            released: false,
            told: false,
            moved: None,
            p,
            child: None,
            io: None,
            reader,
            done: false,
            notes: Vec::new(),
            cpu: None,
            pause: Duration::ZERO,
            shape: None,
            began: None,
            stop_at: None,
        }
    }

    fn trace(&self) -> PathBuf {
        self.p.scratch.join("capture.trace")
    }

    fn log(&self) -> PathBuf {
        self.p.scratch.join("record.log")
    }

    fn start(&mut self) -> Result<()> {
        let started = self.try_start();
        if started.is_err() {
            self.done = true;
            self.cleanup_io();
        }
        started
    }

    fn try_start(&mut self) -> Result<()> {
        let begun = Instant::now();
        self.attempted = true;
        self.began = Some(begun);
        self.lines.push(format!(
            "start: xctrace was started at {} ns on the run's clock",
            crate::time::now_ns()
        ));
        if let Some(read) = self.reader.take() {
            self.io = Some(start_powered(read, self.p.clock.clone(), BIN));
        }
        let log = std::fs::File::create(self.log())
            .with_context(|| format!("couldn't create {}", self.log().display()))?;
        let mut child = self
            .p
            .record
            .stdout(log.try_clone()?)
            .stderr(log)
            .stdin(Stdio::null())
            .spawn()
            .context("couldn't start xctrace")?;
        loop {
            let said = String::from_utf8_lossy(&std::fs::read(self.log()).unwrap_or_default())
                .into_owned();
            if said.contains("Ctrl-C") {
                break;
            }
            match child.try_wait() {
                Ok(Some(status)) => {
                    self.ended(format!("{status} before recording"));
                    bail!(
                        "xctrace exited with {status} before recording: {}",
                        said.trim()
                    )
                }
                Ok(None) => {}
                Err(e) => {
                    let status = xctrace::interrupt(&mut child, Duration::from_secs(10));
                    self.ended(format!("{status:?} after SIGINT: {e}"));
                    return Err(e).context("couldn't check on xctrace");
                }
            }
            if begun.elapsed() > self.p.limits.start {
                let status = xctrace::interrupt(&mut child, Duration::from_secs(10));
                self.ended(format!("{status:?} after SIGINT, no recording yet"));
                bail!(
                    "xctrace didn't start recording within {:?}",
                    self.p.limits.start
                );
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        self.child = Some((child, (self.p.clock)()));
        self.pause = begun.elapsed();
        self.lines.push(format!(
            "start: xctrace said it was recording after {:.1} s",
            self.pause.as_secs_f64()
        ));
        Ok(())
    }

    fn since_start(&self) -> f64 {
        self.began.map_or(0.0, |b| b.elapsed().as_secs_f64())
    }

    /// The moment diescope asks xctrace to stop, or sees that it already has.
    fn stopping(&mut self, how: &str) {
        self.stop_at = Some(Instant::now());
        self.lines.push(format!(
            "stop: {how} at {} ns on the run's clock, {:.1} s after xctrace was started",
            crate::time::now_ns(),
            self.since_start()
        ));
    }

    fn ended(&mut self, how: String) {
        let after_stop = self.stop_at.map_or(String::new(), |s| {
            format!(
                ", {:.1} s after the stop was requested",
                s.elapsed().as_secs_f64()
            )
        });
        self.lines.push(format!(
            "exit: {how}; at {} ns on the run's clock, {:.1} s after xctrace was started{after_stop}",
            crate::time::now_ns(),
            self.since_start()
        ));
    }

    fn stop_and_save(&mut self, mut child: Child) -> Result<bool> {
        let pid = child.id() as i32;
        let mut saved_during_run = false;
        let reaped = match reap(pid, false) {
            Some(r) => {
                saved_during_run = true;
                r
            }
            None => {
                let _ = Command::new("kill")
                    .args(["-INT", &pid.to_string()])
                    .status();
                let started = Instant::now();
                loop {
                    if let Some(r) = reap(pid, false) {
                        break r;
                    }
                    if started.elapsed() > self.p.limits.save {
                        let _ = child.kill();
                        let r = reap(pid, true);
                        self.ended(format!(
                            "killed after {:.1} s at the save limit; {}",
                            started.elapsed().as_secs_f64(),
                            r.as_ref().map_or("not reaped", |r| r.status.as_str())
                        ));
                        self.cleanup_io();
                        bail!(
                            "xctrace took over {} s to save its trace and was killed{}",
                            self.p.limits.save.as_secs(),
                            if r.is_some() { "" } else { " (and not reaped)" }
                        );
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
        };
        self.cpu = Some(reaped.cpu);
        self.ended(reaped.status.clone());
        if !reaped.success {
            self.cleanup_io();
            bail!("xctrace exited unsuccessfully, so its trace isn't read");
        }
        Ok(saved_during_run)
    }

    fn finish_capture(&mut self, child: Child, on_ns: u64, out: &mut Vec<Sample>) -> Result<()> {
        self.done = true;
        let off_ns = (self.p.clock)();
        self.stopping(&format!(
            "the run ended at {off_ns} ns; the capture started at {on_ns} ns"
        ));
        let stopped = Instant::now();
        let saved_during_run = self.stop_and_save(child).inspect_err(|_| {
            self.lines.push(format!(
                "save: failed {:.1} s after the run ended",
                stopped.elapsed().as_secs_f64()
            ));
        })?;
        let saved = stopped.elapsed();
        self.lines.push(if saved_during_run {
            "save: done before the run ended".into()
        } else {
            format!("save: {:.1} s after the run ended", saved.as_secs_f64())
        });
        let powered = self.io.take().map(stop_powered).unwrap_or_default();
        let trace = self.trace();
        let read = read_capture(&trace, &self.p.scratch, &mut *self.p.export)?;
        let b = &read.binned;
        self.lines
            .push(format!("read: counters read from the {}", read.how));
        self.lines.push(format!(
            "rows: reused_index {}, duplicate {}, skipped {}, bad_ring {}, missed_refs {}",
            b.reused_index_rows, b.duplicate_rows, b.skipped_rows, b.bad_ring_rows, b.missed_refs
        ));
        let done = to_samples(
            &read,
            &self.p.slots,
            self.p.n_units,
            &powered,
            (on_ns, off_ns),
        )?;
        let after = (!saved_during_run).then_some(saved);
        self.notes.extend(done.notes.iter().cloned());
        self.notes
            .push(save_note(after.map(|d| d.as_secs_f64()), read.how));
        if b.reused_index_rows > 0 {
            self.notes.push(reused_note(b));
        }
        self.shape = Some(Shape { on_ns });
        self.rows = done.rows;
        if done.samples.is_empty() {
            bail!(crate::collect::NO_SAMPLES_IN_RUN);
        }
        out.extend(done.samples);
        self.snapshot()?;
        self.good = true;
        Ok(())
    }

    fn snapshot(&mut self) -> Result<()> {
        let said = std::fs::read(self.log())
            .with_context(|| format!("couldn't read {}", self.log().display()));
        let mut text = format!("command: {}\n--- record.log\n", self.command).into_bytes();
        match &said {
            Ok(bytes) => text.extend_from_slice(bytes),
            Err(e) => text.extend_from_slice(format!("(unreadable: {e:#})").as_bytes()),
        }
        text.extend_from_slice(format!("\n---\n{}\n", self.lines.join("\n")).as_bytes());
        self.log_bytes = text;
        said.map(|_| ())
    }

    fn store(&self) -> Result<()> {
        let path = self.p.scratch.join("xctrace.log");
        std::fs::write(&path, &self.log_bytes)
            .with_context(|| format!("couldn't write {}", path.display()))
    }

    fn fail(&mut self, e: anyhow::Error) -> anyhow::Error {
        self.lines.push(format!("error: {e:#}"));
        self.leave();
        let at = self.moved.as_ref().unwrap_or(&self.p.scratch);
        e.context(format!("retained xctrace records: {}", at.display()))
    }

    fn leave(&mut self) {
        if self.released || self.told {
            return;
        }
        if !self.attempted && !self.good {
            self.remove_scratch();
            return;
        }
        self.told = true;
        let _ = self.snapshot();
        if let Err(e) = self.store() {
            crate::collect::say(format!("diescope: {e:#}"));
        }
        if let Some(dir) = self.p.keep.clone() {
            match self.move_to(&dir, false) {
                Ok(()) => {
                    self.moved = Some(dir);
                    self.released = true;
                }
                Err(why) => crate::collect::say(format!("diescope: {why}")),
            }
        }
        let at = self.moved.as_ref().unwrap_or(&self.p.scratch);
        crate::collect::say(format!("{} {}", crate::collect::RECORDS_STAY, at.display()));
    }

    fn move_to(&mut self, dir: &Path, write: bool) -> Result<()> {
        let wrote = if write { self.store() } else { Ok(()) };
        wrote
            .and_then(|()| xctrace::keep_scratch(&self.p.scratch, dir))
            .map_err(|e| {
                let why = format!(
                    "xctrace capture retention failed: {}: {e:#}. The files are in {}",
                    dir.display(),
                    self.p.scratch.display()
                );
                self.lines.push(format!("error: {why}"));
                anyhow::anyhow!(why)
            })
    }

    fn cleanup_io(&mut self) {
        if let Some(io) = self.io.take() {
            stop_powered(io);
        }
    }

    fn remove_scratch(&self) {
        let _ = std::fs::remove_dir_all(&self.p.scratch);
    }

    fn end(&mut self) {
        if self.released {
            self.remove_scratch();
        } else {
            self.leave();
        }
    }
}

impl ChipSource for XctraceChip {
    fn label(&self) -> &'static str {
        units::CHIP_LABEL
    }

    fn chip(&self) -> &str {
        &self.p.chip
    }

    fn set(&mut self, on: bool, _disable: bool, out: &mut Vec<Sample>) -> Result<()> {
        if !on {
            return match self.child.take() {
                Some((child, on_ns)) => self
                    .finish_capture(child, on_ns, out)
                    .map_err(|e| self.fail(e)),
                None => Ok(()),
            };
        }
        match (self.child.is_some(), self.done) {
            (true, _) => Ok(()),
            (false, true) => bail!("the xctrace capture is over: it runs once a run"),
            (false, false) => self.start().map_err(|e| self.fail(e)),
        }
    }

    fn drain(&mut self, _out: &mut Vec<Sample>) -> Result<()> {
        Ok(())
    }

    fn take_notes(&mut self) -> Vec<String> {
        std::mem::take(&mut self.notes)
    }

    fn finish(&mut self) -> Option<Duration> {
        self.cpu
    }

    fn capture_facts(&self) -> Option<CaptureFacts> {
        self.shape
            .as_ref()
            .map(|s| facts(s.on_ns, self.pause, self.p.capture.as_secs()))
    }

    fn counter_rows(&self) -> Vec<CounterRow> {
        self.rows.clone()
    }

    fn keep_records(&mut self, stored: bool) -> Result<()> {
        if !self.good || self.released || self.told {
            return Ok(());
        }
        if let Some(dir) = self.p.keep.clone() {
            self.move_to(&dir, true)?;
            crate::collect::say(format!("  Xctrace capture: {}", dir.display()));
        } else if stored {
            self.remove_scratch();
        } else {
            self.leave();
            return Ok(());
        }
        self.released = true;
        Ok(())
    }

    fn slow_to_stop(&self) -> bool {
        true
    }

    fn experimental(&self) -> bool {
        true
    }

    fn abort(&mut self) {
        self.done = true;
        if let Some(mut child) = self.child.take().map(|c| c.0) {
            self.stopping("abort");
            let _ = child.kill();
            let status = child.wait();
            self.ended(format!("killed by abort; {status:?}"));
        }
        self.cleanup_io();
        self.end();
    }
}

impl Drop for XctraceChip {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take().map(|c| c.0) {
            self.stopping("dropped");
            let status = xctrace::interrupt(&mut child, Duration::from_secs(10));
            self.ended(format!("{status:?} after SIGINT when dropped"));
        }
        self.cleanup_io();
        self.end();
    }
}

#[cfg(target_os = "macos")]
fn kept(scratch: &Path, e: anyhow::Error) -> anyhow::Error {
    e.context(format!("retained xctrace records: {}", scratch.display()))
}

#[cfg(target_os = "macos")]
pub(super) fn open(
    chip: &str,
    family: Option<&str>,
    cores: Option<u32>,
    macos: &str,
    capture: crate::collect::Capture,
) -> Result<(crate::collect::Layout, Box<dyn ChipSource>)> {
    xctrace::sweep_stale();
    let x = xctrace::xcode()?;
    let (profile, _) = xctrace::profile(&x, chip, cores, macos, crate::collect::say)?;
    let (layout, slots) = units::layout_for(&profile.counters, family, Some(chip), cores)
        .with_context(|| {
            format!("the counter profile on {chip} has no F32 Utilization, so no DIE-Util")
        })?;
    let scratch = xctrace::scratch_dir()?;
    let template = scratch.join("counters.tracetemplate");
    xctrace::write_template(&x, profile.profile, &template).map_err(|e| kept(&scratch, e))?;
    let reader = match super::iokit::Reader::open() {
        Ok(r) => powered_reader(r),
        Err(e) => return Err(kept(&scratch, e)),
    };
    let trace = scratch.join("capture.trace");
    let tool_trace = trace.clone();
    let source = XctraceChip::new(Parts {
        chip: chip.to_string(),
        n_units: layout.chip_units.len(),
        slots,
        capture: capture.limit,
        keep: capture.keep,
        record: xctrace::record(&template, capture.limit, &trace),
        export: Box::new(move |schema, out| xctrace::export(&tool_trace, schema, out, |_| {})),
        scratch,
        reader,
        clock: Arc::new(crate::time::now_ns),
        limits: LIMITS,
    });
    Ok((layout, Box::new(source)))
}

#[cfg(test)]
mod tests;

/// The real source over a recorded run's bins, for the run's own tests.
#[cfg(test)]
pub(crate) fn replayed(
    layout: &crate::collect::Layout,
    found: (Vec<Sample>, Vec<CounterRow>),
    edit: fn(&mut Vec<CounterRow>),
    dir: &Path,
) -> Box<dyn ChipSource> {
    tests::replayed(layout, found, edit, dir)
}
