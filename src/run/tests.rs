use super::*;
use crate::parse_args;

fn parse(args: &[&str]) -> Result<Options> {
    parse_args::<Options>(args)
}

#[test]
fn the_defaults_measure_gpu_zero_every_10_ms() {
    let o = parse(&["sleep", "5"]).unwrap();
    assert_eq!((o.device, o.interval_ms), (0, 10));
    assert!(o.report.is_none());
    assert_eq!(o.command, ["sleep", "5"]);
    o.validate().unwrap();
}

#[test]
fn every_flag_before_the_command_is_read() {
    let o = parse(&[
        "--device",
        "2",
        "--interval-ms",
        "5",
        "--report",
        "out",
        "--",
        "python",
        "t.py",
    ])
    .unwrap();
    assert_eq!((o.device, o.interval_ms), (2, 5));
    assert_eq!(o.report.as_deref(), Some(std::path::Path::new("out")));
    assert_eq!(o.command, ["python", "t.py"]);
    // A repeated flag's last value wins.
    assert_eq!(
        parse(&["--device", "1", "--device", "3", "x"])
            .unwrap()
            .device,
        3
    );
}

/// The first word that isn't a flag starts the command, and the rest is its own, flags and
/// all; `--` starts it too, for a name that begins with a dash.
#[test]
fn the_command_starts_at_the_first_word_or_after_dashes() {
    let e = parse(&["--bad-flag"]).err().unwrap().to_string();
    assert!(
        e.starts_with("unexpected argument '--bad-flag' found"),
        "{e}"
    );
    let e = parse(&["--interval-ms", "5", "-x", "true"]).err().unwrap();
    assert!(
        e.to_string().starts_with("unexpected argument '-x' found"),
        "{e}"
    );
    // A lone dash is a word, as in most tools, so it names the command.
    assert_eq!(parse(&["-"]).unwrap().command, ["-"]);
    assert_eq!(
        parse(&["--", "-weird-name"]).unwrap().command,
        ["-weird-name"]
    );
    assert_eq!(parse(&["ls", "--bad"]).unwrap().command, ["ls", "--bad"]);
    assert_eq!(
        parse(&["--device", "1", "ls", "--device", "9"])
            .unwrap()
            .command,
        ["ls", "--device", "9"]
    );
}

#[test]
fn a_run_needs_a_command_and_an_interval() {
    let e = parse(&[]).unwrap().validate().unwrap_err().to_string();
    assert!(
        e.starts_with("no command given\n\nUsage: diescope run [options] -- <command>"),
        "{e}"
    );
    let e = parse(&["--interval-ms", "0", "x"])
        .unwrap()
        .validate()
        .unwrap_err();
    assert_eq!(e.to_string(), "--interval-ms needs at least 1, got 0");
    // Past 10 ms the sample each drain drops is more than 1% of the run.
    for long in ["11", "1000", &u64::MAX.to_string()] {
        let e = parse(&["--interval-ms", long, "x"])
            .unwrap()
            .validate()
            .unwrap_err();
        assert!(
            e.to_string()
                .starts_with(&format!("--interval-ms can be at most 10, got {long}. ")),
            "{e}"
        );
    }
    for ok in ["1", "10"] {
        parse(&["--interval-ms", ok, "x"])
            .unwrap()
            .validate()
            .unwrap();
    }
    assert!(parse(&["--interval-ms", "-3", "x"]).is_err());
    assert!(parse(&["--device", "one", "x"]).is_err());
}

#[test]
fn how_the_command_ended_becomes_an_exit_code() {
    assert_eq!(Exit::Code(0).code(), 0);
    assert_eq!(Exit::Code(7).code(), 7);
    assert_eq!(Exit::Signal(15).code(), 143);
    assert_eq!(Exit::Code(7).describe(), "exited with code 7");
    assert_eq!(Exit::Signal(9).describe(), "was killed by signal 9");
    use std::os::unix::process::ExitStatusExt;
    assert_eq!(
        exit_of(std::process::ExitStatus::from_raw(3 << 8)),
        Exit::Code(3)
    );
    assert_eq!(
        exit_of(std::process::ExitStatus::from_raw(9)),
        Exit::Signal(9)
    );
}

/// A dead sampler leaves what it sent, with its note; any other counter error ends the
/// measurement.
#[test]
fn a_dead_sampler_is_a_note_and_other_errors_fail() {
    let died: anyhow::Error = collect::SamplerDied("the sampler died".into()).into();
    assert_eq!(
        ChipStop::from(died),
        ChipStop::Died("the sampler died".into())
    );
    let other = anyhow::anyhow!("decode failed").context("draining");
    assert_eq!(
        ChipStop::from(other),
        ChipStop::Failed("draining: decode failed".into())
    );
}

/// A GPU with no chip counters, reading `util` over every span since its last read.
struct Counterless {
    ident: collect::Identity,
    util: f64,
    error: Option<&'static str>,
    libraries: Vec<(&'static str, &'static str)>,
    /// Spans it still gives; after them every read is lost.
    spans_left: usize,
    util_notes: Vec<String>,
    last_ns: Option<u64>,
}

