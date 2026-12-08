//! What Diescope measures on Apple GPUs through xctrace: the units, the
//! diagnostics, and turning the counters' 100 ms bins into samples. Built on every
//! platform, so it's tested with recorded data.
//!
//! Instruments' Utilization counters are a percent of the peak per powered GPU cycle at
//! the live clock (two M1 Ultra captures). A
//! sample's value is the counter's mean over its bin times IOReport's powered fraction
//! for the same time, so it's a share of the live-clock peak over elapsed time, as
//! NVIDIA's elapsed-cycle percents and AMD's live-clock decision are. The clock is in
//! the report, so a reader can rescale.
//!
//! Which counters a chip has depends on the chip and its counter profile: the M1 Ultra's
//! profile 4 has F32 and F16 but no integer pipes and no L1; the M4 Max's profile 13 has
//! all five. The layout takes the units the chip's counters give.
//!
//! FP32 and FP16 behaved as one budget in known-load tests. On a chip where FP16 is
//! checked on known work, their counters are summed into one unit. Elsewhere the
//! unit is FP32 alone.

use super::xctrace_parse::{Bin, Counter};
use crate::collect::catalog::{self, UnitKind};
use crate::collect::{CounterRow, Layout, Recipe, Sample, UnitInfo};
use anyhow::{bail, Result};
use std::collections::HashMap;

/// What records call the chip source (`collection.chip_source`). Readers key on it to
/// label the results experimental and covering the capture's bins that count.
pub(crate) const CHIP_LABEL: &str = "xctrace (experimental, captured window)";

/// One unit: the xctrace counter it's read from, with a second summed to it if `plus`,
/// its display name, catalog kind and note.
pub(crate) struct Unit {
    pub(crate) counter: &'static str,
    pub(crate) plus: Option<&'static str>,
    pub(crate) name: &'static str,
    pub(crate) kind: &'static UnitKind,
    pub(crate) note: &'static str,
}

impl Unit {
    pub(crate) fn recipe(&self, peak_gbs: Option<f64>) -> Recipe {
        if let Some(peak_gbs) = peak_gbs {
            return Recipe::GibPerSecOverPeak {
                counter: self.counter,
                plus: self.plus,
                peak_gbs,
            };
        }
        match self.plus {
            Some(b) => Recipe::SumOf(self.counter, b),
            None => Recipe::Metric(self.counter),
        }
    }

    fn slot(&self, peak_gbs: Option<f64>) -> Slot {
        if let Some(p) = peak_gbs {
            return Slot::Bandwidth(self.counter, self.plus, p);
        }
        match self.plus {
            Some(b) => Slot::SumOf(self.counter, b),
            None => Slot::Counter(self.counter),
        }
    }
}

/// A chip where FP16 is checked: its GPU family (IORegistry's `AGXAccelerator<family>`),
/// its name (`machdep.cpu.brand_string`), and the key its unit table is filed under after
/// "xctrace:" in the unit tables and as a report's `hardware.unit_table`.
pub(crate) struct Checked {
    pub(crate) family: &'static str,
    pub(crate) chip: &'static str,
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) key: &'static str,
}

/// Chips where F16 Utilization read its own count on known work at full and part duty
/// (M1 Ultra), a 50/50 FP32/FP16 mix read each half, and the mix ran at the rate one
/// shared budget predicts. F32 and F16 also read their own counts on vector and
/// `simdgroup_matrix` FMAs. By chip, not family: other G13X chips (M1 Pro,
/// M1 Max) weren't run.
const FP16_CHECKED: &[Checked] = &[Checked {
    family: "G13X",
    chip: "Apple M1 Ultra",
    key: "xctrace:m1-ultra",
}];

/// The table key for chips without FP16 checked.
#[cfg_attr(not(test), allow(dead_code))]
const TABLE_KEY: &str = "xctrace";

/// The checked chip a GPU is, if it is one: family and name both match.
pub(crate) fn checked(family: Option<&str>, chip: Option<&str>) -> Option<&'static Checked> {
    FP16_CHECKED
        .iter()
        .find(|c| family == Some(c.family) && chip == Some(c.chip))
}

