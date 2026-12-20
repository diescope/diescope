use super::super::xctrace_template::tests::M1_ULTRA_INFO;
use super::*;
use std::fmt::Write as _;

const INFO: &str = r#"<?xml version="1.0"?>
<trace-query-result>
<node xpath='/trace-toc[1]/run[1]/data[1]/table[57]'><schema name="gpu-counter-info"></schema>
<row><event-time id="1" fmt="00:00.000.000">0</event-time><uint32 id="2" fmt="1">1</uint32><gpu-counter-name id="3" fmt="F32 Utilization">F32 Utilization</gpu-counter-name><uint64 id="4" fmt="100">100</uint64><uint64 id="5" fmt="1">1</uint64><string id="6" fmt="F32 utilization">F32 utilization</string><uint32 id="7" fmt="0">0</uint32><string id="8" fmt="Percentage">Percentage</string><uint32 id="9" fmt="2">2</uint32><boolean id="10" fmt="Yes">1</boolean><uint32 id="11" fmt="10000">10000</uint32></row>
<row><event-time ref="1"/><uint32 id="12" fmt="14">14</uint32><gpu-counter-name id="13" fmt="GPU Read Bandwidth">GPU Read Bandwidth</gpu-counter-name><uint64 id="14" fmt="9">9</uint64><uint64 ref="5"/><string id="15" fmt="a > b">Bytes &amp; more &#x263A;</string><uint32 ref="7"/><string id="16" fmt="Value">Value</string><uint32 ref="9"/><boolean id="17" fmt="No">0</boolean><uint32 ref="11"/></row>
</node></trace-query-result>
"#;

fn row(t: u64, id: u32, v: &str, sample: u64, ring: u32) -> String {
    format!(
        "<row><event-time>{t}</event-time><uint32>{id}</uint32><fixed-decimal>{v}</fixed-decimal>\
         <uint64>7</uint64><uint32>{sample}</uint32><uint32>{ring}</uint32></row>\n"
    )
}

fn info() -> Vec<Counter> {
    counters(INFO.as_bytes()).unwrap()
}

fn get(b: &Binned, start_ns: u64, counter: u32) -> Option<(f64, u64, u64)> {
    b.bins
        .iter()
        .find(|x| x.start_ns == start_ns && x.counter == counter)
        .map(|x| (x.mean, x.samples, x.incomplete))
}

#[test]
fn the_m1_ultra_counter_table_reads_whole() {
    let c = counters(M1_ULTRA_INFO.as_bytes()).unwrap();
    assert_eq!(c.len(), 10);
    assert!(c.iter().all(|k| k.rings == 8));
    let f32 = c.iter().find(|k| k.name == "F32 Utilization").unwrap();
    assert_eq!(
        (f32.id, f32.kind, f32.weighted),
        (1, Kind::Percentage, true)
    );
    let values: Vec<&str> = c
        .iter()
        .filter(|k| k.kind == Kind::Value)
        .map(|k| k.name.as_str())
        .collect();
    assert_eq!(values, ["GPU Read Bandwidth", "GPU Write Bandwidth"]);
    assert!(c
        .iter()
        .filter(|k| k.kind == Kind::Value)
        .all(|k| !k.weighted));
}

#[test]
fn a_recorded_value_table_bins_as_computed_apart() {
    let Some(run) = crate::fixtures::Capture::open(crate::env::APPLE_RUN_DIR) else {
        return;
    };
    let c = counters(run.read("m1ultra/K1-gpu-counter-info.xml").as_bytes()).unwrap();
    let head = run.read_prefix("m1ultra/K1-gpu-counter-value.xml", 1 << 20);
    let end = head.match_indices("<row>").nth(1632).unwrap().0;
    let xml = format!("{}</node></trace-query-result>\n", &head[..end]);
    let b = bins(xml.as_bytes(), &c, 100_000_000).unwrap();
    let near = |counter, mean: f64| {
        let (m, n, incomplete) = get(&b, 1_000_000_000, counter).unwrap();
        let tolerance = if mean == 0.0 {
            1e-12
        } else {
            mean.abs() * 1e-12
        };
        assert!(
            (m - mean).abs() <= tolerance,
            "{counter}: {m} against {mean}"
        );
        assert_eq!((n, incomplete), (12, 0));
    };
    near(0, 43.80340517467709);
    near(1, 38.779385972552085);
    near(2, 0.0);
    near(14, 0.006151707416666667);
    assert_eq!(b.bins.len(), 17);
    assert!(b.bins.iter().all(|x| x.rows == 96));
    assert_eq!(b.value_rows(), 1632);
    assert_eq!(
        (
            b.skipped_rows,
            b.duplicate_rows,
            b.bad_ring_rows,
            b.missed_refs
        ),
        (0, 0, 0, 0)
    );
}