impl collect::DeviceSource for Counterless {
    fn identity(&self) -> &collect::Identity {
        &self.ident
    }

    fn read_util(&mut self, now_ns: u64, out: &mut Vec<collect::UtilSpan>) {
        let start = self.last_ns.replace(now_ns).filter(|s| *s < now_ns);
        if let Some(start_ns) = start.filter(|_| self.spans_left > 0) {
            self.spans_left -= 1;
            out.push(collect::UtilSpan {
                start_ns,
                end_ns: now_ns,
                value: self.util,
                source: collect::UtilSource::Samples,
            });
        }
    }

    fn util_source(&self) -> collect::UtilSource {
        collect::UtilSource::Samples
    }

    fn util_label(&self, _: collect::UtilSource) -> &'static str {
        "test-source"
    }

    fn util_fallback(&self) -> Option<&'static str> {
        None
    }

    fn util_reaches(&self, t_ns: u64) -> bool {
        self.last_ns.is_some_and(|l| l >= t_ns)
    }

    fn engines_now(&self) -> Vec<Option<f64>> {
        Vec::new()
    }

    fn compute_holders(&self) -> Option<Vec<u32>> {
        None
    }

    fn gpu_util_label(&self) -> &'static str {
        "GPU-Util (test-label)"
    }

    fn util_notes(&self) -> Vec<String> {
        self.util_notes.clone()
    }

    fn libraries(&self) -> Vec<(&'static str, String)> {
        (self.libraries.iter())
            .map(|(name, version)| (*name, version.to_string()))
            .collect()
    }

    fn util_error(&self) -> Option<String> {
        self.error.map(str::to_string)
    }
}

pub(super) struct NoChip;

impl collect::ChipSource for NoChip {
    fn label(&self) -> &'static str {
        "off"
    }

    fn chip(&self) -> &str {
        "test chip"
    }

    fn set(&mut self, _: bool, _: bool, _: &mut Vec<collect::Sample>) -> Result<()> {
        Ok(())
    }

    fn drain(&mut self, _: &mut Vec<collect::Sample>) -> Result<()> {
        Ok(())
    }

    fn reads_counters(&self) -> bool {
        false
    }
}

/// What a counterless run's device does, and the name of the run's folder.
struct Script {
    name: &'static str,
    error: Option<&'static str>,
    libraries: Vec<(&'static str, &'static str)>,
    chip_failed: bool,
    /// Spans it gives before every read is lost.
    spans_left: usize,
    util_notes: Vec<String>,
}

impl Script {
    fn new(name: &'static str) -> Script {
        Script {
            name,
            error: None,
            libraries: Vec::new(),
            chip_failed: false,
            spans_left: usize::MAX,
            util_notes: Vec::new(),
        }
    }
}

fn counterless_run(error: Option<&'static str>) -> (String, std::path::PathBuf) {
    let name = if error.is_some() { "fails" } else { "reads" };
    counterless_run_with(Script {
        error,
        ..Script::new(name)
    })
}

