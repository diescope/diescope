//! `diescope sampler` as its parent sees it, over the pipe. Its fake source runs
//! without a GPU and can crash itself, as NVIDIA's decoder did.
#![cfg(target_os = "linux")]

#[allow(dead_code)]
#[path = "../src/collect/sampler/proto.rs"]
mod proto;

use proto::{Request, Response};
use std::io::{BufReader, Read};
use std::os::unix::process::ExitStatusExt as _;
use std::process::{Command, Stdio};

fn sampler(args: &[&str], test_env: &str) -> std::process::Child {
    Command::new(env!("CARGO_BIN_EXE_diescope"))
        .arg("sampler")
        .args(args)
        .env("DIESCOPE_TEST", test_env)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
}

fn hello(values: u32) -> Response {
    Response::Hello {
        label: "fake".into(),
        chip: "FAKE".into(),
        values,
        room: 64,
        notes: vec!["fake source".into()],
        interval_varies: false,
    }
}

#[test]
fn the_child_streams_samples_and_timing_and_a_sigfpe_ends_it_by_signal() {
    let mut child = sampler(
        &["--fake", "2", "--values", "3", "--fake-crash-after", "1"],
        "1",
    );
    let mut to = child.stdin.take().unwrap();
    let mut from = BufReader::new(child.stdout.take().unwrap());
    let next = |from: &mut BufReader<_>| proto::read_response(from).unwrap();
    assert_eq!(next(&mut from), Some(hello(3)));
    proto::write_request(&mut to, &Request::Drain).unwrap();
    let Some(Response::Samples(s)) = next(&mut from) else {
        panic!("no samples");
    };
    assert_eq!(s.len(), 2);
    assert_eq!(s[1].2, [100.0, 101.0, 102.0]);
    assert_eq!(
        next(&mut from),
        Some(Response::Timing {
            fills: 0,
            untimed: 1,
            noted: vec![]
        })
    );
    assert_eq!(next(&mut from), Some(Response::Ok));
    proto::write_request(&mut to, &Request::Drain).unwrap();
    assert_eq!(next(&mut from), None);
    assert_eq!(child.wait().unwrap().signal(), Some(8));
}

/// A source whose interval varies says so in the child's hello.
#[test]
fn the_hello_says_when_the_interval_varies() {
    let mut child = sampler(
        &["--fake", "1", "--values", "2", "--fake-interval-varies"],
        "1",
    );
    let mut to = child.stdin.take().unwrap();
    let mut from = BufReader::new(child.stdout.take().unwrap());
    let Some(Response::Hello {
        interval_varies, ..
    }) = proto::read_response(&mut from).unwrap()
    else {
        panic!("no hello");
    };
    assert!(interval_varies);
    proto::write_request(&mut to, &Request::Quit).unwrap();
    assert!(child.wait().unwrap().success());
}

/// A library printing to stdout reaches stderr, not the protocol's pipe.
#[test]
fn stdout_noise_goes_to_stderr() {
    let mut child = sampler(&["--fake", "1", "--values", "1", "--fake-noise"], "1");
    let mut to = child.stdin.take().unwrap();
    let mut from = BufReader::new(child.stdout.take().unwrap());
    assert_eq!(proto::read_response(&mut from).unwrap(), Some(hello(1)));
    proto::write_request(&mut to, &Request::Quit).unwrap();
    let mut err = String::new();
    child
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut err)
        .unwrap();
    assert!(child.wait().unwrap().success());
    assert!(err.contains("noise from the sampler's stdout"), "{err}");
}

#[test]
fn the_fake_source_needs_the_test_variable() {
    let mut child = sampler(&["--fake", "1", "--values", "1"], "");
    let mut from = BufReader::new(child.stdout.take().unwrap());
    // The child says why over the pipe, so the parent can tell its user.
    assert_eq!(
        proto::read_response(&mut from).unwrap(),
        Some(Response::Err(
            "the fake sampler is for tests; it needs DIESCOPE_TEST=1".into()
        ))
    );
    assert_eq!(child.wait().unwrap().code(), Some(1));
}

#[test]
fn quit_ends_the_child_cleanly() {
    let mut child = sampler(&["--fake", "1", "--values", "1"], "1");
    let mut to = child.stdin.take().unwrap();
    let mut from = BufReader::new(child.stdout.take().unwrap());
    assert!(matches!(
        proto::read_response(&mut from).unwrap(),
        Some(Response::Hello { .. })
    ));
    proto::write_request(&mut to, &Request::Quit).unwrap();
    assert!(child.wait().unwrap().success());
}
