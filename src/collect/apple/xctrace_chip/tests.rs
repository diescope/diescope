use super::*;
use crate::collect::apple::units::{layout_for, layout_in};
use crate::collect::Layout;

const INFO: &str = super::super::xctrace_template::tests::M1_ULTRA_INFO;
const VALUES_HEAD: &str = r##"<?xml version="1.0"?>
<trace-query-result>
<node xpath='/trace-toc[1]/run[1]/data[1]/table[65]'><schema name="gpu-counter-value" documentation="GPU Counter Value"><col><mnemonic>timestamp</mnemonic><name>Timestamp</name><engineering-type>event-time</engineering-type></col><col><mnemonic>counter-id</mnemonic><name>Counter ID</name><engineering-type>uint32</engineering-type></col><col><mnemonic>value</mnemonic><name>Value</name><engineering-type>fixed-decimal</engineering-type></col><col><mnemonic>accelerator-id</mnemonic><name>Accelerator ID</name><engineering-type>uint64</engineering-type></col><col><mnemonic>sample-index</mnemonic><name>Sample ID</name><engineering-type>uint32</engineering-type></col><col><mnemonic>ring-buffer-index</mnemonic><name>Ring Buffer Index</name><engineering-type>uint32</engineering-type></col></schema>"##;
const IDS: [u32; 10] = [0, 1, 2, 3, 6, 7, 13, 14, 15, 16];

fn values() -> &'static str {
    static TEXT: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    TEXT.get_or_init(|| {
        use std::fmt::Write as _;
        let mut out = VALUES_HEAD.to_string();
        for id in IDS {
            for sample in 0..12u64 {
                for ring in 0..8u64 {
                    let at = 1_041_168_208 + sample * 77_167 + ring * 41;
                    let value = if (id, sample) == (0, 0) {
                        "46.614135434".to_string()
                    } else {
                        format!("{}.5", (u64::from(id) * 7 + sample) % 50)
                    };
                    let _ = writeln!(
                        out,
                        "<row><event-time>{at}</event-time><uint32>{id}</uint32>\
                         <fixed-decimal>{value}</fixed-decimal><uint64>4294971672</uint64>\
                         <uint32>{sample}</uint32><uint32>{ring}</uint32></row>"
                    );
                }
            }
        }
        out.push_str("</node></trace-query-result>\n");
        out
    })
}
const TOC: &str = "<run><start-date>2026-12-08T17:39:15.060-05:00</start-date></run>";
const FIRST_ROW: &str = "<row><event-time>1041168208</event-time><uint32>0</uint32>\
    <fixed-decimal>46.614135434</fixed-decimal><uint64>4294971672</uint64>\
    <uint32>0</uint32><uint32>0</uint32></row>\n";

fn read_it(scratch: &Path, export: Export) -> Result<Read> {
    read_capture(scratch, export)
}

fn said() -> Vec<String> {
    crate::collect::SAID.with(|s| s.borrow().clone())
}

