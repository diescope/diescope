//! `diescope view`: report folders as one HTML page that loads nothing and runs no script.

use crate::fsutil::write_atomic;
use crate::metrics::{self, Timed, UtilWindow};
use crate::run::render::{self, display, Die, Headline};
use anyhow::{bail, Context, Result};
use serde_json::Value;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

pub(crate) const USAGE: &str = "\
Usage: diescope view FOLDER... [--out FILE]

Writes one HTML page of the report folders `diescope run --report` wrote, and of every
report folder inside a FOLDER. Each run is labeled by its path from the FOLDER named and
shows its command, GPU and headline numbers, and a chart of GPU-Util and DIE-Util over the
run. The page is one file that loads nothing and runs no script, so it can be copied
anywhere.
Prints the page's path, and on a desktop opens it with xdg-open.

Options:
  --out FILE   Write the page to FILE, replacing any file there. The default is
               diescope/view/index.html in your cache folder ($XDG_CACHE_HOME, else
               ~/.cache).

Example:
  diescope run --report out -- python train.py
  diescope view out";

#[derive(clap::Args)]
pub(crate) struct Options {
    #[arg(required = true, value_name = "FOLDER")]
    folders: Vec<PathBuf>,
    #[arg(long, value_name = "FILE")]
    out: Option<PathBuf>,
}

/// The end of every error about a folder `run --report` didn't write.
const PASS: &str = "Pass a folder that `diescope run --report` wrote.";

pub(crate) fn command(o: &Options) -> Result<ExitCode> {
    let out = match &o.out {
        Some(out) => out.clone(),
        None => default_page(|k| std::env::var_os(k))?,
    };
    write_page(&o.folders, &out)?;
    println!("{}", out.display());
    if on_a_desktop() {
        open(&out);
    }
    Ok(ExitCode::SUCCESS)
}

/// The page of the runs in `folders`, written to `out`.
fn write_page(folders: &[PathBuf], out: &Path) -> Result<()> {
    let sections = (folders.iter().map(|f| sections_of(f)))
        .collect::<Result<Vec<_>>>()?
        .concat();
    write_atomic(out, page(&sections)).with_context(|| format!("could not write {}", shown(out)))
}

/// Whether the session has a display of its own: one is set, and it isn't SSH, whose
/// forwarded display would open the page on the far machine.
fn on_a_desktop() -> bool {
    let set = |k: &str| std::env::var_os(k).is_some_and(|v| !v.is_empty());
    (set("DISPLAY") || set("WAYLAND_DISPLAY")) && !set("SSH_CONNECTION")
}

/// Hands `page` to xdg-open without waiting, since some openers stay until the browser
/// closes, and without `view`'s output, which such an opener would hold open. Failing to
/// start it is only a warning: the path is printed already.
fn open(page: &Path) {
    // Absolute, so a page named like `-x.html` isn't read as an option.
    let page = std::path::absolute(page).unwrap_or_else(|_| page.to_path_buf());
    let opened = std::process::Command::new("xdg-open")
        .arg(&page)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
    if let Err(e) = opened {
        eprintln!("diescope: could not open the page with xdg-open: {e}");
    }
}

/// `diescope/view/index.html` in the user's cache folder, as `var` reads the environment,
/// with the folders above it made. The cache folder keeps the page out of the folders
/// `view` reads, which may be someone else's.
fn default_page(var: impl Fn(&str) -> Option<std::ffi::OsString>) -> Result<PathBuf> {
    // An empty or relative value would put the page in the current folder, which may be
    // one `view` reads.
    let var = |k: &str| var(k).map(PathBuf::from).filter(|p| p.is_absolute());
    let cache = (var("XDG_CACHE_HOME"))
        .or_else(|| var("HOME").map(|h| h.join(".cache")))
        .context("no cache folder for the page: set HOME, or pass --out")?;
    let dir = cache.join("diescope/view");
    std::fs::create_dir_all(&dir).with_context(|| format!("could not make {}", dir.display()))?;
    Ok(dir.join("index.html"))
}

/// The policy the page sets before anything else: it may load nothing and run no
/// script, and its styles are its own.
const POLICY: &str =
    "default-src 'none'; style-src 'unsafe-inline'; form-action 'none'; base-uri 'none'";

