//! What `run` prints when the command ends.

use crate::collect::catalog::UnitClass;
use crate::collect::{Layout, MemoryTraffic, UtilSource, UtilSpan};
use crate::metrics::{self, Summary, UtilWindow};
use std::fmt::Write as _;

/// Decimal places for every percent and point value people read. Files keep full precision.
pub(crate) const DECIMALS: usize = 1;

/// Width of a displayed value: room for "100.0" or "-91.0".
const VALUE_WIDTH: usize = 4 + DECIMALS;

/// What GPU-Util is called, with the tool whose number it is.
pub(crate) const GPU_UTIL: &str = "GPU-Util (nvidia-smi)";

/// What GPU-Util is called where amd-smi's number is meant.
pub(crate) const GPU_UTIL_AMD: &str = "GPU-Util (amd-smi)";

/// What GPU-Util is called where IOReport's number is meant.
pub(crate) const GPU_UTIL_IOREPORT: &str = "GPU-Util (IOReport)";

/// The GPU-Util label for a source label (`DeviceSource::util_label`): amd-smi's for
/// the AMD source, IOReport's for a Mac, nvidia-smi's for every other.
pub(crate) fn gpu_util_label(source: &str) -> &'static str {
    if source.starts_with("amdsmi") {
        GPU_UTIL_AMD
    } else if source.starts_with("ioreport") {
        GPU_UTIL_IOREPORT
    } else {
        GPU_UTIL
    }
}

/// What DIE-Util is called.
pub(crate) const DIE_UTIL: &str = "DIE-Util (diescope)";

/// `v` at `DECIMALS` places. A value above 0 that would round to 0 shows as "<0.1", so a
/// measured trace never reads as nothing. Exactly 0 shows as 0.
pub(crate) fn display(v: f64) -> String {
    let step = 10f64.powi(-(DECIMALS as i32));
    if v > 0.0 && v < step / 2.0 {
        return format!("<{step:.DECIMALS$}");
    }
    let scale = 10f64.powi(DECIMALS as i32);
    // Adding 0.0 turns a rounded -0 into 0, so a value within noise of 0 never shows "-0".
    format!("{:.DECIMALS$}", (v * scale).round() / scale + 0.0)
}

/// The note on memory traffic: the figure with its resolution and share of the published
/// peak, or why there is none. It is a diagnostic and says so.
pub(crate) fn traffic_note(t: &Result<MemoryTraffic, String>) -> String {
    let t = match t {
        Ok(t) => t,
        Err(why) => return why.clone(),
    };
    let under = t.gbs <= t.resolution_gbs;
    let bound = 2.0 * t.resolution_gbs;
    let mut line = if under {
        format!("memory traffic, whole run (IOReport DCS): under {bound:.0} GB/s")
    } else {
        format!(
            "memory traffic, whole run (IOReport DCS): {:.0} GB/s (±{:.0} GB/s)",
            t.gbs, t.resolution_gbs
        )
    };
    let shown = if under { bound } else { t.gbs };
    if let (Some(peak), Some(share)) = (t.peak_gbs, t.share_of(shown)) {
        let over = if under { "under " } else { "" };
        let _ = write!(line, ", {over}{share:.0}% of the published {peak:.0} GB/s");
    }
    line.push_str("; a diagnostic, not part of DIE-Util");
    line
}

/// Everything one run prints.
pub(super) struct Measured<'a> {
    pub(super) command: &'a [String],
    pub(super) gpu: &'a str,
    pub(super) chip: &'a str,
    pub(super) layout: &'a Layout,
    pub(super) elapsed_ns: u64,
    /// GPU-Util over the time the chip samples cover.
    pub(super) gpu_util: UtilWindow,
    /// What GPU-Util is called here (`gpu_util_label`).
    pub(super) gpu_util_label: &'static str,
    /// Whether the chip source reads counters at all; if not, there are no samples to
    /// expect and the report lists its units as not measured.
    pub(super) chip_reads: bool,
    /// How GPU-Util was polled and why, if it was (`util_note`).
    pub(super) util_note: Option<String>,
    pub(super) summary: Option<&'a Summary>,
    /// Things a reader should know about how the run was measured, one per line.
    pub(super) notes: &'a [String],
    /// The CPU time the counter sampler used, s.
    pub(super) sampler_cpu_s: Option<f64>,
    /// The libraries the device was read through, with their versions.
    pub(super) libraries: &'a [(&'static str, String)],
}

/// One row: the label, then the value starting at a fixed column.
fn row(
    out: &mut String,
    indent: usize,
    label: &str,
    value: Option<String>,
    unit: &str,
    note: &str,
) {
    let value = match value {
        Some(v) => format!("{v:>VALUE_WIDTH$}{unit}"),
        None => format!("{:>VALUE_WIDTH$}", "n/a"),
    };
    let note = if note.is_empty() {
        String::new()
    } else {
        format!("    {note}")
    };
    let width = 30 - indent;
    let _ = writeln!(out, "{:indent$}{label:<width$}{value}{note}", "");
}