/// The unit table a capture's layout came from, as reports name it: a checked chip's key
/// when its unit is FP32+FP16, `TABLE_KEY` otherwise.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn table_key(layout: &Layout, family: Option<&str>, chip: Option<&str>) -> &'static str {
    match checked(family, chip) {
        Some(c) if layout.unit_slugs.first() == Some(&FP32_FP16.kind.slug) => c.key,
        _ => TABLE_KEY,
    }
}

/// FP32 and FP16 as one unit, on a chip in `FP16_CHECKED`.
pub(crate) const FP32_FP16: Unit = Unit {
    counter: "F32 Utilization",
    plus: Some("F16 Utilization"),
    name: "FP32+FP16",
    kind: &catalog::FP32_FP16,
    note: "FP32+FP16 is F32 Utilization plus F16 Utilization, each a percent of the nominal \
           peak per powered GPU cycle, scaled by the share of the time the GPU was powered.",
};

/// The FP32 part of FP32+FP16, listed beside the unit as a diagnostic: F32 Utilization
/// alone, keyed `fp32` as the FP32 unit is elsewhere, so `fp32` means F32 alone in every
/// report. A report shows it as a part of the unit, never as a unit of its own.
const FP32_PART: (&str, &str, &str) = (
    "F32 Utilization",
    "FP32",
    "Instruments' F32 Utilization, a percent of the FP32 peak per powered GPU cycle, \
     times the share of the time the GPU was powered. The FP32 part of FP32+FP16, shown \
     beside it, never a unit of its own.",
);

/// The FP16 part of FP32+FP16, on a checked chip; elsewhere F16 Utilization keeps the
/// definition in `DIAGNOSTICS`.
const FP16_PART: (&str, &str, &str) = (
    "F16 Utilization",
    "FP16",
    "Instruments' F16 Utilization, weighted as FP32 is. The FP16 part of FP32+FP16, shown \
     beside it, never a unit of its own.",
);

/// FP32 alone, on every other chip: FP16 isn't checked there, so it's a diagnostic.
const FP32_ALONE: Unit = Unit {
    counter: "F32 Utilization",
    plus: None,
    name: "FP32",
    kind: &catalog::FP32,
    note: "FP32: Instruments' F32 Utilization, a percent of the FP32 peak per powered GPU \
           cycle, times the share of the time the GPU was powered. The \
           calibration note says whether `calibrate` checked it here; that check does not \
           establish peak throughput. FP16 isn't counted on this chip. Its check \
           hasn't passed here, or the chip's counters lack F16. Where the chip has F16 \
           Utilization, it is a diagnostic.",
};

/// A chip and GPU core count with Apple's published memory bandwidth, and the
/// External memory unit read against it.
pub(crate) struct Peak {
    chip: &'static str,
    cores: u32,
    pub(crate) gbs: f64,
    pub(crate) unit: Unit,
}

macro_rules! peak {
    ($chip:literal, $cores:literal, $gbs:literal, $counter:literal, $plus:expr,
     $lead:literal, $reads:literal, $reports:literal, $check:literal) => {
        Peak {
            chip: $chip,
            cores: $cores,
            gbs: $gbs as f64,
            unit: Unit {
                counter: $counter,
                plus: $plus,
                name: "External memory",
                kind: &catalog::EXTERNAL_MEMORY,
                note: concat!(
                    "External memory: Instruments' ",
                    $lead,
                    ", the GPU's reads and writes to memory outside the GPU, in GB/s (",
                    $reads,
                    "), against Apple's published memory bandwidth for this chip and GPU core count (",
                    $gbs,
                    " GB/s). ",
                    $reports,
                    " while the GPU is powered, so each \
                     tenth-of-a-second reading is multiplied by the share of that time the GPU \
                     was powered, the same as FP32.",
                    $check,
                    " It can include cache traffic on work that fits the cache."
                ),
            },
        }
    };
}

