//! What Diescope measures on NVIDIA GPUs, and which CUPTI counters measure it.

use crate::collect::catalog::{self, UnitKind};
use crate::collect::plan::Plan;
use crate::collect::{Count, Layout, Recipe, UnitInfo};

/// Units whose throughput sets DIE-Util, in sample order. Each architecture's table says
/// how it measures them (`TABLES`); a table's units, diagnostics, and counts fit in a
/// single PM sampling pass. Adding issue-slot use would need a second pass.
/// Each with what it is in the unit catalog.
pub(crate) const UNITS: &[(&str, &UnitKind)] = &[
    ("Tensor", &catalog::TENSOR),
    ("FP32", &catalog::FP32),
    ("Int/logic", &catalog::INT_LOGIC),
    ("Load/store", &catalog::LOAD_STORE),
    ("L1", &catalog::L1),
    ("L2", &catalog::L2),
    ("DRAM", &catalog::DRAM),
];

/// Fixed-function video engines, read through NVML. The SM counters can't see them, and
/// a saturated encoder leaves the SMs idle.
const VIDEO_UNITS: &[(&str, &UnitKind)] = &[
    ("Video encode", &catalog::VIDEO_ENCODE),
    ("Video decode", &catalog::VIDEO_DECODE),
];

/// The video engines' names, in order.
fn video_names() -> Vec<&'static str> {
    VIDEO_UNITS.iter().map(|(n, _)| *n).collect()
}

/// How each video engine is read, in `VIDEO_UNITS` order: NVML's utilization fields.
const VIDEO_INFO: &[UnitInfo] = &[
    UnitInfo {
        recipe: Some(Recipe::Device {
            tool: "nvml",
            field: "encoder_utilization",
        }),
        note: None,
        meaning: None,
    },
    UnitInfo {
        recipe: Some(Recipe::Device {
            tool: "nvml",
            field: "decoder_utilization",
        }),
        note: None,
        meaning: None,
    },
];

/// Shown for diagnosis only. Neither says how much work the die is doing.
pub(crate) const DIAGNOSTICS: &[(&str, &str)] = &[
    (
        "SM active",
        "sm__cycles_active.avg.pct_of_peak_sustained_elapsed",
    ),
    (
        "Occupancy",
        "sm__warps_active_realtime.avg.pct_of_peak_sustained_elapsed",
    ),
];

/// What each diagnostic means, in `DIAGNOSTICS` order, for reports.
const DIAGNOSTIC_DEFINITIONS: &[&str] = &[
    "Share of elapsed cycles an SM had at least one warp active, averaged over SMs. Not part of DIE-Util.",
    "Active warps as a share of the most an SM can hold, averaged over SMs. Not part of DIE-Util.",
];

/// Diagnostics the split-pipe architectures add (Ampere's `GA10x`, Ada, Hopper, Blackwell):
/// the FMA pipe's two halves, whose relation to FP32 the FP32 unit's note gives, and DRAM
/// throughput. Name, metric, and definition.
const MORE_DIAGNOSTICS: &[(&str, &str, &str)] = &[
    (
        "FMA heavy",
        "sm__inst_executed_pipe_fmaheavy_realtime.avg.pct_of_peak_sustained_elapsed",
        "Instructions issued to the FMA pipe's heavy half, which runs FP32, fp16, and \
         integer multiply-add, as a share of its peak. On GB205 it also counted \
         back-to-back integer and logic instructions. Not part of DIE-Util.",
    ),
    (
        "FMA lite",
        "sm__inst_executed_pipe_fmalite_realtime.avg.pct_of_peak_sustained_elapsed",
        "Instructions issued to the FMA pipe's lite half, which runs FP32 and fp16, as a \
         share of its peak. Not part of DIE-Util.",
    ),
    DRAM_THROUGHPUT,
];

/// Raw counts every table but Turing's samples beside the percentages: DRAM bytes, for
/// the DRAM rate.
const COUNTS: &[Count] = &[Count {
    unit: "dram",
    recipe: Recipe::Count {
        metric: "dram__bytes.sum",
        quantity: "bytes",
    },
}];

