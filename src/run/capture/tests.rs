use super::*;

const S: u64 = 1_000_000_000;

fn facts() -> CaptureFacts {
    CaptureFacts {
        capture_start_ns: 14 * S + 300_000_000,
        pause: Duration::from_millis(2_300),
        limit_s: 10,
        bin_ms: 100,
        outside: 30,
        fewer_rings: 2,
        under_95_pct: 3,
        ioreport_missing: 1,
        trace_stop_save: Duration::from_millis(97_200),
    }
}

fn bin(start_ns: u64) -> Sample {
    Sample {
        start_ns,
        end_ns: start_ns + 100_000_000,
        values: vec![50.0],
    }
}

/// Every note is the feature's text with the run's own numbers: the window from the kept
/// bins' ends against the capture's start, the bins by reason with their sum, the start
/// against the run's, the pause and the save.
#[test]
fn each_note_is_the_features_text_with_the_runs_numbers() {
    let f = facts();
    let kept = [
        bin(f.capture_start_ns + 100_000_000),
        bin(f.capture_start_ns + 9_200_000_000),
    ];
    let n = notes(&f, &kept, 10 * S, 2.0);
    assert_eq!(
        n,
        [
            "Chip counters: xctrace capture, experimental; window: 0.1 to 9.3 s after the counters started; capture limit: 10 s",
            "Capture bins left out: 36 of 100 ms; outside the run: 30; counter from fewer ring buffers than the chip has: 2; counter under 95% of its rows: 3; IOReport missing: 1",
            "Capture start: requested 2 s; actual 4.3 s; capture limit: 10 s. Clock and power sampling pause: 2.3 s",
            "Trace stop and save after run: 97.2 s",
        ]
    );
}

/// A capture that started before the command says by how much, not 0.0 s.
#[test]
fn a_capture_that_started_before_the_run_reports_a_negative_start() {
    let f = CaptureFacts {
        capture_start_ns: 8 * S,
        ..facts()
    };
    let n = notes(&f, &[], 10 * S, 2.0);
    assert!(n[2].contains("actual -2.0 s"), "{}", n[2]);
}

/// Other numbers give other words, so no note is copied text: a different limit, start,
/// pause, window and counts change exactly their own parts, and a fractional request
/// reads as it was typed.
#[test]
fn the_notes_follow_the_numbers() {
    let f = CaptureFacts {
        capture_start_ns: 3 * S,
        pause: Duration::from_millis(400),
        limit_s: 60,
        outside: 0,
        fewer_rings: 0,
        under_95_pct: 0,
        ioreport_missing: 0,
        trace_stop_save: Duration::from_millis(5_000),
        ..facts()
    };
    let n = notes(&f, &[bin(5 * S)], 0, 0.5);
    assert_eq!(
        n[0],
        "Chip counters: xctrace capture, experimental; window: 2.0 to 2.1 s after the counters started; capture limit: 60 s"
    );
    assert_eq!(
        n[1],
        "Capture bins left out: 0 of 100 ms; outside the run: 0; counter from fewer ring buffers than the chip has: 0; counter under 95% of its rows: 0; IOReport missing: 0"
    );
    assert_eq!(
        n[2],
        "Capture start: requested 0.5 s; actual 3.0 s; capture limit: 60 s. Clock and power sampling pause: 0.4 s"
    );
    assert_eq!(n[3], "Trace stop and save after run: 5.0 s");
}

/// A capture none of whose bins counted has no window to state, and says so instead.
#[test]
fn a_capture_with_no_counted_bin_has_no_window() {
    let n = notes(&facts(), &[], 0, 0.0);
    assert_eq!(
        n[0],
        "Chip counters: xctrace capture, experimental; no bin counted; capture limit: 10 s"
    );
}

#[test]
fn a_capture_at_seconds_starts_once_when_due() {
    let at = Some(2.0);
    let t = |ms| Duration::from_millis(ms);
    assert!(!capture_due(at, false, t(1_999)));
    assert!(capture_due(at, false, t(2_000)));
    assert!(!capture_due(at, true, t(9_000)));
    assert!(!capture_due(None, false, t(9_000)));
}

