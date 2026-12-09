//! The workloads, one entry of `WORKLOADS` each: its kernel, how a pass launches it and
//! how much work a pass counts, how its loads are judged and what each load implies.
//! This file holds what they share (the stamps) and FP32: a fused multiply-add loop whose
//! work is counted in FLOPs launched. Each other unit's kernel is in `kernels/<unit>.rs`.
//! Each kernel writes per-block stamps that say when and where each block ran.
//!
//! The text is built here and loaded by the driver (`launch.rs`), which compiles it for
//! the GPU it runs on, so no CUDA toolkit is needed at run time. PTX 7.0 for `sm_75`
//! loads on R450 drivers and later.

use super::backend::Backend;
use super::judge::{self, Geometry, Judged, Point};
use super::launch::{Buffer, Context, Function};
use anyhow::Result;
use std::fmt::Write as _;

pub(super) mod dram;
pub(super) mod int;
pub(super) mod l1;
pub(super) mod l2;
pub(super) mod lsu;
pub(super) mod tensor;

/// What a workload gives the rig: how it queues `passes` of itself and what they count.
/// A pass is the unit of sizing: the rig picks how many make a batch of about 20 ms.
pub(super) trait Pass<B: Backend = Context> {
    /// Queues `passes` on `blocks` SMs, on the default stream. Buffers stay allocated until
    /// the work finishes, since a buffer waits for the context before it is freed.
    fn queue(
        &self,
        f: &B::Function<'_>,
        blocks: u32,
        shared: u32,
        passes: u32,
        stamps: &B::Buffer<'_>,
    ) -> Result<()>;
    /// The work `passes` count on `blocks` SMs: FLOPs for FP32, bytes for DRAM.
    fn work(&self, blocks: u32, passes: u32) -> f64 {
        self.work_per_pass(blocks) * f64::from(passes)
    }
    fn work_per_pass(&self, blocks: u32) -> f64;
    /// Passes of the timing launch that sizes a batch.
    fn probe_passes(&self) -> u32;
    /// The most passes a batch may hold.
    fn max_passes(&self) -> u32;
    /// Bytes in each buffer the workload moves, when it has buffers to size.
    fn buffer_bytes(&self) -> Option<u64> {
        None
    }
}

/// Allocates a workload's buffers, given the row's `per_step`.
pub(super) type Prepare = for<'c> fn(&'c Context, Option<f64>) -> Result<Box<dyn Pass + 'c>>;

