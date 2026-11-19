//! `diescope run` stopped by a signal, end to end. Each test runs the real binary against
//! the fake device (`DIESCOPE_TEST=fake-device`), so they run anywhere and never touch a
//! GPU. With `DIESCOPE_GPU_TESTS=1` they run against GPU 0 instead, which needs the
//! driver, CUPTI and permission to read counters (`diescope setup` says what's missing);
//! on a machine with no GPU they say so and skip.
#![cfg(unix)]

use std::os::unix::process::{CommandExt as _, ExitStatusExt as _};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

extern "C" {
    fn kill(pid: i32, sig: i32) -> i32;
}

const SIGINT: i32 = 2;
/// What `kill` reports for a group with no members.
const ESRCH: i32 = 3;

/// Sends `sig` to the whole process group `pgid`, as a terminal's Ctrl-C does.
fn signal_group(pgid: u32, sig: i32) {
    // SAFETY: `kill` with a negative pid signals the group, which is the one this test
    // made for its child with `process_group(0)`; it reads no memory.
    let rc = unsafe { kill(-(pgid as i32), sig) };
    assert_eq!(rc, 0, "could not signal the process group");
}

/// Ends whatever is left in the process group `pgid`. An empty group (ESRCH) is fine: it
/// means `run` took the command with it. Any other failure fails the test, so a
/// leftover isn't silently kept.
fn kill_group_leftovers(pgid: u32) {
    // SAFETY: as in `signal_group`.
    let rc = unsafe { kill(-(pgid as i32), 9) };
    if rc != 0 {
        let e = std::io::Error::last_os_error();
        assert_eq!(
            e.raw_os_error(),
            Some(ESRCH),
            "could not end the leftovers: {e}"
        );
    }
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("diescope-run-stop-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Whether the tests run against a real GPU, not the fake device.
fn real_gpu() -> bool {
    std::env::var_os("DIESCOPE_GPU_TESTS").is_some_and(|v| !v.is_empty() && v != "0")
}

/// Real-GPU runs take turns: one client at a time can read a GPU's counters.
static REAL_GPU: Mutex<()> = Mutex::new(());

/// The turn on the real GPU, held until a test ends. `None` on the fake device, whose
/// runs overlap freely.
fn turn() -> Option<MutexGuard<'static, ()>> {
    real_gpu().then(|| REAL_GPU.lock().unwrap_or_else(PoisonError::into_inner))
}

/// Points a `run` at the fake device, or leaves it to find the real GPU.
fn pick_device(cmd: &mut Command) -> &mut Command {
    if real_gpu() {
        cmd.env_remove("DIESCOPE_TEST")
    } else {
        cmd.env("DIESCOPE_TEST", "fake-device")
    }
}

/// Whether this test can run: always on the fake device; on a real GPU, only when this
/// machine has one `run` can open.
fn has_gpu() -> bool {
    if !real_gpu() {
        return true;
    }
    let out = pick_device(&mut Command::new(env!("CARGO_BIN_EXE_diescope")))
        .args(["run", "--", "true"])
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stderr);
    if !out.status.success() && said.contains("no NVIDIA GPU found") {
        eprintln!("no GPU here; skipping");
        return false;
    }
    assert!(out.status.success(), "run failed: {said}");
    true
}

/// Where `run`'s stderr goes: a file beside the report, so a failing test can show it.
fn stderr_file(report: &Path) -> std::fs::File {
    std::fs::File::create(report.with_file_name("stderr")).unwrap()
}

fn stderr_text(report: &Path) -> String {
    std::fs::read_to_string(report.with_file_name("stderr")).unwrap_or_default()
}

/// Starts `diescope run --report report -- command...` in its own process
/// group, so a signal to the group reaches the command too, as Ctrl-C does.
fn start(report: &Path, command: &[&str]) -> Child {
    pick_device(&mut Command::new(env!("CARGO_BIN_EXE_diescope")))
        .args(["run", "--report"])
        .arg(report)
        .arg("--")
        .args(command)
        .stdout(Stdio::null())
        .stderr(stderr_file(report))
        .process_group(0)
        .spawn()
        .unwrap()
}

