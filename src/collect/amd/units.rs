//! What Diescope measures on an MI300X (gfx942, 8 XCDs, SPX): the five units and the
//! diagnostics, by name and catalog kind. Other gfx942 parts (MI300A, MI325X) and other
//! partition modes have other counts and peaks, so they get no table. How each value
//! comes from the counters is in `calc`.

use crate::collect::catalog::{self, UnitKind};
use crate::collect::{Layout, UnitInfo};

mod calc;

pub(super) use calc::{sample_values, XCDS};
pub(crate) use calc::{values_over, COUNTERS};

/// What records call the chip source.
pub(crate) const CHIP_LABEL: &str = "rocprofiler-device";

/// One unit: display name, catalog kind and the note every report carries.
pub(crate) struct Unit {
    pub(crate) name: &'static str,
    pub(crate) kind: &'static UnitKind,
    pub(crate) note: &'static str,
}

/// What Matrix is on an MI300X, in place of the catalog's text for the key it shares with
/// NVIDIA's tensor unit.
const MATRIX_MEANING: &str =
    "The unit that runs matrix multiply-accumulate instructions: the MFMA matrix cores.";

/// Every unit, in sample order: the four read from the chip counters, then HBM, which
/// amd-smi reads.
pub(crate) const UNITS: &[Unit] = &[
    Unit {
        name: "Matrix",
        kind: &catalog::TENSOR,
        note: "Matrix: MFMA busy cycles, over 4 a CU a clock (one per SIMD).",
    },
    Unit {
        name: "Vector (FP32, int)",
        kind: &catalog::FP32,
        note:
            "Vector (FP32, int): every vector ALU instruction, float and integer, over 1.63 a CU \
               a clock, the rate scalar FP32 FMA issued on known work. Each instruction counts \
               once against that rate, so a packed FMA, which does two FMAs a lane, reads about \
               58% at its full rate. Its peak isn't confirmed yet.",
    },
    Unit {
        name: "L2",
        kind: &catalog::L2,
        note: "L2: requests from the vector caches at 64 bytes each, over 128 bytes a channel a \
               clock across 128 channels. Its peak isn't confirmed yet.",
    },
    Unit {
        name: "LDS",
        kind: &catalog::LDS,
        note: "LDS: active cycles without bank conflicts, over one a CU a clock.",
    },
    Unit {
        name: "HBM",
        kind: &catalog::DRAM,
        note: "HBM: the firmware's HBM bandwidth utilization, from amd-smi.",
    },
];

/// Diagnostics: name and definition. None is part of DIE-Util.
pub(crate) const DIAGNOSTICS: &[(&str, &str)] = &[
    (
        "GPU busy",
        "Share of clocks the graphics engine was busy (GRBM_GUI_ACTIVE over GRBM_COUNT). \
         Not part of DIE-Util.",
    ),
    (
        "CU busy",
        "Share of CU clocks with work on the CU (SQ_BUSY_CU_CYCLES over CUs times \
         clocks). Not part of DIE-Util.",
    ),
    (
        "FP32 instructions",
        "FP32 FMA, add, and multiply instructions per CU per clock, times 100: the float \
         part of the vector unit. Not part of DIE-Util.",
    ),
    (
        "DRAM (L2 to fabric)",
        "Bytes between L2 and the Infinity Fabric, from the TCC counters, as a share of \
         HBM3's 5.3 TB/s. It includes Infinity Cache hits. Not part of DIE-Util.",
    ),
    (
        "Clock vs rated",
        "The live clock per XCD as a share of the rated 2,100 MHz. Not part of DIE-Util.",
    ),
];

/// MI300X's PCI device IDs: the physical GPU and its SR-IOV virtual function.
pub(crate) const DEVICE_IDS: &[u64] = &[0x74a1, 0x74b5];

/// Whether there's a table for this GPU: gfx942, named an MI300X by amd-smi ("AMD
/// Instinct MI300X", or "... MI300X VF" in a VM).
pub(crate) fn has_table(arch: Option<&str>, name: &str) -> bool {
    arch == Some(TABLE_KEY) && name.contains("MI300X")
}

/// The key `gpu.unit_table` carries for a GPU with a table.
pub(crate) fn table_key(arch: Option<&str>, name: &str) -> Option<String> {
    has_table(arch, name).then(|| TABLE_KEY.to_string())
}

/// The table's key: the gfx target its GPUs report.
const TABLE_KEY: &str = "gfx942";

/// The layout of a GPU, or an empty one without a table.
pub(crate) fn layout_for(arch: Option<&str>, name: &str) -> Layout {
    let table = has_table(arch, name);
    let units = UNITS.iter().filter(|_| table);
    let diagnostics = DIAGNOSTICS.iter().filter(|_| table);
    Layout {
        chip_units: units.clone().map(|u| u.name).collect(),
        unit_slugs: units.clone().map(|u| u.kind.slug).collect(),
        engines: Vec::new(),
        diagnostics: diagnostics.clone().map(|d| d.0).collect(),
        diagnostic_definitions: diagnostics.map(|d| d.1).collect(),
        unit_info: units
            .map(|u| UnitInfo {
                recipe: None,
                note: Some(u.note),
                meaning: (u.kind.slug == catalog::TENSOR.slug).then_some(MATRIX_MEANING),
            })
            .collect(),
        diagnostic_recipes: Vec::new(),
        counts: Vec::new(),
    }
}

/// The report's note on where the HBM unit's readings come from.
pub(crate) fn hbm_note(source: super::smi::HbmSource, smi_version: &str) -> String {
    use super::smi::HbmSource;
    match source {
        HbmSource::Accumulator => "HBM source: amd-smi mem_activity_acc".into(),
        HbmSource::Umc => "HBM source: amd-smi umc_activity; accumulator: unreadable".into(),
        HbmSource::UmcUntested => format!(
            "HBM source: amd-smi umc_activity; this amd-smi is {smi_version} and its metrics \
             layout is recorded on 26.2 only"
        ),
    }
}

/// The shortest sampling interval: the firmware's HBM accumulator ticks every 1 ms, so a
/// shorter sample holds too few ticks for a stable mean.
const MIN_INTERVAL_MS: u64 = 10;

/// Refuses an interval under `MIN_INTERVAL_MS`.
pub(crate) fn check_interval(interval_ms: u64) -> Result<(), String> {
    if interval_ms < MIN_INTERVAL_MS {
        return Err(format!(
            "--interval-ms needs at least {MIN_INTERVAL_MS} on AMD, got {interval_ms}"
        ));
    }
    Ok(())
}

#[cfg(test)]
pub(super) mod tests;