/// One unit's workload.
pub(super) struct Workload {
    /// The unit's name in the table.
    pub(super) unit: &'static str,
    /// Where the unit's loads are in a recording.
    pub(super) recording_key: &'static str,
    pub(super) entry: &'static str,
    pub(super) ptx: fn() -> String,
    pub(super) prepare: Prepare,
    pub(super) judge: fn(&[Point], Geometry) -> Judged,
    /// What a load implies, under the record's name for it.
    pub(super) implied: fn(&Point, Geometry) -> Option<(&'static str, f64)>,
}

/// The compute capabilities a row applies to.
#[derive(Clone, Copy)]
pub(super) enum On {
    Cc(i32, i32),
    /// A GPU with no compute capability, by its unit table's key (AMD's gfx target).
    Table(&'static str),
    /// Every one `judge::lanes_per_sm` knows.
    EveryFp32Cc,
}

/// A unit's workload as measured on some compute capabilities: the least it must read at
/// full load there.
pub(super) struct Measured {
    pub(super) unit: &'static str,
    pub(super) on: On,
    pub(super) ceiling_pct: f64,
    /// The run dir and source that set the ceiling and `per_step`. Read by a test.
    #[allow(dead_code)]
    pub(super) set_by: &'static str,
    /// What the workload's work count takes from the architecture: Int/logic's thread
    /// instructions a pass counts on the ALU pipe, Tensor's pipe-cycles an MMA keeps the
    /// pipes busy. `None` for a unit whose count is the same everywhere.
    pub(super) per_step: Option<f64>,
    /// Int/logic's thread instructions the ALU pipe retires per SM per cycle: the counter's
    /// 100%. Absent where no run has measured it, and the unit is then not calibrated.
    pub(super) alu_peak: Option<u32>,
    /// The fewest SMs a load has for its implied peak to count in the spread check: 1
    /// takes every load. A row raises it where the stamp clock of a small load disagrees
    /// with the counters' (`METHODOLOGY.md`, Calibration).
    pub(super) spread_min_sms: u32,
    /// Whether the ceiling was set from the run, not reached by the load: the unit's
    /// counter reads below its top at full load and the row says where it was set. A pass
    /// on such a row is labelled "peak unconfirmed" (`record::unconfirmed`).
    pub(super) peak_unconfirmed: bool,
    /// The family whose row this one copies, where no run has measured this compute
    /// capability: its numbers are a starting value, and every output says so.
    pub(super) copied_from: Option<&'static str>,
}

/// Where each workload was measured and its minimum ceiling there, read by every judge
/// through `judge::ceiling`. A device with no row for a unit reads as not calibrated:
/// no verdict is better than a wrong one. To add an architecture, add its rows here.
pub(super) const MEASURED: [Measured; 42] = [
    Measured {
        unit: "FP32",
        set_by: "the earlier calibrate's SM_PIPE_CEILING_PCT; GB205 read 97.6% (RTX 5070 Ti Laptop, 2026-11-07, three runs)",
        on: On::EveryFp32Cc,
        ceiling_pct: 90.0,
        per_step: None,
        alu_peak: None,
        spread_min_sms: 1,
        peak_unconfirmed: false,
        copied_from: None,
    },
    Measured {
        unit: judge::dram::UNIT,
        set_by: "the earlier calibrate's MEMORY_CEILING_PCT; GB205 read 80.7% (RTX 5070 Ti Laptop, 2026-11-07, three runs)",
        on: On::EveryFp32Cc,
        ceiling_pct: 80.0,
        per_step: None,
        alu_peak: None,
        spread_min_sms: 1,
        peak_unconfirmed: false,
        copied_from: None,
    },
    Measured {
        unit: judge::int::UNIT,
        set_by: "GB205 read 98.6 to 98.7% (RTX 5070 Ti Laptop, 2026-11-07, three runs); its peak of 128 thread-instructions an SM cycle (4 warp instructions) is the counter's 100%: 98.40% read where 98.54% was implied in a quick run the same day; the loop counter and compare are uniform ops (UIADD3, UISETP) there, so a pass counts the minimums alone",
        on: On::Cc(12, 0),
        ceiling_pct: 90.0,
        per_step: Some(int::MINIMUMS_PER_PASS as f64),
        alu_peak: Some(128),
        spread_min_sms: 1,
        peak_unconfirmed: false,
        copied_from: None,
    },
    Measured {
        unit: judge::lsu::UNIT,
        set_by: "GB205 read 99.8% (RTX 5070 Ti Laptop, 2026-11-07, three runs)",
        on: On::Cc(12, 0),
        ceiling_pct: 90.0,
        per_step: None,
        alu_peak: None,
        spread_min_sms: 1,
        peak_unconfirmed: false,
        copied_from: None,
    },
    Measured {
        unit: judge::l1::UNIT,
        set_by: "starts at Load/store's 90%; GB205 read 99.78 to 99.81% at 1.00 wavefronts per SM per cycle (RTX 5070 Ti Laptop, 2026-12-04, three runs)",
        on: On::Cc(12, 0),
        ceiling_pct: 90.0,
        per_step: None,
        alu_peak: None,
        spread_min_sms: 1,
        peak_unconfirmed: false,
        copied_from: None,
    },
    Measured {
        unit: judge::l1::UNIT,
        set_by: "A10 read 99.75 to 99.77% at 1.00 wavefronts per SM per cycle, the implied peak 0.9999 to 1.0001 across its loads (A10, driver 580.119.02, 2026-12-05, three runs); the ceiling stays the 90% the row started at",
        on: On::Cc(8, 6),
        ceiling_pct: 90.0,
        per_step: None,
        alu_peak: None,
        spread_min_sms: 1,
        peak_unconfirmed: false,
        copied_from: None,
    },
    Measured {
        unit: judge::l1::UNIT,
        set_by: "A100 read 99.71% at 1.00 wavefronts per SM per cycle, the implied peak 0.9999 to 1.0002 across its loads (A100-SXM4-40GB, driver 580.119.02, 2026-12-05, three runs); the ceiling stays the 90% the row started at",
        on: On::Cc(8, 0),
        ceiling_pct: 90.0,
        per_step: None,
        alu_peak: None,
        spread_min_sms: 1,
        peak_unconfirmed: false,
        copied_from: None,
    },
    Measured {
        unit: judge::l1::UNIT,
        set_by: "H100 read 99.77 to 99.90% at 1.00 wavefronts per SM per cycle, the implied peak 0.9997 to 1.0014 across its loads (H100 PCIe, driver 580.119.02, 2026-12-05, three runs); the ceiling stays the 90% the row started at",
        on: On::Cc(9, 0),
        ceiling_pct: 90.0,
        per_step: None,
        alu_peak: None,
        spread_min_sms: 1,
        peak_unconfirmed: false,
        copied_from: None,
    },
    Measured {
        unit: judge::l1::UNIT,
        set_by: "L40S read 99.76% at 1.00 wavefronts per SM per cycle, the implied peak 0.9997 to 1.0001 across its loads (L40S, driver 595.91.07, 2026-12-05, three runs); the ceiling stays the 90% the row started at",
        on: On::Cc(8, 9),
        ceiling_pct: 90.0,
        per_step: None,
        alu_peak: None,
        spread_min_sms: 1,
        peak_unconfirmed: false,
        copied_from: None,
    },
    Measured {
        unit: judge::l1::UNIT,
        set_by: "Placeholder, copied from the (12, 0) row (RTX 5070 Ti Laptop, 2026-12-04): the first B200 run sets it; the 90% ceiling is Blackwell GB205's",
        on: On::Cc(10, 0),
        ceiling_pct: 90.0,
        per_step: None,
        alu_peak: None,
        spread_min_sms: 1,
        peak_unconfirmed: false,
        copied_from: Some("Blackwell"),
    },
    Measured {
        unit: judge::l1::UNIT,
        set_by: "B300 read 99.64% at 1.00 wavefronts per SM per cycle, the implied peak 0.9996 to 1.0024 across its loads (B300 SXM6, driver 580.196.07, 2026-12-05, two runs); the ceiling stays the 90% the row started at",
        on: On::Cc(10, 3),
        ceiling_pct: 90.0,
        per_step: None,
        alu_peak: None,
        spread_min_sms: 1,
        peak_unconfirmed: false,
        copied_from: None,
    },
    Measured {
        unit: judge::tensor::UNIT,
        set_by: "GB205 read 99.83% and 99.88% (RTX 5070 Ti Laptop, 2026-11-07, three runs); an MMA is 16 pipe-cycles, 4 on each of 4 pipes: one finished per 4.006 SM cycles at full load and the count ran at 3.99 times the SM cycles",
        on: On::Cc(12, 0),
        ceiling_pct: 90.0,
        per_step: Some(16.0),
        alu_peak: None,
        spread_min_sms: 1,
        peak_unconfirmed: false,
        copied_from: None,
    },
    Measured {
        unit: judge::l2::UNIT,
        set_by: "Set from the run, a lower bound, by the 9.0 row's rule (the largest multiple of 5 at or below the reading minus 2): the balanced load reads 80.78% at 46 SMs (counted over launched 1.0000, block coverage 0.923) on GB205 (RTX 5070 Ti Laptop, 2026-11-08, three runs); 80.78 - 2 = 78.78, so 75. Block coverage is below 1, so the reading stays a lower bound; was 70 from 80.8% on 2026-11-07",
        on: On::Cc(12, 0),
        ceiling_pct: 75.0,
        per_step: None,
        alu_peak: None,
        spread_min_sms: 1,
        peak_unconfirmed: true,
        copied_from: None,
    },
    Measured {
        unit: judge::int::UNIT,
        set_by: "starts at GB205's 90% (RTX 5070 Ti Laptop, 2026-11-07); the sm_86 loop's counter and compare are IADD3 and ISETP on the ALU pipe, so a pass counts 258 (ptxas 13.4); the peak of 64 thread-instructions an SM cycle is the counter's 100%: work over counter_pct, 72 SMs, clock_mhz and window_s gives 64.000 to 64.018 at 72, 36, 18 and 1 SMs on an A10 (2026-11-08, four runs); the counter read 99.75 to 99.78% at 72 SMs",
        on: On::Cc(8, 6),
        ceiling_pct: 90.0,
        per_step: Some(int::MINIMUMS_PER_PASS as f64 + 2.0),
        alu_peak: Some(64),
        spread_min_sms: 1,
        peak_unconfirmed: false,
        copied_from: None,
    },
    Measured {
        unit: judge::lsu::UNIT,
        set_by: "starts at GB205's 90% (RTX 5070 Ti Laptop, 2026-11-07); the sm_86 loop keeps 64 LDS and 64 STS a pass (ptxas 13.4); read 99.95 to 99.98% at 72 SMs on an A10 (2026-11-08, four runs)",
        on: On::Cc(8, 6),
        ceiling_pct: 90.0,
        per_step: None,
        alu_peak: None,
        spread_min_sms: 1,
        peak_unconfirmed: false,
        copied_from: None,
    },
    Measured {
        unit: judge::tensor::UNIT,
        set_by: "starts at GB205's 90% and 16 pipe-cycles an MMA (RTX 5070 Ti Laptop, 2026-11-07); the sm_86 loop keeps 128 HMMA.16816.F16 a pass (ptxas 13.4); counted over launched 1.00 and a peak of 4.00 active cycles an SM cycle, read 99.98% at 72 SMs on an A10 (2026-11-08, four runs)",
        on: On::Cc(8, 6),
        ceiling_pct: 90.0,
        per_step: Some(16.0),
        alu_peak: None,
        spread_min_sms: 1,
        peak_unconfirmed: false,
        copied_from: None,
    },
    Measured {
        unit: judge::l2::UNIT,
        set_by: "Set from the run, a lower bound, by the 9.0 row's rule (at least 2 points below the reading, in steps of 5): the assumed peak doubles from 1 to 2 sectors per slice per L2 cycle, so the percentage halves, and the balanced load reads 61.6 to 61.8% at 72 SMs (123.29 to 123.55 before the halving) on an A10 (2026-11-08, eight runs); block coverage is 0.92 at 72 SMs, so the reading stays a lower bound",
        on: On::Cc(8, 6),
        ceiling_pct: 55.0,
        per_step: None,
        alu_peak: None,
        spread_min_sms: 1,
        peak_unconfirmed: true,
        copied_from: None,
    },
    Measured {
        unit: judge::int::UNIT,
        set_by: "A100 reads 99.68 to 99.70% (A100-SXM4-40GB, 2026-11-08, four runs); the ceiling is GB205's (RTX 5070 Ti Laptop, 2026-11-07). ptxas -arch=sm_80 compiles the loop counter and compare to IADD3 and ISETP, two ALU ops beside the 256 IMNMX. ALU peak 64 per SM cycle: four Int/logic loads on an A100 (2026-11-08, one run) imply 64.02, 64.00, 64.00 and 64.00",
        on: On::Cc(8, 0),
        alu_peak: Some(64),
        spread_min_sms: 1,
        peak_unconfirmed: false,
        copied_from: None,
        ceiling_pct: 90.0,
        per_step: Some(int::MINIMUMS_PER_PASS as f64 + 2.0),
    },
    Measured {
        unit: judge::lsu::UNIT,
        set_by: "A100 reads 99.83 to 99.85% (A100-SXM4-40GB, 2026-11-08, four runs); the ceiling is GB205's (RTX 5070 Ti Laptop, 2026-11-07). ptxas -arch=sm_80 keeps 64 LDS and 64 STS",
        on: On::Cc(8, 0),
        alu_peak: None,
        spread_min_sms: 1,
        peak_unconfirmed: false,
        copied_from: None,
        ceiling_pct: 90.0,
        per_step: None,
    },
    Measured {
        unit: judge::tensor::UNIT,
        set_by: "A100 reads 99.83 to 99.86% with 8 pipe-cycles an MMA (A100-SXM4-40GB, 2026-11-08, four runs); the ceiling is GB205's (RTX 5070 Ti Laptop, 2026-11-07). 8 is GA100's 1024 FP16 FMA per SM per clock against GB205's 512",
        on: On::Cc(8, 0),
        alu_peak: None,
        spread_min_sms: 1,
        peak_unconfirmed: false,
        copied_from: None,
        ceiling_pct: 90.0,
        per_step: Some(8.0),
    },
    Measured {
        unit: judge::l2::UNIT,
        set_by: "Set from the run, a lower bound, by the rule the 9.0 row states (at least 2 points below the reading, in steps of 5): the balanced load reads 42.318% at 108 SMs, 40.244 at 54, 26.103 at 27 and 0.990 at 1 (counted over launched 1.00 at every count, implied peak spread 0.0%) on an A100 (2026-11-09, one run); 42.318 - 2 = 40.318, so 40, unchanged, and the balanced load reads within 0.3 points of the earlier load. Earlier load: A100 reads 42.10 to 42.11% at 108 SMs (2026-11-08, four runs: 42.1% at 108, 40.45% at 54, 26.2% at 27). The kernel gives some SMs no work (block coverage 0.838 at 108 SMs), so the SMs may reach more of the SM-sourced counter's peak, which covers both L2 partitions",
        on: On::Cc(8, 0),
        alu_peak: None,
        spread_min_sms: 1,
        peak_unconfirmed: true,
        copied_from: None,
        ceiling_pct: 40.0,
        per_step: None,
    },
    Measured {
        unit: judge::int::UNIT,
        set_by: "ALU peak 64 per SM cycle: the four Int/logic loads at 114 SMs imply 63.998, 63.998, 63.998 and 63.999 (H100 PCIe, 2026-11-08, one run); the ceiling is GB205's 90% (RTX 5070 Ti Laptop, 2026-11-07), the reading 99.98%; the loop counter is a uniform op (UIADD3) and its compare an ALU op (ISETP) on sm_90, so a pass counts 256 minimums and one more",
        on: On::Cc(9, 0),
        ceiling_pct: 90.0,
        alu_peak: Some(64),
        spread_min_sms: 1,
        peak_unconfirmed: false,
        copied_from: None,
        per_step: Some(int::MINIMUMS_PER_PASS as f64 + 1.0),
    },
    Measured {
        unit: judge::lsu::UNIT,
        set_by: "starting ceiling from GB205's (RTX 5070 Ti Laptop, 2026-11-07), before any H100 run",
        on: On::Cc(9, 0),
        ceiling_pct: 90.0,
        alu_peak: None,
        spread_min_sms: 1,
        peak_unconfirmed: false,
        copied_from: None,
        per_step: None,
    },
    Measured {
        unit: judge::tensor::UNIT,
        set_by: "6 pipe-cycles an MMA: the count read 0.375 of the 16 per MMA the first run assumed at all four loads (0.3751, 0.3750, 0.3751 and 0.3750), 16 times 0.375 is 6 (H100 PCIe, 2026-11-08, one run), which then reads the peak at 4.00 active cycles per SM per cycle; the reading is 99.49% against GB205's 90% ceiling (RTX 5070 Ti Laptop, 2026-11-07); the kernel stays mma.sync (HMMA.16816.F16, no HGMMA) on sm_90",
        on: On::Cc(9, 0),
        ceiling_pct: 90.0,
        alu_peak: None,
        spread_min_sms: 28,
        peak_unconfirmed: false,
        copied_from: None,
        per_step: Some(6.0),
    },
    Measured {
        unit: judge::l2::UNIT,
        set_by: "Set from the run, a lower bound, by the rule that at least 2 points below the reading, in steps of 5, as the A100 row did (42.1 to 40): the balanced load reads 62.54% at 114 SMs (counted over launched 1.0001, block coverage 0.718) on an H100 PCIe (2026-11-08, one run); 62.54 - 2 = 60.54, so 60. Block coverage is below 1 and the cause is not shown (every thread has work: 409,600 vectors over 116,736 threads), so the reading stays a lower bound; was 55 from 60.59% on the same card, same day",
        on: On::Cc(9, 0),
        ceiling_pct: 60.0,
        alu_peak: None,
        spread_min_sms: 1,
        peak_unconfirmed: true,
        copied_from: None,
        per_step: None,
    },
    Measured {
        unit: judge::int::UNIT,
        set_by: "starts at GB205's 90% (RTX 5070 Ti Laptop, 2026-11-07); the sm_89 loop's counter and compare are IADD3 and ISETP on the ALU pipe, so a pass counts 258 (ptxas 13.4); ALU peak 64 per SM cycle: the 71, 35 and 1 SM loads imply 63.9987, 63.9988 and 63.9962 on an L40S (2026-11-08; the 142 SM load idled between batches there); the L40S reads 99.76 to 99.78% at 142 SMs (2026-11-08, four runs)",
        on: On::Cc(8, 9),
        spread_min_sms: 1,
        peak_unconfirmed: false,
        copied_from: None,
        alu_peak: Some(64),
        ceiling_pct: 90.0,
        per_step: Some(int::MINIMUMS_PER_PASS as f64 + 2.0),
    },
    Measured {
        unit: judge::lsu::UNIT,
        set_by: "starts at GB205's 90% (RTX 5070 Ti Laptop, 2026-11-07); the sm_89 loop keeps 64 LDS and 64 STS a pass (ptxas 13.4); read 99.96 to 99.98% at 142 SMs on an L40S (2026-11-08, four runs)",
        on: On::Cc(8, 9),
        spread_min_sms: 1,
        peak_unconfirmed: false,
        copied_from: None,
        alu_peak: None,
        ceiling_pct: 90.0,
        per_step: None,
    },
    Measured {
        unit: judge::tensor::UNIT,
        set_by: "starts at GB205's 90% and 16 pipe-cycles an MMA (RTX 5070 Ti Laptop, 2026-11-07); counted over launched 1.00 at every load through the _v2 counters and a peak of 4.00 active cycles an SM cycle, read 99.96 to 99.97% at 142 SMs on an L40S (2026-11-08, four runs)",
        on: On::Cc(8, 9),
        spread_min_sms: 1,
        peak_unconfirmed: false,
        copied_from: None,
        alu_peak: None,
        ceiling_pct: 90.0,
        per_step: Some(16.0),
    },
    Measured {
        unit: judge::l2::UNIT,
        set_by: "starts at GB205's 70% (RTX 5070 Ti Laptop, 2026-11-07); a lower bound: read 78.80 to 78.84% at 142 SMs on an L40S (2026-11-08, four runs), with block coverage 0.864 at 142 SMs",
        on: On::Cc(8, 9),
        spread_min_sms: 1,
        peak_unconfirmed: true,
        copied_from: None,
        alu_peak: None,
        ceiling_pct: 70.0,
        per_step: None,
    },
    Measured {
        unit: judge::int::UNIT,
        set_by: "Placeholder, copied from the (9, 0) row (H100 PCIe, 2026-11-08): the first B200 run sets it; the ALU peak 64 per SM cycle and the 257 thread instructions a pass are Hopper's, unmeasured on compute 10.0",
        on: On::Cc(10, 0),
        ceiling_pct: 90.0,
        alu_peak: Some(64),
        spread_min_sms: 1,
        peak_unconfirmed: false,
        copied_from: Some("Hopper"),
        per_step: Some(int::MINIMUMS_PER_PASS as f64 + 1.0),
    },
    Measured {
        unit: judge::lsu::UNIT,
        set_by: "Placeholder, copied from the (9, 0) row (H100 PCIe, 2026-11-08): the first B200 run sets it; the 90% ceiling is Hopper's",
        on: On::Cc(10, 0),
        ceiling_pct: 90.0,
        alu_peak: None,
        spread_min_sms: 1,
        peak_unconfirmed: false,
        copied_from: Some("Hopper"),
        per_step: None,
    },
    Measured {
        unit: judge::tensor::UNIT,
        set_by: "Placeholder, copied from the (9, 0) row (H100 PCIe, 2026-11-08): the first B200 run sets it; the 6 pipe-cycles an MMA and the 90% ceiling are Hopper's",
        on: On::Cc(10, 0),
        ceiling_pct: 90.0,
        alu_peak: None,
        spread_min_sms: 28,
        peak_unconfirmed: false,
        copied_from: Some("Hopper"),
        per_step: Some(6.0),
    },
    Measured {
        unit: judge::l2::UNIT,
        set_by: "Placeholder, copied from the (9, 0) row (H100 PCIe, 2026-11-08): the first B200 run sets it; the 60% lower bound is Hopper's, and L2 is read on the sectors the SMs sent",
        on: On::Cc(10, 0),
        ceiling_pct: 60.0,
        alu_peak: None,
        spread_min_sms: 1,
        peak_unconfirmed: true,
        copied_from: Some("Hopper"),
        per_step: None,
    },
    Measured {
        unit: judge::int::UNIT,
        set_by: "B300 read 99.72% against the ALU peak of 64 per SM cycle, the work implying 100.11% (B300 SXM6, 2026-12-04, one run); the ceiling is Hopper's 90%, and a pass counts 257 thread instructions as on (9, 0)",
        on: On::Cc(10, 3),
        ceiling_pct: 90.0,
        alu_peak: Some(64),
        spread_min_sms: 1,
        peak_unconfirmed: false,
        copied_from: None,
        per_step: Some(int::MINIMUMS_PER_PASS as f64 + 1.0),
    },
    Measured {
        unit: judge::lsu::UNIT,
        set_by: "B300 read 99.73% at 1.00 warp instructions per SM per cycle (B300 SXM6, 2026-12-04, one run); the ceiling is Hopper's 90%",
        on: On::Cc(10, 3),
        ceiling_pct: 90.0,
        alu_peak: None,
        spread_min_sms: 1,
        peak_unconfirmed: false,
        copied_from: None,
        per_step: None,
    },
    Measured {
        unit: judge::tensor::UNIT,
        set_by: "B300 counted 8 pipe-cycles an MMA, 1.33 times the 6 of (9, 0) at every SM count, reading 99.85% at 4.00 active cycles per SM per cycle (B300 SXM6, 2026-12-04, one run); the ceiling is Hopper's 90%",
        on: On::Cc(10, 3),
        ceiling_pct: 90.0,
        alu_peak: None,
        spread_min_sms: 28,
        peak_unconfirmed: false,
        copied_from: None,
        per_step: Some(8.0),
    },
    Measured {
        unit: judge::l2::UNIT,
        set_by: "Set from the run, a lower bound, by the 9.0 row's rule (the largest multiple of 5 at or below the reading minus 2): the balanced load reads 57.14% at 148 SMs, counted over launched 1.00 (B300 SXM6, 2026-12-04, one run); 57.14 - 2 = 55.14, so 55; the reading stays a lower bound",
        on: On::Cc(10, 3),
        ceiling_pct: 55.0,
        alu_peak: None,
        spread_min_sms: 1,
        peak_unconfirmed: true,
        copied_from: None,
        per_step: None,
    },
    // The five unit names below match consts in `judge::amd` and `judge::hbm`.
    Measured {
        unit: "Matrix",
        set_by: "Starting value, not measured by calibrate: the ceiling is 90% of the documented 2048 FP16 FLOPs per CU per clock; 90% is the NVIDIA pipes' ceiling",
        on: On::Table("gfx942"),
        ceiling_pct: 90.0,
        alu_peak: None,
        spread_min_sms: 1,
        peak_unconfirmed: false,
        copied_from: Some("AMD's documented 2048 FP16 FLOPs per CU per clock, with the NVIDIA pipes' 90% ceiling"),
        per_step: None,
    },
    Measured {
        unit: "Vector (FP32, int)",
        set_by: "Set from the run, by the 9.0 L2 row's rule (the largest multiple of 5 at or below the lowest reading minus 2): the scalar FMA load reads 100.07 to 100.11% at 1.63 vector instructions per CU per clock, which is that load's issue rate and not a documented peak, so the reading stays a lower bound; 100.07 - 2 = 98.07, so 95 (MI300X VF, ROCm 7.2.4, 2026-12-05, three runs)",
        on: On::Table("gfx942"),
        ceiling_pct: 95.0,
        alu_peak: None,
        spread_min_sms: 1,
        peak_unconfirmed: true,
        copied_from: None,
        per_step: None,
    },
    Measured {
        unit: "L2",
        set_by: "Starting value, not measured by calibrate: AMD publishes no L2 peak, so the ceiling is a placeholder the first run sets, at the H100 L2 row's 60%",
        on: On::Table("gfx942"),
        ceiling_pct: 60.0,
        alu_peak: None,
        spread_min_sms: 1,
        peak_unconfirmed: true,
        copied_from: Some("the H100 L2 row's 60%"),
        per_step: None,
    },
    Measured {
        unit: "LDS",
        set_by: "Set from the run, by the 9.0 L2 row's rule (the largest multiple of 5 at or below the lowest reading minus 2): MI300X VF reads 97.46 to 97.68% of the 128 bytes per CU per clock rocprof-compute gives, each load within tolerance of the work it launched; 97.46 - 2 = 95.46, so 95 (ROCm 7.2.4, 2026-12-05, three runs)",
        on: On::Table("gfx942"),
        ceiling_pct: 95.0,
        alu_peak: None,
        spread_min_sms: 1,
        peak_unconfirmed: false,
        copied_from: None,
        per_step: None,
    },
    Measured {
        unit: "HBM",
        set_by: "Set from the run, by the 9.0 L2 row's rule (the largest multiple of 5 at or below the lowest reading minus 2): AMD publishes no value for amd-smi's HBM figure at 100% and the stream copy reads 72.76 to 74.56%, so the reading stays a lower bound; 72.76 - 2 = 70.76, so 70 (MI300X VF, ROCm 7.2.4, 2026-12-05, three runs)",
        on: On::Table("gfx942"),
        ceiling_pct: 70.0,
        alu_peak: None,
        spread_min_sms: 1,
        peak_unconfirmed: true,
        copied_from: None,
        per_step: None,
    },
];

/// The static name of the unit table `name` that some row is keyed by, if one is.
pub(super) fn table_name(name: &str) -> Option<&'static str> {
    MEASURED.iter().find_map(|m| match m.on {
        On::Table(t) if t == name => Some(t),
        _ => None,
    })
}

/// The units calibrate has workloads for, in the order it runs them.
pub(super) const WORKLOADS: [Workload; 7] = [
    Workload {
        unit: "FP32",
        recording_key: "fp32_loads",
        entry: ENTRY,
        ptx: fp32_ptx,
        prepare: prepare_fma,
        judge: judge::judge,
        implied: |p, g| Some(("implied_pct", judge::implied_pct(p, g)?)),
    },
    Workload {
        unit: judge::dram::UNIT,
        recording_key: "dram_loads",
        entry: dram::ENTRY,
        ptx: dram::ptx,
        prepare: dram::prepare,
        judge: judge::dram::judge,
        implied: |p, _| Some((judge::dram::IMPLIED, judge::dram::implied_peak(p)?)),
    },
    Workload {
        unit: judge::int::UNIT,
        recording_key: "int_loads",
        entry: int::ENTRY,
        ptx: int::int_ptx,
        prepare: int::prepare,
        judge: judge::int::judge,
        implied: |p, g| Some(("implied_pct", judge::int::implied_pct(p, g)?)),
    },
    Workload {
        unit: judge::lsu::UNIT,
        recording_key: "lsu_loads",
        entry: lsu::ENTRY,
        ptx: lsu::ptx,
        prepare: lsu::prepare,
        judge: judge::lsu::judge,
        implied: |p, g| Some((judge::lsu::IMPLIED, judge::lsu::implied_peak(p, g)?)),
    },
    Workload {
        unit: judge::l1::UNIT,
        recording_key: "l1_loads",
        entry: l1::ENTRY,
        ptx: l1::ptx,
        prepare: l1::prepare,
        judge: judge::l1::judge,
        implied: |p, g| Some((judge::l1::IMPLIED, judge::l1::implied_peak(p, g)?)),
    },
    Workload {
        unit: judge::tensor::UNIT,
        recording_key: "tensor_loads",
        entry: tensor::ENTRY,
        ptx: tensor::ptx,
        prepare: tensor::prepare,
        judge: judge::tensor::judge,
        implied: |p, g| Some((judge::tensor::IMPLIED, judge::tensor::implied_peak(p, g)?)),
    },
    Workload {
        unit: judge::l2::UNIT,
        recording_key: "l2_loads",
        entry: l2::ENTRY,
        ptx: l2::ptx,
        prepare: l2::prepare,
        judge: judge::l2::judge,
        implied: |p, g| Some((judge::l2::IMPLIED, judge::l2::implied_peak(p, g)?)),
    },
];

/// The FMA loop's buffer: a slot per thread of every SM, which only a NaN is stored to.
struct Fma<'c> {
    out: Buffer<'c>,
}

