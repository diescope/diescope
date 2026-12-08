//! `diescope setup`: what this machine's GPUs need for Diescope to read their counters.
//! Probes and formatting are separate, so tests can check the output without a GPU.

#[cfg_attr(target_os = "macos", allow(dead_code))]
mod amd;

use crate::collect::nvidia::CuptiFound;
use anyhow::Result;
use std::fmt::Write as _;
use std::process::ExitCode;

pub(crate) const USAGE: &str = "\
Usage: diescope setup

Finds this machine's NVIDIA and AMD GPUs and checks what Diescope needs to read their
chip counters: for NVIDIA the driver, CUPTI and permission to read counters, for AMD
amd-smi, rocprofiler-sdk and KFD. Each missing piece prints the command that fixes it.

On a Mac it reports Developer Mode, full Xcode and xctrace instead.

Changes nothing and runs no sudo. Exits 0 when every check passes, 1 when a check fails
or when no GPU is found. Mac setup does not check GPU availability.";

#[derive(Debug, PartialEq)]
struct Line {
    ok: bool,
    text: String,
    fix: Option<String>,
}

impl Line {
    fn ok(text: impl Into<String>) -> Self {
        Line {
            ok: true,
            text: text.into(),
            fix: None,
        }
    }

    fn missing(text: impl Into<String>, fix: impl Into<String>) -> Self {
        Line {
            ok: false,
            text: text.into(),
            fix: Some(fix.into()),
        }
    }
}

type Probe<T> = std::result::Result<T, String>;

/// The first line of an error, which is where the collectors put the cause: what follows
/// is detail, such as every path tried.
fn cause(e: &str) -> &str {
    e.lines().next().unwrap_or(e)
}

/// What the probes found.
struct Facts {
    gpus: Probe<u32>,
    /// The libcupti a run would load, or what was found instead.
    cupti: CuptiFound,
    cupti_min: String,
    /// The text of /proc/driver/nvidia/params.
    params: Option<String>,
    /// Whether this process holds `CAP_SYS_ADMIN`, as root does and a binary given the
    /// capability does. It may read counters whatever the driver says.
    admin: bool,
}

/// Whether the nvidia module lets non-admin users read GPU counters
/// (`RmProfilingAdminOnly: 0`). `None` when the text has no such line.
fn profiling_open(params: &str) -> Option<bool> {
    params.lines().find_map(|l| {
        let (key, value) = l.split_once(':')?;
        (key.trim() == "RmProfilingAdminOnly").then(|| value.trim() == "0")
    })
}

/// NVIDIA's redistributable CUPTI, a CUDA 13.3 release this has been run with.
const ARCHIVE_URL: &str = "https://developer.download.nvidia.com/compute/cuda/redist/cuda_cupti/linux-x86_64/cuda_cupti-linux-x86_64-13.3.75-archive.tar.xz";

const OPEN_PROFILING: &str = "Add this line to /etc/modprobe.d/nvidia-profiling.conf:\n\
     options nvidia NVreg_RestrictProfilingToAdminUsers=0\n\
     Rebuild the initramfs if it contains the NVIDIA modules. Reload the modules or reboot.\n\
     Or, with no reboot, let this binary read counters when you run it (a new install \
     removes it): sudo setcap cap_sys_admin+ep \"$(command -v diescope)\"\n\
     Or run diescope as root: sudo \"$(command -v diescope)\" run -- <command>";