#[test]
fn info_rows_give_kind_rings_and_weighting() {
    let c = info();
    assert_eq!(c.len(), 2);
    assert_eq!(
        c[0],
        Counter {
            id: 1,
            name: "F32 Utilization".into(),
            kind: Kind::Percentage,
            rings: 2,
            weighted: true,
        }
    );
    assert_eq!(
        (c[1].id, c[1].kind, c[1].rings, c[1].weighted),
        (14, Kind::Value, 2, false)
    );
}

#[test]
fn rings_average_or_sum_and_missing_ones_are_marked() {
    let xml = [
        row(50_000_000, 1, "30.0", 0, 0),
        row(50_000_000, 1, "40.0", 0, 1),
        row(50_000_000, 14, "100.5", 0, 0),
        row(50_000_100, 14, "200.0", 0, 1),
        row(150_000_000, 1, "10.0", 1, 1),
        row(150_000_000, 14, "50.0", 1, 0),
        row(150_000_000, 14, "60.0", 1, 1),
    ]
    .concat();
    let b = bins(xml.as_bytes(), &info(), 100_000_000).unwrap();
    assert_eq!(get(&b, 0, 1), Some((35.0, 1, 0)));
    assert_eq!(get(&b, 0, 14), Some((300.5, 1, 0)));
    assert_eq!(get(&b, 100_000_000, 1), Some((10.0, 1, 1)));
    assert_eq!(get(&b, 100_000_000, 14), Some((110.0, 1, 0)));
    assert_eq!((b.skipped_rows, b.duplicate_rows), (0, 0));
}

#[test]
fn a_duplicate_ring_counts_once() {
    let xml = [
        row(10, 1, "10.0", 0, 0),
        row(10, 1, "10.0", 0, 0),
        row(10, 1, "10.0", 0, 0),
        row(10, 1, "0.0", 0, 1),
    ]
    .concat();
    let b = bins(xml.as_bytes(), &info(), 100).unwrap();
    assert_eq!(get(&b, 0, 1), Some((5.0, 1, 0)));
    assert_eq!(b.duplicate_rows, 2);
}

#[test]
fn rows_without_a_value_are_skipped_and_counted() {
    let xml = [
        "<row><event-time>5</event-time><uint32>1</uint32><sentinel/></row>\n".to_string(),
        row(5, 1, "nan", 0, 0),
        row(5, 1, "inf", 0, 1),
        row(5, 1, "20.0", 1, 0),
    ]
    .concat();
    let b = bins(xml.as_bytes(), &info(), 100).unwrap();
    assert_eq!(b.skipped_rows, 3);
    assert_eq!(get(&b, 0, 1), Some((20.0, 1, 1)));
}

#[test]
fn an_export_without_ring_columns_counts_rows() {
    let info = r#"<row><event-time id="1">0</event-time><uint32 id="2">0</uint32><gpu-counter-name id="3">GPU Bandwidth</gpu-counter-name><uint64 id="4">9</uint64></row>"#;
    let c = counters(info.as_bytes()).unwrap();
    assert_eq!((c[0].kind, c[0].rings), (Kind::Other, 1));
    let values = "<row><event-time id=\"1\">10</event-time><uint32 id=\"2\">0</uint32><fixed-decimal id=\"3\">4</fixed-decimal></row>\n\
                  <row><event-time id=\"4\">20</event-time><uint32 ref=\"2\"/><fixed-decimal id=\"5\">6</fixed-decimal></row>\n";
    let b = bins(values.as_bytes(), &c, 100).unwrap();
    assert_eq!(
        b.bins,
        [Bin {
            start_ns: 0,
            counter: 0,
            mean: 5.0,
            samples: 2,
            incomplete: 0,
            rows: 2
        }]
    );
}

