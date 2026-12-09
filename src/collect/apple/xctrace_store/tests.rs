use super::*;
use crate::collect::apple::xctrace_parse::Kind;
use std::io::Write as _;

const FIXTURE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/src/collect/apple/testdata/m1ultra_store.trace"
);
const FIXTURE_XML: &str = include_str!("../testdata/m1ultra_store_values.xml");

#[test]
fn fixed_decimals_decode_around_zero() {
    assert_eq!(fixed(FIXED_ZERO), 0.0);
    assert_eq!(fixed(0x8000_000a_dd5e_0741), 46.663_599_938);
    assert_eq!(fixed(0x7fff_ffff_fff3_9aea), -0.000_812_309);
}

#[test]
fn the_recorded_store_reads_as_its_export_does() {
    let trace = Path::new(FIXTURE);
    let cs = counters(trace).unwrap();
    assert_eq!(cs.len(), 17);
    let f32 = cs.iter().find(|c| c.name == "F32 Utilization").unwrap();
    assert_eq!(
        (f32.id, f32.kind, f32.rings, f32.weighted),
        (1, Kind::Percentage, 8, true)
    );
    let read_bw = cs.iter().find(|c| c.name == "GPU Read Bandwidth").unwrap();
    assert_eq!(
        (read_bw.id, read_bw.kind, read_bw.weighted),
        (14, Kind::Value, false)
    );
    // time-info row 0, u64 at byte 40: 0x98ef6864009a78ff - i64::MAX = this ns.
    assert_eq!(start_unix_ns(trace).unwrap(), 1_796_769_555_060_259_072);
    let store = bins(trace, &cs, 100_000_000).unwrap();
    assert_eq!(
        (
            store.skipped_rows,
            store.duplicate_rows,
            store.bad_ring_rows,
            store.missed_refs
        ),
        (0, 0, 0, 0)
    );
    assert_eq!(store.bins.len(), 17);
    let get = |id: u32| store.bins.iter().find(|b| b.counter == id).unwrap();
    // Fixture rows: 1,632 at 1.041 to 1.042 s; 12 samples x 8 rings = 96 each.
    for b in &store.bins {
        assert_eq!(
            (b.start_ns, b.samples, b.incomplete, b.rows),
            (1_000_000_000, 12, 0, 96)
        );
    }
    // Mean of 12 samples, each the mean of 8 rings, from the fixture rows.
    assert!(
        (get(0).mean - 43.803_405_174_677_09).abs() < 1e-9,
        "{}",
        get(0).mean
    );
    assert!(
        (get(1).mean - 38.779_385_972_552_085).abs() < 1e-9,
        "{}",
        get(1).mean
    );
    assert_eq!(get(2).mean, 0.0);
    // Counter 14 is a Value: the 8 rings sum, then the 12 samples average.
    assert!((get(14).mean - 0.006_151_707_416_666_667).abs() < 1e-9);
    let export =
        super::super::xctrace_parse::bins(FIXTURE_XML.as_bytes(), &cs, 100_000_000).unwrap();
    assert_eq!(export.bins.len(), store.bins.len());
    for (a, b) in store.bins.iter().zip(&export.bins) {
        assert_eq!(
            (a.start_ns, a.counter, a.samples, a.incomplete, a.rows),
            (b.start_ns, b.counter, b.samples, b.incomplete, b.rows)
        );
        assert!((a.mean - b.mean).abs() < 1e-9, "{a:?} vs {b:?}");
    }
    let from_export = super::super::xctrace_parse::counters(
        include_str!("../testdata/m1ultra_counter_info.xml").as_bytes(),
    )
    .unwrap();
    assert_eq!(cs, from_export);
}

struct Fake {
    dir: PathBuf,
}

fn zlib(bytes: &[u8]) -> Vec<u8> {
    let mut e = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    e.write_all(bytes).unwrap();
    e.finish().unwrap()
}

