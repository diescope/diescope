//! What happens once the command has ended: the checks, the summary, the report.

use super::live::{release_records, remove_created_dir, Ended, Live};
use super::*;
use crate::calibrate::lookup::Found;
use crate::collect::CounterRow;
use crate::collect::UtilSource;
use crate::metrics::{self, Summary, UtilWindow};
use std::ops::ControlFlow;

/// What the run measured, with the notes that go with it.
struct Measure {
    summary: Option<Summary>,
    gpu_util: UtilWindow,
    util_note: Option<String>,
    notes: Vec<String>,
    calibration: Found,
    sampler_cpu_s: Option<f64>,
}

impl Live<'_> {
    /// Everything after the command ends: the checks that can still fail the run, the
    /// summary on stderr, and the report folder. Returns diescope's exit code.
    pub(super) fn conclude(mut self, status: Ended, t_end: u64) -> Result<ExitCode> {
        let (sig, count) = signals::received();
        // Diescope's own exit code when a signal stopped the run: 128 plus that signal.
        let signalled = (count > 0).then_some((128 + sig).clamp(0, 255) as u8);
        let Some(status) = status else {
            return Ok(self.abandoned(count, signalled));
        };
        let exit = exit_of(status);
        if let (Some(at), None) = (self.opts.capture_at, self.capture_from) {
            let why = capture::no_capture_reason(at, span_ns(self.t_start, t_end));
            return Ok(self.failed(exit, format!("{why}, so there's no DIE-Util")));
        }
        let died = match self.check_chip(exit, t_end) {
            ControlFlow::Break(code) => return Ok(code),
            ControlFlow::Continue(died) => died,
        };
        if let Some(why) = self.device.util_error() {
            return Ok(self.failed(exit, why));
        }
        let (rows, discarded) = self.keep_eligible(t_end);
        if self.counters.capture_facts().is_some()
            && self.samples.is_empty()
            && self.cut.is_empty()
            && count == 0
        {
            return Ok(self.failed(
                exit,
                format!(
                    "chip counters stopped during the run, so DIE-Util can't be measured and no report was written: {}",
                    collect::NO_SAMPLES_IN_RUN
                ),
            ));
        }
        let m = self.measure(t_end, died, &rows, &discarded);
        let (name, chip) = (
            self.device.identity().name.clone(),
            self.counters.chip().to_owned(),
        );
        let measured = render::Measured {
            command: &self.opts.command,
            gpu: &name,
            chip: &chip,
            layout: self.counters.layout(),
            elapsed_ns: span_ns(self.t_start, t_end),
            gpu_util: m.gpu_util,
            gpu_util_label: render::gpu_util_label(
                self.device.util_label(self.device.util_source()),
            ),
            chip_reads: self.counters.reads(),
            util_note: m.util_note.clone(),
            summary: m.summary.as_ref(),
            notes: &m.notes,
            sampler_cpu_s: m.sampler_cpu_s,
        };
        eprint!("{}", render::report(&measured));
        if let Some(dir) = &self.opts.report {
            let input = report::Input {
                measured: &measured,
                exit,
                stopped: (count > 0).then_some(sig),
                identity: self.device.identity(),
                chip_source: self.counters.label(),
                interval_ms: self.opts.interval_ms,
                interval_ms_measured: self
                    .counters
                    .interval_varies()
                    .then(|| metrics::median_sample_ms(self.counters.layout(), &self.samples))
                    .flatten(),
                gpu_util_source: self.device.util_label(self.device.util_source()),
                t_start: self.t_start,
                t_end,
                samples: &self.samples,
                util: &self.util,
                util_label: &|s| self.device.util_label(s),
                calibration: &m.calibration,
            };
            let written = report::write(dir, &input).and_then(|()| {
                if self.opts.calibration_files {
                    report::write_calibration_files(
                        dir,
                        &input,
                        &rows,
                        &discarded,
                        self.device.spans(),
                    )
                } else {
                    Ok(())
                }
            });
            if let Err(e) = written {
                return Ok(self.failed(exit, format!("{e:#}")));
            }
            eprintln!("  Report: {}", dir.display());
            eprintln!(
                "  View: diescope view {}",
                shell_word(&dir.to_string_lossy())
            );
        }
        if let Err(e) = self.counters.keep_records(self.opts.report.is_some()) {
            collect::say(format!("diescope: {e:#}"));
            eprintln!("diescope: the command {}", exit.describe());
            return Ok(ExitCode::from(MEASUREMENT_FAILED));
        }
        if count > 0 {
            eprintln!(
                "diescope: stopped by signal {sig}; the command {}",
                exit.describe()
            );
        }
        Ok(ExitCode::from(signalled.unwrap_or(exit.code())))
    }

    /// The run's exit when the command's end couldn't be observed.
    fn abandoned(&mut self, count: u32, signalled: Option<u8>) -> ExitCode {
        self.counters.abort();
        release_records(&mut self.counters);
        remove_created_dir(self.opts, self.created_dir);
        if count >= 2 {
            eprintln!(
                "diescope: stopped waiting for the command after a second signal; it may still be running"
            );
            return ExitCode::from(signalled.unwrap_or(MEASUREMENT_FAILED));
        }
        eprintln!("diescope: could not wait for the command, so its exit status is unknown");
        ExitCode::from(MEASUREMENT_FAILED)
    }

    /// Anything that fails after the command ran still reports how the command ended.
    fn failed(&mut self, exit: Exit, why: String) -> ExitCode {
        release_records(&mut self.counters);
        collect::say(format!("diescope: {why}"));
        eprintln!("diescope: the command {}", exit.describe());
        remove_created_dir(self.opts, self.created_dir);
        ExitCode::from(MEASUREMENT_FAILED)
    }

    /// Fails the run when the counters stopped for any reason but the sampler dying.
    /// Otherwise carries on with the note a dead sampler leaves.
    fn check_chip(&mut self, exit: Exit, t_end: u64) -> ControlFlow<ExitCode, Option<String>> {
        // A sampler that died leaves the samples it sent: the report covers them, says why
        // they stop, and gates DIE-Util on coverage as usual.
        match self.chip_stop.take() {
            None => ControlFlow::Continue(None),
            Some(ChipStop::Died(note)) => {
                eprintln!("diescope: {note}");
                ControlFlow::Continue(Some(note))
            }
            Some(ChipStop::Failed(e)) => {
                // GPU-Util for the run still stands on its own; DIE-Util doesn't.
                let gpu_util = metrics::gpu_util_over_window(&self.util, self.t_start, t_end)
                    .mean
                    .map_or("n/a: no GPU-Util readings".into(), |v| {
                        format!("{}%", render::display(v))
                    });
                eprintln!();
                eprintln!(
                    "diescope: '{}' ran {:.1} s on {}",
                    self.opts.command.join(" "),
                    span_ns(self.t_start, t_end) as f64 / 1e9,
                    self.device.identity().name
                );
                eprintln!();
                let label =
                    render::gpu_util_label(self.device.util_label(self.device.util_source()));
                collect::say(format!("  {label} over the run: {gpu_util}"));
                eprintln!();
                ControlFlow::Break(self.failed(
                    exit,
                    format!(
                        "chip counters stopped during the run, so DIE-Util can't be measured and no report was written: {e}"
                    ),
                ))
            }
        }
    }

    /// Keeps the capture's bins that count for the run and returns every bin's record with
    /// the bins left out.
    fn keep_eligible(&mut self, t_end: u64) -> (Vec<CounterRow>, Vec<capture::Discard>) {
        let rows = self.counters.counter_rows();
        if rows.is_empty() && self.cut.is_empty() {
            return (rows, Vec::new());
        }
        let layout = self.counters.layout();
        let window = (self.t_start, t_end);
        let discarded = capture::eligible(layout, &mut self.samples, &self.cut, &rows, window);
        (rows, discarded)
    }

    /// The run's numbers, with the notes that go with them.
    fn measure(
        &mut self,
        t_end: u64,
        died: Option<String>,
        rows: &[CounterRow],
        discarded: &[capture::Discard],
    ) -> Measure {
        let t_start = self.t_start;
        let layout = self.counters.layout();
        let facts = self.counters.capture_facts();
        let summary = metrics::summarize(layout, &self.samples, t_start, t_end);
        let reads = self.counters.reads();
        let gpu_util = gpu_util_window(reads, layout, &self.util, &self.samples, (t_start, t_end));
        let mut notes = self.counters.take_notes();
        if !reads {
            notes.push(render::NO_COUNTERS.into());
        }
        let at = self.opts.capture_at.unwrap_or(0.0);
        match &facts {
            Some(f) => notes.extend(capture::notes(f, &self.samples, discarded, t_start, at)),
            None if !rows.is_empty() => notes.push(capture::left_out_note(discarded, None)),
            None => {}
        }
        notes.extend(
            (self.device.libraries().iter()).map(|(name, version)| format!("{name} {version}")),
        );
        notes.extend(self.device.util_notes());
        notes.extend(died);
        notes.extend(self.others.note());
        let util_note = render::util_note(
            self.device.util_fallback(),
            &self.util,
            t_start,
            t_end,
            self.device.util_label(UtilSource::Samples),
            gpu_util.coverage,
        );
        let calibration =
            crate::calibrate::lookup::found(self.device.identity(), self.counters.layout());
        notes.push(calibration.note.clone());
        // The counters' process ends here, so its CPU time is known.
        let sampler_cpu_s = self.counters.finish().map(|d| d.as_secs_f64());
        Measure {
            summary,
            gpu_util,
            util_note,
            notes,
            calibration,
            sampler_cpu_s,
        }
    }
}

/// GPU-Util over the time the chip samples cover, or, for a source that never reads
/// counters and so has no samples to restrict it to, over the whole run.
fn gpu_util_window(
    reads: bool,
    layout: &collect::Layout,
    util: &[collect::UtilSpan],
    samples: &[collect::Sample],
    (t_start, t_end): (u64, u64),
) -> UtilWindow {
    if reads {
        metrics::gpu_util_over_samples(layout, util, samples, t_start, t_end)
    } else {
        metrics::gpu_util_over_window(util, t_start, t_end)
    }
}

/// `s` as one shell word: as written when the shell would take it so, else in single
/// quotes, so a printed command pastes back as it was meant.
fn shell_word(s: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "-_./=:,+@%".contains(c);
    // A leading `-` reads as an option, so the word starts with `./`; zsh expands a
    // leading `=`.
    let s = if s.starts_with('-') {
        format!("./{s}")
    } else {
        s.to_string()
    };
    if !s.is_empty() && !s.starts_with('=') && s.chars().all(plain) {
        s
    } else {
        format!("'{}'", s.replace('\'', r"'\''"))
    }
}
