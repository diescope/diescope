//! When calibrate won't load a GPU: where a full load is unsafe or the numbers would be
//! wrong. `unit_table` and `decide` judge plain facts; `read` fills them in from NVML.

use crate::collect::{self, Identity};
use anyhow::{bail, Context, Result};
use nvml_wrapper::enum_wrappers::device::{Brand, GpuVirtualizationMode};
use nvml_wrapper::error::NvmlError;

const SUPPORTED: [&str; 5] = ["Ampere", "Ada", "Hopper", "Blackwell", "gfx942"];

/// What decides whether a GPU may be loaded, and the two flags that override part of it.
pub(super) struct Facts {
    /// The brand is not GeForce, Quadro, Titan or RTX (an unknown brand counts).
    pub(super) datacenter: bool,
    pub(super) no_fan: bool,
    /// How the GPU is virtualized, when it is.
    pub(super) vm_mode: Option<String>,
    pub(super) other_pids: Vec<u32>,
    pub(super) allow_no_fan: bool,
    pub(super) allow_vm: bool,
}

/// The family NVML names for a recorded compute capability calibrate has workloads for.
pub(super) fn family(cc: (i32, i32)) -> Option<&'static str> {
    match cc {
        (8, 0) | (8, 6) => Some("Ampere"),
        (8, 9) => Some("Ada"),
        (9, 0) => Some("Hopper"),
        (10, 0) | (10, 3) | (12, 0) => Some("Blackwell"),
        _ => None,
    }
}

/// Whether `arch` names an AMD GPU target.
pub(super) fn is_amd(arch: &str) -> bool {
    arch.starts_with("gfx")
}

/// The unit table for the GPU, once its architecture is one calibrate has workloads for.
/// The architecture is judged first, so a chip with no table is refused by name.
pub(super) fn unit_table(id: &Identity) -> Result<String> {
    let arch = id.architecture.as_deref().unwrap_or("this architecture");
    if !SUPPORTED.contains(&arch) && is_amd(arch) {
        bail!("calibrate has no workloads for {arch}; on AMD it runs on gfx942");
    }
    if !SUPPORTED.contains(&arch) {
        bail!(
            "calibrate has no workloads for {arch}; it runs on Ampere, Ada, Hopper and Blackwell"
        );
    }
    collect::unit_table(id).with_context(|| format!("calibrate has no unit table for {}", id.name))
}

/// The reason calibrate refuses the GPU, or the warnings it prints before loading it.
pub(super) fn decide(f: &Facts) -> Result<Vec<String>, String> {
    let mut warnings = Vec::new();
    if f.no_fan && f.datacenter {
        if !f.allow_no_fan {
            return Err("this GPU reports no fan and is a datacenter part, so calibrate won't load it without --allow-no-fan".into());
        }
        warnings.push("--allow-no-fan: loading a datacenter GPU that reports no fan".into());
    }
    if let Some(mode) = &f.vm_mode {
        if !f.allow_vm {
            return Err(format!(
                "this GPU runs in a VM ({mode}), so calibrate won't load it without --allow-vm"
            ));
        }
        warnings.push(format!("--allow-vm: loading a GPU in a VM ({mode})"));
    }
    if !f.other_pids.is_empty() {
        let pids: Vec<String> = f.other_pids.iter().map(u32::to_string).collect();
        return Err(format!(
            "other processes compute on this GPU (pids {})",
            pids.join(", ")
        ));
    }
    Ok(warnings)
}

/// Whether the fan read says the GPU has none. NVML answers `NotSupported`, or on some
/// laptop parts `InvalidArg`, for a GPU without a fan; any other failure leaves the
/// cooling unknown, which is an error.
fn lacks_fan(read: Result<u32, NvmlError>) -> Result<bool> {
    match read {
        Ok(_) => Ok(false),
        Err(NvmlError::NotSupported | NvmlError::InvalidArg) => Ok(true),
        Err(e) => Err(e).context("could not read whether the GPU has a fan"),
    }
}

/// How the GPU is virtualized, `None` on bare metal.
fn vm_mode(read: Result<GpuVirtualizationMode, NvmlError>) -> Result<Option<String>> {
    match read.context("could not read whether the GPU runs in a VM")? {
        GpuVirtualizationMode::Bare => Ok(None),
        mode => Ok(Some(format!("{mode:?}"))),
    }
}

/// The pids computing on the GPU.
fn compute_pids(read: Result<Vec<u32>, NvmlError>) -> Result<Vec<u32>> {
    read.context("could not read which processes compute on the GPU")
}

#[cfg(target_os = "linux")]
fn virtualization_mode(dev: &nvml_wrapper::Device) -> Result<GpuVirtualizationMode, NvmlError> {
    dev.virtualization_mode()
}

#[cfg(not(target_os = "linux"))]
fn virtualization_mode(_: &nvml_wrapper::Device) -> Result<GpuVirtualizationMode, NvmlError> {
    Ok(GpuVirtualizationMode::Bare)
}

/// Reads the facts about GPU `index` from NVML.
pub(super) fn read(index: u32, allow_no_fan: bool, allow_vm: bool) -> Result<Facts> {
    let nvml = nvml_wrapper::Nvml::init().context("could not initialize NVML")?;
    let dev = nvml
        .device_by_index(index)
        .context("could not open the GPU in NVML")?;
    let desktop = matches!(
        dev.brand(),
        Ok(Brand::GeForce | Brand::Quadro | Brand::Titan | Brand::NvidiaRTX)
    );
    let pids = dev
        .running_compute_processes()
        .map(|p| p.iter().map(|p| p.pid).collect());
    Ok(Facts {
        datacenter: !desktop,
        no_fan: lacks_fan(dev.fan_speed(0))?,
        vm_mode: vm_mode(virtualization_mode(&dev))?,
        other_pids: compute_pids(pids)?,
        allow_no_fan,
        allow_vm,
    })
}

#[cfg(test)]
mod tests;
