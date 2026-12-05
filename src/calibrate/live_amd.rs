//! A calibration on an MI300X: each unit's gfx942 kernel launched through HIP, the
//! counters read through the sampler child's rocprofiler-sdk device counting, the heat
//! through amd-smi. The rig and the judge are the ones NVIDIA runs.

use super::backend::Thermal;
use super::judge::{self, amd::JUDGES, hbm, Geometry, Point};
use super::kernels::amd::hip::{Buffer, Bufs, Context, Function, Gpu as HipRuntime, HipGpu};
use super::kernels::amd::{AmdWorkload, AMD_WORKLOADS, THREADS};
use super::kernels::{self, Pass};
use super::live::{Live, UnitRun};
use super::rig::{Rig, Steps};
use crate::collect::amd::smi;
use crate::collect::amd::smi::heat::{AmdHeat, Sensor, Thermal as Sensing};
use crate::collect::{self, Cadence, ChipSource, Gpu, Layout, Sample};
use anyhow::{Context as _, Result};
use std::cell::RefCell;

/// 16-byte vectors in each HBM stream buffer: 1 GiB, past the last-level cache a
/// smaller copy would stay in.
const HBM_VECS: u64 = 1 << 26;

/// A buffer a kernel never touches is still one vector, since the runtime may refuse a
/// zero-byte allocation.
const MIN_BUFFER: usize = 16;

/// The passes of the timing launch that sizes a batch, by how long a pass takes.
const COMPUTE_PROBE_PASSES: u32 = 1000;
const HBM_PROBE_PASSES: u32 = 10;

/// A workload's buffers and counts on the GPU: the arguments each launch passes.
struct AmdPass<'g, G: HipRuntime> {
    w: &'static AmdWorkload,
    vecs: u64,
    out: Buffer<'g, G>,
    src: Buffer<'g, G>,
    dst: Buffer<'g, G>,
}

impl<'g, G: HipRuntime> AmdPass<'g, G> {
    /// The buffers `w` touches at up to `blocks` workgroups, with `stream_vecs` vectors in
    /// each of HBM's.
    fn new(
        ctx: &Context<'g, G>,
        w: &'static AmdWorkload,
        blocks: u32,
        stream_vecs: u64,
    ) -> Result<Self> {
        let hbm = w.unit == "HBM";
        let vecs = if hbm { stream_vecs } else { 0 };
        w.work(blocks, vecs, 1)
            .with_context(|| format!("the {} workload", w.unit))?;
        let stream = vecs * 16;
        Ok(AmdPass {
            w,
            vecs,
            out: ctx.alloc(THREADS as usize * 4)?,
            src: ctx.alloc(w.src_bytes(blocks, stream).max(MIN_BUFFER))?,
            dst: ctx.alloc(w.dst_bytes(stream).max(MIN_BUFFER))?,
        })
    }
}

impl<G: HipRuntime> AmdPass<'_, G> {
    /// Frees the buffers, reporting a failure drop would hide.
    fn close(self) -> Result<()> {
        self.out.close()?;
        self.src.close()?;
        self.dst.close()
    }
}

impl<'g, G: HipRuntime + 'g> Pass<Context<'g, G>> for AmdPass<'g, G> {
    fn queue(
        &self,
        f: &Function<'_, 'g, G>,
        blocks: u32,
        _shared: u32,
        passes: u32,
        stamps: &Buffer<'g, G>,
    ) -> Result<()> {
        let bufs = Bufs {
            out: &self.out,
            src: &self.src,
            dst: &self.dst,
            stamps,
        };
        f.launch(blocks, self.vecs, u64::from(passes), &bufs)
    }

    fn work_per_pass(&self, blocks: u32) -> f64 {
        let counted = self.w.work(blocks, self.vecs, 1);
        counted.expect("the counts were checked when the buffers were made")
    }

    fn probe_passes(&self) -> u32 {
        if self.vecs > 0 {
            HBM_PROBE_PASSES
        } else {
            COMPUTE_PROBE_PASSES
        }
    }

    fn max_passes(&self) -> u32 {
        i32::MAX as u32
    }

    fn buffer_bytes(&self) -> Option<u64> {
        (self.vecs > 0).then_some(self.vecs * 16)
    }
}

/// The amd-smi heat as the rig reads it: a reading that fails stops the load with its
/// text, and amd-smi has no memory clock.
struct AmdThermal<S: Sensing = Sensor>(AmdHeat<S>);

impl<S: Sensing> Thermal for AmdThermal<S> {
    fn temperature(&self) -> Option<u32> {
        self.0.temperature().ok()
    }

    fn memory_clock(&self) -> Option<u32> {
        None
    }

    fn stop_reason(&self) -> Option<String> {
        (self.0.stop_reason()).unwrap_or_else(|e| Some(format!("{e:#}")))
    }

    fn wait_cool(&self) -> Result<Option<String>> {
        self.0.wait_cool()
    }
}

