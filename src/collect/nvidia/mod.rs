//! NVIDIA GPUs: NVML for device readings, CUPTI PM sampling for chip counters. The
//! libraries load at runtime, so one binary runs with or without them.

pub(crate) mod units;

mod counters;
mod cuda;
mod cupti;
#[rustfmt::skip]
mod cupti_sys;
mod fixture;
mod nvml;
pub(crate) use nvml::{STALL_REASON, STALL_REASON_ERRORS};

use crate::collect::{Cadence, ChipOpener, ChipSource, Gpu};
use anyhow::{Context as _, Result};

/// The libcupti a run would load, or what was found instead.
pub(crate) use cupti::Found as CuptiFound;
pub(crate) fn cupti_probe() -> CuptiFound {
    cupti::probe()
}

/// The oldest libcupti a run accepts, as a CUDA release.
pub(crate) fn cupti_min() -> String {
    cupti::min_version_text()
}

/// How many GPUs NVML sees, opening none. 0 when NVML isn't installed.
pub(crate) fn count() -> Result<u32> {
    match nvml::nvml()? {
        Some(nvml) => Ok(nvml.device_count()?),
        None => Ok(0),
    }
}

/// Only the GPU at NVML index `index`, so other GPUs, working or not, are never touched.
/// `None` when NVML isn't installed.
pub(crate) fn open(index: u32) -> Result<Option<Gpu>> {
    let Some(nvml) = nvml::nvml()? else {
        return Ok(None);
    };
    crate::collect::open_one(nvml.device_count()?, index, |i| open_device(nvml, i)).map(Some)
}

fn open_device(nvml: &'static nvml_wrapper::Nvml, index: u32) -> Result<Gpu> {
    use crate::collect::DeviceSource as _;
    let device = nvml::NvmlDevice::new(nvml, index)?;
    // Unit names depend on the table, and the layout is fixed before counters open, so
    // NVML's architecture and compute capability pick it; the counters check CUPTI's chip
    // agrees.
    let layout = crate::collect::layout_for(device.identity());
    let opener = chip_opener(device.identity(), &layout, Vec::new());
    Ok(Gpu::new(Box::new(device), layout, opener))
}

/// How a GPU's chip counters open. CUPTI takes CUDA's device number, which can differ from
/// NVML's, so the GPU is found in CUDA by PCI bus ID. The counters run in a child process,
/// `diescope sampler`, so NVIDIA's decoder crashing costs them and not this process. The
/// sampler gets the table's key, or the architecture when it has none, and `extra` after
/// the usual arguments.
pub(crate) fn chip_opener(
    id: &crate::collect::Identity,
    layout: &crate::collect::Layout,
    extra: Vec<String>,
) -> ChipOpener {
    let bus_id = id.pci_bus_id.clone();
    let arch = units::key_for(id.architecture.as_deref(), id.compute_capability)
        .map(str::to_string)
        .or_else(|| id.architecture.clone());
    let values = chip_values(layout);
    let memory_peak = id.memory_peak;
    Box::new(move |cadence: Cadence| -> Result<Box<dyn ChipSource>> {
        use crate::collect::sampler::{self, ChildChip};
        let mut args =
            sampler::Args::for_device(&bus_id, arch.as_deref(), cadence, values, memory_peak);
        args.extend(extra.iter().cloned());
        args.extend(sampler::test_args());
        let exe = std::env::current_exe().context("could not find the diescope binary")?;
        let labels = [units::CHIP_LABEL, "fake"];
        // The child refuses a chip that isn't of `arch` (`counters::check_arch`).
        Ok(Box::new(ChildChip::spawn(
            &exe,
            &args,
            &[],
            &labels,
            values,
        )?))
    })
}

/// Values in a chip sample: the layout's, but the engines, which the caller adds.
fn chip_values(layout: &crate::collect::Layout) -> usize {
    layout.len() - layout.engines.len()
}

/// The counters `diescope sampler` serves: CUPTI on the GPU at PCI `bus_id`. `values` is
/// what the parent expects a sample to hold, checked against the architecture's layout.
pub(crate) fn open_sampler(
    bus_id: &str,
    arch: Option<&str>,
    cadence: Cadence,
    values: usize,
    memory_peak: Option<f64>,
    calibrate: bool,
) -> Result<Box<dyn crate::collect::sampler::Served>> {
    let extra = match (calibrate, units::table_by_key(arch)) {
        (true, Some(t)) => t.calibrate_counts().len(),
        _ => 0,
    };
    let expected = chip_values(&units::layout_for(arch)) + extra;
    if values != expected {
        anyhow::bail!(
            "the parent expects {values} values a sample, and this layout has {expected}"
        );
    }
    let cuda_index = cuda::cuda()?.index_of(bus_id)?;
    Ok(Box::new(counters::CuptiChip::new(
        cuda_index,
        cadence,
        arch,
        memory_peak,
        calibrate,
    )?))
}