/// Why there's no gap, when there isn't one.
fn gap_note(util: UtilWindow) -> String {
    match util.mean {
        None => "no GPU-Util readings in the sampled time".into(),
        // Floored, so coverage just under the threshold never reads as 90.0%.
        Some(_) => format!(
            "GPU-Util covers {} of the sampled time; {:.0}% needed",
            metrics::floored_pct(util.coverage),
            metrics::MIN_GPU_UTIL_COVERAGE * 100.0
        ),
    }
}

/// The numbers at the head of a run's results, from the run or from its report.json.
pub(crate) struct Headline<'a> {
    pub(crate) gpu_util: UtilWindow,
    /// What GPU-Util is called (`gpu_util_label`).
    pub(crate) gpu_util_label: &'static str,
    /// How GPU-Util was polled and why, if it was (`util_note`).
    pub(crate) util_note: Option<&'a str>,
    /// `None` when the run had no chip samples.
    pub(crate) die: Option<Die<'a>>,
}

/// DIE-Util and what lies under it.
pub(crate) struct Die<'a> {
    pub(crate) util: f64,
    pub(crate) limiting: &'a str,
    /// "compute" or "memory", when the limiting unit is meaningfully busy.
    pub(crate) limiting_class: Option<&'a str>,
    pub(crate) compute: Option<f64>,
    pub(crate) memory: Option<f64>,
    /// The busiest engine's throughput and name.
    pub(crate) engine: Option<(f64, &'a str)>,
}

impl<'a> Headline<'a> {
    fn of_run(m: &'a Measured) -> Self {
        let die = m.summary.map(|s| Die {
            util: s.die_util,
            limiting: s.limiting_name(m.layout),
            limiting_class: s.limiting_class(m.layout).map(UnitClass::name),
            compute: s.compute_util,
            memory: s.memory_util,
            engine: (s.engine_util()).map(|e| (e, s.engine_name(m.layout).unwrap_or_default())),
        });
        Headline {
            gpu_util: m.gpu_util,
            gpu_util_label: m.gpu_util_label,
            util_note: m.util_note.as_deref(),
            die,
        }
    }
}

/// One headline row: its indent, label, value, the value's unit, and a note.
pub(crate) type Row = (usize, &'static str, Option<f64>, &'static str, String);

/// The headline's rows, as `run` prints them and `view` shows them.
pub(crate) fn headline_rows(h: &Headline) -> Vec<Row> {
    let Some(d) = &h.die else {
        return vec![
            (2, h.gpu_util_label, h.gpu_util.mean, "%", String::new()),
            (2, DIE_UTIL, None, "%", "no chip samples in the run".into()),
        ];
    };
    let mut util_notes = Vec::new();
    if h.gpu_util.mean.is_none() {
        util_notes.push("no GPU-Util readings in the sampled time".to_string());
    }
    util_notes.extend(h.util_note.map(String::from));
    let mut limiting = format!("limiting unit: {}", d.limiting);
    if let Some(class) = d.limiting_class {
        let _ = write!(limiting, " ({class}-limited)");
    }
    let mut rows = vec![
        (
            2,
            h.gpu_util_label,
            h.gpu_util.mean,
            "%",
            util_notes.join("; "),
        ),
        (2, DIE_UTIL, Some(d.util), "%", limiting),
        // DIE-Util is the larger of the two in each sample, so it can read above both.
        (4, "Compute", d.compute, "%", String::new()),
        (4, "Memory", d.memory, "%", String::new()),
    ];
    // Beside the headline, never in it: a fixed-function engine isn't compute or memory.
    if let Some((engine, name)) = d.engine {
        rows.push((2, "Engines", Some(engine), "%", name.to_string()));
    }
    let gap = metrics::gap(d.util, h.gpu_util);
    let note = if gap.is_none() {
        gap_note(h.gpu_util)
    } else {
        String::new()
    };
    rows.push((2, "Utilization gap", gap, " percentage points", note));
    rows
}

/// Each unit's throughput, then the diagnostics.
fn unit_rows(out: &mut String, m: &Measured, s: &Summary) {
    let _ = writeln!(out, "  Unit throughput, % of peak (time-weighted)");
    // One column for units and diagnostics, as wide as the longest name.
    let w = (m.layout.units())
        .chain(m.layout.diagnostics.iter().copied())
        .map(str::len)
        .max()
        .unwrap_or(0)
        .max(12)
        + 1;
    for ((name, v), a) in m.layout.units().zip(&s.units).zip(&s.available) {
        let _ = match v {
            // Floored, so a unit missing even briefly never reads as available 100%.
            Some(v) if *a < 1.0 => writeln!(
                out,
                "    {name:<w$}{:>VALUE_WIDTH$}%    available {} of the sampled time",
                display(*v),
                metrics::floored_pct(*a)
            ),
            Some(v) => writeln!(out, "    {name:<w$}{:>VALUE_WIDTH$}%", display(*v)),
            None => writeln!(out, "    {name:<w$}{:>VALUE_WIDTH$}", "n/a"),
        };
    }
    let _ = writeln!(out, "  Diagnostics");
    for (name, v) in m.layout.diagnostics.iter().zip(&s.diagnostics) {
        let _ = match v {
            Some(v) => writeln!(out, "    {name:<w$}{:>VALUE_WIDTH$}%", display(*v)),
            None => writeln!(out, "    {name:<w$}{:>VALUE_WIDTH$}", "n/a"),
        };
    }
}