#[test]
fn cells_survive_any_split_and_odd_markup() {
    let c = counters(std::io::BufReader::with_capacity(1, INFO.as_bytes())).unwrap();
    assert_eq!(c, info());
    let xml = "<row><a id=\"1\" fmt=\"x > y\">&#65;&#x42;&lt;</a><e id=\"2\"/><b ref=\"1\"/><c ref=\"2\"/><sentinel/></row>";
    let mut rows = Rows::new(std::io::BufReader::with_capacity(1, xml.as_bytes()));
    let got = rows.next_row().unwrap().unwrap();
    let ab = Some("AB<".to_string());
    assert_eq!(
        got,
        [
            ab.clone(),
            Some(String::new()),
            ab,
            Some(String::new()),
            None
        ]
    );
    assert_eq!(rows.next_row().unwrap(), None);
}

#[test]
fn a_ref_to_a_value_not_kept_loses_its_row_not_the_parse() {
    let mut rows = Rows::new("<row><a ref=\"9\"/><b id=\"1\">2</b></row>".as_bytes());
    assert_eq!(rows.next_row().unwrap(), Some(vec![None, Some("2".into())]));
    assert_eq!(rows.cache.missed, 1);
    let xml = [
        "<row><event-time>5</event-time><uint32 ref=\"9\"/><fixed-decimal>1</fixed-decimal></row>\n"
            .to_string(),
        row(5, 1, "20.0", 1, 0),
    ]
    .concat();
    let b = bins(xml.as_bytes(), &info(), 100).unwrap();
    assert_eq!((b.missed_refs, b.skipped_rows), (1, 1));
    assert_eq!(get(&b, 0, 1), Some((20.0, 1, 1)));
}

#[test]
fn a_ref_reaches_back_however_far() {
    let n = 300_000u64;
    let mut text = String::from("<row><x id=\"1\">0.0</x></row>\n");
    for i in 0..n {
        writeln!(text, "<row><a id=\"{}\">{i}</a></row>", i + 2).unwrap();
    }
    text.push_str("<row><z ref=\"1\"/><y id=\"999999999999\">far</y></row>\n");
    text.push_str("<row><y ref=\"999999999999\"/></row>\n");
    let mut rows = Rows::new(text.as_bytes());
    let mut last = Vec::new();
    while let Some(r) = rows.next_row().unwrap() {
        last.push(r);
    }
    let tail = &last[last.len() - 2..];
    assert_eq!(tail[0], [Some("0.0".into()), Some("far".into())]);
    assert_eq!(tail[1], [Some("far".into())]);
    assert_eq!(rows.cache.missed, 0);
}

#[test]
fn values_past_the_arena_cap_are_refused() {
    let mut c = Cache {
        limit: 40,
        ..Cache::new()
    };
    c.put(1, "x").unwrap();
    assert!(c.put(2, &"y".repeat(20)).is_err());
    assert_eq!(c.get(1), Some("x"));
    assert_eq!(c.get(2), None);

    let mut c = Cache {
        limit: 1 << 20,
        ..Cache::new()
    };
    let mut id = 0;
    let mut kept = 0;
    while c.put(id, "").is_ok() {
        kept += 1;
        id += 65_535;
        assert!(kept < 4, "jumps aren't counted");
    }
    assert!(SPAN_BYTES * c.spans.len() <= 1 << 20);

    let mut c = Cache {
        limit: 64,
        ..Cache::new()
    };
    let strays = (0..100u64)
        .take_while(|i| c.put(u64::MAX - i, "").is_ok())
        .count();
    assert_eq!(strays, 8);
}

#[test]
fn a_bad_ring_index_is_skipped_and_counted() {
    let xml = [
        row(5, 1, "10.0", 0, 0),
        row(5, 1, "30.0", 0, 1),
        row(5, 1, "99.0", 0, 2),
        "<row><event-time>5</event-time><uint32>1</uint32><fixed-decimal>99</fixed-decimal>\
         <uint64>7</uint64><uint32>0</uint32><uint32>x</uint32></row>\n"
            .to_string(),
    ]
    .concat();
    let b = bins(xml.as_bytes(), &info(), 100).unwrap();
    assert_eq!(b.bad_ring_rows, 2);
    assert_eq!(get(&b, 0, 1), Some((20.0, 1, 0)));
}

