use super::*;
use crate::calibrate::kernels::amd::hip::tests::Fake;
use crate::calibrate::kernels::amd::L2_BLOCK_BYTES;
use crate::collect::amd::smi::heat::{Source, Thermal as Sensing};

fn workload(unit: &str) -> &'static AmdWorkload {
    AMD_WORKLOADS.iter().find(|w| w.unit == unit).unwrap()
}

fn bytes(gpu: &Fake) -> Vec<usize> {
    let mem = gpu.mem.borrow();
    let mut all: Vec<usize> = mem.values().map(Vec::len).collect();
    all.sort_unstable();
    all
}

#[test]
fn each_workload_allocates_only_what_its_kernel_touches() {
    let cases = [
        ("Matrix", vec![16, 16, 4096]),
        ("L2", vec![16, 4096, 304 * L2_BLOCK_BYTES as usize]),
        ("HBM", vec![1600, 1600, 4096]),
    ];
    for (unit, want) in cases {
        let gpu = Fake::new();
        let ctx = Context::new(&gpu);
        let _pass = AmdPass::new(&ctx, workload(unit), 304, 100).unwrap();
        assert_eq!(bytes(&gpu), want, "{unit}");
    }
}

#[test]
fn a_pass_launches_with_its_buffers_and_the_stamps_it_is_given() {
    let gpu = Fake::new();
    let ctx = Context::new(&gpu);
    let w = workload("HBM");
    let pass = AmdPass::new(&ctx, w, 2, 100).unwrap();
    let stamps = ctx.alloc(2 * kernels::STAMP_BYTES).unwrap();
    let module = ctx.load().unwrap();
    let f = module.function(w).unwrap();
    pass.queue(&f, 2, w.shared, 7, &stamps).unwrap();
    let (_, shape, args) = gpu.launches.borrow()[0];
    assert_eq!((shape.blocks, args.vecs, args.iters), (2, 100, 7));
    let mem = gpu.mem.borrow();
    assert_eq!(mem[&args.stamps].len(), 2 * kernels::STAMP_BYTES);
    assert_eq!(mem[&args.src].len(), 1600);
    assert_eq!(pass.work_per_pass(2), 100.0 * 16.0 * 2.0);
    assert_eq!(pass.buffer_bytes(), Some(1600));
    assert_eq!(pass.probe_passes(), HBM_PROBE_PASSES);
    assert_eq!(pass.max_passes(), i32::MAX as u32);
}

#[test]
fn a_buffer_that_cannot_be_allocated_is_named_and_frees_the_ones_before_it() {
    for nth in 1..=3 {
        let gpu = Fake::failing("hipMalloc", nth);
        let ctx = Context::new(&gpu);
        let why = AmdPass::new(&ctx, workload("HBM"), 2, 100).err().unwrap();
        assert_eq!(why.to_string(), "hipMalloc: injected (HIP error 2)");
        assert!(gpu.mem.borrow().is_empty(), "allocation {nth}");
    }
}

#[test]
fn a_launch_the_runtime_refuses_returns_its_text() {
    let gpu = Fake::failing("hipModuleLaunchKernel", 1);
    let ctx = Context::new(&gpu);
    let w = workload("LDS");
    let pass = AmdPass::new(&ctx, w, 2, 0).unwrap();
    let stamps = ctx.alloc(2 * kernels::STAMP_BYTES).unwrap();
    let module = ctx.load().unwrap();
    let f = module.function(w).unwrap();
    let why = pass.queue(&f, 2, w.shared, 1, &stamps).unwrap_err();
    assert_eq!(
        why.to_string(),
        "hipModuleLaunchKernel: injected (HIP error 2)"
    );
}

#[test]
fn a_compute_pass_counts_the_flops_of_its_blocks_and_moves_no_stream() {
    let gpu = Fake::new();
    let ctx = Context::new(&gpu);
    let w = workload("Matrix");
    let pass = AmdPass::new(&ctx, w, 304, 100).unwrap();
    assert_eq!(pass.work_per_pass(304), w.work(304, 0, 1).unwrap());
    assert_eq!(pass.buffer_bytes(), None);
    assert_eq!(pass.probe_passes(), COMPUTE_PROBE_PASSES);
}

#[test]
fn a_stream_wider_than_the_kernels_argument_is_refused_naming_the_workload() {
    let gpu = Fake::new();
    let ctx = Context::new(&gpu);
    let why = AmdPass::new(&ctx, workload("HBM"), 2, 1 << 32)
        .err()
        .unwrap();
    assert_eq!(
        format!("{why:#}"),
        "the HBM workload: vecs 4294967296 is more than the kernel's argument holds"
    );
}

/// A sensor that reads `now`, or fails.
struct Reads {
    now: Result<u32, &'static str>,
}

impl Sensing for Reads {
    fn current(&self) -> Result<u32> {
        self.now.map_err(|e| anyhow::anyhow!(e))
    }
    fn limit(&self) -> Result<(u32, Source)> {
        Ok((105, Source::Smi("critical")))
    }
}