#[cfg_attr(target_os = "macos", allow(dead_code))]
fn lines(f: &Facts) -> Vec<Line> {
    const DRIVER: &str = "Install the NVIDIA driver (the nvidia-open or nvidia package on \
                          Arch, nvidia-driver on Debian and Ubuntu), then reboot";
    let mut lines = vec![match &f.gpus {
        Ok(0) => Line::missing("No GPU detected through NVML", DRIVER),
        Ok(n) => Line::ok(format!("GPUs detected through NVML: {n}")),
        Err(e) => Line::missing(cause(e), DRIVER),
    }];
    // NVIDIA's own archive needs only curl and tar; the wheel needs pip, which a minimal
    // Python lacks.
    let cupti_fix = format!(
        "Install CUDA {min} or newer, or unpack NVIDIA's libcupti where Diescope looks, with \
         no root:\n\
         mkdir -p ~/.local/share/diescope/cupti && curl -L {ARCHIVE_URL} | tar -xJ -C \
         ~/.local/share/diescope/cupti --strip-components=1\n\
         or, with pip: python3 -m pip install --target ~/.local/share/diescope/cupti \
         'nvidia-cuda-cupti=={min}.*'\n\
         Diescope also looks in the CUDA toolkits and in Python packages. To use a copy \
         elsewhere: export DIESCOPE_CUPTI=/path/to/libcupti.so.13",
        min = f.cupti_min
    );
    lines.push(match &f.cupti {
        CuptiFound::Usable { release, file } => Line::ok(format!("libcupti {release} ({file})")),
        CuptiFound::TooOld { release, file } => Line::missing(
            format!(
                "libcupti {release} found ({file}); Diescope needs {} or newer",
                f.cupti_min
            ),
            cupti_fix,
        ),
        CuptiFound::Missing => Line::missing("libcupti not found", cupti_fix),
    });
    lines.push(if f.admin {
        Line::ok("Counters open: this process has CAP_SYS_ADMIN")
    } else {
        match f.params.as_deref().and_then(profiling_open) {
            Some(true) => Line::ok("Counters open to non-admin users"),
            Some(false) => Line::missing("Counters restricted to admin users", OPEN_PROFILING),
            // An unreadable or absent setting cannot establish counter access.
            None => Line::missing(
                "Non-admin counter access could not be verified",
                OPEN_PROFILING,
            ),
        }
    });
    lines
}

#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(not(any(test, target_os = "macos")), allow(dead_code))]
enum License {
    Accepted,
    /// Exit status 69, which xcodebuild gives for a license not yet agreed to.
    NotAccepted,
    Failed,
    NotChecked,
}

/// What the Mac probes found.
#[cfg_attr(not(any(test, target_os = "macos")), allow(dead_code))]
struct AppleFacts {
    /// The selected developer directory and xctrace's version line, or why not.
    xcode: Probe<(String, String)>,
    license: License,
    /// The text of `DevToolsSecurity -status`; `None` when it gave no answer.
    developer_mode: Option<String>,
}

#[cfg_attr(not(any(test, target_os = "macos")), allow(dead_code))]
fn developer_mode(status: &str) -> Option<bool> {
    let s = status.to_lowercase();
    if s.contains("disabled") {
        Some(false)
    } else if s.contains("enabled") {
        Some(true)
    } else {
        None
    }
}

const SELECT_XCODE: &str = "Install full Xcode (the Command Line Tools have no xctrace), then \
                            run: sudo xcode-select -s /Applications/Xcode.app/Contents/Developer";

#[cfg_attr(not(any(test, target_os = "macos")), allow(dead_code))]
fn apple_lines(f: &AppleFacts) -> Vec<Line> {
    let mut lines = match &f.xcode {
        Ok((developer, xctrace)) => vec![
            Line::ok(format!("Selected developer directory: {developer}")),
            Line::ok(format!("xctrace: {xctrace}")),
        ],
        Err(e) => vec![Line::missing(cause(e), SELECT_XCODE)],
    };
    lines.push(match f.license {
        License::Accepted => Line::ok("Xcode license accepted"),
        License::NotAccepted => Line::missing(
            "Xcode license not accepted",
            "sudo xcodebuild -license accept",
        ),
        License::Failed => Line::missing(
            "Xcode license check failed",
            "Run xcodebuild -license check and read its message; to accept the license, run: \
             sudo xcodebuild -license accept",
        ),
        License::NotChecked => Line::missing(
            "Xcode license not checked: developer directory unavailable",
            SELECT_XCODE,
        ),
    });
    lines.push(match f.developer_mode.as_deref().map(developer_mode) {
        Some(Some(true)) => Line::ok("Developer Mode on"),
        Some(Some(false)) => Line::missing("Developer Mode off", "sudo DevToolsSecurity -enable"),
        _ => Line::missing(
            "Developer Mode could not be verified (DevToolsSecurity -status gave no answer)",
            "sudo DevToolsSecurity -enable",
        ),
    });
    lines
}