#[test]
fn broken_input_is_an_error() {
    let bad = |xml: &str| Rows::new(xml.as_bytes()).next_row().is_err();
    assert!(bad("<row><a id=\"1\">open</row>"));
    assert!(bad("<row><a id=\"1\">x &bogus; y</a></row>"));
    assert!(bad("<row><a id=\"x\">1</a></row>"));
    let long = format!("<row>{}", "x".repeat(ROW_MAX + 10));
    assert!(bad(&long));
    assert!(counters("<row><a>1</a></row>".as_bytes()).is_err());
    assert!(bins("".as_bytes(), &[], 0).is_err());
}

#[test]
fn the_row_limit_holds_for_any_reader_buffer() {
    let row = |n: usize| format!("<row><a>{}</a></row>", "x".repeat(n));
    let first = |xml: &str, cap: usize| {
        let buffered = std::io::BufReader::with_capacity(cap, xml.as_bytes());
        Rows::new(buffered).next_row().is_ok()
    };
    let over = row(130_000 - "<row><a></a></row>".len());
    let under = row(ROW_MAX - 100);
    for cap in [4096, 1 << 20] {
        assert!(!first(&over, cap), "130 KB row, {cap} byte buffer");
        assert!(first(&under, cap), "65.4 KB row, {cap} byte buffer");
    }
    assert!(!Rows::new(over.as_bytes()).next_row().is_ok());
}

#[test]
fn memory_stays_bounded_on_a_long_export() {
    let n = 150_000u64;
    let text: String = (0..n)
        .map(|i| {
            let t = i * 1_000_000;
            format!(
                "<row><event-time id=\"{}\">{t}</event-time><uint32 id=\"{}\">14</uint32>\
                 <fixed-decimal id=\"{}\">1.0</fixed-decimal><uint64>7</uint64>\
                 <uint32>{i}</uint32><uint32>0</uint32></row>\n",
                3 * i,
                3 * i + 1,
                3 * i + 2
            )
        })
        .collect();
    let mut rows = Rows::new(text.as_bytes());
    let mut value_bytes = 0;
    while let Some(r) = rows.next_row().unwrap() {
        assert!(rows.buf.len() <= 2 * ROW_MAX);
        value_bytes += r[..3]
            .iter()
            .map(|c| c.as_ref().unwrap().len())
            .sum::<usize>();
    }
    assert_eq!(rows.cache.text.len(), value_bytes);
    let b = bins(text.as_bytes(), &info(), 1_000_000_000).unwrap();
    assert_eq!(b.bins.iter().map(|x| x.samples).sum::<u64>(), n);
    assert!(b.bins.iter().all(|x| x.incomplete == x.samples));
}

#[test]
fn the_toc_start_date_reads_as_unix_time() {
    let toc = "<run><info><summary><start-date>2026-10-06T22:17:54.422-04:00</start-date>";
    assert_eq!(start_unix_ns(toc).unwrap(), 1_791_339_474_422_000_000);
    assert_eq!(parse_date("1970-01-01T00:00:00Z"), Some(0));
    assert_eq!(
        parse_date("2000-03-01T00:00:00.5+01:00"),
        Some(951_865_200_500_000_000)
    );
    for bad in [
        "2026-10-06",
        "2026/10/06T00:00:00Z",
        "2026-13-01T00:00:00Z",
        "2026-10-06T24:00:00Z",
        "2026-10-06T00:00:00.Z",
        "2026-10-06T00:00:00+0400",
        "1969-12-31T23:59:59Z",
        "+999-10-06T00:00:00Z",
    ] {
        assert_eq!(parse_date(bad), None, "{bad}");
    }
    assert!(start_unix_ns("<run></run>").is_err());
}

fn info_xml(id: u32, rings: &str) -> String {
    format!(
        "<row><event-time>0</event-time><uint32>{id}</uint32><gpu-counter-name>N</gpu-counter-name>\
         <uint64>1</uint64><uint64>7</uint64><string>d</string><uint32>0</uint32>\
         <string>Value</string>{rings}<boolean>0</boolean><uint32>1</uint32></row>\n"
    )
}

