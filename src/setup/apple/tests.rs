use super::*;

#[rustfmt::skip]
fn facts(xcode: Probe<xctrace::Xcode>, template: Option<bool>, peak: Probe<Option<f64>>) -> Vec<Line> {
    let known = xcode.is_ok();
    let template = template.map(|found| ("/t".into(), found));
    lines(&Facts { gpu: "M4", xcode, template, profile: known, peak, fetched: known.then_some(()).ok_or("couldn't fetch chips/apple.json (curl failed): run keeps the chip data it has".to_string()) })
}

#[test]
#[rustfmt::skip]
fn the_five_lines_and_their_fixes_follow_the_probes() {
    let x = || xctrace::Xcode { developer: "/X".into(), xctrace: "xctrace 27".into() };
    let note = |t: &str| Line::ok(format!("note: {t}"));
    let gpu = || Line::ok("M4: GPU-Util through IOReport");
    let nobw = "no published memory bandwidth: DIE-Util has no External memory unit";
    let lost = Line::missing("Xcode has no Metal System Trace template at /t", SELECT);
    assert_eq!(facts(Ok(x()), Some(true), Ok(Some(546.0))), [gpu(), Line::ok("xctrace 27, Xcode at /X"),
        Line::ok("Metal System Trace template found"), note("a counter profile is cached"),
        note("published memory bandwidth: 546 GB/s"), note("chips/apple.json fetched")]);
    assert_eq!(facts(Err("no xctrace".into()), None, Ok(None)), [gpu(),
        Line::missing("no xctrace", SELECT), note("no cached counter profile"), note(nobw),
        note("couldn't fetch chips/apple.json (curl failed): run keeps the chip data it has")]);
    assert_eq!(facts(Ok(x()), Some(false), Ok(None))[2], lost);
    let bad = facts(Ok(x()), Some(true), Err("chip data cache /c: not a chip table".into()));
    assert_eq!(bad[4], note("run will stop on its saved chip data: chip data cache /c: not a chip table"));
}

const GOOD: &str = include_str!("../../collect/apple/chips.json");

#[rustfmt::skip]
fn cache(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("diescope-fetch-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("chips")).unwrap();
    dir
}

fn get(dir: &Path, body: &'static str) -> Result<()> {
    fetch(dir, |to| Ok(std::fs::write(to, body)?))
}

#[test]
#[rustfmt::skip]
fn a_download_is_saved_only_when_the_reader_accepts_it() {
    let dir = cache("table");
    get(&dir, GOOD).unwrap();
    for bad in ["404: Not Found", r#"{"schema":2}"#, ""] {
        assert!(get(&dir, bad).is_err(), "{bad}");
        assert_eq!(std::fs::read_to_string(dir.join("chips/apple.json")).unwrap(), GOOD);
    }
    let note = refresh(&dir, |_| anyhow::bail!("curl failed")).unwrap_err();
    assert_eq!(note, "couldn't fetch chips/apple.json (curl failed): run keeps the chip data it has");
}

#[cfg(unix)]
#[test]
#[rustfmt::skip]
fn a_symlink_anywhere_in_the_cache_path_is_refused() {
    let victim = cache("victim");
    let link = |from: std::path::PathBuf| std::os::unix::fs::symlink(&victim, from).unwrap();
    let (a, b, c) = (cache("l-dir"), cache("l-chips"), cache("l-file"));
    std::fs::remove_dir_all(b.join("chips")).unwrap();
    link(a.join("cache"));
    link(b.join("chips"));
    link(c.join("chips/apple.json"));
    for dir in [a.join("cache"), b, c] {
        assert!(get(&dir, GOOD).is_err(), "{}", dir.display());
    }
    assert_eq!(std::fs::read_dir(victim.join("chips")).unwrap().count(), 0);
}
