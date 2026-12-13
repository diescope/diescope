//! The L1 workload: a 128-bit copy within shared memory, from one buffer to another and
//! back. Each thread moves 16 bytes, so a warp's access is 512 bytes of 32 consecutive
//! 16-byte slots: four wavefronts of the LSU data path, with no bank conflicts. Loads and
//! stores are `volatile`, so the compiler keeps every one. The counter counts wavefronts,
//! so the work counted is the wavefronts launched.

use super::{shared_copy, Pass, BLOCK, STAMP_END, STAMP_REGS, STAMP_START};
use crate::calibrate::launch::Context;
use anyhow::Result;
use std::fmt::Write as _;

/// The entry's name. Parameters as FP32's, so one launch serves both: `.u64 out` (unused),
/// `.u32 iters`, `.u64 stamps`.
pub(in crate::calibrate) const ENTRY: &str = "l1_copy";

/// Rows of each buffer, a 16-byte slot per thread each: one keeps both buffers within the
/// 48 KB of dynamic shared memory every GPU gives a block without opting in.
const ROWS: u32 = 1;

/// Steps per pass of the loop. The buffers swap roles each step.
const UNROLL: u32 = 16;

/// Bytes a thread moves per access.
const SLOT_BYTES: u32 = 16;

/// Wavefronts a warp access takes: 512 bytes over the 128 B an SM cycle the path moves.
/// Calibrate refuses 7.5, the one family whose wavefront is 64 bytes.
const WAVEFRONTS_PER_ACCESS: u64 = (32 * SLOT_BYTES / 128) as u64;

/// Wavefronts one warp launches in one pass: a load and a store per row per step.
const WAVEFRONTS_PER_PASS: u64 = (ROWS * UNROLL * 2) as u64 * WAVEFRONTS_PER_ACCESS;

/// Bytes in a row of a buffer.
const ROW_BYTES: u32 = BLOCK * SLOT_BYTES;

/// The loop: `UNROLL` steps of `ROWS` copies of 16 bytes a thread between two buffers in
/// shared memory, repeated `iters` times.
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
    let _ = writeln!(p, "    .reg .b32 %r<{}>;", 6 + 4 * ROWS);
    let _ = writeln!(p, "    ld.param.u32 %r1, [iters];");
    let _ = writeln!(p, "    mov.u32 %r2, %tid.x;");
    let _ = writeln!(p, "    shl.b32 %r2, %r2, 4;");
    let _ = writeln!(p, "    mov.u32 %r3, smem;");
    let _ = writeln!(p, "    add.u32 %r3, %r3, %r2;");
    let _ = writeln!(p, "    add.u32 %r4, %r3, {buffer};");
    let _ = writeln!(p, "    mov.u32 %r5, 0;");
    p.push_str(STAMP_START);
    let _ = writeln!(p, "LOOP:");
    for step in 0..UNROLL {
        let (from, to) = if step % 2 == 0 { (3, 4) } else { (4, 3) };
        for row in 0..ROWS {
            let (at, v) = (row * ROW_BYTES, 6 + 4 * row);
            let regs = format!("{{%r{v}, %r{}, %r{}, %r{}}}", v + 1, v + 2, v + 3);
            let _ = writeln!(p, "    ld.volatile.shared.v4.u32 {regs}, [%r{from}+{at}];");
        }
        for row in 0..ROWS {
            let (at, v) = (row * ROW_BYTES, 6 + 4 * row);
            let regs = format!("{{%r{v}, %r{}, %r{}, %r{}}}", v + 1, v + 2, v + 3);
            let _ = writeln!(p, "    st.volatile.shared.v4.u32 [%r{to}+{at}], {regs};");
        }
    }
    let _ = writeln!(p, "    add.u32 %r5, %r5, 1;");
    let _ = writeln!(p, "    setp.lt.u32 %p1, %r5, %r1;");
    let _ = writeln!(p, "    @%p1 bra LOOP;");
    p.push_str(STAMP_END);
    let _ = writeln!(p, "    ret;\n}}");
    p
}

pub(in crate::calibrate) fn prepare<'c>(
    ctx: &'c Context,
    _: Option<f64>,
) -> Result<Box<dyn Pass + 'c>> {
    shared_copy(ctx, WAVEFRONTS_PER_PASS)
}

#[cfg(test)]
mod tests;
