//! A run from the first counter read to the command's end: `begin`, `wait`, `stop`.

use super::*;
use crate::collect::{Gpu, Sample, UtilSpan};
use crate::time::now_ns;
use anyhow::{Context, Result};
use std::process::Child;
use std::time::Instant;

/// A run in progress: the command is running and the readings are being taken.
pub(super) struct Live<'a> {
    pub(super) opts: &'a Options,
    pub(super) device: Box<dyn collect::DeviceSource>,
    pub(super) counters: Counters,
    pub(super) samples: Vec<Sample>,
    pub(super) util: Vec<UtilSpan>,
    pub(super) created_dir: bool,
    pub(super) t_start: u64,
    child: Child,
    // From the command's start the command is running, and diescope never leaves it
    // behind: a counter error stops sampling but not the wait, and a signal is passed on
    // to the command.
    pub(super) chip_stop: Option<ChipStop>,
    /// Samples a signal took back with `cut_by_signal`.
    pub(super) cut: Vec<Sample>,
    handled: u32,
    /// When the first signal arrived, and whether the command was sent SIGTERM for
    /// outlasting `STOP_GRACE` after it, and SIGKILL after another.
    stop_at: Option<Instant>,
    termed: bool,
    killed: bool,
    drains: DrainGate,
    /// Diescope's own pid and the command's: other load is what neither of them owns.
    ours: [u32; 2],
    pub(super) others: Others,
    others_read: Option<Instant>,
    started: Instant,
    /// When `--capture-at` started the capture: Unix ns.
    pub(super) capture_from: Option<u64>,
    /// How long that start took, with the clock and power readings paused.
    pub(super) capture_pause: Duration,
    /// Set for the pass right after the capture started, so a command that ends in it
    /// is told apart from one that ended long after.
    just_started: bool,
}

/// The command's end as the wait saw it: `None` when it couldn't be observed, because
/// waiting failed or a second signal said to stop waiting.
pub(super) type Ended = Option<std::process::ExitStatus>;

/// Tells the source its records weren't stored; a failure to keep them is said beside
/// whatever failed the run.
pub(super) fn release_records(counters: &mut Counters) {
    if let Err(e) = counters.keep_records(false) {
        collect::say(format!("diescope: {e:#}"));
    }
}

/// Removes the report folder again if this run made it and ends up writing nothing into
/// it. Only succeeds while empty, so nothing that appeared there is lost.
pub(super) fn remove_created_dir(opts: &Options, created_dir: bool) {
    if let (true, Some(dir)) = (created_dir, &opts.report) {
        let _ = std::fs::remove_dir(dir);
    }
}

impl<'a> Live<'a> {
    /// Opens the report folder, turns the counters on, and starts the command.
    pub(super) fn begin(
        opts: &'a Options,
        gpu: Gpu,
        layout: collect::Layout,
        chip: Box<dyn collect::ChipSource>,
    ) -> Result<Self> {
        let Gpu { mut device, .. } = gpu;
        let mut counters = Counters::new(chip, layout);

        // The report folder is made ready before the command runs.
        let created_dir = match &opts.report {
            Some(dir) => match report::prepare_dir(dir) {
                Ok(created) => created,
                Err(e) => {
                    release_records(&mut counters);
                    return Err(e);
                }
            },
            None => false,
        };

        let mut samples = Vec::new();
        let mut util = Vec::new();
        // Reading once before the start marks where the GPU-Util sample stream stands, so the
        // first span inside the run has a known start.
        device.read_util(now_ns(), &mut util);
        counters.read_engines(now_ns(), device.engines_now());
        if opts.capture_at.is_none() {
            if let Err(e) = counters.set(true, &mut samples) {
                release_records(&mut counters);
                remove_created_dir(opts, created_dir);
                return Err(e);
            }
        }
        signals::install();
        let t_start = now_ns();
        let child = match Command::new(&opts.command[0])
            .args(&opts.command[1..])
            .spawn()
        {
            Ok(child) => child,
            Err(e) => {
                counters.abort();
                release_records(&mut counters);
                remove_created_dir(opts, created_dir);
                return Err(e).with_context(|| format!("could not run '{}'", opts.command[0]));
            }
        };
        let ours = [std::process::id(), child.id()];
        Ok(Live {
            opts,
            device,
            counters,
            samples,
            util,
            created_dir,
            t_start,
            child,
            chip_stop: None,
            cut: Vec::new(),
            handled: 0,
            stop_at: None,
            termed: false,
            killed: false,
            drains: DrainGate::new(Instant::now()),
            ours,
            others: Others::default(),
            others_read: None,
            started: Instant::now(),
            capture_from: None,
            capture_pause: Duration::ZERO,
            just_started: false,
        })
    }

