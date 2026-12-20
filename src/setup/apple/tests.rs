use super::*;

const NAME: &str = "Apple M4 Max (40-core GPU)";

fn ok_facts() -> Facts {
    Facts {
        gpu: Ok((NAME.into(), Some("macOS 26.1".into()))),
        xcode: Ok((
            "/Applications/Xcode.app/Contents/Developer".into(),
            "xctrace version 27.0 (27A266a)".into(),
        )),
        template: Some(Ok("/x".into())),
        profile: true,
        fetched: Ok(Fetched {
            version: "2026-12-20".into(),
        }),
    }
}

fn texts(lines: &[Line]) -> Vec<(bool, bool, &str)> {
    lines
        .iter()
        .map(|l| (l.ok, l.note, l.text.as_str()))
        .collect()
}

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("diescope-setup-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

const GOOD: &str = r#"{"schema": 1, "version": "2026-12-20", "rows": [{"chip": "Apple M4 Max",
    "cores": null, "memory_gb": null, "gbs": 546, "source": "https://apple.com", "date": "d"}]}"#;

#[test]
fn a_mac_with_everything_passes() {
    assert_eq!(
        texts(&lines(&ok_facts())),
        [
            (true, false, "Apple M4 Max (40-core GPU), macOS 26.1: GPU-Util through IOReport"),
            (true, false, "xctrace version 27.0 (27A266a), Xcode at /Applications/Xcode.app/Contents/Developer"),
            (true, false, "Metal System Trace template found"),
            (true, true, "a counter profile is cached for this chip"),
            (true, true, "published memory bandwidth: 546 GB/s (Apple M4 Max (40-core GPU))"),
            (true, false, "chips/apple.json fetched: version 2026-12-20"),
        ]
    );
}

#[test]
fn each_missing_apple_piece_names_its_fix() {
    let l = lines(&Facts {
        gpu: Err("no Apple GPU (no AGXAccelerator in IORegistry)".into()),
        xcode: Err("xctrace isn't available (xcode-select -p gives /Library/Developer/CommandLineTools): chip counters on Apple need full Xcode".into()),
        template: None,
        ..ok_facts()
    });
    assert!(!l[0].ok && l[0].fix.as_deref().unwrap().starts_with("none:"));
    assert!(l[1].text.contains("/Library/Developer/CommandLineTools"));
    assert!(l[1]
        .fix
        .as_deref()
        .unwrap()
        .contains("sudo xcode-select -s"));
    let l = lines(&Facts {
        template: Some(Err("/Xcode/Instruments.app/GPU.instrdst".into())),
        ..ok_facts()
    });
    assert_eq!(
        l[2].text,
        "Xcode has no Metal System Trace template at /Xcode/Instruments.app/GPU.instrdst"
    );
    assert!(!l[2].ok);
}

#[test]
fn a_chip_without_a_peak_is_a_note_naming_it() {
    let l = lines(&Facts {
        gpu: Ok(("Apple M9 Pro (18-core GPU)".into(), None)),
        ..ok_facts()
    });
    assert_eq!(
        l[0].text,
        "Apple M9 Pro (18-core GPU): GPU-Util through IOReport"
    );
    assert!(l[4].note);
    assert!(l[4]
        .text
        .starts_with("no published memory bandwidth for Apple M9 Pro (18-core GPU)"));
}

#[test]
fn no_cached_profile_is_a_note_not_a_failure() {
    let l = lines(&Facts {
        profile: false,
        ..ok_facts()
    });
    assert!(l[3].ok && l[3].note);
    assert!(l[3].text.starts_with("no cached counter profile"));
}

#[test]
fn a_failed_fetch_is_a_note_and_the_exit_stays_ok() {
    let l = lines(&Facts {
        fetched: Err("curl exited with exit status: 22\nmore".into()),
        ..ok_facts()
    });
    let last = l.last().unwrap();
    assert!(last.ok && last.note);
    assert_eq!(
        last.text,
        "couldn't fetch chips/apple.json (curl exited with exit status: 22); run uses the embedded table"
    );
}

#[test]
fn a_good_download_replaces_the_cached_file() {
    let d = dir("good");
    let got = fetch(&d, |to| Ok(std::fs::write(to, GOOD)?)).unwrap();
    assert_eq!(
        got,
        Fetched {
            version: "2026-12-20".into(),
        }
    );
    assert_eq!(
        std::fs::read_to_string(d.join("chips/apple.json")).unwrap(),
        GOOD
    );
    assert!(!d.join("chips/apple.json.part").exists());
}

