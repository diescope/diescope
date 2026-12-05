use super::units::{self, Powered, Slot};
use super::xctrace_parse::{self, Binned, Counter};
use super::{ioreport, xctrace, xctrace_store, Intervals};
use crate::collect::{CaptureFacts, ChipSource, CounterRow, Sample};
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::collections::HashMap;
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
    pub(super) how: String,
    pub(super) facts: serde_json::Value,
}

pub(super) type Export<'a> = &'a mut dyn FnMut(Option<&str>, &Path) -> Result<()>;

fn merge(into: &mut Value, from: &Value) {
    if let (Some(a), Some(b)) = (into.as_object_mut(), from.as_object()) {
        a.extend(b.iter().map(|(k, v)| (k.clone(), v.clone())));
    }
}

fn dir_bytes(path: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(path) else {
        return std::fs::metadata(path).map_or(0, |m| m.len());
    };
    entries.flatten().map(|e| dir_bytes(&e.path())).sum()
}

fn mib(bytes: u64) -> f64 {
    bytes as f64 / (1u64 << 20) as f64
}

fn read_store(trace: &Path) -> Result<(Vec<Counter>, Binned, u64, u64)> {
    let counters = xctrace_store::counters(trace)?;
    let start = xctrace_store::start_unix_ns(trace)?;
    let binned = xctrace_store::bins(trace, &counters, BIN.as_nanos() as u64)?;
    let store_bytes = xctrace_store::value_store_bytes(trace)?;
    Ok((counters, binned, start, store_bytes))
}

fn read_export(scratch: &Path, export: Export) -> Result<(Vec<Counter>, Binned, u64, u64)> {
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
    let values_bytes = std::fs::metadata(&values).map_or(0, |m| m.len());
    Ok((counters, binned, start, values_bytes))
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

pub(super) fn read_capture(
    trace: &Path,
    scratch: &Path,
    export: Export,
    cpu: &dyn Fn() -> Option<Duration>,
) -> Result<Read> {
    let trace_mib = mib(dir_bytes(trace));
    let reading = Instant::now();
    let facts;
    let (counters, binned, start_ns, how) = match read_store(trace) {
        Ok((counters, binned, start, store_bytes)) => {
            let how = format!(
                "Its counter store ({:.0} MiB in a {trace_mib:.0} MiB trace) was read in \
                 {:.1} s, after the run",
                mib(store_bytes),
                reading.elapsed().as_secs_f64()
            );
            facts = json!({
                "read": "store", "read_s": reading.elapsed().as_secs_f64(),
                "trace_bytes": dir_bytes(trace), "store_bytes": store_bytes,
            });
            (counters, binned, start, how)
        }
        Err(refused) => {
            crate::collect::say(format!(
                "diescope: couldn't read the trace's counter store ({refused:#}); exporting it \
                 instead, which takes minutes"
            ));
            let (exporting, cpu_before) = (Instant::now(), cpu());
            let (counters, binned, start, values_bytes) = read_export(scratch, export)
                .with_context(|| {
                    format!(
                        "the trace's counter store couldn't be read ({refused:#}), nor exported"
                    )
                })?;
            let used = cpu().zip(cpu_before).map_or(String::new(), |(a, b)| {
                format!(" and {:.0} s of CPU", a.saturating_sub(b).as_secs_f64())
            });
            let how = format!(
                "The trace's counter store couldn't be read ({refused:#}), so the export was \
                 used: it took {:.0} s{used}, after the run: a {trace_mib:.0} MiB trace and \
                 {:.0} MiB of counter values",
                exporting.elapsed().as_secs_f64(),
                mib(values_bytes)
            );
            facts = json!({
                "read": "export", "store_refusal": format!("{refused:#}"),
                "read_s": exporting.elapsed().as_secs_f64(),
                "export_cpu_s": cpu().zip(cpu_before).map(|(a, b)| a.saturating_sub(b).as_secs_f64()),
                "trace_bytes": dir_bytes(trace), "values_bytes": values_bytes,
            });
            (counters, binned, start, how)
        }
    };
    trusted(&binned)?;
    Ok(Read {
        counters,
        binned,
        start_ns,
        how,
        facts,
    })
}

fn reused_note(b: &Binned) -> String {
    format!(
        "{} rows arrived more than a second after their sample and were left out, in {} samples",
        b.reused_index_rows, b.reused_samples
    )
}

pub(super) fn save_note(after_run_s: Option<f64>, read: &str) -> String {
    let save = match after_run_s {
        Some(s) => format!("After the run, xctrace took {s:.1} s more to stop and save its trace"),
        None => "xctrace stopped at its limit and saved its trace before the run ended".into(),
    };
    format!("{save}. {read}")
}

pub(super) struct Converted {
    pub(super) samples: Vec<Sample>,
    pub(super) rows: Vec<CounterRow>,
    pub(super) typical: HashMap<u32, f64>,
    pub(super) bins_with_rows: usize,
    pub(super) window: (u64, u64),
    pub(super) notes: Vec<String>,
}

/// What the capture alone knows of its bins; which bins count is `run::capture`'s say.
pub(super) struct Shape {
    on_ns: u64,
    /// Rows without a value, repeated, and with a bad ring.
    odd: (u64, u64, u64),
    save: Duration,
}

fn bin_notes(odd: (u64, u64, u64)) -> Vec<String> {
    let mut notes = vec![
        "Experimental: xctrace chip counters. Apple's counter path is undocumented".to_string(),
    ];
    if odd.0 + odd.1 + odd.2 > 0 {
        notes.push(format!(
            "The capture had {} rows without a value, {} for a ring a sample already had and \
             {} with a bad ring, all left out",
            odd.0, odd.1, odd.2
        ));
    }
    notes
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
        typical: found.typical,
        bins_with_rows: found.bins_with_rows,
        window,
        notes: bin_notes((b.skipped_rows, b.duplicate_rows, b.bad_ring_rows)),
    })
}