#[test]
fn the_reasons_a_capture_has_no_numbers_give_the_run_s_times() {
    assert_eq!(
        ended_while_starting(3 * S + 400_000_000, Duration::from_millis(2_000)),
        "the command ended while xctrace was starting; its end was seen 3.4 s into the run, up to 2.0 s after it came"
    );
    assert_eq!(
        no_capture_reason(5.0, 3 * S + 40_000_000),
        "the xctrace capture was due 5 s into the run, and the command ended at 3.0 s before it started"
    );
}

#[test]
fn the_bins_left_out_sum_their_four_reasons() {
    let f = CaptureFacts {
        outside: 1,
        fewer_rings: 0,
        under_95_pct: 3,
        ioreport_missing: 0,
        ..facts()
    };
    assert_eq!(
        notes(&f, &[], 0, 0.0)[1],
        "Capture bins left out: 4 of 100 ms; outside the run: 1; counter from fewer ring buffers than the chip has: 0; counter under 95% of its rows: 3; IOReport missing: 0"
    );
}

mod runs {
    use super::*;
    use crate::collect::{fake, ChipSource};
    use crate::run::live::Live;
    use crate::run::ChipStop;
    use anyhow::Result;
    use serde_json::Value;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    const MS: u64 = 1_000_000;
    const CHIP_LABEL: &str = "xctrace";

    /// A capture that gives bins at offsets (start, end in ms) from when it was turned on,
    /// when it is turned off.
    struct Fake {
        bins: Vec<(u64, u64)>,
        on_bins: Vec<(u64, u64)>,
        units: usize,
        len: usize,
        on: u64,
        facts: Option<CaptureFacts>,
        start: Result<u64, &'static str>,
        off_called: Arc<AtomicBool>,
        aborted: Arc<AtomicBool>,
        keep: Result<(), &'static str>,
        files: Vec<(&'static str, Vec<u8>)>,
        stored: Arc<std::sync::Mutex<Option<bool>>>,
        scratch: Option<std::path::PathBuf>,
        rows: Vec<crate::collect::CounterRow>,
    }

    impl Fake {
        /// A capture of `layout` that starts at once, gives `bins` when turned off and
        /// keeps its records.
        fn new(layout: &crate::collect::Layout, bins: &[(u64, u64)]) -> Fake {
            Fake {
                bins: bins.to_vec(),
                on_bins: Vec::new(),
                units: layout.chip_units.len(),
                len: layout.len() - layout.engines.len(),
                on: 0,
                facts: None,
                start: Ok(0),
                off_called: Arc::default(),
                aborted: Arc::default(),
                keep: Ok(()),
                files: Vec::new(),
                stored: Arc::default(),
                scratch: None,
                rows: Vec::new(),
            }
        }

        fn sample(&self, a: u64, b: u64) -> Sample {
            Sample {
                start_ns: self.on + a * MS,
                end_ns: self.on + b * MS,
                values: (0..self.len)
                    .map(|i| if i < self.units { 50.0 } else { f64::NAN })
                    .collect(),
            }
        }
    }

    impl ChipSource for Fake {
        fn label(&self) -> &'static str {
            CHIP_LABEL
        }
        fn chip(&self) -> &str {
            "Apple M1 Ultra"
        }
        fn set(&mut self, on: bool, _: bool, out: &mut Vec<Sample>) -> Result<()> {
            if on {
                let wait = self.start.map_err(anyhow::Error::msg)?;
                std::thread::sleep(std::time::Duration::from_millis(wait));
                self.on = crate::time::now_ns();
                let early: Vec<_> = self
                    .on_bins
                    .iter()
                    .map(|&(a, b)| self.sample(a, b))
                    .collect();
                out.extend(early);
                return Ok(());
            }
            self.off_called.store(true, Ordering::SeqCst);
            out.extend(self.bins.iter().map(|&(a, b)| self.sample(a, b)));
            self.facts = Some(CaptureFacts {
                capture_start_ns: self.on,
                ..facts()
            });
            Ok(())
        }
        fn drain(&mut self, _: &mut Vec<Sample>) -> Result<()> {
            Ok(())
        }
        fn capture_facts(&self) -> Option<CaptureFacts> {
            self.facts.clone()
        }
        fn counter_rows(&self) -> Vec<crate::collect::CounterRow> {
            let on = self.on;
            let mut rows = self.rows.clone();
            for r in &mut rows {
                (r.start_ns, r.end_ns) = (on + r.start_ns, on + r.end_ns);
            }
            rows
        }
        fn experimental(&self) -> bool {
            true
        }
        fn abort(&mut self) {
            self.aborted.store(true, Ordering::SeqCst);
        }
        fn diagnostics(&self) -> Vec<(&'static str, Vec<u8>)> {
            self.files.clone()
        }
        fn keep_records(&mut self, stored: bool) -> Result<()> {
            *self.stored.lock().unwrap() = Some(stored);
            match (stored, &self.scratch) {
                (true, Some(dir)) => std::fs::remove_dir_all(dir)?,
                (false, Some(dir)) => crate::collect::say(format!(
                    "{} {}",
                    crate::collect::RECORDS_STAY,
                    dir.display()
                )),
                _ => {}
            }
            self.keep.map_err(anyhow::Error::msg)
        }
    }

