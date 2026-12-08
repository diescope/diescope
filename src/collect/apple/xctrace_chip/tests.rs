use super::*;
use crate::collect::apple::units::layout_for;
use crate::collect::Layout;
use serde_json::json;

const TRACE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/src/collect/apple/testdata/m1ultra_store.trace"
);
const INFO: &str = include_str!("../testdata/m1ultra_counter_info.xml");
const VALUES: &str = include_str!("../testdata/m1ultra_store_values.xml");
const TOC: &str = "<run><start-date>2026-10-15T19:35:33.567-04:00</start-date></run>";
const FIRST_ROW: &str = "<row><event-time>100575041</event-time><uint32>0</uint32>\
    <fixed-decimal>46.663599938</fixed-decimal><uint64>4294971708</uint64>\
    <uint32>0</uint32><uint32>0</uint32></row>\n";

fn read_it(trace: &Path, scratch: &Path, export: Export) -> Result<Read> {
    read_capture(trace, scratch, export, &|| None)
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

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let (src, dst) = (e.path(), to.join(e.file_name()));
        if src.is_dir() {
            copy_dir(&src, &dst);
        } else {
            std::fs::copy(&src, &dst).unwrap();
        }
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
fn a_readable_store_is_read_and_never_exported() {
    let scratch = Dir::new("store");
    let mut tool = Tool::new(VALUES);
    let read = read_it(Path::new(TRACE), &scratch.0, &mut tool.run(&scratch.0)).unwrap();
    assert!(tool.calls.is_empty());
    assert_eq!((read.counters.len(), read.binned.bins.len()), (17, 17));
    assert_eq!(read.start_ns, 1_792_107_333_566_893_056);
    assert!(read.how.starts_with("Its counter store ("), "{}", read.how);
    assert!(read.how.contains("after the run"));
}

#[test]
fn a_refused_store_falls_back_to_the_export_with_the_reason() {
    let scratch = Dir::new("fallback");
    let trace = Dir::new("fallback-trace");
    copy_dir(Path::new(TRACE), &trace.0);
    let stores = trace.0.join("corespace/run1/core/stores");
    let value_store = std::fs::read_dir(&stores)
        .unwrap()
        .flatten()
        .find(|e| {
            let text = std::fs::read(e.path().join("schema.xml")).unwrap();
            let mut out = Vec::new();
            std::io::Read::read_to_end(&mut flate2::read::ZlibDecoder::new(&text[..]), &mut out)
                .unwrap();
            String::from_utf8_lossy(&out).contains("gpu-counter-value")
        })
        .unwrap();
    std::fs::write(value_store.path().join("schema.xml"), b"not zlib").unwrap();
    let mut tool = Tool::new(VALUES);
    let read = read_it(&trace.0, &scratch.0, &mut tool.run(&scratch.0)).unwrap();
    assert_eq!(
        tool.calls,
        [
            None,
            Some("gpu-counter-info".to_string()),
            Some("gpu-counter-value".to_string())
        ]
    );
    assert!(
        read.how.contains("counter store couldn't be read"),
        "{}",
        read.how
    );
    assert!(read.how.contains("isn't zlib"), "{}", read.how);
    let store = read_it(Path::new(TRACE), &scratch.0, &mut tool.run(&scratch.0)).unwrap();
    assert_eq!(store.binned.bins.len(), read.binned.bins.len());
    for (a, b) in store.binned.bins.iter().zip(&read.binned.bins) {
        assert_eq!(
            (a.counter, a.samples, a.rows),
            (b.counter, b.samples, b.rows)
        );
        assert!((a.mean - b.mean).abs() < 1e-9);
    }
    assert!((store.start_ns as i64 - read.start_ns as i64).abs() < 1_000_000);
}

#[test]
fn a_trace_with_no_stores_folder_falls_back_too() {
    let scratch = Dir::new("nostores");
    let trace = Dir::new("nostores-trace");
    let mut tool = Tool::new(VALUES);
    let read = read_it(&trace.0, &scratch.0, &mut tool.run(&scratch.0)).unwrap();
    assert_eq!(tool.calls.len(), 3);
    assert!(read.how.contains("no stores folder"), "{}", read.how);
}

#[test]
fn a_refused_store_and_a_failed_export_name_both() {
    let scratch = Dir::new("both");
    let trace = Dir::new("both-trace");
    let mut fail = |_: Option<&str>, _: &Path| -> Result<()> { bail!("xctrace is gone") };
    let e = format!(
        "{:#}",
        read_it(&trace.0, &scratch.0, &mut fail).err().unwrap()
    );
    assert!(
        e.contains("no stores folder") && e.contains("nor exported"),
        "{e}"
    );
    assert!(e.contains("xctrace is gone"), "{e}");
}

#[test]
fn an_export_that_wrote_nothing_is_an_error_naming_the_file() {
    let scratch = Dir::new("empty");
    let trace = Dir::new("empty-trace");
    let mut quiet = |_: Option<&str>, _: &Path| -> Result<()> { Ok(()) };
    let e = format!(
        "{:#}",
        read_it(&trace.0, &scratch.0, &mut quiet).err().unwrap()
    );
    assert!(e.contains("no ") && e.contains("info.xml"), "{e}");
}

fn with_rows(rows: &str) -> String {
    VALUES.replace("</node>", &format!("{rows}</node>"))
}

fn export_only(values: &str) -> Result<Read> {
    let scratch = Dir::new("export-only");
    let trace = Dir::new("export-only-trace");
    let mut tool = Tool::new(values);
    let read = read_it(&trace.0, &scratch.0, &mut tool.run(&scratch.0));
    read
}

const FAR_RING: &str = include_str!("../testdata/m1ultra_reused_values.xml");

#[test]
fn a_ring_over_a_second_late_closes_its_sample_short_and_is_noted() {
    let read = export_only(FAR_RING).unwrap();
    let b = &read.binned;
    assert_eq!((b.reused_index_rows, b.reused_samples), (1, 1));
    assert_eq!(b.duplicate_rows, 0);
    let bin = |start| b.bins.iter().find(|x| x.start_ns == start).unwrap();
    assert_eq!(
        (bin(12_800_000_000).samples, bin(12_800_000_000).incomplete),
        (2, 1)
    );
    assert_eq!(
        reused_note(b),
        "1 rows arrived more than a second after their sample and were left out, in 1 samples"
    );
    let dir = Dir::new("far-ring");
    let chip = with_slots(chip_with(&dir, SAVES, full_power(), limits(5_000, 5_000)));
    let window = (read.start_ns, read.start_ns + 20_000_000_000);
    let (_, _, done) = converted(&read, 1.0, window);
    let j = chip.diagnostics_json(&read, &done, window, None);
    assert_eq!(j["rows"]["reused_index_export"], 1);
    assert_eq!(j["rows"]["reused_index_samples"], 1);
}

fn ring_rows(counter: u32, index: u32, t: u64, rings: u32) -> String {
    (0..rings)
        .map(|ring| {
            format!(
                "<row><event-time>{t}</event-time><uint32>{counter}</uint32>\
                 <fixed-decimal>10</fixed-decimal><uint64>4294971679</uint64>\
                 <uint32>{index}</uint32><uint32>{ring}</uint32></row>\n"
            )
        })
        .collect()
}

#[test]
fn a_capture_with_a_far_ring_reports_and_notes_it() {
    let dir = Dir::new("far-ring-run");
    let bare = "echo Ctrl-C; trap 'mkdir -p \"$2\"; exit 0' INT; while :; do sleep 0.05; done";
    let mut chip = with_slots(chip_with(&dir, bare, full_power(), limits(5_000, 5_000)));
    let mut rows = String::new();
    for counter in [1, 2] {
        rows += &ring_rows(counter, 7, 400_000_000, 8);
        rows += &ring_rows(counter, 9, 600_000_000, 8);
        rows += &ring_rows(counter, 8, 500_000_000, 7);
        rows += &ring_rows(counter, 8, 3_500_000_000, 1)
            .replace("<uint32>0</uint32></row>", "<uint32>7</uint32></row>");
    }
    let values = FAR_RING.replace("</node>", &format!("{rows}</node>"));
    let mut tool = Tool::new(&values);
    chip.p.export = Box::new(move |schema, out| tool.run(Path::new(""))(schema, out));
    let mut out = Vec::new();
    chip.set(true, false, &mut out).unwrap();
    pause(350);
    chip.set(false, false, &mut out).unwrap();
    assert_eq!(out.len(), 2);
    assert!(out.iter().all(|s| s.end_ns - s.start_ns == 100_000_000));
    let notes = chip.take_notes();
    assert!(
        notes.contains(
            &"3 rows arrived more than a second after their sample and were left out, in 3 samples"
                .to_string()
        ),
        "{notes:?}"
    );
    let files = chip.diagnostics();
    let j: Value = serde_json::from_slice(&files[1].1).unwrap();
    assert_eq!(j["rows"]["reused_index_export"], 3);
    assert_eq!(j["rows"]["reused_index_samples"], 3);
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
    let (layout, slots) = layout_for(&names, Some("G13X"), Some("Apple M1 Ultra"), None).unwrap();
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
    let mut tool = Tool::new(VALUES);
    let read = read_it(Path::new(TRACE), &scratch.0, &mut tool.run(&scratch.0)).unwrap();
    let window = (read.start_ns - 1_000_000_000, read.start_ns + 1_000_000_000);
    let (layout, slots, out) = converted(&read, 0.5, window);
    assert_eq!(out.samples.len(), 1);
    let s = &out.samples[0];
    assert_eq!(
        (s.start_ns, s.end_ns),
        (read.start_ns + 100_000_000, read.start_ns + 200_000_000)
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
    assert!(out.notes[0].starts_with("Experimental: xctrace chip counters."));
    assert_eq!(out.notes.len(), 1, "{:?}", out.notes);
}

#[test]
fn duplicates_are_counted_in_a_note_and_do_not_fail_the_capture() {
    let read = export_only(&with_rows(FIRST_ROW)).unwrap();
    assert_eq!(read.binned.duplicate_rows, 1);
    let window = (read.start_ns - 1_000_000_000, read.start_ns + 1_000_000_000);
    let (_, _, out) = converted(&read, 1.0, window);
    assert_eq!(out.samples.len(), 1);
    assert!(
        out.notes.iter().any(|n| n.contains(
            "0 rows without a value, 1 for a ring a sample already had and 0 with a bad ring"
        )),
        "{:?}",
        out.notes
    );
}

#[test]
fn a_clean_capture_has_no_row_note() {
    let read = export_only(VALUES).unwrap();
    let window = (read.start_ns - 1_000_000_000, read.start_ns + 1_000_000_000);
    let (_, _, out) = converted(&read, 1.0, window);
    assert!(out
        .notes
        .iter()
        .all(|n| !n.contains("rows without a value")));
}

#[test]
fn a_bin_outside_the_run_is_left_to_the_run_to_count() {
    let read = export_only(VALUES).unwrap();
    let window = (read.start_ns - 1_000_000_000, read.start_ns + 150_000_000);
    let (_, _, out) = converted(&read, 1.0, window);
    assert!(out.samples.is_empty());
    assert_eq!(out.rows[0].left_out, Some("outside_run"));
    assert_eq!(out.notes.len(), 1, "{:?}", out.notes);
    assert!(out.notes.iter().all(|n| !n.contains("Excluded")));
}

#[test]
fn a_bin_without_ioreport_is_left_out_and_said() {
    let read = export_only(VALUES).unwrap();
    let window = (read.start_ns - 1_000_000_000, read.start_ns + 1_000_000_000);
    let names: Vec<String> = read.counters.iter().map(|c| c.name.clone()).collect();
    let (layout, slots) = layout_for(&names, Some("G13X"), Some("Apple M1 Ultra"), None).unwrap();
    let out = to_samples(&read, &slots, layout.chip_units.len(), &[], window).unwrap();
    assert_eq!(out.samples.len(), 0);
    assert_eq!(out.rows[0].left_out, Some("no_ioreport"));
    assert!(
        out.notes.iter().all(|n| !n.contains("without IOReport")),
        "{:?}",
        out.notes
    );
}

#[test]
fn the_facts_carry_the_window_and_the_save_with_no_counts() {
    let f = facts(7, Duration::from_millis(300), 10, Duration::from_secs(2));
    assert_eq!(
        f,
        CaptureFacts {
            capture_start_ns: 7,
            pause: Duration::from_millis(300),
            limit_s: 10,
            bin_ms: 100,
            trace_stop_save: Duration::from_secs(2),
        }
    );
}

#[test]
fn the_save_note_says_which_save_it_was() {
    assert_eq!(
        save_note(Some(2.25), "Read."),
        "After the run, xctrace took 2.2 s more to stop and save its trace. Read."
    );
    assert_eq!(
        save_note(None, "Read."),
        "xctrace stopped at its limit and saved its trace before the run ended. Read."
    );
}

#[test]
fn the_export_note_says_how_much_cpu_the_export_took() {
    let scratch = Dir::new("cpu");
    let trace = Dir::new("cpu-trace");
    let mut tool = Tool::new(VALUES);
    let ticks = std::cell::Cell::new(0u64);
    let cpu = || {
        ticks.set(ticks.get() + 1);
        Some(Duration::from_secs(ticks.get() * 3 - 2))
    };
    let read = read_capture(&trace.0, &scratch.0, &mut tool.run(&scratch.0), &cpu).unwrap();
    assert!(read.how.contains("and 3 s of CPU"), "{}", read.how);
    let read = read_capture(&trace.0, &scratch.0, &mut tool.run(&scratch.0), &|| None).unwrap();
    assert!(!read.how.contains("CPU"), "{}", read.how);
    assert!(
        read.how.contains("it took 0 s, after the run"),
        "{}",
        read.how
    );
}

const FIXTURE_START: u64 = 1_792_107_333_566_893_056;

fn clock() -> Clock {
    let main = std::thread::current().id();
    let calls = std::sync::atomic::AtomicU32::new(0);
    Arc::new(move || {
        let late = FIXTURE_START + 1_000_000_000;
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
        .args(["-c", script, "sh", TRACE])
        .args([dir.0.join("capture.trace"), dir.0.join("pid")]);
    XctraceChip::new(Parts {
        chip: "Apple M1 Ultra".into(),
        slots: Vec::new(),
        n_units: 0,
        capture: Duration::from_secs(10),
        scratch: dir.0.clone(),
        record,
        export: Box::new(|_, _| bail!("export isn't called here")),
        reader,
        clock: clock(),
        limits,
        keep: None,
        context: Value::Null,
    })
}

fn with_slots(mut chip: XctraceChip) -> XctraceChip {
    let names: Vec<String> = ["F32 Utilization", "F16 Utilization"]
        .iter()
        .map(ToString::to_string)
        .collect();
    let (layout, slots) = layout_for(&names, Some("G13X"), Some("Apple M1 Ultra"), None).unwrap();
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
    fn clip_to_run(&mut self, start_ns: u64, end_ns: u64) {
        self.chip.clip_to_run(start_ns, end_ns);
    }
    fn settled(&mut self, kept: &[Sample], left_out: &[(&'static str, u64)]) {
        self.chip.settled(kept, left_out);
    }
    fn diagnostics(&self) -> Vec<(&'static str, Vec<u8>)> {
        self.chip.diagnostics()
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
    chip.diagnostics = json!({"diagnostics_version": 1});
    edit(&mut rows);
    Box::new(Replayed {
        chip,
        samples,
        rows,
        len,
        _dir: dir,
    })
}

const SAVES: &str = "echo Ctrl-C; trap 'cp -R \"$1\" \"$2\"; exit 0' INT; \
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
    let read = read_it(Path::new(TRACE), &dir.0, &mut |_, _| Ok(())).unwrap();
    let expect: f64 = names.iter().map(|n| mean_of(&read, n)).sum();
    assert!((out[0].values[0] - expect).abs() < 1e-9);
    let notes = chip.take_notes();
    assert!(notes
        .iter()
        .any(|n| n.starts_with("Experimental: xctrace chip counters")));
    assert!(
        notes
            .iter()
            .any(|n| n.starts_with("After the run, xctrace took")),
        "{notes:?}"
    );
    assert!(chip.take_notes().is_empty());
    let f = chip.capture_facts().unwrap();
    assert_eq!((f.limit_s, f.bin_ms), (10, 100));
    assert!(f.pause > Duration::ZERO && f.trace_stop_save > Duration::ZERO);
    assert_eq!(f.capture_start_ns, FIXTURE_START - 1_000_000_000);
    assert!(chip.finish().is_some());
    assert!(dir.0.join("capture.trace").exists());
    assert_eq!(
        (chip.label(), chip.chip(), chip.experimental()),
        (units::CHIP_LABEL, "Apple M1 Ultra", true)
    );
    chip.drain(&mut out).unwrap();
    assert_eq!(out.len(), 1);
    let (names, log) = (
        chip.diagnostics(),
        String::from_utf8(chip.diagnostics()[0].1.clone()),
    );
    assert_eq!(names[0].0, "xctrace.log");
    let log = log.unwrap();
    for want in [
        "command: ",
        "--- record.log\nCtrl-C",
        "exit: exit status 0",
        "stop: ",
        "save: ",
        "read: Its counter store",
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
fn diagnostics_json_fills_every_block_from_the_recorded_trace() {
    let dir = Dir::new("diag-json");
    let mut chip = with_slots(chip_with(&dir, SAVES, full_power(), limits(5_000, 5_000)));
    chip.p.context = json!({
        "profile": 4, "cache_key": "k", "xctrace_version": "xctrace version 27.0",
        "probe": {"from_cache": true}, "environment": {"macos": "26.1", "chip": "c", "cores": 48},
    });
    let mut out = Vec::new();
    chip.set(true, false, &mut out).unwrap();
    pause(350);
    chip.set(false, false, &mut out).unwrap();
    let files = chip.diagnostics();
    assert_eq!(files[1].0, "diagnostics.json");
    let j: Value = serde_json::from_slice(&files[1].1).unwrap();
    assert_eq!(j["diagnostics_version"], 1);
    let c = &j["capture"];
    assert_eq!(
        (c["exit_code"].as_i64(), c["signal"].is_null()),
        (Some(0), true)
    );
    assert_eq!(c["read"], "store");
    assert_eq!(c["limits"]["save_s"], 5);
    assert_eq!(c["saved_during_run"], false);
    assert!(c["record_command"].as_str().unwrap().contains("sh"));
    let list = j["counters"]["list"].as_array().unwrap();
    assert_eq!(j["counters"]["count"], list.len());
    assert_eq!(
        (
            j["counters"]["profile"].as_i64(),
            j["counters"]["cache_key"].as_str()
        ),
        (Some(4), Some("k"))
    );
    assert!(list.iter().all(|c| c["rings"].as_u64().unwrap() >= 1));
    assert!(list
        .iter()
        .any(|c| c["typical_rows"].as_f64().is_some_and(|t| t > 0.0)));
    let accelerators = j["rows"]["accelerators"].as_object().unwrap();
    let on_accelerators: u64 = accelerators.values().map(|v| v.as_u64().unwrap()).sum();
    assert!(!accelerators.is_empty());
    assert_eq!(
        j["rows"]["value_rows"].as_u64().unwrap(),
        on_accelerators + j["rows"]["skipped"].as_u64().unwrap()
    );
    assert_eq!(j["rows"]["reused_index_store"], 0);
    assert_eq!(j["rows"]["reused_index_samples"], 0);
    assert!(j["rows"]["bins_with_rows"].as_u64().unwrap() > 0);
    assert!(
        j.get("bins").is_none(),
        "the run settles the bins, not the source"
    );
    assert_eq!(j["probe"]["from_cache"], true);
    assert_eq!(j["environment"]["cores"], 48);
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
    assert!(dir.0.join("diagnostics.json").exists());
    let said = crate::collect::SAID.with(|s| s.borrow().clone());
    let want = format!("diescope: xctrace's records stay in {}", dir.0.display());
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
    assert!(keep.0.join("xctrace.log").exists() && keep.0.join("diagnostics.json").exists());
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
    assert!(keep.0.join("diagnostics.json").exists());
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
    let script = "printf 'Ctrl-C \\377\\376\\n'; trap 'cp -R \"$1\" \"$2\"; exit 0' INT; \
                  while :; do sleep 0.05; done";
    let mut chip = with_slots(chip_with(&dir, script, full_power(), limits(5_000, 5_000)));
    let mut out = Vec::new();
    chip.set(true, false, &mut out).unwrap();
    pause(350);
    chip.set(false, false, &mut out).unwrap();
    let kept = chip.diagnostics()[0].1.clone();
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
fn a_diagnostic_file_that_cannot_be_written_stops_the_move_and_is_named() {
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
        e.contains(&format!("xctrace's records are in {}", dir.0.display())),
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
    let script = "echo Ctrl-C; trap 'mkdir \"$2\"; exit 0' INT; while :; do sleep 0.05; done";
    let mut chip = with_slots(chip_with(&dir, script, full_power(), limits(5_000, 5_000)));
    let mut out = Vec::new();
    chip.set(true, false, &mut out).unwrap();
    pause(250);
    let e = chip.set(false, false, &mut out).map_err(why).unwrap_err();
    assert!(e.contains("xctrace's records are in"), "{e}");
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
    let script = "echo Ctrl-C; sleep 0.2; cp -R \"$1\" \"$2\"";
    let mut chip = with_slots(chip_with(&dir, script, full_power(), limits(5_000, 5_000)));
    let mut out = Vec::new();
    chip.set(true, false, &mut out).unwrap();
    pause(700);
    chip.set(false, false, &mut out).unwrap();
    assert_eq!(out.len(), 1);
    let notes = chip.take_notes();
    assert!(
        notes.iter().any(|n| n
            .starts_with("xctrace stopped at its limit and saved its trace before the run ended")),
        "{notes:?}"
    );
    assert_eq!(
        chip.capture_facts().unwrap().trace_stop_save,
        Duration::ZERO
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
        e.contains(&format!("xctrace's records are in {}", dir.0.display())),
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
    let pid = chip.child.as_ref().unwrap().id();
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
    let script = "echo $$ > \"$3\"; exec sleep 30";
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
    let pid = chip.child.as_ref().unwrap().id();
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
            "diescope: xctrace's records stay in {}",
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
    let script = "echo Ctrl-C; trap 'mkdir \"$2\"; exit 0' INT; while :; do sleep 0.05; done";
    let mut chip = with_slots(chip_with(&dir, script, full_power(), limits(5_000, 5_000)));
    chip.p.keep = Some(keep.0.clone());
    let mut out = Vec::new();
    chip.set(true, false, &mut out).unwrap();
    pause(250);
    let e = chip.set(false, false, &mut out).map_err(why).unwrap_err();
    assert!(
        e.contains(&format!("xctrace's records are in {}", keep.0.display())),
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
            "diescope: xctrace's records stay in {}",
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
    let pid = chip.child.as_ref().unwrap().id();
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
        gpu_mj: None,
        energy_mj: None,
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
    let (_, mut source) = open(
        &chip,
        family.as_deref(),
        info.cores,
        &macos,
        crate::collect::Capture {
            limit: Duration::from_secs(2),
            keep: None,
        },
    )
    .unwrap();
    let mut out = Vec::new();
    source.set(true, false, &mut out).unwrap();
    pause(3_000);
    let stopped = source.set(false, false, &mut out);
    let notes = source.take_notes();
    assert!(
        notes
            .iter()
            .any(|n| n.contains("counter store") || n.contains("export")),
        "{notes:?}"
    );
    assert!(stopped.is_ok() || format!("{:#}", stopped.unwrap_err()).contains("no samples"));
    assert!(source.capture_facts().is_some());
    source.keep_records(true).unwrap();
    drop(source);
}

#[test]
fn every_held_capture_passes_the_trust_rule() {
    let m1 = include_str!("../testdata/m1ultra_counter_info.xml");
    let m4 = include_str!("../testdata/m4max_counter_info.xml");
    let held = [
        (m1, include_str!("../testdata/m1ultra_counter_values.xml")),
        (m1, VALUES),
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
    let scratch = Dir::new("held");
    let mut tool = Tool::new(VALUES);
    let store = read_it(Path::new(TRACE), &scratch.0, &mut tool.run(&scratch.0)).unwrap();
    assert!(tool.calls.is_empty());
    assert_eq!(store.binned.reused_index_rows, 0);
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
        ("echo $$ > \"$3\"; exec sleep 30", 300),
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
    let script = "sleep 0.4; echo Ctrl-C; trap 'cp -R \"$1\" \"$2\"; exit 0' INT; \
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
    let on = chip.on_ns.unwrap();
    assert!(on >= before + 400_000_000, "{}", on - before);
    assert!(on < crate::time::now_ns() + 1);
    chip.abort();
}

#[test]
fn the_save_time_is_xctrace_s_alone_not_the_thread_s_stop() {
    let dir = Dir::new("save-time");
    let script = "echo Ctrl-C; trap 'sleep 0.3; cp -R \"$1\" \"$2\"; exit 0' INT; \
                  while :; do sleep 0.05; done";
    let slow: Reader = Box::new(|| {
        std::thread::sleep(Duration::from_millis(1_500));
        None
    });
    let mut chip = with_slots(chip_with(&dir, script, slow, limits(5_000, 5_000)));
    chip.set(true, false, &mut Vec::new()).unwrap();
    pause(250);
    let _ = chip.set(false, false, &mut Vec::new());
    let saved = chip.capture_facts().unwrap().trace_stop_save;
    assert!(saved >= Duration::from_millis(300), "{saved:?}");
    assert!(saved < Duration::from_millis(900), "{saved:?}");
}

#[test]
fn a_child_without_a_start_time_is_a_bug_named_and_the_child_is_released() {
    let dir = Dir::new("invariant");
    let mut chip = chip_with(&dir, SAVES, full_power(), limits(5_000, 5_000));
    let child = Command::new("sleep").arg("30").spawn().unwrap();
    let pid = child.id();
    chip.child = Some(child);
    let e = chip
        .set(false, false, &mut Vec::new())
        .map_err(why)
        .unwrap_err();
    assert!(e.contains("a child but no start time"), "{e}");
    assert!(chip.child.is_some() && !chip.done);
    drop(chip);
    assert!(!xctrace::running(pid));
}

const RECORDED_RUNS: [(&str, &str, &str); 2] = [
    (
        "m4max_full",
        include_str!("../../../testdata/m4max_full/counters.csv"),
        include_str!("../../../testdata/m4max_full/diagnostics.json"),
    ),
    (
        "m4max_generate",
        include_str!("../../../testdata/m4max_generate/counters.csv"),
        include_str!("../../../testdata/m4max_generate/diagnostics.json"),
    ),
];

fn keys(v: &Value) -> Vec<&str> {
    v.as_object().unwrap().keys().map(String::as_str).collect()
}

#[test]
fn the_diagnostics_have_the_blocks_of_the_recorded_m4_max_runs() {
    let dir = Dir::new("diag-shape");
    let mut chip = with_slots(chip_with(&dir, SAVES, full_power(), limits(5_000, 5_000)));
    chip.p.context = json!({
        "profile": 13, "cache_key": "k", "xctrace_version": "xctrace version 27.2",
        "probe": {"from_cache": true}, "environment": {"macos": "27.2.1", "chip": "c", "cores": 40},
    });
    let mut out = Vec::new();
    chip.set(true, false, &mut out).unwrap();
    pause(350);
    chip.set(false, false, &mut out).unwrap();
    chip.settled(&out, &[]);
    let ours: Value = serde_json::from_slice(&chip.diagnostics()[1].1).unwrap();
    for (name, _, recorded) in RECORDED_RUNS {
        let recorded: Value = serde_json::from_str(recorded).unwrap();
        assert_eq!(keys(&recorded), keys(&ours), "{name}");
        let theirs = keys(&recorded["bins"]);
        for k in keys(&ours["bins"]) {
            assert!(
                theirs.contains(&k) || k.starts_with("left_out"),
                "{name}: {k}"
            );
        }
        assert_eq!(recorded["diagnostics_version"], ours["diagnostics_version"]);
    }
}

#[test]
fn the_recorded_runs_leave_bins_out_only_for_reasons_the_run_knows() {
    let known = [
        units::Why::Outside,
        units::Why::Partial,
        units::Why::Incomplete,
        units::Why::Missing,
        units::Why::NoIoreport,
    ]
    .map(units::Why::slug);
    for (name, csv, _) in RECORDED_RUNS {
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
