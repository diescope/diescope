use super::*;

fn rows(rows: &[(&str, u32)]) -> Result<Table> {
    let row = |(n, g): &(&str, u32)| serde_json::json!({"chip":"C","cores":n.parse::<u32>().ok(),"memory_gb":null,"gbs":g,"source":"s","date":"d"});
    let all = rows.iter().map(row).collect::<Vec<_>>();
    parse(&serde_json::json!({"schema":1,"version":"v","fp16_checked":[],"rows":all}).to_string())
}

#[test]
fn the_embedded_table_parses_with_its_rows() {
    assert_eq!(embedded().rows.len(), 24);
}

#[test]
fn a_specific_row_beats_a_general_one() {
    let t = rows(&[("null", 1), ("8", 2)]).unwrap();
    assert_eq!(t.lookup(Some("C"), Some(8), None).unwrap().gbs, 2.0);
    assert_eq!(t.lookup(Some("C"), Some(9), None).unwrap().gbs, 1.0);
}

#[test]
fn a_repeated_key_is_refused() {
    let err = rows(&[("8", 1), ("8", 2)]).unwrap_err();
    assert!(err.to_string().contains("repeats"), "{err}");
}

#[test]
fn the_missing_note_names_the_chip_and_both_fixes() {
    let note = embedded().missing_note("Apple M9");
    for s in ["Apple M9", "diescope setup", "--peaks FILE"] {
        assert!(note.contains(s), "{note}");
    }
}

#[test]
fn the_override_beats_the_cache_and_the_cache_beats_the_built_in() {
    let dir = std::env::temp_dir().join(format!("diescope-peaks-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (over, cache) = (dir.join("over.json"), dir.join("cache.json"));
    let version = |v: &str| EMBEDDED.replacen("\"version\": \"", &format!("\"version\": \"{v}"), 1);
    std::fs::write(&over, version("over-")).unwrap();
    std::fs::write(&cache, version("9999-")).unwrap();
    assert_eq!(
        pick(Some(&over), Some(&cache)).unwrap().version,
        "over-2026-12-20"
    );
    assert_eq!(pick(None, Some(&cache)).unwrap().version, "9999-2026-12-20");
    std::fs::write(&cache, version("0000-")).unwrap();
    assert_eq!(
        pick(None, Some(&cache)).unwrap().version,
        embedded().version
    );
    assert!(pick(Some(&dir.join("none")), None).is_err());
}

#[test]
fn a_row_whose_gbs_is_not_positive_is_refused_naming_the_chip_through_every_input() {
    let dir = std::env::temp_dir().join(format!("diescope-gbs-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("t.json");
    for bad in ["0", "-1"] {
        let text = EMBEDDED.replacen("\"gbs\": 546", &format!("\"gbs\": {bad}"), 1);
        std::fs::write(&file, &text).unwrap();
        for err in [
            parse(&text).unwrap_err(),
            pick(Some(&file), None).unwrap_err(),
            pick(None, Some(&file)).unwrap_err(),
        ] {
            assert!(
                format!("{err:#}").contains("Apple M4 Max"),
                "{bad}: {err:#}"
            );
        }
    }
    assert!(parse(EMBEDDED).is_ok());
}