struct Dir(std::path::PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let p =
            std::env::temp_dir().join(format!("diescope-chip-{}-{n}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        Dir(p)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Tool {
    calls: Vec<Option<String>>,
    values: String,
}

impl Tool {
    fn new(values: &str) -> Tool {
        Tool {
            calls: Vec::new(),
            values: values.to_string(),
        }
    }

    fn run(&mut self, scratch: &Path) -> impl FnMut(Option<&str>, &Path) -> Result<()> + '_ {
        let _ = scratch;
        move |schema, out| {
            self.calls.push(schema.map(str::to_string));
            let body = match schema {
                None => TOC,
                Some("gpu-counter-info") => INFO,
                Some("gpu-counter-value") => &self.values,
                Some(other) => bail!("no table {other}"),
            };
            std::fs::write(out, body)?;
            Ok(())
        }
    }
}

fn mean_of(read: &Read, name: &str) -> f64 {
    let id = read.counters.iter().find(|c| c.name == name).unwrap().id;
    read.binned
        .bins
        .iter()
        .find(|b| b.counter == id)
        .unwrap()
        .mean
}

#[test]
fn the_export_is_read_for_the_counters_and_the_start() {
    let scratch = Dir::new("export");
    let mut tool = Tool::new(values());
    let read = read_it(&scratch.0, &mut tool.run(&scratch.0)).unwrap();
    assert_eq!(
        tool.calls,
        [
            None,
            Some("gpu-counter-info".to_string()),
            Some("gpu-counter-value".to_string())
        ]
    );
    assert_eq!((read.counters.len(), read.binned.bins.len()), (10, 10));
    assert_eq!(read.binned.value_rows(), 960);
    assert_eq!(read.start_ns, FIXTURE_START / 1_000_000 * 1_000_000);
}

#[test]
fn a_failed_export_is_the_error() {
    let scratch = Dir::new("failed");
    let mut fail = |_: Option<&str>, _: &Path| -> Result<()> { bail!("xctrace is gone") };
    let e = format!("{:#}", read_it(&scratch.0, &mut fail).err().unwrap());
    assert!(e.contains("xctrace is gone"), "{e}");
}

#[test]
fn an_export_that_wrote_nothing_is_an_error_naming_the_file() {
    let scratch = Dir::new("empty");
    let mut quiet = |_: Option<&str>, _: &Path| -> Result<()> { Ok(()) };
    let e = format!("{:#}", read_it(&scratch.0, &mut quiet).err().unwrap());
    assert!(e.contains("no ") && e.contains("info.xml"), "{e}");
}

fn with_rows(rows: &str) -> String {
    values().replace("</node>", &format!("{rows}</node>"))
}

fn export_only(values: &str) -> Result<Read> {
    let scratch = Dir::new("export-only");
    let mut tool = Tool::new(values);
    let read = read_it(&scratch.0, &mut tool.run(&scratch.0));
    read
}

fn ring_rows(counter: u32, index: u32, t: u64, rings: u32) -> String {
    (0..rings)
        .map(|ring| {
            format!(
                "<row><event-time>{t}</event-time><uint32>{counter}</uint32>\
                 <fixed-decimal>10</fixed-decimal><uint64>4294971672</uint64>\
                 <uint32>{index}</uint32><uint32>{ring}</uint32></row>\n"
            )
        })
        .collect()
}

#[test]
fn a_capture_with_a_far_ring_reports_and_notes_it() {
    let dir = Dir::new("far-ring-run");
    let bare = "echo Ctrl-C; trap 'mkdir -p \"${2}\"; exit 0' INT; while :; do sleep 0.05; done";
    let mut chip = with_slots(chip_with(&dir, bare, full_power(), limits(5_000, 5_000)));
    let mut rows = String::new();
    for counter in [1, 2] {
        rows += &ring_rows(counter, 27, 1_400_000_000, 8);
        rows += &ring_rows(counter, 29, 1_600_000_000, 8);
        rows += &ring_rows(counter, 28, 1_500_000_000, 7);
        rows += &ring_rows(counter, 28, 4_500_000_000, 1)
            .replace("<uint32>0</uint32></row>", "<uint32>7</uint32></row>");
    }
    let mut tool = Tool::new(&with_rows(&rows));
    chip.p.export = Box::new(move |schema, out| tool.run(Path::new(""))(schema, out));
    let mut out = Vec::new();
    chip.set(true, false, &mut out).unwrap();
    pause(350);
    chip.set(false, false, &mut out).unwrap();
    assert_eq!(out.len(), 1);
    assert!(out.iter().all(|s| s.end_ns - s.start_ns == 100_000_000));
    let notes = chip.take_notes();
    assert!(
        notes.contains(&"Late rows left out: 2; samples affected: 2".to_string()),
        "{notes:?}"
    );
}

#[test]
fn an_export_with_undefined_references_has_no_chip_numbers() {
    let row = "<row><event-time ref=\"900\"/><uint32>1</uint32><fixed-decimal>1</fixed-decimal>\
        <uint64>4294971708</uint64><uint32>7</uint32><uint32>0</uint32></row>\n";
    let e = format!("{:#}", export_only(&with_rows(row)).err().unwrap());
    assert!(e.contains("referred to 1 values it hadn't defined"), "{e}");
}

fn converted(read: &Read, frac: f64, window: (u64, u64)) -> (Layout, Vec<Slot>, Converted) {
    let names: Vec<String> = read.counters.iter().map(|c| c.name.clone()).collect();
    let none = crate::collect::peaks::without_memory_rows();
    let id = (Some("G13X"), Some("Apple M1 Ultra"), None);
    let (layout, slots) = layout_in(&none, None, &names, id).unwrap();
    let powered = [Powered {
        start_ns: window.0,
        end_ns: window.1,
        fraction: frac,
    }];
    let n_units = layout.chip_units.len();
    let out = to_samples(read, &slots, n_units, &powered, window).unwrap();
    (layout, slots, out)
}

#[test]
fn the_recorded_bin_becomes_one_sample_weighted_by_the_powered_fraction() {
    let scratch = Dir::new("sample");
    let mut tool = Tool::new(values());
    let read = read_it(&scratch.0, &mut tool.run(&scratch.0)).unwrap();
    let window = (read.start_ns - 1_000_000_000, read.start_ns + 2_000_000_000);
    let (layout, slots, out) = converted(&read, 0.5, window);
    assert_eq!(out.samples.len(), 1);
    let s = &out.samples[0];
    assert_eq!(
        (s.start_ns, s.end_ns),
        (read.start_ns + 1_000_000_000, read.start_ns + 1_100_000_000)
    );
    let expect = (mean_of(&read, "F32 Utilization") + mean_of(&read, "F16 Utilization")) * 0.5;
    assert_eq!(layout.chip_units, ["FP32+FP16"]);
    assert!(
        (s.values[0] - expect).abs() < 1e-9,
        "{} vs {expect}",
        s.values[0]
    );
    let at = slots.iter().position(|x| *x == Slot::Powered).unwrap();
    assert_eq!(s.values[at], 50.0);
    assert!(out.notes.is_empty(), "{:?}", out.notes);
}

#[test]
fn the_bin_a_cut_crosses_adds_no_sample_and_no_coverage() {
    let info = include_str!("../testdata/m4max_counter_info.xml");
    let rows = include_str!("../testdata/m4max_limiter_values.xml");
    let counters = xctrace_parse::counters(info.as_bytes()).unwrap();
    let bin_ns = BIN.as_nanos() as u64;
    let names: Vec<String> = counters.iter().map(|c| c.name.clone()).collect();
    let (layout, slots) = layout_for(&names, Some("G16X"), Some("Apple M4 Max"), None).unwrap();
    let start_ns = 1_000_000_000_000_000;
    let window = (start_ns, start_ns + 10_000_000_000);
    let powered = [Powered {
        start_ns: window.0,
        end_ns: window.1,
        fraction: 1.0,
    }];
    let covered = |limit| {
        let binned = xctrace_parse::bins_within(rows.as_bytes(), &counters, bin_ns, limit).unwrap();
        let read = Read {
            counters: counters.clone(),
            binned,
            start_ns,
        };
        let n_units = layout.chip_units.len();
        let out = to_samples(&read, &slots, n_units, &powered, window).unwrap();
        let sum = crate::metrics::summarize(&layout, &out.samples, window.0, window.1).unwrap();
        let seen: Vec<u64> = out.rows.iter().map(|r| r.start_ns - start_ns).collect();
        (read.binned.cut_at_ns, out.samples, sum.covered_ns, seen)
    };
    let (no_cut, whole, whole_ns, _) = covered(xctrace_parse::ARENA_MAX);
    let (cut_at, kept, kept_ns, seen) = covered(4096);
    assert_eq!(no_cut, None);
    assert_eq!(cut_at, Some(915_918_750));
    let ninth = 900_000_000;
    assert!(whole.iter().any(|s| s.start_ns - start_ns == ninth));
    assert_eq!(whole_ns, 100_000_000);
    assert!(!seen.contains(&ninth));
    assert!(kept.iter().all(|s| s.end_ns - start_ns <= ninth));
    assert_eq!(kept_ns, 100_000_000 * kept.len() as u64);
}

#[test]
fn duplicates_are_counted_in_a_note_and_do_not_fail_the_capture() {
    let read = export_only(&with_rows(FIRST_ROW)).unwrap();
    assert_eq!(read.binned.duplicate_rows, 1);
    let window = (read.start_ns - 1_000_000_000, read.start_ns + 2_000_000_000);
    let (_, _, out) = converted(&read, 1.0, window);
    assert_eq!(out.samples.len(), 1);
    assert!(
        out.notes.iter().any(
            |n| n == "Malformed rows left out: 0 without a value, 1 duplicate ring, 0 bad ring"
        ),
        "{:?}",
        out.notes
    );
}

#[test]
fn a_clean_capture_has_no_row_note() {
    let read = export_only(values()).unwrap();
    let window = (read.start_ns - 1_000_000_000, read.start_ns + 2_000_000_000);
    let (_, _, out) = converted(&read, 1.0, window);
    assert!(out.notes.is_empty(), "{:?}", out.notes);
}

#[test]
fn a_bin_outside_the_run_is_left_to_the_run_to_count() {
    let read = export_only(values()).unwrap();
    let window = (read.start_ns - 1_000_000_000, read.start_ns + 1_050_000_000);
    let (_, _, out) = converted(&read, 1.0, window);
    assert!(out.samples.is_empty());
    assert_eq!(out.rows[0].left_out, Some("outside_run"));
    assert!(out.notes.is_empty(), "{:?}", out.notes);
}

#[test]
fn a_bin_without_ioreport_is_left_out_and_said() {
    let read = export_only(values()).unwrap();
    let window = (read.start_ns - 1_000_000_000, read.start_ns + 2_000_000_000);
    let names: Vec<String> = read.counters.iter().map(|c| c.name.clone()).collect();
    let none = crate::collect::peaks::without_memory_rows();
    let id = (Some("G13X"), Some("Apple M1 Ultra"), None);
    let (layout, slots) = layout_in(&none, None, &names, id).unwrap();
    let out = to_samples(&read, &slots, layout.chip_units.len(), &[], window).unwrap();
    assert_eq!(out.samples.len(), 0);
    assert_eq!(out.rows[0].left_out, Some("no_ioreport"));
    assert!(out.notes.is_empty(), "{:?}", out.notes);
}

#[test]
fn the_facts_carry_the_window_and_the_limit() {
    let f = facts(7, Duration::from_millis(300), 10);
    assert_eq!(
        f,
        CaptureFacts {
            capture_start_ns: 7,
            pause: Duration::from_millis(300),
            limit_s: 10,
            bin_ms: 100,
        }
    );
}

#[test]
fn the_save_note_says_which_save_it_was() {
    assert_eq!(
        save_note(Some(2.5)),
        "xctrace save: 2.5 s after the run; counters read from: export"
    );
    assert_eq!(
        save_note(None),
        "xctrace save: at capture limit, before the run ended; counters read from: export"
    );
}

#[test]
fn a_cut_export_is_noted_from_when_the_counters_started() {
    let mut b = Binned {
        bins: Vec::new(),
        skipped_rows: 0,
        duplicate_rows: 0,
        bad_ring_rows: 0,
        reused_index_rows: 0,
        reused_samples: 0,
        missed_refs: 0,
        cut_at_ns: None,
        rows_left_out: 0,
        accelerators: Default::default(),
    };
    assert!(cut_note(&b, 10_000_000_000, 11_500_000_000).is_empty());
    b.cut_at_ns = Some(8_700_000_000);
    b.rows_left_out = 41_800_000;
    assert_eq!(
        cut_note(&b, 10_000_000_000, 11_500_000_000),
        [
            "Export read to 7.2 s, the rest left out: distinct values over 256 MiB; \
          rows left out: 41800000"
        ]
    );
}

#[test]
fn late_and_malformed_rows_are_noted_in_the_features_words() {
    let b = Binned {
        bins: Vec::new(),
        skipped_rows: 0,
        duplicate_rows: 0,
        bad_ring_rows: 0,
        reused_index_rows: 5,
        reused_samples: 3,
        missed_refs: 0,
        cut_at_ns: None,
        rows_left_out: 0,
        accelerators: Default::default(),
    };
    assert_eq!(
        reused_note(&b),
        "Late rows left out: 5; samples affected: 3"
    );
    assert_eq!(
        bin_notes((3, 0, 0)),
        ["Malformed rows left out: 3 without a value, 0 duplicate ring, 0 bad ring"]
    );
    assert_eq!(
        bin_notes((2, 1, 4)),
        ["Malformed rows left out: 2 without a value, 1 duplicate ring, 4 bad ring"]
    );
    assert!(bin_notes((0, 0, 0)).is_empty());
}

const FIXTURE_START: u64 = 1_796_769_555_060_259_072;

fn clock() -> Clock {
    let main = std::thread::current().id();
    let calls = std::sync::atomic::AtomicU32::new(0);
    Arc::new(move || {
        let late = FIXTURE_START + 2_000_000_000;
        match std::thread::current().id() == main {
            true if calls.fetch_add(1, Ordering::Relaxed) == 0 => FIXTURE_START - 1_000_000_000,
            _ => late,
        }
    })
}

fn full_power() -> Reader {
    Box::new(|| Some((u64::MAX / 2, 1.0)))
}

fn limits(start_ms: u64, save_ms: u64) -> Limits {
    Limits {
        start: Duration::from_millis(start_ms),
        save: Duration::from_millis(save_ms),
    }
}

fn chip_with(dir: &Dir, script: &str, reader: Reader, limits: Limits) -> XctraceChip {
    let mut record = Command::new("sh");
    record
        .args(["-c", script, "sh", "-"])
        .args([dir.0.join("capture.trace"), dir.0.join("pid")]);
    XctraceChip::new(Parts {
        chip: "Apple M1 Ultra".into(),
        slots: Vec::new(),
        n_units: 0,
        capture: Duration::from_secs(10),
        scratch: dir.0.clone(),
        record,
        export: Box::new(|schema, out| {
            let body = match schema {
                None => TOC,
                Some("gpu-counter-info") => INFO,
                Some(_) => values(),
            };
            std::fs::write(out, body)?;
            Ok(())
        }),
        reader,
        clock: clock(),
        limits,
        keep: None,
    })
}

fn with_slots(mut chip: XctraceChip) -> XctraceChip {
    let names: Vec<String> = ["F32 Utilization", "F16 Utilization"]
        .iter()
        .map(ToString::to_string)
        .collect();
    let none = crate::collect::peaks::without_memory_rows();
    let id = (Some("G13X"), Some("Apple M1 Ultra"), None);
    let (layout, slots) = layout_in(&none, None, &names, id).unwrap();
    chip.p.n_units = layout.chip_units.len();
    chip.p.slots = slots;
    chip
}

/// The chip source holding a recorded run's samples and counter rows, as a capture
/// that has been read: every method but `set` is the real source's.
struct Replayed {
    chip: XctraceChip,
    samples: Vec<Sample>,
    rows: Vec<CounterRow>,
    len: usize,
    _dir: Dir,
}

impl ChipSource for Replayed {
    fn label(&self) -> &'static str {
        self.chip.label()
    }
    fn chip(&self) -> &str {
        self.chip.chip()
    }
    fn set(&mut self, on: bool, _: bool, out: &mut Vec<Sample>) -> Result<()> {
        if !on {
            for mut s in std::mem::take(&mut self.samples) {
                s.values.resize(self.len, f64::NAN);
                out.push(s);
            }
            self.chip.rows = std::mem::take(&mut self.rows);
        }
        Ok(())
    }
    fn drain(&mut self, out: &mut Vec<Sample>) -> Result<()> {
        self.chip.drain(out)
    }
    fn counter_rows(&self) -> Vec<CounterRow> {
        self.chip.counter_rows()
    }
    fn experimental(&self) -> bool {
        true
    }
}