fn header(row: u32, magic: [u8; 4], version: u32) -> Vec<u8> {
    let mut h = vec![0u8; DATA_START];
    h[..4].copy_from_slice(&magic);
    h[4..8].copy_from_slice(&version.to_le_bytes());
    h[8..12].copy_from_slice(&40u32.to_le_bytes());
    h[12..16].copy_from_slice(&(DATA_START as u32).to_le_bytes());
    h[16..20].copy_from_slice(&row.to_le_bytes());
    h
}

fn schema_xml(name: &str, columns: &[(&str, &str)]) -> String {
    let cols: String = columns
        .iter()
        .map(|(m, t)| {
            format!("<column mnemonic=\"{m}\" engineeringName=\"x\" engineeringType=\"{t}\"/>")
        })
        .collect();
    format!("<?xml version=\"1.0\"?><schema name=\"{name}\" topology=\"XRT64_CC32_R_TypeID\">{cols}</schema>")
}

fn value_row(t: u64, id: u32, scaled: i64, accel: u64, sample: u32, ring: u32) -> Vec<u8> {
    let mut r = Vec::with_capacity(VALUE_ROW);
    r.extend_from_slice(&t.to_le_bytes());
    r.extend_from_slice(&[0u8; 8]);
    r.extend_from_slice(&id.to_le_bytes());
    let raw = (i128::from(scaled) + i128::from(i64::MAX)) as u64;
    r.extend_from_slice(&raw.to_le_bytes());
    r.extend_from_slice(&accel.to_le_bytes());
    r.extend_from_slice(&sample.to_le_bytes());
    r.extend_from_slice(&ring.to_le_bytes());
    r
}

fn info_row(id: u32, name: u32, kind: u32, rings: u32, weighted: u32) -> Vec<u8> {
    let mut r = vec![0u8; INFO_ROW];
    r[16..20].copy_from_slice(&id.to_le_bytes());
    r[20..24].copy_from_slice(&name.to_le_bytes());
    r[24..32].copy_from_slice(&100u64.to_le_bytes());
    r[32..40].copy_from_slice(&7u64.to_le_bytes());
    r[40..44].copy_from_slice(&3u32.to_le_bytes());
    r[48..52].copy_from_slice(&kind.to_le_bytes());
    r[52..56].copy_from_slice(&rings.to_le_bytes());
    r[56..60].copy_from_slice(&weighted.to_le_bytes());
    r
}

fn time_row(start_unix_ns: i128) -> Vec<u8> {
    let mut r = vec![0u8; TIME_ROW];
    r[32..36].copy_from_slice(&3u32.to_le_bytes());
    r[36..40].copy_from_slice(&125u32.to_le_bytes());
    let raw = (start_unix_ns + i128::from(i64::MAX)) as u64;
    r[40..48].copy_from_slice(&raw.to_le_bytes());
    r
}