    struct Done {
        report: Value,
        off_called: bool,
        aborted: bool,
        folder: std::collections::BTreeMap<String, String>,
    }

    /// A run of `command` with the capture above, its report read back.
    fn run(command: &str, bins: &[(u64, u64)], signalled: &dyn Fn() -> bool) -> Done {
        run_with(command, bins, signalled, Vec::new(), Vec::new(), &[])
    }

    fn run_with(
        command: &str,
        bins: &[(u64, u64)],
        signalled: &dyn Fn() -> bool,
        rows: Vec<crate::collect::CounterRow>,
        files: Vec<(&'static str, Vec<u8>)>,
        on_bins: &[(u64, u64)],
    ) -> Done {
        let gpu = fake::open();
        let layout = gpu.layout.clone();
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "diescope-capture-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let args = ["--counters", "xctrace", "--report", dir.to_str().unwrap()];
        let mut args = args.to_vec();
        args.extend(command.split(' '));
        let opts = crate::parse_args::<crate::run::Options>(&args).unwrap();
        let (off_called, aborted) = (Arc::default(), Arc::default());
        let chip = Fake {
            off_called: Arc::clone(&off_called),
            aborted: Arc::clone(&aborted),
            files,
            rows,
            on_bins: on_bins.to_vec(),
            ..Fake::new(&layout, bins)
        };
        let mut live = Live::begin(&opts, gpu, layout, Box::new(chip)).unwrap();
        let ended = live.wait();
        let t_end = live.stop_with(signalled);
        live.conclude(ended, t_end).unwrap();
        let text = std::fs::read_to_string(dir.join("report.json")).unwrap();
        let folder = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.is_file())
            .map(|p| {
                let name = p.file_name().unwrap().to_string_lossy().into_owned();
                (name, std::fs::read_to_string(&p).unwrap())
            })
            .collect();
        std::fs::remove_dir_all(&dir).unwrap();
        Done {
            folder,
            report: serde_json::from_str(&text).unwrap(),
            off_called: off_called.load(Ordering::SeqCst),
            aborted: aborted.load(Ordering::SeqCst),
        }
    }

    struct Kept {
        code: String,
        stored: Option<bool>,
        report: bool,
    }