fn raw_value_row(accel: &str, sample: &str, ring: &str) -> String {
    format!(
        "<row><event-time>5</event-time><uint32>1</uint32><fixed-decimal>10.0</fixed-decimal>\
         {accel}{sample}{ring}</row>\n"
    )
}

#[test]
fn an_export_cut_inside_a_row_is_refused() {
    let whole = row(5, 1, "10.0", 0, 0);
    let after = |tail: &str| format!("{whole}{tail}");
    for (xml, n) in [
        (after("<row><event-time>123"), 2),
        (after("<row"), 2),
        (after("<"), 2),
        ("<row><event-time>1".to_string(), 1),
    ] {
        let e = format!("{:#}", bins(xml.as_bytes(), &info(), 100).unwrap_err());
        assert!(e.contains(&format!("ends inside row {n}")), "{e}");
    }
    let e = format!("{:#}", counters("<row><uint32>1".as_bytes()).unwrap_err());
    assert!(e.contains("ends inside row 1"), "{e}");
    assert!(bins(whole.as_bytes(), &info(), 100).is_ok());
}

#[test]
fn a_counter_table_with_a_bad_ring_count_is_refused() {
    let ok = counters(info_xml(3, "<uint32>8</uint32>").as_bytes()).unwrap();
    assert_eq!(ok[0].rings, 8);
    for rings in [
        "<uint32>0</uint32>",
        "<uint32>x</uint32>",
        "<sentinel/>",
        "<uint32 ref=\"99\"/>",
    ] {
        let e = format!("{:#}", counters(info_xml(3, rings).as_bytes()).unwrap_err());
        assert!(
            e.contains("counter 3 has no usable ring buffer count"),
            "{rings}: {e}"
        );
    }
}

#[test]
fn a_counter_table_with_no_rows_is_refused() {
    let e = format!(
        "{:#}",
        counters("<trace-query-result></trace-query-result>".as_bytes()).unwrap_err()
    );
    assert!(e.contains("no counters"), "{e}");
}

#[test]
fn a_value_row_with_invalid_ring_columns_is_skipped_not_defaulted() {
    let (a, s, r) = (
        "<uint64>7</uint64>",
        "<uint32>0</uint32>",
        "<uint32>0</uint32>",
    );
    let xml = [
        raw_value_row(a, s, r),
        raw_value_row("<uint64>x</uint64>", s, r),
        raw_value_row("<sentinel/>", s, r),
        raw_value_row(a, "<uint32>x</uint32>", r),
        raw_value_row(a, "<sentinel/>", r),
        raw_value_row(a, s, "<sentinel/>"),
        format!(
            "<row><event-time>5</event-time><uint32>1</uint32><fixed-decimal>10.0</fixed-decimal>\
             {a}{s}</row>\n"
        ),
    ]
    .concat();
    let b = bins(xml.as_bytes(), &info(), 100).unwrap();
    assert_eq!(
        (b.skipped_rows, b.duplicate_rows, b.bad_ring_rows),
        (6, 0, 0)
    );
    assert_eq!(get(&b, 0, 1), Some((10.0, 1, 1)));
}

#[test]
fn an_entity_for_nul_is_refused_in_a_value() {
    let xml = "<row><event-time>5</event-time><uint32>1</uint32>\
               <fixed-decimal>1&#0;</fixed-decimal></row>\n";
    let e = format!("{:#}", bins(xml.as_bytes(), &info(), 100).unwrap_err());
    assert!(e.contains("unknown entity &#0;"), "{e}");
}

#[test]
fn a_counter_with_an_unreadable_weighted_flag_is_refused() {
    let bad =
        info_xml(3, "<uint32>8</uint32>").replace("<boolean>0</boolean>", "<boolean>x</boolean>");
    let e = format!("{:#}", counters(bad.as_bytes()).unwrap_err());
    assert!(e.contains("counter 3 has an unreadable weighted"), "{e}");
}

fn reading(t: u64, id: u32, sample: u64, ring: u32) -> Reading {
    Reading {
        t,
        id,
        v: 1.0,
        accel: 7,
        sample,
        ring,
    }
}