const STYLE: &str = "body{font:15px/1.4 system-ui,sans-serif;margin:2em auto;max-width:48em;\
padding:0 1em}table{border-collapse:collapse}td,th{padding:.2em 1em .2em 0;text-align:left}\
.sub th{padding-left:1.5em}.status{font-weight:600;color:#b45309}svg{max-width:100%;height:auto}";

fn page(sections: &[String]) -> String {
    format!(
        "<!doctype html>\n<html lang=\"en\">\n<head>\n\
         <meta http-equiv=\"Content-Security-Policy\" content=\"{POLICY}\">\n\
         <meta charset=\"utf-8\">\n<title>Diescope runs</title>\n\
         <style>{STYLE}</style>\n</head>\n<body>\n{}</body>\n</html>\n",
        sections.concat()
    )
}

/// `s` as HTML text or a quoted attribute's value, with no bidirectional control left
/// to turn what follows around on screen.
fn html(s: &str) -> String {
    (s.chars().filter(|c| !is_bidi_control(*c)))
        .map(|c| match c {
            '&' => "&amp;".to_string(),
            '<' => "&lt;".to_string(),
            '>' => "&gt;".to_string(),
            '"' => "&quot;".to_string(),
            '\'' => "&#39;".to_string(),
            c => c.to_string(),
        })
        .collect()
}

fn is_bidi_control(c: char) -> bool {
    matches!(c, '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

/// `path` as printable ASCII, so a folder's name can't send the terminal escapes.
fn shown(path: &Path) -> String {
    (path.to_string_lossy().chars())
        .map(|c| {
            if c == ' ' || c.is_ascii_graphic() {
                c
            } else {
                '?'
            }
        })
        .collect()
}

/// The text of `path`. A link, a FIFO or a device could hang `view` or feed it without
/// end, so only a regular file is read.
fn read(path: &Path) -> Result<String> {
    use std::io::Read as _;
    use std::os::unix::fs::OpenOptionsExt;
    let could_not = || format!("could not read {}", shown(path));
    // Checked once open, so nothing can swap the file in between; a FIFO opened without
    // O_NONBLOCK would wait for a writer before it could be checked.
    let opened = (std::fs::OpenOptions::new().read(true))
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path);
    let mut file = match opened {
        Ok(f) if f.metadata().with_context(could_not)?.is_file() => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            bail!("{} is missing. {PASS}", shown(path))
        }
        // O_NOFOLLOW refuses a link with ELOOP.
        Err(e) if e.raw_os_error() != Some(libc::ELOOP) => return Err(e).with_context(could_not),
        _ => bail!("{} isn't a regular file. {PASS}", shown(path)),
    };
    let mut text = String::new();
    file.read_to_string(&mut text).with_context(could_not)?;
    Ok(text)
}

/// The sections for the input `path`: the report folder it names, whose faults are errors,
/// or each report folder found under it, skipping with a warning any that can't be read.
fn sections_of(path: &Path) -> Result<Vec<String>> {
    let meta = match std::fs::metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            bail!("{} doesn't exist. {PASS}", shown(path))
        }
        meta => meta.with_context(|| format!("could not read {}", shown(path)))?,
    };
    if !meta.is_dir() {
        bail!("{} isn't a Diescope report. {PASS}", shown(path));
    }
    let top = PathBuf::from(label(path));
    if is_report_folder(path) {
        return Ok(vec![section(path, &top)?]);
    }
    walk(path, &top)
}

/// The sections for the report folders under `path`, each labeled from `top`, skipping with
/// a warning any that can't be read, so one can't hide the rest.
fn walk(path: &Path, top: &Path) -> Result<Vec<String>> {
    let found = report_folders(path).with_context(|| format!("could not read {}", shown(path)))?;
    let label_of = |dir: &Path| top.join(dir.strip_prefix(path).expect("walked from path"));
    let sections: Vec<String> = (found.iter())
        .filter_map(|found| {
            let (dir, read) = match found {
                Ok(dir) => (dir, section(dir, &label_of(dir))),
                Err((dir, e)) => (
                    dir,
                    Err(anyhow::anyhow!("could not read {}: {e}", shown(dir))),
                ),
            };
            let skip = |e: anyhow::Error| {
                eprintln!("diescope: skipped {}: {e:#}", shown(&label_of(dir)));
            };
            read.map_err(skip).ok()
        })
        .collect();
    match (sections.is_empty(), found.is_empty()) {
        (true, true) => bail!("{} holds no Diescope report. {PASS}", shown(path)),
        (true, false) => bail!(
            "{} holds no Diescope report view can read. {PASS}",
            shown(path)
        ),
        (false, _) => Ok(sections),
    }
}