/// `AppleFacts` over the four command answers. The license is checked whenever
/// `xcode-select -p` answered, whether or not xctrace was found.
#[cfg(any(test, target_os = "macos"))]
fn apple_facts(
    select: impl FnOnce() -> Result<String>,
    version: impl FnOnce() -> Result<String>,
    license: impl FnOnce() -> Result<std::process::ExitStatus>,
    mode: impl FnOnce() -> Result<String>,
) -> AppleFacts {
    use crate::collect::apple::xctrace;
    let mut selected = false;
    let xcode = xctrace::xcode_from(
        || {
            let answer = select();
            selected = answer.is_ok();
            answer
        },
        version,
    )
    .map(|x| (x.developer.display().to_string(), x.xctrace))
    .map_err(|e| format!("{e:#}"));
    let license = if !selected {
        License::NotChecked
    } else {
        match license() {
            Ok(s) if s.success() => License::Accepted,
            Ok(s) if s.code() == Some(69) => License::NotAccepted,
            _ => License::Failed,
        }
    };
    AppleFacts {
        xcode,
        license,
        developer_mode: mode().ok(),
    }
}

#[cfg(target_os = "macos")]
const APPLE_TITLE: &str = "Apple GPU: counters through xctrace";

#[cfg(target_os = "macos")]
fn probe_apple() -> AppleFacts {
    use crate::collect::apple::xctrace;
    use std::process::Command;
    apple_facts(
        xctrace::select,
        xctrace::version,
        || xctrace::status(Command::new("xcodebuild").args(["-license", "check"])),
        || xctrace::output(Command::new("/usr/sbin/DevToolsSecurity").arg("-status")),
    )
}

#[cfg_attr(target_os = "macos", allow(dead_code))]
fn probe() -> Facts {
    use crate::collect::nvidia;
    Facts {
        gpus: nvidia::count().map_err(|e| format!("{e:#}")),
        cupti: nvidia::cupti_probe(),
        cupti_min: nvidia::cupti_min(),
        params: std::fs::read_to_string("/proc/driver/nvidia/params").ok(),
        admin: std::fs::read_to_string("/proc/self/status").is_ok_and(|s| has_cap_sys_admin(&s)),
    }
}

/// Whether the effective capabilities in /proc/self/status's text include `CAP_SYS_ADMIN`
/// (bit 21). Root without it, as in a container that dropped it, can't read counters.
fn has_cap_sys_admin(status: &str) -> bool {
    const CAP_SYS_ADMIN: u32 = 21;
    status
        .lines()
        .find_map(|l| l.strip_prefix("CapEff:"))
        .and_then(|hex| u64::from_str_radix(hex.trim(), 16).ok())
        .is_some_and(|caps| caps >> CAP_SYS_ADMIN & 1 == 1)
}

#[cfg_attr(target_os = "macos", allow(dead_code))]
fn render(lines: &[Line]) -> String {
    section("NVIDIA GPU: counters through CUPTI", lines)
}

fn section(title: &str, lines: &[Line]) -> String {
    let mut out = format!("{title}\n");
    for l in lines {
        let _ = writeln!(
            out,
            "  {:<8} {}",
            if l.ok { "ok" } else { "missing" },
            l.text
        );
        if let Some(fix) = &l.fix {
            for (n, f) in fix.lines().enumerate() {
                let _ = writeln!(out, "  {:<8} {f}", if n == 0 { "fix:" } else { "" });
            }
        }
    }
    out
}

fn exit_code(lines: &[Line]) -> ExitCode {
    if lines.iter().all(|l| l.ok) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn command() -> Result<ExitCode> {
    let lines = apple_lines(&probe_apple());
    print!("{}", section(APPLE_TITLE, &lines));
    Ok(exit_code(&lines))
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn command() -> Result<ExitCode> {
    let facts = probe();
    let amd = amd::lines(&amd::probe());
    let mut out = String::new();
    let mut failed = false;
    if amd.is_none() || matches!(facts.gpus, Ok(n) if n > 0) {
        let l = lines(&facts);
        out += &render(&l);
        failed |= exit_code(&l) == ExitCode::FAILURE;
    }
    if let Some(l) = &amd {
        out += &section(amd::TITLE, l);
        failed |= exit_code(l) == ExitCode::FAILURE;
    }
    print!("{out}");
    Ok(if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    })
}

#[cfg(test)]
mod tests;