impl Fake {
    fn new(name: &str) -> Fake {
        let dir = std::env::temp_dir().join(format!(
            "diescope-store-test-{}-{name}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(dir.join("corespace/run1/core/stores")).unwrap();
        std::fs::create_dir_all(dir.join("corespace/run1/core/uniquing")).unwrap();
        let f = Fake { dir };
        f.strings(&[
            "",
            "F32 Utilization",
            "Percentage",
            "Value",
            "GPU Read Bandwidth",
        ]);
        f
    }

    fn strings(&self, items: &[&str]) {
        let body: String = items
            .iter()
            .map(|s| format!("<string>{s}</string>"))
            .collect();
        let plist =
            format!("<?xml version=\"1.0\"?><plist version=\"1.0\"><array>{body}</array></plist>");
        std::fs::write(
            self.dir.join("corespace/run1/core/uniquing/strings"),
            zlib(plist.as_bytes()),
        )
        .unwrap();
    }

    fn store(&self, n: u32, schema: &str, header: &[u8], rows: &[Vec<u8>]) {
        let d = self
            .dir
            .join(format!("corespace/run1/core/stores/indexed-store-{n}"));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("schema.xml"), zlib(schema.as_bytes())).unwrap();
        let mut bytes = header.to_vec();
        for r in rows {
            bytes.extend_from_slice(r);
        }
        std::fs::write(d.join("bulkstore"), zlib(&bytes)).unwrap();
    }

    fn usual(&self, rows: &[Vec<u8>]) {
        self.store(
            1,
            &schema_xml("gpu-counter-info", INFO_COLUMNS),
            &header(INFO_ROW as u32, MAGIC, VERSION),
            &[info_row(1, 1, 2, 1, 1), info_row(14, 4, 3, 8, 0)],
        );
        self.store(
            2,
            &schema_xml("time-info", TIME_COLUMNS),
            &header(TIME_ROW as u32, MAGIC, VERSION),
            &[time_row(1_700_000_000_000_000_000)],
        );
        self.store(
            3,
            &schema_xml("gpu-counter-value", VALUE_COLUMNS),
            &header(VALUE_ROW as u32, MAGIC, VERSION),
            rows,
        );
    }

    fn read(&self) -> Result<Binned> {
        let cs = counters(&self.dir)?;
        bins(&self.dir, &cs, 100_000_000)
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn err<T: std::fmt::Debug>(r: Result<T>) -> String {
    format!("{:#}", r.unwrap_err())
}

#[test]
fn a_synthetic_store_reads_rings_and_kinds_as_the_export_reader_does() {
    let f = Fake::new("usual");
    let mut rows = vec![
        value_row(1_000, 1, 10_000_000_000, 7, 0, 0),
        value_row(40_000, 1, 90_000_000_000, 7, 1, 0),
        value_row(100_000_000, 1, 50_000_000_000, 7, 2, 0),
    ];
    for ring in 0..8 {
        rows.push(value_row(
            1_000 + ring,
            14,
            1_500_000_000,
            7,
            0,
            ring as u32,
        ));
    }
    for ring in 0..3 {
        rows.push(value_row(
            40_000 + ring,
            14,
            2_000_000_000,
            7,
            1,
            ring as u32,
        ));
    }
    rows.push(vec![0u8; VALUE_ROW]);
    f.usual(&rows);
    let b = f.read().unwrap();
    let get = |start: u64, id: u32| {
        b.bins
            .iter()
            .find(|x| x.start_ns == start && x.counter == id)
            .unwrap()
    };
    assert_eq!(
        (get(0, 1).mean, get(0, 1).samples, get(0, 1).rows),
        (50.0, 2, 2)
    );
    assert_eq!(
        (get(100_000_000, 1).mean, get(100_000_000, 1).samples),
        (50.0, 1)
    );
    assert_eq!(
        (
            get(0, 14).mean,
            get(0, 14).samples,
            get(0, 14).incomplete,
            get(0, 14).rows
        ),
        ((12.0 + 6.0) / 2.0, 2, 1, 11)
    );
    assert_eq!(
        (b.skipped_rows, b.duplicate_rows, b.bad_ring_rows),
        (0, 0, 0)
    );
    assert_eq!(start_unix_ns(&f.dir).unwrap(), 1_700_000_000_000_000_000);
}

#[test]
fn a_duplicate_row_after_a_complete_sample_is_a_duplicate() {
    let f = Fake::new("dup");
    let mut rows = vec![
        value_row(1_000, 1, 100_000_000_000, 7, 1, 0),
        value_row(1_000, 1, 100_000_000_000, 7, 1, 0),
        value_row(40_000, 1, 0, 7, 2, 0),
    ];
    for ring in 0..8 {
        rows.push(value_row(
            1_000 + ring,
            14,
            1_000_000_000,
            7,
            0,
            ring as u32,
        ));
    }
    rows.push(value_row(50_000_000, 14, 1_000_000_000, 7, 0, 3));
    f.usual(&rows);
    let b = f.read().unwrap();
    let get = |id: u32| b.bins.iter().find(|x| x.counter == id).unwrap();
    assert_eq!((get(1).mean, get(1).samples, get(1).rows), (50.0, 2, 2));
    assert_eq!(
        (
            get(14).mean,
            get(14).samples,
            get(14).incomplete,
            get(14).rows
        ),
        (8.0, 1, 0, 8)
    );
    assert_eq!(b.duplicate_rows, 2);
}

#[test]
fn a_store_with_another_layout_is_refused() {
    let f = Fake::new("magic");
    f.usual(&[]);
    f.store(
        3,
        &schema_xml("gpu-counter-value", VALUE_COLUMNS),
        &header(VALUE_ROW as u32, [1, 2, 3, 4], VERSION),
        &[],
    );
    assert!(err(f.read()).contains("doesn't start as a store does"));
    f.store(
        3,
        &schema_xml("gpu-counter-value", VALUE_COLUMNS),
        &header(VALUE_ROW as u32, MAGIC, 4),
        &[],
    );
    assert!(err(f.read()).contains("isn't the layout this reads"));
    f.store(
        3,
        &schema_xml("gpu-counter-value", VALUE_COLUMNS),
        &header(48, MAGIC, VERSION),
        &[],
    );
    assert!(err(f.read()).contains("48 bytes each"));
    let mut swapped = VALUE_COLUMNS.to_vec();
    swapped.swap(4, 5);
    f.store(
        3,
        &schema_xml("gpu-counter-value", &swapped),
        &header(VALUE_ROW as u32, MAGIC, VERSION),
        &[],
    );
    let e = err(f.read());
    assert!(e.contains("columns aren't the ones this reads"), "{e}");
    let mut retyped = VALUE_COLUMNS.to_vec();
    retyped[2] = ("value", "XRPrototypeValueTypeID");
    f.store(
        3,
        &schema_xml("gpu-counter-value", &retyped),
        &header(VALUE_ROW as u32, MAGIC, VERSION),
        &[],
    );
    assert!(err(f.read()).contains("columns aren't the ones this reads"));
    let d = f.dir.join("corespace/run1/core/stores/indexed-store-3");
    std::fs::write(
        d.join("schema.xml"),
        zlib(schema_xml("gpu-counter-value", VALUE_COLUMNS).as_bytes()),
    )
    .unwrap();
    std::fs::write(d.join("bulkstore"), b"not a zlib stream").unwrap();
    assert!(f.read().is_err());
    let whole = zlib(
        &[
            header(VALUE_ROW as u32, MAGIC, VERSION),
            value_row(1, 1, 0, 7, 0, 0),
        ]
        .concat(),
    );
    std::fs::write(d.join("bulkstore"), &whole[..whole.len() / 2]).unwrap();
    assert!(f.read().is_err());
    let mut short = header(VALUE_ROW as u32, MAGIC, VERSION);
    short.extend_from_slice(&value_row(1, 1, 0, 7, 0, 0)[..20]);
    std::fs::write(d.join("bulkstore"), zlib(&short)).unwrap();
    assert!(err(f.read()).contains("ends inside a row"));
    std::fs::remove_dir_all(&d).unwrap();
    assert!(err(f.read()).contains("0 gpu-counter-value stores"));
}

#[test]
fn info_and_time_stores_are_checked_too() {
    let f = Fake::new("info");
    f.usual(&[]);
    f.store(
        1,
        &schema_xml("gpu-counter-info", INFO_COLUMNS),
        &header(INFO_ROW as u32, MAGIC, VERSION),
        &[info_row(1, 99, 2, 1, 1)],
    );
    let e = err(counters(&f.dir));
    assert!(e.contains("indexed-store-1/bulkstore"), "{e}");
    assert!(
        e.contains("the name column holds string 99, past the table's 5"),
        "{e}"
    );
    f.store(
        1,
        &schema_xml("gpu-counter-info", INFO_COLUMNS),
        &header(INFO_ROW as u32, MAGIC, VERSION),
        &[],
    );
    assert!(err(counters(&f.dir)).contains("hold no counters"));
    f.store(
        2,
        &schema_xml("time-info", TIME_COLUMNS),
        &header(TIME_ROW as u32, MAGIC, VERSION),
        &[time_row(1), time_row(2)],
    );
    assert!(err(start_unix_ns(&f.dir)).contains("2 rows, not one"));
    f.store(
        2,
        &schema_xml("time-info", TIME_COLUMNS),
        &header(TIME_ROW as u32, MAGIC, VERSION),
        &[time_row(-5)],
    );
    assert!(err(start_unix_ns(&f.dir)).contains("isn't a Unix time"));
    let f2 = Fake::new("strings");
    f2.usual(&[]);
    std::fs::write(
        f2.dir.join("corespace/run1/core/uniquing/strings"),
        zlib(b"<?xml version=\"1.0\"?><plist version=\"1.0\"><dict/></plist>"),
    )
    .unwrap();
    assert!(err(counters(&f2.dir)).contains("isn't an array"));
}

fn xml_value_row(t: u64, id: u32, scaled: i64, sample: u32, ring: u32) -> String {
    format!(
        "<row><event-time>{t}</event-time><uint32>{id}</uint32>\
         <fixed-decimal>{}</fixed-decimal><uint64>7</uint64><uint32>{sample}</uint32>\
         <uint32>{ring}</uint32></row>\n",
        scaled as f64 / 1e9
    )
}

#[test]
fn every_recorded_row_matches_across_the_two_readers() {
    let stores = find_stores(Path::new(FIXTURE), "gpu-counter-value", VALUE_COLUMNS).unwrap();
    let mut from_store = Vec::new();
    rows(&stores[0], VALUE_ROW, |r| {
        let key = (
            u64_at(r, 0),
            u32_at(r, 16),
            u64_at(r, 28),
            u32_at(r, 36),
            u32_at(r, 40),
        );
        from_store.push((key, fixed(u64_at(r, 20))));
        Ok(())
    })
    .unwrap();
    let mut from_export = Vec::new();
    let mut input = super::super::xctrace_parse::Rows::new(FIXTURE_XML.as_bytes());
    while let Some(c) = input.next_row().unwrap() {
        let n = |i: usize| c[i].as_deref().unwrap();
        let key = (
            n(0).parse().unwrap(),
            n(1).parse().unwrap(),
            n(3).parse().unwrap(),
            n(4).parse().unwrap(),
            n(5).parse().unwrap(),
        );
        from_export.push((key, n(2).parse::<f64>().unwrap()));
    }
    from_store.sort_by_key(|r| r.0);
    from_export.sort_by_key(|r| r.0);
    assert_eq!(from_store.len(), from_export.len());
    assert!(from_store.len() > 1_000);
    for (a, b) in from_store.iter().zip(&from_export) {
        assert_eq!(a.0, b.0);
        assert!((a.1 - b.1).abs() < 1e-12, "{a:?} vs {b:?}");
    }
}

#[test]
fn an_unreadable_schema_beside_a_valid_store_is_refused() {
    let f = Fake::new("badschema");
    f.usual(&[]);
    f.store(
        4,
        &schema_xml("gpu-counter-info", INFO_COLUMNS),
        &header(INFO_ROW as u32, MAGIC, VERSION),
        &[info_row(14, 4, 3, 8, 0)],
    );
    let dir = f.dir.join("corespace/run1/core/stores/indexed-store-4");
    std::fs::write(dir.join("schema.xml"), b"not zlib").unwrap();
    let e = err(counters(&f.dir));
    assert!(
        e.contains("indexed-store-4") && e.contains("isn't zlib"),
        "{e}"
    );
    std::fs::remove_file(dir.join("schema.xml")).unwrap();
    let e = err(counters(&f.dir));
    assert!(
        e.contains("indexed-store-4") && e.contains("schema.xml"),
        "{e}"
    );
}

#[test]
fn a_counter_with_no_ring_count_is_refused() {
    let f = Fake::new("zerorings");
    f.usual(&[]);
    f.store(
        1,
        &schema_xml("gpu-counter-info", INFO_COLUMNS),
        &header(INFO_ROW as u32, MAGIC, VERSION),
        &[info_row(1, 1, 2, 0, 1)],
    );
    assert!(err(counters(&f.dir)).contains("counter 1 has no ring buffer count"));
}

#[test]
fn the_value_store_size_is_read_or_refused() {
    let f = Fake::new("size");
    f.usual(&[value_row(1, 1, 1, 7, 0, 0)]);
    let on_disk = std::fs::metadata(
        f.dir
            .join("corespace/run1/core/stores/indexed-store-3/bulkstore"),
    )
    .unwrap()
    .len();
    assert_eq!(value_store_bytes(&f.dir).unwrap(), on_disk);
    let none = Fake::new("nosize");
    assert!(err(value_store_bytes(&none.dir)).contains("0 gpu-counter-value stores"));
}

#[test]
fn a_counter_with_an_unreadable_weighted_flag_is_refused() {
    let f = Fake::new("weighted");
    f.usual(&[]);
    f.store(
        1,
        &schema_xml("gpu-counter-info", INFO_COLUMNS),
        &header(INFO_ROW as u32, MAGIC, VERSION),
        &[info_row(1, 1, 2, 1, 7)],
    );
    assert!(err(counters(&f.dir)).contains("counter 1 has an unreadable weighted"));
}

type Read = (u64, u32, i64, u32, u32);

fn both_ways(name: &str, reads: &[Read]) -> (Binned, Binned) {
    in_orders(name, reads, reads)
}

fn in_orders(name: &str, store_reads: &[Read], export_reads: &[Read]) -> (Binned, Binned) {
    let f = Fake::new(name);
    let reads = store_reads;
    let rows: Vec<_> = reads
        .iter()
        .map(|&(t, id, v, s, r)| value_row(t, id, v, 7, s, r))
        .collect();
    f.usual(&rows);
    let xml: String = export_reads
        .iter()
        .map(|&(t, id, v, s, r)| xml_value_row(t, id, v, s, r))
        .collect();
    let cs = counters(&f.dir).unwrap();
    let store = bins(&f.dir, &cs, 100_000_000).unwrap();
    let export = super::super::xctrace_parse::bins(xml.as_bytes(), &cs, 100_000_000).unwrap();
    (store, export)
}

fn fillers(n: u32) -> Vec<Read> {
    (1..=n)
        .map(|s| (2_000_000_000, 1, 1_000_000_000, s, 0))
        .collect()
}

fn of(b: &Binned, bin_ns: u64, id: u32) -> Option<(f64, u64, u64, u64)> {
    b.bins
        .iter()
        .find(|b| (b.start_ns, b.counter) == (bin_ns, id))
        .map(|b| (b.mean, b.samples, b.incomplete, b.rows))
}

#[test]
fn a_repeated_row_past_4095_other_samples_is_a_duplicate_in_both_readers() {
    let first = (0, 1, 10_000_000_000, 0, 0);
    let mut reads = vec![first];
    reads.extend(fillers(4_095));
    reads.push(first);
    let (store, export) = both_ways("repeat", &reads);
    assert_eq!(store, export);
    assert_eq!(store.duplicate_rows, 1);
    assert_eq!(of(&store, 0, 1), Some((10.0, 1, 0, 1)));
}

#[test]
fn the_rings_of_one_sample_group_across_4095_other_samples_in_both_readers() {
    let mut reads = vec![(0, 14, 1_000_000_000, 3, 0)];
    reads.extend(fillers(4_095));
    reads.extend((1..8).map(|ring| (0, 14, 1_000_000_000, 3, ring)));
    let (store, export) = both_ways("rings", &reads);
    assert_eq!(store, export);
    assert_eq!(of(&store, 0, 14), Some((8.0, 1, 0, 8)));
}

#[test]
fn a_late_ring_past_two_sweep_lengths_groups_in_both_readers() {
    let mut reads = vec![(0, 14, 1_000_000_000, 5, 0)];
    reads.extend(fillers(8_192));
    reads.push((0, 14, 1_000_000_000, 5, 1));
    let (store, export) = both_ways("late", &reads);
    assert_eq!(store, export);
    assert_eq!(of(&store, 0, 14), Some((2.0, 1, 1, 2)));
}

#[test]
fn a_far_row_for_an_open_sample_is_a_reused_index_in_either_order() {
    let near = (0, 14, 1_000_000_000, 3, 0);
    let far = (3_000_000_000, 14, 1_000_000_000, 3, 1);
    for (name, reads, bin) in [
        ("near_first", [near, far], 0),
        ("far_first", [far, near], 3_000_000_000),
    ] {
        let (store, export) = both_ways(name, &reads);
        assert_eq!(store, export);
        assert_eq!((store.reused_index_rows, store.duplicate_rows), (1, 0));
        assert_eq!(store.bins.len(), 1);
        assert_eq!(of(&store, bin, 14), Some((1.0, 1, 1, 1)));
    }
}

#[test]
fn a_far_row_for_a_finished_sample_is_a_duplicate_in_either_order() {
    let near = (0, 1, 10_000_000_000, 5, 0);
    let far = (3_000_000_000, 1, 10_000_000_000, 5, 0);
    for (name, reads, bin) in [
        ("one_near", [near, far], 0),
        ("one_far", [far, near], 3_000_000_000),
    ] {
        let (store, export) = both_ways(name, &reads);
        assert_eq!(store, export);
        assert_eq!((store.reused_index_rows, store.duplicate_rows), (0, 1));
        assert_eq!(of(&store, bin, 1), Some((10.0, 1, 0, 1)));
    }
}

#[test]
fn a_sample_that_straddles_a_ring_block_groups_as_in_time_order() {
    let mut blocks = Vec::new();
    for ring in 0..8u32 {
        for sample in 0..50u32 {
            let t = u64::from(sample) * 5_000_000 + u64::from(ring) * 100;
            blocks.push((t, 14, 1_000_000_000, sample, ring));
        }
    }
    let mut by_time = blocks.clone();
    by_time.sort_by_key(|r| r.0);
    let (store, export) = in_orders("blocks", &blocks, &by_time);
    assert_eq!(store, export);
    assert_eq!((store.duplicate_rows, store.reused_index_rows), (0, 0));
    assert_eq!(of(&store, 0, 14), Some((8.0, 20, 0, 160)));
    assert_eq!(store.bins.iter().map(|b| b.samples).sum::<u64>(), 50);
}

#[test]
fn a_type_index_past_the_strings_names_the_type_column_and_the_store() {
    let f = Fake::new("typeidx");
    f.usual(&[]);
    info_store(&f, 1, &[info_row(1, 1, 99, 1, 1)]);
    let e = err(counters(&f.dir));
    assert!(e.contains("indexed-store-1/bulkstore"), "{e}");
    assert!(
        e.contains("the type column holds string 99, past the table's 5"),
        "{e}"
    );
}

#[test]
fn a_bad_weighted_flag_names_the_store_and_the_counter() {
    let f = Fake::new("weighted");
    f.usual(&[]);
    info_store(&f, 1, &[info_row(1, 1, 2, 1, 5)]);
    let e = err(counters(&f.dir));
    assert!(e.contains("indexed-store-1/bulkstore"), "{e}");
    assert!(
        e.contains("counter 1 has an unreadable weighted-accumulation flag"),
        "{e}"
    );
}

#[test]
fn a_bad_strings_table_names_its_file() {
    let f = Fake::new("badstrings");
    f.usual(&[]);
    let path = f.dir.join("corespace/run1/core/uniquing/strings");
    std::fs::write(
        &path,
        zlib(b"<?xml version=\"1.0\"?><plist><dict/></plist>"),
    )
    .unwrap();
    let e = err(counters(&f.dir));
    assert!(e.contains(&path.display().to_string()), "{e}");
    assert!(e.contains("isn't an array"), "{e}");
    std::fs::write(&path, zlib(&[0xff, 0xfe])).unwrap();
    let e = err(counters(&f.dir));
    assert!(
        e.contains(&path.display().to_string()) && e.contains("UTF-8"),
        "{e}"
    );
}

#[test]
fn a_missing_store_names_the_trace() {
    let f = Fake::new("nostore");
    let at = f.dir.display().to_string();
    assert!(err(counters(&f.dir)).starts_with(&at));
    assert!(err(start_unix_ns(&f.dir)).starts_with(&at));
    assert!(err(bins(&f.dir, &[], 1)).starts_with(&at));
}

#[test]
fn a_schema_that_differs_names_its_file() {
    let f = Fake::new("schemafile");
    f.usual(&[]);
    f.store(
        3,
        &schema_xml("gpu-counter-value", &VALUE_COLUMNS[..5]),
        &header(VALUE_ROW as u32, MAGIC, VERSION),
        &[],
    );
    let e = err(f.read());
    assert!(e.contains("indexed-store-3/schema.xml"), "{e}");
}

#[test]
fn a_value_for_a_counter_with_no_definition_names_the_counter() {
    let f = Fake::new("unknownid");
    f.usual(&[value_row(1_000, 99, 5_000_000_000, 7, 1, 0)]);
    let e = err(f.read());
    assert!(
        e.contains("counter 99 has no definition in the counter table"),
        "{e}"
    );
    assert!(e.contains("indexed-store-3/bulkstore"), "{e}");
}

#[test]
fn thirty_two_rings_read_and_thirty_three_are_refused() {
    let f = Fake::new("rings");
    f.usual(&[]);
    info_store(&f, 1, &[info_row(1, 1, 2, 32, 1)]);
    assert!(f.read().is_ok());
    info_store(&f, 1, &[info_row(1, 1, 2, 33, 1)]);
    let e = err(f.read());
    assert!(
        e.contains("counter 1 has 33 rings; at most 32 are read"),
        "{e}"
    );
    assert!(e.contains("indexed-store-3/bulkstore"), "{e}");
}

#[test]
fn two_accelerators_are_refused_before_they_are_averaged() {
    let f = Fake::new("accels");
    f.usual(&[
        value_row(1_000, 14, 10_000_000_000, 7, 1, 0),
        value_row(1_000, 14, 90_000_000_000, 8, 1, 0),
    ]);
    let e = err(f.read());
    assert!(e.contains("the capture has 2 accelerators"), "{e}");
    assert!(e.contains("indexed-store-3/bulkstore"), "{e}");
}

#[test]
fn a_zero_interval_names_the_store() {
    let f = Fake::new("zerointerval");
    f.usual(&[]);
    let cs = counters(&f.dir).unwrap();
    let e = err(bins(&f.dir, &cs, 0));
    assert!(e.contains("indexed-store-3/bulkstore"), "{e}");
    assert!(e.contains("a bin interval of 0"), "{e}");
}

fn info_store(f: &Fake, n: u32, rows: &[Vec<u8>]) {
    f.store(
        n,
        &schema_xml("gpu-counter-info", INFO_COLUMNS),
        &header(INFO_ROW as u32, MAGIC, VERSION),
        rows,
    );
}

#[test]
fn a_counter_id_defined_in_two_stores_is_refused_naming_it() {
    let f = Fake::new("dupid");
    f.usual(&[]);
    info_store(&f, 1, &[info_row(1, 1, 2, 1, 1)]);
    info_store(&f, 4, &[info_row(1, 4, 3, 8, 0)]);
    let e = err(counters(&f.dir));
    assert!(e.contains("counter id 1 is defined twice"), "{e}");
    assert!(e.contains(&f.dir.display().to_string()), "{e}");
}

#[test]
fn an_empty_info_store_beside_one_with_unique_ids_reads() {
    let f = Fake::new("twoinfo");
    f.usual(&[]);
    info_store(&f, 1, &[]);
    info_store(&f, 4, &[info_row(0, 1, 2, 1, 1), info_row(1, 4, 3, 8, 0)]);
    let ids: Vec<u32> = counters(&f.dir).unwrap().iter().map(|c| c.id).collect();
    assert_eq!(ids, [0, 1]);
}

#[test]
fn more_than_one_value_store_is_refused_by_every_reader_of_it() {
    let f = Fake::new("twovalue");
    f.usual(&[]);
    f.store(
        5,
        &schema_xml("gpu-counter-value", VALUE_COLUMNS),
        &header(VALUE_ROW as u32, MAGIC, VERSION),
        &[],
    );
    assert!(err(value_store_bytes(&f.dir)).contains("has 2 gpu-counter-value stores, not one"));
    assert!(err(f.read()).contains("has 2 gpu-counter-value stores, not one"));
}
