use super::*;

const S: u64 = 1_000_000_000;

fn facts() -> CaptureFacts {
    CaptureFacts {
        capture_start_ns: 14 * S + 300_000_000,
        pause: Duration::from_millis(2_300),
        limit_s: 10,
        bin_ms: 100,
    }
}

fn left(counts: &[(&'static str, u64)]) -> Vec<Discard> {
    counts
        .iter()
        .flat_map(|&(reason, n)| {
            (0..n).map(move |i| Discard {
                start_ns: i * 100_000_000,
                end_ns: (i + 1) * 100_000_000,
                reason,
            })
        })
        .collect()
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
    let everything = left(&[
        (OUTSIDE_RUN, 30),
        (INCOMPLETE_RINGS, 2),
        (PARTIAL_ROWS, 3),
        (NO_IOREPORT, 1),
    ]);
    let kept = [
        bin(f.capture_start_ns + 100_000_000),
        bin(f.capture_start_ns + 9_200_000_000),
    ];
    let n = notes(&f, &kept, &everything, 10 * S, 2.0);
    assert_eq!(
        n,
        [
            "Chip counters: xctrace capture, experimental, undocumented counter path; window: 0.1 to 9.3 s after the counters started; capture limit: 10 s",
            "Capture bins left out: 36 of 100 ms; outside the run: 30; unusable sample: 0; cut by signal: 0; counter from fewer ring buffers than the chip has: 2; counter under 95% of its rows: 3; IOReport missing: 1; counter missing: 0; counter with no mean: 0; counter mean not finite: 0; no sample emitted: 0",
            "Capture start: requested 2 s; actual 4.3 s; capture limit: 10 s; IOReport pause: 2.3 s",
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
    let n = notes(&f, &[], &[], 10 * S, 2.0);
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
        ..facts()
    };
    let n = notes(&f, &[bin(5 * S)], &[], 0, 0.5);
    assert_eq!(
        n[0],
        "Chip counters: xctrace capture, experimental, undocumented counter path; window: 2.0 to 2.1 s after the counters started; capture limit: 60 s"
    );
    assert_eq!(
        n[1],
        "Capture bins left out: 0 of 100 ms; outside the run: 0; unusable sample: 0; cut by signal: 0; counter from fewer ring buffers than the chip has: 0; counter under 95% of its rows: 0; IOReport missing: 0; counter missing: 0; counter with no mean: 0; counter mean not finite: 0; no sample emitted: 0"
    );
    assert_eq!(
        n[2],
        "Capture start: requested 0.5 s; actual 3.0 s; capture limit: 60 s; IOReport pause: 0.4 s"
    );
    assert_eq!(n.len(), 3);
}

/// A capture none of whose bins counted has no window to state, and says so instead.
#[test]
fn a_capture_with_no_counted_bin_has_no_window() {
    let n = notes(&facts(), &[], &[], 0, 0.0);
    assert_eq!(
        n[0],
        "Chip counters: xctrace capture, experimental, undocumented counter path; no bin counted; capture limit: 10 s"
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
    let f = CaptureFacts { ..facts() };
    assert_eq!(
        notes(&f, &[], &left(&[(OUTSIDE_RUN, 1), (PARTIAL_ROWS, 3)]), 0, 0.0)[1],
        "Capture bins left out: 4 of 100 ms; outside the run: 1; unusable sample: 0; cut by signal: 0; counter from fewer ring buffers than the chip has: 0; counter under 95% of its rows: 3; IOReport missing: 0; counter missing: 0; counter with no mean: 0; counter mean not finite: 0; no sample emitted: 0"
    );
}

mod runs {
    use super::*;
    use crate::collect::{fake, ChipSource, Recipe};
    use crate::run::live::Live;
    use crate::run::ChipStop;
    use anyhow::Result;
    use serde_json::Value;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    const MS: u64 = 1_000_000;
    const CHIP_LABEL: &str = "xctrace (experimental, captured window)";
    const M1_INFO: &str = include_str!("../../collect/apple/testdata/m1ultra_counter_info.xml");
    const M4_INFO: &str = include_str!("../../collect/apple/testdata/m4max_counter_info.xml");

    /// What the fake capture reports about itself; its facts and its means come from here.
    #[derive(Clone, Copy)]
    struct Fixture {
        limit_s: u64,
        pause_ms: u64,
        mean: f64,
    }

    const FIXTURE: Fixture = Fixture {
        limit_s: 10,
        pause_ms: 1_700,
        mean: 40.0,
    };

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
        off: Result<(), &'static str>,
        drain: Result<(), &'static str>,
        stored: Arc<std::sync::Mutex<Option<bool>>>,
        fixture: Fixture,
        nan_at: Option<u64>,
        unsampled: Vec<(u64, u64)>,
        diagnostic: Option<(u64, Option<f64>)>,
        save_ms: u64,
        off_at: Arc<std::sync::atomic::AtomicU64>,
        bad_mean: Vec<(u64, Option<f64>)>,
        two_rows: Vec<(u64, [&'static str; 2])>,
        unit_values: Vec<(u64, Vec<f64>)>,
        releases: Arc<std::sync::atomic::AtomicU32>,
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
                off: Ok(()),
                drain: Ok(()),
                stored: Arc::default(),
                fixture: FIXTURE,
                nan_at: None,
                unsampled: Vec::new(),
                diagnostic: None,
                save_ms: 0,
                off_at: Arc::default(),
                bad_mean: Vec::new(),
                two_rows: Vec::new(),
                unit_values: Vec::new(),
                releases: Arc::default(),
            }
        }

        fn sample(&self, a: u64, b: u64) -> Sample {
            Sample {
                start_ns: self.on + a * MS,
                end_ns: self.on + b * MS,
                values: (0..self.len)
                    .map(|i| {
                        if let Some((_, v)) = self.unit_values.iter().find(|u| u.0 == a) {
                            v.get(i)
                                .copied()
                                .filter(|_| i < self.units)
                                .unwrap_or(f64::NAN)
                        } else if i < self.units && self.nan_at == Some(a) {
                            f64::NAN
                        } else if i < self.units {
                            self.fixture.mean
                        } else {
                            f64::NAN
                        }
                    })
                    .collect(),
            }
        }
    }

    impl ChipSource for Fake {
        fn label(&self) -> &'static str {
            crate::collect::apple::units::CHIP_LABEL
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
            self.off_at.store(crate::time::now_ns(), Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(self.save_ms));
            self.off.map_err(anyhow::Error::msg)?;
            out.extend(self.bins.iter().map(|&(a, b)| self.sample(a, b)));
            self.facts = Some(CaptureFacts {
                capture_start_ns: self.on,
                pause: Duration::from_millis(self.fixture.pause_ms),
                limit_s: self.fixture.limit_s,
                bin_ms: 100,
            });
            Ok(())
        }
        fn drain(&mut self, _: &mut Vec<Sample>) -> Result<()> {
            self.drain.map_err(anyhow::Error::msg)
        }
        fn capture_facts(&self) -> Option<CaptureFacts> {
            self.facts.clone()
        }
        fn counter_rows(&self) -> Vec<crate::collect::CounterRow> {
            self.bins
                .iter()
                .chain(&self.unsampled)
                .chain(&self.on_bins)
                .flat_map(|&(a, b)| {
                    let (start_ns, end_ns) = (self.on + a * MS, self.on + b * MS);
                    let row = crate::collect::CounterRow {
                        start_ns,
                        end_ns,
                        id: 7,
                        name: "FP32 active".into(),
                        samples: 10,
                        incomplete: 0,
                        rows: 10,
                        mean: match self.bad_mean.iter().find(|m| m.0 == a) {
                            Some(&(_, bad)) => bad,
                            None if self.nan_at == Some(a) => Some(f64::NAN),
                            None => Some(self.fixture.mean),
                        },
                        left_out: None,
                    };
                    let diagnostic =
                        self.diagnostic
                            .filter(|d| d.0 == a)
                            .map(|d| crate::collect::CounterRow {
                                id: 90,
                                name: "Diagnostic".into(),
                                mean: d.1,
                                ..row.clone()
                            });
                    let mut rows = match self.two_rows.iter().find(|t| t.0 == a) {
                        Some(&(_, [first, second])) => vec![
                            crate::collect::CounterRow {
                                left_out: Some(first),
                                ..row.clone()
                            },
                            crate::collect::CounterRow {
                                id: 8,
                                left_out: Some(second),
                                ..row
                            },
                        ],
                        None => vec![row],
                    };
                    rows.extend(diagnostic);
                    rows
                })
                .collect()
        }
        fn slow_to_stop(&self) -> bool {
            true
        }
        fn experimental(&self) -> bool {
            true
        }
        fn abort(&mut self) {
            self.aborted.store(true, Ordering::SeqCst);
        }
        fn keep_records(&mut self, stored: bool) -> Result<()> {
            self.releases.fetch_add(1, Ordering::SeqCst);
            *self.stored.lock().unwrap() = Some(stored);
            self.keep.map_err(anyhow::Error::msg)
        }
    }

    type Forwarded = (Duration, Option<std::path::PathBuf>);

    /// `--capture-s` and `--keep-capture` reach the opener through `run`'s own option
    /// path, and the report folder holds its four files and no more.
    #[test]
    fn the_options_reach_the_opener_and_four_files_are_written() {
        use crate::collect::Capture;
        let dir = std::env::temp_dir().join(format!("diescope-prod-{}", std::process::id()));
        let keep = std::env::temp_dir().join(format!("diescope-prod-keep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let gpu = fake::open();
        let layout = one_unit_layout();
        let seen: Arc<std::sync::Mutex<Option<Forwarded>>> = Arc::default();
        let (seen2, layout2) = (Arc::clone(&seen), layout.clone());
        let gpu = gpu.with_opt_in(
            crate::collect::XCTRACE,
            Box::new(move |_, c: Capture| {
                *seen2.lock().unwrap() = Some((c.limit, c.keep.clone()));
                let chip = Fake {
                    fixture: Fixture {
                        limit_s: c.limit.as_secs(),
                        ..FIXTURE
                    },
                    ..Fake::new(&layout2, &[(0, 100), (100, 200), (200, 300)])
                };
                Ok((layout2.clone(), Box::new(chip) as Box<dyn ChipSource>))
            }),
        );
        let args = [
            "--counters",
            "xctrace",
            "--capture-s",
            "7",
            "--keep-capture",
            keep.to_str().unwrap(),
            "--report",
            dir.to_str().unwrap(),
            "sleep",
            "0.5",
        ];
        let opts = crate::parse_args::<crate::run::Options>(&args).unwrap();
        crate::run::run_on(opts, gpu).unwrap();
        assert_eq!(
            seen.lock().unwrap().clone(),
            Some((Duration::from_secs(7), Some(keep)))
        );
        let (folder, report) = replayed(&dir);
        let names: Vec<&str> = folder.keys().map(String::as_str).collect();
        assert_eq!(
            names,
            ["chart.csv", "gpu_util.csv", "report.json", "samples.csv"]
        );
        assert!(report["notes"].to_string().contains("capture limit: 7 s"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `--calibration-files`, which `calibrate` passes, adds counters.csv and the run's
    /// start in nanoseconds to the folder.
    #[test]
    fn calibration_files_add_the_counters_and_the_start() {
        use crate::collect::Capture;
        let dir = std::env::temp_dir().join(format!("diescope-calfiles-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let layout = one_unit_layout();
        let layout2 = layout.clone();
        let gpu = fake::open().with_opt_in(
            crate::collect::XCTRACE,
            Box::new(move |_, c: Capture| {
                let chip = Fake {
                    fixture: Fixture {
                        limit_s: c.limit.as_secs(),
                        ..FIXTURE
                    },
                    ..Fake::new(&layout2, &[(0, 100), (100, 200), (200, 300)])
                };
                Ok((layout2.clone(), Box::new(chip) as Box<dyn ChipSource>))
            }),
        );
        let args = [
            "--counters",
            "xctrace",
            "--calibration-files",
            "--report",
            dir.to_str().unwrap(),
            "sleep",
            "0.5",
        ];
        let opts = crate::parse_args::<crate::run::Options>(&args).unwrap();
        crate::run::run_on(opts, gpu).unwrap();
        let (folder, report) = replayed(&dir);
        assert!(folder.contains_key("counters.csv"), "{:?}", folder.keys());
        assert!(folder["counters.csv"].starts_with("t_start_s,t_end_s,counter_id,"));
        assert!(report["t_start_unix_ns"].as_u64().is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `--report` pointing at a folder that is not empty refuses before the command runs,
    /// and the source's records are released exactly once.
    #[test]
    fn a_report_folder_that_refuses_releases_the_records_once() {
        let gpu = fake::open();
        let layout = gpu.layout.clone();
        let dir = std::env::temp_dir().join(format!("diescope-refuse-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("old.txt"), "x").unwrap();
        let args = [
            "--counters",
            "xctrace",
            "--report",
            dir.to_str().unwrap(),
            "true",
        ];
        let opts = crate::parse_args::<crate::run::Options>(&args).unwrap();
        let releases = Arc::default();
        let stored = Arc::default();
        let chip = Fake {
            releases: Arc::clone(&releases),
            stored: Arc::clone(&stored),
            ..Fake::new(&layout, &[(0, 100)])
        };
        let began = Live::begin(&opts, gpu, layout, Box::new(chip));
        assert!(began.is_err());
        assert_eq!(releases.load(Ordering::SeqCst), 1);
        assert_eq!(*stored.lock().unwrap(), Some(false));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The report folder's files by name and its report.json.
    fn replayed(dir: &std::path::Path) -> (std::collections::BTreeMap<String, String>, Value) {
        let text = std::fs::read_to_string(dir.join("report.json")).unwrap();
        let folder = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.is_file())
            .map(|p| {
                let name = p.file_name().unwrap().to_string_lossy().into_owned();
                (name, std::fs::read_to_string(&p).unwrap())
            })
            .collect();
        (folder, serde_json::from_str(&text).unwrap())
    }

    /// The data rows of samples.csv, split into fields.
    fn kept_rows(folder: &std::collections::BTreeMap<String, String>) -> Vec<Vec<&str>> {
        let csv = &folder["samples.csv"];
        csv.lines()
            .skip(1)
            .map(|l| l.split(',').collect())
            .collect()
    }

    struct Done {
        report: Value,
        off_called: bool,
        aborted: bool,
        folder: std::collections::BTreeMap<String, String>,
    }

    /// A run of `command` with the capture above, its report read back.
    fn run(command: &str, bins: &[(u64, u64)], signalled: &dyn Fn() -> bool) -> Done {
        run_tweaked(command, bins, signalled, &[], |f| f)
    }

    /// The fake device's layout with its chip units replaced by `units`, each a name,
    /// a catalog slug and the recipe that reads it; its engines stay.
    fn layout_of(units: &[(&'static str, &'static str, Recipe)]) -> crate::collect::Layout {
        let base = fake::open().layout;
        let engines = base.chip_units.len()..base.n_units();
        let mut layout = crate::collect::Layout {
            chip_units: units.iter().map(|u| u.0).collect(),
            unit_slugs: units.iter().map(|u| u.1).collect(),
            unit_info: units
                .iter()
                .map(|u| crate::collect::UnitInfo {
                    recipe: Some(u.2),
                    note: None,
                    meaning: None,
                })
                .collect(),
            ..base.clone()
        };
        layout.unit_slugs.extend(&base.unit_slugs[engines.clone()]);
        layout.unit_info.extend(&base.unit_info[engines]);
        layout
    }

    /// One FP32 unit read from one counter, `FP32 active`: what the default fake writes.
    fn one_unit_layout() -> crate::collect::Layout {
        layout_of(&[("FP32", "fp32", Recipe::Metric("FP32 active"))])
    }

    fn run_tweaked(
        command: &str,
        bins: &[(u64, u64)],
        signalled: &dyn Fn() -> bool,
        on_bins: &[(u64, u64)],
        tweak: impl FnOnce(Fake) -> Fake,
    ) -> Done {
        run_in(one_unit_layout(), command, bins, signalled, on_bins, tweak)
    }

    fn run_in(
        layout: crate::collect::Layout,
        command: &str,
        bins: &[(u64, u64)],
        signalled: &dyn Fn() -> bool,
        on_bins: &[(u64, u64)],
        tweak: impl FnOnce(Fake) -> Fake,
    ) -> Done {
        let gpu = fake::open();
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
        let chip = tweak(Fake {
            off_called: Arc::clone(&off_called),
            aborted: Arc::clone(&aborted),
            on_bins: on_bins.to_vec(),
            ..Fake::new(&layout, bins)
        });
        let mut live = Live::begin(&opts, gpu, layout, Box::new(chip)).unwrap();
        let ended = live.wait();
        let t_end = live.stop_with(signalled);
        live.conclude(ended, t_end).unwrap();
        let (folder, report) = replayed(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        Done {
            folder,
            report,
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
    /// `keep` says.
    fn kept(name: &str, report: bool, keep: Result<(), &'static str>) -> Kept {
        let gpu = fake::open();
        let layout = one_unit_layout();
        let dir = std::env::temp_dir().join(format!("diescope-kept-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut args = vec!["--counters", "xctrace"];
        let to = dir.to_str().unwrap().to_string();
        if report {
            args.extend(["--report", &to]);
        }
        args.extend(["sleep", "0.3"]);
        let opts = crate::parse_args::<crate::run::Options>(&args).unwrap();
        let stored = Arc::default();
        let chip = Fake {
            keep,
            stored: Arc::clone(&stored),
            ..Fake::new(&layout, &[(100, 200)])
        };
        let mut live = Live::begin(&opts, gpu, layout, Box::new(chip)).unwrap();
        let ended = live.wait();
        let t_end = live.stop_with(&|| false);
        let code = live.conclude(ended, t_end).unwrap();
        let wrote = dir.join("report.json").exists();
        let done = Kept {
            code: format!("{code:?}"),
            stored: *stored.lock().unwrap(),
            report: wrote,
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
    fn a_run_is_told_whether_its_records_were_stored() {
        let with = kept("stored", true, Ok(()));
        assert_eq!((with.code, with.stored), (code(0), Some(true)));
        let without = kept("unstored", false, Ok(()));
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
        assert_eq!(r["results"]["die_util_pct"].as_f64().unwrap().round(), 40.0);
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
        assert!(n.contains("outside the run: 2;"), "{n}");
        assert!(!n.contains("slowdown"), "{n}");
        assert!(d.off_called && !d.aborted);
    }

    /// The figures a report states about the capture come back from samples.csv beside
    /// it: its rows are the kept bins, DIE-Util is the mean of their values, and the
    /// notes are the features' text with the capture's numbers.
    #[test]
    fn the_counter_figures_come_back_from_the_files_the_run_writes() {
        let bins = [(0, 100), (100, 200), (200, 300)];
        let d = run("sleep 0.5", &bins, &|| false);
        let rows = kept_rows(&d.folder);
        assert_eq!(rows.len(), 2, "{:?}", d.folder["samples.csv"]);
        let die = d.report["results"]["die_util_pct"].as_f64().unwrap();
        assert!((die - 40.0).abs() < 1e-9, "{die}");
        let run_s = d.report["elapsed_s"].as_f64().unwrap();
        let coverage = d.report["results"]["chip_coverage"].as_f64().unwrap();
        assert!((coverage - 0.2 / run_s).abs() < 0.02, "{coverage} {run_s}");
        let started: f64 = {
            let n = notes(&d.report);
            let at = n.find("actual ").unwrap() + "actual ".len();
            n[at..].split(' ').next().unwrap().parse().unwrap()
        };
        let want = [
            "Chip counters: xctrace capture, experimental, undocumented counter path; window: 0.1 to 0.3 s after the counters started; capture limit: 10 s".to_string(),
            "Capture bins left out: 1 of 100 ms; outside the run: 1; unusable sample: 0; cut by signal: 0; counter from fewer ring buffers than the chip has: 0; counter under 95% of its rows: 0; IOReport missing: 0; counter missing: 0; counter with no mean: 0; counter mean not finite: 0; no sample emitted: 0".to_string(),
            format!("Capture start: requested 0 s; actual {started:.1} s; capture limit: 10 s; IOReport pause: 1.7 s"),
        ];
        let got: Vec<String> = d.report["notes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n.as_str().unwrap().to_string())
            .filter(|n| n.starts_with("Chip counters") || n.starts_with("Capture "))
            .collect();
        assert_eq!(got, want);
    }

    /// A bin whose chip value is NaN is not in the summary or samples.csv.
    #[test]
    fn a_nan_chip_value_bin_is_not_kept() {
        let bins = [(0, 100), (100, 200), (200, 300)];
        let d = run_tweaked("sleep 0.5", &bins, &|| false, &[], |f| Fake {
            nan_at: Some(200),
            ..f
        });
        assert_eq!(kept_rows(&d.folder).len(), 1);
        let n = notes(&d.report);
        assert!(n.contains("window: 0.1 to 0.2 s"), "{n}");
        assert!(
            n.contains("2 of 100 ms; outside the run: 1; unusable sample: 1; cut by signal: 0"),
            "{n}"
        );
    }

    /// A row whose mean is missing or not finite, beside a sample that is otherwise
    /// eligible, leaves its bin out of the summary and says why in the notes.
    #[test]
    fn a_counter_row_with_no_usable_mean_leaves_its_bin_out() {
        let bins = [(100, 200), (200, 300), (300, 400)];
        let d = run_tweaked("sleep 0.5", &bins, &|| false, &[], |f| Fake {
            bad_mean: vec![(200, None), (300, Some(f64::INFINITY))],
            ..f
        });
        assert_eq!(kept_rows(&d.folder).len(), 1);
        let left = notes(&d.report);
        assert!(left.contains("left out: 2 of 100 ms;"), "{left}");
        assert!(
            left.contains("counter with no mean: 1; counter mean not finite: 1;"),
            "{left}"
        );
    }

    /// A run of `true` whose source is the real xctrace chip source over a recorded
    /// capture's bins, its counter rows edited as `edit` says; the run is the recorded
    /// one, ended `cut_ns` before its last bin's end. Returns the report and its files.
    fn recorded_run(
        bins: crate::fixtures::AppleBins,
        edit: fn(&mut Vec<crate::collect::CounterRow>),
        cut_ns: u64,
    ) -> (std::collections::BTreeMap<String, String>, Value) {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        let tmp =
            std::env::temp_dir().join(format!("diescope-recorded-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let (scratch, out) = (tmp.join("scratch"), tmp.join("report"));
        std::fs::create_dir_all(&scratch).unwrap();
        let base = fake::open().layout;
        let engines = base.chip_units.len()..base.n_units();
        let mut layout = crate::collect::Layout {
            chip_units: bins.layout.chip_units.clone(),
            unit_slugs: bins.layout.unit_slugs.clone(),
            unit_info: bins.layout.unit_info.clone(),
            ..base.clone()
        };
        layout.unit_slugs.extend(&base.unit_slugs[engines.clone()]);
        layout.unit_info.extend(&base.unit_info[engines]);
        let chip = crate::collect::apple::xctrace_chip::replayed(
            &layout,
            (bins.samples, bins.rows),
            edit,
            &scratch,
        );
        let args = [
            "--counters",
            "xctrace",
            "--report",
            out.to_str().unwrap(),
            "true",
        ];
        let opts = crate::parse_args::<crate::run::Options>(&args).unwrap();
        let mut live = Live::begin(&opts, fake::open(), layout, chip).unwrap();
        let ended = live.wait();
        live.stop_with(&|| false);
        live.t_start = bins.t_start;
        live.conclude(ended, bins.t_end - cut_ns).unwrap();
        let done = replayed(&out);
        std::fs::remove_dir_all(&tmp).unwrap();
        done
    }

    fn m1_ultra() -> crate::fixtures::AppleBins {
        crate::fixtures::apple_bins(
            include_str!("../../collect/apple/testdata/m1ultra_window_bins.csv"),
            M1_INFO,
            ("G13X", "Apple M1 Ultra", 48),
            None,
        )
    }

    /// The recorded M1 Ultra window, 15 bins of 100 ms over a 30.0 s run. In its
    /// `counters.csv` 11 bins are kept (F32 Utilization 36.52, 36.49, 37.04, 36.50, 36.52,
    /// 36.53, 36.52, 36.54, 36.50, 37.22 and 36.52 with F16 Utilization 0 in each, the GPU
    /// powered throughout), 2 are outside the run and 2 are under 95% of their rows.
    /// DIE-Util is the mean of the kept bins, 36.628; their 1.1 s are 0.03667 of the run.
    #[test]
    fn a_recorded_m1_ultra_capture_gives_its_figures_at_run_level() {
        let (folder, r) = recorded_run(m1_ultra(), |_| {}, 0);
        assert_eq!(r["measurement"]["chip_source"], CHIP_LABEL);
        assert_eq!(kept_rows(&folder).len(), 11);
        let die = r["results"]["die_util_pct"].as_f64().unwrap();
        assert!((die - 36.628_209).abs() < 1e-5, "{die}");
        let coverage = r["results"]["chip_coverage"].as_f64().unwrap();
        assert!((coverage - 1.1 / 30.0).abs() < 1e-3, "{coverage}");
        let unit = &r["results"]["units"][0];
        assert_eq!(unit["name"], "FP32+FP16");
        assert_eq!(unit["recipe"]["sum_of"][0], "F32 Utilization");
        let n = notes(&r);
        assert!(
            n.contains("left out: 4; outside the run: 2;")
                && n.contains("counter under 95% of its rows: 2;"),
            "{n}"
        );
    }

    /// The recorded M4 Max window, 7 bins of 100 ms over a 6.0 s run: 4 kept (F32
    /// Utilization 89.385, 89.352, 89.367 and 89.365; GPU Bandwidth 1.236, 1.261, 1.207
    /// and 1.206 GiB/s, which are 0.243, 0.248, 0.237 and 0.237% of 546 GB/s), 2 outside
    /// the run and 1 under 95% of its rows. Each bin's busier unit is FP32, so DIE-Util
    /// is the mean of the four, 89.367; the units are FP32 then External memory.
    #[test]
    fn a_recorded_m4_max_capture_gives_its_units_in_order() {
        let bins = crate::fixtures::apple_bins(
            include_str!("../../collect/apple/testdata/m4max_window_bins.csv"),
            M4_INFO,
            ("G16X", "Apple M4 Max", 40),
            None,
        );
        let (folder, r) = recorded_run(bins, |_| {}, 0);
        assert_eq!(kept_rows(&folder).len(), 4);
        let die = r["results"]["die_util_pct"].as_f64().unwrap();
        assert!((die - 89.367_357).abs() < 1e-5, "{die}");
        let slugs: Vec<&Value> = r["results"]["units"]
            .as_array()
            .unwrap()
            .iter()
            .map(|u| &u["key"])
            .collect();
        assert_eq!(slugs[..2], ["fp32", "external_memory"]);
        let coverage = r["results"]["chip_coverage"].as_f64().unwrap();
        assert!((coverage - 0.4 / 6.0).abs() < 1e-3, "{coverage}");
        let header = folder["samples.csv"].lines().next().unwrap();
        assert!(
            header.contains("fp32") && header.contains("external_memory"),
            "{header}"
        );
        assert!(r["results"]["units"][1]["recipe"]["gib_per_sec_over_peak"]["peak_gbs"] == 546.0);
    }

    /// A bin whose only odd counter is a diagnostic no unit reads stays kept.
    #[test]
    fn an_interior_bin_with_an_absent_diagnostic_counter_is_kept() {
        let bins = [(100, 200), (200, 300), (300, 400)];
        let d = run_tweaked("sleep 0.5", &bins, &|| false, &[], |f| Fake {
            diagnostic: Some((200, None)),
            ..f
        });
        assert_eq!(kept_rows(&d.folder).len(), 3);
        let n = notes(&d.report);
        assert!(n.contains("counter with no mean: 0;"), "{n}");
    }

    /// The reading of GPU-Util that ends at the command's end is taken before a
    /// capture's slow save, so the save's time isn't averaged into it.
    #[test]
    fn gpu_util_is_read_at_the_commands_end_before_a_slow_save() {
        let layout = one_unit_layout();
        let opts =
            crate::parse_args::<crate::run::Options>(&["--counters", "xctrace", "sleep", "0.3"])
                .unwrap();
        let off_at = Arc::default();
        let chip = Fake {
            save_ms: 400,
            off_at: Arc::clone(&off_at),
            ..Fake::new(&layout, &[(100, 200)])
        };
        let mut live = Live::begin(&opts, fake::open(), layout, Box::new(chip)).unwrap();
        live.wait();
        let t_end = live.stop_with(&|| false);
        let off = off_at.load(Ordering::SeqCst);
        let ends: Vec<u64> = live.util.iter().map(|u| u.end_ns).collect();
        assert!(
            ends.iter().any(|&e| e >= t_end && e <= off),
            "{ends:?} t_end {t_end} off {off}"
        );
    }

    /// Every bin of the capture crossing the command's own start or end leaves the run
    /// no usable sample: no report, the records stay and the error says why.
    #[test]
    fn a_capture_whose_every_bin_is_outside_the_run_writes_no_report() {
        let gpu = fake::open();
        let layout = one_unit_layout();
        let dir = std::env::temp_dir().join(format!("diescope-none-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let args = [
            "--counters",
            "xctrace",
            "--report",
            dir.to_str().unwrap(),
            "true",
        ];
        let opts = crate::parse_args::<crate::run::Options>(&args).unwrap();
        let stored = Arc::default();
        let chip = Fake {
            stored: Arc::clone(&stored),
            ..Fake::new(&layout, &[(0, 10_000)])
        };
        let mut live = Live::begin(&opts, gpu, layout, Box::new(chip)).unwrap();
        let ended = live.wait();
        let t_end = live.stop_with(&|| false);
        crate::collect::SAID.with(|s| s.borrow_mut().clear());
        let code = live.conclude(ended, t_end).unwrap();
        assert_eq!(format!("{code:?}"), self::code(3));
        assert!(!dir.exists());
        assert_eq!(*stored.lock().unwrap(), Some(false));
        let said = crate::collect::SAID.with(|s| s.borrow().join("\n"));
        assert!(
            said.contains(&format!(
                "no report was written: {}",
                crate::collect::NO_SAMPLES_IN_RUN
            )),
            "{said}"
        );
    }

    /// A counter row with no mean, inside the run, leaves its bin out as a counter with
    /// no mean: of the 11 kept bins one fewer is kept, and DIE-Util is the mean of the
    /// other ten, (36.628209 x 11 - 37.043971) / 10 = 36.586633.
    #[test]
    fn an_interior_bin_with_no_mean_is_one_kept_bin_fewer() {
        let (folder, r) = recorded_run(
            m1_ultra(),
            |rows| {
                let mut starts: Vec<u64> = (rows.iter())
                    .filter(|r| r.left_out.is_none())
                    .map(|r| r.start_ns)
                    .collect();
                starts.sort_unstable();
                starts.dedup();
                let third = starts[2];
                let hit = |r: &&mut crate::collect::CounterRow| {
                    r.start_ns == third && r.left_out.is_none() && r.name == "F32 Utilization"
                };
                rows.iter_mut().find(hit).unwrap().mean = None;
            },
            0,
        );
        assert_eq!(kept_rows(&folder).len(), 10);
        let die = r["results"]["die_util_pct"].as_f64().unwrap();
        assert!((die - 36.586_633).abs() < 1e-5, "{die}");
        let n = notes(&r);
        assert!(n.contains("left out: 5;"), "{n}");
        assert!(n.contains("counter with no mean: 1;"), "{n}");
    }

    /// A run that ends half a bin before its last kept bin's end leaves that bin out as
    /// outside the run: ten kept, 3 outside the run, and DIE-Util the mean of the first ten,
    /// 36.638821.
    #[test]
    fn a_run_that_ends_inside_the_last_bin_leaves_that_bin_out() {
        let (folder, r) = recorded_run(m1_ultra(), |_| {}, 50_000_000);
        assert_eq!(kept_rows(&folder).len(), 10);
        let die = r["results"]["die_util_pct"].as_f64().unwrap();
        assert!((die - 36.638_821).abs() < 1e-5, "{die}");
        let n = notes(&r);
        assert!(n.contains("left out: 5; outside the run: 3;"), "{n}");
    }

    /// Two counters' rows for one bin give it the same reason in either order: the
    /// outranking one, in the notes.
    #[test]
    fn a_bin_s_reason_does_not_depend_on_its_rows_order() {
        for pair in [
            ["partial_rows", "outside_run"],
            ["outside_run", "partial_rows"],
        ] {
            let d = run_tweaked(
                "sleep 0.5",
                &[(100, 200), (200, 300)],
                &|| false,
                &[],
                |f| Fake {
                    two_rows: vec![(100, pair)],
                    ..f
                },
            );
            let left = notes(&d.report);
            assert!(
                left.contains("left out: 1 of 100 ms; outside the run: 1;"),
                "{left}"
            );
            assert!(left.contains("counter under 95% of its rows: 0;"), "{left}");
        }
    }

    /// FP32 reads two counters summed and DRAM two bandwidth counters over a peak. Two
    /// kept 100 ms bins give unit values 40 and 30, then 10 and 80, so DIE-Util is the
    /// busier unit of each bin, 40 then 80: 60 over 0.2 s of coverage, not the 47.5 or
    /// 12.5 the raw counters average to.
    #[test]
    fn recipes_over_several_counters_give_the_bins_die_util() {
        let layout = layout_of(&[
            (
                "FP32",
                "fp32",
                Recipe::SumOf("F32 Utilization", "F16 Utilization"),
            ),
            (
                "DRAM",
                "dram",
                Recipe::GibPerSecOverPeak {
                    counter: "Read GiB/s",
                    plus: Some("Write GiB/s"),
                    peak_gbs: 536.870_912,
                },
            ),
        ]);
        let bins = [(100, 200), (200, 300)];
        let d = run_in(layout, "sleep 0.5", &bins, &|| false, &[], |f| Fake {
            unit_values: vec![(100, vec![40.0, 30.0]), (200, vec![10.0, 80.0])],
            ..f
        });
        assert_eq!(kept_rows(&d.folder).len(), 2);
        let die = d.report["results"]["die_util_pct"].as_f64().unwrap();
        assert!((die - 60.0).abs() < 1e-6, "{die}");
        let run_s = d.report["elapsed_s"].as_f64().unwrap();
        let coverage = d.report["results"]["chip_coverage"].as_f64().unwrap();
        assert!((coverage - 0.2 / run_s).abs() < 0.02, "{coverage} {run_s}");
    }

    /// Counter rows with no sample behind them are bins too: one crossing the run's start
    /// is outside the run, one inside has no sample emitted, and the notes count both.
    #[test]
    fn counter_rows_with_no_sample_are_classified_once() {
        let bins = [(100, 200), (200, 300)];
        let d = run_tweaked("sleep 0.5", &bins, &|| false, &[], |f| Fake {
            unsampled: vec![(0, 100), (300, 400)],
            ..f
        });
        let left = notes(&d.report);
        assert!(
            left.contains("left out: 2 of 100 ms; outside the run: 1;"),
            "{left}"
        );
        assert!(left.contains("no sample emitted: 1"), "{left}");
    }

    /// The method review's replay: a capture starting before the run, with bins at
    /// 100% and 0%, the run from 50 ms. The bin across the start is left out whole, so the
    /// coverage is partial, not 100% from a clipped bin.
    fn chip(v: f64) -> Vec<f64> {
        let l = fake::open().layout;
        (0..l.len())
            .map(|i| if i < l.chip_units.len() { v } else { f64::NAN })
            .collect()
    }

    #[test]
    fn a_bin_across_the_run_s_start_is_left_out_whole() {
        let layout = fake::open().layout;
        let mut s = vec![
            Sample {
                start_ns: 0,
                end_ns: 100 * MS,
                values: chip(100.0),
            },
            Sample {
                start_ns: 100 * MS,
                end_ns: 200 * MS,
                values: chip(0.0),
            },
        ];
        let out = counted(
            &eligible(&layout, &mut s, &[], &[], (50 * MS, 200 * MS)),
            OUTSIDE_RUN,
        );
        assert_eq!((out, s.len()), (1, 1));
        assert_eq!(s[0].start_ns, 100 * MS);
    }

    #[test]
    fn a_bin_across_the_run_s_end_is_left_out_whole() {
        let layout = fake::open().layout;
        let mut s = vec![
            Sample {
                start_ns: 100 * MS,
                end_ns: 200 * MS,
                values: chip(0.0),
            },
            Sample {
                start_ns: 150 * MS,
                end_ns: 250 * MS,
                values: chip(100.0),
            },
        ];
        assert_eq!(
            counted(
                &eligible(&layout, &mut s, &[], &[], (0, 200 * MS)),
                OUTSIDE_RUN
            ),
            1
        );
        assert_eq!(s.len(), 1);
        assert_eq!(
            counted(
                &eligible(&layout, &mut s, &[], &[], (100 * MS, 200 * MS)),
                OUTSIDE_RUN
            ),
            0
        );
    }

    /// A signal before the stop, with the command already gone, leaves no numbers and
    /// the report: xctrace is never asked to stop again.
    #[test]
    fn a_signal_before_the_stop_gives_a_report_with_no_chip_numbers() {
        let d = run("true", &[(0, 100)], &|| true);
        assert!(d.report["results"]["die_util_pct"].is_null());
        assert!(notes(&d.report).contains(XCTRACE_CUT_BY_STOP));
        assert!(d.aborted && !d.off_called);
        let left = notes(&d.report);
        assert!(
            left.contains("left out: 1; outside the run: 1; unusable sample: 0; cut by signal: 0"),
            "{left}"
        );
    }

    /// A signal after the capture has already given samples leaves none of them, so the
    /// report has no DIE-Util from a bin a cut capture may have half filled.
    #[test]
    fn a_signal_after_a_nonempty_drain_reports_no_die_util() {
        let d = run_tweaked("true", &[], &|| true, &[(0, 100)], |f| f);
        assert!(d.report["results"]["die_util_pct"].is_null());
        assert!(notes(&d.report).contains(XCTRACE_CUT_BY_STOP));
        let left = notes(&d.report);
        assert!(
            left.contains("left out: 1; outside the run: 1; unusable sample: 0; cut by signal: 0"),
            "{left}"
        );
    }

    /// A signal that comes during the save: the samples that save gave are taken back.
    #[test]
    fn a_signal_during_the_save_takes_back_the_samples() {
        let polls = std::cell::Cell::new(0);
        let signalled = || {
            polls.set(polls.get() + 1);
            polls.get() > 1
        };
        let bins = [(0, 100), (100, 200), (200, 300)];
        let d = run("sleep 0.5", &bins, &signalled);
        assert!(d.report["results"]["die_util_pct"].is_null());
        assert!(notes(&d.report).contains(XCTRACE_CUT_BY_STOP));
        assert!(d.off_called && d.aborted);
        let left = notes(&d.report);
        assert!(left.contains("no bin counted"), "{left}");
        assert!(
            left.contains(
                "left out: 3 of 100 ms; outside the run: 1; unusable sample: 0; cut by signal: 2"
            ),
            "{left}"
        );
    }

    /// A chip that starts after `start` ms, or fails to, for a run of `args`; `check`
    /// sees the run once the command has ended and the counters have been stopped.
    fn with_live(args: &[&str], start: Result<u64, &'static str>, check: impl FnOnce(&Live)) {
        with_chip(args, |f| Fake { start, ..f }, check);
    }

    /// `with_live` for a chip `tweak` makes out of the default one.
    fn with_chip(args: &[&str], tweak: impl FnOnce(Fake) -> Fake, check: impl FnOnce(&Live)) {
        let gpu = fake::open();
        let layout = gpu.layout.clone();
        let mut all = vec!["--counters", "xctrace"];
        all.extend(args);
        let opts = crate::parse_args::<crate::run::Options>(&all).unwrap();
        let chip = tweak(Fake::new(&layout, &[]));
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
    fn a_capture_that_fails_to_stop_stops_the_run_with_its_reason() {
        let off = Err("xctrace would not save");
        with_chip(
            &["true"],
            |f| Fake { off, ..f },
            |l| {
                assert_eq!(
                    l.chip_stop,
                    Some(ChipStop::Failed("xctrace would not save".into()))
                );
            },
        );
    }

    #[test]
    fn a_drain_that_fails_stops_the_capture_with_its_reason() {
        let drain = Err("xctrace lost the trace");
        with_chip(
            &["sleep", "1.5"],
            |f| Fake { drain, ..f },
            |l| {
                assert_eq!(
                    l.chip_stop,
                    Some(ChipStop::Failed("xctrace lost the trace".into()))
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