    /// Waits for the command, reading the GPU as it goes, until it ends.
    pub(super) fn wait(&mut self) -> Ended {
        loop {
            if let Some(ended) = self.check_ended() {
                return ended;
            }
            self.just_started = false;
            if let Some(ended) = self.pass_signals() {
                return ended;
            }
            self.escalate_stop();
            self.device.read_util(now_ns(), &mut self.util);
            if self.chip_stop.is_none() {
                self.drive_counters();
                if self.just_started {
                    continue;
                }
            }
            self.read_others();
            std::thread::sleep(Duration::from_millis(POLL_MS));
        }
    }

    /// `Some` when the command has ended, with how it ended.
    fn check_ended(&mut self) -> Option<Ended> {
        match self.child.try_wait() {
            Ok(Some(status)) => {
                if std::mem::take(&mut self.just_started) && self.chip_stop.is_none() {
                    let seen = span_ns(self.t_start, now_ns());
                    self.chip_stop = Some(ChipStop::Failed(capture::ended_while_starting(
                        seen,
                        self.capture_pause,
                    )));
                    self.counters.abort();
                }
                Some(Some(status))
            }
            Ok(None) => None,
            Err(_) => Some(self.child.wait().ok()),
        }
    }

    /// Passes a signal on to the command. `Some` when the wait is over.
    fn pass_signals(&mut self) -> Option<Ended> {
        let (sig, count) = signals::received();
        if count > self.handled {
            if count >= 2 {
                return Some(None);
            }
            // The command can end between the check above and this signal's being seen. Look
            // again before saying anything or signalling a pid that may be gone.
            match self.child.try_wait() {
                Ok(Some(status)) => return Some(Some(status)),
                Ok(None) => {}
                Err(_) => return Some(self.child.wait().ok()),
            }
            signals::forward(self.child.id(), sig);
            self.handled = count;
            self.cut_by_signal(true);
            if self.stop_at.is_none() {
                eprintln!(
                    "diescope: stopping; waiting up to {} s for the command to end, then it gets SIGTERM (a second signal stops waiting)",
                    STOP_GRACE.as_secs()
                );
            }
            self.stop_at.get_or_insert_with(Instant::now);
        }
        None
    }

    /// A command that ignores the signal would keep run waiting for good. Past the
    /// grace it gets SIGTERM, so it can clean up, and past another grace SIGKILL; the
    /// loop sees it end on the next pass. Only the command itself.
    fn escalate_stop(&mut self) {
        if let Some(t) = self.stop_at {
            if !self.killed && t.elapsed() >= STOP_GRACE * 2 {
                self.killed = signals::send(self.child.id(), signals::SIGKILL);
                if self.killed {
                    eprintln!(
                        "diescope: the command ignored SIGTERM for {} s, so it was killed",
                        STOP_GRACE.as_secs()
                    );
                }
            } else if !self.termed && t.elapsed() >= STOP_GRACE {
                self.termed = signals::send(self.child.id(), signals::SIGTERM);
                if self.termed {
                    eprintln!(
                        "diescope: the command didn't end within {} s of the signal, so it was sent SIGTERM",
                        STOP_GRACE.as_secs()
                    );
                }
            }
        }
    }