/// The real source over a recorded run's bins, with its counter rows edited by `edit`.
pub(super) fn replayed(
    layout: &Layout,
    (samples, mut rows): (Vec<Sample>, Vec<CounterRow>),
    edit: fn(&mut Vec<CounterRow>),
    dir: &Path,
) -> Box<dyn ChipSource> {
    let dir = Dir(dir.to_path_buf());
    let mut chip = chip_with(&dir, SAVES, full_power(), limits(5_000, 5_000));
    chip.p.n_units = layout.chip_units.len();
    let len = layout.len() - layout.engines.len();
    edit(&mut rows);
    Box::new(Replayed {
        chip,
        samples,
        rows,
        len,
        _dir: dir,
    })
}

const SAVES: &str = "echo Ctrl-C; trap 'mkdir -p \"${2}\"; exit 0' INT; \
                     while :; do sleep 0.05; done";

/// What every failure log holds: the start, the exit with its status and the time
/// since start, and, only when xctrace was asked to stop, the stop and the time since it.
fn assert_log(dir: &Dir, stopped: bool) -> String {
    let log = std::fs::read_to_string(dir.0.join("xctrace.log")).unwrap();
    for want in [
        "start: xctrace was started at",
        "exit: ",
        "s after xctrace was started",
    ] {
        assert!(log.contains(want), "{want}: {log}");
    }
    assert_eq!(log.contains("\nstop: "), stopped, "{log}");
    assert_eq!(
        log.contains("s after the stop was requested"),
        stopped,
        "{log}"
    );
    log
}

fn why(e: anyhow::Error) -> String {
    format!("{e:#}")
}

