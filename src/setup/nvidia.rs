//! The NVIDIA section: the driver, CUPTI, and permission to read counters.

use super::{cause, has_cap, Line, Probe, Section, CAP_SYS_ADMIN};
use crate::collect::nvidia::CuptiFound;

const HEADING: &str = "NVIDIA GPU: counters through CUPTI";

pub(super) fn section() -> Section {
    Section::new(HEADING, lines(&probe()))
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
    // The archive needs only curl and tar; the wheel needs pip.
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
        admin: std::fs::read_to_string("/proc/self/status")
            .is_ok_and(|s| has_cap(&s, CAP_SYS_ADMIN)),
    }
}

#[cfg(test)]
mod tests;
