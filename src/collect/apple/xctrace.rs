//! Runs xctrace for the Apple chip source: the template, the counter profile probe
//! and its cache, and the record and export commands. Only full Xcode has xctrace: the
//! Command Line Tools don't. Every command runs under a timeout and is stopped with
//! SIGINT, then SIGKILL, so a hung tool can't hang a run.

use super::xctrace_parse::{self, Counter};
use super::{plist, xctrace_template as tpl};
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

/// Xcode's stock Metal System Trace template, under the developer directory's parent.
const STOCK: &str = "Applications/Instruments.app/Contents/Packages/GPU.instrdst/Contents/\
                     Templates/Metal System Trace.tracetemplate";

/// How long a probe's 1 s recording may take, saving included.
const PROBE_TIMEOUT: Duration = Duration::from_secs(120);
/// How long a small tool call (xcode-select, xcrun's version, plutil) may take.
const TOOL_TIMEOUT: Duration = Duration::from_secs(60);
/// How long an export may take: minutes per recorded second at full load, for at most
/// a 10 s capture.
const EXPORT_TIMEOUT: Duration = Duration::from_secs(30 * 60);
/// How long a stopped tool gets to end after SIGINT before SIGKILL.
const GRACE: Duration = Duration::from_secs(10);
/// How long a probe waits for another process's probe of the same cache to finish.
const LOCK_WAIT: Duration = Duration::from_secs(15 * 60);

/// The Xcode in use.
pub(crate) struct Xcode {
    /// `xcode-select -p`, for example /Applications/Xcode.app/Contents/Developer.
    pub(crate) developer: PathBuf,
    /// `xctrace version`'s line, for example "xctrace version 27.0 (27A266a)".
    pub(crate) xctrace: String,
}

/// The selected Xcode, when it has xctrace.
pub(crate) fn xcode() -> Result<Xcode> {
    xcode_from(select, version)
}

/// `xcode-select -p`'s answer.
pub(crate) fn select() -> Result<String> {
    output(Command::new("xcode-select").arg("-p"))
}

/// `xctrace version`'s answer.
pub(crate) fn version() -> Result<String> {
    output(Command::new("xcrun").args(["xctrace", "version"]))
}

/// `xcode` over the two answers: `xcode-select -p`'s and `xctrace version`'s. The error
/// for a missing xctrace is one message, without the failed command's own.
pub(crate) fn xcode_from(
    select: impl FnOnce() -> Result<String>,
    version: impl FnOnce() -> Result<String>,
) -> Result<Xcode> {
    let developer = select().context("couldn't run xcode-select")?;
    let Ok(version) = version() else {
        bail!(
            "xctrace isn't available (xcode-select -p gives {developer}): chip counters on \
             Apple need full Xcode"
        );
    };
    Ok(Xcode {
        developer: PathBuf::from(developer.trim()),
        xctrace: version.trim().to_string(),
    })
}

