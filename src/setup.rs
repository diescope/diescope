//! `diescope setup`: what this machine's GPUs need for Diescope to read their counters.
//! Probes and formatting are separate, so tests can check the output without a GPU.

use crate::collect::nvidia::CuptiFound;
use anyhow::Result;
use std::fmt::Write as _;
use std::process::ExitCode;
pub(crate) mod amd;
#[cfg(any(target_os = "macos", test))]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod apple;

pub(crate) const USAGE: &str = "\
Usage: diescope setup

Finds this machine's NVIDIA, AMD and Apple GPUs and checks what Diescope needs to read
their chip counters: the driver, the libraries, and permission to read counters. Each
missing piece prints the command that fixes it.

Changes nothing but the chip data it downloads on a Mac, and runs no sudo. Exits 0 when
every check passes, 1 when a check fails or when no GPU is found.";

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
    has_cap(status, 21)
}

fn has_cap(status: &str, bit: u32) -> bool {
    status
        .lines()
        .find_map(|l| l.strip_prefix("CapEff:"))
        .and_then(|hex| u64::from_str_radix(hex.trim(), 16).ok())
        .is_some_and(|caps| caps >> bit & 1 == 1)
}

fn render(heading: &str, lines: &[Line]) -> String {
    let mut out = format!("{heading}\n");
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

fn exit_code<'a>(lines: impl IntoIterator<Item = &'a Line>) -> ExitCode {
    if lines.into_iter().all(|l| l.ok) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

const NVIDIA: &str = "NVIDIA GPU: counters through CUPTI";

#[derive(Debug, PartialEq)]
enum Vendor {
    Nvidia,
    Amd,
    Apple,
}

/// The vendors whose drivers are present, in print order; with none, NVIDIA's section
/// says what is missing.
fn vendors(nvidia: bool, amd: bool, apple: bool) -> Vec<Vendor> {
    let all = [
        (nvidia || !(amd || apple), Vendor::Nvidia),
        (amd, Vendor::Amd),
        (apple, Vendor::Apple),
    ];
    all.into_iter()
        .filter_map(|(p, v)| p.then_some(v))
        .collect()
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn presence<T>(opened: Result<T>, absent: fn(&anyhow::Error) -> bool) -> Result<Option<T>> {
    match opened {
        Ok(t) => Ok(Some(t)),
        Err(e) if absent(&e) => Ok(None),
        Err(e) => Err(e.context("couldn't tell whether this Mac has an Apple GPU")),
    }
}

fn apple_gpu() -> Result<Option<(String, String)>> {
    #[cfg(target_os = "macos")]
    {
        use crate::collect::apple::{open_gpu, NoAppleGpu};
        let gpu = presence(open_gpu(), anyhow::Error::is::<NoAppleGpu>)?;
        Ok(gpu.map(|g| {
            let id = g.device.identity();
            let macos = id.driver.as_deref().and_then(|d| d.strip_prefix("macOS "));
            (id.name.clone(), macos.unwrap_or_default().to_string())
        }))
    }
    #[cfg(not(target_os = "macos"))]
    Ok(None)
}

pub(crate) fn command() -> Result<ExitCode> {
    let nvidia = std::path::Path::new("/proc/driver/nvidia").exists();
    let amd = std::path::Path::new(crate::collect::amd::kfd::NODES).exists();
    let apple = apple_gpu()?;
    let sections: Vec<_> = vendors(nvidia, amd, apple.is_some())
        .iter()
        .map(|v| match v {
            Vendor::Nvidia => (NVIDIA, lines(&probe())),
            Vendor::Amd => (amd::HEADING, amd::section()),
            #[cfg(target_os = "macos")]
            Vendor::Apple => {
                let (gpu, macos) = apple.as_ref().expect("an Apple GPU");
                (apple::HEADING, apple::section(gpu, macos))
            }
            #[cfg(not(target_os = "macos"))]
            Vendor::Apple => unreachable!("only a Mac has an Apple GPU"),
        })
        .collect();
    for (heading, lines) in &sections {
        print!("{}", render(heading, lines));
    }
    Ok(exit_code(sections.iter().flat_map(|s| &s.1)))
}

#[cfg(test)]
mod tests;