/// What the judge needs of a GPU keyed by the unit table `table`, with `cus` compute units.
fn geometry(table: &'static str, cus: u32) -> Geometry {
    Geometry {
        cc: (0, 0),
        table: Some(table),
        sms: cus,
        lanes: 0,
        alu_peak: None,
        tensor: ["", ""],
    }
}

/// The firmware's HBM accumulator, which HBM is judged between two reads of.
pub(super) trait Accumulator {
    /// (`mem_activity_acc`, ticks) now, or why there is none.
    fn endpoints(&self) -> Result<(u32, u64), String>;
}

impl Accumulator for smi::HbmReader {
    fn endpoints(&self) -> Result<(u32, u64), String> {
        self.accumulator()
    }
}

type Endpoint = Result<(u32, u64), String>;

/// One load's accumulator reads: at the last batch reaped before the measured ones (or the
/// start, when none came first) and at the last measured batch reaped with work still queued. Those are the
/// moments that bound the load's counter window (`Timing::counter_window_ns`).
#[derive(Debug)]
struct Bracket {
    before: Endpoint,
    after: Option<Endpoint>,
}

/// The accumulator reads of the loads of one unit, taken as the rig reaps batches.
struct Brackets<'a, A: Accumulator> {
    acc: &'a A,
    on: bool,
    open: RefCell<Option<Bracket>>,
    loads: RefCell<Vec<Bracket>>,
}

impl<'a, A: Accumulator> Brackets<'a, A> {
    fn new(acc: &'a A, on: bool) -> Self {
        Brackets {
            acc,
            on,
            open: RefCell::new(None),
            loads: RefCell::new(Vec::new()),
        }
    }

    fn start(&self) {
        if self.on {
            let before = self.acc.endpoints();
            *self.open.borrow_mut() = Some(Bracket {
                before,
                after: None,
            });
        }
    }

    /// A batch was reaped. The end is read only while work is still queued, so the GPU
    /// is busy under the read: the accumulator's ticks run on the wall clock, and a read
    /// after the last batch would count the host's wake-up latency as idle time.
    fn reaped(&self, steady: bool, queued: bool) {
        let mut open = self.open.borrow_mut();
        let Some(bracket) = open.as_mut().filter(|_| self.on) else {
            return;
        };
        match (steady, queued) {
            (true, false) => {}
            (true, true) => bracket.after = Some(self.acc.endpoints()),
            (false, _) => bracket.before = self.acc.endpoints(),
        }
    }

    fn finish(&self) {
        if let Some(bracket) = self.open.borrow_mut().take() {
            self.loads.borrow_mut().push(bracket);
        }
    }
}

/// A chip source that tells `Brackets` where a load's counters start and stop.
struct Tapped<'c, 'b, A: Accumulator> {
    inner: &'c mut dyn ChipSource,
    brackets: &'b Brackets<'b, A>,
}

impl<A: Accumulator> ChipSource for Tapped<'_, '_, A> {
    fn label(&self) -> &'static str {
        self.inner.label()
    }

    fn chip(&self) -> &str {
        self.inner.chip()
    }

    fn set(&mut self, on: bool, disable: bool, out: &mut Vec<Sample>) -> Result<()> {
        if on {
            self.inner.set(on, disable, out)?;
            self.brackets.start();
            return Ok(());
        }
        self.brackets.finish();
        self.inner.set(on, disable, out)
    }

    fn drain(&mut self, out: &mut Vec<Sample>) -> Result<()> {
        self.inner.drain(out)
    }

    fn take_notes(&mut self) -> Vec<String> {
        self.inner.take_notes()
    }

    fn reads_counters(&self) -> bool {
        self.inner.reads_counters()
    }

    fn abort(&mut self) {
        self.inner.abort();
    }
}

/// Puts each load's accumulator endpoints on its point, or a note saying why it has none.
fn carry_endpoints(points: &mut [Point], loads: Vec<Bracket>) {
    for (p, bracket) in points.iter_mut().zip(loads) {
        let Bracket { before, after } = bracket;
        match (before, after) {
            (Ok(b), Some(Ok(a))) => (p.mem_acc_before, p.mem_acc_after) = (Some(b), Some(a)),
            (_, None) => p.notes.push(
                "HBM accumulator: no measured batch was reaped with work still queued".into(),
            ),
            (b, a) => {
                let why = b.err().or(a.and_then(Result::err)).unwrap_or_default();
                p.notes.push(format!("HBM accumulator: {why}"));
            }
        }
    }
}

/// A line when amd-smi counts other CUs than the runtime does, which sized the launches.
fn cu_disagreement(hip: u32, smi: Option<u32>) -> Option<String> {
    let smi = smi.filter(|n| *n != hip)?;
    Some(format!(
        "diescope: amd-smi reports {smi} CUs and HIP {hip}; calibrating with HIP's"
    ))
}

