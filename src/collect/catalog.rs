//! The units Diescope measures, by slug. Reports key units by these slugs, so a display
//! name can change without changing the key. Each has a class, which decides what DIE-Util
//! counts.

/// One unit.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct UnitKind {
    /// The key in reports. Never changes once published.
    pub(crate) slug: &'static str,
    /// What the unit is, in a sentence.
    pub(crate) meaning: &'static str,
    /// Which part of the chip the unit belongs to. Decides what DIE-Util counts.
    pub(crate) class: UnitClass,
}

/// Where a unit sits. DIE-Util measures the compute and memory system; fixed-function
/// engines are reported beside it and never count toward it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UnitClass {
    /// An SM pipe, as Nsight Compute counts it: `tensor`, `fp32`, `int_logic`,
    /// `load_store`.
    Compute,
    /// The memory system: `l1`, `l2` and `dram`.
    Memory,
    /// A fixed-function block: `video_encode`, `video_decode`.
    Engine,
}

impl UnitClass {
    /// The word reports use: "compute", "memory", "engine".
    pub(crate) fn name(self) -> &'static str {
        match self {
            UnitClass::Compute => "compute",
            UnitClass::Memory => "memory",
            UnitClass::Engine => "engine",
        }
    }
}

/// The unit with catalog slug `slug`, or `None` for a slug the catalog doesn't list.
pub(crate) fn kind_of(slug: &str) -> Option<&'static UnitKind> {
    CATALOG.iter().find(|k| k.slug == slug).copied()
}

/// The class of the unit with catalog slug `slug`, or `None` for a slug the catalog
/// doesn't list.
pub(crate) fn class_of(slug: &str) -> Option<UnitClass> {
    kind_of(slug).map(|k| k.class)
}

pub(crate) const TENSOR: UnitKind = UnitKind {
    slug: "tensor",
    meaning: "The unit that runs matrix multiply-accumulate instructions: the Tensor Cores.",
    class: UnitClass::Compute,
};
pub(crate) const FP32: UnitKind = UnitKind {
    slug: "fp32",
    meaning: "The pipe that runs 32-bit floating-point math. A unit's note says what else \
              shares it.",
    class: UnitClass::Compute,
};
pub(crate) const FP16: UnitKind = UnitKind {
    slug: "fp16",
    meaning: "The pipe that runs 16-bit floating-point math.",
    class: UnitClass::Compute,
};
pub(crate) const FP32_FP16: UnitKind = UnitKind {
    slug: "fp32_fp16",
    meaning: "32-bit and 16-bit floating-point math counted as one unit. On the Apple chips \
              where FP16 is checked, the M1 Ultra today, the two behaved as one budget in \
              known-load tests.",
    class: UnitClass::Compute,
};
pub(crate) const INT_LOGIC: UnitKind = UnitKind {
    slug: "int_logic",
    meaning: "The pipe that runs most integer and logic instructions.",
    class: UnitClass::Compute,
};
pub(crate) const INT_COMPLEX: UnitKind = UnitKind {
    slug: "int_complex",
    meaning: "The pipe that runs complex integer instructions, such as multiplies, where it's \
              separate from int_logic: Apple GPUs.",
    class: UnitClass::Compute,
};
pub(crate) const LOAD_STORE: UnitKind = UnitKind {
    slug: "load_store",
    meaning: "The pipe that issues memory instructions: loads and stores to global, local, \
              and shared memory.",
    class: UnitClass::Compute,
};
pub(crate) const L1: UnitKind = UnitKind {
    slug: "l1",
    meaning: "The SM's L1 data cache and shared memory: the data path loads and stores move \
              through.",
    class: UnitClass::Memory,
};
pub(crate) const L2: UnitKind = UnitKind {
    slug: "l2",
    meaning: "The GPU's L2 cache.",
    class: UnitClass::Memory,
};
pub(crate) const DRAM: UnitKind = UnitKind {
    slug: "dram",
    meaning: "The GPU's device memory: HBM or GDDR.",
    class: UnitClass::Memory,
};
pub(crate) const EXTERNAL_MEMORY: UnitKind = UnitKind {
    slug: "external_memory",
    meaning: "The GPU's reads and writes to memory outside the GPU, potentially device memory: \
              Apple GPUs. It can include cache traffic on work that fits the cache.",
    class: UnitClass::Memory,
};
pub(crate) const LDS: UnitKind = UnitKind {
    slug: "lds",
    meaning: "On-chip shared memory: LDS on AMD, shared memory on NVIDIA.",
    class: UnitClass::Memory,
};
pub(crate) const VIDEO_ENCODE: UnitKind = UnitKind {
    slug: "video_encode",
    meaning: "The fixed-function video encoder.",
    class: UnitClass::Engine,
};
pub(crate) const VIDEO_DECODE: UnitKind = UnitKind {
    slug: "video_decode",
    meaning: "The fixed-function video decoder.",
    class: UnitClass::Engine,
};

/// Every unit, in the order layouts list them.
pub(crate) const CATALOG: &[&UnitKind] = &[
    &TENSOR,
    &FP32,
    &FP16,
    &FP32_FP16,
    &INT_LOGIC,
    &INT_COMPLEX,
    &LOAD_STORE,
    &L1,
    &L2,
    &DRAM,
    &EXTERNAL_MEMORY,
    &LDS,
    &VIDEO_ENCODE,
    &VIDEO_DECODE,
];