#[test]
fn a_finished_sample_keeps_one_bit_and_no_open_entry() {
    let cs = info();
    let mut b = Binner::new(&cs, 100).unwrap();
    for sample in 0..10_000u64 {
        for ring in 0..2 {
            b.add(reading(sample, 1, sample, ring)).unwrap();
        }
    }
    assert!(b.open.is_empty() && b.finished.stray.is_empty());
    assert_eq!(b.finished.dense[&(1, 7)].len(), 10_000usize.div_ceil(64));
    let done = b.finish(0, 0);
    assert_eq!(done.bins.iter().map(|x| x.samples).sum::<u64>(), 10_000);
}

#[test]
fn a_far_sample_index_goes_to_the_stray_set_and_reads_back() {
    let cs = info();
    let mut b = Binner::new(&cs, 100).unwrap();
    let far = u64::MAX - 5;
    b.add(reading(0, 1, far, 0)).unwrap();
    b.add(reading(0, 1, far, 1)).unwrap();
    assert_eq!((b.finished.stray.len(), b.finished.dense.len()), (1, 1));
    b.add(reading(10, 1, far, 1)).unwrap();
    b.add(reading(5_000_000_000, 1, far, 0)).unwrap();
    let done = b.finish(0, 0);
    assert_eq!((done.duplicate_rows, done.reused_index_rows), (2, 0));
    assert_eq!(done.bins.iter().map(|x| x.samples).sum::<u64>(), 1);
}

fn shuffled(mut v: Vec<Reading>, seed: u64) -> Vec<Reading> {
    let mut x = seed;
    for i in (1..v.len()).rev() {
        x = x
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        v.swap(i, (x >> 33) as usize % (i + 1));
    }
    v
}

#[test]
fn a_shuffled_capture_bins_as_its_sorted_order_does() {
    let cs = info();
    let mut sorted = Vec::new();
    for sample in 0..300u64 {
        for ring in 0..2 {
            for id in [1, 14] {
                let t = sample * 7_000_000 + u64::from(ring) * 300 + u64::from(id);
                let v = (sample * 3 + u64::from(ring) + u64::from(id)) as f64;
                sorted.push(Reading {
                    v,
                    ..reading(t, id, sample, ring)
                });
            }
        }
    }
    sorted.push(sorted[0].clone());
    sorted.push(sorted[sorted.len() - 2].clone());
    sorted.sort_by_key(|r| r.t);
    let run = |rows: Vec<Reading>| {
        let mut b = Binner::new(&cs, 50_000_000).unwrap();
        rows.into_iter().for_each(|r| b.add(r).unwrap());
        b.finish(0, 0)
    };
    let reference = run(sorted.clone());
    assert_eq!(reference.duplicate_rows, 2);
    assert_eq!(reference.reused_index_rows, 0);
    for seed in 1..=5 {
        let got = run(shuffled(sorted.clone(), seed));
        assert_eq!(got.bins.len(), reference.bins.len());
        for (a, b) in got.bins.iter().zip(&reference.bins) {
            assert_eq!(
                (a.start_ns, a.counter, a.samples),
                (b.start_ns, b.counter, b.samples)
            );
            assert_eq!((a.incomplete, a.rows), (b.incomplete, b.rows));
            assert!((a.mean - b.mean).abs() < 1e-9);
        }
        assert_eq!(got.duplicate_rows, reference.duplicate_rows);
    }
}

#[test]
fn a_value_for_a_counter_with_no_definition_names_the_counter() {
    let e = format!(
        "{:#}",
        bins(row(1_000, 99, "5.0", 1, 0).as_bytes(), &info(), 100_000_000).unwrap_err()
    );
    assert!(
        e.contains("counter 99 has no definition in the counter table"),
        "{e}"
    );
    let e = format!(
        "{:#}",
        bins(row(1, 1, "5.0", 1, 0).as_bytes(), &[], 1).unwrap_err()
    );
    assert!(e.contains("counter 1 has no definition"), "{e}");
}

