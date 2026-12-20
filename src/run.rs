//! `diescope run`: measure one command, then print GPU-Util next to DIE-Util.

mod capture;
mod counters;
mod finish;
mod live;
mod others;
pub(crate) mod render;
mod report;
mod signals;

pub(crate) use report::{recipe_json, METHOD, SCHEMA};

use counters::{cadence, Counters, DrainGate};
use live::Live;
use others::Others;

use crate::collect::{self, peaks};
use anyhow::{bail, Result};
use std::path::PathBuf;
use std::process::{Command, ExitCode};
use std::time::Duration;

/// `run`'s flags. The first word that isn't a flag starts the command, and the rest is its
/// own, flags and all; `--` starts it too, for a command whose name begins with a dash.
#[derive(clap::Args)]
pub(crate) struct Options {
    /// Measure GPU N, numbered as nvidia-smi numbers them (0 by default)
    #[arg(long, value_name = "N", default_value_t = 0, hide_default_value = true)]
    device: u32,
    /// Sample the chip counters every N ms, 1 to 10 (10 by default)
    #[arg(
        long,
        value_name = "N",
        default_value_t = 10,
        hide_default_value = true
    )]
    interval_ms: u64,
    /// Read the chip counters with xctrace: an experimental capture of a window of the run
    /// (Apple GPUs, macOS only)
    #[arg(long, value_name = "SOURCE")]
    counters: Option<CounterSource>,
    /// With --counters xctrace, capture for S seconds, 1 to 20 (5 by default)
    #[arg(long, value_name = "S", allow_negative_numbers = true)]
    capture_s: Option<i64>,
    /// With --counters xctrace, start capture S seconds into the run (S > 0; starts before the command if omitted)
    #[arg(long, value_name = "S", allow_negative_numbers = true)]
    capture_at: Option<f64>,
    /// With --counters xctrace, keep the trace, its template and its log in DIR, which
    /// must be new or empty (a trace is large)
    #[arg(long, value_name = "DIR")]
    keep_capture: Option<PathBuf>,
    /// For `calibrate`: also write counters.csv and the run's start into the report
    #[arg(long, hide = true, requires = "report")]
    calibration_files: bool,
    /// Read Apple's published memory bandwidth per chip from FILE (JSON: schema 1, version,
    /// rows of chip, cores, memory_gb, gbs, source, date) instead of the cached or built-in
    /// chip data; an invalid FILE refuses the run (Apple GPUs)
    #[arg(long, value_name = "FILE")]
    peaks: Option<PathBuf>,
    /// Write report.json, samples.csv, gpu_util.csv and chart.csv to DIR, which must be new or empty
    #[arg(long, value_name = "DIR")]
    report: Option<PathBuf>,
    /// The command to measure, with its arguments
    #[arg(trailing_var_arg = true, value_name = "COMMAND")]
    command: Vec<String>,
}

/// What `--counters` takes.
#[derive(clap::ValueEnum, Clone, Copy, Debug, PartialEq)]
pub(crate) enum CounterSource {
    Xctrace,
}

/// What `run --help` says before its options.
pub(crate) const ABOUT: &str = "Measure one command: GPU-Util next to DIE-Util";

/// What `run --help` says after its options.
pub(crate) const AFTER_HELP: &str = "\
Runs <command> and reports GPU-Util (nvidia-smi) next to DIE-Util (diescope): the busiest
unit's throughput as a percent of its peak, time-weighted, read from the chip's own
counters. Both cover the same time window. The gap is GPU-Util minus DIE-Util.

Exits with the command's exit code, or 128 plus the signal that killed it. If the
measurement or its report fails after the command started, it prints why and exits 3.
Ctrl-C, SIGTERM, or SIGHUP is passed on to the command, and the run is reported as stopped.";

impl Options {
    /// Refuses what can't be run, once all flags are read.
    fn validate(&self) -> Result<()> {
        if self.command.is_empty() {
            bail!("no command given\n\nUsage: diescope run [options] -- <command> [args...]");
        }
        self.validate_capture()?;
        // The counters refuse 0, but only after a GPU call, and the driver words it as an
        // invalid parameter.
        if self.interval_ms == 0 {
            bail!("--interval-ms needs at least 1, got 0");
        }
        // The drain period can't grow with the interval: the hardware buffer fills with
        // time, not samples, and 512 MB already overflows past a few seconds under load.
        if self.interval_ms > MAX_INTERVAL_MS {
            bail!(
                "--interval-ms can be at most {MAX_INTERVAL_MS}, got {}. The counters are \
                 drained once a second and each drain drops its first sample, so longer samples \
                 would leave more than 1% of the run unmeasured.",
                self.interval_ms
            );
        }
        Ok(())
    }
}