    /// One pass of the counters: the engines read, a drain taken when it's due.
    fn drive_counters(&mut self) {
        // Only while samples can still come to take them.
        self.counters
            .read_engines(now_ns(), self.device.engines_now());
        let due = capture::capture_due(
            self.opts.capture_at,
            self.capture_from.is_some(),
            self.started.elapsed(),
        );
        if due {
            let asked = Instant::now();
            let started = self.counters.set(true, &mut self.samples);
            self.capture_pause = asked.elapsed();
            self.capture_from = Some(now_ns());
            self.just_started = started.is_ok();
            if let Err(e) = started {
                self.chip_stop = Some(ChipStop::from(e));
                self.counters.abort();
                return;
            }
        }
        if self.drains.due(Instant::now()) {
            if let Err(e) = self.counters.drain(&mut self.samples) {
                self.chip_stop = Some(ChipStop::from(e));
                self.counters.abort();
            }
        }
    }

    /// A signal during an xctrace capture may have cut it short, so it gives no chip
    /// numbers: its samples go, the capture is aborted, and the run keeps its report.
    /// False when the run had no signal or no capture.
    fn cut_by_signal(&mut self, signalled: bool) -> bool {
        let cut = signalled
            && self.counters.experimental()
            && !matches!(self.chip_stop, Some(ChipStop::Died(_)));
        if cut {
            self.cut.append(&mut self.samples);
            self.chip_stop = Some(ChipStop::Died(capture::XCTRACE_CUT_BY_STOP.into()));
            self.counters.abort();
        }
        cut
    }

    /// Who else holds the GPU, about once a second.
    fn read_others(&mut self) {
        if self
            .others_read
            .is_none_or(|t| t.elapsed() >= Duration::from_secs(1))
        {
            self.others_read = Some(Instant::now());
            self.others
                .observe(self.device.compute_holders(), &self.ours);
        }
    }

    /// Turns the counters off the moment the command ends and waits out GPU-Util's last
    /// sample. Returns the end of the run, Unix ns.
    pub(super) fn stop(&mut self) -> u64 {
        self.stop_with(&|| signals::received().1 > 0)
    }

    /// `stop`, with how a signal is told, so a signal during the stop can be told apart
    /// from one before it.
    pub(super) fn stop_with(&mut self, signalled: &dyn Fn() -> bool) -> u64 {
        let t_end = now_ns();
        let ended = Instant::now();
        // Counters fully off the moment the command ends, before anything is rendered or
        // written, so their cost stops with the work they measured.
        self.cut_by_signal(signalled());
        if self.chip_stop.is_none() {
            if self.counters.slow_to_stop() {
                self.device.read_util(now_ns(), &mut self.util);
            }
            self.counters
                .read_engines(now_ns(), self.device.engines_now());
            let result = self.counters.set(false, &mut self.samples);
            if !self.cut_by_signal(signalled()) {
                if let Err(e) = result {
                    self.chip_stop = Some(ChipStop::from(e));
                }
            }
        }
        self.wait_for_util(t_end, ended);
        t_end
    }

    /// The newest GPU-Util sample can trail the end of the run by up to its period, which
    /// would leave the last stretch without GPU-Util. Wait for a sample at or after the
    /// end, up to a second, the longest averaging period documented for GPU-Util. The
    /// counters are already off.
    fn wait_for_util(&mut self, t_end: u64, ended: Instant) {
        loop {
            let now = now_ns();
            let (source, len) = (self.device.util_source(), self.util.len());
            self.device.read_util(now, &mut self.util);
            if self.device.util_source() != source {
                // Switched to polling after the run. The first poll would book post-run time
                // into the run's last second, so it's dropped; the run keeps its samples.
                self.util.truncate(len);
                break;
            }
            // A run that was already polling keeps its first poll after the end whole. NVML
            // averages a polled reading over its own period, ending at the read, so that poll
            // mostly measures the run's last stretch; it's booked from the last poll, at most a
            // loop pass before the end, and clipped to the run like any sample.
            if self.device.util_reaches(t_end) || ended.elapsed() > Duration::from_secs(1) {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}
