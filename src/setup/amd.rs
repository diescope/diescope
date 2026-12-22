use super::{cause, has_cap, has_cap_sys_admin, Line, Probe};
use crate::collect::amd::{kfd, refusal, rocprof, smi};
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
const TABLE: &str = "Diescope's AMD counter tables cover some GPUs only, each in SPX mode";
const SDK: &str = "Install ROCm's rocprofiler-sdk and HSA runtime, or export \
     ROCM_PATH=/path/to/rocm\nIf the error names libdw.so.1, install elfutils, the \
     package that ships libdw";

struct Facts {
    nodes: usize,
    access: Line,
    smi: Probe<String>,
    table: Probe<String>,
    sdk: Probe<String>,
    hsa: Probe<String>,
    status: String,
}

fn check(r: Probe<String>, fix: &str) -> Line {
    r.map_or_else(|e| Line::missing(cause(&e), fix), Line::ok)
}

fn lines(f: Facts) -> Vec<Line> {
    let nodes = match f.nodes {
        0 => Err("No AMD GPU in the amdgpu driver's topology".into()),
        n => Ok(format!("GPUs in the amdgpu driver's topology: {n}")),
    };
    let caps = counters_closed(&f.status).map(|()| "Counters open: CAP_PERFMON or root".into());
    vec![
        check(nodes, DRIVER),
        f.access,
        check(f.smi, ROCM),
        check(f.table, TABLE),
        check(f.sdk, SDK),
        check(f.hsa, SDK),
        check(caps.map_err(|_| NEEDS_CAP.into()), CAP_FIX),
    ]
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

fn table(whys: Vec<Option<String>>) -> Probe<String> {
    if whys.is_empty() {
        return Err("libamd_smi lists no GPU".into());
    }
    whys.into_iter()
        .flatten()
        .next()
        .map_or(Ok("GPU counter table: found".into()), Err)
}

fn listed() -> (Probe<String>, Probe<String>) {
    let s = match smi::smi() {
        Ok(Some(s)) => s,
        Ok(None) => {
            return (
                Err("libamd_smi lists no AMD GPU".into()),
                Err("no GPU listed".into()),
            )
        }
        Err(e) => return (Err(format!("{e:#}")), Err("libamd_smi did not load".into())),
    };
    let whys = (0..s.gpu_count()).map(|i| match smi::AmdSmiDevice::new(s, i) {
        Err(e) => Some(format!("GPU {i}: {e:#}")),
        Ok(d) => {
            let id = crate::collect::DeviceSource::identity(&d);
            refusal(id.architecture.as_deref(), &id.name, d.device_id())
        }
    });
    (
        Ok(format!("libamd_smi {}", s.version_text())),
        table(whys.collect()),
    )
}

pub(super) fn section() -> Vec<Line> {
    let (smi, table) = listed();
    lines(Facts {
        nodes: kfd::gpus(Path::new(kfd::NODES)).len(),
        access: access(Path::new("/dev"), |p| {
            std::ffi::CString::new(p.as_os_str().as_encoded_bytes())
                // SAFETY: access(2) reads only the NUL-terminated path.
                .is_ok_and(|c| unsafe { libc::access(c.as_ptr(), libc::R_OK | libc::W_OK) == 0 })
        }),
        smi,
        table,
        sdk: rocprof::sdk_version()
            .map(|v| format!("rocprofiler-sdk {v}"))
            .map_err(|e| format!("{e:#}")),
        hsa: crate::collect::open_library(&["libhsa-runtime64.so.1"])
            .map(|_| "libhsa-runtime64 loads".into())
            .map_err(|e| format!("libhsa-runtime64 not found; tried {e}")),
        status: std::fs::read_to_string("/proc/self/status").unwrap_or_default(),
    })
}

#[cfg(test)]
mod tests;
