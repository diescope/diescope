//! The AMD part of `diescope setup`: amd-smi, rocprofiler-sdk and KFD, each with the
//! version a run needs.

use super::{cause, Line, Probe};

pub(super) const TITLE: &str = "AMD GPU: counters through rocprofiler-sdk";

const ROCM_FIX: &str = "Install ROCm 7.2 (amd-smi and rocprofiler-sdk 1.1.0), then reboot";

/// What the probes found. `None` for amd-smi means no AMD GPU to report on.
pub(super) struct Facts {
    /// amd-smi's version and how many GPUs it lists.
    pub(super) smi: Probe<Option<(String, u32)>>,
    pub(super) sdk: Probe<String>,
    pub(super) kfd_gpus: usize,
}

pub(super) fn probe() -> Facts {
    use crate::collect::amd;
    let smi = amd::smi::smi()
        .map(|s| s.map(|s| (s.version_text(), s.gpu_count())))
        .map_err(|e| format!("{e:#}"));
    Facts {
        smi,
        sdk: amd::rocprof::sdk_version().map_err(|e| format!("{e:#}")),
        kfd_gpus: amd::kfd::gpus(std::path::Path::new(amd::kfd::NODES)).len(),
    }
}

/// The section's lines, or `None` when the machine shows no AMD hardware: no KFD GPU
/// node, and amd-smi lists no GPU. Only that evidence makes the AMD pieces mandatory, so
/// an NVIDIA-only machine with an unsupported amd-smi passes; a KFD GPU keeps the section,
/// and a missing libamd_smi is reported with its fix.
pub(super) fn lines(f: &Facts) -> Option<Vec<Line>> {
    let smi = match &f.smi {
        Ok(Some((version, n))) if *n > 0 => {
            Line::ok(format!("GPUs detected through amd-smi {version}: {n}"))
        }
        Ok(_) | Err(_) if f.kfd_gpus == 0 => return None,
        Ok(Some((version, _))) => Line::missing(
            format!("amd-smi {version} lists no GPU, though KFD does"),
            ROCM_FIX,
        ),
        Ok(None) => Line::missing("libamd_smi isn't installed or can't be loaded", ROCM_FIX),
        Err(e) => Line::missing(cause(e), ROCM_FIX),
    };
    let sdk = match &f.sdk {
        Ok(v) => Line::ok(format!("rocprofiler-sdk {v}")),
        Err(e) => Line::missing(cause(e), ROCM_FIX),
    };
    let kfd = if f.kfd_gpus > 0 {
        Line::ok(format!("KFD topology: {} GPU nodes", f.kfd_gpus))
    } else {
        Line::missing(
            "KFD lists no GPU (/sys/class/kfd/kfd/topology/nodes)",
            "Load the amdgpu driver and make /dev/kfd readable to your user (the render and video groups)",
        )
    };
    Some(vec![smi, sdk, kfd])
}

#[cfg(test)]
mod tests;