/// A count calibrate reads beside a table: the unit it is for, its metric, and what it counts.
const fn calibrate_count(
    unit: &'static str,
    metric: &'static str,
    quantity: &'static str,
) -> Count {
    Count {
        unit,
        recipe: Recipe::Count { metric, quantity },
    }
}

/// What the calibrate pass adds beside a table (`UnitTable::calibrate_counts`): the `.sum`
/// count and the `.sum.peak_sustained_elapsed` of Load/store, L1, L2 and Tensor, and the
/// elapsed cycles of the SMs and the L2 slices, so a record says what peak each counter
/// was a share of. The Tensor pair is the second version's on Ada.
const fn calibrate_counts_with(tensor: [&'static str; 2]) -> [Count; 10] {
    [
        calibrate_count(
            "load_store",
            "sm__inst_executed_pipe_lsu.sum",
            "warp instructions",
        ),
        calibrate_count(
            "load_store",
            "sm__inst_executed_pipe_lsu.sum.peak_sustained_elapsed",
            "warp instructions",
        ),
        calibrate_count("l1", "l1tex__data_pipe_lsu_wavefronts.sum", "wavefronts"),
        calibrate_count(
            "l1",
            "l1tex__data_pipe_lsu_wavefronts.sum.peak_sustained_elapsed",
            "wavefronts",
        ),
        calibrate_count("l2", "lts__t_sectors.sum", "sectors"),
        calibrate_count("l2", "lts__t_sectors.sum.peak_sustained_elapsed", "sectors"),
        calibrate_count("tensor", tensor[0], "cycles"),
        calibrate_count("tensor", tensor[1], "cycles"),
        calibrate_count("sm", "sm__cycles_elapsed.sum", "cycles"),
        calibrate_count("lts", "lts__cycles_elapsed.sum", "cycles"),
    ]
}

const CALIBRATE_COUNTS: [Count; 10] = calibrate_counts_with([
    "sm__pipe_tensor_cycles_active_realtime.sum",
    "sm__pipe_tensor_cycles_active_realtime.sum.peak_sustained_elapsed",
]);
/// GA100's and GH100's: L2's sectors are the SMs' (`L2_GA100`, `L2_GH100`), with
/// the plain count beside them, so a record shows what crossed between partitions.
const CALIBRATE_COUNTS_GA100: [Count; 11] = [
    calibrate_count(
        "load_store",
        "sm__inst_executed_pipe_lsu.sum",
        "warp instructions",
    ),
    calibrate_count(
        "load_store",
        "sm__inst_executed_pipe_lsu.sum.peak_sustained_elapsed",
        "warp instructions",
    ),
    calibrate_count("l1", "l1tex__data_pipe_lsu_wavefronts.sum", "wavefronts"),
    calibrate_count(
        "l1",
        "l1tex__data_pipe_lsu_wavefronts.sum.peak_sustained_elapsed",
        "wavefronts",
    ),
    calibrate_count("l2", "lts__t_sectors_srcunit_tex.sum", "sectors"),
    calibrate_count(
        "l2",
        "lts__t_sectors_srcunit_tex.sum.peak_sustained_elapsed",
        "sectors",
    ),
    calibrate_count("l2", "lts__t_sectors.sum", "sectors"),
    calibrate_count(
        "tensor",
        "sm__pipe_tensor_cycles_active_realtime.sum",
        "cycles",
    ),
    calibrate_count(
        "tensor",
        "sm__pipe_tensor_cycles_active_realtime.sum.peak_sustained_elapsed",
        "cycles",
    ),
    calibrate_count("sm", "sm__cycles_elapsed.sum", "cycles"),
    calibrate_count("lts", "lts__cycles_elapsed.sum", "cycles"),
];
const CALIBRATE_COUNTS_ADA: [Count; 10] = calibrate_counts_with([
    "sm__pipe_tensor_cycles_active_realtime_v2.sum",
    "sm__pipe_tensor_cycles_active_realtime_v2.sum.peak_sustained_elapsed",
]);

/// DRAM throughput, the higher of DRAM active cycles and bytes moved: how busy DRAM is,
/// rather than the bytes it moved.
const DRAM_THROUGHPUT: (&str, &str, &str) = (
    "DRAM throughput",
    "dram__throughput.avg.pct_of_peak_sustained_elapsed",
    "The higher of DRAM active cycles and bytes moved, each as a share of peak: how \
     busy DRAM is, rather than the bytes it moved. Not part of DIE-Util.",
);

/// The datacenter chips' links, as diagnostics: bytes over NVLink each way, and PCIe
/// throughput, each as a share of peak. They fit one pass beside the table on GA100 and
/// GH100.
const NVLINK_RX: (&str, &str, &str) = (
    "NVLink receive",
    "nvlrx__bytes.sum.pct_of_peak_sustained_elapsed",
    "Bytes received over NVLink, as a share of peak. Not part of DIE-Util.",
);
const NVLINK_TX: (&str, &str, &str) = (
    "NVLink transmit",
    "nvltx__bytes.sum.pct_of_peak_sustained_elapsed",
    "Bytes sent over NVLink, as a share of peak. Not part of DIE-Util.",
);
const PCIE: (&str, &str, &str) = (
    "PCIe throughput",
    "pcie__throughput.avg.pct_of_peak_sustained_elapsed",
    "PCIe throughput, as a share of peak. Not part of DIE-Util.",
);

/// Hopper's diagnostics: the split-pipe ones, then the links. GH200's link to its Grace
/// CPU is NVLink-C2C, which these counters may not see.
const HOPPER_DIAGNOSTICS: &[(&str, &str, &str)] = &[
    MORE_DIAGNOSTICS[0],
    MORE_DIAGNOSTICS[1],
    MORE_DIAGNOSTICS[2],
    NVLINK_RX,
    NVLINK_TX,
    PCIE,
];

/// GA100's: no FMA halves, so DRAM throughput, then the links.
const GA100_DIAGNOSTICS: &[(&str, &str, &str)] = &[DRAM_THROUGHPUT, NVLINK_RX, NVLINK_TX, PCIE];

/// What records call the chip source (`measurement.chip_source`).
pub(crate) const CHIP_LABEL: &str = "cupti-pm";

/// One unit as an architecture measures it.
#[derive(Debug)]
pub(crate) struct Unit {
    /// What the unit is in the catalog, which gives its key in reports.
    pub(crate) kind: &'static UnitKind,
    /// Shown in reports: the `UNITS` name, unless the unit measures something wider.
    pub(crate) name: &'static str,
    pub(crate) recipe: Recipe,
    /// What a reader needs to know about how this architecture measures the unit,
    /// starting with its name. `None` when the metric is the unit's plain counter.
    pub(crate) note: Option<&'static str>,
}

/// One architecture's way of filling a sample: a unit per `UNITS` entry, a metric per
/// `DIAGNOSTICS` entry, its own diagnostics, and its counts, each the closest equivalent
/// PM sampling offers there. Together they fit one PM sampling pass on every chip listed,
/// which PM sampling requires.
#[derive(Debug)]
pub(crate) struct UnitTable {
    /// As NVML names the architecture.
    pub(crate) arch: &'static str,
    /// The table's own name: `arch`, or more where one architecture has two tables. `run`
    /// hands it to the sampler.
    pub(crate) key: &'static str,
    /// The CUDA compute capabilities this table is for, where `arch` has another table
    /// for the rest. Empty: the architecture's general table.
    pub(crate) compute: &'static [(u32, u32)],
    /// CUPTI chip names the table is checked on.
    pub(crate) chips: &'static [&'static str],
    pub(crate) units: &'static [Unit],
    /// A metric per `DIAGNOSTICS` entry.
    pub(crate) diagnostics: &'static [&'static str],
    /// Diagnostics this architecture adds after those: name, metric, and definition.
    pub(crate) more_diagnostics: &'static [(&'static str, &'static str, &'static str)],
    /// Raw counts, after the diagnostics in each sample.
    pub(crate) counts: &'static [Count],
}

