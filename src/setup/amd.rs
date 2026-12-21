use super::{cause, has_cap, has_cap_sys_admin, Line, Probe};
use crate::collect::amd::{kfd, smi};
use std::path::Path;

pub(crate) const NEEDS_CAP: &str = "Counters need CAP_PERFMON or root (rocprofiler-sdk's device \
     counting reads zero without it)";
pub(crate) const CAP_FIX: &str =
    "Run diescope as root: sudo \"$(command -v diescope)\" run -- <command>";

pub(crate) fn counters_closed(status: &str) -> anyhow::Result<()> {
    let open = has_cap(status, 38) || has_cap_sys_admin(status);
    anyhow::ensure!(open, "{NEEDS_CAP}: {CAP_FIX}");
    Ok(())
}

pub(super) const HEADING: &str =
    "AMD GPU: counters through rocprofiler-sdk, GPU-Util through amd-smi";
const DRIVER: &str = "Install the amdgpu driver (part of ROCm), then reboot";
const ROCM: &str = "Install ROCm 6.4 or newer, or export ROCM_PATH=/path/to/rocm";

struct Facts {
    nodes: usize,
    access: Line,
    smi: Probe<String>,
}

fn check(r: Probe<String>, fix: &str) -> Line {
    r.map_or_else(|e| Line::missing(cause(&e), fix), Line::ok)
}

fn lines(f: Facts) -> Vec<Line> {
    let n = f.nodes;
    let nodes = match n {
        0 => Err("No AMD GPU in the amdgpu driver's topology".into()),
        _ => Ok(format!("GPUs in the amdgpu driver's topology: {n}")),
    };
    vec![check(nodes, DRIVER), f.access, check(f.smi, ROCM)]
}

fn access(dev: &Path, open: impl Fn(&Path) -> bool) -> Line {
    let renders: Vec<_> = std::fs::read_dir(dev.join("dri"))
        .into_iter()
        .flatten()
        .filter_map(|e| Some(e.ok()?.path()).filter(|p| p.to_string_lossy().contains("/renderD")))
        .collect();
    let kfd = dev.join("kfd");
    let gone = match (kfd.exists(), renders.is_empty()) {
        (false, _) => Some(kfd.clone()),
        (_, true) => Some(dev.join("dri/renderD*")),
        _ => None,
    };
    if let Some(p) = gone {
        return Line::missing(format!("{} does not exist", p.display()), DRIVER);
    }
    match std::iter::once(kfd).chain(renders).find(|p| !open(p)) {
        None => Line::ok("/dev/kfd and /dev/dri/renderD* are open to this user"),
        Some(p) => Line::missing(
            format!("{} is not writable by this user", p.display()),
            "sudo usermod -a -G render,video \"$USER\"\nthen log in again",
        ),
    }
}

pub(super) fn section() -> Vec<Line> {
    lines(Facts {
        nodes: kfd::gpus(Path::new(kfd::NODES)).len(),
        access: access(Path::new("/dev"), |p| {
            std::ffi::CString::new(p.as_os_str().as_encoded_bytes())
                // SAFETY: access(2) reads only the NUL-terminated path.
                .is_ok_and(|c| unsafe { libc::access(c.as_ptr(), libc::R_OK | libc::W_OK) == 0 })
        }),
        smi: match smi::smi() {
            Ok(Some(s)) => Ok(format!("libamd_smi {}", s.version_text())),
            Ok(None) => Err("libamd_smi lists no AMD GPU".into()),
            Err(e) => Err(format!("{e:#}")),
        },
    })
}

#[cfg(test)]
mod tests;