#[test]
fn thirty_two_rings_read_and_thirty_three_are_refused() {
    let at = |rings: u32| info_xml(1, &format!("<uint32>{rings}</uint32>"));
    let ok = counters(at(32).as_bytes()).unwrap();
    assert!(bins(row(1_000, 1, "5.0", 1, 31).as_bytes(), &ok, 100_000_000).is_ok());
    let big = counters(at(33).as_bytes()).unwrap();
    let e = format!(
        "{:#}",
        bins(row(1, 1, "5.0", 1, 32).as_bytes(), &big, 1).unwrap_err()
    );
    assert!(
        e.contains("counter 1 has 33 rings; at most 32 are read"),
        "{e}"
    );
}

#[test]
fn two_accelerators_are_refused_before_they_are_averaged() {
    let other = row(1_000, 14, "90.0", 1, 0).replace("<uint64>7</uint64>", "<uint64>8</uint64>");
    let export = row(1_000, 14, "10.0", 1, 0) + &other;
    let e = format!(
        "{:#}",
        bins(export.as_bytes(), &info(), 100_000_000).unwrap_err()
    );
    assert!(e.contains("the capture has 2 accelerators"), "{e}");
}

#[test]
fn a_day_past_the_months_end_is_refused() {
    for bad in [
        "2026-02-29T00:00:00Z",
        "2026-02-31T00:00:00Z",
        "1900-02-29T00:00:00Z",
        "2026-04-31T00:00:00Z",
        "2026-06-31T00:00:00Z",
        "2026-09-31T00:00:00Z",
        "2026-11-31T00:00:00Z",
        "2026-01-32T00:00:00Z",
        "2026-01-00T00:00:00Z",
    ] {
        assert_eq!(parse_date(bad), None, "{bad}");
    }
    for good in [
        "2024-02-29T00:00:00Z",
        "2000-02-29T00:00:00Z",
        "2026-02-28T00:00:00Z",
        "2026-01-31T00:00:00Z",
        "2026-04-30T00:00:00Z",
    ] {
        assert!(parse_date(good).is_some(), "{good}");
    }
}

#[test]
fn a_zero_interval_is_refused() {
    let e = format!(
        "{:#}",
        bins(row(1, 1, "5.0", 1, 0).as_bytes(), &info(), 0).unwrap_err()
    );
    assert!(e.contains("a bin interval of 0"), "{e}");
}

#[test]
fn a_counter_id_defined_twice_is_refused_naming_it() {
    let table = info_xml(3, "<uint32>2</uint32>") + &info_xml(3, "<uint32>2</uint32>");
    let e = format!("{:#}", counters(table.as_bytes()).unwrap_err());
    assert!(e.contains("counter id 3 is defined twice"), "{e}");
}

#[test]
fn two_counters_may_share_a_name() {
    let ids =
        |a: u32, b: u32| info_xml(a, "<uint32>2</uint32>") + &info_xml(b, "<uint32>2</uint32>");
    assert_eq!(counters(ids(3, 4).as_bytes()).unwrap().len(), 2);
}

#[test]
fn an_export_id_defined_twice_is_refused() {
    let export = "<row><event-time id=\"5\">1</event-time><uint32 id=\"5\">1</uint32></row>";
    let e = format!("{:#}", Rows::new(export.as_bytes()).next_row().unwrap_err());
    assert!(e.contains("the export defines id=5 twice"), "{e}");
}

#[test]
fn the_real_info_table_shares_a_name_between_counters_6_and_7() {
    let table = counters(M1_ULTRA_INFO.as_bytes()).unwrap();
    let name = |id: u32| table.iter().find(|c| c.id == id).map(|c| c.name.as_str());
    assert_eq!(name(6), Some("Texture Write Utilization"));
    assert_eq!(name(7), name(6));
}

#[test]
fn a_counter_with_no_readable_type_is_refused_naming_it_and_the_field() {
    let real = M1_ULTRA_INFO;
    let cell = r#"<string id="51" fmt="Value">Value</string>"#;
    assert!(real.contains(cell));
    for broken in [
        "<string ref=\"9999\"/>",
        "<string id=\"51\" fmt=\"\"></string>",
        "<sentinel/>",
    ] {
        let e = counters(real.replace(cell, broken).as_bytes())
            .unwrap_err()
            .to_string();
        assert!(
            e.contains("counter 14 has no readable type"),
            "{broken}: {e}"
        );
    }
}