/// Waits for `child` up to `timeout`. Past it, sends SIGINT (xctrace saves its trace on
/// one), then SIGKILL after `GRACE`, and fails.
pub(crate) fn wait(child: &mut Child, timeout: Duration, what: &str) -> Result<ExitStatus> {
    let started = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        if started.elapsed() > timeout {
            interrupt(child, GRACE);
            bail!("{what} took over {} s and was stopped", timeout.as_secs());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Sends SIGINT and waits up to `grace` for `child` to end, then SIGKILLs it. std has no
/// SIGINT, so it's sent with kill(1).
pub(crate) fn interrupt(child: &mut Child, grace: Duration) -> Option<ExitStatus> {
    let _ = Command::new("kill")
        .args(["-INT", &child.id().to_string()])
        .stderr(Stdio::null())
        .status();
    let started = Instant::now();
    while started.elapsed() < grace {
        if let Ok(Some(status)) = child.try_wait() {
            return Some(status);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = child.kill();
    child.wait().ok()
}

/// A command's stdout, trimmed; an error when it fails or takes over `TOOL_TIMEOUT`.
/// Only for commands with little output: the pipe is read after the command ends.
pub(crate) fn output(cmd: &mut Command) -> Result<String> {
    let mut child = cmd.stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
    let status = wait(&mut child, TOOL_TIMEOUT, &format!("{cmd:?}"))?;
    let mut out = String::new();
    if let Some(mut s) = child.stdout.take() {
        std::io::Read::read_to_string(&mut s, &mut out)?;
    }
    if !status.success() {
        bail!("{cmd:?} exited with {status}");
    }
    Ok(out.trim().to_string())
}

/// A command's exit status, under `TOOL_TIMEOUT`, with its output dropped.
pub(crate) fn status(cmd: &mut Command) -> Result<ExitStatus> {
    let mut child = cmd.stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
    wait(&mut child, TOOL_TIMEOUT, &format!("{cmd:?}"))
}

fn run(cmd: &mut Command) -> Result<()> {
    let status = status(cmd)?;
    if !status.success() {
        bail!("{cmd:?} exited with {status}");
    }
    Ok(())
}

/// Removes a scratch file however the function holding it ends.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Where Xcode keeps the stock Metal System Trace template.
pub(crate) fn stock_template(xcode: &Xcode) -> PathBuf {
    xcode.developer.join("..").join(STOCK)
}

/// Converts a property list to `format` ("xml1" or "binary1") with plutil.
fn plutil(format: &str, out: &Path, input: &Path) -> Result<()> {
    run(Command::new("plutil")
        .args(["-convert", format, "-o"])
        .arg(out)
        .arg(input))
}

/// Writes the stock template with counter profile `profile` and the shader profiler off
/// to `out`, through plutil (XML to edit, binary as Instruments saves).
pub(crate) fn write_template(xcode: &Xcode, profile: i64, out: &Path) -> Result<()> {
    write_template_with(xcode, profile, out, plutil)
}

/// `write_template` over `convert(format, out, input)`, which plutil does.
fn write_template_with(
    xcode: &Xcode,
    profile: i64,
    out: &Path,
    convert: impl Fn(&str, &Path, &Path) -> Result<()>,
) -> Result<()> {
    let stock = stock_template(xcode);
    if !stock.is_file() {
        bail!(
            "Xcode has no Metal System Trace template at {}",
            stock.display()
        );
    }
    // Beside `out`, never `out` itself whatever its extension.
    let name = out.file_name().context("a template path without a name")?;
    let edit = out.with_file_name(format!("{}.edit.xml", name.to_string_lossy()));
    if edit.symlink_metadata().is_ok() {
        bail!("{} is in the way", edit.display());
    }
    let xml = Scratch(edit);
    convert("xml1", &xml.0, &stock).context("plutil couldn't read the stock template")?;
    let text = std::fs::read_to_string(&xml.0)?;
    let mut root = plist::parse(&text).context("the stock template isn't a plist this reads")?;
    tpl::set_profile(&mut root, profile)?;
    std::fs::write(&xml.0, plist::write(&root))?;
    convert("binary1", out, &xml.0).context("plutil couldn't write the template")
}

/// The command that records GPU counters from every process for `limit` with `template`.
/// xctrace refuses an output path that exists.
pub(crate) fn record(template: &Path, limit: Duration, trace: &Path) -> Command {
    let mut cmd = Command::new("xcrun");
    cmd.args(["xctrace", "record", "--template"])
        .arg(template)
        .args([
            "--instrument",
            "Metal GPU Counters",
            "--all-processes",
            "--no-prompt",
        ])
        .arg("--time-limit")
        .arg(format!("{}ms", limit.as_millis().max(1)))
        .arg("--output")
        .arg(trace);
    cmd
}

/// The command that exports the run's table with `schema` (or the TOC, for `None`).
pub(crate) fn export_command(trace: &Path, schema: Option<&str>) -> Command {
    let mut cmd = Command::new("xcrun");
    cmd.args(["xctrace", "export", "--input"]).arg(trace);
    match schema {
        Some(s) => cmd.arg("--xpath").arg(format!(
            "/trace-toc/run[@number=\"1\"]/data/table[@schema=\"{s}\"]"
        )),
        None => cmd.arg("--toc"),
    };
    cmd
}

/// Exports the run's table with `schema` (or the TOC, for `None`) to `out`, within
/// `EXPORT_TIMEOUT`. `spawned` sees the command once it has started, not before.
pub(crate) fn export(
    trace: &Path,
    schema: Option<&str>,
    out: &Path,
    spawned: impl FnOnce(&Command),
) -> Result<()> {
    let what = format!("xctrace export of {}", schema.unwrap_or("the TOC"));
    export_to(
        export_command(trace, schema),
        &what,
        out,
        EXPORT_TIMEOUT,
        spawned,
    )
}

/// Runs `cmd` with its stdout in `out`, failing past `timeout` or on a bad exit.
fn export_to(
    mut cmd: Command,
    what: &str,
    out: &Path,
    timeout: Duration,
    spawned: impl FnOnce(&Command),
) -> Result<()> {
    let file = std::fs::File::create(out)?;
    let mut child = cmd.stdout(file).stderr(Stdio::null()).spawn()?;
    spawned(&cmd);
    let status = wait(&mut child, timeout, what)?;
    if !status.success() {
        bail!("{what} exited with {status}");
    }
    Ok(())
}

/// The cache folder: `$XDG_CACHE_HOME/diescope`, else ~/.cache/diescope, as bench uses.
pub(crate) fn cache_dir() -> Option<PathBuf> {
    cache_dir_in(std::env::var_os("XDG_CACHE_HOME"), std::env::var_os("HOME"))
}

fn cache_dir_in(xdg: Option<OsString>, home: Option<OsString>) -> Option<PathBuf> {
    xdg.map(PathBuf::from)
        .or_else(|| home.map(|h| PathBuf::from(h).join(".cache")))
        .map(|c| c.join("diescope"))
}

/// An advisory lock on a file, so two first runs don't probe at once. The system
/// releases it when the holder's process ends, however it ends, so a lock is never
/// taken from a live holder or left behind by a dead one. The file itself stays.
struct Lock {
    _file: std::fs::File,
}

/// Whether a flock failure means the filesystem has no locks, not that one is held.
fn lacks_locks(errno: i32) -> bool {
    [libc::ENOLCK, libc::ENOTSUP, libc::EOPNOTSUPP, libc::ENOSYS].contains(&errno)
}

impl Lock {
    /// Takes the lock on `path`, waiting up to `wait` for its holder. On a filesystem
    /// without locks it takes none (`None`): a second probe may then run at once, which
    /// costs time and nothing else, since the cache is written whole.
    fn take(path: &Path, wait: Duration) -> Result<Option<Lock>> {
        use std::os::fd::AsRawFd;
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)
            .context("couldn't take the profile cache's lock")?;
        let started = Instant::now();
        loop {
            // SAFETY: flock on a descriptor `file` owns; it touches no memory.
            if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
                return Ok(Some(Lock { _file: file }));
            }
            let e = std::io::Error::last_os_error();
            match e.raw_os_error() {
                Some(n) if lacks_locks(n) => return Ok(None),
                Some(libc::EWOULDBLOCK) => {}
                _ => return Err(e).context("couldn't take the profile cache's lock"),
            }
            if started.elapsed() > wait {
                bail!(
                    "another diescope has been probing for over {} s",
                    wait.as_secs()
                );
            }
            std::thread::sleep(Duration::from_millis(500));
        }
    }
}

/// How long a stopped load gets to end before it is given up on.
const LOAD_STOP_WAIT: Duration = Duration::from_secs(15);
/// How many threads one dispatch of the load covers.
const PROBE_THREADS: u32 = 1 << 20;

#[cfg(target_os = "macos")]
extern "C" {
    fn diescope_probe_load(stop: *const u8, max_seconds: f64, threads: u32) -> i32;
}

/// How the probe's own GPU load went beside one recording.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Load {
    Ok,
    NotStarted,
    /// The load did not end within its bound after being told to stop.
    Stuck,
    /// The helper's code (see `why`); any other is the thread ending without one.
    Failed(i32),
}

impl Load {
    /// The words the probe record and the refusal use.
    fn why(self) -> &'static str {
        match self {
            Load::Ok => "ok",
            Load::NotStarted => "not started",
            Load::Stuck => "the load did not stop in time",
            Load::Failed(1) => "no Metal device",
            Load::Failed(2) => "kernel compilation or lookup failed",
            Load::Failed(3) => "pipeline, buffer or command queue creation failed",
            Load::Failed(4) => "Metal raised an exception",
            Load::Failed(5) => "command buffer or encoder creation failed",
            Load::Failed(6) => "the GPU reported an error",
            Load::Failed(7) => "the GPU didn't finish a dispatch in time",
            Load::Failed(_) => "the load ended without a result",
        }
    }
}