const fn same(kind: &'static UnitKind, name: &'static str, metric: &'static str) -> Unit {
    Unit {
        kind,
        name,
        recipe: Recipe::Metric(metric),
        note: None,
    }
}

const TENSOR: Unit = same(
    &catalog::TENSOR,
    "Tensor",
    "sm__pipe_tensor_cycles_active_realtime.avg.pct_of_peak_sustained_elapsed",
);
const ALU: Unit = same(
    &catalog::INT_LOGIC,
    "Int/logic",
    "sm__inst_executed_pipe_alu_realtime.avg.pct_of_peak_sustained_elapsed",
);
const LSU: Unit = same(
    &catalog::LOAD_STORE,
    "Load/store",
    "sm__inst_executed_pipe_lsu.avg.pct_of_peak_sustained_elapsed",
);
/// The SM's L1 data path: wavefronts through the LSU data pipe, for shared memory and for
/// loads and stores that go through L1. On GA102, 64- and 128-bit loads reach its peak, and
/// it reads what Nsight Compute's L1/TEX throughput reads when the data path is the limit.
/// Under 32-bit loads the pipe that issues them, Load/store, fills first.
const L1_WAVEFRONTS: &str = "l1tex__data_pipe_lsu_wavefronts.avg.pct_of_peak_sustained_elapsed";
const L1: Unit = same(&catalog::L1, "L1", L1_WAVEFRONTS);
const L2: Unit = same(
    &catalog::L2,
    "L2",
    "lts__t_sectors.avg.pct_of_peak_sustained_elapsed",
);
/// GB100's L2: the sectors the SMs sent, as a share of the slices' peak.
const L2_GB100: Unit = Unit {
    kind: &catalog::L2,
    name: "L2",
    recipe: Recipe::Metric("lts__t_sectors_srcunit_tex.avg.pct_of_peak_sustained_elapsed"),
    note: Some("L2: sectors sent to L2 by the SMs, as a share of the slices' peak."),
};
const DIAG: &[&str] = &[
    "sm__cycles_active.avg.pct_of_peak_sustained_elapsed",
    "sm__warps_active_realtime.avg.pct_of_peak_sustained_elapsed",
];