fn prepare_fma<'c>(ctx: &'c Context, _: Option<f64>) -> Result<Box<dyn Pass + 'c>> {
    let sms = ctx.attribute(super::launch::Attribute::MultiprocessorCount)? as usize;
    Ok(Box::new(Fma {
        out: ctx.alloc(BLOCK as usize * sms * 4)?,
    }))
}

impl Pass for Fma<'_> {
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
        f64::from(blocks) * f64::from(BLOCK) * FLOPS_PER_PASS as f64
    }

    fn probe_passes(&self) -> u32 {
        1000
    }

    fn max_passes(&self) -> u32 {
        u32::MAX / 2
    }
}

/// The launch of a shared-memory copy kernel (Load/store, L1): the work counted is a
/// block's warps times `per_warp`, the units one warp launches in one pass. The `out`
/// argument is never written; it is sized as FP32's, which the launch checks.
struct SharedCopy<'c> {
    out: Buffer<'c>,
    per_warp: u64,
}

fn shared_copy<'c>(ctx: &'c Context, per_warp: u64) -> Result<Box<dyn Pass + 'c>> {
    let sms = ctx.attribute(super::launch::Attribute::MultiprocessorCount)? as usize;
    Ok(Box::new(SharedCopy {
        out: ctx.alloc(BLOCK as usize * sms * 4)?,
        per_warp,
    }))
}

