//! The Apple section: the GPU, Xcode's xctrace and its Metal System Trace template, the
//! counter profile cache, and the chip data, which setup fetches into the cache folder.

use super::{Line, Probe, Section};
use crate::collect::apple::{units, xctrace, xctrace_template};
use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};

const HEADING: &str = "Apple GPU: GPU-Util through IOReport, chip counters through xctrace";

const CHIPS_URL: &str = "https://raw.githubusercontent.com/diescope/results/main/chips/apple.json";

/// The chip data setup fetched.
#[derive(Debug, PartialEq)]
struct Fetched {
    version: String,
}

struct Facts {
    /// The GPU's name and the macOS version.
    gpu: Probe<(String, Option<String>)>,
    /// `xcode-select -p`'s answer and `xctrace version`'s line.
    xcode: Probe<(String, String)>,
    /// The stock template's check; `None` until Xcode is found.
    template: Option<Probe<PathBuf>>,
    /// Whether the probe cache file lists this chip.
    profile: bool,
    fetched: Probe<Fetched>,
}

pub(super) fn section() -> Section {
    Section::new(HEADING, lines(&probe()))
}

/// Whether this machine has an Apple GPU, or one that fails to open.
pub(super) fn present() -> bool {
    #[cfg(target_os = "macos")]
    {
        crate::collect::apple::open_gpu()
            .err()
            .is_none_or(|e| !e.is::<crate::collect::apple::NoAppleGpu>())
    }
    #[cfg(not(target_os = "macos"))]
    false
}

/// A GPU name's chip and core count: "Apple M4 Max (40-core GPU)" is ("Apple M4 Max", 40).
fn chip_and_cores(gpu: &str) -> (Option<&str>, Option<u32>) {
    let cores = gpu
        .split_once(" (")
        .and_then(|(_, rest)| rest.split_once("-core"))
        .and_then(|(n, _)| n.parse().ok());
    (units::chip_of(gpu), cores)
}

fn lines(f: &Facts) -> Vec<Line> {
    let mut lines = Vec::new();
    lines.push(match &f.gpu {
        Ok((name, macos)) => Line::ok(format!(
            "{name}{}: GPU-Util through IOReport",
            macos.as_ref().map_or(String::new(), |m| format!(", {m}"))
        )),
        Err(e) => Line::missing(
            super::cause(e),
            "none: Diescope measures Apple silicon only",
        ),
    });
    lines.push(match &f.xcode {
        Ok((developer, xctrace)) => Line::ok(format!("{xctrace}, Xcode at {developer}")),
        Err(e) => Line::missing(
            super::cause(e),
            "Install Xcode from the App Store (the Command Line Tools are not enough), then:\n\
             sudo xcode-select -s /Applications/Xcode.app/Contents/Developer",
        ),
    });
    match &f.template {
        Some(Ok(_)) => lines.push(Line::ok("Metal System Trace template found")),
        Some(Err(path)) => lines.push(Line::missing(
            format!("Xcode has no Metal System Trace template at {path}"),
            "Select the Xcode that has Instruments: sudo xcode-select -s /Applications/Xcode.app/Contents/Developer",
        )),
        None => {}
    }
    lines.push(Line::note(if f.profile {
        "a counter profile is cached for this chip"
    } else {
        "no cached counter profile: the first capture probes each candidate for 1 s and \
         caches the result"
    }));
    if let Ok((name, _)) = &f.gpu {
        let (chip, cores) = chip_and_cores(name);
        lines.push(Line::note(match units::published_peak_gbs(chip, cores) {
            Some(gbs) => format!("published memory bandwidth: {gbs} GB/s ({name})"),
            None => format!(
                "no published memory bandwidth for {name}: DIE-Util will have no External \
                 memory unit"
            ),
        }));
    }
    lines.push(match &f.fetched {
        Ok(c) => Line::ok(format!("chips/apple.json fetched: version {}", c.version)),
        Err(e) => Line::note(format!(
            "couldn't fetch chips/apple.json ({}); run uses the embedded table",
            super::cause(e)
        )),
    });
    lines
}