/// The bins block of diagnostics.json: the run's record of its kept samples and every
/// reason it left bins out, as it spells them, and the bins no row or sample names.
pub(crate) fn bins_block(
    kept: &[Sample],
    left_out: &[(&'static str, u64)],
    rows: &[CounterRow],
) -> Value {
    let window = kept
        .iter()
        .map(|k| k.start_ns)
        .min()
        .zip(kept.iter().map(|k| k.end_ns).max());
    let by_reason: serde_json::Map<String, Value> = left_out
        .iter()
        .map(|(r, n)| (r.to_string(), json!(n)))
        .collect();
    let mut bins = json!({
        "bin_ms": BIN.as_millis() as u64,
        "kept": kept.len(),
        "left_out": by_reason,
        "left_out_total": left_out.iter().map(|(_, n)| n).sum::<u64>(),
        "never_sent": never_sent(rows, window),
    });
    if let Some((a, z)) = window {
        bins["window"] = json!([a, z]);
    }
    bins
}

/// Bins on the grid between the first and last kept bin that have no counter rows.
fn never_sent(rows: &[CounterRow], window: Option<(u64, u64)>) -> u64 {
    let Some((lo, hi)) = window else { return 0 };
    let bin = BIN.as_nanos() as u64;
    let starts: std::collections::BTreeSet<u64> = rows.iter().map(|r| r.start_ns).collect();
    let Some(&first) = starts.range(lo..).next() else {
        return 0;
    };
    (0..)
        .map(|k| first + k * bin)
        .take_while(|t| t + bin <= hi)
        .filter(|t| !starts.contains(t))
        .count() as u64
}

pub(super) fn facts(
    on_ns: u64,
    pause: Duration,
    limit_s: u64,
    trace_stop_save: Duration,
) -> CaptureFacts {
    CaptureFacts {
        capture_start_ns: on_ns,
        pause,
        limit_s,
        bin_ms: BIN.as_millis() as u64,
        trace_stop_save,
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
    /// What the run knew before recording: the profile, tool version, environment and
    /// the probe, if one ran.
    pub(super) context: Value,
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
    code: Option<i32>,
    signal: Option<i32>,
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
        code: libc::WIFEXITED(status).then(|| libc::WEXITSTATUS(status)),
        signal: libc::WIFSIGNALED(status).then(|| libc::WTERMSIG(status)),
        status: if libc::WIFEXITED(status) {
            format!("exit status {}", libc::WEXITSTATUS(status))
        } else {
            format!("signal {}", libc::WTERMSIG(status))
        },
        cpu: cpu_of(&r),
    })
}

pub(super) fn children_cpu() -> Option<Duration> {
    // SAFETY: an all-zero rusage is a valid value of the plain C struct.
    let mut r: libc::rusage = unsafe { std::mem::zeroed() };
    // SAFETY: `r` is valid for a write of a rusage.
    (unsafe { libc::getrusage(libc::RUSAGE_CHILDREN, &raw mut r) } == 0).then(|| cpu_of(&r))
}

pub(super) struct XctraceChip {
    p: Parts,
    child: Option<Child>,
    on_ns: Option<u64>,
    io: Option<IoThread>,
    reader: Option<Reader>,
    done: bool,
    notes: Vec<String>,
    cpu: Option<Duration>,
    pause: Duration,
    shape: Option<Shape>,
    bins: Value,
    began: Option<Instant>,
    stop_at: Option<Instant>,
    command: String,
    lines: Vec<String>,
    log_bytes: Vec<u8>,
    attempted: bool,
    rows: Vec<CounterRow>,
    exit: (Option<i32>, Option<i32>),
    diagnostics: Value,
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
            exit: (None, None),
            diagnostics: Value::Null,
            good: false,
            released: false,
            told: false,
            moved: None,
            p,
            child: None,
            on_ns: None,
            io: None,
            reader,
            done: false,
            notes: Vec::new(),
            cpu: None,
            pause: Duration::ZERO,
            shape: None,
            bins: Value::Null,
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
        self.child = Some(child);
        self.on_ns = Some((self.p.clock)());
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
        self.exit = (reaped.code, reaped.signal);
        if !reaped.success {
            self.cleanup_io();
            bail!("xctrace exited unsuccessfully, so its trace isn't read");
        }
        Ok(saved_during_run)
    }

    fn finish_capture(&mut self, out: &mut Vec<Sample>) -> Result<()> {
        let on_ns = self
            .on_ns
            .context("the capture has a child but no start time: a bug in the source")?;
        self.done = true;
        let off_ns = (self.p.clock)();
        self.stopping(&format!(
            "the run ended at {off_ns} ns; the capture started at {on_ns} ns"
        ));
        let stopped = Instant::now();
        let mut saved_during_run = false;
        if let Some(child) = self.child.take() {
            saved_during_run = self.stop_and_save(child).inspect_err(|_| {
                self.lines.push(format!(
                    "save: failed {:.1} s after the run ended",
                    stopped.elapsed().as_secs_f64()
                ));
            })?;
        }
        let saved = stopped.elapsed();
        self.lines.push(if saved_during_run {
            "save: done before the run ended".into()
        } else {
            format!("save: {:.1} s after the run ended", saved.as_secs_f64())
        });
        let powered = self.io.take().map(stop_powered).unwrap_or_default();
        let trace = self.trace();
        let read = read_capture(&trace, &self.p.scratch, &mut *self.p.export, &children_cpu)?;
        let b = &read.binned;
        self.lines.push(format!("read: {}", read.how));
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
            .push(save_note(after.map(|d| d.as_secs_f64()), &read.how));
        if b.reused_index_rows > 0 {
            self.notes.push(reused_note(b));
        }
        self.shape = Some(Shape {
            on_ns,
            odd: (b.skipped_rows, b.duplicate_rows, b.bad_ring_rows),
            save: after.unwrap_or_default(),
        });
        self.diagnostics = self.diagnostics_json(&read, &done, (on_ns, off_ns), after);
        self.rows = done.rows;
        if done.samples.is_empty() {
            bail!("the xctrace capture gave no samples within the run");
        }
        out.extend(done.samples);
        self.snapshot()?;
        self.good = true;
        Ok(())
    }

    fn diagnostics_json(
        &self,
        read: &Read,
        done: &Converted,
        (on_ns, off_ns): (u64, u64),
        after: Option<Duration>,
    ) -> Value {
        let b = &read.binned;
        let reader = read.facts["read"].as_str().expect("read_capture sets read");
        let counters: Vec<Value> = read
            .counters
            .iter()
            .map(|c| {
                json!({
                    "id": c.id, "name": c.name, "kind": format!("{:?}", c.kind),
                    "rings": c.rings, "weighted": c.weighted,
                    "typical_rows": done.typical.get(&c.id),
                })
            })
            .collect();
        let mut context = self.p.context.clone();
        let mut capture = json!({
            "record_command": self.command, "limit_s": self.p.capture.as_secs(),
            "start_pause_s": self.pause.as_secs_f64(),
            "on_unix_ns": on_ns, "off_unix_ns": off_ns,
            "trace_start_unix_ns": read.start_ns,
            "saved_during_run": after.is_none(),
            "exit_code": self.exit.0, "signal": self.exit.1,
            "stop_save_after_run_s": after.map(|a| a.as_secs_f64()),
            "xctrace_cpu_s": self.cpu.map(|c| c.as_secs_f64()),
            "limits": {
                "start_s": self.p.limits.start.as_secs(),
                "save_s": self.p.limits.save.as_secs(),
            },
        });
        merge(&mut capture, &read.facts);
        json!({
            "diagnostics_version": 1,
            "capture": capture,
            "counters": {
                "profile": context["profile"], "cache_key": context["cache_key"],
                "xctrace_version": context["xctrace_version"],
                "count": counters.len(), "list": counters,
            },
            "rows": {
                "value_rows": b.value_rows(), "accelerators": b.accelerators,
                "bins_with_rows": done.bins_with_rows,
                "skipped": b.skipped_rows, "duplicate": b.duplicate_rows,
                "bad_ring": b.bad_ring_rows,
                format!("reused_index_{reader}"): b.reused_index_rows,
                "reused_index_samples": b.reused_samples,
                "missed_refs": b.missed_refs,
            },
            "probe": context["probe"].take(),
            "environment": context["environment"].take(),
        })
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
        for (name, bytes) in self.diagnostics() {
            let path = self.p.scratch.join(name);
            std::fs::write(&path, bytes)
                .with_context(|| format!("couldn't write {}", path.display()))?;
        }
        Ok(())
    }

    fn fail(&mut self, e: anyhow::Error) -> anyhow::Error {
        self.lines.push(format!("error: {e:#}"));
        self.leave();
        let at = self.moved.as_ref().unwrap_or(&self.p.scratch);
        e.context(format!("xctrace's records are in {}", at.display()))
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
        match (on, self.child.is_some(), self.done) {
            (true, false, true) => bail!("the xctrace capture is over: it runs once a run"),
            (true, false, false) => self.start().map_err(|e| self.fail(e)),
            (false, true, _) => self.finish_capture(out).map_err(|e| self.fail(e)),
            _ => Ok(()),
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
            .map(|s| facts(s.on_ns, self.pause, self.p.capture.as_secs(), s.save))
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

    fn settled(&mut self, kept: &[Sample], left_out: &[(&'static str, u64)]) {
        self.bins = bins_block(kept, left_out, &self.rows);
    }

    fn diagnostics(&self) -> Vec<(&'static str, Vec<u8>)> {
        let mut files = vec![("xctrace.log", self.log_bytes.clone())];
        if !self.diagnostics.is_null() {
            let mut all = self.diagnostics.clone();
            if !self.bins.is_null() {
                all["bins"] = self.bins.clone();
            }
            let json = serde_json::to_string_pretty(&all).unwrap_or_default();
            files.push(("diagnostics.json", (json + "\n").into_bytes()));
        }
        files
    }

    fn experimental(&self) -> bool {
        true
    }

    fn abort(&mut self) {
        self.done = true;
        if let Some(mut child) = self.child.take() {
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
        if let Some(mut child) = self.child.take() {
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
    e.context(format!("xctrace's records are in {}", scratch.display()))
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
    let (profile, probe) = xctrace::profile(&x, chip, cores, macos, crate::collect::say)?;
    let context = json!({
        "profile": profile.profile,
        "cache_key": super::xctrace_template::cache_key(chip, cores, macos, &x.xctrace),
        "xctrace_version": x.xctrace,
        "probe": probe,
        "environment": {"macos": macos, "chip": chip, "cores": cores},
    });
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
        context,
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
