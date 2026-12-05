//! The DRAM workload: a stream copy of two buffers far larger than L2, so reads and writes
//! reach memory. Its work is the bytes moved: each 16-byte vector is read once and written
//! once.

use super::{Pass, STAMP_END, STAMP_REGS, STAMP_START};
use crate::calibrate::launch::{Attribute, Buffer, Context, Function};
use anyhow::{bail, Result};
use std::fmt::Write as _;

/// The entry's name. Parameters: `.u64 src`, `.u64 dst`, `.u64 n` (16-byte vectors to
/// copy), `.u64 stamps`.
pub(in crate::calibrate) const ENTRY: &str = "dram_copy";

/// Copies in one batch at most: a copy takes microseconds, so a batch needs far fewer, and
/// this stops an absurd rate from queuing billions of launches.
const MAX_PASSES: u32 = 10_000;

/// A stream copy: `dst[i] = src[i]` for `n` 16-byte vectors, grid-stride, so any number of
/// blocks covers all of it.
pub(in crate::calibrate) fn ptx() -> String {
    let mut p = String::from(".version 7.0\n.target sm_75\n.address_size 64\n");
    let _ = write!(
        p,
        "
.visible .entry {ENTRY}(.param .u64 src, .param .u64 dst, .param .u64 n, .param .u64 stamps)
{{
{STAMP_REGS}    .reg .pred %p<2>;
    .reg .b32 %r<9>;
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
    add.u64 %rd4, %rd4, %rd5;
    mul.wide.u32 %rd6, %r2, %r4;
{STAMP_START}LOOP:
    setp.ge.u64 %p1, %rd4, %rd3;
    @%p1 bra DONE;
    shl.b64 %rd7, %rd4, 4;
    add.u64 %rd8, %rd1, %rd7;
    ld.global.v4.u32 {{%r5, %r6, %r7, %r8}}, [%rd8];
    add.u64 %rd9, %rd2, %rd7;
    st.global.v4.u32 [%rd9], {{%r5, %r6, %r7, %r8}};
    add.u64 %rd4, %rd4, %rd6;
    bra LOOP;
DONE:
{STAMP_END}    ret;
}}
"
    );
    p
}

/// Each buffer must be at least this many times L2, or the copy runs from cache and
/// moves fewer DRAM bytes than the work count says.
const MIN_L2_MULTIPLE: u64 = 4;

/// Bytes in each of the two buffers: far larger than L2 (8 times, at least 256 MB) so the
/// copy misses it, but no more than a quarter of free memory, in whole 16-byte vectors.
/// An error when that leaves under `MIN_L2_MULTIPLE` times L2.
fn buffer_bytes(l2: u64, free: u64) -> Result<usize> {
    let bytes = (8 * l2).max(256 << 20).min(free / 4) / 16 * 16;
    let required = MIN_L2_MULTIPLE * l2;
    if bytes < required {
        bail!(
            "the copy needs buffers of at least {required} bytes ({MIN_L2_MULTIPLE} times L2), \
             but a quarter of the {free} free bytes of device memory is {}",
            free / 4
        );
    }
    Ok(bytes as usize)
}

/// The copy's buffers on a context.
pub(in crate::calibrate) struct Copy<'c> {
    src: Buffer<'c>,
    dst: Buffer<'c>,
    vectors: u64,
}

pub(in crate::calibrate) fn prepare<'c>(
    ctx: &'c Context,
    _: Option<f64>,
) -> Result<Box<dyn Pass + 'c>> {
    let l2 = ctx.attribute(Attribute::L2CacheSize)?.max(0) as u64;
    let bytes = buffer_bytes(l2, ctx.free_memory()? as u64)?;
    Ok(Box::new(Copy {
        src: ctx.alloc(bytes)?,
        dst: ctx.alloc(bytes)?,
        vectors: bytes as u64 / 16,
    }))
}

impl Pass for Copy<'_> {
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

    fn work_per_pass(&self, _: u32) -> f64 {
        self.vectors as f64 * 32.0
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
