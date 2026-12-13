//! amd-smi's raw values as Diescope's: strings, the PCI bus ID, the gfx target.

use std::ffi::{c_char, CStr};

/// A C string from a fixed buffer, without trusting amd-smi to have written the
/// terminator.
pub(super) fn text(buf: &[c_char]) -> String {
    let bytes: Vec<u8> = buf.iter().map(|&c| c.to_ne_bytes()[0]).collect();
    match CStr::from_bytes_until_nul(&bytes) {
        Ok(s) => s.to_string_lossy().trim().to_string(),
        Err(_) => String::from_utf8_lossy(&bytes).trim().to_string(),
    }
}

/// The PCI bus ID in amd-smi's spelling, "dddd:bb:dd.f", from `amdsmi_bdf_t`: function in
/// bits 0 to 2, device 3 to 7, bus 8 to 15, domain from 16.
pub(super) fn bus_id(bdf: u64) -> String {
    format!(
        "{:04x}:{:02x}:{:02x}.{:x}",
        bdf >> 16,
        (bdf >> 8) & 0xff,
        (bdf >> 3) & 0x1f,
        bdf & 0x7
    )
}

/// The architecture as LLVM names it, "gfx942". amd-smi parses the digits after "gfx" as
/// hex, so they print back as hex. All ones or 0 means amd-smi couldn't read it.
pub(super) fn arch_name(gfx_version: u64) -> Option<String> {
    (gfx_version != u64::MAX && gfx_version != 0).then(|| format!("gfx{gfx_version:x}"))
}

/// A percent from amd-smi, or `None` for its "not available" marks.
pub(super) fn percent(v: u32) -> Option<f64> {
    (v != super::NA_PERCENT && v <= 100).then_some(v as f64)
}