impl Pass for SharedCopy<'_> {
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
        f64::from(blocks) * f64::from(BLOCK / 32) * self.per_warp as f64
    }

    fn probe_passes(&self) -> u32 {
        1000
    }

    fn max_passes(&self) -> u32 {
        u32::MAX / 2
    }
}

/// Threads per block. One block fits on an SM (`launch::Geometry`), so the number of
/// blocks is the number of busy SMs.
pub(super) const BLOCK: u32 = 1024;

/// Independent FMA chains per thread: enough to cover FMA latency with 32 warps an SM.
const CHAINS: u32 = 8;

/// FMAs per chain per pass of the loop. The multiplier comes from the thread, not a
/// constant, or the driver's JIT reloads it with a MOV every pass: an instruction the
/// work count leaves out.
const UNROLL: u32 = 16;

/// FLOPs one thread does in one pass: an FMA is 2.
pub(super) const FLOPS_PER_PASS: u64 = (CHAINS * UNROLL * 2) as u64;

/// The entry's name. Parameters: `.u64 out`, `.u32 iters`, `.u64 stamps`.
pub(super) const ENTRY: &str = "fp32_fma";

/// Bytes of stamps per block: five u64s written by the block's thread 0 after the whole
/// block finished: SM cycles, nanoseconds (`%globaltimer`), the SM, the earliest start
/// over launches (inverted, so a max keeps the min and a zeroed buffer works), and the
/// latest end.
pub(super) const STAMP_BYTES: usize = 40;
pub(super) const STAMP_WORDS: usize = STAMP_BYTES / 8;