/// A load on its own thread, running until `join_load` stops it.
struct Running {
    stop: Arc<AtomicBool>,
    done: mpsc::Receiver<i32>,
    /// How long `join_load` waits for the load to end once stopped.
    bound: Duration,
}

/// Starts `run` on a thread; `None` when the thread could not start. `run` gets the stop
/// flag and ends soon after it is set.
fn spawn_load(
    bound: Duration,
    run: impl FnOnce(&AtomicBool) -> i32 + Send + 'static,
) -> Option<Running> {
    let stop = Arc::new(AtomicBool::new(false));
    let (sent, done) = mpsc::channel();
    let flag = stop.clone();
    std::thread::Builder::new()
        .spawn(move || {
            let _ = sent.send(run(&flag));
        })
        .ok()?;
    Some(Running { stop, done, bound })
}

/// The platform's load: Metal on a Mac, none elsewhere.
fn system_load() -> Option<Running> {
    #[cfg(target_os = "macos")]
    {
        // SAFETY: the helper reads the flag's byte only while the call runs.
        spawn_load(LOAD_STOP_WAIT, |stop| unsafe {
            let flag = std::ptr::from_ref(stop).cast::<u8>();
            diescope_probe_load(flag, PROBE_TIMEOUT.as_secs_f64(), PROBE_THREADS)
        })
    }
    #[cfg(not(target_os = "macos"))]
    {
        None
    }
}

