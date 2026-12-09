//! Chip counters in a child process. NVIDIA's PM sampling decoder can crash the
//! process that calls it, so one child, the hidden `diescope sampler`, owns the
//! counters and streams samples to its parent over a pipe. A crash then costs the
//! counters, not the run. The parent sees an ordinary `ChipSource`.

mod child;
mod proto;

#[cfg(target_os = "linux")]
pub(crate) use child::serve;
pub(crate) use child::{test_args, Args};

use super::{Cadence, ChipSource, Sample, SamplerDied};
use anyhow::{bail, Context as _, Result};
use proto::{Request, Response};
use std::io::{BufRead, BufReader, BufWriter, Read, Write};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::Duration;

/// How long a call may wait for the child before it counts as hung. A hung call holds
/// up its caller this long: `run` keeps GPU-Util going only after it returns.
const TIMEOUT: Duration = Duration::from_secs(10);
/// How long the child may take to say hello: it loads CUDA and CUPTI and opens the
/// counters first, which takes seconds on a cold driver.
const HELLO_TIMEOUT: Duration = Duration::from_secs(60);
/// How long a child may take to end on its own, quitting or after its pipe closed,
/// before it's killed.
const END_WAIT: Duration = Duration::from_secs(2);

/// A signal's name, for the notes.
fn signal_name(sig: i32) -> Option<&'static str> {
    Some(match sig {
        libc::SIGHUP => "SIGHUP",
        libc::SIGINT => "SIGINT",
        libc::SIGABRT => "SIGABRT",
        libc::SIGBUS => "SIGBUS",
        libc::SIGFPE => "SIGFPE",
        libc::SIGKILL => "SIGKILL",
        libc::SIGSEGV => "SIGSEGV",
        libc::SIGPIPE => "SIGPIPE",
        libc::SIGTERM => "SIGTERM",
        _ => return None,
    })
}

/// What a dead child's exit status tells a reader, and what it was doing, if a call was
/// in flight. Which code crashed it, the status can't tell.
fn death_note(status: Option<ExitStatus>, doing: Option<&str>) -> String {
    use std::os::unix::process::ExitStatusExt as _;
    let what = match status {
        None => "ended, and its exit status is unknown".to_string(),
        Some(s) => match (s.signal(), s.code()) {
            (Some(sig), _) => match signal_name(sig) {
                Some(name) => format!("was killed by signal {sig} ({name})"),
                None => format!("was killed by signal {sig}"),
            },
            (None, Some(code)) => format!("exited with status {code}"),
            (None, None) => "ended".into(),
        },
    };
    match doing {
        Some(d) => format!("chip counters stopped: the sampler {what} while {d}"),
        None => format!("chip counters stopped: the sampler {what}"),
    }
}

/// The text a reader sees for counter image fills.
pub(crate) fn timing_note(fills: u64, untimed: u64, room: Option<u32>) -> Option<String> {
    (fills > 0 || untimed > 0).then(|| {
        let room = room
            .map(|n| format!(" (room for {n} samples)"))
            .unwrap_or_default();
        format!("counter buffer filled{room}; {untimed} samples lost their timing")
    })
}

/// The child process as `ChildChip` needs it, so tests can stand in for one.
trait Proc: Send {
    fn kill(&mut self);
    /// Its status if it has ended. Never blocks: a process stuck in the kernel mustn't
    /// hold up its parent.
    fn try_wait(&mut self) -> Option<ExitStatus>;
    /// CPU time it used, user and system, once reaped.
    fn cpu(&self) -> Option<Duration> {
        None
    }
}

/// The real child, reaped with `wait4` for its CPU time, which `RUSAGE_CHILDREN` would
/// mix with the command `run` measures.
struct SamplerProc {
    child: Child,
    ended: Option<(ExitStatus, Duration)>,
}

impl SamplerProc {
    /// Reaps the child if it has ended (`block` false) or once it does (true, tests).
    fn reap(&mut self, block: bool) -> Option<ExitStatus> {
        use std::os::unix::process::ExitStatusExt as _;
        if let Some((s, _)) = self.ended {
            return Some(s);
        }
        let pid = i32::try_from(self.child.id()).ok()?;
        let mut status = 0i32;
        // SAFETY: an all-zero `rusage` is a valid value: it holds only integers.
        let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
        let options = if block { 0 } else { libc::WNOHANG };
        // SAFETY: `pid` is our child, not yet reaped (`ended` is None, and std never
        // waits on it here); `status` and `usage` are valid for writes of their types.
        let got = unsafe { libc::wait4(pid, &raw mut status, options, &raw mut usage) };
        if got != pid {
            return None;
        }
        let tv = |t: libc::timeval| {
            Duration::new(t.tv_sec.max(0) as u64, (t.tv_usec.max(0) as u32) * 1000)
        };
        let s = ExitStatus::from_raw(status);
        self.ended = Some((s, tv(usage.ru_utime) + tv(usage.ru_stime)));
        Some(s)
    }
}

