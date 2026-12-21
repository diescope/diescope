use super::*;

fn rows(rows: &[(&str, u32)]) -> Result<Table> {
    let row = |(n, g): &(&str, u32)| {
        format!(r#"{{"chip":"C","cores":{n},"memory_gb":null,"gbs":{g},"source":"s","date":"d"}}"#)
    };
    let all: Vec<String> = rows.iter().map(row).collect();
    parse(&format!(
        r#"{{"schema":1,"version":"v","fp16_checked":[],"rows":[{}]}}"#,
        all.join(",")
    ))
}

#[test]
fn the_embedded_table_parses_with_its_rows() {
    assert_eq!(embedded().rows.len(), 24);
}

#[test]
fn a_specific_row_beats_a_general_one() {
    let t = rows(&[("null", 1), ("8", 2)]).unwrap();
    assert_eq!(t.lookup((Some("C"), Some(8), None)).unwrap().gbs, 2.0);
    assert_eq!(t.lookup((Some("C"), Some(9), None)).unwrap().gbs, 1.0);
}

#[test]
fn a_repeated_key_is_refused() {
    let err = rows(&[("8", 1), ("8", 2)]).unwrap_err();
    assert!(err.to_string().contains("repeats"), "{err}");
}

#[test]
fn the_missing_note_names_the_chip_and_both_fixes() {
    let note = embedded().missing_note("Apple M9");
    assert!(["Apple M9", "diescope setup", "--peaks FILE"]
        .iter()
        .all(|s| note.contains(s)));
}