const PEAKS: &[Peak] = &[
    peak!(
        "Apple M4 Max",
        40,
        546,
        "GPU Bandwidth",
        None,
        "GPU Bandwidth",
        "the counter reads GiB/s",
        "The counter only reports",
        " Each bin's reading is weighted by the share of the bin the GPU was powered. \
         The recordings m4max_copy_half_bins.csv and m4max_copy_full_bins.csv read \
         29.77% and 83.18%. The counter is checked against one load on this chip."
    ),
    // apple.com/newsroom/2022/03 M1 Ultra release: "800GB/s" memory bandwidth
    peak!(
        "Apple M1 Ultra",
        48,
        800,
        "GPU Read Bandwidth",
        Some("GPU Write Bandwidth"),
        "GPU Read Bandwidth plus GPU Write Bandwidth, summed",
        "the counters read GiB/s",
        "The counters only report",
        " The recording m1ultra_cal_proof (macOS 27.2.1, Apple Swift version 6.4.2, \
         2026-12-06) read 800.1 GB/s, 100.0% of 800, on a 2048 MiB copy and 790.4 GB/s, \
         98.8%, on a 1024 MiB copy. Its FP32 check read 36.64% against the load's 36.68%."
    ),
];

/// GB/s in one GiB/s.
const GB_PER_GIB: f64 = 1.073_741_824;

/// Apple's published memory bandwidth, GB/s, for a chip and GPU core count in the table.
pub(crate) fn published_peak_gbs(chip: Option<&str>, cores: Option<u32>) -> Option<f64> {
    peak_for(chip, cores).map(|p| p.gbs)
}

fn peak_for(chip: Option<&str>, cores: Option<u32>) -> Option<&'static Peak> {
    PEAKS
        .iter()
        .find(|p| Some(p.chip) == chip && Some(p.cores) == cores)
}

/// The unit for a chip: FP32+FP16 on a checked chip whose counters have both, FP32 alone
/// otherwise. Only units checked on known work make DIE-Util, so it and its
/// limiting unit rest on them alone; the other counters
/// are diagnostics until they're checked.
fn unit_for(counters: &[String], family: Option<&str>, chip: Option<&str>) -> &'static Unit {
    let has = |n: &str| counters.iter().any(|c| c == n);
    if checked(family, chip).is_some() && has(FP32_FP16.counter) && FP32_FP16.plus.is_some_and(has)
    {
        &FP32_FP16
    } else {
        &FP32_ALONE
    }
}

/// A Mac GPU's chip: its name without the "(N-core GPU)". `None` for a GPU that is not
/// an Apple one.
#[allow(dead_code)]
pub(crate) fn chip_of(gpu: &str) -> Option<&str> {
    gpu.split(" (").next().filter(|c| c.starts_with("Apple "))
}

/// The unit names the Apple source knows for a chip: its compute unit and External
/// memory. Empty for a GPU that is not an Apple one.
#[allow(dead_code)]
pub(crate) fn known_unit_names(gpu: &str, family: Option<&str>) -> Vec<&'static str> {
    let Some(chip) = chip_of(gpu) else {
        return Vec::new();
    };
    let compute = if checked(family, Some(chip)).is_some() {
        &FP32_FP16
    } else {
        &FP32_ALONE
    };
    vec![compute.name, "External memory"]
}

/// Diagnostics read from a counter: counter, name, definition. Weighted as the units
/// are. Not part of DIE-Util: not yet checked on known work (a counter becomes a unit only after a targeted
/// kernel shows it), busy time
/// rather than throughput, or an aggregate of the units.
pub(crate) const DIAGNOSTICS: &[(&str, &str, &str)] = &[
    (
        "F16 Utilization",
        "FP16",
        "Instruments' F16 Utilization, weighted as FP32 is. Not yet checked on known work, \
         so not part of DIE-Util.",
    ),
    (
        "Integer and Conditional Utilization",
        "Integer and conditional",
        "Instruments' Integer and Conditional Utilization, weighted as FP32 is. Not yet \
         checked on known work, so not part of DIE-Util.",
    ),
    (
        "Integer and Complex Utilization",
        "Integer and complex",
        "Instruments' Integer and Complex Utilization, weighted as FP32 is. Not yet checked \
         on known work, so not part of DIE-Util.",
    ),
    (
        "L1 Cache Utilization",
        "L1 busy",
        "Instruments' L1 Cache Utilization. Counter meaning unverified. Not yet checked on \
         known work. Excluded from DIE-Util.",
    ),
    (
        "ALU Utilization",
        "ALU",
        "Instruments' ALU Utilization: all ALU work together. Not part of DIE-Util.",
    ),
    (
        "Buffer Load Utilization",
        "Buffer load",
        "Instruments' Buffer Load Utilization. Not yet calibrated, so not part of DIE-Util.",
    ),
    (
        "Buffer Store Utilization",
        "Buffer store",
        "Instruments' Buffer Store Utilization. Not yet calibrated, so not part of \
         DIE-Util.",
    ),
    (
        "Threadgroup/Imageblock Load Utilization",
        "Threadgroup load",
        "Instruments' Threadgroup/Imageblock Load Utilization. Not yet calibrated, so not \
         part of DIE-Util.",
    ),
    (
        "Threadgroup/Imageblock Store Utilization",
        "Threadgroup store",
        "Instruments' Threadgroup/Imageblock Store Utilization. Not yet calibrated, so not \
         part of DIE-Util.",
    ),
    (
        "GPU Last Level Cache Utilization",
        "Last level cache busy",
        "Instruments' GPU Last Level Cache Utilization: busy time, not throughput (it read \
         99.9% at 81% of DRAM's peak). Not part of DIE-Util.",
    ),
    (
        "Last Level Cache Utilization",
        "Last level cache busy",
        "Instruments' Last Level Cache Utilization: busy time, not throughput. Not part of \
         DIE-Util.",
    ),
    (
        "MMU Utilization",
        "MMU busy",
        "Instruments' MMU Utilization: busy time, not throughput. Not part of DIE-Util.",
    ),
];