fn thermal(now: Result<u32, &'static str>) -> AmdThermal<Reads> {
    AmdThermal(AmdHeat::with(Reads { now }, "gfx942").unwrap())
}

#[test]
fn a_temperature_that_cannot_be_read_stops_the_load_with_amd_smis_text() {
    let t = thermal(Err("amd-smi lost the sensor"));
    assert_eq!(t.stop_reason().as_deref(), Some("amd-smi lost the sensor"));
    assert_eq!(t.temperature(), None);
    assert_eq!(
        t.wait_cool().unwrap_err().to_string(),
        "amd-smi lost the sensor"
    );
}

#[test]
fn amd_heat_reads_the_temperature_and_has_no_memory_clock() {
    let t = thermal(Ok(60));
    assert_eq!(t.temperature(), Some(60));
    assert_eq!(t.memory_clock(), None);
    assert_eq!(t.stop_reason(), None);
    assert_eq!(t.wait_cool().unwrap(), None);
    let hot = thermal(Ok(101));
    assert!(hot.stop_reason().unwrap().contains("101 °C"));
}

#[test]
fn the_geometry_is_keyed_by_the_table_with_one_sm_a_cu() {
    let g = geometry("gfx942", 304);
    assert_eq!((g.cc, g.table, g.sms), ((0, 0), Some("gfx942"), 304));
}

#[test]
fn amd_smi_and_the_runtime_agreeing_on_the_cus_say_nothing() {
    assert_eq!(cu_disagreement(304, Some(304)), None);
    assert_eq!(cu_disagreement(304, None), None);
}

#[test]
fn a_disagreeing_amd_smi_count_is_reported_and_the_runtimes_is_named_as_used() {
    let line = cu_disagreement(304, Some(228)).unwrap();
    assert_eq!(
        line,
        "diescope: amd-smi reports 228 CUs and HIP 304; calibrating with HIP's"
    );
}

/// An accumulator that counts its reads: the nth read answers (n, n * 10).
struct Counting(std::cell::Cell<u32>);

impl Accumulator for Counting {
    fn endpoints(&self) -> Result<(u32, u64), String> {
        self.0.set(self.0.get() + 1);
        Ok((self.0.get(), u64::from(self.0.get()) * 10))
    }
}

#[test]
fn the_endpoints_are_the_reads_at_the_last_settling_reap_and_the_last_measured_reap() {
    let acc = Counting(std::cell::Cell::new(0));
    let brackets = Brackets::new(&acc, true);
    brackets.start();
    for (steady, queued) in [
        (false, true),
        (false, true),
        (true, true),
        (true, true),
        (true, false),
    ] {
        brackets.reaped(steady, queued);
    }
    brackets.finish();
    let loads = brackets.loads.take();
    assert_eq!(loads.len(), 1);
    assert_eq!(loads[0].before, Ok((3, 30)));
    assert_eq!(loads[0].after, Some(Ok((5, 50))));
    assert_eq!(acc.0.get(), 5);
}

#[test]
fn a_unit_that_is_not_hbm_reads_nothing() {
    let acc = Counting(std::cell::Cell::new(0));
    let brackets = Brackets::new(&acc, false);
    brackets.start();
    brackets.reaped(false, true);
    brackets.reaped(true, true);
    brackets.finish();
    assert_eq!(acc.0.get(), 0);
    assert!(brackets.loads.take().is_empty());
}

#[test]
fn a_load_with_no_measured_reap_has_no_endpoints_and_says_so() {
    let mut points = vec![Point::default()];
    let load = Bracket {
        before: Ok((1, 10)),
        after: None,
    };
    carry_endpoints(&mut points, vec![load]);
    assert_eq!(points[0].mem_acc_before, None);
    assert_eq!(
        points[0].notes,
        ["HBM accumulator: no measured batch was reaped with work still queued"]
    );
}

#[test]
fn endpoints_land_on_their_loads_and_a_failed_read_is_a_note_with_its_text() {
    let mut points = vec![Point::default(), Point::default(), Point::default()];
    let loads = vec![
        Bracket {
            before: Ok((1, 10)),
            after: Some(Ok((3, 30))),
        },
        Bracket {
            before: Err("no layout".into()),
            after: Some(Ok((3, 30))),
        },
        Bracket {
            before: Ok((1, 10)),
            after: Some(Err("read failed".into())),
        },
    ];
    carry_endpoints(&mut points, loads);
    assert_eq!(points[0].mem_acc_before, Some((1, 10)));
    assert_eq!(points[0].mem_acc_after, Some((3, 30)));
    assert_eq!(points[1].notes, ["HBM accumulator: no layout"]);
    assert_eq!(points[2].notes, ["HBM accumulator: read failed"]);
    assert!(points[1].mem_acc_before.is_none() && points[2].mem_acc_after.is_none());
}

mod replay;