/// DRAM bytes moved as a share of peak bandwidth. Even fully DRAM-bound work reads below
/// 100% in bytes, because DRAM has unavoidable overhead.
const DRAM: Unit = same(
    &catalog::DRAM,
    "DRAM",
    "dram__bytes.sum.pct_of_peak_sustained_elapsed",
);

/// FP32 as the whole FMA pipe, on Blackwell and GA100: instructions issued as a share of
/// the pipe's peak.
const FMA_PIPE: Recipe =
    Recipe::Metric("sm__inst_executed_pipe_fma_realtime.avg.pct_of_peak_sustained_elapsed");
const FP32_FMA_PIPE: Unit = Unit {
    kind: &catalog::FP32,
    name: "FP32",
    recipe: FMA_PIPE,
    note: Some(
        "FP32: the FMA pipe (FP32, fp16, integer multiply-add), instructions issued as a \
         share of the whole pipe's peak. Integer multiply-add runs on the heavy half alone, \
         so code that does only that reads 50% while the heavy half is full; the FMA heavy \
         and FMA lite diagnostics show each half.",
    ),
};

/// FP32 as the mean of the FMA pipe's two halves, on Ampere's `GA10x`, Ada, and Hopper:
/// the whole pipe's counter has no realtime form that PM sampling takes there, and its
/// plain form takes a second pass beside the table.
const FP32_FMA_HALVES: Unit = Unit {
    kind: &catalog::FP32,
    name: "FP32",
    recipe: Recipe::MeanOf(
        "sm__inst_executed_pipe_fmaheavy_realtime.avg.pct_of_peak_sustained_elapsed",
        "sm__inst_executed_pipe_fmalite_realtime.avg.pct_of_peak_sustained_elapsed",
    ),
    note: Some(
        "FP32: the FMA pipe (FP32, fp16, integer multiply-add), the mean of its two halves' \
         instructions issued, each as a share of its half's peak. Integer multiply-add runs \
         on the heavy half alone, so code that does only that reads 50% while the heavy half \
         is full. If back-to-back integer and logic instructions also count on the heavy \
         half, as they did on GB205, this mean counts them at half weight. The FMA heavy and \
         FMA lite diagnostics show each half.",
    ),
};