fn pause(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

#[test]
fn a_capture_is_stopped_saved_read_and_sampled() {
    let dir = Dir::new("it's a d ir");
    let mut chip = with_slots(chip_with(&dir, SAVES, full_power(), limits(5_000, 5_000)));
    let mut out = Vec::new();
    chip.set(true, false, &mut out).unwrap();
    assert!(chip.capture_facts().is_none());
    pause(350);
    chip.set(false, false, &mut out).unwrap();
    assert_eq!(out.len(), 1);
    let names = ["F32 Utilization", "F16 Utilization"];
    let read = read_it(&dir.0, &mut Tool::new(values()).run(&dir.0)).unwrap();
    let expect: f64 = names.iter().map(|n| mean_of(&read, n)).sum();
    assert!((out[0].values[0] - expect).abs() < 1e-9);
    let notes = chip.take_notes();
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(
        notes[0].starts_with("xctrace save: ")
            && notes[0].ends_with("s after the run; counters read from: export"),
        "{notes:?}"
    );
    assert!(chip.take_notes().is_empty());
    let f = chip.capture_facts().unwrap();
    assert_eq!((f.limit_s, f.bin_ms), (10, 100));
    assert!(f.pause > Duration::ZERO);
    assert_eq!(f.capture_start_ns, FIXTURE_START - 1_000_000_000);
    assert!(chip.finish().is_some());
    assert!(dir.0.join("capture.trace").exists());
    assert_eq!(
        (chip.label(), chip.chip(), chip.experimental()),
        (units::CHIP_LABEL, "Apple M1 Ultra", true)
    );
    chip.drain(&mut out).unwrap();
    assert_eq!(out.len(), 1);
    let log = String::from_utf8(chip.log_bytes.clone()).unwrap();
    for want in [
        "command: ",
        "--- record.log\nCtrl-C",
        "exit: exit status 0",
        "stop: ",
        "save: ",
        "read: counters read from the export",
        "rows: reused_index 0, duplicate 0, skipped 0, bad_ring 0, missed_refs 0",
    ] {
        assert!(log.contains(want), "{want}: {log}");
    }
    let rows = chip.counter_rows();
    assert!(rows.len() > out.len() * 2);
    assert!(rows.iter().any(|r| r.left_out.is_none()));
    assert!(dir.0.join("capture.trace").exists());
    chip.keep_records(true).unwrap();
    assert!(!dir.0.exists());
}

#[test]
fn a_good_capture_with_no_report_folder_keeps_its_scratch_folder_and_says_where() {
    let dir = Dir::new("unstored");
    let mut chip = with_slots(chip_with(&dir, SAVES, full_power(), limits(5_000, 5_000)));
    let mut out = Vec::new();
    chip.set(true, false, &mut out).unwrap();
    pause(350);
    chip.set(false, false, &mut out).unwrap();
    crate::collect::SAID.with(|s| s.borrow_mut().clear());
    drop(chip);
    assert!(dir.0.join("capture.trace").exists());
    assert!(dir.0.join("xctrace.log").exists());
    let said = said();
    let want = format!("diescope: retained xctrace records: {}", dir.0.display());
    assert_eq!(said, [want]);
}

#[test]
fn a_capture_that_ends_well_moves_its_files_to_the_keep_folder() {
    let dir = Dir::new("keeps");
    let keep = Dir::new("kept");
    std::fs::remove_dir_all(&keep.0).unwrap();
    let mut chip = with_slots(chip_with(&dir, SAVES, full_power(), limits(5_000, 5_000)));
    chip.p.keep = Some(keep.0.clone());
    let mut out = Vec::new();
    chip.set(true, false, &mut out).unwrap();
    pause(350);
    chip.set(false, false, &mut out).unwrap();
    assert!(dir.0.exists() && !keep.0.exists());
    chip.keep_records(true).unwrap();
    assert!(keep.0.join("capture.trace").exists() && keep.0.join("record.log").exists());
    assert!(keep.0.join("xctrace.log").exists());
    assert!(!keep.0.join("diagnostics.json").exists());
    assert!(!keep.0.join(".diescope-keep").exists() && !dir.0.exists());
    drop(chip);
    assert!(keep.0.join("capture.trace").exists());
}

#[test]
fn a_keep_folder_that_cannot_take_the_capture_leaves_it_in_the_scratch_folder() {
    let dir = Dir::new("keep-fails");
    let keep = Dir::new("keep-full");
    std::fs::write(keep.0.join("other"), "x").unwrap();
    let mut chip = with_slots(chip_with(&dir, SAVES, full_power(), limits(5_000, 5_000)));
    chip.p.keep = Some(keep.0.clone());
    let mut out = Vec::new();
    chip.set(true, false, &mut out).unwrap();
    pause(350);
    chip.set(false, false, &mut out).unwrap();
    let e = format!("{:#}", chip.keep_records(true).unwrap_err());
    assert!(e.starts_with("xctrace capture retention failed: "), "{e}");
    assert!(
        e.ends_with(&format!("The files are in {}", dir.0.display())),
        "{e}"
    );
    assert!(dir.0.join("capture.trace").exists());
    drop(chip);
    assert!(dir.0.join("capture.trace").exists());
}

#[test]
fn a_keep_folder_gets_the_capture_with_no_report_and_no_deleting_step() {
    let dir = Dir::new("keep-no-report");
    let keep = Dir::new("kept-no-report");
    std::fs::remove_dir_all(&keep.0).unwrap();
    let mut chip = with_slots(chip_with(&dir, SAVES, full_power(), limits(5_000, 5_000)));
    chip.p.keep = Some(keep.0.clone());
    let mut out = Vec::new();
    chip.set(true, false, &mut out).unwrap();
    pause(350);
    chip.set(false, false, &mut out).unwrap();
    chip.keep_records(false).unwrap();
    assert!(keep.0.join("capture.trace").exists() && !dir.0.exists());
    assert!(keep.0.join("xctrace.log").exists());
}

#[test]
fn without_a_keep_folder_nothing_is_deleted_until_the_records_are_stored() {
    let dir = Dir::new("not-stored");
    let mut chip = with_slots(chip_with(&dir, SAVES, full_power(), limits(5_000, 5_000)));
    let mut out = Vec::new();
    chip.set(true, false, &mut out).unwrap();
    pause(350);
    chip.set(false, false, &mut out).unwrap();
    chip.keep_records(false).unwrap();
    assert!(dir.0.join("capture.trace").exists());
}

#[test]
fn a_record_log_with_bytes_that_are_not_text_is_kept_as_it_is() {
    let dir = Dir::new("binary-log");
    let script = "printf 'Ctrl-C \\377\\376\\n'; trap 'mkdir -p \"${2}\"; exit 0' INT; \
                  while :; do sleep 0.05; done";
    let mut chip = with_slots(chip_with(&dir, script, full_power(), limits(5_000, 5_000)));
    let mut out = Vec::new();
    chip.set(true, false, &mut out).unwrap();
    pause(350);
    chip.set(false, false, &mut out).unwrap();
    let kept = chip.log_bytes.clone();
    assert!(kept
        .windows(4)
        .any(|w| w == b"\xff\xfe\n\n" || w == b"\xff\xfe\n-"));
}

#[test]
fn a_record_log_that_cannot_be_read_stops_the_capture_and_keeps_the_scratch_folder() {
    let dir = Dir::new("log-unreadable");
    let mut chip = with_slots(chip_with(&dir, SAVES, full_power(), limits(5_000, 5_000)));
    let mut out = Vec::new();
    chip.set(true, false, &mut out).unwrap();
    std::fs::remove_file(dir.0.join("record.log")).unwrap();
    std::fs::create_dir(dir.0.join("record.log")).unwrap();
    pause(350);
    let e = chip.set(false, false, &mut out).map_err(why).unwrap_err();
    let path = dir.0.join("record.log");
    assert!(
        e.contains(&format!("couldn't read {}", path.display())),
        "{e}"
    );
    chip.keep_records(true).unwrap();
    drop(chip);
    assert!(dir.0.join("capture.trace").exists());
    let log = std::fs::read_to_string(dir.0.join("xctrace.log")).unwrap();
    assert!(log.contains("(unreadable: couldn't read "), "{log}");
}

#[test]
fn the_log_file_that_cannot_be_written_stops_the_move_and_is_named() {
    let dir = Dir::new("store-fails");
    let keep = Dir::new("store-fails-kept");
    let mut chip = with_slots(chip_with(&dir, SAVES, full_power(), limits(5_000, 5_000)));
    chip.p.keep = Some(keep.0.clone());
    let mut out = Vec::new();
    chip.set(true, false, &mut out).unwrap();
    pause(350);
    chip.set(false, false, &mut out).unwrap();
    std::fs::create_dir(dir.0.join("xctrace.log")).unwrap();
    let e = format!("{:#}", chip.keep_records(true).unwrap_err());
    let path = dir.0.join("xctrace.log");
    assert!(
        e.contains(&format!("couldn't write {}", path.display())),
        "{e}"
    );
    assert!(dir.0.join("capture.trace").exists());
    assert!(std::fs::read_dir(&keep.0).unwrap().next().is_none());
    assert!(chip
        .lines
        .last()
        .unwrap()
        .starts_with("error: xctrace capture retention failed: "));
}

#[test]
fn a_record_log_that_cannot_be_created_keeps_the_scratch_folder_and_what_is_in_it() {
    let dir = Dir::new("log-create-fails");
    std::fs::write(dir.0.join("counters.tracetemplate"), "the template").unwrap();
    std::fs::create_dir(dir.0.join("record.log")).unwrap();
    let mut chip = chip_with(&dir, SAVES, full_power(), limits(5_000, 5_000));
    let e = chip
        .set(true, false, &mut Vec::new())
        .map_err(why)
        .unwrap_err();
    assert!(e.contains("couldn't create"), "{e}");
    assert!(
        e.contains(&format!("retained xctrace records: {}", dir.0.display())),
        "{e}"
    );
    drop(chip);
    assert!(dir.0.join("counters.tracetemplate").exists());
}

#[test]
fn a_capture_that_never_began_leaves_no_folder() {
    let dir = Dir::new("never-began");
    std::fs::write(dir.0.join("counters.tracetemplate"), "the template").unwrap();
    let chip = chip_with(&dir, SAVES, full_power(), limits(5_000, 5_000));
    drop(chip);
    assert!(!dir.0.exists());
}

fn row_at(start_ms: u64, left_out: Option<&'static str>) -> CounterRow {
    CounterRow {
        start_ns: start_ms * 1_000_000,
        end_ns: (start_ms + 100) * 1_000_000,
        id: 0,
        name: "A".into(),
        samples: 1,
        incomplete: 0,
        rows: 80,
        mean: Some(1.0),
        left_out,
    }
}

#[test]
fn a_trace_that_cannot_be_read_keeps_a_log_with_the_stop_the_exit_and_the_error() {
    let dir = Dir::new("read-fails");
    let script = "echo Ctrl-C; trap 'mkdir \"${2}\"; exit 0' INT; while :; do sleep 0.05; done";
    let mut chip = with_slots(chip_with(&dir, script, full_power(), limits(5_000, 5_000)));
    chip.p.export = Box::new(|_, _| bail!("xctrace is gone"));
    let mut out = Vec::new();
    chip.set(true, false, &mut out).unwrap();
    pause(250);
    let e = chip.set(false, false, &mut out).map_err(why).unwrap_err();
    assert!(e.contains("retained xctrace records:"), "{e}");
    let log = assert_log(&dir, true);
    assert!(log.contains("\nerror: "), "{log}");
}

#[test]
fn asking_a_good_capture_to_name_its_records_says_where_once() {
    let dir = Dir::new("names-records");
    let mut chip = with_slots(chip_with(&dir, SAVES, full_power(), limits(5_000, 5_000)));
    let mut out = Vec::new();
    chip.set(true, false, &mut out).unwrap();
    pause(350);
    chip.set(false, false, &mut out).unwrap();
    crate::collect::SAID.with(|s| s.borrow_mut().clear());
    chip.keep_records(false).unwrap();
    drop(chip);
    let said = crate::collect::SAID.with(|s| s.borrow().clone());
    let want = format!("{} {}", crate::collect::RECORDS_STAY, dir.0.display());
    assert_eq!(said, [want]);
}

#[test]
fn a_capture_that_saved_at_its_limit_before_the_stop_says_so() {
    let dir = Dir::new("limit");
    let script = "echo Ctrl-C; sleep 0.2; mkdir -p \"${2}\"";
    let mut chip = with_slots(chip_with(&dir, script, full_power(), limits(5_000, 5_000)));
    let mut out = Vec::new();
    chip.set(true, false, &mut out).unwrap();
    pause(700);
    chip.set(false, false, &mut out).unwrap();
    assert_eq!(out.len(), 1);
    let notes = chip.take_notes();
    assert!(
        notes.contains(
            &"xctrace save: at capture limit, before the run ended; counters read from: export"
                .to_string()
        ),
        "{notes:?}"
    );
}

#[test]
fn a_failed_xctrace_exit_is_not_read() {
    let dir = Dir::new("failed");
    let script = "echo Ctrl-C; trap 'exit 3' INT; while :; do sleep 0.05; done";
    let mut chip = chip_with(&dir, script, full_power(), limits(5_000, 5_000));
    let mut out = Vec::new();
    chip.set(true, false, &mut out).unwrap();
    let e = format!("{:#}", chip.set(false, false, &mut out).unwrap_err());
    assert!(
        e.contains("exited unsuccessfully, so its trace isn't read"),
        "{e}"
    );
    assert!(
        e.contains(&format!("retained xctrace records: {}", dir.0.display())),
        "{e}"
    );
    assert!(out.is_empty() && chip.capture_facts().is_none());
    assert!(chip.io.is_none());
    let log = assert_log(&dir, true);
    assert!(log.contains("save: failed "), "{log}");
    assert!(log.contains("exit: exit status 3"), "{log}");
    drop(chip);
    assert!(dir.0.join("record.log").exists());
}

#[test]
fn a_save_past_its_limit_is_killed_and_reaped() {
    let dir = Dir::new("slow");
    let script = "echo Ctrl-C; trap '' INT; while :; do sleep 0.05; done";
    let mut chip = chip_with(&dir, script, full_power(), limits(5_000, 300));
    let mut out = Vec::new();
    chip.set(true, false, &mut out).unwrap();
    let pid = chip.child.as_ref().unwrap().0.id();
    let e = chip.set(false, false, &mut out).map_err(why).unwrap_err();
    assert!(
        e.contains("to save its trace and was killed") && !e.contains("not reaped"),
        "{e}"
    );
    assert!(!xctrace::running(pid));
    assert!(chip.io.is_none());
    drop(chip);
    let log = assert_log(&dir, true);
    assert!(log.contains("save: failed "), "{log}");
    assert!(log.contains("exit: killed after 0."), "{log}");
    assert!(log.contains(" s at the save limit; signal 9"), "{log}");
}

#[test]
fn xctrace_that_never_says_it_is_recording_is_stopped() {
    let dir = Dir::new("si lent's");
    let pidfile = dir.0.join("pid");
    let script = "echo $$ > \"${3}\"; exec sleep 30";
    let mut chip = chip_with(&dir, script, full_power(), limits(300, 5_000));
    let e = chip
        .set(true, false, &mut Vec::new())
        .map_err(why)
        .unwrap_err();
    assert!(e.contains("didn't start recording within"), "{e}");
    let pid: u32 = std::fs::read_to_string(&pidfile)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert!(!xctrace::running(pid));
    assert!(chip.child.is_none());
    drop(chip);
    let log = assert_log(&dir, false);
    assert!(log.contains("after SIGINT, no recording yet"), "{log}");
}

#[test]
fn xctrace_that_exits_before_recording_is_an_error_with_its_words() {
    let dir = Dir::new("early");
    let mut chip = chip_with(
        &dir,
        "echo no GPU here; exit 2",
        full_power(),
        limits(5_000, 5_000),
    );
    let e = chip
        .set(true, false, &mut Vec::new())
        .map_err(why)
        .unwrap_err();
    assert!(
        e.contains("exited with") && e.contains("before recording: no GPU here"),
        "{e}"
    );
    drop(chip);
    let log = assert_log(&dir, false);
    assert!(
        log.contains("exit: exit status: 2 before recording"),
        "{log}"
    );
    assert!(log.contains("no GPU here"), "{log}");
}

#[test]
fn a_capture_runs_once_a_run() {
    let dir = Dir::new("once");
    let mut chip = with_slots(chip_with(&dir, SAVES, full_power(), limits(5_000, 5_000)));
    let mut out = Vec::new();
    chip.set(true, false, &mut out).unwrap();
    chip.set(true, false, &mut out).unwrap();
    pause(250);
    chip.set(false, true, &mut out).unwrap();
    assert_eq!(out.len(), 1);
    chip.set(false, false, &mut out).unwrap();
    assert_eq!(out.len(), 1);
    let e = chip.set(true, false, &mut out).map_err(why).unwrap_err();
    assert!(e.contains("runs once a run"), "{e}");
}

#[test]
fn abort_stops_xctrace_and_keeps_the_scratch_folder_with_its_log() {
    let dir = Dir::new("ab ort's");
    let mut chip = chip_with(&dir, SAVES, full_power(), limits(5_000, 5_000));
    chip.set(true, false, &mut Vec::new()).unwrap();
    let pid = chip.child.as_ref().unwrap().0.id();
    chip.abort();
    assert!(!xctrace::running(pid));
    assert!(dir.0.join("record.log").exists() && chip.io.is_none());
    assert!(std::fs::read_to_string(dir.0.join("xctrace.log"))
        .unwrap()
        .contains("exit: killed by abort; Ok("));
    let log = assert_log(&dir, true);
    assert!(log.contains("start: xctrace was started at"), "{log}");
    assert!(log.contains("s after xctrace was started"), "{log}");
    assert!(crate::collect::SAID
        .with(|s| s.borrow().clone())
        .iter()
        .any(|m| m.contains(&dir.0.display().to_string())));
    let e = chip
        .set(true, false, &mut Vec::new())
        .map_err(why)
        .unwrap_err();
    assert!(e.contains("runs once a run"), "{e}");
}

#[test]
fn a_capture_stopped_during_recording_moves_its_files_to_the_keep_folder() {
    let dir = Dir::new("stopped-kept");
    let keep = Dir::new("stopped-keep");
    let mut chip = chip_with(&dir, SAVES, full_power(), limits(5_000, 5_000));
    chip.p.keep = Some(keep.0.clone());
    chip.set(true, false, &mut Vec::new()).unwrap();
    crate::collect::SAID.with(|s| s.borrow_mut().clear());
    chip.abort();
    assert!(keep.0.join("record.log").exists() && keep.0.join("xctrace.log").exists());
    assert!(!keep.0.join(".diescope-keep").exists() && !dir.0.exists());
    let said = crate::collect::SAID.with(|s| s.borrow().clone());
    assert_eq!(
        said,
        [format!(
            "diescope: retained xctrace records: {}",
            keep.0.display()
        )]
    );
    drop(chip);
    assert!(keep.0.join("xctrace.log").exists());
}

#[test]
fn a_failed_capture_moves_its_files_to_the_keep_folder_and_the_error_names_it() {
    let dir = Dir::new("failed-kept");
    let keep = Dir::new("failed-keep");
    let script = "echo Ctrl-C; trap 'mkdir \"${2}\"; exit 0' INT; while :; do sleep 0.05; done";
    let mut chip = with_slots(chip_with(&dir, script, full_power(), limits(5_000, 5_000)));
    chip.p.keep = Some(keep.0.clone());
    chip.p.export = Box::new(|_, _| bail!("xctrace is gone"));
    let mut out = Vec::new();
    chip.set(true, false, &mut out).unwrap();
    pause(250);
    let e = chip.set(false, false, &mut out).map_err(why).unwrap_err();
    assert!(
        e.contains(&format!("retained xctrace records: {}", keep.0.display())),
        "{e}"
    );
    assert!(keep.0.join("record.log").exists() && keep.0.join("xctrace.log").exists());
    assert!(!dir.0.exists());
}

#[test]
fn a_keep_folder_that_cannot_take_a_stopped_capture_leaves_it_where_it_was() {
    let dir = Dir::new("stopped-keep-fails");
    let keep = Dir::new("stopped-keep-full");
    std::fs::write(keep.0.join("other"), "x").unwrap();
    let mut chip = chip_with(&dir, SAVES, full_power(), limits(5_000, 5_000));
    chip.p.keep = Some(keep.0.clone());
    chip.set(true, false, &mut Vec::new()).unwrap();
    crate::collect::SAID.with(|s| s.borrow_mut().clear());
    chip.abort();
    assert!(dir.0.join("record.log").exists() && dir.0.join("xctrace.log").exists());
    assert!(!keep.0.join("record.log").exists());
    let said = crate::collect::SAID.with(|s| s.borrow().clone());
    assert!(said[0].contains("retention failed") && said[0].contains(&dir.0.display().to_string()));
    assert_eq!(said.len(), 2, "{said:?}");
    assert!(said[1].ends_with(&dir.0.display().to_string()), "{said:?}");
}

#[test]
fn a_signal_after_a_good_save_moves_the_files_once_and_names_one_place() {
    let dir = Dir::new("signal-good");
    let keep = Dir::new("signal-good-keep");
    let mut chip = with_slots(chip_with(&dir, SAVES, full_power(), limits(5_000, 5_000)));
    chip.p.keep = Some(keep.0.clone());
    let mut out = Vec::new();
    chip.set(true, false, &mut out).unwrap();
    pause(350);
    chip.set(false, false, &mut out).unwrap();
    crate::collect::SAID.with(|s| s.borrow_mut().clear());
    chip.abort();
    chip.keep_records(true).unwrap();
    assert!(keep.0.join("capture.trace").exists() && !dir.0.exists());
    let said = crate::collect::SAID.with(|s| s.borrow().clone());
    assert_eq!(
        said,
        [format!(
            "diescope: retained xctrace records: {}",
            keep.0.display()
        )]
    );
}

#[test]
fn a_signal_after_a_good_save_with_a_failed_move_is_not_a_failed_run() {
    let dir = Dir::new("signal-good-fails");
    let keep = Dir::new("signal-good-full");
    std::fs::write(keep.0.join("other"), "x").unwrap();
    let mut chip = with_slots(chip_with(&dir, SAVES, full_power(), limits(5_000, 5_000)));
    chip.p.keep = Some(keep.0.clone());
    let mut out = Vec::new();
    chip.set(true, false, &mut out).unwrap();
    pause(350);
    chip.set(false, false, &mut out).unwrap();
    crate::collect::SAID.with(|s| s.borrow_mut().clear());
    chip.abort();
    chip.keep_records(true).unwrap();
    assert!(dir.0.join("capture.trace").exists());
    let said = crate::collect::SAID.with(|s| s.borrow().clone());
    assert_eq!(said.len(), 2, "{said:?}");
    assert!(said[0].contains("retention failed"), "{said:?}");
    assert!(said[1].ends_with(&dir.0.display().to_string()), "{said:?}");
}

#[test]
fn a_log_that_cannot_be_written_still_lets_the_files_move_to_the_keep_folder() {
    let dir = Dir::new("log-unwritable");
    let keep = Dir::new("log-unwritable-keep");
    let mut chip = chip_with(&dir, SAVES, full_power(), limits(5_000, 5_000));
    chip.p.keep = Some(keep.0.clone());
    chip.set(true, false, &mut Vec::new()).unwrap();
    std::fs::create_dir(dir.0.join("xctrace.log")).unwrap();
    crate::collect::SAID.with(|s| s.borrow_mut().clear());
    chip.abort();
    assert!(keep.0.join("record.log").exists() && !dir.0.exists());
    let said = crate::collect::SAID.with(|s| s.borrow().clone());
    assert!(said[0].contains("couldn't write"), "{said:?}");
    assert!(said[1].ends_with(&keep.0.display().to_string()), "{said:?}");
}

#[test]
fn dropping_a_running_capture_stops_xctrace_and_keeps_the_scratch_folder() {
    let dir = Dir::new("dr op's");
    let mut chip = chip_with(&dir, SAVES, full_power(), limits(5_000, 5_000));
    chip.set(true, false, &mut Vec::new()).unwrap();
    let pid = chip.child.as_ref().unwrap().0.id();
    drop(chip);
    assert!(!xctrace::running(pid));
    assert!(dir.0.join("record.log").exists());
    let log = assert_log(&dir, true);
    assert!(log.contains("after SIGINT when dropped"), "{log}");
    assert!(log.contains("start: xctrace was started at"), "{log}");
    assert!(log.contains("ns on the run's clock, "), "{log}");
}

#[test]
fn a_capture_without_ioreport_gives_no_samples_and_says_so() {
    let dir = Dir::new("noio");
    let mut chip = with_slots(chip_with(
        &dir,
        SAVES,
        Box::new(|| None),
        limits(5_000, 5_000),
    ));
    let mut out = Vec::new();
    chip.set(true, false, &mut out).unwrap();
    pause(250);
    let e = format!("{:#}", chip.set(false, false, &mut out).unwrap_err());
    assert!(e.contains("gave no samples within the run"), "{e}");
    assert!(chip
        .take_notes()
        .iter()
        .all(|n| !n.contains("without IOReport")));
    let rows = chip.counter_rows();
    assert!(rows.iter().any(|r| r.left_out == Some("no_ioreport")));
    drop(chip);
    let log = assert_log(&dir, true);
    assert!(log.contains("\nerror: "), "{log}");
}

struct Fake(Vec<anyhow::Result<ioreport::Interval>>);

impl Intervals for Fake {
    fn read(&mut self) -> anyhow::Result<ioreport::Interval> {
        self.0.remove(0)
    }
}

fn interval(residency: &[u64]) -> ioreport::Interval {
    ioreport::Interval {
        dt_ns: 100_000_000,
        residency: residency.to_vec(),
        ..Default::default()
    }
}

#[test]
fn the_powered_fraction_is_the_active_share_of_each_interval() {
    let mut read = powered_reader(Fake(vec![
        Ok(interval(&[50, 25, 25])),
        Err(anyhow::anyhow!("gone")),
        Ok(interval(&[0, 0, 0])),
        Ok(interval(&[100, 0, 0])),
    ]));
    assert_eq!(read(), Some((100_000_000, 0.5)));
    assert_eq!(read(), None);
    assert_eq!(read(), None);
    assert_eq!(read(), Some((100_000_000, 0.0)));
}

#[test]
fn the_powered_thread_places_each_reading_on_the_clock_and_stops() {
    let at = Arc::new(std::sync::atomic::AtomicU64::new(1_000_000_000));
    let clock: Clock = {
        let at = at.clone();
        Arc::new(move || at.fetch_add(100_000_000, Ordering::Relaxed))
    };
    let mut seen = 0;
    let read: Reader = Box::new(move || {
        seen += 1;
        (seen != 2).then_some((100_000_000, 0.25))
    });
    let io = start_powered(read, clock, Duration::from_millis(5));
    pause(120);
    let got = stop_powered(io);
    assert!(got.len() >= 3, "{}", got.len());
    assert_eq!(
        got[0],
        Powered {
            start_ns: 900_000_000,
            end_ns: 1_000_000_000,
            fraction: 0.25
        }
    );
    assert_eq!(got[1].end_ns, 1_100_000_000);
    assert!(got.iter().all(|p| p.fraction == 0.25));
}

#[test]
fn a_stop_before_a_start_does_nothing() {
    let dir = Dir::new("nostart");
    let mut chip = chip_with(&dir, SAVES, full_power(), limits(5_000, 5_000));
    let mut out = Vec::new();
    chip.set(false, false, &mut out).unwrap();
    assert!(out.is_empty() && chip.finish().is_none());
    assert!(chip.capture_facts().is_none());
}

#[cfg(target_os = "macos")]
#[test]
fn a_short_capture_of_this_mac_records_reads_and_cleans_up_here() {
    use crate::collect::apple::iokit;
    if std::env::var_os("DIESCOPE_APPLE_GPU_TESTS").is_none() {
        return;
    }
    let info = iokit::gpu_info().unwrap();
    let chip = iokit::sysctl(c"machdep.cpu.brand_string").unwrap();
    let macos = iokit::sysctl(c"kern.osproductversion").unwrap();
    let family = info
        .agx_class
        .as_deref()
        .and_then(crate::collect::apple::architecture);
    let _recording = crate::fixtures::recording();
    let keep = Dir::new("live-keep");
    let (_, mut source) = open(
        &chip,
        family.as_deref(),
        info.cores,
        &macos,
        crate::collect::Capture {
            limit: Duration::from_secs(2),
            keep: Some(keep.0.join("records")),
        },
    )
    .unwrap();
    let mut out = Vec::new();
    xctrace::under_load(|| {
        source.set(true, false, &mut out).unwrap();
        pause(3_000);
    });
    if let Err(e) = source.set(false, false, &mut out) {
        panic!("{e:#}");
    }
    let notes = source.take_notes();
    assert!(
        notes.iter().any(|n| n.starts_with("xctrace save: ")
            && (n.ends_with("counters read from: export")
                || n.ends_with("counters read from: export"))),
        "{notes:?}"
    );
    assert!(source.capture_facts().is_some());
    source.keep_records(true).unwrap();
    drop(source);
}

#[test]
fn every_held_capture_passes_the_trust_rule() {
    let m1 = INFO;
    let m4 = include_str!("../testdata/m4max_counter_info.xml");
    let held = [
        (m1, values()),
        (m4, include_str!("../testdata/m4max_limiter_values.xml")),
    ];
    for (info, values) in held {
        let counters = xctrace_parse::counters(info.as_bytes()).unwrap();
        let b = xctrace_parse::bins(values.as_bytes(), &counters, BIN.as_nanos() as u64).unwrap();
        assert!(trusted(&b).is_ok());
        assert_eq!(
            (b.reused_index_rows, b.missed_refs, b.duplicate_rows),
            (0, 0, 0)
        );
        assert!(!b.bins.is_empty());
    }
}

fn counting() -> (Reader, Arc<std::sync::atomic::AtomicUsize>) {
    let reads = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let seen = reads.clone();
    let reader: Reader = Box::new(move || {
        seen.fetch_add(1, Ordering::Relaxed);
        Some((u64::MAX / 2, 1.0))
    });
    (reader, reads)
}

fn assert_thread_stopped(chip: &XctraceChip, reads: &std::sync::atomic::AtomicUsize) {
    assert!(chip.io.is_none());
    let before = reads.load(Ordering::Relaxed);
    pause(350);
    assert_eq!(reads.load(Ordering::Relaxed), before);
}

#[test]
fn every_failed_start_stops_the_powered_thread() {
    let scripts = [
        ("echo no GPU here; exit 2", 5_000),
        ("sleep 30", 300),
        ("echo $$ > \"${3}\"; exec sleep 30", 300),
    ];
    for (n, (script, start_ms)) in scripts.into_iter().enumerate() {
        let dir = Dir::new(&format!("starts{n}"));
        let (reader, reads) = counting();
        let mut chip = chip_with(&dir, script, reader, limits(start_ms, 5_000));
        assert!(chip.set(true, false, &mut Vec::new()).is_err());
        assert_thread_stopped(&chip, &reads);
        assert!(chip.child.is_none());
        let e = chip
            .set(true, false, &mut Vec::new())
            .map_err(why)
            .unwrap_err();
        assert!(e.contains("runs once a run"), "{e}");
    }
    let dir = Dir::new("missing-exe");
    let (reader, reads) = counting();
    let mut chip = chip_with(&dir, SAVES, reader, limits(5_000, 5_000));
    chip.p.record = Command::new("/nonexistent/xctrace");
    let e = chip
        .set(true, false, &mut Vec::new())
        .map_err(why)
        .unwrap_err();
    assert!(e.contains("couldn't start xctrace"), "{e}");
    assert_thread_stopped(&chip, &reads);
    let dir = Dir::new("no-log");
    let (reader, reads) = counting();
    let mut chip = chip_with(&dir, SAVES, reader, limits(5_000, 5_000));
    std::fs::remove_dir_all(&dir.0).unwrap();
    assert!(chip.set(true, false, &mut Vec::new()).is_err());
    assert_thread_stopped(&chip, &reads);
}

#[test]
fn a_failed_start_keeps_the_scratch_folder_and_its_log() {
    let dir = Dir::new("failed-start");
    let mut chip = chip_with(&dir, "exit 2", full_power(), limits(5_000, 5_000));
    assert!(chip.set(true, false, &mut Vec::new()).is_err());
    assert!(dir.0.exists());
    drop(chip);
    assert!(dir.0.join("xctrace.log").exists());
}

#[test]
fn the_pause_is_the_whole_start_and_nothing_before_or_after_it() {
    let dir = Dir::new("pause");
    let script = "sleep 0.4; echo Ctrl-C; trap 'mkdir -p \"${2}\"; exit 0' INT; \
                  while :; do sleep 0.05; done";
    let mut chip = chip_with(&dir, script, full_power(), limits(5_000, 5_000));
    pause(600);
    chip.set(true, false, &mut Vec::new()).unwrap();
    let paused = chip.pause;
    assert!(paused >= Duration::from_millis(400), "{paused:?}");
    assert!(paused < Duration::from_millis(950), "{paused:?}");
    pause(300);
    assert_eq!(chip.pause, paused);
    chip.abort();
}

#[test]
fn the_capture_starts_when_xctrace_says_it_is_recording() {
    let dir = Dir::new("starts-at");
    let script = "sleep 0.4; echo Ctrl-C; sleep 30";
    let mut chip = chip_with(&dir, script, full_power(), limits(5_000, 5_000));
    chip.p.clock = Arc::new(crate::time::now_ns);
    let before = crate::time::now_ns();
    chip.set(true, false, &mut Vec::new()).unwrap();
    let on = chip.child.as_ref().unwrap().1;
    assert!(on >= before + 400_000_000, "{}", on - before);
    assert!(on < crate::time::now_ns() + 1);
    chip.abort();
}

#[test]
fn the_save_time_is_xctrace_s_alone_not_the_thread_s_stop() {
    let dir = Dir::new("save-time");
    let script = "echo Ctrl-C; trap 'sleep 0.3; mkdir -p \"${2}\"; exit 0' INT; \
                  while :; do sleep 0.05; done";
    let slow: Reader = Box::new(|| {
        std::thread::sleep(Duration::from_millis(1_500));
        None
    });
    let mut chip = with_slots(chip_with(&dir, script, slow, limits(5_000, 5_000)));
    chip.set(true, false, &mut Vec::new()).unwrap();
    pause(250);
    let _ = chip.set(false, false, &mut Vec::new());
    let notes = chip.take_notes();
    let save = notes
        .iter()
        .find(|n| n.starts_with("xctrace save: "))
        .unwrap();
    let secs: f64 = save["xctrace save: ".len()..]
        .split(' ')
        .next()
        .unwrap()
        .parse()
        .unwrap();
    assert!((0.3..0.9).contains(&secs), "{save}");
}

const RECORDED_BINS: [(&str, &str); 1] = [(
    "m4max_window_bins",
    include_str!("../testdata/m4max_window_bins.csv"),
)];

#[test]
fn the_recorded_bins_leave_out_only_for_reasons_the_run_knows() {
    let known = [
        units::Why::Outside,
        units::Why::Partial,
        units::Why::Incomplete,
        units::Why::Missing,
        units::Why::NoIoreport,
    ]
    .map(units::Why::slug);
    for (name, csv) in RECORDED_BINS {
        let mut lines = csv.lines();
        let header: Vec<&str> = lines.next().unwrap().split(',').collect();
        let at = header.iter().position(|h| *h == "reason").unwrap();
        let mut left_out = 0;
        for line in lines {
            let reasons = line.split(',').nth(at).unwrap();
            for reason in reasons.split(';').filter(|r| !r.is_empty()) {
                let ours = known.contains(&reason);
                assert!(ours || reason == "no_samples", "{name}: {reason}");
                left_out += u32::from(ours);
            }
        }
        assert!(left_out > 0, "{name} left nothing out");
    }
}