/// Runs `work` under the platform's load, which a trace needs to hold any counter.
#[cfg(all(test, target_os = "macos"))]
pub(super) fn under_load<T>(work: impl FnOnce() -> T) -> T {
    let started = system_load();
    let out = work();
    join_load(started);
    out
}

/// Stops a started load, waits up to its bound for it to end, and says how it went. A
/// load that doesn't end is left behind.
fn join_load(started: Option<Running>) -> Load {
    let Some(r) = started else {
        return Load::NotStarted;
    };
    r.stop.store(true, Ordering::SeqCst);
    match r.done.recv_timeout(r.bound) {
        Ok(0) => Load::Ok,
        Ok(code) => Load::Failed(code),
        Err(mpsc::RecvTimeoutError::Timeout) => Load::Stuck,
        Err(mpsc::RecvTimeoutError::Disconnected) => Load::Failed(-1),
    }
}

/// What recording one candidate profile gave.
#[derive(Debug, PartialEq)]
enum Candidate {
    Counters(Vec<Counter>),
    /// The export holds the counter table's columns and no rows.
    Empty,
    /// The chip lacks the profile, or its export was refused, with the reason.
    Refused(String),
}

/// What a probe found: the candidates that gave counters, and why each other did not.
struct Probed {
    found: Vec<(i64, Vec<Counter>)>,
    refused: Vec<(i64, String)>,
    empty: Vec<i64>,
    /// How the probe's own load went beside each candidate's recording.
    loads: Vec<(i64, Load)>,
}

impl Probed {
    /// How the load went beside profile `p`'s recording; `probe_with` records one for
    /// every candidate.
    fn load(&self, p: i64) -> Load {
        let entry = self.loads.iter().find(|(q, _)| *q == p);
        entry.expect("a load for every probed candidate").1
    }
}

/// Probes each of `candidates` through `one`, which gives what the recording found and
/// how the load went beside it. A failure of `one` fails the probe, so a broken
/// recording is never cached as a chip without counters; a refused candidate is kept
/// with its reason.
fn probe_with(
    candidates: &[i64],
    mut one: impl FnMut(i64) -> Result<(Candidate, Load)>,
) -> Result<Probed> {
    let mut probed = Probed {
        found: Vec::new(),
        refused: Vec::new(),
        empty: Vec::new(),
        loads: Vec::new(),
    };
    for &p in candidates {
        let (got, load) = one(p)?;
        probed.loads.push((p, load));
        match got {
            Candidate::Counters(cs) => probed.found.push((p, cs)),
            Candidate::Refused(why) => probed.refused.push((p, why)),
            Candidate::Empty => probed.empty.push(p),
        }
    }
    Ok(probed)
}

