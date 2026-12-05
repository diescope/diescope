//! The gfx942 workloads: Matrix, Vector, L2, LDS and HBM, each one kernel of the code
//! object `amd/calibrate.co`, built from `amd/calibrate.hip` (`amd/BUILD.md`). Every
//! kernel has the same arguments, so one launch serves all: `out` (never written),
//! `src`, `dst`, `vecs`, `iters`, `stamps`. A kernel writes a block's stamps as
//! `kernels::STAMP_BYTES` of words, with ticks of the 100 MHz `s_memrealtime` clock.

pub(in crate::calibrate) mod hip;
pub(super) mod loader;

use anyhow::{anyhow, Result};

/// The code object, built for gfx942.
pub(in crate::calibrate) const OBJECT: &[u8] = include_bytes!("amd/calibrate.co");

/// Threads per workgroup: 16 waves of 64, so one workgroup keeps a CU busy.
pub(in crate::calibrate) const THREADS: u32 = 1024;

/// Dynamic LDS each compute workgroup asks for: all 64 KiB of a CU's, so no second
/// workgroup shares the CU and the workgroup count is the busy CU count.
pub(in crate::calibrate) const LDS_BYTES: u32 = 64 * 1024;

/// Waves of 64 in a workgroup.
const WAVES: u64 = (THREADS / 64) as u64;

/// Bytes of a 128-bit access, one lane.
const SLOT_BYTES: u64 = 16;

/// FP32 FMA chains per thread, FMAs per chain per pass of the loop (`vector.hip`).
const CHAINS: u64 = 8;
const UNROLL: u64 = 32;

/// MFMA accumulators per wave, MFMAs per accumulator per pass, and the FLOPs of one
/// `v_mfma_f32_32x32x8_f16` for a wave: 2 * 32 * 32 * 8 (`matrix.hip`).
const MFMA_CHAINS: u64 = 4;
const MFMA_UNROLL: u64 = 8;
const MFMA_FLOPS: u64 = 2 * 32 * 32 * 8;

/// Groups of four 128-bit reads per pass (`lds.hip`, `l2.hip`).
const LDS_UNROLL: u64 = 8;
const L2_UNROLL: u64 = 8;

/// Bytes of `src` each L2 workgroup rereads: 4 slots a thread (`l2.hip`).
pub(in crate::calibrate) const L2_BLOCK_BYTES: u64 = 4 * THREADS as u64 * SLOT_BYTES;

/// FLOPs of one wave-wide FP32 FMA, the event `SQ_ACTIVE_INST_VALU` counts: 64 lanes, 2 each.
const FMA_WAVE_FLOPS: f64 = 128.0;

/// Bytes of one `TCP_TCC_READ_REQ` or `TCP_TCC_WRITE_REQ`, as `units/calc.rs` weighs them.
const L2_REQUEST_BYTES: f64 = 64.0;

/// One gfx942 unit's workload: its kernel's entry and the work a pass counts.
pub(in crate::calibrate) struct AmdWorkload {
    pub(in crate::calibrate) unit: &'static str,
    pub(in crate::calibrate) entry: &'static str,
    /// Dynamic LDS a workgroup asks for.
    pub(in crate::calibrate) shared: u32,
    /// The work one event the unit's judge counts stands for, in `counted`'s units; 1 where
    /// the judge takes the work as launched.
    work_per_event: f64,
    /// The work one pass counts on `blocks` workgroups, given the `vecs` 16-byte
    /// vectors in each stream buffer.
    work_per_pass: fn(blocks: u64, vecs: u64) -> f64,
}

/// The six arguments every kernel takes, with the widths its C signature gives them:
/// `(float* out, const float4* src, float4* dst, unsigned vecs, int iters, Stamp*)`.
/// Device pointers are `u64`s. The launch passes each field by its address.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::calibrate) struct Args {
    pub(in crate::calibrate) out: u64,
    pub(in crate::calibrate) src: u64,
    pub(in crate::calibrate) dst: u64,
    pub(in crate::calibrate) vecs: u32,
    pub(in crate::calibrate) iters: i32,
    pub(in crate::calibrate) stamps: u64,
}

