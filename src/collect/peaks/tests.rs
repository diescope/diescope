use super::*;

const ROW: &str = r#"{"chip":"Apple M9 Max","cores":40,"memory_gb":null,"gbs":900,
    "source":"https://support.apple.com/en-us/1","date":"2027-01-01"}"#;

fn file(version: &str, rows: &str) -> String {
    format!(r#"{{"schema":1,"version":"{version}","rows":[{rows}]}}"#)
}

fn scratch(name: &str, text: &str) -> std::path::PathBuf {
    let p = std::env::temp_dir().join(format!("diescope-peaks-{}-{name}", std::process::id()));
    std::fs::write(&p, text).unwrap();
    p
}

#[test]
fn the_embedded_table_has_a_source_and_date_on_every_row() {
    let t = parse(EMBEDDED).unwrap();
    for r in &t.rows {
        assert!(r.gbs > 0.0 && r.source.contains("apple.com") && !r.date.is_empty());
    }
    assert!(t.fp16_checked.iter().all(|c| !c.evidence.is_empty()));
}

#[test]
fn the_recorded_chips_keep_their_figures() {
    let t = parse(EMBEDDED).unwrap();
    let gbs = |chip, cores| t.lookup(Some(chip), Some(cores), None).map(|r| r.gbs);
    assert_eq!(gbs("Apple M4 Max", 40), Some(546.0));
    assert_eq!(gbs("Apple M1 Ultra", 48), Some(800.0));
}

#[test]
fn a_row_applies_by_cores_and_memory_where_it_names_them() {
    let t = parse(EMBEDDED).unwrap();
    let gbs = |chip, cores, mem| t.lookup(Some(chip), cores, mem).map(|r| r.gbs);
    assert_eq!(gbs("Apple M4 Max", Some(32), None), Some(410.0));
    assert_eq!(gbs("Apple M4 Max", Some(36), None), None);
    assert_eq!(gbs("Apple M4 Max", None, None), None);
    assert_eq!(gbs("Apple M6", Some(12), Some(16)), Some(153.0));
    assert_eq!(gbs("Apple M6", Some(12), Some(32)), Some(170.0));
    assert_eq!(gbs("Apple M6", Some(12), None), None);
    assert_eq!(gbs("Apple M1", Some(8), Some(8)), None);
}

#[test]
fn a_chip_with_no_row_is_named_with_its_fixes() {
    let t = parse(EMBEDDED).unwrap();
    assert!(t.lookup(Some("Apple M9 Max"), Some(40), None).is_none());
    let note = t.missing_note("Apple M9 Max", Some(40), Some(64));
    assert!(note.contains("Apple M9 Max, 40-core GPU, 64 GB"), "{note}");
    assert!(note.contains("version 2026-12-20"), "{note}");
    assert!(
        note.contains("diescope setup") && note.contains("--peaks FILE"),
        "{note}"
    );
}

#[test]
fn a_peaks_file_replaces_the_embedded_table() {
    let p = scratch("good", &file("2027-01-01", ROW));
    let t = pick(Some(&p), None).unwrap();
    assert_eq!(
        t.lookup(Some("Apple M9 Max"), Some(40), None).unwrap().gbs,
        900.0
    );
    assert!(t.lookup(Some("Apple M4 Max"), Some(40), None).is_none());
}

#[test]
fn a_bad_peaks_file_is_refused_with_its_path() {
    let missing = std::path::Path::new("/nonexistent/peaks.json");
    assert!(
        format!("{:#}", pick(Some(missing), None).unwrap_err()).contains("/nonexistent/peaks.json")
    );
    let no_schema = scratch("noschema", r#"{"version":"1","rows":[]}"#);
    let no_source = scratch(
        "nosource",
        &file("1", &ROW.replace("\"source\"", "\"src\"")),
    );
    for p in [no_schema, no_source] {
        let e = format!("{:#}", pick(Some(&p), None).unwrap_err());
        assert!(e.contains(p.to_str().unwrap()), "{e}");
    }
}

#[test]
fn a_table_that_repeats_a_row_is_refused() {
    let e = parse(&file("1", &format!("{ROW},{ROW}"))).unwrap_err();
    assert!(e.to_string().contains("repeats"), "{e}");
}

#[test]
fn the_cache_wins_unless_it_is_older_or_invalid() {
    let newer = scratch("newer", &file("2999-01-01", ROW));
    assert_eq!(pick(None, Some(&newer)).unwrap().version, "2999-01-01");
    let older = scratch("older", &file("2000-01-01", ROW));
    assert_eq!(pick(None, Some(&older)).unwrap().version, "2026-12-20");
    let junk = scratch("junk", "not json");
    assert_eq!(pick(None, Some(&junk)).unwrap().version, "2026-12-20");
}

#[test]
fn a_row_must_carry_both_keys_even_when_they_are_null() {
    let no_memory = ROW.replace(r#""memory_gb":null,"#, "");
    let misspelled = ROW.replace("memory_gb", "memory_gbs");
    for row in [no_memory, misspelled] {
        assert!(parse(&file("1", &row)).is_err(), "{row}");
    }
    assert!(parse(&file("1", ROW)).is_ok());
}

#[test]
fn overlapping_rows_of_one_specificity_are_refused_in_either_order() {
    let row = |cores: &str, mem: &str, gbs: u32| {
        format!(
            r#"{{"chip":"Apple M6","cores":{cores},"memory_gb":{mem},"gbs":{gbs},
            "source":"https://apple.com/x","date":"d"}}"#
        )
    };
    let (cores, memory) = (row("12", "null", 153), row("null", "16", 170));
    for rows in [format!("{cores},{memory}"), format!("{memory},{cores}")] {
        let e = parse(&file("1", &rows)).unwrap_err();
        assert!(e.to_string().contains("overlaps"), "{e}");
    }
    let (wide, narrow) = (row("12", "null", 153), row("12", "16", 170));
    assert!(parse(&file("1", &format!("{wide},{narrow}"))).is_ok());
}

#[test]
fn a_source_must_be_on_apple_dot_com() {
    for (url, ok) in [
        ("https://www.apple.com/mac-mini/specs/", true),
        ("https://support.apple.com/en-us/121553", true),
        ("https://apple.com", true),
        ("https://example.org/apple.com", false),
        ("https://apple.com.example.org/x", false),
        ("https://notapple.com/x", false),
        ("https://.apple.com/x", false),
        ("http://apple.com/x", false),
        (r"https://example.org\.apple.com/x", false),
        ("https://user@apple.com/x", false),
        ("https://apple.com:443/x", false),
        ("https://apple.com@example.org/x", false),
        ("https://apple.com./x", false),
    ] {
        let row = ROW.replace("https://support.apple.com/en-us/1", url);
        assert_eq!(parse(&file("1", &row)).is_ok(), ok, "{url}");
    }
}

#[test]
fn an_unread_memsize_is_an_error_naming_it() {
    let e = memory_gb(None).unwrap_err();
    assert!(e.to_string().contains("hw.memsize"), "{e}");
    assert_eq!(memory_gb(Some(16 << 30)).unwrap(), 16);
    assert_eq!(memory_gb(Some((24 << 30) - 1)).unwrap(), 24);
}

#[test]
fn a_table_knows_where_it_came_from() {
    let p = scratch("origin", &file("2999-01-01", ROW));
    assert_eq!(pick(Some(&p), None).unwrap().origin, "override");
    assert_eq!(pick(None, Some(&p)).unwrap().origin, "cache");
    assert_eq!(pick(None, None).unwrap().origin, "embedded");
}