#[test]
fn a_404_keeps_the_old_file_and_says_why() {
    let d = dir("404");
    std::fs::create_dir_all(d.join("chips")).unwrap();
    std::fs::write(d.join("chips/apple.json"), "old").unwrap();
    let e = fetch(&d, |_| bail!("curl exited with exit status: 22")).unwrap_err();
    assert_eq!(format!("{e:#}"), "curl exited with exit status: 22");
    assert_eq!(
        std::fs::read_to_string(d.join("chips/apple.json")).unwrap(),
        "old"
    );
}

#[test]
fn a_download_that_is_not_chip_data_is_refused_and_the_cache_stays() {
    let row = r#"{"chip": "Apple M4 Max", "cores": null, "memory_gb": null, "gbs": 546,
        "source": "https://apple.com", "date": "d"}"#;
    let file = |head: &str, rows: &str| format!(r#"{{{head}, "rows": [{rows}]}}"#);
    let bad = [
        ("<html>".to_string(), "not a chip table"),
        (file(r#""schema": 2, "version": "v""#, row), "schema is 2"),
        (file(r#""version": "v""#, row), "schema"),
        (file(r#""schema": 1"#, row), "version"),
        (file(r#""schema": 1, "version": """#, row), "no version"),
        (file(r#""schema": 1, "version": "v""#, ""), "no rows"),
        (
            file(r#""schema": 1, "version": "v""#, &row.replace("546", "-1")),
            "positive gbs",
        ),
    ];
    for (text, why) in &bad {
        let d = dir("bad");
        std::fs::create_dir_all(d.join("chips")).unwrap();
        std::fs::write(d.join("chips/apple.json"), GOOD).unwrap();
        let e = fetch(&d, |to| Ok(std::fs::write(to, text)?)).unwrap_err();
        assert!(format!("{e:#}").contains(why), "{text}: {e:#}");
        assert_eq!(
            std::fs::read_to_string(d.join("chips/apple.json")).unwrap(),
            GOOD
        );
        assert_eq!(std::fs::read_dir(d.join("chips")).unwrap().count(), 1);
    }
}

#[test]
fn a_link_left_at_the_download_path_is_not_written_through() {
    let d = dir("link");
    let chips = d.join("chips");
    std::fs::create_dir_all(&chips).unwrap();
    let victim = d.join("victim");
    std::fs::write(&victim, "keep").unwrap();
    let part = chips.join(format!("apple.json.{}.part", std::process::id()));
    std::os::unix::fs::symlink(&victim, &part).unwrap();
    fetch(&d, |to| Ok(std::fs::write(to, GOOD)?)).unwrap();
    assert_eq!(std::fs::read_to_string(&victim).unwrap(), "keep");
    assert_eq!(
        std::fs::read_to_string(chips.join("apple.json")).unwrap(),
        GOOD
    );
}

#[test]
fn a_cached_profile_must_match_chip_cores_macos_and_xctrace() {
    let key = xctrace_template::cache_key("Apple M4 Max", Some(40), "26.1", "xctrace version 27.0");
    let cache = format!(r#"{{"{key}": {{"profile": 3, "counters": ["F32 Utilization"]}}}}"#);
    assert!(profile_cached(Some(&cache), &key));
    for stale in [
        xctrace_template::cache_key("Apple M4 Max", Some(32), "26.1", "xctrace version 27.0"),
        xctrace_template::cache_key("Apple M4 Max", Some(40), "26.2", "xctrace version 27.0"),
        xctrace_template::cache_key("Apple M4 Max", Some(40), "26.1", "xctrace version 28.0"),
    ] {
        assert!(!profile_cached(Some(&cache), &stale), "{stale}");
    }
    assert!(!profile_cached(Some("{not json, Apple M4 Max|"), &key));
    assert!(!profile_cached(None, &key));
}

#[test]
fn a_gpu_name_gives_its_chip_and_cores() {
    assert_eq!(chip_and_cores(NAME), (Some("Apple M4 Max"), Some(40)));
    assert_eq!(chip_and_cores("Apple M1"), (Some("Apple M1"), None));
}
