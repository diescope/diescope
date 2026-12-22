//! The AMD parts `run` has a unit table for, one row each.

pub(crate) struct Chip {
    pub(crate) target: &'static str,
    /// What amd-smi's name for the part contains.
    pub(crate) name: &'static str,
    /// The physical GPU and its SR-IOV virtual function.
    pub(crate) device_ids: &'static [u64],
    /// Another count is another chip or a partition mode.
    pub(crate) xcds: f64,
    pub(crate) l2_channels: f64,
    /// Instructions per CU per clock scalar `v_fma_f32` issued on known work.
    pub(crate) vector_rate: f64,
    pub(crate) hbm_bytes_per_s: f64,
    pub(crate) rated_clock_hz: f64,
    /// Matrix's documented peak: FP16 FLOPs a CU a clock (CDNA3 white paper).
    pub(crate) matrix_flops: f64,
    /// LDS's peak: bytes a CU a clock, rocprof-compute's figure.
    pub(crate) lds_bytes: f64,
}

pub(crate) const MI300X: Chip = Chip {
    target: "gfx942",
    name: "MI300X",
    device_ids: &[0x74a1, 0x74b5],
    xcds: 8.0,
    l2_channels: 128.0,
    vector_rate: 1.63,
    hbm_bytes_per_s: 5.3e12,
    rated_clock_hz: 2.1e9,
    matrix_flops: 2048.0,
    lds_bytes: 128.0,
};
pub(crate) const CHIPS: &[Chip] = &[MI300X];

/// The row for a GPU, by its gfx target and amd-smi name ("AMD Instinct MI300X", or
/// "... MI300X VF" in a VM).
pub(crate) fn find(arch: Option<&str>, name: &str) -> Option<&'static Chip> {
    CHIPS
        .iter()
        .find(|c| arch == Some(c.target) && name.contains(c.name))
}
