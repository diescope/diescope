//! The AMD parts `run` has a unit table for, one row each.

pub(crate) struct Chip {
    pub(crate) target: &'static str,
    /// What the GPU's name contains; the device sets it when the driver's doesn't.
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
    /// Report the row's name even when the driver's contains it.
    pub(crate) own_name: bool,
    /// The Vector and L2 notes, and two diagnostics' definitions, in reports.
    pub(crate) vector_note: &'static str,
    pub(crate) l2_note: &'static str,
    pub(crate) dram_text: &'static str,
    pub(crate) clock_text: &'static str,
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
    own_name: false,
    vector_note:
        "Vector (FP32, int): every vector ALU instruction, float and integer, over 1.63 a CU \
         a clock, the rate scalar FP32 FMA issued on known work. Each instruction counts \
         once against that rate, so a packed FMA, which does two FMAs a lane, reads about \
         58% at its full rate. Its peak isn't confirmed yet.",
    l2_note: "L2: vector cache reads at 128 bytes and writes at 64, over 128 bytes a channel a \
              clock across 128 channels. Its peak isn't confirmed yet.",
    dram_text: "Bytes between L2 and the Infinity Fabric, from the TCC counters, as a share of \
                HBM3's 5.3 TB/s. It includes Infinity Cache hits. Not part of DIE-Util.",
    clock_text: "The live clock per XCD as a share of the rated 2,100 MHz. Not part of DIE-Util.",
};

/// IDs: AMD's ID lists (0x74a5 physical; 0x74b9 virtual, also read on a box). HBM: AMD's
/// MI325X product page. XCDs, L2 channels and clock: read on a box, the MI300X's values.
pub(crate) const MI325X: Chip = Chip {
    name: "MI325X",
    device_ids: &[0x74a5, 0x74b9],
    hbm_bytes_per_s: 6e12,
    dram_text: "Bytes between L2 and the Infinity Fabric, from the TCC counters, as a share of \
                HBM3E's 6 TB/s. It includes Infinity Cache hits. Not part of DIE-Util.",
    ..MI300X
};

/// Matrix 4, LDS 1 a CU a clock: AMD rocprof-compute gfx950 MFMA, LDS Utilization.
/// Vector, L2 read 128 B: MI355X, 2026-12-22, 3 runs, 1.8848-1.8867, 128.0000.
/// HBM: AMD MI355X page. Calibrate only: 2.5 PF; CDNA 4 LDS, ~250 B measured.
pub(crate) const MI355X: Chip = Chip {
    target: "gfx950",
    name: "MI355X",
    device_ids: &[0x75a3, 0x75b3],
    vector_rate: 1.885,
    hbm_bytes_per_s: 8e12,
    rated_clock_hz: 2.4e9,
    matrix_flops: 4096.0,
    lds_bytes: 256.0,
    own_name: true,
    vector_note:
        "Vector (FP32, int): every vector ALU instruction, float and integer, over 1.885 a CU \
         a clock, the rate scalar FP32 FMA issued on known work. Each instruction counts \
         once against that rate. Its peak isn't confirmed yet.",
    dram_text: "Bytes between L2 and the Infinity Fabric, from the TCC counters, as a share of \
                HBM3E's 8 TB/s. It includes Infinity Cache hits. Not part of DIE-Util.",
    clock_text: "The live clock per XCD as a share of the rated 2,400 MHz. Not part of DIE-Util.",
    ..MI300X
};

pub(crate) const CHIPS: &[Chip] = &[MI300X, MI325X, MI355X];

/// The row that lists a PCI device ID.
pub(crate) fn by_id(device_id: u64) -> Option<&'static Chip> {
    CHIPS.iter().find(|c| c.device_ids.contains(&device_id))
}

/// The row for a GPU, by its gfx target and device name; see `by_id`.
pub(crate) fn find(arch: Option<&str>, name: &str) -> Option<&'static Chip> {
    CHIPS
        .iter()
        .find(|c| arch == Some(c.target) && name.contains(c.name))
}