impl Args {
    /// The arguments for `vecs` vectors and `passes` passes, refusing a count the
    /// kernel's `unsigned vecs` or `int iters` cannot hold.
    pub(in crate::calibrate) fn new(
        buffers: [u64; 3],
        vecs: u64,
        passes: u64,
        stamps: u64,
    ) -> Result<Args> {
        let [out, src, dst] = buffers;
        Ok(Args {
            out,
            src,
            dst,
            vecs: narrow(vecs, "vecs")?,
            iters: narrow(passes, "passes")?,
            stamps,
        })
    }
}

/// `v` in the kernel's argument type `T`, or an error naming the argument.
fn narrow<T: TryFrom<u64>>(v: u64, name: &str) -> Result<T> {
    T::try_from(v).map_err(|_| anyhow!("{name} {v} is more than the kernel's argument holds"))
}

impl AmdWorkload {
    /// `work`, launched in `counted`'s units, as the events the unit's judge compares it to.
    pub(in crate::calibrate) fn events(&self, work: f64) -> f64 {
        work / self.work_per_event
    }

    /// Bytes the kernel reads from `src` on `blocks` workgroups, with `stream` bytes in
    /// each stream buffer.
    pub(in crate::calibrate) fn src_bytes(&self, blocks: u32, stream: u64) -> usize {
        match self.unit {
            "L2" => blocks as usize * L2_BLOCK_BYTES as usize,
            "HBM" => stream as usize,
            _ => 0,
        }
    }

    /// Bytes the kernel writes to `dst`, with `stream` bytes in each stream buffer.
    pub(in crate::calibrate) fn dst_bytes(&self, stream: u64) -> usize {
        if self.unit == "HBM" {
            stream as usize
        } else {
            0
        }
    }

    /// The work `passes` count on `blocks` workgroups, given the `vecs` vectors in each
    /// stream buffer. Counts the kernel's argument type cannot hold are refused.
    pub(in crate::calibrate) fn work(&self, blocks: u32, vecs: u64, passes: u64) -> Result<f64> {
        let args = Args::new([0; 3], vecs, passes, 0)?;
        let per_pass = (self.work_per_pass)(u64::from(blocks), u64::from(args.vecs));
        Ok(per_pass * f64::from(args.iters))
    }
}

/// The units calibrate has gfx942 workloads for. Nothing runs them yet.
pub(in crate::calibrate) static AMD_WORKLOADS: [AmdWorkload; 5] = [
    AmdWorkload {
        unit: "Matrix",
        entry: "matrix_mfma",
        shared: LDS_BYTES,
        work_per_event: 1.0,
        work_per_pass: |b, _| (b * WAVES * MFMA_UNROLL * MFMA_CHAINS * MFMA_FLOPS) as f64,
    },
    AmdWorkload {
        unit: "Vector",
        entry: "vector_fma",
        shared: LDS_BYTES,
        work_per_event: FMA_WAVE_FLOPS,
        work_per_pass: |b, _| (b * THREADS as u64 * UNROLL * CHAINS * 2) as f64,
    },
    AmdWorkload {
        unit: "L2",
        entry: "l2_read",
        shared: LDS_BYTES,
        work_per_event: L2_REQUEST_BYTES,
        work_per_pass: |b, _| (b * THREADS as u64 * L2_UNROLL * 4 * SLOT_BYTES) as f64,
    },
    AmdWorkload {
        unit: "LDS",
        entry: "lds_read",
        shared: LDS_BYTES,
        work_per_event: 1.0,
        work_per_pass: |b, _| (b * THREADS as u64 * LDS_UNROLL * 4 * SLOT_BYTES) as f64,
    },
    AmdWorkload {
        unit: "HBM",
        entry: "hbm_copy",
        shared: 0,
        work_per_event: 1.0,
        work_per_pass: |_, vecs| (vecs * SLOT_BYTES * 2) as f64,
    },
];

#[cfg(test)]
mod tests;
