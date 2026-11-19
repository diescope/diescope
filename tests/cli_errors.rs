//! A mistyped option is named before anything opens a GPU, so the message is the same on a
//! machine with no driver.

use std::process::{Command, Output};

fn diescope(args: &[&str], test_env: Option<&str>) -> Output {
    let mut c = Command::new(env!("CARGO_BIN_EXE_diescope"));
    c.args(args).env_remove("DIESCOPE_TEST");
    if let Some(v) = test_env {
        c.env("DIESCOPE_TEST", v);
    }
    c.output().unwrap()
}

fn fail(args: &[&str]) -> (Option<i32>, String) {
    let o = diescope(args, None);
    (
        o.status.code(),
        String::from_utf8_lossy(&o.stderr).into_owned(),
    )
}

fn first_line(err: &str) -> &str {
    err.lines().next().unwrap_or("")
}

#[test]
fn unknown_run_option_is_named_with_or_without_a_device() {
    let bare = diescope(&["run", "--bad-flag"], None);
    let fake = diescope(&["run", "--bad-flag"], Some("fake-device"));
    let err = String::from_utf8_lossy(&bare.stderr);
    assert_eq!(bare.status.code(), Some(2), "{err}");
    assert_eq!(fake.status.code(), bare.status.code());
    assert!(
        err.contains("unexpected argument '--bad-flag' found"),
        "{err}"
    );
    assert_eq!(bare.stderr, fake.stderr);
}

#[test]
fn a_flag_followed_by_the_separator_or_nothing_is_named() {
    for (args, want) in [
        (
            &["run", "--report", "--", "true"][..],
            "a value is required for '--report <DIR>' but none was supplied",
        ),
        (
            &["run", "--device", "--", "true"],
            "a value is required for '--device <N>' but none was supplied",
        ),
        (
            &["run", "--report"],
            "a value is required for '--report <DIR>' but none was supplied",
        ),
    ] {
        let (code, err) = fail(args);
        assert_eq!(code, Some(2), "{args:?}: {err}");
        assert_eq!(first_line(&err), format!("diescope: {want}"), "{args:?}");
    }
}

#[test]
fn a_number_flag_names_itself() {
    for (args, want) in [
        (
            &["run", "--interval-ms", "abc", "--", "true"][..],
            "invalid value 'abc' for '--interval-ms <N>': invalid digit found in string",
        ),
        (
            &["run", "--device", "x", "--", "true"],
            "invalid value 'x' for '--device <N>': invalid digit found in string",
        ),
    ] {
        let (code, err) = fail(args);
        assert_eq!(code, Some(2), "{args:?}: {err}");
        assert_eq!(first_line(&err), format!("diescope: {want}"), "{args:?}");
    }
}

#[test]
fn a_zero_interval_is_refused_before_any_gpu_call() {
    // No DIESCOPE_TEST and no GPU: the refusal comes from the options' own check.
    let (code, err) = fail(&["run", "--interval-ms", "0", "--", "true"]);
    assert_eq!(code, Some(2), "{err}");
    assert_eq!(
        first_line(&err),
        "diescope: --interval-ms needs at least 1, got 0"
    );
}

/// A long interval is refused before any GPU call, with why.
#[test]
fn an_interval_past_10_ms_is_refused_before_any_gpu_call() {
    let (code, err) = fail(&["run", "--interval-ms", "100", "--", "true"]);
    assert_eq!(code, Some(2), "{err}");
    assert_eq!(
        first_line(&err),
        "diescope: --interval-ms can be at most 10, got 100. The counters are drained once a \
         second and each drain drops its first sample, so longer samples would leave more than \
         1% of the run unmeasured."
    );
}

#[test]
fn no_command_to_measure_is_refused() {
    let (code, err) = fail(&["run"]);
    assert_eq!(code, Some(2), "{err}");
    assert!(
        err.starts_with("diescope: no command given\n\nUsage: diescope run [options] -- <command>"),
        "{err}"
    );
}

/// `diescope help CMD` shows what `diescope CMD --help` does.
#[test]
fn help_names_a_command() {
    for cmd in ["run", "view", "setup"] {
        let help = diescope(&["help", cmd], None);
        let flag = diescope(&[cmd, "--help"], None);
        assert_eq!(help.status.code(), Some(0), "{cmd}");
        assert_eq!(help.stdout, flag.stdout, "{cmd}");
    }
}

#[test]
fn no_command_prints_usage_to_stderr_and_exits_2() {
    let o = diescope(&[], None);
    let err = String::from_utf8_lossy(&o.stderr);
    assert_eq!(o.status.code(), Some(2), "{err}");
    assert!(o.stdout.is_empty());
    assert!(
        err.starts_with("diescope: no command given\n\nUsage: diescope <command>"),
        "{err}"
    );
    // --help still succeeds on stdout.
    let o = diescope(&["--help"], None);
    assert_eq!(o.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&o.stdout).starts_with("Usage: diescope <command>"));
}

#[test]
fn setup_refuses_arguments() {
    let (code, err) = fail(&["setup", "--deep"]);
    assert_eq!(code, Some(2), "{err}");
    assert!(err.contains("unexpected argument '--deep' found"), "{err}");
}