impl Options {
    /// Refuses wrong uses of `--counters xctrace` and its three options.
    fn validate_capture(&self) -> Result<()> {
        if self.counters.is_none() {
            if self.capture_s.is_some() {
                bail!("--capture-s needs --counters xctrace");
            }
            if self.capture_at.is_some() {
                bail!("--capture-at needs --counters xctrace");
            }
            if self.keep_capture.is_some() {
                bail!("--keep-capture needs --counters xctrace");
            }
            return Ok(());
        }
        if let Some(s) = self
            .capture_s
            .filter(|s| !(1..=capture::MAX_CAPTURE_S).contains(s))
        {
            bail!("--capture-s takes 1 to {}, got {s}", capture::MAX_CAPTURE_S);
        }
        if let Some(s) = self.capture_at.filter(|s| !(s.is_finite() && *s > 0.0)) {
            bail!("--capture-at takes seconds above 0, got {s}");
        }
        if !cfg!(target_os = "macos") {
            bail!("--counters xctrace reads Apple GPUs on macOS only");
        }
        match &self.keep_capture {
            Some(dir) => collect::check_keep_dir(dir),
            None => Ok(()),
        }
    }
}

pub(crate) fn run(opts: Options) -> Result<ExitCode> {
    opts.validate()?;
    peaks::activate(peaks::pick(
        opts.peaks.as_deref(),
        chips_cache().as_deref(),
    )?);
    let gpu = collect::open(opts.device)?;
    run_on(opts, gpu)
}

/// The chip data `diescope setup` cached, on a Mac.
fn chips_cache() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    return collect::apple::xctrace::cache_dir().map(|d| d.join("chips/apple.json"));
    #[cfg(not(target_os = "macos"))]
    None
}

/// The run on a GPU already found, with its options already checked.
fn run_on(opts: Options, gpu: collect::Gpu) -> Result<ExitCode> {
    // Opened before the command starts, so a GPU whose counters can't be read stops the run
    // with the reason, not after the command has run.
    let cadence = cadence(opts.interval_ms);
    let (layout, chip) = match opts.counters {
        Some(CounterSource::Xctrace) => {
            let limit = Duration::from_secs(opts.capture_s.map_or(5, |s| s as u64));
            let keep = opts.keep_capture.clone();
            gpu.open_opt_in(collect::XCTRACE, cadence, collect::Capture { limit, keep })?
        }
        None => (gpu.layout.clone(), gpu.open_chip(cadence)?),
    };
    let mut live = Live::begin(&opts, gpu, layout, chip)?;
    let status = live.wait();
    let t_end = live.stop();
    live.conclude(status, t_end)
}

/// The longest sampling interval, in ms: a hundredth of a drain period (`DRAIN_MS`), so
/// the sample each drain drops is 1% of the samples at most.
const MAX_INTERVAL_MS: u64 = counters::DRAIN_MS / 100;

/// How long the command gets to end after the first signal before it's sent SIGTERM, and
/// after that before it's sent SIGKILL.
const STOP_GRACE: Duration = Duration::from_secs(5);

/// Exit code when the command ran but its measurement or report failed.
const MEASUREMENT_FAILED: u8 = 3;

/// How often the run's loop checks the command, signals, GPU-Util, and the engines, in ms.
const POLL_MS: u64 = 100;

/// Why the chip counters stopped during the run.
#[derive(Debug, PartialEq)]
enum ChipStop {
    /// The sampler process died: what it sent stands, with this note.
    Died(String),
    /// Anything else: DIE-Util can't be measured.
    Failed(String),
}

impl From<anyhow::Error> for ChipStop {
    fn from(e: anyhow::Error) -> Self {
        match e.downcast_ref::<collect::SamplerDied>() {
            Some(d) => ChipStop::Died(d.0.clone()),
            None => ChipStop::Failed(format!("{e:#}")),
        }
    }
}

/// From wall time `start` to `end`, or 0 if the wall clock stepped back past `start`.
fn span_ns(start: u64, end: u64) -> u64 {
    end.saturating_sub(start)
}

/// How the measured command ended.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Exit {
    Code(i32),
    Signal(i32),
}

impl Exit {
    /// The exit code a shell gives this outcome: the command's own code, or 128 plus the
    /// signal that killed it.
    fn code(self) -> u8 {
        match self {
            Exit::Code(c) => c as u8,
            Exit::Signal(s) => (128 + s) as u8,
        }
    }

    fn describe(self) -> String {
        match self {
            Exit::Code(c) => format!("exited with code {c}"),
            Exit::Signal(s) => format!("was killed by signal {s}"),
        }
    }
}

/// How the command ended: its exit code, or the signal that killed it.
fn exit_of(status: std::process::ExitStatus) -> Exit {
    use std::os::unix::process::ExitStatusExt;
    match status.signal() {
        Some(signal) => Exit::Signal(signal),
        None => Exit::Code(status.code().unwrap_or(1)),
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
pub(crate) use report::tests::write_llama;