/// Whether `dir` is a report folder: it has a report.json, or one that can't be looked at,
/// which reading then refuses with its reason.
fn is_report_folder(dir: &Path) -> bool {
    let lookup = dir.join("report.json").symlink_metadata();
    !matches!(lookup, Err(e) if e.kind() == std::io::ErrorKind::NotFound)
}

/// A folder the walk found: a report folder, or one it couldn't read, with why.
type Found = std::result::Result<PathBuf, (PathBuf, std::io::Error)>;

/// The report folders under `dir`, by path, without following a link or looking inside a
/// report folder. A folder below `dir` that can't be read is listed with why, so it can't
/// hide the rest.
fn report_folders(dir: &Path) -> std::io::Result<Vec<Found>> {
    let mut entries = std::fs::read_dir(dir)?.collect::<std::io::Result<Vec<_>>>()?;
    entries.sort_by_key(std::fs::DirEntry::file_name);
    let folders = (entries.iter())
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(std::fs::DirEntry::path);
    let found = folders.flat_map(|sub| {
        if is_report_folder(&sub) {
            vec![Ok(sub)]
        } else {
            report_folders(&sub).unwrap_or_else(|e| vec![Err((sub, e))])
        }
    });
    Ok(found.collect())
}

/// The folder's own name, so no folder above it reaches the page.
fn label(dir: &Path) -> String {
    // `.` and `..` name no folder until they're resolved.
    let own = (dir.file_name().map(PathBuf::from))
        .or_else(|| Some(std::fs::canonicalize(dir).ok()?.file_name()?.into()));
    own.map_or_else(
        || dir.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

/// The section for the report folder `dir`, under `label`: what ran, on what, its numbers
/// and its chart.
fn section(dir: &Path, label: &Path) -> Result<String> {
    let (record, elapsed_ns) = record(dir)?;
    let (bins, width) = folder_bins(dir, elapsed_ns, counterless(&record))?;
    Ok(format!(
        "<section>\n{}{}{}{}</section>\n",
        heading(label, &record, elapsed_ns),
        headline(&record),
        notes(&record),
        chart(&bins, elapsed_ns, width)
    ))
}

/// Whether `record` is a run of a source that reads no counters. A report from before
/// the key read counters.
fn counterless(record: &Value) -> bool {
    record["measurement"]["chip_counters"].as_bool() == Some(false)
}

/// The bins of the report folder `dir`'s run of `elapsed_ns`, and their width in ns.
fn folder_bins(dir: &Path, elapsed_ns: u64, counterless: bool) -> Result<(Vec<Bin>, u64)> {
    let samples = rows(&dir.join("samples.csv"), "die_util_pct", elapsed_ns)?;
    let util = rows(&dir.join("gpu_util.csv"), "gpu_util_pct", elapsed_ns)?;
    let width = bin_ns(elapsed_ns);
    Ok((bins(&samples, &util, elapsed_ns, width, counterless), width))
}

/// `dir`'s report.json, of the schema this reads, and the run's length in ns.
fn record(dir: &Path) -> Result<(Value, u64)> {
    let path = dir.join("report.json");
    let record: Value = serde_json::from_str(&read(&path)?)
        .map_err(|_| anyhow::anyhow!("{} isn't JSON. {PASS}", shown(&path)))?;
    let schema = u64::from(crate::run::SCHEMA);
    match record["schema"].as_u64() {
        Some(n) if n == schema => {}
        Some(n) => bail!(
            "{} is report schema {n}, and this diescope reads schema {schema}. Run `cargo \
             install diescope` to update.",
            shown(dir)
        ),
        None => bail!("{} has no schema. {PASS}", shown(&path)),
    }
    let counters = record["measurement"].get("chip_counters");
    if counters.is_some_and(|c| !c.is_boolean()) {
        bail!(
            "{} has a measurement.chip_counters that isn't true or false. {PASS}",
            shown(&path)
        );
    }
    // `run` counts a run's length in u64 nanoseconds, so a longer one didn't come from it.
    let elapsed_ns = (record["elapsed_s"].as_f64())
        .filter(|s| *s > 0.0 && *s * 1e9 < u64::MAX as f64)
        .map(|s| (s * 1e9).round() as u64)
        .with_context(|| format!("{} gives no run length. {PASS}", shown(&path)))?;
    Ok((record, elapsed_ns))
}

/// The run's label, how its command ended if it didn't exit 0, the command, and `run`'s
/// first line.
fn heading(label: &Path, record: &Value, elapsed_ns: u64) -> String {
    let command: Vec<&str> = (record["command"].as_array().into_iter().flatten())
        .filter_map(Value::as_str)
        .collect();
    let gpu = &record["gpu"];
    let ran = render::ran(
        elapsed_ns as f64 / 1e9,
        gpu["name"].as_str().unwrap_or("unknown GPU"),
        gpu["chip"].as_str().unwrap_or("unknown chip"),
        record["results"]["chip_coverage"].as_f64(),
    );
    let mut o = format!("<h2>{}</h2>\n", html(&label.to_string_lossy()));
    let status = status(record);
    if !status.is_empty() {
        let _ = writeln!(o, "<p class=\"status\">{}</p>", html(&status.join(" · ")));
    }
    let _ = writeln!(o, "<p><code>{}</code></p>", html(&command.join(" ")));
    let _ = writeln!(o, "<p>{}</p>", html(&ran));
    o
}

/// How the command ended, as `record` says, when it didn't exit 0.
fn status(record: &Value) -> Vec<String> {
    let n = |k: &str| record[k].as_i64();
    [
        n("exit_code")
            .filter(|c| *c != 0)
            .map(|c| format!("Exit code {c}")),
        n("killed_by_signal").map(|s| format!("Killed by signal {s}")),
        n("stopped_by_signal").map(|s| format!("Stopped by signal {s}")),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// The rows `run` prints at the head of its results, from `record`'s.
pub(crate) fn headline(record: &Value) -> String {
    let results = &record["results"];
    let pct = |k: &str| results[k].as_f64().filter(|v| v.is_finite());
    let headline = Headline {
        gpu_util: UtilWindow {
            mean: pct("gpu_util_pct"),
            coverage: pct("gpu_util_coverage").unwrap_or(0.0),
        },
        counterless: counterless(record),
        gpu_util_label: if record["measurement"]["gpu_util_source"]
            .as_str()
            .is_some_and(|s| s.starts_with("ioreport"))
        {
            "GPU-Util (IOReport)"
        } else {
            render::GPU_UTIL
        },
        util_note: record["measurement"]["gpu_util_note"].as_str(),
        die: pct("die_util_pct").map(|util| Die {
            util,
            limiting: results["limiting_unit"].as_str().unwrap_or("none"),
            limiting_class: results["limiting_class"].as_str(),
            compute: pct("compute_util_pct"),
            memory: pct("memory_util_pct"),
            engine: pct("engine_util_pct").map(|e| (e, engine_name(results, e))),
        }),
    };
    let mut o = String::from("<table>\n");
    for (indent, label, value, unit, note) in render::headline_rows(&headline) {
        let class = if indent > 2 { " class=\"sub\"" } else { "" };
        let value = value.map_or_else(|| "n/a".to_string(), |v| format!("{}{unit}", display(v)));
        let _ = writeln!(
            o,
            "<tr{class}><th>{}</th><td>{}</td><td>{}</td></tr>",
            html(label),
            html(&value),
            html(&note)
        );
    }
    o.push_str("</table>\n");
    o
}

/// The notes `run` printed about how the run was measured, such as other work on the GPU,
/// as it printed them.
fn notes(record: &Value) -> String {
    (record["notes"].as_array().into_iter().flatten())
        .filter_map(Value::as_str)
        .map(|text| format!("<p>{}</p>\n", html(&render::note(text))))
        .collect()
}

/// The name of the first engine in `results`' units whose throughput is `pct`, as `run`
/// names the busiest engine.
fn engine_name(results: &Value, pct: f64) -> &str {
    (results["units"].as_array().into_iter().flatten())
        .find(|u| u["class"] == "engine" && u["pct"].as_f64() == Some(pct))
        .and_then(|u| u["name"].as_str())
        .unwrap_or_default()
}

/// The rows of the CSV at `path` as (start, end, `column`'s value), in ns from the run's
/// start, clipped to the run's `elapsed_ns`. Every cell but `source`'s must be a finite
/// number or empty; a row with an empty time or value is skipped.
fn rows(path: &Path, column: &str, elapsed_ns: u64) -> Result<Vec<Timed>> {
    let text = read(path)?;
    let mut lines = text.lines();
    let header: Vec<&str> = lines.next().unwrap_or_default().split(',').collect();
    let at = |name: &str| {
        (header.iter().position(|h| *h == name))
            .with_context(|| format!("{} lacks a {name} column. {PASS}", shown(path)))
    };
    let (start, end, value) = (at("t_start_s")?, at("t_end_s")?, at(column)?);
    let source = header.iter().position(|h| *h == "source");
    let ns = |s: f64| (s * 1e9).round().clamp(0.0, elapsed_ns as f64) as u64;
    let row = |line: &str| -> Result<Option<Timed>> {
        let cells: Vec<&str> = line.split(',').collect();
        let finite = |c: &&str| c.is_empty() || c.parse::<f64>().is_ok_and(f64::is_finite);
        let numbers = cells.iter().enumerate().filter(|(i, _)| Some(*i) != source);
        if !numbers.map(|(_, c)| c).all(finite) {
            bail!(
                "{} holds a value that isn't a finite number. {PASS}",
                shown(path)
            );
        }
        let cell = |i: usize| cells.get(i).and_then(|c| c.parse::<f64>().ok());
        Ok(match (cell(start), cell(end), cell(value)) {
            (Some(a), Some(b), Some(v)) => Some((ns(a), ns(b), v)),
            _ => None,
        })
    };
    let rows = lines.map(row).filter_map(Result::transpose);
    Ok(disjoint(rows.collect::<Result<_>>()?))
}

/// `rows` sorted by start, each starting where the one before it ends, and none empty.
/// Rows in an edited file can overlap, and each bin's time and each walk of GPU-Util assume
/// they don't.
fn disjoint(mut rows: Vec<Timed>) -> Vec<Timed> {
    rows.sort_unstable_by_key(|r| r.0);
    // The latest end so far, which the next row may not start before.
    let mut end = 0;
    (rows.into_iter())
        .filter_map(|(a, b, v)| {
            let a = a.max(end);
            end = end.max(b);
            (b > a).then_some((a, b, v))
        })
        .collect()
}

/// Chart bin widths, ms.
const BIN_LADDER_MS: &[u64] = &[
    500, 1_000, 2_000, 5_000, 10_000, 15_000, 30_000, 60_000, 120_000, 300_000, 600_000,
];

/// So a long run still draws quickly.
const MAX_BINS: u64 = 1000;

/// The smallest rung of `BIN_LADDER_MS` that keeps a run of `elapsed_ns` within
/// `MAX_BINS` bins, in ns. Past the ladder's top, the width grows in whole steps of the
/// top rung, so the limit always holds.
fn bin_ns(elapsed_ns: u64) -> u64 {
    let top = BIN_LADDER_MS[BIN_LADDER_MS.len() - 1] * 1_000_000;
    (BIN_LADDER_MS.iter().map(|ms| ms * 1_000_000))
        .find(|ns| elapsed_ns.div_ceil(*ns) <= MAX_BINS)
        .unwrap_or_else(|| top * elapsed_ns.div_ceil(top * MAX_BINS))
}

/// One chart bin, in ns of the run, and GPU-Util and DIE-Util over it.
struct Bin {
    start_ns: u64,
    end_ns: u64,
    gpu: Option<f64>,
    die: Option<f64>,
}

/// The entries of `rows` that overlap [a, b). `rows` is sorted by start, and no two
/// entries overlap (`rows`).
fn overlapping(rows: &[Timed], a: u64, b: u64) -> &[Timed] {
    let lo = rows.partition_point(|r| r.1 <= a);
    let hi = rows.partition_point(|r| r.0 < b);
    &rows[lo..hi.max(lo)]
}

/// The run's bins, `width` ns wide, each worked out as `run` works out the run: DIE-Util
/// time-weighted over the chip samples in the bin, and GPU-Util over the time those samples
/// cover, kept only where it covers `MIN_GPU_UTIL_COVERAGE` of that time, as the gap needs.
/// A run of a source that reads no counters has no samples, so its GPU-Util is over the
/// whole bin.
fn bins(
    samples: &[Timed],
    util: &[Timed],
    elapsed_ns: u64,
    width: u64,
    counterless: bool,
) -> Vec<Bin> {
    (0..elapsed_ns.div_ceil(width))
        .map(|i| {
            let a = i * width;
            let b = a.saturating_add(width).min(elapsed_ns);
            let chip: Vec<Timed> = (overlapping(samples, a, b).iter())
                .map(|&(s, e, v)| (s.max(a), e.min(b), v))
                .collect();
            let chip_ns: u64 = chip.iter().map(|(s, e, _)| e - s).sum();
            let die_sum: f64 = chip.iter().map(|(s, e, v)| v * (e - s) as f64).sum();
            let spans: Vec<(u64, u64)> = if counterless {
                vec![(a, b)]
            } else {
                chip.iter().map(|(s, e, _)| (*s, *e)).collect()
            };
            let w = metrics::gpu_util_over(&spans, overlapping(util, a, b));
            // Finite values can still sum past f64's range.
            Bin {
                start_ns: a,
                end_ns: b,
                gpu: (w.mean)
                    .filter(|v| v.is_finite() && w.coverage >= metrics::MIN_GPU_UTIL_COVERAGE),
                // The mean is clamped, not each sample, as `metrics::summarize` clamps it.
                die: (chip_ns > 0)
                    .then(|| die_sum / chip_ns as f64)
                    .filter(|v| v.is_finite())
                    .map(|v| v.clamp(0.0, 100.0)),
            }
        })
        .collect()
}

/// The bins `view` draws for the report folder `dir`, as CSV: seconds from the run's start,
/// and a value empty where its bin has none.
pub(crate) fn chart_csv(dir: &Path, elapsed_ns: u64, counterless: bool) -> Result<String> {
    let cell = |v: Option<f64>| v.map_or(String::new(), |v| v.to_string());
    let (bins, _) = folder_bins(dir, elapsed_ns, counterless)?;
    let rows: String = bins
        .iter()
        .map(|b| {
            let (start, end) = (b.start_ns as f64 / 1e9, b.end_ns as f64 / 1e9);
            format!("{start},{end},{},{}\n", cell(b.gpu), cell(b.die))
        })
        .collect();

    Ok(format!(
        "t_start_s,t_end_s,gpu_util_pct,die_util_pct\n{rows}"
    ))
}

const GPU_UTIL_COLOR: &str = "#8a8a8a";
const DIE_UTIL_COLOR: &str = "#2da44e";
const WIDTH: f64 = 720.0;
const HEIGHT: f64 = 240.0;
/// Room left of the plot for its percents, and right of it for the lines' names.
const LEFT: f64 = 40.0;
const RIGHT: f64 = 70.0;
const LINES: &str = "GPU-Util (dashed gray) and DIE-Util (solid green)";

/// Round spacings for the time ticks, s: a chart uses the first that gives it at most six.
const TICK_STEPS: &[f64] = &[
    0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0, 1800.0, 3600.0,
];

/// Where `ns` into a run of `elapsed_ns` falls across the plot.
fn x(ns: u64, elapsed_ns: u64) -> f64 {
    LEFT + ns as f64 / elapsed_ns as f64 * (WIDTH - LEFT - RIGHT)
}

/// Where a percent falls up the plot.
fn y(pct: f64) -> f64 {
    HEIGHT - pct.clamp(0.0, 100.0) / 100.0 * HEIGHT
}

/// The chart of `bins`, `width` ns wide, over a run of `elapsed_ns`. GPU-Util is dashed, so
/// the lines differ by more than color.
fn chart(bins: &[Bin], elapsed_ns: u64, width: u64) -> String {
    // "0.5" or "5": f64's own formatting drops a whole width's ".0".
    let caption = format!("{LINES}, averaged over {} s bins", width as f64 / 1e9);
    let dashed = " stroke-dasharray=\"6 4\"";
    let (gpu, gpu_end) = line(
        bins,
        |b| b.gpu,
        elapsed_ns,
        GPU_UTIL_COLOR,
        dashed,
        "GPU-Util",
    );
    let (die, die_end) = line(bins, |b| b.die, elapsed_ns, DIE_UTIL_COLOR, "", "DIE-Util");
    let ends: Vec<End> = gpu_end.into_iter().chain(die_end).collect();
    let names = end_names(&ends);
    format!(
        "<figure>\n<svg viewBox=\"0 -10 {WIDTH} {}\" role=\"img\">\n<title>{caption}</title>\n\
         {}{gpu}{die}{names}</svg>\n<figcaption>{caption}.</figcaption>\n</figure>\n",
        HEIGHT + 40.0,
        axes(elapsed_ns)
    )
}

/// The percent gridlines, and time ticks on round seconds.
fn axes(elapsed_ns: u64) -> String {
    let (right, text_x) = (WIDTH - RIGHT, LEFT - 4.0);
    let grid = [0.0, 50.0, 100.0].map(|pct| {
        let at = y(pct);
        format!(
            "<line x1=\"{LEFT}\" x2=\"{right}\" y1=\"{at}\" y2=\"{at}\" stroke=\"#ddd\"/>\
             <text x=\"{text_x}\" y=\"{at}\" font-size=\"11\" text-anchor=\"end\">{pct:.0}%</text>\n"
        )
    });
    let elapsed_s = elapsed_ns as f64 / 1e9;
    let step = (TICK_STEPS.iter().copied())
        .find(|s| elapsed_s / s <= 6.0)
        .unwrap_or(3600.0);
    let ticks = (0..=(elapsed_s / step) as u64).map(|k| {
        let t = k as f64 * step;
        format!(
            "<text x=\"{:.1}\" y=\"{}\" font-size=\"11\" text-anchor=\"middle\">{t} s</text>\n",
            x((t * 1e9) as u64, elapsed_ns),
            HEIGHT + 20.0
        )
    });
    grid.concat() + &ticks.collect::<String>()
}

/// Where a line ends, its color and its name.
type End<'a> = (f64, f64, &'a str, &'a str);

/// One line through `bins`, and where it ends. Each bin is drawn flat across its width,
/// since it holds one mean, and the line breaks where `value` has none.
fn line<'a>(
    bins: &[Bin],
    value: fn(&Bin) -> Option<f64>,
    elapsed_ns: u64,
    color: &'a str,
    dash: &str,
    name: &'a str,
) -> (String, Option<End<'a>>) {
    let steps: Vec<Option<(u64, u64, f64)>> = (bins.iter())
        .map(|b| value(b).map(|v| (b.start_ns, b.end_ns, v)))
        .collect();
    let stretches: Vec<String> = (steps.split(Option::is_none).filter(|r| !r.is_empty()))
        .map(|stretch| {
            (stretch.iter().flatten().enumerate())
                .map(|(i, &(a, b, v))| {
                    let start = if i == 0 { "M" } else { "L" };
                    let (xa, xb) = (x(a, elapsed_ns), x(b, elapsed_ns));
                    format!("{start}{xa:.1},{0:.1} L{xb:.1},{0:.1}", y(v))
                })
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect();
    let path = if stretches.is_empty() {
        String::new()
    } else {
        format!(
            "<path d=\"{}\" fill=\"none\" stroke=\"{color}\" stroke-width=\"2\"{dash}/>\n",
            stretches.join(" ")
        )
    };
    let end = (steps.iter().rev().flatten().next())
        .map(|&(_, b, v)| (x(b, elapsed_ns), y(v), color, name));
    (path, end)
}

/// Each line's name at its end, pushed apart when the ends are too close to read.
fn end_names(ends: &[End]) -> String {
    let close = matches!(ends, [a, b] if (a.1 - b.1).abs() < 14.0);
    (ends.iter().enumerate())
        .map(|(i, &(ex, ey, color, name))| {
            let other = ends.len() - 1 - i;
            let nudge = match (close, (ey, i) < (ends[other].1, other)) {
                (false, _) => 0.0,
                (true, true) => -7.0,
                (true, false) => 7.0,
            };
            format!(
                "<text x=\"{:.1}\" y=\"{:.1}\" font-size=\"11\" fill=\"{color}\" \
                 dominant-baseline=\"middle\">{name}</text>\n",
                ex + 4.0,
                ey + nudge
            )
        })
        .collect()
}

#[cfg(test)]
mod tests;