/// GA100's FP32: its FMA pipe isn't split in halves, and the whole pipe's counter fits
/// one pass.
const FP32_GA100: Unit = Unit {
    kind: &catalog::FP32,
    name: "FP32",
    recipe: FMA_PIPE,
    note: Some(
        "FP32: instructions issued to the FMA pipe, as a share of its peak. GA100's FMA pipe \
         isn't split into heavy and lite halves, so there are no FMA heavy and FMA lite \
         diagnostics.",
    ),
};

/// Every architecture with a table.
pub(crate) const TABLES: &[UnitTable] = &[
    // TU116 and TU117 (GTX 16 series) have no tensor cores, so the shared pipe there is
    // fp16 only and can't stand in for Tensor. They get no table until a chip unit can
    // be marked unavailable.
    UnitTable {
        arch: "Turing",
        key: "Turing",
        compute: &[],
        chips: &["TU102", "TU104", "TU106"],
        units: &[
            Unit {
                kind: &catalog::TENSOR,
                name: "Tensor+FP16",
                recipe: Recipe::Metric(
                    "sm__pipe_shared_cycles_active_realtime.avg.pct_of_peak_sustained_elapsed",
                ),
                note: Some(
                    "Tensor+FP16 is the pipe tensor cores share with fp16 math, so it reads \
                     higher than tensor work alone whenever fp16 math runs. On Ampere and \
                     later, fp16 math counts as FP32 instead. Turing's tensor-only counter \
                     takes two passes alone and three with the rest.",
                ),
            },
            Unit {
                kind: &catalog::FP32,
                name: "FP32",
                recipe: Recipe::Metric(
                    "sm__inst_executed_pipe_fma_realtime.avg.pct_of_peak_sustained_elapsed",
                ),
                note: Some(
                    "FP32 is FMA pipe instructions issued, not cycles active: the cycles \
                     counter doesn't fit one pass with the rest. The FMA pipe also runs \
                     integer multiply.",
                ),
            },
            ALU,
            LSU,
            // Every load and store tried on a T4 (TU104) topped out at half the wavefront
            // counter's peak while Nsight Compute's L1/TEX throughput read about 100%: the
            // data path returns 64 bytes a cycle there, half what the counter's peak holds.
            Unit {
                kind: &catalog::L1,
                name: "L1",
                recipe: Recipe::Scaled {
                    metric: L1_WAVEFRONTS,
                    factor: 2.0,
                },
                note: Some(
                    "L1: the LSU data pipe's wavefronts, doubled. Turing's L1 returns half \
                     the bytes a cycle the counter's peak assumes, so the counter tops out \
                     at 50%, and twice it is the share of what L1 can move.",
                ),
            },
            L2,
            // Neither counter that gives DRAM as a percent of peak fits one pass with the
            // rest on Turing (TU104), but the two raw byte counters do, so Diescope works
            // the share out itself. The framebuffer partition throughput counters, which
            // fit, read half the share the bytes give on a T4's stream copy (their peak
            // looks to be twice the memory's), so they aren't used.
            Unit {
                kind: &catalog::DRAM,
                name: "DRAM",
                recipe: Recipe::BytesOverPeak {
                    read: "dram__bytes_read.sum",
                    write: "dram__bytes_write.sum",
                },
                note: Some(
                    "DRAM: bytes read plus bytes written as a share of the peak memory \
                     bandwidth, worked out from NVML's memory bus width and highest memory \
                     clock. Turing's counter that gives a percent of peak doesn't fit one \
                     pass with the rest.",
                ),
            },
        ],
        diagnostics: DIAG,
        more_diagnostics: &[],
        counts: &[],
    },
    UnitTable {
        arch: "Ampere",
        key: "Ampere",
        compute: &[],
        chips: &["GA102", "GA103", "GA104", "GA106", "GA107"],
        units: &[TENSOR, FP32_FMA_HALVES, ALU, LSU, L1, L2, DRAM],
        diagnostics: DIAG,
        more_diagnostics: MORE_DIAGNOSTICS,
        counts: COUNTS,
    },
    UnitTable {
        arch: "Ada",
        key: "Ada",
        compute: &[],
        chips: &["AD102", "AD103", "AD104", "AD106", "AD107"],
        units: &[
            Unit {
                kind: &catalog::TENSOR,
                name: "Tensor",
                recipe: Recipe::Metric(
                    "sm__pipe_tensor_cycles_active_realtime_v2.avg.pct_of_peak_sustained_elapsed",
                ),
                note: Some(
                    "Tensor uses the second version of the tensor cycles counter, since CUPTI \
                     marks the first deprecated on Ada.",
                ),
            },
            FP32_FMA_HALVES,
            ALU,
            LSU,
            L1,
            L2,
            DRAM,
        ],
        diagnostics: DIAG,
        more_diagnostics: MORE_DIAGNOSTICS,
        counts: COUNTS,
    },
    UnitTable {
        arch: "Blackwell",
        key: "Blackwell",
        compute: &[],
        chips: &["GB202", "GB203", "GB205", "GB206", "GB207"],
        units: &[TENSOR, FP32_FMA_PIPE, ALU, LSU, L1, L2, DRAM],
        diagnostics: DIAG,
        more_diagnostics: MORE_DIAGNOSTICS,
        counts: COUNTS,
    },
    // GA100 (A100): Ampere to NVML, but compute capability 8.0 and no FMA halves, so
    // its own table.
    UnitTable {
        arch: "Ampere",
        key: "Ampere GA100",
        compute: &[(8, 0)],
        chips: &["GA100"],
        units: &[TENSOR, FP32_GA100, ALU, LSU, L1, L2, DRAM],
        diagnostics: DIAG,
        more_diagnostics: GA100_DIAGNOSTICS,
        counts: COUNTS,
    },
    // Hopper (H100, and GH200's GPU). The whole pipe's realtime counter isn't valid for
    // PM sampling there, so FP32 is the halves' mean, as on Ampere's GA10x and Ada.
    UnitTable {
        arch: "Hopper",
        key: "Hopper",
        compute: &[],
        chips: &["GH100"],
        units: &[TENSOR, FP32_FMA_HALVES, ALU, LSU, L1, L2, DRAM],
        diagnostics: DIAG,
        more_diagnostics: HOPPER_DIAGNOSTICS,
        counts: COUNTS,
    },
    // Compute 10.3 (B300) is inferred from GB110's range.
    UnitTable {
        arch: "Blackwell",
        key: "Blackwell GB100",
        compute: &[(10, 0), (10, 3)],
        chips: &["GB100", "GB102", "GB110", "GB112"],
        units: &[TENSOR, FP32_FMA_HALVES, ALU, LSU, L1, L2_GB100, DRAM],
        diagnostics: DIAG,
        more_diagnostics: HOPPER_DIAGNOSTICS,
        counts: COUNTS,
    },
];