/// A Limiter counter beside its Utilization counter: Utilization, Limiter, display name
/// and definition. Paired by this table, never by guessing at names; a counter the chip's
/// export lacks gives no row. Apple describes Utilization as work executed and Limiter as
/// work attempted, each as a percent of the peak (`gpu-counter-info`). Why they differ
/// isn't established.
const LIMITERS: &[(&str, &str, &str, &str)] = &[
    (
        "F32 Utilization",
        "F32 Limiter",
        "FP32 limiter",
        "Instruments' F32 Limiter: FP32 work attempted, as a percent of the peak, weighted as \
         FP32 is. Not part of DIE-Util.",
    ),
    (
        "F16 Utilization",
        "F16 Limiter",
        "FP16 limiter",
        "Instruments' F16 Limiter: FP16 work attempted, as a percent of the peak, weighted as \
         FP32 is. Not part of DIE-Util.",
    ),
    (
        "Integer and Conditional Utilization",
        "Integer and Conditional Limiter",
        "Integer and conditional limiter",
        "Instruments' Integer and Conditional Limiter: work attempted, as a percent of the \
         peak, weighted as FP32 is. Not part of DIE-Util.",
    ),
    (
        "Integer and Complex Utilization",
        "Integer and Complex Limiter",
        "Integer and complex limiter",
        "Instruments' Integer and Complex Limiter: work attempted, as a percent of the peak, \
         weighted as FP32 is. Not part of DIE-Util.",
    ),
    (
        "L1 Cache Utilization",
        "L1 Cache Limiter",
        "L1 limiter",
        "Instruments' L1 Cache Limiter: work attempted, as a percent of the peak, weighted as \
         FP32 is. Not part of DIE-Util.",
    ),
    (
        "Last Level Cache Utilization",
        "Last Level Cache Limiter",
        "Last level cache limiter",
        "Instruments' Last Level Cache Limiter: work attempted, as a percent of the peak, \
         weighted as FP32 is. Not part of DIE-Util.",
    ),
    (
        "MMU Utilization",
        "MMU Limiter",
        "MMU limiter",
        "Instruments' MMU Limiter: work attempted, as a percent of the peak, weighted as FP32 \
         is. Not part of DIE-Util.",
    ),
];

pub(crate) fn limiter_of(utilization: &str) -> Option<&'static str> {
    LIMITERS.iter().find(|l| l.0 == utilization).map(|l| l.1)
}

/// The summed unit's limiter: FP32's and FP16's Limiters added, as the unit adds its
/// Utilizations.
const FP32_FP16_LIMITER: (&str, &str) = (
    "FP32+FP16 limiter",
    "Instruments' F32 Limiter plus F16 Limiter: FP32 and FP16 work attempted, as a percent of \
     the shared peak, weighted as FP32 is. Not part of DIE-Util.",
);

struct LimiterDiag {
    slot: Slot,
    recipe: Recipe,
    name: &'static str,
    definition: &'static str,
}