const STAMP_REGS: &str = "    .reg .b64 %ts<8>;\n    .reg .b32 %tsr<3>;\n    .reg .pred %tsp;\n";
const STAMP_START: &str = "    mov.u64 %ts0, %clock64;\n    mov.u64 %ts1, %globaltimer;\n";
const STAMP_END: &str = "    bar.sync 0;
    mov.u64 %ts2, %clock64;
    mov.u64 %ts3, %globaltimer;
    mov.u32 %tsr0, %tid.x;
    setp.ne.u32 %tsp, %tsr0, 0;
    @%tsp bra STAMPED;
    ld.param.u64 %ts4, [stamps];
    cvta.to.global.u64 %ts4, %ts4;
    mov.u32 %tsr1, %ctaid.x;
    mul.wide.u32 %ts5, %tsr1, 40;
    add.u64 %ts4, %ts4, %ts5;
    not.b64 %ts7, %ts1;
    red.global.max.u64 [%ts4+24], %ts7;
    red.global.max.u64 [%ts4+32], %ts3;
    sub.u64 %ts2, %ts2, %ts0;
    sub.u64 %ts3, %ts3, %ts1;
    red.global.add.u64 [%ts4], %ts2;
    red.global.add.u64 [%ts4+8], %ts3;
    mov.u32 %tsr2, %smid;
    cvt.u64.u32 %ts6, %tsr2;
    st.global.u64 [%ts4+16], %ts6;