/// The CUPTI metric a recipe reads, for a recipe with one.
#[cfg(test)]
fn metric(r: &Recipe) -> Option<&'static str> {
    match *r {
        Recipe::Metric(m) | Recipe::Scaled { metric: m, .. } | Recipe::Count { metric: m, .. } => {
            Some(m)
        }
        Recipe::MeanOf(..)
        | Recipe::SumOf(..)
        | Recipe::BytesOverPeak { .. }
        | Recipe::GibPerSecOverPeak { .. }
        | Recipe::Device { .. } => None,
    }
}

impl UnitTable {
    /// The CUPTI metrics to sample, each once, in the order a raw sample holds them.
    #[cfg(test)]
    pub(crate) fn metrics(&self) -> Vec<&'static str> {
        self.plan(Some(1e12)).unwrap().metrics().to_vec()
    }

    /// Unit names in layout order.
    pub(crate) fn names(&self) -> Vec<&'static str> {
        self.units.iter().map(|u| u.name).collect()
    }

    /// Diagnostic names in layout order: `DIAGNOSTICS`, then this architecture's own.
    pub(crate) fn diagnostic_names(&self) -> Vec<&'static str> {
        DIAGNOSTICS
            .iter()
            .map(|(n, _)| *n)
            .chain(self.more_diagnostics.iter().map(|(n, _, _)| *n))
            .collect()
    }

    /// Each diagnostic's metric, in layout order.
    fn diagnostic_metrics(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.diagnostics
            .iter()
            .copied()
            .chain(self.more_diagnostics.iter().map(|(_, m, _)| *m))
    }

    /// The sample layout of a GPU this table measures, with how each value is read.
    pub(crate) fn layout(&self) -> Layout {
        Layout {
            chip_units: self.names(),
            unit_slugs: (self.units.iter().map(|u| u.kind))
                .chain(VIDEO_UNITS.iter().map(|(_, k)| *k))
                .map(|k| k.slug)
                .collect(),
            engines: video_names(),
            diagnostics: self.diagnostic_names(),
            diagnostic_definitions: DIAGNOSTIC_DEFINITIONS
                .iter()
                .copied()
                .chain(self.more_diagnostics.iter().map(|(_, _, d)| *d))
                .collect(),
            unit_info: self
                .units
                .iter()
                .map(|u| UnitInfo {
                    recipe: Some(u.recipe),
                    note: u.note,
                    meaning: None,
                })
                .chain(VIDEO_INFO.iter().copied())
                .collect(),
            diagnostic_recipes: self.diagnostic_metrics().map(Recipe::Metric).collect(),
            counts: self.counts.to_vec(),
        }
    }

    /// The plan, for a GPU whose memory moves at most `memory_peak` bytes per second. A
    /// table with a unit read as traffic needs it, or this is an error saying so.
    #[cfg(test)]
    pub(crate) fn plan(&self, memory_peak: Option<f64>) -> Result<Plan, String> {
        self.plan_with(memory_peak, &[])
    }

    /// `plan`, with `extra` counts after the table's own.
    pub(crate) fn plan_with(
        &self,
        memory_peak: Option<f64>,
        extra: &[Count],
    ) -> Result<Plan, String> {
        let units: Vec<(&str, Recipe)> = self.units.iter().map(|u| (u.name, u.recipe)).collect();
        let diagnostics: Vec<(&str, Recipe)> = (self.diagnostic_names().into_iter())
            .zip(self.diagnostic_metrics().map(Recipe::Metric))
            .collect();
        let counts: Vec<Count> = self.counts.iter().chain(extra).copied().collect();
        Plan::new(&units, &diagnostics, &counts, memory_peak)
    }

    /// The names of the Tensor count and its peak among `calibrate_counts`: the family
    /// the table collects them under.
    pub(crate) fn tensor_counts(&self) -> [&'static str; 2] {
        let mut names = (self.calibrate_counts().iter())
            .filter(|c| c.unit == "tensor")
            .filter_map(|c| match c.recipe {
                Recipe::Count { metric, .. } => Some(metric),
                _ => None,
            });
        [names.next().unwrap_or(""), names.next().unwrap_or("")]
    }

    /// The counts the calibrate pass adds to this table's: the sectors the SMs sent where
    /// calibrate judges L2 on them (GA100, Hopper, GB100), and the second version's Tensor
    /// pair on Ada.
    pub(crate) fn calibrate_counts(&self) -> &'static [Count] {
        let v2 = self.units.iter().any(|u| {
            matches!(u.recipe, Recipe::Metric(m) if m.contains("tensor_cycles_active_realtime_v2"))
        });
        if matches!(self.key, "Ampere GA100" | "Hopper" | "Blackwell GB100") {
            &CALIBRATE_COUNTS_GA100
        } else if v2 {
            &CALIBRATE_COUNTS_ADA
        } else {
            &CALIBRATE_COUNTS
        }
    }

    /// Diagnostics, as (name, metric), whose metric no unit or count reads. Only these may
    /// be left out on a device that can't count them; anything else the counters can't
    /// open fails the open, as a missing unit must.
    pub(crate) fn optional_diagnostics(&self) -> Vec<(&'static str, &'static str)> {
        let units: Vec<(&str, Recipe)> = self.units.iter().map(|u| (u.name, u.recipe)).collect();
        // Only the metrics matter here, so any peak will do.
        let needed = Plan::new(&units, &[], self.counts, Some(1.0))
            .unwrap_or_else(|e| panic!("{}: {e}", self.arch));
        (self.diagnostic_names().into_iter())
            .zip(self.diagnostic_metrics())
            .filter(|(_, m)| !needed.metrics().contains(m))
            .collect()
    }
}