/// The Limiter diagnostics for `unit`, in layout order: the unit's own first, then one
/// for each of `utilizations` (the Utilization diagnostics the chip has). A part of a
/// summed unit has none of its own. Each needs its counter in `has`.
fn limiter_diags(
    unit: &Unit,
    utilizations: &[&'static str],
    has: &dyn Fn(&str) -> bool,
) -> Vec<LimiterDiag> {
    let mut out = Vec::new();
    let single = |util: &'static str| {
        let l = LIMITERS.iter().find(|l| l.0 == util)?;
        has(l.1).then_some(LimiterDiag {
            slot: Slot::Counter(l.1),
            recipe: Recipe::Metric(l.1),
            name: l.2,
            definition: l.3,
        })
    };
    match unit.plus {
        Some(b) => {
            if let (Some(x), Some(y)) = (limiter_of(unit.counter), limiter_of(b)) {
                if has(x) && has(y) {
                    out.push(LimiterDiag {
                        slot: Slot::SumOf(x, y),
                        recipe: Recipe::SumOf(x, y),
                        name: FP32_FP16_LIMITER.0,
                        definition: FP32_FP16_LIMITER.1,
                    });
                }
            }
        }
        None => out.extend(single(unit.counter)),
    }
    for util in utilizations {
        let part = *util == unit.counter || Some(*util) == unit.plus;
        if !part {
            out.extend(single(util));
        }
    }
    out
}

/// The last diagnostic, from IOReport rather than a counter.
const POWERED: (&str, &str) = (
    "GPU powered",
    "Share of the time the GPU was in a powered P-state (IOReport GPUPH), which each unit \
     and counter diagnostic is weighted by. Not part of DIE-Util.",
);

/// What each value in a sample is read from, in layout order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Slot {
    /// An xctrace counter, by name, weighted by the powered fraction.
    Counter(&'static str),
    /// Two counters' sum, each of the same peak, weighted by the powered fraction.
    SumOf(&'static str, &'static str),
    /// A bandwidth counter in GiB/s, plus a second summed to it if given, as a percent
    /// of a peak in GB/s, weighted by the powered fraction.
    Bandwidth(&'static str, Option<&'static str>, f64),
    /// IOReport's powered fraction, as a percent.
    Powered,
}

/// The layout for chip `chip` of GPU `family` with `cores` GPU cores whose counter
/// profile gives `counters`, and what each of its values is read from. `None` when
/// there's no FP32 to measure.
pub(crate) fn layout_for(
    counters: &[String],
    family: Option<&str>,
    chip: Option<&str>,
    cores: Option<u32>,
) -> Option<(Layout, Vec<Slot>)> {
    let has = |n: &str| counters.iter().any(|c| c == n);
    if !has(FP32_ALONE.counter) {
        return None;
    }
    let mut units = vec![(unit_for(counters, family, chip), None)];
    let peak = peak_for(chip, cores).filter(|p| has(p.unit.counter) && p.unit.plus.is_none_or(has));
    units.extend(peak.map(|p| (&p.unit, Some(p.gbs))));
    // A summed unit's parts replace FP16; one LLC counter has two chip names.
    let parts: &[(&str, &str, &str)] = if units[0].0.plus.is_some() {
        &[FP32_PART, FP16_PART]
    } else {
        &[]
    };
    let mut seen = Vec::new();
    let diags: Vec<_> = parts
        .iter()
        .chain(DIAGNOSTICS)
        .filter(|d| has(d.0))
        .filter(|d| {
            let fresh = !seen.contains(&d.1);
            seen.push(d.1);
            fresh
        })
        .collect();
    let utils: Vec<&'static str> = diags.iter().map(|d| d.0).collect();
    let limiters = limiter_diags(units[0].0, &utils, &has);
    let slots = units
        .iter()
        .map(|(u, p)| u.slot(*p))
        .chain(diags.iter().map(|d| Slot::Counter(d.0)))
        .chain(limiters.iter().map(|l| l.slot))
        .chain([Slot::Powered])
        .collect();
    let layout = Layout {
        chip_units: units.iter().map(|u| u.0.name).collect(),
        unit_slugs: units.iter().map(|u| u.0.kind.slug).collect(),
        engines: Vec::new(),
        diagnostics: (diags.iter().map(|d| d.1))
            .chain(limiters.iter().map(|l| l.name))
            .chain([POWERED.0])
            .collect(),
        diagnostic_definitions: (diags.iter().map(|d| d.2))
            .chain(limiters.iter().map(|l| l.definition))
            .chain([POWERED.1])
            .collect(),
        unit_info: units
            .iter()
            .map(|(u, p)| UnitInfo {
                recipe: Some(u.recipe(*p)),
                note: Some(u.note),
                meaning: None,
            })
            .collect(),
        diagnostic_recipes: diags
            .iter()
            .map(|d| Recipe::Metric(d.0))
            .chain(limiters.iter().map(|l| l.recipe))
            .chain([Recipe::Metric("IOReport GPUPH")])
            .collect(),
        counts: Vec::new(),
    };
    Some((layout, slots))
}

