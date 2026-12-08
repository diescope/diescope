//! `diescope view` end to end: report folders written by `diescope run --report` on the fake
//! device (`DIESCOPE_TEST=fake-device`), then what the real binary makes of them.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("diescope-view-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// `diescope ARGS` in `dir` with `env` set, and otherwise no display, as scenarios run. The
/// cache folder is `dir/cache`, so no page lands in the person's own.
fn diescope(dir: &Path, args: &[&str], env: &[(&str, &str)]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_diescope"))
        .args(args)
        .current_dir(dir)
        .env("DIESCOPE_TEST", "fake-device")
        .env("XDG_CACHE_HOME", dir.join("cache"))
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("SSH_CONNECTION")
        .envs(env.iter().copied())
        .output()
        .unwrap()
}

fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

/// The report folder `name` in `dir`, as `run --report` writes it.
fn report(dir: &Path, name: &str) {
    let o = diescope(dir, &["run", "--report", name, "--", "true"], &[]);
    assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
}

/// Each run's label on the page at `path`, in order.
fn labels(path: &Path) -> Vec<String> {
    let page = std::fs::read_to_string(path).unwrap();
    (page.split("<h2>").skip(1))
        .map(|s| s[..s.find("</h2>").unwrap()].to_string())
        .collect()
}