/// The counters in a `gpu-counter-info` export, or why the readers refused it.
fn read_info(mut export: impl std::io::BufRead) -> Candidate {
    let mut text = Vec::new();
    if let Err(e) = export.read_to_end(&mut text) {
        return Candidate::Refused(format!("its counter table was refused: {e}"));
    }
    match xctrace_parse::counters(text.as_slice()) {
        Ok(cs) => Candidate::Counters(cs),
        Err(e) if is_no_rows(&e) && has_columns_only(&text) => Candidate::Empty,
        Err(e) => Candidate::Refused(format!("its counter table was refused: {e:#}")),
    }
}

fn is_no_rows(e: &anyhow::Error) -> bool {
    e.to_string() == "the export holds no counters"
}

fn has_columns_only(text: &[u8]) -> bool {
    let has = |needle: &[u8]| text.windows(needle.len()).any(|w| w == needle);
    has(b"<schema name=\"gpu-counter-info\"")
        && has(b"</schema>")
        && !has(b"<row")
        && text.trim_ascii_end().ends_with(b"</trace-query-result>")
}

/// Whether a probe recording saved its trace. A profile the chip lacks is refused as "not
/// supported" (`false`); any other failure is an error.
fn saved(p: i64, ended_ok: bool, status: &str, said: &str) -> Result<bool> {
    if ended_ok {
        Ok(true)
    } else if said.contains("not supported") {
        Ok(false)
    } else {
        bail!(
            "xctrace's probe recording with profile {p} exited with {status}: {}",
            said.trim()
        )
    }
}

/// Records 1 s with profile `p`, beside the load `start` begins, and reads the counters
/// it gives.
fn candidate(
    xcode: &Xcode,
    dir: &Path,
    p: i64,
    start: impl FnOnce() -> Option<Running>,
) -> Result<(Candidate, Load)> {
    let template = dir.join(format!("p{p}.tracetemplate"));
    write_template(xcode, p, &template)?;
    let one_second = |trace: &Path| record(&template, Duration::from_secs(1), trace);
    let table = |trace: &Path, to: &Path| export(trace, Some("gpu-counter-info"), to, |_| {});
    candidate_with(dir, p, start, one_second, table)
}

/// `candidate` over `record_cmd(trace)`, the recording command, and `export_to(trace,
/// info)`, which writes the counter table. Everything that can fail before the load runs
/// is done first, and the load is joined whatever the recording does.
fn candidate_with(
    dir: &Path,
    p: i64,
    start: impl FnOnce() -> Option<Running>,
    record_cmd: impl FnOnce(&Path) -> Command,
    export_to: impl FnOnce(&Path, &Path) -> Result<()>,
) -> Result<(Candidate, Load)> {
    let trace = dir.join(format!("p{p}.trace"));
    let info = dir.join(format!("p{p}.xml"));
    let log = dir.join(format!("p{p}.log"));
    let log_file = std::fs::File::create(&log)?;
    let mut cmd = record_cmd(&trace);
    cmd.stdout(log_file.try_clone()?).stderr(log_file);
    let started = start();
    let waited = cmd
        .spawn()
        .context("couldn't start xctrace")
        .and_then(|mut child| wait(&mut child, PROBE_TIMEOUT, "xctrace's 1 s probe recording"));
    let load = join_load(started);
    let status = waited?;
    let said = std::fs::read_to_string(&log).unwrap_or_default();
    let ended_ok = status.success() && trace.exists();
    if !saved(p, ended_ok, &status.to_string(), &said)? {
        let why = "xctrace says it isn't supported".into();
        return Ok((Candidate::Refused(why), load));
    }
    export_to(&trace, &info)?;
    let table = std::fs::File::open(&info).with_context(|| {
        format!(
            "xctrace's export for profile {p} wrote no counter table at {}",
            info.display()
        )
    })?;
    let read = read_info(std::io::BufReader::new(table));
    let _ = std::fs::remove_dir_all(&trace);
    Ok((read, load))
}

/// The counter profile for this chip, core count, macOS and Xcode: from the cache, or
/// probed (said through `say` first) and cached.
pub(crate) fn profile(
    xcode: &Xcode,
    chip: &str,
    cores: Option<u32>,
    macos: &str,
    say: impl Fn(String),
) -> Result<(tpl::Cached, Value)> {
    let ran = std::cell::RefCell::new(None);
    let probe = |dir: &Path| {
        let probed = probe_with(&tpl::CANDIDATES, |p| candidate(xcode, dir, p, system_load))?;
        *ran.borrow_mut() = Some(probe_json(dir, &probed));
        Ok(probed)
    };
    let chosen = profile_in(
        cache_dir(),
        &xcode.xctrace,
        (chip, cores, macos),
        say,
        probe,
    )?;
    let mut note = ran
        .into_inner()
        .unwrap_or_else(|| json!({"from_cache": true}));
    note["chosen"] = json!(chosen.profile);
    Ok((chosen, note))
}