/// A stretch of IOReport time with the GPU's powered fraction, 0 to 1, on the Unix clock.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Powered {
    pub(crate) start_ns: u64,
    pub(crate) end_ns: u64,
    pub(crate) fraction: f64,
}

/// The powered fraction over `start` to `end`, each stretch weighted by its overlap.
/// `None` when IOReport covers less than half of it.
fn powered_over(powered: &[Powered], start: u64, end: u64) -> Option<f64> {
    let (mut sum, mut covered) = (0.0, 0u64);
    for p in powered {
        let o = p.end_ns.min(end).saturating_sub(p.start_ns.max(start));
        sum += p.fraction * o as f64;
        covered += o;
    }
    (end > start && covered * 2 >= end - start).then(|| sum / covered as f64)
}

/// The share of a counter's typical row count a bin at an edge of that counter's rows
/// needs. The full bins of both recorded Apple captures are at 99% or more of it; the
/// next ones down, where xctrace was stopping, are at 90.2% and 89.5%, then 39.1%.
const FULL_ROWS: f64 = 0.95;

/// Each counter's typical row count per bin: the median of its row counts over the bins
/// wholly within `lo` to `hi` that have any of its rows. A bin that lost the counter is
/// then below it. A counter with no rows in any such bin has no typical count and isn't
/// checked here; a unit's counters are then caught as missing.
fn typical_rows(
    by_bin: &std::collections::BTreeMap<u64, HashMap<u32, &Bin>>,
    trace_start_ns: u64,
    interval_ns: u64,
    (lo, hi): (u64, u64),
) -> HashMap<u32, f64> {
    let inside: Vec<&HashMap<u32, &Bin>> = by_bin
        .iter()
        .filter(|(o, _)| {
            let start = trace_start_ns + **o;
            start >= lo && start + interval_ns <= hi
        })
        .map(|(_, b)| b)
        .collect();
    let ids: std::collections::BTreeSet<u32> =
        inside.iter().flat_map(|b| b.keys().copied()).collect();
    ids.into_iter()
        .filter_map(|id| {
            let mut v: Vec<u64> = inside
                .iter()
                .filter_map(|b| b.get(&id).map(|x| x.rows).filter(|r| *r > 0))
                .collect();
            if v.is_empty() {
                return None;
            }
            v.sort_unstable();
            let m = v.len() / 2;
            let median = if v.len() % 2 == 1 {
                v[m] as f64
            } else {
                (v[m - 1] + v[m]) as f64 / 2.0
            };
            Some((id, median))
        })
        .collect()
}

/// Bins left out of the samples, by why.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Dropped {
    /// Across the run's start or end, or outside the run.
    pub(crate) outside: u64,
    /// Inside the run, with a counter's rows (0 if it has none) below `FULL_ROWS` of its
    /// typical count.
    pub(crate) partial: u64,
    /// Bins xctrace never sent: wholly inside the run, between the capture's first and last
    /// bin with rows, and with none. Not in `total`: there is no bin to leave out.
    pub(crate) never_sent: u64,
    /// With a counter from fewer ring buffers than the chip has.
    pub(crate) incomplete: u64,
    /// Without a value for one of the layout's counters.
    pub(crate) missing: u64,
    /// With IOReport covering less than half of it.
    pub(crate) no_ioreport: u64,
}

/// Why a bin was left out of the samples: the `Dropped` counts, one by one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Why {
    Outside,
    Partial,
    Incomplete,
    Missing,
    NoIoreport,
}

