use super::*;

const S: u64 = 1_000_000_000;

fn facts() -> CaptureFacts {
    CaptureFacts {
        capture_start_ns: 14 * S + 300_000_000,
        pause: Duration::from_millis(2_300),
        limit_s: 10,
        bin_ms: 100,
        trace_stop_save: Duration::from_millis(97_200),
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
            "Chip counters: xctrace capture, experimental; window: 0.1 to 9.3 s after the counters started; capture limit: 10 s",
            "Capture bins left out: 36 of 100 ms; outside the run: 30; unusable sample: 0; cut by signal: 0; counter from fewer ring buffers than the chip has: 2; counter under 95% of its rows: 3; IOReport missing: 1; counter missing: 0; counter with no mean: 0; counter mean not finite: 0; no sample emitted: 0",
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
        trace_stop_save: Duration::from_millis(5_000),
        ..facts()
    };
    let n = notes(&f, &[bin(5 * S)], &[], 0, 0.5);
    assert_eq!(
        n[0],
        "Chip counters: xctrace capture, experimental; window: 2.0 to 2.1 s after the counters started; capture limit: 60 s"
    );
    assert_eq!(
        n[1],
        "Capture bins left out: 0 of 100 ms; outside the run: 0; unusable sample: 0; cut by signal: 0; counter from fewer ring buffers than the chip has: 0; counter under 95% of its rows: 0; IOReport missing: 0; counter missing: 0; counter with no mean: 0; counter mean not finite: 0; no sample emitted: 0"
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
    let n = notes(&facts(), &[], &[], 0, 0.0);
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
    const CHIP_LABEL: &str = "xctrace";

    /// What the fake capture reports about itself; its facts, its means and the
    /// diagnostics.json it writes all come from here.
    #[derive(Clone, Copy)]
    struct Fixture {
        limit_s: u64,
        pause_ms: u64,
        save_ms: u64,
        mean: f64,
    }

    const FIXTURE: Fixture = Fixture {
        limit_s: 10,
        pause_ms: 1_700,
        save_ms: 41_300,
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
        files: Vec<(&'static str, Vec<u8>)>,
        stored: Arc<std::sync::Mutex<Option<bool>>>,
        scratch: Option<std::path::PathBuf>,
        fixture: Fixture,
        run: Option<(u64, u64)>,
        nan_at: Option<u64>,
        unsampled: Vec<(u64, u64)>,
        bad_mean: Vec<(u64, Option<f64>)>,
        two_rows: Vec<(u64, [&'static str; 2])>,
        counters: Vec<(u64, Vec<(&'static str, f64)>)>,
        unit_values: Vec<(u64, Vec<f64>)>,
        releases: Arc<std::sync::atomic::AtomicU32>,
        settled: Option<String>,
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
                files: Vec::new(),
                stored: Arc::default(),
                scratch: None,
                fixture: FIXTURE,
                run: None,
                nan_at: None,
                unsampled: Vec::new(),
                bad_mean: Vec::new(),
                two_rows: Vec::new(),
                counters: Vec::new(),
                unit_values: Vec::new(),
                releases: Arc::default(),
                settled: None,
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
            self.off.map_err(anyhow::Error::msg)?;
            out.extend(self.bins.iter().map(|&(a, b)| self.sample(a, b)));
            self.facts = Some(CaptureFacts {
                capture_start_ns: self.on,
                pause: Duration::from_millis(self.fixture.pause_ms),
                limit_s: self.fixture.limit_s,
                bin_ms: 100,
                trace_stop_save: Duration::from_millis(self.fixture.save_ms),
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
                    if let Some((_, cs)) = self.counters.iter().find(|c| c.0 == a) {
                        let own = (cs.iter().enumerate()).map(|(k, &(name, mean))| {
                            crate::collect::CounterRow {
                                start_ns,
                                end_ns,
                                id: 20 + k as u32,
                                name: name.into(),
                                samples: 10,
                                incomplete: 0,
                                rows: 10,
                                mean: Some(mean),
                                left_out: None,
                            }
                        });
                        return own.collect::<Vec<_>>();
                    }
                    let out = self.run.is_some_and(|(s, e)| start_ns < s || end_ns > e);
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
                        left_out: out.then_some("outside_run"),
                    };
                    match self.two_rows.iter().find(|t| t.0 == a) {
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
                    }
                })
                .collect()
        }
        fn clip_to_run(&mut self, start_ns: u64, end_ns: u64) {
            self.run = Some((start_ns, end_ns));
        }
        fn settled(&mut self, kept: &[Sample], left_out: &[(&'static str, u64)]) {
            self.settled = Some(format!("{} kept; {left_out:?}", kept.len()));
        }
        fn experimental(&self) -> bool {
            true
        }
        fn abort(&mut self) {
            self.aborted.store(true, Ordering::SeqCst);
        }
        fn diagnostics(&self) -> Vec<(&'static str, Vec<u8>)> {
            if !self.files.is_empty() {
                return self.files.clone();
            }
            let at = self.run.map_or(0, |(s, _)| s);
            let start = (i128::from(self.on) - i128::from(at)) as f64 / 1e9;
            let f = self.fixture;
            let text = format!(
                "{{\"settled\":{:?},\"bin_ms\":100,\"limit_s\":{},\"pause_ms\":{},\"trace_stop_save_ms\":{},\"capture_start_s\":{start},\"bins\":{}}}",
                self.settled.clone().unwrap_or_default(),
                f.limit_s,
                f.pause_ms,
                f.save_ms,
                (self.bins.iter())
                        .map(|b| self.counters.iter().find(|c| c.0 == b.0).map_or(1, |c| c.1.len()))
                        .sum::<usize>()
                    + self.unsampled.len()
                    + self.on_bins.len()
                    + self.two_rows.len()
            );
            vec![("diagnostics.json", text.into_bytes())]
        }
        fn keep_records(&mut self, stored: bool) -> Result<()> {
            self.releases.fetch_add(1, Ordering::SeqCst);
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

    type Forwarded = (Duration, Option<std::path::PathBuf>);

    /// The fake GPU's device with one DCS row spanning all time, as a source with that
    /// channel gives, so the report writes dcs.csv.
    struct WithTraffic(
        Box<dyn crate::collect::DeviceSource>,
        Vec<crate::collect::TrafficRow>,
    );

    impl crate::collect::DeviceSource for WithTraffic {
        fn identity(&self) -> &crate::collect::Identity {
            self.0.identity()
        }
        fn read_util(&mut self, now_ns: u64, out: &mut Vec<crate::collect::UtilSpan>) {
            self.0.read_util(now_ns, out)
        }
        fn util_source(&self) -> crate::collect::UtilSource {
            self.0.util_source()
        }
        fn util_label(&self, source: crate::collect::UtilSource) -> &'static str {
            self.0.util_label(source)
        }
        fn util_fallback(&self) -> Option<&'static str> {
            self.0.util_fallback()
        }
        fn util_reaches(&self, t_ns: u64) -> bool {
            self.0.util_reaches(t_ns)
        }
        fn engines_now(&self) -> Vec<Option<f64>> {
            self.0.engines_now()
        }
        fn compute_holders(&self) -> Option<Vec<u32>> {
            self.0.compute_holders()
        }
        fn traffic_rows(&self) -> &[crate::collect::TrafficRow] {
            &self.1
        }
    }

    /// `--capture-s` and `--keep-capture` reach the opener through `run`'s own option
    /// path, and the files the run writes (counters.csv, diagnostics.json, dcs.csv)
    /// give back the figures it reports.
    #[test]
    fn the_options_reach_the_opener_and_every_file_is_written() {
        use crate::collect::{Capture, TrafficRow};
        let dir = std::env::temp_dir().join(format!("diescope-prod-{}", std::process::id()));
        let keep = std::env::temp_dir().join(format!("diescope-prod-keep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut gpu = fake::open();
        let layout = one_unit_layout();
        let old = gpu.device;
        let row = TrafficRow {
            start_ns: 0,
            end_ns: u64::MAX,
            bins: vec![3, 1],
        };
        gpu.device = Box::new(WithTraffic(old, vec![row]));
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
        let diag: Value = serde_json::from_str(&folder["diagnostics.json"]).unwrap();
        assert_eq!(diag["limit_s"], 7);
        assert!(report["notes"].to_string().contains("capture limit: 7 s"));
        let dcs = &folder["dcs.csv"];
        let mut lines = dcs.lines();
        assert_eq!(lines.next().unwrap(), "t_start_s,t_end_s,32GB/s,64GB/s");
        assert!(lines.next().unwrap().ends_with(",3,1"), "{dcs}");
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

    /// The report folder's files by name and its report.json, run through `replay`.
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
        let report: Value = serde_json::from_str(&text).unwrap();
        replay(&folder, &report);
        (folder, report)
    }

    struct Done {
        report: Value,
        off_called: bool,
        aborted: bool,
        folder: std::collections::BTreeMap<String, String>,
    }

    /// A run of `command` with the capture above, its report read back.
    fn run(command: &str, bins: &[(u64, u64)], signalled: &dyn Fn() -> bool) -> Done {
        run_with(command, bins, signalled, Vec::new(), &[])
    }

    fn run_with(
        command: &str,
        bins: &[(u64, u64)],
        signalled: &dyn Fn() -> bool,
        files: Vec<(&'static str, Vec<u8>)>,
        on_bins: &[(u64, u64)],
    ) -> Done {
        run_tweaked(command, bins, signalled, files, on_bins, |f| f)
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
        files: Vec<(&'static str, Vec<u8>)>,
        on_bins: &[(u64, u64)],
        tweak: impl FnOnce(Fake) -> Fake,
    ) -> Done {
        run_in(
            one_unit_layout(),
            command,
            bins,
            signalled,
            files,
            on_bins,
            tweak,
        )
    }

    fn run_in(
        layout: crate::collect::Layout,
        command: &str,
        bins: &[(u64, u64)],
        signalled: &dyn Fn() -> bool,
        files: Vec<(&'static str, Vec<u8>)>,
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
            files,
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

    /// A counter's mean in a bin, by name.
    fn mean_of(counters: &[(&str, f64)], name: &str) -> f64 {
        let found = counters.iter().find(|c| c.0 == name);
        found
            .unwrap_or_else(|| panic!("recipe names {name}, which the bin never wrote"))
            .1
    }

    /// One unit's percent from its recorded recipe and the bin's counters.
    fn recipe_pct(recipe: &Value, counters: &[(&str, f64)]) -> f64 {
        let name = |v: &Value| v.as_str().unwrap().to_string();
        if let Some(pair) = recipe.get("sum_of") {
            let two = |i: usize| mean_of(counters, &name(&pair[i]));
            two(0) + two(1)
        } else if let Some(pair) = recipe.get("mean_of") {
            let two = |i: usize| mean_of(counters, &name(&pair[i]));
            (two(0) + two(1)) / 2.0
        } else if let Some(g) = recipe.get("gib_per_sec_over_peak") {
            let plus = g.get("plus").map_or(0.0, |p| mean_of(counters, &name(p)));
            let gib = mean_of(counters, &name(&g["counter"])) + plus;
            100.0 * gib * g["gb_per_gib"].as_f64().unwrap() / g["peak_gbs"].as_f64().unwrap()
        } else if let Some(m) = recipe.get("metric") {
            let factor = recipe.get("times").map_or(1.0, |t| t.as_f64().unwrap());
            mean_of(counters, &name(m)) * factor
        } else {
            panic!("a recipe the harness cannot apply: {recipe}")
        }
    }

    /// DIE-Util of a bin: the busier of its compute and memory units' recorded recipes.
    fn die_util_of(units: &[Value], counters: &[(&str, f64)]) -> f64 {
        let busiest = |class: &str| {
            (units.iter())
                .filter(|u| u["class"] == class)
                .map(|u| recipe_pct(&u["recipe"], counters))
                .fold(f64::NAN, f64::max)
        };
        busiest("compute").max(busiest("memory"))
    }

    /// Every run that writes counters.csv: the kept rows give the report's coverage and
    /// DIE-Util, and none kept means the report has neither; the bin count in
    /// diagnostics.json is the row count.
    fn replay(folder: &std::collections::BTreeMap<String, String>, report: &Value) {
        let Some(csv) = folder.get("counters.csv") else {
            return;
        };
        let rows: Vec<Vec<&str>> = csv
            .lines()
            .skip(1)
            .map(|l| l.split(',').collect())
            .collect();
        let num = |c: &Vec<&str>, i: usize| c[i].parse::<f64>().unwrap();
        let kept: Vec<_> = rows.iter().filter(|c| c[7] == "true").collect();
        let (die, coverage) = (
            report["results"]["die_util_pct"].as_f64(),
            report["results"]["chip_coverage"].as_f64(),
        );
        if kept.is_empty() {
            assert!(die.is_none() && coverage.is_none_or(|c| c == 0.0), "{csv}");
        } else {
            let units = report["results"]["units"].as_array().unwrap();
            let mut bins: std::collections::BTreeMap<(&str, &str), Vec<(&str, f64)>> =
                Default::default();
            for c in &kept {
                bins.entry((c[0], c[1]))
                    .or_default()
                    .push((c[3], num(c, 6)));
            }
            let (mut covered, mut weighted) = (0.0, 0.0);
            for (&(from, to), counters) in &bins {
                let width = to.parse::<f64>().unwrap() - from.parse::<f64>().unwrap();
                covered += width;
                weighted += width * die_util_of(units, counters);
            }
            let run_s = report["elapsed_s"].as_f64().unwrap();
            assert!((coverage.unwrap() - covered / run_s).abs() < 0.02, "{csv}");
            assert!((die.unwrap() - weighted / covered).abs() < 1e-6, "{csv}");
        }
        let note = report["notes"]
            .as_array()
            .and_then(|n| {
                (n.iter().filter_map(Value::as_str))
                    .find(|n| n.starts_with("Capture bins left out"))
            })
            .unwrap_or_else(|| panic!("no exclusion note beside counters.csv: {csv}"));
        let bins_with = |reason: &str| {
            let mut b: Vec<_> = rows
                .iter()
                .filter(|c| c[7] == "false" && c[8].split(';').any(|r| r == reason))
                .map(|c| (c[0], c[1]))
                .collect();
            b.sort_unstable();
            b.dedup();
            b.len()
        };
        let said = |label: &str| -> usize {
            let tail = note.split(label).nth(1).unwrap();
            tail.split(';').next().unwrap().trim().parse().unwrap()
        };
        for (label, reason) in [
            ("outside the run:", "outside_run"),
            ("unusable sample:", "unusable_sample"),
            ("cut by signal:", "cut_by_signal"),
            ("fewer ring buffers than the chip has:", "incomplete_rings"),
            ("counter with no mean:", "no_samples"),
            ("counter mean not finite:", "mean_not_finite"),
            ("under 95% of its rows:", "partial_rows"),
            ("IOReport missing:", "no_ioreport"),
            ("counter missing:", "missing_counter"),
            ("no sample emitted:", "not_summarized"),
        ] {
            assert_eq!(said(label), bins_with(reason), "{label} {note} {csv}");
        }
        let total: usize = (note.split("left out: ").nth(1).unwrap())
            .split([' ', ';'])
            .next()
            .unwrap()
            .parse()
            .unwrap();
        let all: std::collections::BTreeSet<_> = (rows.iter())
            .filter(|c| c[7] == "false")
            .map(|c| (c[0], c[1]))
            .collect();
        assert_eq!(total, all.len(), "{note} {csv}");
        assert!(
            rows.iter().all(|c| c[7] == "true" || !c[8].is_empty()),
            "a bin left out with no reason: {csv}"
        );
        if let Some(d) = folder.get("diagnostics.json") {
            let d: Value = serde_json::from_str(d).unwrap();
            if let Some(n) = d["bins"].as_u64() {
                assert_eq!(n as usize, rows.len(), "{csv}");
            }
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
        let layout = one_unit_layout();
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
        let wrote = dir.join("report.json").exists();
        if wrote {
            replayed(&dir);
        }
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
        assert_eq!((d.code, d.stored, d.report), (code(3), Some(false), false));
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
        assert_eq!((d.code, d.stored, d.report), (code(3), Some(false), false));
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

    /// Every figure the report states about the capture comes back from the files beside
    /// it: counters.csv gives the coverage, the window, the bins left out and DIE-Util
    /// (the mean of the kept means); diagnostics.json gives the limit, the pause, the
    /// save time and where the capture started. The notes are rebuilt from those alone.
    #[test]
    fn the_counter_figures_come_back_from_the_files_the_run_writes() {
        let bins = [(0, 100), (100, 200), (200, 300)];
        let d = run_with("sleep 0.5", &bins, &|| false, Vec::new(), &[]);
        assert!(d.folder.contains_key("gpu_util.csv"));
        let csv = &d.folder["counters.csv"];
        let rows: Vec<Vec<&str>> = csv
            .lines()
            .skip(1)
            .map(|l| l.split(',').collect())
            .collect();
        assert_eq!(rows.len(), 3, "{csv}");
        let num = |c: &Vec<&str>, i: usize| c[i].parse::<f64>().unwrap();
        let kept: Vec<_> = rows.iter().filter(|c| c[7] == "true").collect();
        let out = rows.iter().filter(|c| c[8] == "outside_run").count();
        assert_eq!((kept.len(), out), (2, 1), "{csv}");
        let diag: Value = serde_json::from_str(&d.folder["diagnostics.json"]).unwrap();
        let run_s = d.report["elapsed_s"].as_f64().unwrap();
        let covered: f64 = kept.iter().map(|c| num(c, 1) - num(c, 0)).sum();
        let coverage = d.report["results"]["chip_coverage"].as_f64().unwrap();
        assert!(
            (coverage - covered / run_s).abs() < 0.02,
            "{coverage} {covered} {run_s}"
        );
        let mean = kept.iter().map(|c| num(c, 6)).sum::<f64>() / kept.len() as f64;
        let die = d.report["results"]["die_util_pct"].as_f64().unwrap();
        assert!((die - mean).abs() < 1e-9, "{die} vs {mean}");
        let started = diag["capture_start_s"].as_f64().unwrap();
        let first = kept.iter().map(|c| num(c, 0)).fold(f64::MAX, f64::min) - started;
        let last = kept.iter().map(|c| num(c, 1)).fold(f64::MIN, f64::max) - started;
        let (limit, bin_ms) = (
            diag["limit_s"].as_u64().unwrap(),
            diag["bin_ms"].as_u64().unwrap(),
        );
        let (pause, save) = (
            diag["pause_ms"].as_f64().unwrap(),
            diag["trace_stop_save_ms"].as_f64().unwrap(),
        );
        let want = [
            format!("Chip counters: xctrace capture, experimental; window: {first:.1} to {last:.1} s after the counters started; capture limit: {limit} s"),
            format!("Capture bins left out: {out} of {bin_ms} ms; outside the run: {out}; unusable sample: 0; cut by signal: 0; counter from fewer ring buffers than the chip has: 0; counter under 95% of its rows: 0; IOReport missing: 0; counter missing: 0; counter with no mean: 0; counter mean not finite: 0; no sample emitted: 0"),
            format!("Capture start: requested 0 s; actual {started:.1} s; capture limit: {limit} s. Clock and power sampling pause: {:.1} s", pause / 1e3),
            format!("Trace stop and save after run: {:.1} s", save / 1e3),
        ];
        let notes: Vec<String> = d.report["notes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n.as_str().unwrap().to_string())
            .filter(|n| {
                ["Chip counters", "Capture ", "Trace stop"]
                    .iter()
                    .any(|p| n.starts_with(p))
            })
            .collect();
        assert_eq!(notes, want);
    }

    /// A bin whose chip value is NaN is not in the summary or samples.csv, so counters.csv
    /// does not keep it, and the replay's coverage and DIE-Util agree with the report.
    #[test]
    fn a_nan_chip_value_bin_is_not_kept() {
        let bins = [(0, 100), (100, 200), (200, 300)];
        let d = run_tweaked("sleep 0.5", &bins, &|| false, Vec::new(), &[], |f| Fake {
            nan_at: Some(200),
            ..f
        });
        let rows: Vec<Vec<&str>> = d.folder["counters.csv"]
            .lines()
            .skip(1)
            .map(|l| l.split(',').collect())
            .collect();
        let shown: Vec<_> = rows.iter().map(|c| (c[6], c[7], c[8])).collect();
        assert_eq!(
            shown,
            [
                ("40", "false", "outside_run"),
                ("40", "true", ""),
                ("", "false", "unusable_sample")
            ]
        );
        let notes = d.report["notes"].as_array().unwrap();
        let note = |prefix: &str| {
            let n = notes.iter().filter_map(Value::as_str);
            n.filter(|n| n.starts_with(prefix)).collect::<String>()
        };
        let window = note("Chip counters");
        assert!(window.contains("window: 0.1 to 0.2 s"), "{window}");
        let left = note("Capture bins left out");
        assert!(
            left.contains("2 of 100 ms; outside the run: 1; unusable sample: 1; cut by signal: 0"),
            "{left}"
        );
    }

    /// A row whose mean is missing or not finite, beside a sample that is otherwise
    /// eligible, leaves its bin out of the summary and says why in the CSV and the notes.
    #[test]
    fn a_counter_row_with_no_usable_mean_leaves_its_bin_out() {
        let bins = [(100, 200), (200, 300), (300, 400)];
        let d = run_tweaked("sleep 0.5", &bins, &|| false, Vec::new(), &[], |f| Fake {
            bad_mean: vec![(200, None), (300, Some(f64::INFINITY))],
            ..f
        });
        let csv = &d.folder["counters.csv"];
        let diag: Value = serde_json::from_str(&d.folder["diagnostics.json"]).unwrap();
        assert_eq!(
            diag["settled"],
            "1 kept; [(\"mean_not_finite\", 1), (\"no_samples\", 1)]"
        );
        assert_eq!(csv.matches(",true,").count(), 1, "{csv}");
        assert_eq!(csv.matches(",false,no_samples,").count(), 1, "{csv}");
        assert_eq!(csv.matches(",false,mean_not_finite,").count(), 1, "{csv}");
        let left = notes(&d.report);
        assert!(left.contains("left out: 2 of 100 ms;"), "{left}");
        assert!(
            left.contains("counter with no mean: 1; counter mean not finite: 1;"),
            "{left}"
        );
    }

    /// A run of `true` whose source is the real xctrace chip source over the recorded
    /// m4max_full run, its counter rows edited as `edit` says; the run is the recorded
    /// one, ended `cut_ns` before the last bin's end. Returns the counters.csv and diagnostics.json it wrote.
    fn recorded_run(
        edit: fn(&mut Vec<crate::collect::CounterRow>),
        cut_ns: u64,
    ) -> (String, Value, u64) {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        let tmp =
            std::env::temp_dir().join(format!("diescope-recorded-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let (scratch, out) = (tmp.join("scratch"), tmp.join("report"));
        std::fs::create_dir_all(&scratch).unwrap();
        let c = crate::fixtures::m4max_full();
        let (chip_layout, found) = c.replay();
        let base = fake::open().layout;
        let engines = base.chip_units.len()..base.n_units();
        let mut layout = crate::collect::Layout {
            chip_units: chip_layout.chip_units.clone(),
            unit_slugs: chip_layout.unit_slugs.clone(),
            unit_info: chip_layout.unit_info.clone(),
            ..base.clone()
        };
        layout.unit_slugs.extend(&base.unit_slugs[engines.clone()]);
        layout.unit_info.extend(&base.unit_info[engines]);
        let chip = crate::collect::apple::xctrace_chip::replayed(
            &layout,
            (found.samples, found.rows),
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
        live.t_start = c.t_start();
        let last = live.samples.iter().map(|s| s.end_ns).max().unwrap();
        live.conclude(ended, last - cut_ns).unwrap();
        let csv = std::fs::read_to_string(out.join("counters.csv")).unwrap();
        let diag = std::fs::read_to_string(out.join("diagnostics.json")).unwrap();
        std::fs::remove_dir_all(&tmp).unwrap();
        (csv, serde_json::from_str(&diag).unwrap(), c.t_start())
    }

    /// counters.csv and the bins block of diagnostics.json say the same: the kept bins,
    /// every reason's bins and the window; and kept plus left out is every bin named.
    fn files_agree(csv: &str, diag: &Value, t_start: u64) {
        let b = &diag["bins"];
        let mut all = std::collections::BTreeSet::new();
        let mut kept = std::collections::BTreeSet::new();
        let mut why: std::collections::BTreeMap<String, std::collections::BTreeSet<String>> =
            Default::default();
        let at = |secs: &str| {
            let s: f64 = secs.parse().unwrap();
            (i128::from(t_start) + (s * 1e9).round() as i128) as u64
        };
        let (mut first, mut last) = (u64::MAX, u64::MIN);
        for line in csv.lines().skip(1) {
            let f: Vec<&str> = line.split(',').collect();
            all.insert(f[0].to_string());
            if f[7] == "true" {
                kept.insert(f[0].to_string());
                first = first.min(at(f[0]));
                last = last.max(at(f[1]));
            }
            for r in f[8].split(';').filter(|r| !r.is_empty()) {
                why.entry(r.to_string())
                    .or_default()
                    .insert(f[0].to_string());
            }
        }
        assert_eq!(b["kept"].as_u64().unwrap() as usize, kept.len());
        let said: std::collections::BTreeMap<String, u64> = b["left_out"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, v)| (k.clone(), v.as_u64().unwrap()))
            .collect();
        let wrote: std::collections::BTreeMap<String, u64> = why
            .iter()
            .map(|(k, v)| (k.clone(), v.len() as u64))
            .collect();
        assert_eq!(said, wrote);
        let out: u64 = said.values().sum();
        assert_eq!(b["left_out_total"].as_u64().unwrap(), out);
        assert_eq!(kept.len() as u64 + out, all.len() as u64);
        assert_eq!(b["window"], serde_json::json!([first, last]));
    }

    fn count(d: &Value, k: &str) -> u64 {
        d["bins"]["left_out"][k].as_u64().unwrap_or(0)
    }

    fn edge(d: &Value, end: usize) -> u64 {
        d["bins"]["window"][end].as_u64().unwrap()
    }

    /// A counter row with no mean, inside the run, leaves its bin out as no_samples:
    /// the record the run settles and the file it writes both say so.
    #[test]
    fn an_interior_bin_with_no_mean_is_one_kept_bin_fewer_in_both_files() {
        let (csv, base, t0) = recorded_run(|_| {}, 0);
        files_agree(&csv, &base, t0);
        let (csv, cut, t0) = recorded_run(
            |rows| {
                let mut starts: Vec<u64> = (rows.iter())
                    .filter(|r| r.left_out.is_none())
                    .map(|r| r.start_ns)
                    .collect();
                starts.sort_unstable();
                starts.dedup();
                let mid = starts[starts.len() / 2];
                let hit =
                    |r: &&mut crate::collect::CounterRow| r.start_ns == mid && r.left_out.is_none();
                rows.iter_mut().find(hit).unwrap().mean = None;
            },
            0,
        );
        files_agree(&csv, &cut, t0);
        let kept = |d: &Value| d["bins"]["kept"].as_u64().unwrap();
        assert_eq!(kept(&cut), kept(&base) - 1);
        assert_eq!(
            (count(&cut, "no_samples"), count(&base, "no_samples")),
            (1, 0)
        );
        assert_eq!(
            (edge(&cut, 0), edge(&cut, 1)),
            (edge(&base, 0), edge(&base, 1))
        );
    }

    /// A run that ends half a bin before the last bin's end leaves that bin out as
    /// outside_run: kept drops by one, the window ends at the bin before, and the csv's
    /// last row says outside_run. The run's end is set, not timed.
    #[test]
    fn a_run_that_ends_inside_the_last_bin_moves_the_window_in_both_files() {
        let (_, base, _) = recorded_run(|_| {}, 0);
        let (csv, cut, t0) = recorded_run(|_| {}, 50_000_000);
        files_agree(&csv, &cut, t0);
        let kept = |d: &Value| d["bins"]["kept"].as_u64().unwrap();
        assert_eq!(kept(&cut), kept(&base) - 1);
        assert_eq!(count(&cut, "outside_run"), count(&base, "outside_run") + 1);
        assert_eq!(edge(&cut, 0), edge(&base, 0));
        assert_eq!(edge(&cut, 1) + 100_000_000, edge(&base, 1));
        let last = csv.lines().last().unwrap();
        assert!(last.contains(",false,outside_run,"), "{last}");
    }

    /// Two counters' rows for one bin give it the same reason in either order: the
    /// outranking one, in the CSV and the notes.
    #[test]
    fn a_bin_s_reason_does_not_depend_on_its_rows_order() {
        let reasons = |pair: [&'static str; 2]| {
            let d = run_tweaked(
                "sleep 0.5",
                &[(100, 200)],
                &|| false,
                Vec::new(),
                &[],
                |f| Fake {
                    two_rows: vec![(100, pair)],
                    ..f
                },
            );
            let csv = d.folder["counters.csv"].clone();
            (csv, notes(&d.report))
        };
        for pair in [
            ["partial_rows", "outside_run"],
            ["outside_run", "partial_rows"],
        ] {
            let (csv, left) = reasons(pair);
            assert_eq!(csv.matches(",false,outside_run,").count(), 2, "{csv}");
            assert!(
                left.contains("left out: 1 of 100 ms; outside the run: 1;"),
                "{left}"
            );
            assert!(left.contains("counter under 95% of its rows: 0;"), "{left}");
        }
    }

    /// FP32 reads two counters summed and DRAM two bandwidth counters over a peak. Two
    /// kept 100 ms bins: FP32 40 and DRAM 30 give 40, then FP32 10 and DRAM 80 give 80,
    /// so 60 over 0.2 s of coverage, not the 47.5 or 12.5 the raw counters average to.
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
        let d = run_in(
            layout,
            "sleep 0.5",
            &bins,
            &|| false,
            Vec::new(),
            &[],
            |f| Fake {
                counters: vec![
                    (
                        100,
                        vec![
                            ("F32 Utilization", 25.0),
                            ("F16 Utilization", 15.0),
                            ("Read GiB/s", 100.0),
                            ("Write GiB/s", 50.0),
                        ],
                    ),
                    (
                        200,
                        vec![
                            ("F32 Utilization", 5.0),
                            ("F16 Utilization", 5.0),
                            ("Read GiB/s", 300.0),
                            ("Write GiB/s", 100.0),
                        ],
                    ),
                ],
                unit_values: vec![(100, vec![40.0, 30.0]), (200, vec![10.0, 80.0])],
                ..f
            },
        );
        let csv = &d.folder["counters.csv"];
        assert_eq!(csv.matches(",true,").count(), 8, "{csv}");
        let die = d.report["results"]["die_util_pct"].as_f64().unwrap();
        assert!((die - 60.0).abs() < 1e-6, "{die}");
        let run_s = d.report["elapsed_s"].as_f64().unwrap();
        let coverage = d.report["results"]["chip_coverage"].as_f64().unwrap();
        assert!((coverage - 0.2 / run_s).abs() < 0.02, "{coverage} {run_s}");
    }

    /// Counter rows with no sample behind them are bins too: one crossing the run's start
    /// is outside the run, one inside has no sample emitted, and the notes count both as
    /// the CSV does.
    #[test]
    fn counter_rows_with_no_sample_are_classified_once() {
        let bins = [(100, 200), (200, 300)];
        let d = run_tweaked("sleep 0.5", &bins, &|| false, Vec::new(), &[], |f| Fake {
            unsampled: vec![(0, 100), (300, 400)],
            ..f
        });
        let csv = &d.folder["counters.csv"];
        assert_eq!(csv.matches(",false,outside_run,").count(), 1, "{csv}");
        assert_eq!(csv.matches(",false,not_summarized,").count(), 1, "{csv}");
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
        assert!(d.folder["counters.csv"].contains(",false,outside_run,"));
    }

    /// A signal after the capture has already given samples leaves none of them, so the
    /// report has no DIE-Util from a bin a cut capture may have half filled.
    #[test]
    fn a_signal_after_a_nonempty_drain_reports_no_die_util() {
        let d = run_with("true", &[], &|| true, Vec::new(), &[(0, 100)]);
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
        let csv = &d.folder["counters.csv"];
        assert_eq!(csv.matches(",false,outside_run,").count(), 1, "{csv}");
        assert_eq!(csv.matches(",false,cut_by_signal,").count(), 2, "{csv}");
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
