use super::{has_cap, has_cap_sys_admin};

pub(crate) const NEEDS_CAP: &str = "Counters need CAP_PERFMON or root (rocprofiler-sdk's device \
     counting reads zero without it)";
pub(crate) const CAP_FIX: &str =
    "Run diescope as root: sudo \"$(command -v diescope)\" run -- <command>";

pub(crate) fn counters_closed(status: &str) -> anyhow::Result<()> {
    let open = has_cap(status, 38) || has_cap_sys_admin(status);
    anyhow::ensure!(open, "{NEEDS_CAP}: {CAP_FIX}");
    Ok(())
}