impl Proc for SamplerProc {
    fn kill(&mut self) {
        // Once reaped, its pid may belong to another process.
        if self.ended.is_none() {
            let _ = self.child.kill();
        }
    }
    fn try_wait(&mut self) -> Option<ExitStatus> {
        self.reap(false)
    }
    fn cpu(&self) -> Option<Duration> {
        self.ended.map(|(_, cpu)| cpu)
    }
}

/// The parent's end: a `ChipSource` whose counters run in a `diescope sampler` child.
pub(crate) struct ChildChip {
    proc: Box<dyn Proc>,
    to: Box<dyn Write + Send>,
    from: Receiver<std::io::Result<Response>>,
    label: &'static str,
    chip: String,
    values: usize,
    timeout: Duration,
    /// Notes that hold for the child's life, from its hello.
    notes: Vec<String>,
    /// The child's source's `interval_varies`, from its hello.
    interval_varies: bool,
    /// Image fills and untimed samples since the last `take_notes`, and the image size.
    timing: (u64, u64),
    room: Option<u32>,
    /// Samples the child dropped for reasons it words itself, by why, with whether they
    /// mark the run (`Served::take_noted`), and samples it sent, since the last
    /// `take_notes`.
    noted: std::collections::BTreeMap<String, (u64, bool)>,
    received: u64,
    /// Why the child is gone, once it is. Every call after fails with it.
    dead: Option<String>,
}

impl ChildChip {
    /// Starts `exe sampler ARGS` in its own process group, so signals for the
    /// terminal's group (Ctrl-C, Ctrl-Z, a closed terminal) reach the parent, which
    /// decides when the counters stop, and not the child. `env` is added to its
    /// environment. Its hello must give one of `labels` and `values` values a sample.
    pub(crate) fn spawn(
        exe: &std::path::Path,
        args: &[String],
        env: &[(&str, &str)],
        labels: &[&'static str],
        values: usize,
    ) -> Result<Self> {
        use std::os::unix::process::CommandExt as _;
        let mut child = Command::new(exe)
            .arg("sampler")
            .args(args)
            .envs(env.iter().copied())
            .process_group(0)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            // With whatever CUDA or CUPTI print there.
            .stderr(Stdio::piped())
            .spawn()
            .context("could not start the chip counter sampler")?;
        if let Some(err) = child.stderr.take() {
            std::thread::spawn(move || forward_stderr(err));
        }
        let (Some(to), Some(from)) = (child.stdin.take(), child.stdout.take()) else {
            let _ = child.kill();
            let _ = child.wait();
            bail!("the chip counter sampler has no pipes");
        };
        let proc = Box::new(SamplerProc { child, ended: None });
        Self::connect(
            proc,
            Box::new(BufWriter::new(to)),
            from,
            labels,
            values,
            TIMEOUT,
        )
    }

    /// A `ChildChip` over a child's pipes: requests to `to`, frames from `from`. Reads
    /// the hello, waiting up to `HELLO_TIMEOUT`; calls after wait up to `timeout`.
    fn connect(
        proc: Box<dyn Proc>,
        to: Box<dyn Write + Send>,
        from: impl Read + Send + 'static,
        labels: &[&'static str],
        values: usize,
        timeout: Duration,
    ) -> Result<Self> {
        // A thread reads frames, so a call can wait with a timeout.
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut r = BufReader::new(from);
            loop {
                let frame = proto::read_response(&mut r);
                let end = !matches!(frame, Ok(Some(_)));
                let sent = match frame {
                    Ok(Some(f)) => tx.send(Ok(f)),
                    Ok(None) => break,
                    Err(e) => tx.send(Err(e)),
                };
                if end || sent.is_err() {
                    break;
                }
            }
        });
        let mut c = ChildChip {
            proc,
            to,
            from: rx,
            label: "",
            chip: String::new(),
            values,
            timeout,
            notes: Vec::new(),
            interval_varies: false,
            timing: (0, 0),
            room: None,
            noted: Default::default(),
            received: 0,
            dead: None,
        };
        let hello = c.next(HELLO_TIMEOUT, Some("opening the counters"));
        match hello? {
            Response::Hello {
                label,
                chip,
                values: n,
                room,
                notes,
                interval_varies,
            } => {
                if n as usize != values {
                    bail!("the sampler gives {n} values a sample, and the layout has {values}");
                }
                if chip.is_empty() {
                    bail!("the sampler didn't name the chip");
                }
                c.label = labels
                    .iter()
                    .copied()
                    .find(|l| *l == label)
                    .with_context(|| format!("the sampler's source is unknown: {label}"))?;
                c.chip = chip;
                c.room = (room > 0).then_some(room);
                c.notes = notes;
                c.interval_varies = interval_varies;
            }
            // The child couldn't open the counters, and says why.
            Response::Err(e) => bail!("{e}"),
            other => bail!("the sampler began with {other:?}, not hello"),
        }
        Ok(c)
    }

