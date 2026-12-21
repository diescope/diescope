use super::{cause, Line, Probe};
use crate::collect::apple::{units, xctrace, xctrace_template};
use crate::collect::peaks;
use anyhow::{Context, Result};
use std::path::Path;

pub(super) const HEADING: &str =
    "Apple GPU: GPU-Util through IOReport, chip counters through xctrace";
const CHIPS_URL: &str = "https://raw.githubusercontent.com/diescope/results/main/chips/apple.json";
const SELECT: &str =
    "Install Xcode, then: sudo xcode-select -s /Applications/Xcode.app/Contents/Developer";

struct Facts<'a> {
    gpu: &'a str,
    xcode: Probe<xctrace::Xcode>,
    template: Option<(std::path::PathBuf, bool)>,
    profile: bool,
    peak: Probe<Option<f64>>,
    fetched: Probe<()>,
}

pub(super) fn section(gpu: &str, macos: &str) -> Vec<Line> {
    lines(&probe(gpu, macos))
}

fn lines(f: &Facts) -> Vec<Line> {
    let note = |t: String| Line::ok(format!("note: {t}"));
    let xcode = match &f.xcode {
        Ok(x) => Line::ok(format!("{}, Xcode at {}", x.xctrace, x.developer.display())),
        Err(e) => Line::missing(cause(e), SELECT),
    };
    let template = f.template.as_ref().map(|(path, found)| match found {
        true => Line::ok("Metal System Trace template found"),
        false => Line::missing(
            format!(
                "Xcode has no Metal System Trace template at {}",
                path.display()
            ),
            SELECT,
        ),
    });
    let profile = ["no cached counter profile", "a counter profile is cached"][f.profile as usize];
    let peak = match &f.peak {
        Ok(Some(g)) => format!("published memory bandwidth: {g} GB/s"),
        Ok(None) => "no published memory bandwidth: DIE-Util has no External memory unit".into(),
        Err(e) => format!("run will stop on its saved chip data: {e}"),
    };
    let gpu = Line::ok(format!("{}: GPU-Util through IOReport", f.gpu));
    let fetched = f
        .fetched
        .clone()
        .err()
        .unwrap_or("chips/apple.json fetched".into());
    let notes = [note(profile.into()), note(peak), note(fetched)];
    [gpu, xcode]
        .into_iter()
        .chain(template)
        .chain(notes)
        .collect()
}

fn probe<'a>(gpu: &'a str, macos: &str) -> Facts<'a> {
    let xcode = xcode();
    let template = xcode.as_ref().ok().map(xctrace::stock_template);
    let template = template.map(|p| (p.is_file(), p)).map(|(f, p)| (p, f));
    let dir = xctrace::cache_dir();
    let cores = gpu
        .split_once(" (")
        .and_then(|(_, r)| r.split_once("-core"))
        .and_then(|(n, _)| n.parse().ok());
    let chip = units::chip_of(gpu);
    let key = xcode
        .as_ref()
        .ok()
        .map(|x| xctrace_template::cache_key(chip.unwrap_or(""), cores, macos, &x.xctrace));
    let cache = dir
        .as_ref()
        .and_then(|d| std::fs::read_to_string(d.join("xctrace-profiles.json")).ok());
    let profile =
        key.is_some_and(|k| xctrace_template::read_cache(cache.as_deref()).contains_key(&k));
    let fetched = match &dir {
        Some(d) => refresh(d, |to| curl(CHIPS_URL, to)),
        None => Err("couldn't fetch chips/apple.json: HOME is not set".into()),
    };
    let cached = dir.map(|d| d.join("chips/apple.json"));
    #[rustfmt::skip]
    let peak = peaks::pick(None, cached.as_deref()).map(|t| t.lookup(chip, cores, None).map(|r| r.gbs)).map_err(|e| format!("{e:#}"));
    Facts {
        gpu,
        xcode,
        template,
        profile,
        peak,
        fetched,
    }
}

fn xcode() -> Probe<xctrace::Xcode> {
    #[cfg(target_os = "macos")]
    return xctrace::xcode().map_err(|e| format!("{e:#}"));
    #[cfg(not(target_os = "macos"))]
    Err("xctrace isn't available".into())
}

#[rustfmt::skip]
fn curl(url: &str, to: &Path) -> Result<()> {
    let run = std::process::Command::new("/usr/bin/curl").args(["--max-time", "20", "-fsSL", "-o"]).arg(to).arg(url).status();
    anyhow::ensure!(run.context("couldn't run /usr/bin/curl")?.success(), "curl failed");
    Ok(())
}

fn refresh(dir: &Path, download: impl FnOnce(&Path) -> Result<()>) -> Probe<()> {
    let note = |e: anyhow::Error| {
        format!(
            "couldn't fetch chips/apple.json ({}): run keeps the chip data it has",
            cause(&format!("{e:#}"))
        )
    };
    fetch(dir, download).map_err(note)
}

/// Downloads into a file made for this call, checks it with the reader `run` uses, and
/// publishes it as `<dir>/chips/apple.json`. A bad download leaves the old file; a symlink
/// at the folder, `chips` or the file is refused.
#[rustfmt::skip]
fn fetch(dir: &Path, download: impl FnOnce(&Path) -> Result<()>) -> Result<()> {
    let (chips, file) = (dir.join("chips"), dir.join("chips/apple.json"));
    for p in [dir, &chips, &file] {
        anyhow::ensure!(!p.symlink_metadata().is_ok_and(|m| m.is_symlink()), "{} is a symlink", p.display());
    }
    std::fs::create_dir_all(&chips).with_context(|| format!("couldn't make {}", chips.display()))?;
    let part = chips.join(format!("apple.json.{}.part", std::process::id()));
    std::fs::OpenOptions::new().write(true).create_new(true).open(&part).context("couldn't make the download file")?;
    let text = download(&part).and_then(|()| Ok(std::fs::read_to_string(&part)?));
    let _ = std::fs::remove_file(&part);
    let text = text?;
    peaks::parse(&text)?;
    crate::fsutil::write_atomic(&file, text).context("couldn't save it")?;
    Ok(())
}

#[cfg(test)]
mod tests;