/// What a probe that ran found, for diagnostics.json: each candidate's outcome and the
/// warning and error lines xctrace logged for it.
fn probe_json(dir: &Path, probed: &Probed) -> Value {
    let load = |p: &i64| probed.load(*p).why();
    let found = probed.found.iter().map(|(p, cs)| {
        json!({"profile": p, "outcome": "counters", "counters": cs.len(), "gpu_load": load(p)})
    });
    let refused = probed.refused.iter().map(
        |(p, why)| json!({"profile": p, "outcome": "refused", "reason": why, "gpu_load": load(p)}),
    );
    let empty = probed
        .empty
        .iter()
        .map(|p| json!({"profile": p, "outcome": "empty", "gpu_load": load(p)}));
    let warnings: Vec<Value> = tpl::CANDIDATES
        .iter()
        .filter_map(|p| {
            let said = std::fs::read_to_string(dir.join(format!("p{p}.log"))).ok()?;
            let lines: Vec<&str> = said
                .lines()
                .filter(|l| l.contains("[Warning]") || l.contains("[Error]"))
                .collect();
            (!lines.is_empty()).then(|| json!({"profile": p, "lines": lines}))
        })
        .collect();
    json!({
        "from_cache": false, "folder": dir.display().to_string(),
        "candidates": found.chain(refused).chain(empty).collect::<Vec<_>>(), "warnings": warnings,
    })
}

/// Saves the probe's per-candidate record as `probe.json` in its kept folder.
fn write_probe_record(dir: &Path, probed: &Probed, say: &impl Fn(String)) {
    let path = dir.join("probe.json");
    let saved = serde_json::to_vec_pretty(&probe_json(dir, probed))
        .map_err(anyhow::Error::from)
        .and_then(|bytes| Ok(std::fs::write(&path, bytes)?));
    if let Err(e) = saved {
        say(format!(
            "diescope: couldn't write the probe's record to {}: {e:#}",
            path.display()
        ));
    }
}

/// `profile` with the cache folder and the probe given. One probe runs at a time: a run
/// that waited on the lock reads the cache again, as the one before it may have saved.
fn profile_in(
    dir: Option<PathBuf>,
    xctrace: &str,
    (chip, cores, macos): (&str, Option<u32>, &str),
    say: impl Fn(String),
    probe: impl FnOnce(&Path) -> Result<Probed>,
) -> Result<tpl::Cached> {
    let key = tpl::cache_key(chip, cores, macos, xctrace);
    let path = dir.as_ref().map(|d| d.join("xctrace-profiles.json"));
    let read = || {
        let text = path.as_ref().and_then(|p| std::fs::read_to_string(p).ok());
        tpl::read_cache(text.as_deref())
    };
    if let Some(c) = read().get(&key) {
        return Ok(c.clone());
    }
    let _lock = match &dir {
        Some(d) => {
            std::fs::create_dir_all(d)?;
            Lock::take(&d.join("xctrace-profiles.lock"), LOCK_WAIT)?
        }
        None => None,
    };
    let mut cache = read();
    if let Some(c) = cache.get(&key) {
        return Ok(c.clone());
    }
    say(format!(
        "diescope: counter profile probe: {chip}, {xctrace}"
    ));
    let kept = probe_dir(dir.as_deref(), chip)?;
    let probed =
        probe(&kept).with_context(|| format!("the probe's records are in {}", kept.display()))?;
    write_probe_record(&kept, &probed, &say);
    let Some((profile, cs)) = tpl::choose(&probed.found) else {
        bail!(
            "{}; retained probe records: {}",
            no_profile(chip, &probed),
            kept.display()
        );
    };
    let chosen = tpl::Cached {
        profile: *profile,
        counters: cs.iter().map(|c| c.name.clone()).collect(),
    };
    cache.insert(key, chosen.clone());
    if let Some(path) = path {
        if let Err(e) = crate::fsutil::write_atomic(&path, tpl::write_cache(&cache)?) {
            say(format!(
                "diescope: couldn't save the counter profile to {}: {e}",
                path.display()
            ));
        }
    }
    Ok(chosen)
}