    /// The next frame, or the child's death as `SamplerDied`.
    fn next(&mut self, timeout: Duration, doing: Option<&str>) -> Result<Response> {
        match self.from.recv_timeout(timeout) {
            Ok(Ok(r)) => Ok(r),
            Ok(Err(e)) => Err(self.ended(End::Garbled(format!("an unreadable frame: {e}")))),
            Err(RecvTimeoutError::Disconnected) => Err(self.ended(End::Gone(doing))),
            Err(RecvTimeoutError::Timeout) => Err(self.ended(End::Hung(timeout))),
        }
    }

    /// Ends the child if it isn't already gone, reaps it within a bounded wait, and
    /// records why. A child whose pipe closed gets `END_WAIT` to exit on its own.
    fn ended(&mut self, how: End) -> anyhow::Error {
        let note = match how {
            End::Gone(doing) => {
                let status = self.wait_until(END_WAIT).or_else(|| self.kill());
                death_note(status, doing)
            }
            End::Hung(t) => {
                self.kill();
                format!(
                    "chip counters stopped: the sampler stopped responding for {} s and was ended",
                    t.as_secs()
                )
            }
            End::Garbled(why) => {
                self.kill();
                format!("chip counters stopped: the sampler sent {why}")
            }
        };
        self.dead = Some(note.clone());
        SamplerDied(note).into()
    }