#[test]
fn every_run_named_is_on_one_page() {
    let dir = scratch("one-page");
    report(&dir, "a");
    report(&dir, "b");
    let o = diescope(&dir, &["view", "b", "a", "--out", "page.html"], &[]);
    assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
    assert_eq!(labels(&dir.join("page.html")), ["b", "a"]);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn view_skips_a_report_folder_it_cant_read_while_walking() {
    let dir = scratch("skips");
    report(&dir, "fleet/node1/run");
    report(&dir, "fleet/node2/run");
    let samples = dir.join("fleet/node2/run/samples.csv");
    std::fs::rename(&samples, dir.join("samples.csv")).unwrap();
    std::os::unix::fs::symlink(dir.join("samples.csv"), &samples).unwrap();
    let o = diescope(&dir, &["view", "fleet", "--out", "page.html"], &[]);
    assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
    assert_eq!(labels(&dir.join("page.html")), ["fleet/node1/run"]);
    assert_eq!(
        stderr(&o),
        "diescope: skipped fleet/node2/run: fleet/node2/run/samples.csv isn't a regular file. \
         Pass a folder that `diescope run --report` wrote.\n"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Every file in `dir` with its bytes, by path.
fn contents(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut files: Vec<(PathBuf, Vec<u8>)> = (std::fs::read_dir(dir).unwrap())
        .map(|e| e.unwrap().path())
        .map(|p| (p.clone(), std::fs::read(&p).unwrap()))
        .collect();
    files.sort();
    files
}

#[test]
fn view_never_writes_into_the_folders_it_reads() {
    let dir = scratch("read-only");
    report(&dir, "out");
    let before = contents(&dir.join("out"));
    let o = diescope(&dir, &["view", "out"], &[]);
    assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
    assert_eq!(contents(&dir.join("out")), before);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_page_goes_to_the_cache_folder_by_default() {
    let dir = scratch("default-page");
    report(&dir, "out");
    let o = diescope(&dir, &["view", "out"], &[]);
    assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
    let page = dir.join("cache/diescope/view/index.html");
    assert_eq!(labels(&page), ["out"]);
    assert_eq!(stdout(&o), format!("{}\n", page.display()));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn out_names_the_page() {
    let dir = scratch("out");
    report(&dir, "out");
    let o = diescope(&dir, &["view", "out", "--out", "fleet.html"], &[]);
    assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
    assert_eq!(labels(&dir.join("fleet.html")), ["out"]);
    assert_eq!(stdout(&o), "fleet.html\n");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A PATH whose xdg-open, in `dir/bin`, records what it was given in `dir/opened`.
fn path_with_fake_opener(dir: &Path) -> String {
    use std::os::unix::fs::PermissionsExt;
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let script = bin.join("xdg-open");
    let opened = dir.join("opened");
    std::fs::write(
        &script,
        format!("#!/bin/sh\necho \"$@\" > '{}'\n", opened.display()),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    )
}

/// What the fake opener was given, waiting up to 10 s for it, since view doesn't wait.
fn opened(dir: &Path) -> Option<String> {
    (0..500).find_map(|_| {
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::read_to_string(dir.join("opened")).ok()
    })
}

#[test]
fn view_opens_the_page_when_there_is_a_display() {
    let dir = scratch("opens");
    report(&dir, "out");
    let path = path_with_fake_opener(&dir);
    let page = dir.join("cache/diescope/view/index.html");
    for display in ["DISPLAY", "WAYLAND_DISPLAY"] {
        let _ = std::fs::remove_file(dir.join("opened"));
        let o = diescope(&dir, &["view", "out"], &[("PATH", &path), (display, ":0")]);
        assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
        assert_eq!(
            opened(&dir),
            Some(format!("{}\n", page.display())),
            "{display}"
        );
        assert_eq!(stdout(&o), format!("{}\n", page.display()));
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

/// With no xdg-open on PATH, a try to open the page would warn on stderr.
fn opens_nothing(dir: &Path, env: &[(&str, &str)]) {
    let page = dir.join("cache/diescope/view/index.html");
    let o = diescope(dir, &["view", "out"], env);
    assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
    assert_eq!(stderr(&o), "");
    assert_eq!(stdout(&o), format!("{}\n", page.display()));
}

#[test]
fn view_only_prints_the_path_with_no_display() {
    let dir = scratch("no-display");
    report(&dir, "out");
    opens_nothing(&dir, &[("PATH", "/nonexistent")]);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn view_only_prints_the_path_over_ssh() {
    let dir = scratch("ssh");
    report(&dir, "out");
    let env = [
        ("PATH", "/nonexistent"),
        ("DISPLAY", "localhost:10.0"),
        ("SSH_CONNECTION", "10.0.0.2 52000 10.0.0.1 22"),
    ];
    opens_nothing(&dir, &env);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn run_report_prints_the_view_command_after_the_reports_path() {
    let dir = scratch("view-line");
    for (folder, quoted) in [
        ("out", "out"),
        ("my run", "'my run'"),
        ("it's", r"'it'\''s'"),
        ("-x", "./-x"),
    ] {
        let report = format!("--report={folder}");
        let o = diescope(&dir, &["run", &report, "--", "true"], &[]);
        assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
        let lines = format!("  Report: {folder}\n  View: diescope view {quoted}\n");
        assert!(stderr(&o).contains(&lines), "{}", stderr(&o));
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A folder's own name heads its runs however it's named, so no folder above it shows.
#[test]
fn labels_start_at_the_folder_named() {
    let dir = scratch("labels");
    report(&dir, "fleet/node1/run");
    let absolute = dir.join("fleet");
    for (cwd, named) in [(&dir, absolute.to_str().unwrap()), (&absolute, ".")] {
        let o = diescope(cwd, &["view", named, "--out", "page.html"], &[]);
        assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
        assert_eq!(
            labels(&cwd.join("page.html")),
            ["fleet/node1/run"],
            "{named}"
        );
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The note reaches the page: a record calibrate wrote and a run read.
#[test]
fn the_calibration_note_reaches_the_view_page() {
    let dir = scratch("cal-note");
    let records = dir.join("data/diescope/calibrations");
    std::fs::create_dir_all(&records).unwrap();
    let out = records.join("a.json");
    let args = ["calibrate", "--out", out.to_str().unwrap()];
    let o = diescope(
        &dir,
        &args,
        &[("DIESCOPE_CALIBRATE_RECORDING", "full_pass")],
    );
    assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
    let data = dir.join("data");
    let args = ["run", "--report", "out", "--", "true"];
    let o = diescope(&dir, &args, &[("XDG_DATA_HOME", data.to_str().unwrap())]);
    assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
    let o = diescope(&dir, &["view", "out", "--out", "page.html"], &[]);
    assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
    let page = std::fs::read_to_string(dir.join("page.html")).unwrap();
    assert!(page.contains("Calibration: partial; "), "{page}");
    std::fs::remove_dir_all(&dir).unwrap();
}
