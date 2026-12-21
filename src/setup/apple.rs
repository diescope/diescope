use super::{cause, Line, Probe};
use crate::collect::apple::{units, xctrace, xctrace_template};
use crate::collect::peaks;

pub(super) const HEADING: &str =
    "Apple GPU: GPU-Util through IOReport, chip counters through xctrace";
const SELECT: &str =
    "Install Xcode, then: sudo xcode-select -s /Applications/Xcode.app/Contents/Developer";

struct Facts<'a> {
    gpu: &'a str,
    xcode: Probe<xctrace::Xcode>,
    template: Option<(std::path::PathBuf, bool)>,
    profile: bool,
    peak: Option<f64>,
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
    let peak = f.peak.map_or(
        "no published memory bandwidth: DIE-Util has no External memory unit".into(),
        |g| format!("published memory bandwidth: {g} GB/s"),
    );
    let gpu = Line::ok(format!("{}: GPU-Util through IOReport", f.gpu));
    let notes = [note(profile.into()), note(peak)];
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
    let peak = peaks::embedded().lookup(chip, cores, None).map(|r| r.gbs);
    Facts {
        gpu,
        xcode,
        template,
        profile,
        peak,
    }
}

fn xcode() -> Probe<xctrace::Xcode> {
    #[cfg(target_os = "macos")]
    return xctrace::xcode().map_err(|e| format!("{e:#}"));
    #[cfg(not(target_os = "macos"))]
    Err("xctrace isn't available".into())
}

#[cfg(test)]
mod tests;