#[test]
fn a_named_type_the_readers_do_not_combine_is_kind_other() {
    let real = M1_ULTRA_INFO;
    let other = real.replace(
        r#"<string id="51" fmt="Value">Value</string>"#,
        r#"<string id="51" fmt="Count">Count</string>"#,
    );
    let table = counters(other.as_bytes()).unwrap();
    assert_eq!(table.iter().find(|c| c.id == 14).unwrap().kind, Kind::Other);
}

#[test]
fn a_typed_table_refuses_a_row_cut_short_naming_the_counter_and_field() {
    let real = M1_ULTRA_INFO;
    let full = r#"<string id="50" fmt="Measures how much memory, in gigabytes per second, are read by the GPU from a memory external to the GPU (potentially main memory).">Measures how much memory, in gigabytes per second, are read by the GPU from a memory external to the GPU (potentially main memory).</string><uint32 ref="2"/><string id="51" fmt="Value">Value</string><uint32 ref="8"/><boolean id="52" fmt="No">0</boolean><uint32 ref="10"/></row>"#;
    assert!(real.contains(full));
    for (cut, field) in [
        (
            r#"<string id="50" fmt="x">x</string><uint32 ref="2"/></row>"#,
            "type",
        ),
        (
            r#"<string id="50" fmt="x">x</string><uint32 ref="2"/><string id="51" fmt="Value">Value</string></row>"#,
            "ring buffer count",
        ),
    ] {
        let e = counters(real.replace(full, cut).as_bytes())
            .unwrap_err()
            .to_string();
        assert!(e.contains("counter 14 has no"), "{e}");
        assert!(e.contains(field), "{e}");
    }
}

const LIMITER: &str = include_str!("../testdata/m4max_limiter_values.xml");

fn m4_counters() -> Vec<Counter> {
    counters(include_str!("../testdata/m4max_counter_info.xml").as_bytes()).unwrap()
}

#[test]
fn an_export_past_the_arena_is_cut_and_the_bins_before_it_are_kept() {
    let c = m4_counters();
    let whole = bins_within(LIMITER.as_bytes(), &c, 100_000_000, ARENA_MAX).unwrap();
    let cut = bins_within(LIMITER.as_bytes(), &c, 100_000_000, 4096).unwrap();
    assert_eq!(whole.cut_at_ns, None);
    assert_eq!(cut.cut_at_ns, Some(915_918_750));
    assert_eq!(cut.rows_left_out, 375);
    assert_eq!(cut.value_rows() + cut.rows_left_out, whole.value_rows());
    assert_eq!(cut.missed_refs, 0);
    let before = |b: &Binned| {
        let early = |x: &&Bin| x.start_ns < 900_000_000;
        b.bins.iter().filter(early).cloned().collect::<Vec<_>>()
    };
    assert_eq!(before(&cut), before(&whole));
    assert!(!before(&cut).is_empty());
    assert!(whole.bins.iter().any(|b| b.start_ns == 900_000_000));
    assert!(cut.bins.iter().all(|b| b.start_ns < 900_000_000));
}

#[test]
fn an_export_past_the_arena_at_its_first_row_still_fails() {
    let e = bins_within(LIMITER.as_bytes(), &m4_counters(), 100_000_000, 16).unwrap_err();
    assert!(e.to_string().ends_with("MiB of distinct values"));
}

#[test]
fn a_bin_the_cut_crosses_is_dropped_even_when_nearly_whole() {
    let xml: String = (0..200u64)
        .map(|i| {
            format!(
                "<row><event-time>{i}</event-time><uint32>1</uint32>\
                 <fixed-decimal id=\"{i}\">{i:03}</fixed-decimal><uint64>7</uint64>\
                 <uint32>{i}</uint32><uint32>0</uint32></row>\n"
            )
        })
        .collect();
    let whole = bins_within(xml.as_bytes(), &info(), 100, ARENA_MAX).unwrap();
    let cut = bins_within(xml.as_bytes(), &info(), 100, 98 * 11).unwrap();
    assert_eq!(cut.cut_at_ns, Some(97));
    assert!(get(&whole, 0, 1).is_some());
    assert!(cut.bins.is_empty());
}
