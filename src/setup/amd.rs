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

pub(crate) const HEADING: &str =
    "AMD GPU: counters through rocprofiler-sdk, GPU-Util through amd-smi";
const DRIVER: &str = "Install the amdgpu driver (part of ROCm), then reboot";
const ROCM: &str = "Install ROCm 6.4 or newer, or export ROCM_PATH=/path/to/rocm";
const SDK: &str = "Install ROCm's rocprofiler-sdk and HSA runtime, or export \
     ROCM_PATH=/path/to/rocm\nIf the error names libdw.so.1, install elfutils, the \
     package that ships libdw";

struct Facts {
    nodes: usize,
    access: Line,
    smi: Probe<String>,
    /// Whether the GPUs amd-smi lists have a counter table.
    gpus: Vec<Line>,
    sdk: Probe<String>,
    hsa: Probe<String>,
    status: String,
}

pub(crate) fn present() -> bool {
    Path::new(kfd::NODES).exists()
}

fn lines(f: Facts) -> Vec<Line> {
    let lib = |p: Probe<String>, fix| match p {
        Ok(text) => Line::ok(text),
        Err(e) => Line::missing(cause(&e), fix),
    };
    let nodes = match f.nodes {
        0 => Line::missing("No AMD GPU in the amdgpu driver's topology", DRIVER),
        n => Line::ok(format!("GPUs in the amdgpu driver's topology: {n}")),
    };
    let mut lines = vec![nodes, f.access, lib(f.smi, ROCM)];
    lines.extend(f.gpus);
    lines.extend([lib(f.sdk, SDK), lib(f.hsa, SDK)]);
    lines.push(match counters_closed(&f.status) {
        Ok(()) => Line::ok("Counters open: this process has CAP_PERFMON or CAP_SYS_ADMIN"),
        Err(_) => Line::missing(NEEDS_CAP, CAP_FIX),
    });
    lines
}

fn access(dev: &Path, open: impl Fn(&Path) -> bool) -> Line {
    let (kfd, dri) = (dev.join("kfd"), dev.join("dri"));
    let renders: Vec<_> = std::fs::read_dir(&dri)
        .into_iter()
        .flatten()
        .filter_map(|e| {
            let e = e.ok()?;
            e.file_name()
                .to_string_lossy()
                .starts_with("renderD")
                .then(|| e.path())
        })
        .collect();
    if !kfd.exists() || renders.is_empty() {
        let what = if kfd.exists() {
            dri.join("renderD*")
        } else {
            kfd
        };
        return Line::missing(format!("{} does not exist", what.display()), DRIVER);
    }
    match std::iter::once(kfd).chain(renders).find(|p| !open(p)) {
        None => Line::ok("/dev/kfd and /dev/dri/renderD* are open to this user"),
        Some(p) => Line::missing(
            format!("{} is not writable by this user", p.display()),
            "sudo usermod -a -G render,video \"$USER\"\nthen log in again",
        ),
    }
}

fn listed() -> (Probe<String>, Vec<Line>) {
    let s = match smi::smi() {
        Ok(Some(s)) => s,
        Ok(None) => return (Err("libamd_smi lists no AMD GPU".into()), vec![]),
        Err(e) => return (Err(format!("{e:#}")), vec![]),
    };
    let whys = (0..s.gpu_count()).map(|i| match smi::AmdSmiDevice::new(s, i) {
        Err(e) => Some(format!("GPU {i}: {e:#}")),
        Ok(d) => {
            let id = crate::collect::DeviceSource::identity(&d);
            refusal(id.architecture.as_deref(), &id.name, d.device_id())
        }
    });
    let table = table(whys.collect());
    (Ok(format!("libamd_smi {}", s.version_text())), vec![table])
}

/// The GPU-table check over each listed GPU's reason for having no table, if any.
fn table(whys: Vec<Option<String>>) -> Line {
    match whys.iter().flatten().next() {
        _ if whys.is_empty() => Line::missing("libamd_smi lists no GPU", ROCM),
        Some(why) => Line::missing(
            why.as_str(),
            "none: Diescope has a counter table for the MI300X (SPX mode) only",
        ),
        None => Line::ok("GPU counter table: MI300X"),
    }
}

pub(super) fn section() -> Vec<Line> {
    let (smi, gpus) = listed();
    let hsa = crate::collect::open_library(&["libhsa-runtime64.so.1"]);
    lines(Facts {
        nodes: kfd::gpus(Path::new(kfd::NODES)).len(),
        access: access(Path::new("/dev"), |p| {
            std::ffi::CString::new(p.as_os_str().as_encoded_bytes())
                // SAFETY: access(2) reads only the NUL-terminated path.
                .is_ok_and(|c| unsafe { libc::access(c.as_ptr(), libc::R_OK | libc::W_OK) == 0 })
        }),
        smi,
        gpus,
        sdk: rocprof::sdk_version()
            .map(|v| format!("rocprofiler-sdk {v}"))
            .map_err(|e| format!("{e:#}")),
        hsa: hsa
            .map(|_| "libhsa-runtime64 loads".into())
            .map_err(|e| format!("libhsa-runtime64 not found; tried {e}")),
        status: std::fs::read_to_string("/proc/self/status").unwrap_or_default(),
    })
}

#[cfg(test)]
mod tests;
