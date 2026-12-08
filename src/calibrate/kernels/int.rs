//! PTX for the Int/logic workload: a ring of 32-bit unsigned minimums, whose work is
//! counted in thread instructions launched. Minimums, because ptxas keeps one `IMNMX`
//! (`VIMNMX` on sm_90 and later) a step on every target, where it fuses xors into fewer
//! `LOP3`s, which retire at half the ALU pipe's rate on Blackwell, and turns half the adds
//! into `IMAD`s, which run on the FMA pipe.

use super::{Pass, BLOCK, STAMP_END, STAMP_REGS, STAMP_START};
use crate::calibrate::launch::{Attribute, Buffer, Context, Function};
use anyhow::{Context as _, Result};
use std::fmt::Write as _;

/// Independent chains per thread: enough to cover ALU latency with 32 warps an SM.
const CHAINS: u32 = 8;

/// Minimum steps per chain per pass of the loop.
const UNROLL: u32 = 32;

/// Minimums one thread issues in one pass: one a step. The loop's own counter and compare
/// are the ALU instructions a pass counts beyond these on architectures where they don't
/// compile to uniform ops, so a row's `per_step` is this plus them (`kernels::MEASURED`).
/// The test `the_loop_compiles_to_the_minimums_counted` checks the count where ptxas is
/// installed.
pub(in crate::calibrate) const MINIMUMS_PER_PASS: u64 = (CHAINS * UNROLL) as u64;

/// The entry's name. Parameters: `.u64 out`, `.u32 iters`, `.u64 stamps`.
pub(in crate::calibrate) const ENTRY: &str = "int_alu";

const ENTRY_PARAMS: &str = ".param .u64 out, .param .u32 iters, .param .u64 stamps";

/// The loop: `CHAINS` values per thread in a ring, each step `x[c] = min(x[c], x[c+1])` in
/// turn, `UNROLL` times, repeated `iters` times.
pub(in crate::calibrate) fn int_ptx() -> String {
    let mut p = String::from(".version 7.0\n.target sm_75\n.address_size 64\n");
    let _ = writeln!(p, "\n.visible .entry {ENTRY}({ENTRY_PARAMS})\n{{");
    p.push_str(STAMP_REGS);
    let _ = writeln!(p, "    .reg .pred %p<3>;");
    let _ = writeln!(p, "    .reg .b32 %x<{}>;", CHAINS + 1);
    let _ = writeln!(p, "    .reg .b32 %r<4>;");
    let _ = writeln!(p, "    .reg .b64 %rd<5>;");
    let _ = writeln!(p, "    ld.param.u32 %r1, [iters];");
    let _ = writeln!(p, "    mov.u32 %r2, %tid.x;");
    for c in 1..=CHAINS {
        let _ = writeln!(p, "    add.u32 %x{c}, %r2, {c};");
    }
    let _ = writeln!(p, "    mov.u32 %r3, 0;");
    p.push_str(STAMP_START);
    let _ = writeln!(p, "LOOP:");
    for _ in 0..UNROLL {
        for c in 1..=CHAINS {
            let next = c % CHAINS + 1;
            let _ = writeln!(p, "    min.u32 %x{c}, %x{c}, %x{next};");
        }
    }
    let _ = writeln!(p, "    add.u32 %r3, %r3, 1;");
    let _ = writeln!(p, "    setp.lt.u32 %p1, %r3, %r1;");
    let _ = writeln!(p, "    @%p1 bra LOOP;");
    p.push_str(STAMP_END);
    for c in 2..=CHAINS {
        let _ = writeln!(p, "    xor.b32 %x1, %x1, %x{c};");
    }
    // Stores on one value in 2^32, so the work can't be dropped.
    let _ = writeln!(p, "    setp.eq.u32 %p2, %x1, 0x9E3779B9;");
    let _ = writeln!(p, "    @!%p2 bra DONE;");
    let _ = writeln!(p, "    ld.param.u64 %rd1, [out];");
    let _ = writeln!(p, "    cvta.to.global.u64 %rd2, %rd1;");
    let _ = writeln!(p, "    mul.wide.u32 %rd3, %r2, 4;");
    let _ = writeln!(p, "    add.u64 %rd4, %rd2, %rd3;");
    let _ = writeln!(p, "    st.global.u32 [%rd4], %x1;");
    let _ = writeln!(p, "DONE:");
    let _ = writeln!(p, "    ret;\n}}");
    p
}

/// The loop's buffer: a slot per thread of every SM, which only a rare value is stored to.
struct Alu<'c> {
    out: Buffer<'c>,
    /// Thread instructions a pass counts.
    per_pass: f64,
}

/// The instructions a pass counts, from the row's `per_step`.
fn per_pass(per_step: Option<f64>) -> Result<f64> {
    per_step.context("the Int/logic row has no instructions per pass")
}

pub(in crate::calibrate) fn prepare<'c>(
    ctx: &'c Context,
    per_step: Option<f64>,
) -> Result<Box<dyn Pass + 'c>> {
    let per_pass = per_pass(per_step)?;
    let sms = ctx.attribute(Attribute::MultiprocessorCount)? as usize;
    Ok(Box::new(Alu {
        out: ctx.alloc(BLOCK as usize * sms * 4)?,
        per_pass,
    }))
}

impl Pass for Alu<'_> {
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
        f64::from(blocks) * f64::from(BLOCK) * self.per_pass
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