STAMPED:
";

/// One block's stamps.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Stamp {
    pub(super) cycles: u64,
    pub(super) ns: u64,
    pub(super) smid: u64,
    /// The earliest start and latest end over the launches, on `%globaltimer`; `None`
    /// when no launch wrote them.
    pub(super) first_start_ns: Option<u64>,
    pub(super) last_end_ns: Option<u64>,
}

/// The stamps of the blocks in a stamps buffer, as read back.
pub(super) fn stamps(words: &[u64]) -> Vec<Stamp> {
    let (chunks, _) = words.as_chunks::<STAMP_WORDS>();
    chunks
        .iter()
        .map(|&[cycles, ns, smid, first, last]| Stamp {
            cycles,
            ns,
            smid,
            first_start_ns: (first != 0).then_some(!first),
            last_end_ns: (last != 0).then_some(last),
        })
        .collect()
}

/// The FMA loop: `CHAINS` independent chains of `x = x * m + a` per thread, `UNROLL`
/// deep, repeated `iters` times. The chains converge to a fixed point, so values stay
/// finite.
pub(super) fn fp32_ptx() -> String {
    let mut p = String::from(".version 7.0\n.target sm_75\n.address_size 64\n");
    let _ = writeln!(
        p,
        "\n.visible .entry {ENTRY}(.param .u64 out, .param .u32 iters, .param .u64 stamps)\n{{"
    );
    p.push_str(STAMP_REGS);
    let (m, a) = (CHAINS + 1, CHAINS + 2);
    let _ = writeln!(p, "    .reg .pred %p<3>;");
    let _ = writeln!(p, "    .reg .f32 %f<{}>;", CHAINS + 3);
    let _ = writeln!(p, "    .reg .b32 %r<4>;");
    let _ = writeln!(p, "    .reg .b64 %rd<5>;");
    let _ = writeln!(p, "    ld.param.u32 %r1, [iters];");
    let _ = writeln!(p, "    mov.u32 %r2, %tid.x;");
    let _ = writeln!(p, "    cvt.rn.f32.u32 %f1, %r2;");
    for c in 2..=CHAINS {
        let _ = writeln!(p, "    add.f32 %f{c}, %f1, 0f{:08X};", (c as f32).to_bits());
    }
    let _ = writeln!(
        p,
        "    fma.rn.f32 %f{m}, %f1, 0f{:08X}, 0f{:08X};",
        (-1e-9f32).to_bits(),
        0.999_999f32.to_bits()
    );
    let _ = writeln!(p, "    mov.f32 %f{a}, 0f{:08X};", 0.001f32.to_bits());
    let _ = writeln!(p, "    mov.u32 %r3, 0;");
    p.push_str(STAMP_START);
    let _ = writeln!(p, "LOOP:");
    for _ in 0..UNROLL {
        for c in 1..=CHAINS {
            let _ = writeln!(p, "    fma.rn.f32 %f{c}, %f{c}, %f{m}, %f{a};");
        }
    }
    let _ = writeln!(p, "    add.u32 %r3, %r3, 1;");
    let _ = writeln!(p, "    setp.lt.u32 %p1, %r3, %r1;");
    let _ = writeln!(p, "    @%p1 bra LOOP;");
    p.push_str(STAMP_END);
    for c in 2..=CHAINS {
        let _ = writeln!(p, "    add.f32 %f1, %f1, %f{c};");
    }
    // Stores only on NaN, which never occurs, so the work can't be dropped.
    let _ = writeln!(p, "    setp.nan.f32 %p2, %f1, %f1;");
    let _ = writeln!(p, "    @!%p2 bra DONE;");
    let _ = writeln!(p, "    ld.param.u64 %rd1, [out];");
    let _ = writeln!(p, "    cvta.to.global.u64 %rd2, %rd1;");
    let _ = writeln!(p, "    mul.wide.u32 %rd3, %r2, 4;");
    let _ = writeln!(p, "    add.u64 %rd4, %rd2, %rd3;");
    let _ = writeln!(p, "    st.global.f32 [%rd4], %f1;");
    let _ = writeln!(p, "DONE:");
    let _ = writeln!(p, "    ret;\n}}");
    p
}

#[cfg(test)]
mod tests;
