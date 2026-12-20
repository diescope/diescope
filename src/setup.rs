//! `diescope setup`: what this machine's GPUs need for Diescope to read their counters.
//! Probes and formatting are separate, so tests can check the output without a GPU.

use anyhow::Result;
use std::fmt::Write as _;
use std::process::ExitCode;

pub(crate) mod amd;
#[cfg(any(target_os = "macos", test))]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod apple;
mod nvidia;

pub(crate) const USAGE: &str = "\
Usage: diescope setup

Finds this machine's GPUs (NVIDIA, AMD or Apple) and checks what Diescope needs to read
their chip counters: the driver, the counter libraries or tools, and permission to read
counters. Each missing piece prints the command that fixes it.

Changes nothing but its own cache (~/.cache/diescope: on a Mac it fetches the chip data)
and runs no sudo. Exits 0 when every check passes, 1 when a check fails or when no GPU is
found.";

#[derive(Debug, PartialEq)]
struct Line {
    ok: bool,
    /// A line that is true and passes but is not a pass: it says what a run will do.
    note: bool,
    text: String,
    fix: Option<String>,
}

impl Line {
    fn ok(text: impl Into<String>) -> Self {
        Line {
            ok: true,
            note: false,
            text: text.into(),
            fix: None,
        }
    }

    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    fn note(text: impl Into<String>) -> Self {
        Line {
            note: true,
            ..Line::ok(text)
        }
    }

    fn missing(text: impl Into<String>, fix: impl Into<String>) -> Self {
        Line {
            ok: false,
            note: false,
            text: text.into(),
            fix: Some(fix.into()),
        }
    }
}

/// One vendor's checks under its heading.
#[derive(Debug, PartialEq)]
struct Section {
    heading: &'static str,
    lines: Vec<Line>,
}

impl Section {
    fn new(heading: &'static str, lines: Vec<Line>) -> Self {
        Section { heading, lines }
    }
}

type Probe<T> = std::result::Result<T, String>;

/// The first line of an error, which is where the collectors put the cause: what follows
/// is detail, such as every path tried.
fn cause(e: &str) -> &str {
    e.lines().next().unwrap_or(e)
}

const CAP_SYS_ADMIN: u32 = 21;
const CAP_PERFMON: u32 = 38;

/// Whether the effective capabilities in /proc/self/status's text include capability
/// `bit`. Root without it, as in a container that dropped it, can't read counters.
fn has_cap(status: &str, bit: u32) -> bool {
    status
        .lines()
        .find_map(|l| l.strip_prefix("CapEff:"))
        .and_then(|hex| u64::from_str_radix(hex.trim(), 16).ok())
        .is_some_and(|caps| caps >> bit & 1 == 1)
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Vendor {
    Nvidia,
    Amd,
    Apple,
}

/// The vendors whose drivers are present, in the order their sections print. The drivers,
/// not the libraries, decide: a machine whose library is missing is the one to explain.
fn vendors(nvidia: bool, amd: bool, apple: bool) -> Vec<Vendor> {
    [
        (nvidia, Vendor::Nvidia),
        (amd, Vendor::Amd),
        (apple, Vendor::Apple),
    ]
    .into_iter()
    .filter_map(|(present, v)| present.then_some(v))
    .collect()
}

const NO_GPU: &str = "No NVIDIA, AMD or Apple GPU driver found";

const NO_GPU_FIX: &str = "Install the NVIDIA driver (the nvidia-open or nvidia package on \
     Arch, nvidia-driver on Debian and Ubuntu) or the amdgpu driver (part of ROCm), then \
     reboot";

const MIXED: &str = "run opens NVIDIA GPUs first (--device numbers NVML's GPUs); AMD GPUs \
     are measured on a box with no NVIDIA driver";

fn sections(found: &[Vendor], section: impl Fn(Vendor) -> Section) -> Vec<Section> {
    if found.is_empty() {
        return vec![Section::new(
            "No GPU",
            vec![Line::missing(NO_GPU, NO_GPU_FIX)],
        )];
    }
    found.iter().map(|v| section(*v)).collect()
}

#[cfg(target_os = "macos")]
fn apple_present() -> bool {
    apple::present()
}

#[cfg(not(target_os = "macos"))]
fn apple_present() -> bool {
    false
}

#[cfg(target_os = "macos")]
fn apple_section() -> Section {
    apple::section()
}

#[cfg(not(target_os = "macos"))]
fn apple_section() -> Section {
    unreachable!("only macOS lists an Apple GPU")
}

fn present() -> Vec<Vendor> {
    vendors(
        std::path::Path::new("/proc/driver/nvidia").exists(),
        !crate::collect::amd::kfd::gpus(std::path::Path::new(crate::collect::amd::kfd::NODES))
            .is_empty(),
        apple_present(),
    )
}

fn render(sections: &[Section], found: &[Vendor]) -> String {
    let mut out = String::new();
    for (n, s) in sections.iter().enumerate() {
        if n > 0 {
            out.push('\n');
        }
        let _ = writeln!(out, "{}", s.heading);
        for l in &s.lines {
            let label = match (l.ok, l.note) {
                (false, _) => "missing",
                (true, true) => "note",
                (true, false) => "ok",
            };
            let _ = writeln!(out, "  {label:<8} {}", l.text);
            if let Some(fix) = &l.fix {
                for (n, f) in fix.lines().enumerate() {
                    let _ = writeln!(out, "  {:<8} {f}", if n == 0 { "fix:" } else { "" });
                }
            }
        }
    }
    if found.contains(&Vendor::Nvidia) && found.contains(&Vendor::Amd) {
        let _ = write!(out, "\n{MIXED}\n");
    }
    out
}

fn exit_code(sections: &[Section]) -> ExitCode {
    if sections.iter().flat_map(|s| &s.lines).all(|l| l.ok) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

pub(crate) fn command() -> Result<ExitCode> {
    let found = present();
    let all = sections(&found, |v| match v {
        Vendor::Nvidia => nvidia::section(),
        Vendor::Amd => amd::section(),
        Vendor::Apple => apple_section(),
    });
    print!("{}", render(&all, &found));
    Ok(exit_code(&all))
}

#[cfg(test)]
mod tests;
