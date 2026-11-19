//! A reader that closes stdout early (`diescope ... | head`) must not crash the command.
//! Rust ignores SIGPIPE, so a plain `println!` would panic and exit 101. Each test gives the
//! binary a pipe whose read end is already closed, so the first write fails every time.
use std::process::{Command, Output, Stdio};

fn with_closed_stdout(args: &[&str]) -> Output {
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    Command::new(env!("CARGO_BIN_EXE_diescope"))
        .args(args)
        .env("DIESCOPE_TEST", "fake-device")
        .stdin(Stdio::null())
        .stdout(writer)
        .stderr(Stdio::piped())
        .output()
        .unwrap()
}

fn assert_quiet(out: &Output) {
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(!said.contains("panicked"), "panicked: {said}");
    assert!(!said.contains("Broken pipe"), "error text: {said}");
    assert_eq!(out.status.code(), Some(0), "stderr: {said}");
}

#[test]
fn help_and_version_exit_quietly() {
    for args in [
        &["--help"][..],
        &["--version"],
        &["run", "--help"],
        &["view", "--help"],
        &["setup", "--help"],
    ] {
        assert_quiet(&with_closed_stdout(args));
    }
}

/// `2>&1 | head`: both streams closed. `run` prints its summary on stderr, so a closed
/// stderr is the case that matters here.
#[test]
fn run_with_stdout_and_stderr_closed_still_writes_its_report() {
    let dir =
        std::env::temp_dir().join(format!("diescope-closed-pipe-both-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let report = dir.join("report");
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let status = Command::new(env!("CARGO_BIN_EXE_diescope"))
        .args(["run", "--report"])
        .arg(&report)
        .args(["--", "true"])
        .env("DIESCOPE_TEST", "fake-device")
        .stdin(Stdio::null())
        .stdout(writer.try_clone().unwrap())
        .stderr(writer)
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(0));
    assert!(report.join("report.json").exists(), "no report written");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn run_still_writes_its_report() {
    let dir = std::env::temp_dir().join(format!("diescope-closed-pipe-run-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let report = dir.join("report");
    let out = with_closed_stdout(&["run", "--report", report.to_str().unwrap(), "--", "true"]);
    assert_quiet(&out);
    assert!(
        report.join("report.json").exists(),
        "no report in {}: {:?}",
        report.display(),
        std::fs::read_dir(&report).map(Iterator::count)
    );
    let _ = std::fs::remove_dir_all(&dir);
}