fn probe() -> Facts {
    let xcode = xcode();
    let template = xcode.as_ref().ok().map(|(developer, xctrace)| {
        let path = xctrace::stock_template(&xctrace::Xcode {
            developer: PathBuf::from(developer),
            xctrace: xctrace.clone(),
        });
        if path.is_file() {
            Ok(path)
        } else {
            Err(path.display().to_string())
        }
    });
    let gpu = gpu();
    let dir = xctrace::cache_dir();
    let profile = match (&dir, &gpu, &xcode) {
        (Some(d), Ok((name, macos)), Ok((_, xctrace))) => {
            let (chip, cores) = chip_and_cores(name);
            let macos = macos
                .as_deref()
                .and_then(|m| m.strip_prefix("macOS "))
                .unwrap_or("");
            let key = xctrace_template::cache_key(chip.unwrap_or(""), cores, macos, xctrace);
            profile_cached(
                std::fs::read_to_string(d.join("xctrace-profiles.json"))
                    .ok()
                    .as_deref(),
                &key,
            )
        }
        _ => false,
    };
    let fetched = match &dir {
        Some(d) => fetch(d, |to| curl(CHIPS_URL, to)).map_err(|e| format!("{e:#}")),
        None => Err("no cache folder: HOME is not set".into()),
    };
    Facts {
        gpu,
        xcode,
        template,
        profile,
        fetched,
    }
}

#[cfg(target_os = "macos")]
fn gpu() -> Probe<(String, Option<String>)> {
    use crate::collect::apple::open_gpu;
    let g = open_gpu().map_err(|e| format!("{e:#}"))?;
    let id = g.device.identity();
    Ok((id.name.clone(), id.driver.clone()))
}

#[cfg(not(target_os = "macos"))]
fn gpu() -> Probe<(String, Option<String>)> {
    Err(crate::collect::apple::NoAppleGpu.to_string())
}

#[cfg(target_os = "macos")]
fn xcode() -> Probe<(String, String)> {
    crate::collect::apple::xctrace::xcode()
        .map(|x| (x.developer.display().to_string(), x.xctrace))
        .map_err(|e| format!("{e:#}"))
}

#[cfg(not(target_os = "macos"))]
fn xcode() -> Probe<(String, String)> {
    Err("xctrace isn't available".into())
}

fn curl(url: &str, to: &Path) -> Result<()> {
    let status = std::process::Command::new("/usr/bin/curl")
        .args(["--max-time", "20", "-fsSL", "-o"])
        .arg(to)
        .arg(url)
        .status()
        .context("couldn't run /usr/bin/curl")?;
    if !status.success() {
        bail!("curl exited with {status}");
    }
    Ok(())
}

/// Checks the chip data's text: JSON with `schema` 1, a non-empty `version`, and rows that
/// are objects with a numeric `gbs`.
fn validate(text: &str) -> Result<Fetched> {
    let v: serde_json::Value = serde_json::from_str(text).context("not JSON")?;
    if v["schema"].as_u64() != Some(1) {
        bail!("schema is not 1");
    }
    let version = v["version"]
        .as_str()
        .filter(|v| !v.is_empty())
        .context("no version")?;
    let rows = v["rows"]
        .as_array()
        .filter(|r| !r.is_empty())
        .context("no rows")?;
    if !rows.iter().all(|r| r["gbs"].is_number()) {
        bail!("a row has no numeric gbs");
    }
    Ok(Fetched {
        version: version.to_string(),
    })
}

/// Downloads the chip data with `download` into a file made for this call alone, validates
/// it, and publishes it as `<dir>/chips/apple.json`. A bad download leaves the old file.
fn fetch(dir: &Path, download: impl FnOnce(&Path) -> Result<()>) -> Result<Fetched> {
    let chips = dir.join("chips");
    std::fs::create_dir_all(&chips)
        .with_context(|| format!("couldn't make {}", chips.display()))?;
    let part = chips.join(format!("apple.json.{}.part", std::process::id()));
    let _ = std::fs::remove_file(&part);
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&part)
        .context("couldn't make the download file")?;
    let fetched = download(&part)
        .and_then(|()| Ok(std::fs::read_to_string(&part)?))
        .and_then(|text| validate(&text).map(|f| (f, text)));
    let _ = std::fs::remove_file(&part);
    let (f, text) = fetched?;
    crate::fsutil::write_atomic(&chips.join("apple.json"), text).context("couldn't save it")?;
    Ok(f)
}

/// Whether the profile cache's text holds a choice for this chip, GPU cores, macOS and
/// xctrace, the key a run looks up.
fn profile_cached(text: Option<&str>, key: &str) -> bool {
    xctrace_template::read_cache(text).contains_key(key)
}

#[cfg(test)]
mod tests;