/// How much of the run the readings cover, so a reader can check the gap compares the same
/// time. Floored, so full coverage never rounds up.
fn coverage_line(out: &mut String, m: &Measured, chip: f64) {
    let _ = writeln!(
        out,
        "  Coverage: chip counters {} of the run, GPU-Util {} of that",
        metrics::floored_pct(chip),
        metrics::floored_pct(m.gpu_util.coverage)
    );
    if let Some(cpu) = m.sampler_cpu_s {
        let _ = writeln!(out, "  Sampler CPU: {cpu:.2} s");
    }
}

/// How the run was measured, where a reader might otherwise be misled: counter samples
/// dropped, a dead sampler, other load on the GPU. What each unit measures is in the
/// report's `units`, not repeated on every run.
fn notes(out: &mut String, m: &Measured) {
    for text in m.notes.iter().map(String::as_str) {
        let _ = writeln!(out);
        let _ = writeln!(out, "  {}", note(text));
    }
}

/// A note as `run` prints it and `view` shows it.
pub(crate) fn note(text: &str) -> String {
    format!("Note: {}.", text.trim_end_matches('.'))
}

/// What a run's first line says after its command: how long it ran, on what, and whether
/// its result is partial, given the share of the run its chip samples cover.
pub(crate) fn ran(elapsed_s: f64, gpu: &str, chip: &str, chip_coverage: Option<f64>) -> String {
    // A partial result says so in its first line, before any number.
    let partial = (chip_coverage.filter(|c| *c < metrics::MIN_CHIP_COVERAGE)).map(|c| {
        format!(
            ", partial (counters covered {} of the run)",
            metrics::floored_pct(c)
        )
    });
    format!(
        "ran {elapsed_s:.1} s on {gpu} ({chip}){}",
        partial.unwrap_or_default()
    )
}

/// The text a run prints on stderr.
pub(super) fn report(m: &Measured) -> String {
    let mut out = String::new();
    let chip = m
        .summary
        .map(|s| metrics::chip_coverage(s.covered_ns, m.elapsed_ns));
    let secs = m.elapsed_ns as f64 / 1e9;
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "diescope: '{}' {}",
        m.command.join(" "),
        ran(secs, m.gpu, m.chip, chip)
    );
    let _ = writeln!(out);
    if !m.libraries.is_empty() {
        let named: Vec<String> = (m.libraries.iter())
            .map(|(name, version)| format!("{name} {version}"))
            .collect();
        let _ = writeln!(out, "  Read through: {}", named.join(", "));
        let _ = writeln!(out);
    }
    for (indent, label, value, unit, note) in headline_rows(&Headline::of_run(m)) {
        row(&mut out, indent, label, value.map(display), unit, &note);
    }
    let Some(s) = m.summary else {
        notes(&mut out, m);
        return out;
    };
    let _ = writeln!(out);
    unit_rows(&mut out, m, s);
    let _ = writeln!(out);
    coverage_line(&mut out, m, chip.unwrap_or_default());
    notes(&mut out, m);
    out
}

/// Whether GPU-Util switched to polling because its samples stopped coming.
fn is_stall(reason: &str) -> bool {
    use crate::collect::nvidia::{STALL_REASON, STALL_REASON_ERRORS};
    [STALL_REASON, STALL_REASON_ERRORS].contains(&reason)
}

/// The GPU-Util note when polled readings fall in the run [start, end]: "polled;
/// <reason>", or, when the run began on samples, "<samples label>, then polled from N s:
/// <reason>", N being where polled readings start. When the run was on samples, they
/// stalled, and the switch came only after the end, leaving GPU-Util's `coverage` under
/// the gate: "samples stalled before the end: <reason>". `None` otherwise.
pub(super) fn util_note(
    fallback: Option<&'static str>,
    util: &[UtilSpan],
    start: u64,
    end: u64,
    samples_label: &str,
    coverage: f64,
) -> Option<String> {
    let reason = fallback?;
    let in_run = || util.iter().filter(|u| u.end_ns > start && u.start_ns < end);
    let Some(polled_from) = in_run()
        .filter(|u| u.source == UtilSource::Polls)
        .map(|u| u.start_ns.saturating_sub(start))
        .min()
    else {
        let on_samples = in_run().any(|u| u.source == UtilSource::Samples);
        return (is_stall(reason) && on_samples && coverage < metrics::MIN_GPU_UTIL_COVERAGE)
            .then(|| format!("samples stalled before the end: {reason}"));
    };
    Some(if in_run().any(|u| u.source == UtilSource::Samples) {
        format!(
            "{samples_label}, then polled from {:.1$} s: {reason}",
            polled_from as f64 / 1e9,
            DECIMALS
        )
    } else {
        format!("polled; {reason}")
    })
}

#[cfg(test)]
mod tests;
