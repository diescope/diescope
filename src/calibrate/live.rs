//! A calibration on a real GPU: each unit's workload launched through libcuda, the
//! counters read through the GPU's chip source, the heat through NVML.

use super::device::Heat;
use super::judge::{self, Geometry, Judged, Point};
use super::kernels::{self, Workload, WORKLOADS};
use super::launch::{Attribute, Context};
use super::rig::{Rig, Steps};
use crate::collect::nvidia::{self, units};
use crate::collect::{Cadence, Gpu};
use anyhow::{bail, Context as _, Result};

/// What one unit's workload measured and how it was judged.
pub(super) struct UnitRun {
    pub(super) unit: &'static str,
    pub(super) points: Vec<Point>,
    pub(super) judged: Judged,
}

/// What a run on a GPU measured and judged.
pub(super) struct Live {
    pub(super) chip: String,
    pub(super) geometry: Geometry,
    pub(super) runs: Vec<UnitRun>,
    /// The heat limit the loads were held to, and its source.
    pub(super) heat_limit: Option<String>,
}

/// Runs each unit's workload on `gpu` at each load and judges the counter against it.
pub(super) fn run(gpu: &Gpu, steps: Steps, quick: bool) -> Result<Live> {
    let id = gpu.device.identity();
    let ctx = Context::new(&id.pci_bus_id)?;
    let key = crate::collect::unit_table(id);
    let table = units::table_by_key(key.as_deref()).context("this GPU has no unit table")?;
    let (geometry, shared) = read_geometry(&ctx, table.tensor_counts())?;
    let arch = id.architecture.as_deref().unwrap_or("this architecture");
    let cadence = Cadence {
        interval_ms: steps.sample_ms,
        drain_ms: steps.drain_ms,
        hold_ms: (steps.full_s * 1000.0).ceil() as u64,
    };
    let mut layout = gpu.layout.clone();
    layout.counts.extend(table.calibrate_counts());
    let args = vec!["--calibrate-counts".to_string()];
    let mut chip = nvidia::chip_opener(id, &layout, args)(cadence)?;
    let nvml = nvml_wrapper::Nvml::init().context("could not initialize NVML")?;
    let heat = Heat::new(&nvml, id.index)?;
    let stamp_bytes = geometry.sms as usize * kernels::STAMP_BYTES;
    let settle = ctx.alloc(stamp_bytes)?;
    let steady = ctx.alloc(stamp_bytes)?;
    crate::collect::say(format!(
        "diescope: calibrating GPU {} ({}, {}, {} SMs){}",
        id.index,
        id.name,
        chip.chip(),
        geometry.sms,
        if quick { ", quick" } else { "" }
    ));
    let mut runs = Vec::new();
    for w in &WORKLOADS {
        if let Some(judged) = not_measured(w, geometry.cc, arch) {
            runs.push(UnitRun {
                unit: w.unit,
                points: Vec::new(),
                judged,
            });
            continue;
        }
        let unit_index = (gpu.layout.chip_units.iter().position(|n| *n == w.unit))
            .with_context(|| format!("this GPU's unit table has no {}", w.unit))?;
        let per_step = judge::measured(w.unit, geometry.cc).and_then(|m| m.per_step);
        let pass = (w.prepare)(&ctx, per_step)?;
        let module = ctx.load(&(w.ptx)())?;
        let f = module.function(w.entry)?;
        f.allow_dynamic_shared(shared)?;
        let mut rig = Rig {
            ctx: &ctx,
            heat: &heat,
            chip: &mut *chip,
            layout: &layout,
            unit: w.unit,
            unit_index,
            sms: geometry.sms,
            shared,
            steps,
            settle_stamps: &settle,
            steady_stamps: &steady,
            on_reap: None,
        };
        let measured = rig.measure(&f, &*pass);
        let mut points = measured.points;
        if w.unit == judge::l2::UNIT {
            points
                .iter_mut()
                .for_each(|p| judge::l2::read_counts(p, geometry));
        }
        let judged = match measured.error {
            Some(why) => Judged::stopped(why),
            None => (w.judge)(&points, geometry),
        };
        runs.push(UnitRun {
            unit: w.unit,
            points,
            judged,
        });
    }
    let chip_name = chip.chip().to_string();
    Ok(Live {
        chip: chip_name,
        geometry,
        runs,
        heat_limit: None,
    })
}

/// The verdict of a unit whose workload wasn't measured on compute capability `cc` of
/// `arch`, or `None` when it was.
pub(super) fn not_measured(w: &Workload, cc: (i32, i32), arch: &str) -> Option<Judged> {
    judge::measured(w.unit, cc).is_none().then(|| {
        Judged::not_calibrated(format!(
            "no measured workload for {arch} (compute capability {}.{})",
            cc.0, cc.1
        ))
    })
}

/// The SM count and lanes, the dynamic shared memory that leaves one block an SM, so
/// the number of blocks is the number of busy SMs (the stamps check it).
fn read_geometry(ctx: &Context, tensor: [&'static str; 2]) -> Result<(Geometry, u32)> {
    let sms = ctx.attribute(Attribute::MultiprocessorCount)? as u32;
    let (major, minor) = (
        ctx.attribute(Attribute::ComputeCapabilityMajor)?,
        ctx.attribute(Attribute::ComputeCapabilityMinor)?,
    );
    let lanes = judge::lanes_per_sm(major, minor)
        .with_context(|| format!("no FP32 lane count for compute capability {major}.{minor}"))?;
    if ctx.attribute(Attribute::MaxThreadsPerMultiprocessor)? < kernels::BLOCK as i32 {
        bail!("an SM holds fewer than {} threads", kernels::BLOCK);
    }
    let per_sm = ctx.attribute(Attribute::MaxSharedMemoryPerMultiprocessor)? as u32;
    let optin = ctx.attribute(Attribute::MaxSharedMemoryPerBlockOptin)? as u32;
    let alu_peak = judge::int::alu_peak((major, minor));
    Ok((
        Geometry {
            cc: (major, minor),
            table: None,
            sms,
            lanes,
            alu_peak,
            tensor,
        },
        (per_sm / 2 + 1024).min(optin),
    ))
}

#[cfg(test)]
mod tests;