/// Runs `sleep 0.3` on a counterless GPU into a new report folder, and says how `run`
/// ended and what the folder holds.
fn counterless_run_with(script: Script) -> (String, std::path::PathBuf) {
    let Script {
        name,
        error,
        libraries,
        chip_failed,
        spans_left,
        util_notes,
    } = script;
    let dir = std::env::temp_dir().join(format!(
        "diescope-counterless-{}-{name}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let report = dir.to_str().unwrap();
    let opts = parse(&["--report", report, "--", "sleep", "0.3"]).unwrap();
    let ident = collect::Identity {
        index: 0,
        name: "Test GPU".into(),
        pci_bus_id: String::new(),
        driver: None,
        architecture: None,
        compute_capability: None,
        memory_peak: None,
    };
    let device = Counterless {
        ident,
        util: 40.0,
        error,
        libraries,
        spans_left,
        util_notes,
        last_ns: None,
    };
    let opener = Box::new(|_| Ok(Box::new(NoChip) as Box<dyn collect::ChipSource>));
    let gpu = collect::Gpu::new(Box::new(device), collect::Layout::empty(), opener);
    let chip = gpu.open_chip(cadence(opts.interval_ms)).unwrap();
    let layout = gpu.layout.clone();
    let mut live = Live::begin(&opts, gpu, layout, chip).unwrap();
    let status = live.wait();
    let t_end = live.stop();
    live.chip_stop = chip_failed.then(|| ChipStop::Failed("counters lost".into()));
    let code = live.conclude(status, t_end).unwrap();
    (format!("{code:?}"), dir)
}

/// The libraries a source names are notes, one `name version` each.
#[test]
fn the_libraries_a_source_names_are_notes() {
    let (_, dir) = counterless_run_with(Script {
        libraries: vec![("amd_smi", "26.2.2"), ("hsa", "1.0")],
        ..Script::new("libraries")
    });
    let report: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("report.json")).unwrap()).unwrap();
    let notes = report["notes"].as_array().unwrap();
    for want in ["amd_smi 26.2.2", "hsa 1.0"] {
        assert!(notes.iter().any(|n| n == want), "{want}: {notes:?}");
    }
    assert!(report["measurement"].get("libraries").is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

/// The line a failed chip prints names GPU-Util as its device does.
#[test]
fn a_stalled_run_names_gpu_util_as_the_device_does() {
    let (_, dir) = counterless_run_with(Script {
        chip_failed: true,
        ..Script::new("stalled")
    });
    let said = collect::SAID.with(|s| s.borrow().clone());
    let line = said.iter().find(|l| l.contains("over the run:")).unwrap();
    assert!(
        line.starts_with("  GPU-Util (test-label) over the run: "),
        "{line}"
    );
    assert!(!dir.exists());
}

/// A device that never read GPU-Util fails the run with its reason and writes no report.
#[test]
fn a_device_that_never_read_gpu_util_fails_the_run() {
    let (code, dir) = counterless_run(Some("no reading"));
    assert_eq!(code, format!("{:?}", ExitCode::from(MEASUREMENT_FAILED)));
    assert!(!dir.exists());
    let said = collect::SAID.with(|s| s.borrow().clone());
    assert!(
        said.contains(&"diescope: no reading".to_string()),
        "{said:?}"
    );
}

/// A source with no counters has GPU-Util over the whole run, in the report and in the
/// chart, no units, and a note that it read no chip counters.
#[test]
fn a_counterless_run_reports_gpu_util_over_the_whole_run() {
    let (code, dir) = counterless_run(None);
    assert_eq!(code, format!("{:?}", ExitCode::SUCCESS));
    let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap();
    let report: serde_json::Value = serde_json::from_str(&read("report.json")).unwrap();
    assert_eq!(report["results"]["gpu_util_pct"], 40.0);
    let shown = crate::view::headline(&report);
    assert!(shown.contains("GPU-Util (nvidia-smi)"), "{shown}");
    assert!(shown.contains("40.0%"), "{shown}");
    assert!(report["results"]["die_util_pct"].is_null());
    assert!(report["results"]["units"].is_null());
    let notes = report["notes"].as_array().unwrap();
    assert!(
        notes.iter().any(|n| n == "chip counters: none"),
        "{notes:?}"
    );
    let chart = read("chart.csv");
    let row = chart.lines().nth(1).unwrap();
    assert!(row.split(',').nth(2).is_some_and(|v| v == "40"), "{chart}");
    assert_eq!(read("samples.csv").lines().count(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Reads lost after the first span leave GPU-Util with the share of the run it covers,
/// and the device's note of the dropout, both in the report and on the page.
#[test]
fn a_dropout_keeps_the_reading_with_its_coverage_and_note() {
    let note = "2 IOReport reads failed during the run; the last: IOReport gave no sample";
    let (code, dir) = counterless_run_with(Script {
        spans_left: 1,
        util_notes: vec![note.to_string()],
        ..Script::new("dropout")
    });
    assert_eq!(code, format!("{:?}", ExitCode::SUCCESS));
    let text = std::fs::read_to_string(dir.join("report.json")).unwrap();
    let report: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(report["results"]["gpu_util_pct"], 40.0);
    let coverage = report["results"]["gpu_util_coverage"].as_f64().unwrap();
    assert!(coverage < 0.9, "{coverage}");
    let notes = report["notes"].as_array().unwrap();
    assert!(notes.iter().any(|n| n == note), "{notes:?}");
    let shown = crate::view::headline(&report);
    assert!(shown.contains("readings cover "), "{shown}");
    assert!(shown.contains("of the run"), "{shown}");
    let _ = std::fs::remove_dir_all(&dir);
}

fn refused(args: &[&str]) -> String {
    parse(args).unwrap().validate().unwrap_err().to_string()
}

#[test]
fn the_capture_options_need_the_xctrace_counters() {
    for flag in [
        ["--capture-s", "5"],
        ["--capture-at", "2"],
        ["--keep-capture", "/x"],
    ] {
        let e = refused(&[flag[0], flag[1], "true"]);
        assert_eq!(e, format!("{} needs --counters xctrace", flag[0]));
    }
}

#[test]
fn the_capture_length_and_start_have_limits() {
    for s in ["0", "21", "-1"] {
        let e = refused(&["--counters", "xctrace", "--capture-s", s, "true"]);
        assert_eq!(e, format!("--capture-s takes 1 to 20, got {s}"));
    }
    for at in ["0", "-2", "inf"] {
        let e = refused(&["--counters", "xctrace", "--capture-at", at, "true"]);
        assert_eq!(e, format!("--capture-at takes seconds above 0, got {at}"));
    }
}

#[test]
fn a_capture_length_in_fractions_of_a_second_is_not_a_number_of_seconds() {
    let e = parse(&["--counters", "xctrace", "--capture-s", "2.5", "true"]).err();
    let said = e.unwrap().to_string();
    assert!(
        said.contains("invalid value '2.5' for '--capture-s <S>'"),
        "{said}"
    );
}

#[cfg(not(target_os = "macos"))]
#[test]
fn xctrace_is_refused_off_macos_naming_the_platform() {
    let e = refused(&["--counters", "xctrace", "true"]);
    assert_eq!(e, "--counters xctrace reads Apple GPUs on macOS only");
}