/// The table for CUPTI chip name `chip`. Without one, an error saying which chips have
/// tables.
pub(crate) fn table_for(chip: &str) -> anyhow::Result<&'static UnitTable> {
    if let Some(t) = TABLES.iter().find(|t| t.chips.contains(&chip)) {
        return Ok(t);
    }
    let known: Vec<String> = TABLES
        .iter()
        .map(|t| format!("{} ({})", t.arch, t.chips.join(", ")))
        .collect();
    anyhow::bail!(
        "Diescope has no unit counters for the {chip} chip yet; it has them for {}",
        known.join("; ")
    )
}

/// The base layout: `UNITS` and `DIAGNOSTICS`, with nothing an architecture adds and no
/// recipes. For a GPU whose architecture NVML doesn't name.
pub(crate) fn layout() -> Layout {
    Layout {
        chip_units: UNITS.iter().map(|(n, _)| *n).collect(),
        unit_slugs: UNITS
            .iter()
            .chain(VIDEO_UNITS)
            .map(|(_, k)| k.slug)
            .collect(),
        engines: video_names(),
        diagnostics: DIAGNOSTICS.iter().map(|(n, _)| *n).collect(),
        diagnostic_definitions: DIAGNOSTIC_DEFINITIONS.to_vec(),
        unit_info: Vec::new(),
        diagnostic_recipes: Vec::new(),
        counts: Vec::new(),
    }
}

/// The table key for a GPU NVML calls `arch`, of compute capability `cc`: the table made
/// for that compute capability, or else the architecture's general one. `None` when the
/// architecture has no table.
pub(crate) fn key_for(arch: Option<&str>, cc: Option<(u32, u32)>) -> Option<&'static str> {
    let of_arch = || TABLES.iter().filter(move |t| Some(t.arch) == arch);
    of_arch()
        .find(|t| cc.is_some_and(|c| t.compute.contains(&c)))
        .or_else(|| of_arch().find(|t| t.compute.is_empty()))
        .map(|t| t.key)
}

/// The table with key `key` (`key_for`).
pub(crate) fn table_by_key(key: Option<&str>) -> Option<&'static UnitTable> {
    TABLES.iter().find(|t| Some(t.key) == key)
}

/// The layout of table `key` (`key_for`), or the base layout when no table has it. Every
/// layout keeps the same order.
pub(crate) fn layout_for(key: Option<&str>) -> Layout {
    match TABLES.iter().find(|t| Some(t.key) == key) {
        Some(t) => t.layout(),
        None => layout(),
    }
}

#[cfg(test)]
mod tests;