impl Why {
    pub(crate) fn slug(self) -> &'static str {
        match self {
            Why::Outside => "outside_run",
            Why::Partial => "partial_rows",
            Why::Incomplete => "incomplete_rings",
            Why::Missing => "missing_counter",
            Why::NoIoreport => "no_ioreport",
        }
    }
}

impl Dropped {
    pub(crate) fn total(&self) -> u64 {
        self.outside + self.partial + self.incomplete + self.missing + self.no_ioreport
    }
}

/// What `analyze` found in a capture.
pub(crate) struct Analysis {
    pub(crate) samples: Vec<Sample>,
    pub(crate) dropped: Dropped,
    /// Every counter's mean in every bin of the capture, kept or not, on the Unix clock
    /// like `samples`; a counter with no sample in a bin has its row with no mean.
    pub(crate) rows: Vec<CounterRow>,
    /// Each counter's typical row count per bin, as the 95% rule reads it.
    pub(crate) typical: HashMap<u32, f64>,
    pub(crate) bins_with_rows: usize,
}

/// Bins on the recorded grid (the first bin's start, a step of `interval_ns`) that lie
/// inside the run between the first and last bin but were never sent.
fn never_sent<T>(
    by_bin: &std::collections::BTreeMap<u64, T>,
    first: u64,
    last: u64,
    trace_start_ns: u64,
    interval_ns: u64,
    (lo, hi): (u64, u64),
) -> u64 {
    let (first, last, step) = (first as i128, last as i128, interval_ns as i128);
    let (ts, lo, hi) = (trace_start_ns as i128, lo as i128, hi as i128);
    let from = first.max(lo - ts);
    let to = last.min(hi - step - ts);
    if to < from {
        return 0;
    }
    let k_lo = (from - first + step - 1) / step;
    let k_hi = (to - first) / step;
    if k_lo > k_hi {
        return 0;
    }
    let sent = by_bin
        .range(((first + k_lo * step) as u64)..=to as u64)
        .filter(|(&o, _)| (o as i128 - first) % step == 0)
        .count() as i128;
    (k_hi - k_lo + 1 - sent).max(0) as u64
}

