//! The Load/store workload: a copy of words within shared memory, from one buffer to
//! another and back. Each thread works on consecutive words, so a warp reads and writes 32
//! consecutive banks, with no conflicts. Loads and stores are `volatile`, so the compiler
//! keeps every one. The counter counts warp instructions, so the work counted is the LSU
//! warp instructions launched.

use super::{Pass, BLOCK, STAMP_END, STAMP_REGS, STAMP_START};
use crate::calibrate::launch::{Attribute, Buffer, Context, Function};
use anyhow::Result;
use std::fmt::Write as _;

/// The entry's name. Parameters as FP32's, so one launch serves both: `.u64 out` (unused),
/// `.u32 iters`, `.u64 stamps`.
pub(in crate::calibrate) const ENTRY: &str = "lsu_copy";

/// Independent load-store pairs per thread per step: rows of each buffer.
const ROWS: u32 = 4;

/// Steps per pass of the loop. The buffers swap roles each step.
const UNROLL: u32 = 16;

/// Warp instructions one warp issues in one pass: a load and a store per row per step.
const WARP_INSTRUCTIONS_PER_PASS: u64 = (ROWS * UNROLL * 2) as u64;

/// Warps in a block.
const WARPS: u64 = (BLOCK / 32) as u64;

/// Bytes in a row of a buffer: a word per thread.
const ROW_BYTES: u32 = BLOCK * 4;

/// The loop: `UNROLL` steps of `ROWS` independent copies between two buffers in shared
/// memory, repeated `iters` times.
pub(in crate::calibrate) fn ptx() -> String {
    let mut p = String::from(".version 7.0\n.target sm_75\n.address_size 64\n");
    let buffer = ROWS * ROW_BYTES;
    let _ = writeln!(
        p,
        "\n.extern .shared .align 16 .b8 smem[];\n\
         .visible .entry {ENTRY}(.param .u64 out, .param .u32 iters, .param .u64 stamps)\n{{"
    );
    p.push_str(STAMP_REGS);
    let _ = writeln!(p, "    .reg .pred %p<2>;");
    let _ = writeln!(p, "    .reg .b32 %r<{}>;", ROWS + 6);
    let _ = writeln!(p, "    ld.param.u32 %r1, [iters];");
    let _ = writeln!(p, "    mov.u32 %r2, %tid.x;");
    let _ = writeln!(p, "    shl.b32 %r2, %r2, 2;");
    let _ = writeln!(p, "    mov.u32 %r3, smem;");
    let _ = writeln!(p, "    add.u32 %r3, %r3, %r2;");
    let _ = writeln!(p, "    add.u32 %r4, %r3, {buffer};");
    let _ = writeln!(p, "    mov.u32 %r5, 0;");
    p.push_str(STAMP_START);
    let _ = writeln!(p, "LOOP:");
    for step in 0..UNROLL {
        let (from, to) = if step % 2 == 0 { (3, 4) } else { (4, 3) };
        for row in 0..ROWS {
            let (at, v) = (row * ROW_BYTES, 6 + row);
            let _ = writeln!(p, "    ld.volatile.shared.u32 %r{v}, [%r{from}+{at}];");
        }
        for row in 0..ROWS {
            let (at, v) = (row * ROW_BYTES, 6 + row);
            let _ = writeln!(p, "    st.volatile.shared.u32 [%r{to}+{at}], %r{v};");
        }
    }
    let _ = writeln!(p, "    add.u32 %r5, %r5, 1;");
    let _ = writeln!(p, "    setp.lt.u32 %p1, %r5, %r1;");
    let _ = writeln!(p, "    @%p1 bra LOOP;");
    p.push_str(STAMP_END);
    let _ = writeln!(p, "    ret;\n}}");
    p
}

/// The launch's `out` argument, which this kernel never writes: sized as FP32's, the
/// launch checks it.
pub(in crate::calibrate) struct Copy<'c> {
    out: Buffer<'c>,
}

pub(in crate::calibrate) fn prepare<'c>(
    ctx: &'c Context,
    _: Option<f64>,
) -> Result<Box<dyn Pass + 'c>> {
    let sms = ctx.attribute(Attribute::MultiprocessorCount)? as usize;
    Ok(Box::new(Copy {
        out: ctx.alloc(BLOCK as usize * sms * 4)?,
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
        f.launch_fp32(blocks, shared, passes, &self.out, stamps)
    }

    fn work_per_pass(&self, blocks: u32) -> f64 {
        f64::from(blocks) * WARPS as f64 * WARP_INSTRUCTIONS_PER_PASS as f64
    }

    fn probe_passes(&self) -> u32 {
        1000
    }

    fn max_passes(&self) -> u32 {
        u32::MAX / 2
    }
}

#[cfg(test)]
mod tests;