    /// A run of `true` with `report` asked for or not, whose chip keeps its records as
    /// `keep` says and offers `files` to the report folder.
    fn kept(
        name: &str,
        report: bool,
        keep: Result<(), &'static str>,
        files: Vec<(&'static str, Vec<u8>)>,
        scratch: Option<std::path::PathBuf>,
    ) -> Kept {
        let gpu = fake::open();
        let layout = gpu.layout.clone();
        let dir = std::env::temp_dir().join(format!("diescope-kept-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut args = vec!["--counters", "xctrace"];
        let to = dir.to_str().unwrap().to_string();
        if report {
            args.extend(["--report", &to]);
        }
        args.push("true");
        let opts = crate::parse_args::<crate::run::Options>(&args).unwrap();
        let stored = Arc::default();
        let chip = Fake {
            keep,
            files,
            stored: Arc::clone(&stored),
            scratch: scratch.clone(),
            ..Fake::new(&layout, &[(0, 100)])
        };
        let mut live = Live::begin(&opts, gpu, layout, Box::new(chip)).unwrap();
        let ended = live.wait();
        let t_end = live.stop_with(&|| false);
        let code = live.conclude(ended, t_end).unwrap();
        let done = Kept {
            code: format!("{code:?}"),
            stored: *stored.lock().unwrap(),
            report: dir.join("report.json").exists(),
        };
        let _ = std::fs::remove_dir_all(&dir);
        done
    }

    fn code(n: u8) -> String {
        format!("{:?}", std::process::ExitCode::from(n))
    }

    #[test]
    fn a_retention_failure_fails_the_run_and_keeps_the_report() {
        let d = kept(
            "retention",
            true,
            Err("retention failed: the files are in /x"),
            Vec::new(),
            None,
        );
        assert_eq!((d.code, d.stored, d.report), (code(3), Some(true), true));
        let said = crate::collect::SAID.with(|s| s.borrow().clone());
        assert!(
            said.iter()
                .any(|m| m == "diescope: retention failed: the files are in /x"),
            "{said:?}"
        );
    }

    #[test]
    fn a_diagnostic_file_that_reads_back_empty_fails_the_run_and_keeps_the_scratch_folder() {
        let scratch =
            std::env::temp_dir().join(format!("diescope-kept-scratch-{}", std::process::id()));
        std::fs::create_dir_all(&scratch).unwrap();
        std::fs::write(scratch.join("capture.trace"), "t").unwrap();
        let files = vec![("diagnostics.json", Vec::new())];
        let d = kept("empty-readback", true, Ok(()), files, Some(scratch.clone()));
        assert_eq!((d.code, d.stored), (code(3), Some(false)));
        assert!(scratch.join("capture.trace").exists());
        let said = crate::collect::SAID.with(|s| s.borrow().clone());
        let want = format!("{} {}", crate::collect::RECORDS_STAY, scratch.display());
        assert_eq!(said.iter().filter(|m| **m == want).count(), 1, "{said:?}");
        let _ = std::fs::remove_dir_all(&scratch);
    }

    #[test]
    fn a_report_that_cannot_be_written_asks_the_source_to_name_its_records() {
        let files = vec![("no/such/folder.json", b"x".to_vec())];
        let d = kept("unwritable", true, Ok(()), files, None);
        assert_eq!((d.code, d.stored), (code(3), Some(false)));
    }

    #[test]
    fn a_run_is_told_whether_its_records_were_stored() {
        let with = kept(
            "stored",
            true,
            Ok(()),
            vec![("x.json", b"{}".to_vec())],
            None,
        );
        assert_eq!((with.code, with.stored), (code(0), Some(true)));
        let without = kept("unstored", false, Ok(()), Vec::new(), None);
        assert_eq!((without.code, without.stored), (code(0), Some(false)));
    }

    fn notes(r: &Value) -> String {
        r["notes"].to_string()
    }

    /// A capture carried through the run's summary and report: the source label, a
    /// number for DIE-Util, the coverage that makes it partial, and the capture's notes.
    /// Of four bins, one crosses the run's start and one its end, so the two left out
    /// are counted as outside the run and the window is the two inside.
    #[test]
    fn a_capture_is_summarized_and_reported_with_its_notes() {
        let bins = [(0, 100), (100, 200), (200, 300), (300, 10_000)];
        let d = run("sleep 0.5", &bins, &|| false);
        let r = &d.report;
        assert_eq!(r["measurement"]["chip_source"], CHIP_LABEL);
        assert_eq!(r["results"]["die_util_pct"].as_f64().unwrap().round(), 50.0);
        let coverage = r["results"]["chip_coverage"].as_f64().unwrap();
        let run_s = r["elapsed_s"].as_f64().unwrap();
        assert!(
            (coverage - 0.2 / run_s).abs() < 0.02,
            "{coverage} of {run_s} s"
        );
        assert!(crate::run::render::ran(1.0, "g", "c", Some(coverage)).contains("partial"));
        let n = notes(r);
        assert!(
            n.contains("window: 0.1 to 0.3 s after the counters started"),
            "{n}"
        );
        assert!(n.contains("outside the run: 32"), "{n}");
        assert!(!n.contains("slowdown"), "{n}");
        assert!(d.off_called && !d.aborted);
    }

    /// Every figure the report writes about the counters comes back from the files beside
    /// it: the kept bins in counters.csv give the coverage and the mean DIE-Util is the
    /// mean of their values, and the chip's own file is written as given.
    #[test]
    fn the_counter_figures_come_back_from_the_files_the_run_writes() {
        use crate::collect::CounterRow;
        let bins = [(0, 100), (100, 200), (200, 300)];
        let row = |a: u64, b: u64, left_out| CounterRow {
            start_ns: a * MS,
            end_ns: b * MS,
            id: 7,
            name: "FP32 active".into(),
            samples: 10,
            incomplete: 0,
            rows: 10,
            mean: Some(50.0),
            left_out,
        };
        let rows = vec![
            row(0, 100, Some("outside_run")),
            row(100, 200, None),
            row(200, 300, None),
        ];
        let files = vec![("diagnostics.json", b"{\"bins\":3}".to_vec())];
        let d = run_with("sleep 0.5", &bins, &|| false, rows, files, &[]);
        assert_eq!(d.folder["diagnostics.json"], "{\"bins\":3}");
        assert!(d.folder.contains_key("gpu_util.csv"));
        let csv = &d.folder["counters.csv"];
        let mut lines = csv.lines();
        assert_eq!(
            lines.next().unwrap(),
            "t_start_s,t_end_s,counter_id,counter_name,samples,incomplete_samples,mean,kept,reason,rows"
        );
        let cells: Vec<Vec<&str>> = lines
            .map(|l| l.splitn(10, ',').collect::<Vec<_>>())
            .collect();
        assert_eq!(cells.len(), 3);
        assert!(cells[0].join(",").contains("false,outside_run"), "{csv}");
        let kept: f64 = cells
            .iter()
            .filter(|c| c.last().is_some_and(|_| c.join(",").contains(",true,")))
            .map(|c| c[1].parse::<f64>().unwrap() - c[0].parse::<f64>().unwrap())
            .sum();
        let run_s = d.report["elapsed_s"].as_f64().unwrap();
        let coverage = d.report["results"]["chip_coverage"].as_f64().unwrap();
        assert!(
            (coverage - kept / run_s).abs() < 0.02,
            "{coverage} vs {kept}/{run_s}"
        );
        assert_eq!(
            d.report["results"]["die_util_pct"]
                .as_f64()
                .unwrap()
                .round(),
            50.0
        );
    }

    /// The method review's replay: a capture starting before the run, with bins at
    /// 100% and 0%, the run from 50 ms. The bin across the start is left out whole, so the
    /// coverage is partial, not 100% from a clipped bin.
    #[test]
    fn a_bin_across_the_run_s_start_is_left_out_whole() {
        let mut s = vec![
            Sample {
                start_ns: 0,
                end_ns: 100 * MS,
                values: vec![100.0],
            },
            Sample {
                start_ns: 100 * MS,
                end_ns: 200 * MS,
                values: vec![0.0],
            },
        ];
        let out = within_run(&mut s, 50 * MS, 200 * MS);
        assert_eq!((out, s.len()), (1, 1));
        assert_eq!(s[0].start_ns, 100 * MS);
    }

    #[test]
    fn a_bin_across_the_run_s_end_is_left_out_whole() {
        let mut s = vec![
            Sample {
                start_ns: 100 * MS,
                end_ns: 200 * MS,
                values: vec![0.0],
            },
            Sample {
                start_ns: 150 * MS,
                end_ns: 250 * MS,
                values: vec![100.0],
            },
        ];
        assert_eq!(within_run(&mut s, 0, 200 * MS), 1);
        assert_eq!(s.len(), 1);
        assert_eq!(within_run(&mut s, 100 * MS, 200 * MS), 0);
    }

    /// A signal before the stop, with the command already gone, leaves no numbers and
    /// the report: xctrace is never asked to stop again.
    #[test]
    fn a_signal_before_the_stop_gives_a_report_with_no_chip_numbers() {
        let d = run("true", &[(0, 100)], &|| true);
        assert!(d.report["results"]["die_util_pct"].is_null());
        assert!(notes(&d.report).contains(XCTRACE_CUT_BY_STOP));
        assert!(d.aborted && !d.off_called);
    }

    /// A signal after the capture has already given samples leaves none of them, so the
    /// report has no DIE-Util from a bin a cut capture may have half filled.
    #[test]
    fn a_signal_after_a_nonempty_drain_reports_no_die_util() {
        let d = run_with("true", &[], &|| true, Vec::new(), Vec::new(), &[(0, 100)]);
        assert!(d.report["results"]["die_util_pct"].is_null());
        assert!(notes(&d.report).contains(XCTRACE_CUT_BY_STOP));
    }

    /// A signal that comes during the save: the samples that save gave are taken back.
    #[test]
    fn a_signal_during_the_save_takes_back_the_samples() {
        let polls = std::cell::Cell::new(0);
        let signalled = || {
            polls.set(polls.get() + 1);
            polls.get() > 1
        };
        let d = run("sleep 0.3", &[(100, 200)], &signalled);
        assert!(d.report["results"]["die_util_pct"].is_null());
        assert!(notes(&d.report).contains(XCTRACE_CUT_BY_STOP));
        assert!(d.off_called && d.aborted);
    }

    /// A chip that starts after `start` ms, or fails to, for a run of `args`; `check`
    /// sees the run once the command has ended and the counters have been stopped.
    fn with_live(args: &[&str], start: Result<u64, &'static str>, check: impl FnOnce(&Live)) {
        let gpu = fake::open();
        let layout = gpu.layout.clone();
        let mut all = vec!["--counters", "xctrace"];
        all.extend(args);
        let opts = crate::parse_args::<crate::run::Options>(&all).unwrap();
        let chip = Fake {
            start,
            ..Fake::new(&layout, &[])
        };
        let mut live = Live::begin(&opts, gpu, layout, Box::new(chip)).unwrap();
        let ended = live.wait();
        let t_end = live.stop_with(&|| false);
        check(&live);
        assert!(ended.is_some() && t_end > 0);
    }

    /// What a run that fails after the counters opened left with the source: whether it
    /// was told its records weren't stored, and what was said about keeping them.
    fn failed_run(
        args: &[&str],
        start: Result<u64, &'static str>,
        keep: Result<(), &'static str>,
    ) -> (Option<bool>, Vec<String>) {
        let gpu = fake::open();
        let layout = gpu.layout.clone();
        let mut all = vec!["--counters", "xctrace"];
        all.extend(args);
        let opts = crate::parse_args::<crate::run::Options>(&all).unwrap();
        let stored = Arc::default();
        let chip = Fake {
            start,
            keep,
            stored: Arc::clone(&stored),
            ..Fake::new(&layout, &[])
        };
        if let Ok(mut live) = Live::begin(&opts, gpu, layout, Box::new(chip)) {
            let ended = live.wait();
            let t_end = live.stop_with(&|| false);
            live.conclude(ended, t_end).unwrap();
        }
        let said = crate::collect::SAID.with(|s| s.borrow().clone());
        let stored = *stored.lock().unwrap();
        (stored, said)
    }

    #[test]
    fn a_run_that_fails_after_the_counters_opened_releases_the_records() {
        let lost = "retention failed: the files are in /x";
        let runs: [(&str, &[&str], Result<u64, &str>); 3] = [
            ("startup", &["true"], Err("xctrace said no")),
            ("spawn", &["/no/such/command"], Ok(0)),
            ("measurement", &["--capture-at", "5", "true"], Ok(0)),
        ];
        for (why, args, start) in runs {
            let (stored, said) = failed_run(args, start, Err(lost));
            assert_eq!(stored, Some(false), "{why}");
            assert!(said.iter().any(|m| m.contains(lost)), "{why}: {said:?}");
        }
    }

    /// A command that ends while xctrace is still starting is told apart from one that
    /// ended after: the first has no numbers and says why.
    #[test]
    fn a_command_that_ends_while_the_capture_starts_says_so() {
        with_live(&["--capture-at", "0.1", "sleep", "0.3"], Ok(600), |l| {
            let Some(ChipStop::Failed(why)) = &l.chip_stop else {
                panic!("{:?}", l.chip_stop);
            };
            assert!(
                why.starts_with("the command ended while xctrace was starting"),
                "{why}"
            );
        });
    }

    /// The command ending just after a start that finished is not the start's doing.
    #[test]
    fn a_command_that_ends_after_the_capture_started_is_not_cut() {
        with_live(&["--capture-at", "0.1", "sleep", "0.6"], Ok(0), |l| {
            assert!(l.chip_stop.is_none(), "{:?}", l.chip_stop);
            assert!(l.capture_from.is_some());
        });
    }

    #[test]
    fn a_capture_that_fails_to_start_stops_the_counters_with_its_reason() {
        with_live(
            &["--capture-at", "0.1", "sleep", "0.5"],
            Err("xctrace said no"),
            |l| {
                assert_eq!(
                    l.chip_stop,
                    Some(ChipStop::Failed("xctrace said no".into()))
                );
            },
        );
    }

    #[test]
    fn a_command_that_ends_before_the_capture_is_due_never_starts_it() {
        with_live(&["--capture-at", "5", "true"], Ok(0), |l| {
            assert!(l.capture_from.is_none() && l.chip_stop.is_none());
        });
    }
}