    /// The child's status once it ends, within `limit`, or `None`.
    fn wait_until(&mut self, limit: Duration) -> Option<ExitStatus> {
        let start = std::time::Instant::now();
        loop {
            if let Some(s) = self.proc.try_wait() {
                return Some(s);
            }
            if start.elapsed() >= limit {
                return None;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Kills the child and reaps it, waiting at most `END_WAIT`. A process stuck in the
    /// kernel (a driver call, for one) doesn't die at once; it's left unreaped rather
    /// than holding up `run`.
    fn kill(&mut self) -> Option<ExitStatus> {
        self.proc.kill();
        self.wait_until(END_WAIT)
    }

    /// Sends `r` and appends samples until it ends, adding up the image's fills.
    fn call(&mut self, r: &Request, out: &mut Vec<Sample>) -> Result<()> {
        if let Some(why) = &self.dead {
            return Err(SamplerDied(why.clone()).into());
        }
        let doing = match r {
            Request::Drain => "draining the counters",
            Request::Set { on: true, .. } => "starting the counters",
            Request::Set { on: false, .. } => "stopping the counters",
            Request::Quit => "quitting",
        };
        // A broken pipe means the child is gone; reaping says how.
        if proto::write_request(&mut self.to, r).is_err() {
            return Err(self.ended(End::Gone(Some(doing))));
        }
        loop {
            match self.next(self.timeout, Some(doing))? {
                Response::Samples(s) => {
                    if let Some(bad) = s.iter().find(|s| s.2.len() != self.values) {
                        let why =
                            format!("a sample with {} values, not {}", bad.2.len(), self.values);
                        return Err(self.ended(End::Garbled(why)));
                    }
                    self.received += s.len() as u64;
                    out.extend(s.into_iter().map(|(start_ns, end_ns, values)| Sample {
                        start_ns,
                        end_ns,
                        values,
                    }))
                }
                Response::Timing {
                    fills,
                    untimed,
                    noted,
                } => {
                    self.timing.0 += fills;
                    self.timing.1 += untimed;
                    for (why, n, marks) in noted {
                        let e = self.noted.entry(why).or_default();
                        e.0 += n;
                        e.1 |= marks;
                    }
                }
                Response::Ok => return Ok(()),
                Response::Err(e) => bail!("{e}"),
                other => return Err(self.ended(End::Garbled(format!("an unexpected {other:?}")))),
            }
        }
    }
}

/// How a child ended, as the parent saw it.
enum End<'a> {
    /// Its pipe closed, during this, if anything.
    Gone(Option<&'a str>),
    /// It didn't answer within this.
    Hung(Duration),
    /// It sent something the protocol doesn't allow.
    Garbled(String),
}

impl ChipSource for ChildChip {
    fn label(&self) -> &'static str {
        self.label
    }

    fn chip(&self) -> &str {
        &self.chip
    }

    fn set(&mut self, on: bool, disable: bool, out: &mut Vec<Sample>) -> Result<()> {
        self.call(&Request::Set { on, disable }, out)
    }

    fn drain(&mut self, out: &mut Vec<Sample>) -> Result<()> {
        self.call(&Request::Drain, out)
    }

    fn interval_varies(&self) -> bool {
        self.interval_varies
    }

    /// Asks the child to quit, reaps it within `END_WAIT` (or kills it), and gives the
    /// CPU time it used, from `wait4`.
    fn finish(&mut self) -> Option<Duration> {
        if self.dead.is_none() {
            let quit = proto::write_request(&mut self.to, &Request::Quit).is_ok();
            if !quit || self.wait_until(END_WAIT).is_none() {
                self.kill();
            }
            self.dead = Some("chip counters stopped: the sampler was asked to quit".into());
        }
        self.proc.cpu()
    }

    /// Kept in this process as the child reports them, so they outlive it.
    fn take_notes(&mut self) -> Vec<String> {
        let (fills, untimed) = std::mem::take(&mut self.timing);
        let noted: Vec<(String, u64, bool)> = (std::mem::take(&mut self.noted).into_iter())
            .map(|(why, (n, marks))| (why, n, marks))
            .collect();
        let received = std::mem::take(&mut self.received);
        timing_note(fills, untimed, self.room)
            .into_iter()
            .chain(noted_notes(&noted, received))
            .chain(self.notes.iter().cloned())
            .collect()
    }
}

impl Drop for ChildChip {
    fn drop(&mut self) {
        // Already ended and reaped, by `finish` or a death.
        if self.proc.try_wait().is_some() {
            return;
        }
        if self.dead.is_none()
            && proto::write_request(&mut self.to, &Request::Quit).is_ok()
            && self.wait_until(END_WAIT).is_some()
        {
            return;
        }
        self.kill();
    }
}

/// What the child serves beyond `ChipSource`: what its hello and its timing frames say.
pub(crate) trait Served: ChipSource {
    /// Values in each sample.
    fn values(&self) -> usize;
    /// Samples the counter image holds, if the source has one.
    fn room(&self) -> Option<u32>;
    /// Notes that hold for the whole session.
    fn static_notes(&self) -> Vec<String>;
    /// Image fills and untimed samples since the last call; the counts restart.
    fn take_timing(&mut self) -> (u64, u64);
    /// Samples dropped since the last call for reasons the source words itself, as
    /// (why, count, marks): `why` follows "N chip samples were" in the note, and `marks`
    /// says the drops mean the counters misbehaved, so over `MARK_SHARE` of the samples
    /// marks the run (`noted_notes`). The counts restart.
    fn take_noted(&mut self) -> Vec<(String, u64, bool)> {
        Vec::new()
    }
}

/// Passes the child's stderr on to ours, line by line: libraries print too. Ends when
/// the child closes its stderr.
fn forward_stderr(err: impl std::io::Read) {
    let mut lines = BufReader::new(err);
    let mut line = Vec::new();
    loop {
        line.clear();
        match lines.read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => return,
            Ok(_) => {
                let text = String::from_utf8_lossy(&line);
                super::say(text.trim_end_matches(['\n', '\r']).to_string());
            }
        }
    }
}

/// Drops that mark a run when they are more than this share of its samples.
const MARK_SHARE: f64 = 0.01;

/// The notes for samples a source dropped for reasons it words itself, as
/// `Served::take_noted` gives them, against `kept` samples it sent: one note per why,
/// and for drops that mark the run and are more than `MARK_SHARE` of the samples, a note
/// saying the counters misbehaved. The share is of the samples the marking drops were
/// chosen from: those kept and those the marking drops discarded. Drops that don't mark
/// (a drain boundary's) left before the choice, so they'd only dilute it.
pub(crate) fn noted_notes(noted: &[(String, u64, bool)], kept: u64) -> Vec<String> {
    let marking: u64 = noted.iter().filter(|d| d.2).map(|d| d.1).sum();
    let total = kept + marking;
    let mut notes = Vec::new();
    for (why, n, marks) in noted.iter().filter(|d| d.1 > 0) {
        let (samples, were) = if *n == 1 {
            ("sample", "was")
        } else {
            ("samples", "were")
        };
        notes.push(format!("{n} chip {samples} {were} {why}"));
        let share = *n as f64 / total as f64;
        if *marks && share > MARK_SHARE {
            notes.push(format!(
                "{} {:.1}% of samples were {why}",
                super::MARK_ON_RUN,
                share * 100.0
            ));
        }
    }
    notes
}

#[cfg(test)]
mod tests;