/// Starts `run` on `sh -c script sh READY`: the script makes the file `$1` once it is
/// running, as its last step before it `exec`s the long command. Returns the child and
/// the file, for `wait_ready`.
fn start_script(dir: &Path, report: &Path, script: &str) -> (Child, PathBuf) {
    let ready = dir.join("ready");
    let child = start(report, &["sh", "-c", script, "sh", ready.to_str().unwrap()]);
    (child, ready)
}

/// Waits for `child` for at most `limit`; kills its group and fails past it.
fn finish(mut child: Child, limit: Duration) -> (ExitStatus, Duration) {
    let started = Instant::now();
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            return (status, started.elapsed());
        }
        if started.elapsed() > limit {
            signal_group(child.id(), 9);
            let _ = child.wait();
            panic!("diescope run was still going after {limit:?}");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Waits until the command has made `ready`: it is then running under `run`, whose
/// signal handlers are in by then, so a signal reaches `run` and not a process still
/// starting up. A fixed sleep guesses at that and loses under load. Fails with a message,
/// and kills the group, if `run` ends first or nothing shows within a generous minute.
fn wait_ready(child: &mut Child, ready: &Path) {
    let started = Instant::now();
    while !ready.exists() {
        if let Some(status) = child.try_wait().unwrap() {
            panic!("diescope run ended ({status:?}) before the command was ready");
        }
        if started.elapsed() > Duration::from_secs(60) {
            signal_group(child.id(), 9);
            let _ = child.wait();
            panic!("the command was not ready after 60 s");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

const STOPPING: &str = "diescope: stopping;";

/// The line confirms that run saw the first signal, avoiding a timing guess.
fn wait_for_stopping_line(report: &Path) {
    let started = Instant::now();
    while !stderr_text(report).contains(STOPPING) {
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "run never said it was stopping; it said:\n{}",
            stderr_text(report)
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The report's `report.json`, parsed.
fn report_json(report: &Path) -> serde_json::Value {
    let text =
        std::fs::read_to_string(report.join("report.json")).expect("no report.json was written");
    serde_json::from_str(&text).expect("report.json is JSON")
}

/// The command's own SIGINT from the terminal ends `sleep`; `run` still writes the report
/// for the time up to then and exits 128 plus SIGINT.
#[test]
fn a_sigint_stop_still_writes_the_report() {
    let _turn = turn();
    if !has_gpu() {
        return;
    }
    let dir = scratch("sigint");
    let report = dir.join("report");
    let (mut child, ready) = start_script(&dir, &report, "touch \"$1\"; exec sleep 30");
    wait_ready(&mut child, &ready);
    // The report covers this wait, so it has a known floor.
    std::thread::sleep(Duration::from_secs(3));
    let sent = Instant::now();
    signal_group(child.id(), SIGINT);
    let (status, _) = finish(child, Duration::from_secs(20));
    assert_eq!(status.code(), Some(130), "exit status {status:?}");
    assert_eq!(status.signal(), None);
    // The stop ended the run at once, not after the command's 30 s.
    assert!(sent.elapsed() < Duration::from_secs(20));
    let j = report_json(&report);
    assert_eq!(
        j["killed_by_signal"], 2,
        "the command's end is in the report:\n{j}"
    );
    // The time it covers: at least the 3 s before the signal, and not the 30 s of `sleep`.
    // The ceiling leaves room for a loaded machine.
    let covered = j["elapsed_s"].as_f64().expect("elapsed_s in the report");
    assert!((2.5..25.0).contains(&covered), "covered {covered} s");
    let _ = std::fs::remove_dir_all(dir);
}

/// What the stop adds: the report says which signal stopped it.
#[test]
fn a_sigint_stop_is_marked_stopped_in_the_report() {
    let _turn = turn();
    if !has_gpu() {
        return;
    }
    let dir = scratch("marked");
    let report = dir.join("report");
    let (mut child, ready) = start_script(&dir, &report, "touch \"$1\"; exec sleep 30");
    wait_ready(&mut child, &ready);
    signal_group(child.id(), SIGINT);
    let (status, _) = finish(child, Duration::from_secs(20));
    assert_eq!(status.code(), Some(130));
    let j = report_json(&report);
    assert_eq!(j["stopped_by_signal"], 2, "report:\n{j}");
    let _ = std::fs::remove_dir_all(dir);
}

/// A run that wasn't stopped says so too, so a reader can tell the two apart.
#[test]
fn a_run_that_ends_by_itself_is_not_marked_stopped() {
    let _turn = turn();
    if !has_gpu() {
        return;
    }
    let dir = scratch("whole");
    let report = dir.join("report");
    let child = start(&report, &["sleep", "1"]);
    let (status, _) = finish(child, Duration::from_secs(20));
    assert_eq!(status.code(), Some(0));
    let j = report_json(&report);
    assert!(j["stopped_by_signal"].is_null(), "report:\n{j}");
    assert_eq!(j["exit_code"], 0);
    let _ = std::fs::remove_dir_all(dir);
}

/// A command that ignores SIGINT would keep `run` waiting for good. After the grace,
/// `run` sends SIGTERM, which lets it clean up, and still writes the report.
#[test]
fn a_stop_sends_sigterm_to_a_command_that_ignores_sigint_after_the_grace() {
    let _turn = turn();
    if !has_gpu() {
        return;
    }
    let dir = scratch("ignores");
    let report = dir.join("report");
    // `exec` keeps the ignored SIGINT: an ignored signal stays ignored across exec.
    let (mut child, ready) =
        start_script(&dir, &report, "trap '' INT; touch \"$1\"; exec sleep 30.31");
    wait_ready(&mut child, &ready);
    signal_group(child.id(), SIGINT);
    let sent = Instant::now();
    let (status, _) = finish(child, Duration::from_secs(25));
    let waited = sent.elapsed();
    assert_eq!(status.code(), Some(130), "exit status {status:?}");
    assert!(
        waited >= Duration::from_secs(5),
        "ended after {waited:?}, before the 5 s grace"
    );
    // SIGKILL would come at 10 s; the room over 5 s is for a loaded machine.
    assert!(waited < Duration::from_secs(9), "ended after {waited:?}");
    let j = report_json(&report);
    assert_eq!(j["stopped_by_signal"], 2, "report:\n{j}");
    assert_eq!(j["killed_by_signal"], 15, "report:\n{j}");
    let _ = std::fs::remove_dir_all(dir);
}

/// One that ignores SIGTERM too gets SIGKILL 5 s after it.
#[test]
fn a_stop_kills_a_command_that_ignores_sigterm_too_after_a_second_grace() {
    let _turn = turn();
    if !has_gpu() {
        return;
    }
    let dir = scratch("ignores-term");
    let report = dir.join("report");
    let (mut child, ready) = start_script(
        &dir,
        &report,
        "trap '' INT TERM; touch \"$1\"; exec sleep 30.33",
    );
    wait_ready(&mut child, &ready);
    signal_group(child.id(), SIGINT);
    let sent = Instant::now();
    let (status, _) = finish(child, Duration::from_secs(25));
    let waited = sent.elapsed();
    assert_eq!(status.code(), Some(130), "exit status {status:?}");
    assert!(
        waited >= Duration::from_secs(10),
        "killed after {waited:?}, before the second grace"
    );
    assert!(waited < Duration::from_secs(20), "killed after {waited:?}");
    let j = report_json(&report);
    assert_eq!(j["killed_by_signal"], 9, "report:\n{j}");
    let _ = std::fs::remove_dir_all(dir);
}

/// A second signal ends `run` at once with no report, however long the grace has left.
#[test]
fn a_second_stop_signal_exits_at_once_with_no_report() {
    let _turn = turn();
    if !has_gpu() {
        return;
    }
    let dir = scratch("second");
    let report = dir.join("report");
    let (mut child, ready) =
        start_script(&dir, &report, "trap '' INT; touch \"$1\"; exec sleep 30.32");
    wait_ready(&mut child, &ready);
    let pgid = child.id();
    signal_group(child.id(), SIGINT);
    wait_for_stopping_line(&report);
    signal_group(child.id(), SIGINT);
    // Timed from after the send returns, so a stall before it doesn't count.
    let second = Instant::now();
    let (status, _) = finish(child, Duration::from_secs(20));
    let took = second.elapsed();
    // `sleep` ignores SIGINT and is left running. End it before any assert, so a failure
    // doesn't leave it. By its group, not by name: a name match would also end the `sleep`
    // of another test run on this machine (a second `cargo test`, another builder's
    // gates), and `run` would then see its command end by itself and write a report.
    kill_group_leftovers(pgid);
    assert_eq!(
        status.code(),
        Some(130),
        "exit status {status:?}; run said:\n{}",
        stderr_text(&report)
    );
    // Waiting out the 5 s grace would take about 4.7 s from here; the bound sits under
    // that and leaves room for a loaded machine.
    assert!(
        took < Duration::from_secs(4),
        "took {took:?} after the second signal; run said:\n{}",
        stderr_text(&report)
    );
    assert!(
        !report.exists(),
        "a report was written; run said:\n{}",
        stderr_text(&report)
    );
    let _ = std::fs::remove_dir_all(dir);
}

/// Ignore SIGINT so run sees it before the command exits.
#[test]
fn the_first_stop_signal_is_announced_once() {
    let _turn = turn();
    if !has_gpu() {
        return;
    }
    let dir = scratch("announce");
    let report = dir.join("report");
    let (mut child, ready) =
        start_script(&dir, &report, "trap '' INT; touch \"$1\"; exec sleep 30.34");
    wait_ready(&mut child, &ready);
    signal_group(child.id(), SIGINT);
    wait_for_stopping_line(&report);
    // It ignores SIGINT, so it ends at the grace's SIGTERM; `run` stays quiet about the
    // signal after the first line, and the SIGTERM line is its own.
    let (status, _) = finish(child, Duration::from_secs(25));
    assert_eq!(status.code(), Some(130), "exit status {status:?}");
    let said = stderr_text(&report);
    assert_eq!(said.matches(STOPPING).count(), 1, "run said:\n{said}");
    assert!(said.contains("waiting up to 5 s"), "run said:\n{said}");

    let quiet = scratch("announce-none");
    let report = quiet.join("report");
    let (status, _) = finish(start(&report, &["sleep", "1"]), Duration::from_secs(20));
    assert_eq!(status.code(), Some(0));
    assert!(!stderr_text(&report).contains(STOPPING));
    let _ = std::fs::remove_dir_all(dir);
    let _ = std::fs::remove_dir_all(quiet);
}

/// SIGINT sent to `run` alone isn't passed on to the command (a terminal's Ctrl-C already
/// reaches it), so the line must not say it was: the command keeps running until the
/// grace's SIGTERM.
#[test]
fn a_sigint_to_run_alone_is_announced_without_claiming_it_was_passed_on() {
    let _turn = turn();
    if !has_gpu() {
        return;
    }
    let dir = scratch("alone");
    let report = dir.join("report");
    let (mut child, ready) = start_script(&dir, &report, "touch \"$1\"; exec sleep 30.35");
    wait_ready(&mut child, &ready);
    let sent = Instant::now();
    // SAFETY: `kill` with a positive pid signals that process only, `run`, which this test
    // spawned; it reads no memory.
    assert_eq!(unsafe { kill(child.id() as i32, SIGINT) }, 0);
    wait_for_stopping_line(&report);
    let (status, _) = finish(child, Duration::from_secs(25));
    let waited = sent.elapsed();
    // Not passed on, so `sleep` lived to the SIGTERM at 5 s.
    assert!(waited >= Duration::from_secs(5), "ended after {waited:?}");
    let said = stderr_text(&report);
    assert_eq!(
        status.code(),
        Some(130),
        "exit status {status:?}; run said:\n{said}"
    );
    assert_eq!(said.matches(STOPPING).count(), 1, "run said:\n{said}");
    assert!(
        !said.contains("passed the signal"),
        "the line claims a pass-on:\n{said}"
    );
    let _ = std::fs::remove_dir_all(dir);
}
