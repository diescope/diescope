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
    last_ns: Option<u64>,
}

impl collect::DeviceSource for Counterless {
    fn identity(&self) -> &collect::Identity {
        &self.ident
    }

    fn read_util(&mut self, now_ns: u64, out: &mut Vec<collect::UtilSpan>) {
        if let Some(start_ns) = self.last_ns.replace(now_ns).filter(|s| *s < now_ns) {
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
        "ioreport-test"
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

    fn util_error(&self) -> Option<String> {
        self.error.map(str::to_string)
    }
}

struct NoChip;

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

/// Runs `sleep 0.3` on a counterless GPU into a new report folder, and says how `run`
/// ended and what the folder holds.
fn counterless_run(error: Option<&'static str>) -> (String, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!(
        "diescope-counterless-{}-{}",
        std::process::id(),
        error.is_some()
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
        last_ns: None,
    };
    let opener = Box::new(|_| Ok(Box::new(NoChip) as Box<dyn collect::ChipSource>));
    let gpu = collect::Gpu::new(Box::new(device), collect::Layout::empty(), opener);
    let chip = gpu.open_chip(cadence(opts.interval_ms)).unwrap();
    let layout = gpu.layout.clone();
    let mut live = Live::begin(&opts, gpu, layout, chip).unwrap();
    let status = live.wait();
    let t_end = live.stop();
    let code = live.conclude(status, t_end).unwrap();
    (format!("{code:?}"), dir)
}

/// A device that never read GPU-Util fails the run with its reason and writes no report.
#[test]
fn a_device_that_never_read_gpu_util_fails_the_run() {
    let (code, dir) = counterless_run(Some("no reading"));
    assert_eq!(code, format!("{:?}", ExitCode::from(MEASUREMENT_FAILED)));
    assert!(!dir.exists());
}

/// A source with no counters has GPU-Util over the whole run, in the report and in the
/// chart, and its units listed unmeasured.
#[test]
fn a_counterless_run_reports_gpu_util_over_the_whole_run() {
    let (code, dir) = counterless_run(None);
    assert_eq!(code, format!("{:?}", ExitCode::SUCCESS));
    let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap();
    let report: serde_json::Value = serde_json::from_str(&read("report.json")).unwrap();
    assert_eq!(report["results"]["gpu_util_pct"], 40.0);
    assert!(report["results"]["die_util_pct"].is_null());
    let chart = read("chart.csv");
    let row = chart.lines().nth(1).unwrap();
    assert!(row.split(',').nth(2).is_some_and(|v| v == "40"), "{chart}");
    assert_eq!(read("samples.csv").lines().count(), 1);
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
    let e = refused(&["--counters", "xctrace", "--capture-s", "0", "true"]);
    assert_eq!(e, "--capture-s takes 1 to 20, got 0");
    let e = refused(&["--counters", "xctrace", "--capture-s", "21", "true"]);
    assert_eq!(e, "--capture-s takes 1 to 20, got 21");
    for at in ["0", "-1", "NaN"] {
        let e = refused(&["--counters", "xctrace", "--capture-at", at, "true"]);
        assert!(e.starts_with("--capture-at takes seconds above 0"), "{e}");
    }
}

#[cfg(not(target_os = "macos"))]
#[test]
fn xctrace_is_refused_off_macos_naming_the_platform() {
    let e = refused(&["--counters", "xctrace", "true"]);
    assert_eq!(e, "--counters xctrace reads Apple GPUs on macOS only");
}
