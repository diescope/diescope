//! The L2 workload: the DRAM copy with reads that skip L1, over a working set of a
//! quarter of L2, swept many times a pass so every access is an L2 sector and none
//! reaches DRAM. Its work is the 32-byte sectors launched: each 16-byte vector is read
//! once and written once per sweep.

use super::{Pass, BLOCK, STAMP_END, STAMP_REGS, STAMP_START};
use crate::calibrate::launch::{Attribute, Buffer, Context, Function};
use anyhow::{bail, Result};
use std::fmt::Write as _;

/// The entry's name. Parameters as `dram_copy`'s: `.u64 src`, `.u64 dst`, `.u64 n`
/// (16-byte vectors to copy), `.u64 stamps`.
pub(in crate::calibrate) const ENTRY: &str = "l2_copy";

/// Sweeps of the working set in one pass: a launch runs over 1 ms at full chip on a
/// GB205, so start and tail are a small part of it.
const SWEEPS: u32 = 192;

/// Passes in one batch at most.
const MAX_PASSES: u32 = 10_000;

/// The copy `SWEEPS` times over, grid-stride from vector `thread mod n`: `dst[i] = src[i]` for `n` 16-byte vectors,
/// the reads cached in L2 only (`.cg`).
pub(in crate::calibrate) fn ptx() -> String {
    let mut p = String::from(".version 7.0\n.target sm_75\n.address_size 64\n");
    let _ = write!(
        p,
        "
.visible .entry {ENTRY}(.param .u64 src, .param .u64 dst, .param .u64 n, .param .u64 stamps)
{{
{STAMP_REGS}    .reg .pred %p<3>;
    .reg .b32 %r<10>;
    .reg .b64 %rd<11>;
    ld.param.u64 %rd1, [src];
    ld.param.u64 %rd2, [dst];
    ld.param.u64 %rd3, [n];
    cvta.to.global.u64 %rd1, %rd1;
    cvta.to.global.u64 %rd2, %rd2;
    mov.u32 %r1, %ctaid.x;
    mov.u32 %r2, %ntid.x;
    mov.u32 %r3, %tid.x;
    mov.u32 %r4, %nctaid.x;
    mul.wide.u32 %rd4, %r1, %r2;
    cvt.u64.u32 %rd5, %r3;
    add.u64 %rd10, %rd4, %rd5;
    rem.u64 %rd10, %rd10, %rd3;
    mul.wide.u32 %rd6, %r2, %r4;
    mov.u32 %r9, 0;
{STAMP_START}SWEEP:
    mov.u64 %rd4, %rd10;
LOOP:
    setp.ge.u64 %p1, %rd4, %rd3;
    @%p1 bra NEXT;
    shl.b64 %rd7, %rd4, 4;
    add.u64 %rd8, %rd1, %rd7;
    ld.global.cg.v4.u32 {{%r5, %r6, %r7, %r8}}, [%rd8];
    add.u64 %rd9, %rd2, %rd7;
    st.global.v4.u32 [%rd9], {{%r5, %r6, %r7, %r8}};
    add.u64 %rd4, %rd4, %rd6;
    bra LOOP;
NEXT:
    add.u32 %r9, %r9, 1;
    setp.lt.u32 %p2, %r9, {SWEEPS};
    @%p2 bra SWEEP;
DONE:
{STAMP_END}    ret;
}}
"
    );
    p
}

/// Bytes in each of the two buffers: together a quarter of L2, in whole 16-byte vectors.
/// An error when L2's size is unknown.
fn buffer_bytes(l2: u64) -> Result<usize> {
    let bytes = l2 / 8 / 16 * 16;
    if bytes == 0 {
        bail!("the driver reports no L2 size, so the L2 copy can't size its working set");
    }
    Ok(bytes as usize)
}

/// Sectors one pass of `blocks` blocks copies from a set of `vectors`: a vector a thread
/// a sweep, and when the set is smaller than the threads, threads past it copy again
/// from its start, so no block is left without work and the set doesn't grow.
fn sectors_per_pass(vectors: u64, blocks: u32) -> f64 {
    let threads = u64::from(blocks) * u64::from(BLOCK);
    vectors.max(threads) as f64 * f64::from(SWEEPS)
}

/// The copy's buffers on a context.
pub(in crate::calibrate) struct L2Copy<'c> {
    src: Buffer<'c>,
    dst: Buffer<'c>,
    vectors: u64,
}

pub(in crate::calibrate) fn prepare<'c>(
    ctx: &'c Context,
    _: Option<f64>,
) -> Result<Box<dyn Pass + 'c>> {
    let l2 = ctx.attribute(Attribute::L2CacheSize)?.max(0) as u64;
    let bytes = buffer_bytes(l2)?;
    Ok(Box::new(L2Copy {
        src: ctx.alloc(bytes)?,
        dst: ctx.alloc(bytes)?,
        vectors: bytes as u64 / 16,
    }))
}

impl Pass for L2Copy<'_> {
    fn queue(
        &self,
        f: &Function<'_>,
        blocks: u32,
        shared: u32,
        passes: u32,
        stamps: &Buffer<'_>,
    ) -> Result<()> {
        for _ in 0..passes {
            f.launch_dram(blocks, shared, self.vectors, &self.src, &self.dst, stamps)?;
        }
        Ok(())
    }

    /// Sectors launched: a vector read and written is 32 bytes, one sector.
    fn work_per_pass(&self, blocks: u32) -> f64 {
        sectors_per_pass(self.vectors, blocks)
    }

    fn probe_passes(&self) -> u32 {
        1
    }

    fn max_passes(&self) -> u32 {
        MAX_PASSES
    }

    fn buffer_bytes(&self) -> Option<u64> {
        Some(self.vectors * 16)
    }
}

#[cfg(test)]
mod tests;
