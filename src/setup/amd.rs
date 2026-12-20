//! The AMD section, in the order `rocprofv3 --doctor` checks: the driver's devices, access
//! to them, the libraries, the GPU's table, and permission to read counters.

use super::{cause, has_cap, Line, Probe, Section, CAP_PERFMON, CAP_SYS_ADMIN};
use crate::collect::amd::rocprof;
use crate::collect::amd::{kfd, refusal, smi};
use std::path::{Path, PathBuf};

const HEADING: &str = "AMD GPU: counters through rocprofiler-sdk, GPU-Util through amd-smi";

/// An AMD GPU as amd-smi lists it.
struct Listed {
    index: u32,
    name: String,
    architecture: Option<String>,
    device_id: Option<u64>,
}

/// What /dev/kfd and /dev/dri/renderD* allow this user.
#[derive(Debug, PartialEq)]
enum Access {
    Open,
    /// The device that exists but can't be read and written.
    Denied(String),
    /// The input that is absent or unreadable, so the devices can't be checked.
    Absent(String),
}

struct Facts {
    /// The GPUs in the amdgpu driver's KFD topology.
    nodes: usize,
    access: Access,
    /// libamd_smi's version, and the GPUs it lists.
    smi: Probe<(String, Vec<Listed>)>,
    /// librocprofiler-sdk's version.
    sdk: Probe<String>,
    /// Whether libhsa-runtime64 loads.
    hsa: Probe<()>,
    perfmon: bool,
    admin: bool,
}

pub(super) fn section() -> Section {
    Section::new(HEADING, lines(&probe()))
}

fn lines(f: &Facts) -> Vec<Line> {
    let mut lines = vec![if f.nodes == 0 {
        Line::missing(
            "No AMD GPU in the amdgpu driver's topology (the amdgpu driver is not loaded)",
            "Install the amdgpu driver (part of ROCm), then reboot",
        )
    } else {
        Line::ok(format!("GPUs in the amdgpu driver's topology: {}", f.nodes))
    }];
    lines.push(match &f.access {
        Access::Denied(path) => Line::missing(
            format!("{path} is not writable by this user"),
            "sudo usermod -a -G render,video \"$USER\"\nthen log in again",
        ),
        Access::Absent(what) => Line::missing(
            what.as_str(),
            "Install the amdgpu driver (part of ROCm), then reboot",
        ),
        Access::Open => Line::ok("/dev/kfd and /dev/dri/renderD* are open to this user"),
    });
    match &f.smi {
        Ok((version, gpus)) => {
            lines.push(Line::ok(format!("libamd_smi {version}")));
            lines.extend(gpus.iter().map(table_line));
        }
        Err(e) => lines.push(Line::missing(cause(e), ROCM_FIX)),
    }
    lines.push(match &f.sdk {
        Ok(v) => Line::ok(format!("rocprofiler-sdk {v}")),
        Err(e) => Line::missing(cause(e), SDK_FIX),
    });
    lines.push(match &f.hsa {
        Ok(()) => Line::ok("libhsa-runtime64 loads"),
        Err(e) => Line::missing(cause(e), SDK_FIX),
    });
    lines.push(if f.perfmon {
        Line::ok("Counters open: this process has CAP_PERFMON")
    } else if f.admin {
        Line::ok("Counters open: this process has CAP_SYS_ADMIN")
    } else {
        Line::missing(NEEDS_CAP, CAP_FIX)
    });
    lines
}

const NEEDS_CAP: &str = "Counters need CAP_PERFMON or root (rocprofiler-sdk's device counting \
     reads zero without it)";

const CAP_FIX: &str = "Run diescope as root: sudo \"$(command -v diescope)\" run -- <command>";

/// The refusal `run` gives when /proc/self/status's text shows neither CAP_PERFMON nor
/// CAP_SYS_ADMIN: setup's line and its fix, in one error. A status with no readable
/// CapEff line is its own error, naming that input.
pub(crate) fn counters_closed(status: &str) -> anyhow::Result<()> {
    let Some(hex) = status.lines().find_map(|l| l.strip_prefix("CapEff:")) else {
        anyhow::bail!("no CapEff line in /proc/self/status");
    };
    if u64::from_str_radix(hex.trim(), 16).is_err() {
        anyhow::bail!("CapEff in /proc/self/status is not hex: {}", hex.trim());
    }
    if has_cap(status, CAP_PERFMON) || has_cap(status, CAP_SYS_ADMIN) {
        return Ok(());
    }
    anyhow::bail!("{NEEDS_CAP}: {CAP_FIX}")
}

