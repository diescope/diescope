//! The Tensor workload: a matrix-multiply loop through the tensor cores, `mma.sync`
//! m16n8k16 with f16 inputs and f16 accumulators. The counter reads cycles the tensor
//! pipe was busy, so the work counted is the pipe-cycles the MMAs launched.

use super::{Pass, BLOCK, STAMP_END, STAMP_REGS, STAMP_START};
use crate::calibrate::launch::{Attribute, Buffer, Context, Function};
use anyhow::{Context as _, Result};
use std::fmt::Write as _;

/// The entry's name. Parameters as FP32's, so one launch serves both: `.u64 out`,
/// `.u32 iters`, `.u64 stamps`.
pub(in crate::calibrate) const ENTRY: &str = "mma_f16";

/// Independent accumulator chains per warp: enough to cover MMA latency with 32 warps an SM.
const CHAINS: u32 = 8;

/// MMAs per chain per pass of the loop.
const UNROLL: u32 = 16;

/// MMAs one warp does in one pass.
const MMA_PER_PASS: u64 = (CHAINS * UNROLL) as u64;

/// Warps in a block.
const WARPS: u64 = (BLOCK / 32) as u64;

/// The loop: `CHAINS` independent f16 accumulators per warp, each updated by `UNROLL` MMAs
/// a pass, `iters` passes. B is zero, so the accumulators keep their distinct starting
/// values and stay finite. The starts differ, or the compiler merges the chains, and every
/// accumulator is folded into a store that never happens, or it drops the work.
pub(in crate::calibrate) fn ptx() -> String {
    let regs = CHAINS * 2;
    let mut p = String::from(".version 7.0\n.target sm_80\n.address_size 64\n");
    let _ = writeln!(
        p,
        "\n.visible .entry {ENTRY}(.param .u64 out, .param .u32 iters, .param .u64 stamps)\n{{"
    );
    p.push_str(STAMP_REGS);
    let _ = writeln!(p, "    .reg .pred %p<3>;");
    let _ = writeln!(p, "    .reg .b32 %r<5>, %a<4>, %b<2>, %x<2>, %c<{regs}>;");
    let _ = writeln!(p, "    .reg .b64 %rd<5>;");
    let _ = writeln!(p, "    ld.param.u32 %r1, [iters];");
    let _ = writeln!(p, "    mov.u32 %r2, %tid.x;");
    let _ = writeln!(p, "    and.b32 %r4, %r2, 1023;");
    let _ = writeln!(p, "    shl.b32 %x0, %r4, 16;");
    let _ = writeln!(p, "    or.b32 %r4, %r4, %x0;");
    for i in 0..4 {
        let _ = writeln!(p, "    add.u32 %a{i}, %r4, {};", i * 0x1_0001);
    }
    let _ = writeln!(p, "    mov.b32 %b0, 0;\n    mov.b32 %b1, 0;");
    for k in 0..regs {
        let _ = writeln!(p, "    mov.b32 %c{k}, 0x{:08X};", (0x3C00 + k) * 0x1_0001);
    }
    let _ = writeln!(p, "    mov.u32 %r3, 0;");
    p.push_str(STAMP_START);
    let _ = writeln!(p, "LOOP:");
    for _ in 0..UNROLL {
        for c in 0..CHAINS {
            let acc = format!("%c{}, %c{}", 2 * c, 2 * c + 1);
            let _ = writeln!(
                p,
                "    mma.sync.aligned.m16n8k16.row.col.f16.f16.f16.f16 {{{acc}}}, \
                 {{%a0, %a1, %a2, %a3}}, {{%b0, %b1}}, {{{acc}}};"
            );
        }
    }
    let _ = writeln!(p, "    add.u32 %r3, %r3, 1;");
    let _ = writeln!(p, "    setp.lt.u32 %p1, %r3, %r1;");
    let _ = writeln!(p, "    @%p1 bra LOOP;");
    p.push_str(STAMP_END);
    let _ = writeln!(p, "    mov.b32 %x0, 0;");
    for k in 0..regs {
        let _ = writeln!(p, "    xor.b32 %x0, %x0, %c{k};");
    }
    // The starts are positive and finite, so the fold has no sign bit.
    let _ = writeln!(p, "    setp.eq.u32 %p2, %x0, 0xFFFFFFFF;");
    let _ = writeln!(p, "    @!%p2 bra DONE;");
    let _ = writeln!(p, "    ld.param.u64 %rd1, [out];");
    let _ = writeln!(p, "    cvta.to.global.u64 %rd2, %rd1;");
    let _ = writeln!(p, "    mul.wide.u32 %rd3, %r2, 4;");
    let _ = writeln!(p, "    add.u64 %rd4, %rd2, %rd3;");
    let _ = writeln!(p, "    st.global.b32 [%rd4], %x0;");
    let _ = writeln!(p, "DONE:");
    let _ = writeln!(p, "    ret;\n}}");
    p
}

/// The pipe-cycles `blocks` blocks launch in one pass: every warp of each does its MMAs,
/// each `per_mma` pipe-cycles.
fn pipe_cycles_per_pass(blocks: u32, per_mma: f64) -> f64 {
    f64::from(blocks) * (WARPS * MMA_PER_PASS) as f64 * per_mma
}

/// The loop's buffer: a slot per thread of every SM, which only the guarded store writes.
struct Mma<'c> {
    out: Buffer<'c>,
    /// Pipe-cycles one MMA counts.
    per_mma: f64,
}

/// The pipe-cycles an MMA counts, from the row's `per_step`.
fn per_mma(per_step: Option<f64>) -> Result<f64> {
    per_step.context("the Tensor row has no pipe-cycles per MMA")
}

pub(in crate::calibrate) fn prepare<'c>(
    ctx: &'c Context,
    per_step: Option<f64>,
) -> Result<Box<dyn Pass + 'c>> {
    let per_mma = per_mma(per_step)?;
    let sms = ctx.attribute(Attribute::MultiprocessorCount)? as usize;
    Ok(Box::new(Mma {
        out: ctx.alloc(BLOCK as usize * sms * 4)?,
        per_mma,
    }))
}

impl Pass for Mma<'_> {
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
        pipe_cycles_per_pass(blocks, self.per_mma)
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