/// The capture's bins as samples on the Unix clock: each bin of `interval_ns` starting
/// at `trace_start_ns` plus its offset. A value is the counter's mean times the powered
/// fraction over the bin. A bin is kept whole or left out, never cut: one not wholly
/// within `lo` to `hi` (the run), at an edge of a counter's rows (the bin before or after
/// has none of them, or there is none) with that counter's rows below `FULL_ROWS` of its
/// typical count over the bins wholly within it, with a unit (the first `n_units`
/// slots; both counters of a sum) missing, with any counter from fewer rings than the
/// chip has, or without IOReport, is left out and counted, with its reason on each of
/// its rows.
#[allow(clippy::too_many_arguments)]
pub(crate) fn analyze(
    bins: &[Bin],
    counters: &[Counter],
    slots: &[Slot],
    n_units: usize,
    trace_start_ns: u64,
    interval_ns: u64,
    powered: &[Powered],
    (lo, hi): (u64, u64),
) -> Result<Analysis> {
    let id = slot_ids(counters, slots)?;
    let mut by_bin: std::collections::BTreeMap<u64, HashMap<u32, &Bin>> = Default::default();
    for b in bins {
        by_bin.entry(b.start_ns).or_default().insert(b.counter, b);
    }
    let typical = typical_rows(&by_bin, trace_start_ns, interval_ns, (lo, hi));
    let mut dropped = Dropped::default();
    let mut out = Vec::new();
    let mut rows = Vec::with_capacity(by_bin.len() * counters.len());
    let inside = |offset: u64| {
        let start = trace_start_ns + offset;
        start >= lo && start + interval_ns <= hi
    };
    if let (Some(&first), Some(&last)) = (by_bin.keys().next(), by_bin.keys().next_back()) {
        dropped.never_sent =
            never_sent(&by_bin, first, last, trace_start_ns, interval_ns, (lo, hi));
    }
    let bins_with_rows = by_bin.len();
    let has_rows = |offset: Option<u64>, id: u32| {
        offset
            .and_then(|o| by_bin.get(&o))
            .and_then(|b| b.get(&id))
            .is_some_and(|b| b.rows > 0)
    };
    for (&offset, bins) in &by_bin {
        let start_ns = trace_start_ns + offset;
        let end_ns = start_ns + interval_ns;
        let kept: Result<Sample, Why> = 'bin: {
            if !inside(offset) {
                break 'bin Err(Why::Outside);
            }
            // Complete ring sets don't make a full row count.
            let at_edge = |id: &u32| {
                !has_rows(offset.checked_sub(interval_ns), *id)
                    || !has_rows(Some(offset + interval_ns), *id)
            };
            if typical.iter().any(|(id, t)| {
                (bins.get(id).map_or(0, |b| b.rows) as f64) < FULL_ROWS * t && at_edge(id)
            }) {
                break 'bin Err(Why::Partial);
            }
            let bin_of = |name: &str| id.get(name).and_then(|i| bins.get(i).copied());
            let used: Vec<Vec<Option<&Bin>>> = slots
                .iter()
                .map(|s| match s {
                    Slot::Counter(a) => vec![bin_of(a)],
                    Slot::SumOf(a, b) | Slot::Bandwidth(a, Some(b), _) => {
                        vec![bin_of(a), bin_of(b)]
                    }
                    Slot::Bandwidth(a, None, _) => vec![bin_of(a)],
                    Slot::Powered => Vec::new(),
                })
                .collect();
            let units = &used[..n_units.min(used.len())];
            if units.iter().flatten().any(Option::is_none) {
                break 'bin Err(Why::Missing);
            }
            if bins.values().any(|b| b.incomplete > 0) {
                break 'bin Err(Why::Incomplete);
            }
            let Some(frac) = powered_over(powered, start_ns, end_ns) else {
                break 'bin Err(Why::NoIoreport);
            };
            let values = slots
                .iter()
                .zip(&used)
                .map(|(s, bins)| match s {
                    Slot::Powered => 100.0 * frac,
                    Slot::Bandwidth(_, _, peak) => {
                        let gib: f64 = bins.iter().map(|b| b.map_or(f64::NAN, |b| b.mean)).sum();
                        100.0 * gib * frac * GB_PER_GIB / peak
                    }
                    Slot::Counter(_) | Slot::SumOf(..) => bins
                        .iter()
                        .map(|b| b.map_or(f64::NAN, |b| b.mean * frac))
                        .sum(),
                })
                .collect();
            Ok(Sample {
                start_ns,
                end_ns,
                values,
            })
        };
        let left_out = kept.as_ref().err().copied();
        match left_out {
            Some(Why::Outside) => dropped.outside += 1,
            Some(Why::Partial) => dropped.partial += 1,
            Some(Why::Missing) => dropped.missing += 1,
            Some(Why::Incomplete) => dropped.incomplete += 1,
            Some(Why::NoIoreport) => dropped.no_ioreport += 1,
            None => {}
        }
        out.extend(kept.ok());
        for c in counters {
            let bin = bins.get(&c.id);
            rows.push(CounterRow {
                start_ns,
                end_ns,
                id: c.id,
                name: c.name.clone(),
                samples: bin.map_or(0, |b| b.samples),
                incomplete: bin.map_or(0, |b| b.incomplete),
                rows: bin.map_or(0, |b| b.rows),
                mean: bin.map(|b| b.mean),
                left_out: left_out.map(Why::slug),
            });
        }
    }
    Ok(Analysis {
        samples: out,
        dropped,
        rows,
        typical,
        bins_with_rows,
    })
}

/// The id of each counter a slot names. A name the table gives to more than one id is
/// an error when a slot names it; a name no slot names costs nothing.
fn slot_ids<'a>(counters: &[Counter], slots: &[Slot]) -> Result<HashMap<&'a str, u32>> {
    let mut out = HashMap::new();
    for name in slots.iter().flat_map(|s| match *s {
        Slot::Counter(a) | Slot::Bandwidth(a, None, _) => vec![a],
        Slot::SumOf(a, b) | Slot::Bandwidth(a, Some(b), _) => vec![a, b],
        Slot::Powered => Vec::new(),
    }) {
        let ids: Vec<u32> = counters
            .iter()
            .filter(|c| c.name == name)
            .map(|c| c.id)
            .collect();
        match ids[..] {
            [] => {}
            [one] => {
                out.insert(name, one);
            }
            _ => bail!("counter name {name:?} maps to more than one id: {ids:?}"),
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