const ROCM_FIX: &str = "Install ROCm 6.4 or newer, or export ROCM_PATH=/path/to/rocm";

const SDK_FIX: &str = "Install ROCm's rocprofiler-sdk and HSA runtime, or export \
     ROCM_PATH=/path/to/rocm\nIf the error names libdw.so.1, install elfutils, the \
     package that ships libdw";

fn table_line(g: &Listed) -> Line {
    match refusal(g.architecture.as_deref(), &g.name, g.device_id) {
        None => Line::ok(format!(
            "GPU {}: {}, counter table: MI300X",
            g.index, g.name
        )),
        Some(why) => Line::missing(
            format!("GPU {}: {why}", g.index),
            "none: Diescope has a counter table for the MI300X (SPX mode) only",
        ),
    }
}

fn probe() -> Facts {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    probe_from(Path::new(kfd::NODES), Path::new("/dev"), &status, |p| {
        let Ok(c) = std::ffi::CString::new(p.as_os_str().as_encoded_bytes()) else {
            return false;
        };
        // SAFETY: access(2) reads only the NUL-terminated path.
        unsafe { libc::access(c.as_ptr(), libc::R_OK | libc::W_OK) == 0 }
    })
}

/// The facts from the KFD topology folder, the folder holding `kfd` and `dri`, and
/// /proc/self/status's text; `open` says whether this user can read and write a device.
fn probe_from(nodes: &Path, dev: &Path, status: &str, open: impl Fn(&Path) -> bool) -> Facts {
    Facts {
        nodes: kfd::gpus(nodes).len(),
        access: access(dev, open),
        smi: listed(),
        sdk: loaded(SDK_NAMES).and_then(|_| rocprof::sdk_version().map_err(|e| format!("{e:#}"))),
        hsa: loaded(HSA_NAMES),
        perfmon: has_cap(status, CAP_PERFMON),
        admin: has_cap(status, CAP_SYS_ADMIN),
    }
}

fn access(dev: &Path, open: impl Fn(&Path) -> bool) -> Access {
    let kfd = dev.join("kfd");
    if !kfd.exists() {
        return Access::Absent(format!("{} does not exist", kfd.display()));
    }
    let dri = dev.join("dri");
    let renders: Vec<PathBuf> = match std::fs::read_dir(&dri) {
        Ok(entries) => {
            let mut found = Vec::new();
            for e in entries {
                match e {
                    Ok(e) if e.file_name().to_string_lossy().starts_with("renderD") => {
                        found.push(e.path());
                    }
                    Ok(_) => {}
                    Err(err) => {
                        return Access::Absent(format!("couldn't list {}: {err}", dri.display()))
                    }
                }
            }
            found
        }
        Err(err) => return Access::Absent(format!("couldn't list {}: {err}", dri.display())),
    };
    if renders.is_empty() {
        return Access::Absent(format!("{} has no renderD* devices", dri.display()));
    }
    std::iter::once(kfd)
        .chain(renders)
        .find(|p| !open(p))
        .map_or(Access::Open, |p| Access::Denied(p.display().to_string()))
}

const SDK_NAMES: &[&str] = &["librocprofiler-sdk.so.1"];
const HSA_NAMES: &[&str] = &["libhsa-runtime64.so.1"];

/// Whether one of `names` loads from where ROCm installs it ($ROCM_PATH first), or every
/// candidate with its load error.
fn loaded(names: &[&str]) -> Probe<()> {
    let rocm = std::env::var("ROCM_PATH").ok();
    let tried = crate::collect::rocm_candidates(names, rocm.as_deref());
    crate::collect::open_library(&tried).map(drop).map_err(|e| {
        let lib = names[0].split(".so").next().unwrap_or(names[0]);
        format!("{lib} not found; tried {e}")
    })
}

fn listed() -> Probe<(String, Vec<Listed>)> {
    loaded(smi::SMI_NAMES)?;
    let s = match smi::smi() {
        Ok(Some(s)) => s,
        Ok(None) => return Err("libamd_smi lists no AMD GPU".into()),
        Err(e) => return Err(format!("{e:#}")),
    };
    let gpus = (0..s.gpu_count())
        .map(|i| {
            let d = smi::AmdSmiDevice::new(s, i).map_err(|e| format!("{e:#}"))?;
            let id = crate::collect::DeviceSource::identity(&d);
            Ok(Listed {
                index: i,
                name: id.name.clone(),
                architecture: id.architecture.clone(),
                device_id: d.device_id(),
            })
        })
        .collect::<Probe<_>>()?;
    Ok((s.version_text(), gpus))
}

#[cfg(test)]
mod tests;