/// The error for a chip none of whose candidates gives F32 Utilization, with what each
/// candidate gave.
fn no_profile(chip: &str, probed: &Probed) -> String {
    let found = probed
        .found
        .iter()
        .map(|(p, cs)| format!("; profile {p} gave {} counters without it", cs.len()));
    let refused = probed
        .refused
        .iter()
        .map(|(p, why)| format!("; profile {p}: {why}"));
    let head = format!(
        "no counter profile on {chip} gives F32 Utilization (tried {:?})",
        tpl::CANDIDATES
    );
    let empty = probed
        .empty
        .iter()
        .map(|p| format!("; profile {p}: its counter table held no rows"));
    let mut whys: Vec<&str> = probed
        .empty
        .iter()
        .filter_map(|p| match probed.load(*p) {
            l @ (Load::Failed(_) | Load::Stuck) => Some(l.why()),
            _ => None,
        })
        .collect();
    whys.dedup();
    let load = (!whys.is_empty()).then(|| {
        format!(
            "; the probe's own GPU load failed ({}), so the table may be empty for that reason",
            whys.join(", ")
        )
    });
    let idle = (!probed.empty.is_empty()).then(|| {
        "; the export held no counter rows over the 1 s recording; if the GPU was idle \
         then, start the GPU work first and run again"
            .to_string()
    });
    std::iter::once(head)
        .chain(found)
        .chain(refused)
        .chain(empty)
        .chain(load)
        .chain(idle)
        .collect()
}

/// The folder one probe keeps its logs and tables in: `xctrace-probe/<chip>/<unix s>`
/// under the cache folder, else a scratch folder. Nothing deletes it.
fn probe_dir(cache: Option<&Path>, chip: &str) -> Result<PathBuf> {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    match cache {
        Some(cache) => probe_dir_at(cache, chip, secs),
        None => scratch_dir(),
    }
}

/// Makes the probe folder for second `secs`, or the first of `secs-1`, `secs-2`, ...
/// that doesn't exist: a folder is made, never reused, so no earlier probe's records
/// are overwritten.
fn probe_dir_at(cache: &Path, chip: &str, secs: u64) -> Result<PathBuf> {
    let parent = cache.join("xctrace-probe").join(crate::collect::slug(chip));
    std::fs::create_dir_all(&parent)
        .with_context(|| format!("couldn't make the probe folder {}", parent.display()))?;
    for n in 0..1000 {
        let dir = parent.join(if n == 0 {
            secs.to_string()
        } else {
            format!("{secs}-{n}")
        });
        match std::fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => {
                return Err(e)
                    .with_context(|| format!("couldn't make the probe folder {}", dir.display()))
            }
        }
    }
    bail!(
        "every probe folder name under {} is taken",
        parent.display()
    )
}

/// Says which capture folders earlier runs left behind, and removes none that holds
/// records. A killed run can leave a trace of hundreds of MiB.
pub(crate) fn sweep_stale() {
    let left = sweep(&std::env::temp_dir(), std::process::id(), alive);
    if !left.is_empty() {
        let names: Vec<_> = left.iter().map(|p| p.display().to_string()).collect();
        crate::collect::say(format!(
            "diescope: retained xctrace records from earlier captures: {}",
            names.join(", ")
        ));
    }
}

/// The pid in a scratch folder's name, which is exactly "diescope-xctrace-PID-NANOS".
fn scratch_pid(name: &str) -> Option<u32> {
    let (pid, nanos) = name.strip_prefix("diescope-xctrace-")?.split_once('-')?;
    let digits = |t: &str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit());
    (digits(pid) && digits(nanos) && nanos.parse::<u128>().is_ok())
        .then(|| pid.parse().ok())
        .flatten()
}

/// The scratch folders under `root` whose process, other than `me`, is gone and that
/// hold records (carry `KEEP_MARK`); one without it is removed. Only a real folder with
/// the exact name `scratch_dir` makes: never a file or a link.
fn sweep(root: &Path, me: u32, alive: impl Fn(u32) -> bool) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut left = Vec::new();
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let ours = e.file_type().is_ok_and(|t| t.is_dir());
        if ours && scratch_pid(&name).is_some_and(|pid| pid != me && !alive(pid)) {
            if e.path().join(KEEP_MARK).exists() {
                left.push(e.path());
            } else {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
    }
    left.sort();
    left
}