/// The GPU, its sources and the sizes one calibration runs with.
pub(super) struct Sources<'a, G: HipRuntime, A: Accumulator> {
    pub(super) hip: &'a G,
    pub(super) heat: &'a dyn Thermal,
    pub(super) acc: &'a A,
    pub(super) chip: &'a mut dyn ChipSource,
    pub(super) layout: &'a Layout,
    pub(super) table: &'static str,
    pub(super) steps: Steps,
    /// 16-byte vectors in each of HBM's stream buffers.
    pub(super) hbm_vecs: u64,
}

/// Runs each of the five gfx942 workloads at each load on the GPU behind `s.hip` and
/// judges the counters against the table. The launches are sized by the runtime's CU
/// count, which is also the judge's denominator.
pub(super) fn calibrate<G: HipRuntime, A: Accumulator>(s: Sources<'_, G, A>) -> Result<Live> {
    let Sources {
        hip,
        heat,
        acc,
        chip,
        layout,
        table,
        steps,
        hbm_vecs,
    } = s;
    let ctx = Context::new(hip);
    let cus = ctx.compute_units()?;
    let geometry = geometry(table, cus);
    let stamp_bytes = cus as usize * kernels::STAMP_BYTES;
    let settle = ctx.alloc(stamp_bytes)?;
    let steady = ctx.alloc(stamp_bytes)?;
    let module = ctx.load()?;
    let mut runs = Vec::new();
    for (w, j) in AMD_WORKLOADS.iter().zip(&JUDGES) {
        let unit_index = (layout.chip_units.iter().position(|n| *n == j.unit))
            .with_context(|| format!("this GPU's unit table has no {}", j.unit))?;
        let pass = AmdPass::new(&ctx, w, cus, hbm_vecs)?;
        let f = module.function(w)?;
        let brackets = Brackets::new(acc, j.unit == hbm::UNIT);
        let mut tap = Tapped {
            inner: &mut *chip,
            brackets: &brackets,
        };
        let mut on_reap = |steady: bool, queued: bool| brackets.reaped(steady, queued);
        let mut rig = Rig {
            ctx: &ctx,
            heat,
            chip: &mut tap,
            layout,
            unit: j.unit,
            unit_index,
            sms: cus,
            shared: w.shared,
            steps,
            settle_stamps: &settle,
            steady_stamps: &steady,
            on_reap: brackets.on.then_some(&mut on_reap),
        };
        let mut measured = rig.measure(&f, &pass);
        pass.close()?;
        if brackets.on {
            carry_endpoints(&mut measured.points, brackets.loads.take());
        }
        let counted: Vec<Point> = measured.points.iter().map(|p| j.counted(p)).collect();
        let judged = match measured.error {
            Some(why) => judge::Judged::stopped(why),
            None => (j.judge)(&counted, geometry),
        };
        runs.push(UnitRun {
            unit: j.unit,
            points: measured.points,
            judged,
        });
    }
    settle.close()?;
    steady.close()?;
    module.close()?;
    Ok(Live {
        chip: chip.chip().to_string(),
        geometry,
        runs,
        heat_limit: None,
    })
}

/// Runs the calibration on `gpu`. The device's target and the runtime are checked against
/// the embedded code object before anything is allocated.
pub(super) fn run(gpu: &Gpu, steps: Steps, quick: bool) -> Result<Live> {
    let id = gpu.device.identity();
    let key = collect::unit_table(id).context("this GPU has no unit table")?;
    let table = kernels::table_name(&key)
        .with_context(|| format!("calibrate has no rows for the {key} table"))?;
    let hip = HipGpu::open(&id.pci_bus_id)?;
    let s = smi::smi()?.context("amd-smi isn't available")?;
    let hip_cus = Context::new(&hip).compute_units()?;
    let listed = smi::AmdSmiDevice::new(s, id.index)?.compute_units();
    if let Some(line) = cu_disagreement(hip_cus, listed) {
        collect::say(line);
    }
    let cadence = Cadence {
        interval_ms: steps.sample_ms,
        drain_ms: steps.drain_ms,
        hold_ms: (steps.full_s * 1000.0).ceil() as u64,
    };
    let (mut chip, layout) = collect::amd::calibrate_chip(gpu, cadence, hip_cus)?;
    let amd_heat = AmdHeat::new(s, id.index, table)?;
    let limit = amd_heat.cite();
    let heat = AmdThermal(amd_heat);
    let acc = smi::hbm_reader(s, id.index)
        .with_context(|| format!("amd-smi gives no HBM reading for GPU {}", id.index))?;
    collect::say(format!(
        "diescope: calibrating GPU {} ({}, {}, {hip_cus} CUs){}",
        id.index,
        id.name,
        chip.chip(),
        if quick { ", quick" } else { "" }
    ));
    let mut live = calibrate(Sources {
        hip: &hip,
        heat: &heat,
        acc: &acc,
        chip: &mut *chip,
        layout: &layout,
        table,
        steps,
        hbm_vecs: HBM_VECS,
    })?;
    live.heat_limit = Some(limit);
    Ok(live)
}

#[cfg(test)]
mod tests;