/// Whether process `pid` exists: kill(pid, 0) succeeds, or fails only for permission.
fn alive(pid: u32) -> bool {
    extern "C" {
        fn kill(pid: i32, sig: std::ffi::c_int) -> std::ffi::c_int;
    }
    let Ok(pid) = i32::try_from(pid) else {
        return false;
    };
    // SAFETY: signal 0 only checks that the process exists; it sends nothing.
    if unsafe { kill(pid, 0) } == 0 {
        return true;
    }
    // EPERM: it exists under another user.
    std::io::Error::last_os_error().raw_os_error() == Some(1)
}

/// Whether process `pid` is still running: it exists and isn't a zombie, an exited child
/// nobody has reaped yet. For xctrace, still running means still recording or saving. When
/// ps can't say, it counts as running, the safe side for a caller that must not interrupt
/// a save.
#[cfg(test)]
pub(crate) fn running(pid: u32) -> bool {
    if !alive(pid) {
        return false;
    }
    match Command::new("ps")
        .args(["-o", "state=", "-p", &pid.to_string()])
        .stderr(Stdio::null())
        .output()
    {
        Ok(out) if out.status.success() => !String::from_utf8_lossy(&out.stdout)
            .trim_start()
            .starts_with('Z'),
        Ok(_) => false,
        Err(_) => true,
    }
}

/// Put in a scratch folder when it is made; only a good end removes the folder.
pub(crate) const KEEP_MARK: &str = ".diescope-keep";

/// A new scratch folder under the system's temporary folder, unique to this process and
/// moment, holding only `KEEP_MARK`, so nothing an interrupted run left is reused.
pub(crate) fn scratch_dir() -> Result<PathBuf> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let dir = std::env::temp_dir().join(format!("diescope-xctrace-{}-{nanos}", std::process::id()));
    std::fs::create_dir(&dir)
        .with_context(|| format!("couldn't make the scratch folder {}", dir.display()))?;
    std::fs::write(dir.join(KEEP_MARK), b"")
        .with_context(|| format!("couldn't mark the scratch folder {}", dir.display()))?;
    Ok(dir)
}

fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let target = to.join(e.file_name());
        if e.file_type()?.is_dir() {
            copy_tree(&e.path(), &target)?;
        } else {
            let mut src = std::fs::File::open(e.path())?;
            let mut dst = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&target)?;
            std::io::copy(&mut src, &mut dst)?;
            dst.set_permissions(src.metadata()?.permissions())?;
        }
    }
    Ok(())
}

/// The file beside a kept folder that says a capture is being moved into it.
fn claim_path(dir: &Path) -> PathBuf {
    let mut name = dir.as_os_str().to_owned();
    name.push(".keeping");
    PathBuf::from(name)
}

/// Moves the scratch folder to `dir`: a rename, or, only when `dir` is on another file
/// system, a copy that replaces nothing and then a removal. A claim file beside `dir`,
/// made exclusively, keeps two captures from keeping to the same folder at once. On
/// failure the scratch folder stays where it is.
pub(crate) fn keep_scratch(scratch: &Path, dir: &Path) -> Result<()> {
    crate::collect::check_keep_dir(dir)?;
    let claim = claim_path(dir);
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&claim)
        .with_context(|| {
            format!(
                "{}: another capture is being kept there ({} exists)",
                dir.display(),
                claim.display()
            )
        })?;
    let moved = move_scratch(scratch, dir);
    let _ = std::fs::remove_file(&claim);
    moved
}

fn move_scratch(scratch: &Path, dir: &Path) -> Result<()> {
    crate::collect::check_keep_dir(dir)?;
    match std::fs::rename(scratch, dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::CrossesDevices => {
            copy_tree(scratch, dir)
                .with_context(|| format!("couldn't copy the capture to {}", dir.display()))?;
            std::fs::remove_dir_all(scratch)?;
        }
        Err(e) => {
            return Err(e)
                .with_context(|| format!("couldn't move the capture to {}", dir.display()))
        }
    }
    let _ = std::fs::remove_file(dir.join(KEEP_MARK));
    Ok(())
}

#[cfg(test)]
mod tests;
