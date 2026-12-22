//! AMD GPUs: amd-smi for device readings (`smi`), rocprofiler-sdk device counting for the
//! chip counters (`rocprof`, in the sampler child as on NVIDIA), the AMD unit table
//! (`units`) and KFD's topology (`kfd`). The libraries load at runtime, so one binary
//! runs with or without ROCm.

pub(crate) mod chips;
pub(crate) mod kfd;
pub(crate) mod rocprof;
pub(crate) mod smi;
pub(crate) mod units;

use crate::collect::sampler::{self, ChildChip, Served};
use crate::collect::{Cadence, ChipSource, DeviceSource as _, Gpu, Layout};
use anyhow::{Context as _, Result};

/// Resolves one symbol as the function type `F`.
///
/// # Safety
/// `F` must be the C signature of the function `lookup` finds under `name`.
unsafe fn sym<F: Copy>(
    lookup: &dyn Fn(&[u8]) -> Result<*mut std::ffi::c_void>,
    name: &[u8],
) -> Result<F> {
    const { assert!(std::mem::size_of::<F>() == std::mem::size_of::<*mut std::ffi::c_void>()) };
    let p = lookup(name)?;
    Ok(unsafe { std::mem::transmute_copy(&p) })
}

/// The PCI domain and location HSA gives a GPU (bus << 8 | device << 3 | function) from
/// a bus ID "dddd:bb:dd.f".
pub(crate) fn location(bus_id: &str) -> Result<(u32, u32)> {
    let bad = || anyhow::anyhow!("bad PCI bus ID {bus_id}");
    let (rest, func) = bus_id.rsplit_once('.').ok_or_else(bad)?;
    let mut parts = rest.split(':').rev();
    let mut hex = || -> Result<u32> {
        u32::from_str_radix(parts.next().ok_or_else(bad)?, 16).map_err(|_| bad())
    };
    let (dev, bus, domain) = (hex()?, hex()?, hex()?);
    let func = u32::from_str_radix(func, 16).map_err(|_| bad())?;
    if bus > 0xff || dev > 0x1f || func > 7 {
        return Err(bad());
    }
    Ok((domain, bus << 8 | dev << 3 | func))
}

/// Only the AMD GPU at amd-smi index `index`. `None` when there's no `libamd_smi` or no
/// amdgpu driver, so no AMD GPU to open.
pub(crate) fn open(index: u32) -> Result<Option<Gpu>> {
    let kfd = std::path::Path::new("/dev/kfd").exists();
    let status = || std::fs::read_to_string("/proc/self/status");
    open_with(index, kfd, status, smi::smi)
}

/// `open`, refusing a `/dev/kfd` process without the counters' capability before any load.
fn open_with(
    index: u32,
    kfd: bool,
    status: impl FnOnce() -> std::io::Result<String>,
    load_smi: impl FnOnce() -> Result<Option<&'static smi::Smi>>,
) -> Result<Option<Gpu>> {
    if kfd {
        crate::setup::amd::counters_closed(&status().unwrap_or_default())?;
    }
    let Some(s) = load_smi()? else {
        return Ok(None);
    };
    crate::collect::open_one(s.gpu_count(), index, |i| open_device(s, i)).map(Some)
}

/// The GPU at amd-smi index `index`, with its layout and a chip opener that refuses a
/// GPU without a table and an interval under the floor, and otherwise starts the
/// sampler child on the GPU alone (`kfd::child_pin`).
fn open_device(s: &'static smi::Smi, index: u32) -> Result<Gpu> {
    let mut device = smi::AmdSmiDevice::new(s, index)?;
    let (arch, name, bus_id) = {
        let id = device.identity();
        (
            id.architecture.clone(),
            id.name.clone(),
            id.pci_bus_id.clone(),
        )
    };
    let layout = units::layout_for(arch.as_deref(), &name);
    let refusal = refusal(arch.as_deref(), &name, device.device_id());
    if refusal.is_none() {
        if let Ok(v) = rocprof::sdk_version() {
            device = device.with_library("rocprofiler_sdk", v);
        }
    }
    let values = layout.len() - layout.engines.len();
    let pin = kfd::child_pin(&kfd::gpus(std::path::Path::new(kfd::NODES)), &bus_id);
    let opener = move |cadence: Cadence| -> Result<Box<dyn ChipSource>> {
        units::check_interval(cadence.interval_ms).map_err(anyhow::Error::msg)?;
        if let Some(why) = &refusal {
            anyhow::bail!("{why}");
        }
        spawn_chip(
            &bus_id,
            arch.as_deref(),
            pin.as_deref(),
            cadence,
            values,
            None,
        )
    };
    Ok(Gpu::new(Box::new(device), layout, Box::new(opener)))
}

/// Starts the sampler child on the GPU at `bus_id` alone, with the counts calibrate reads
/// and the CU count its counters are normalized by when `calibrate` has one.
fn spawn_chip(
    bus_id: &str,
    arch: Option<&str>,
    pin: Option<&str>,
    cadence: Cadence,
    values: usize,
    calibrate: Option<u32>,
) -> Result<Box<dyn ChipSource>> {
    let mut args = sampler::Args::for_device(bus_id, arch, cadence, values, None);
    if let Some(cus) = calibrate {
        args.push("--calibrate-counts".into());
        args.extend(["--cus".into(), cus.to_string()]);
    }
    args.extend(sampler::test_args());
    let exe = std::env::current_exe().context("could not find the diescope binary")?;
    let env: Vec<(&str, &str)> = pin
        .map(|v| ("ROCR_VISIBLE_DEVICES", v))
        .into_iter()
        .collect();
    let labels = [units::CHIP_LABEL, "fake"];
    Ok(Box::new(ChildChip::spawn(
        &exe, &args, &env, &labels, values,
    )?))
}

/// The chip source calibrate reads for `gpu`, with the layout its samples follow: the
/// table's units and the raw counts the judge reads. Its counters are normalized by
/// `cus`, the count the launches and the judge use. The child refuses a GPU with no
/// table, as `open_sampler` does.
pub(crate) fn calibrate_chip(
    gpu: &Gpu,
    cadence: Cadence,
    cus: u32,
) -> Result<(Box<dyn ChipSource>, Layout)> {
    units::check_interval(cadence.interval_ms).map_err(anyhow::Error::msg)?;
    let id = gpu.device.identity();
    let layout = rocprof::calibrate_layout(id.architecture.as_deref(), &id.name);
    let values = layout.len() - layout.engines.len();
    let pin = kfd::child_pin(&kfd::gpus(std::path::Path::new(kfd::NODES)), &id.pci_bus_id);
    let chip = spawn_chip(
        &id.pci_bus_id,
        id.architecture.as_deref(),
        pin.as_deref(),
        cadence,
        values,
        Some(cus),
    )?;
    Ok((chip, layout))
}

/// Why this GPU has no table, if it has none: no row lists its PCI device ID, amd-smi
/// couldn't read one, or the driver reports another gfx target than the row's.
pub(crate) fn refusal(arch: Option<&str>, name: &str, device_id: Option<u64>) -> Option<String> {
    let Some(id) = device_id else {
        return Some(format!(
            "amd-smi couldn't read {name}'s PCI device ID, so no AMD counter table can be matched"
        ));
    };
    let Some(chip) = chips::by_id(id) else {
        let ids = chips::CHIPS.iter().flat_map(|c| c.device_ids);
        let ids: Vec<_> = ids.map(|i| format!("{i:#06x}")).collect();
        let ids = ids.join(", ");
        return Some(format!(
            "no AMD counter table for {name}; PCI device ID: {id:#06x}; table: {ids}"
        ));
    };
    (arch != Some(chip.target)).then(|| {
        let (part, want, got) = (chip.name, chip.target, arch.unwrap_or("no gfx target"));
        format!("PCI device ID {id:#06x} is an {part} ({want}), but the driver reports {got}")
    })
}

/// HBM is a unit of DIE-Util, so a GPU amd-smi gives no HBM reading for can't be run.
fn need_hbm(reader: Option<smi::HbmReader>, name: &str) -> Result<smi::HbmReader> {
    reader.ok_or_else(|| anyhow::anyhow!("amd-smi gives no HBM reading for {name}"))
}

/// The CUs the counters are normalized by: the count the parent passed, whatever amd-smi
/// lists (the parent reports a difference), else amd-smi's, else an error naming the GPU.
fn sampler_cus(passed: Option<u32>, listed: Option<u32>, bus_id: &str) -> Result<u32> {
    passed
        .or(listed)
        .ok_or_else(|| anyhow::anyhow!("amd-smi has no CU count for the GPU at {bus_id}"))
}

/// The counters `diescope sampler` serves for an AMD GPU: device counting on the GPU at
/// PCI `bus_id`. `values` is what the parent expects a sample to hold.
pub(crate) fn open_sampler(
    bus_id: &str,
    arch: &str,
    cadence: Cadence,
    values: usize,
    calibrate: bool,
    cus: Option<u32>,
) -> Result<Box<dyn Served>> {
    units::check_interval(cadence.interval_ms).map_err(anyhow::Error::msg)?;
    let s = smi::smi()?.ok_or_else(|| anyhow::anyhow!("amd-smi isn't available"))?;
    let (index, device) = (0..s.gpu_count())
        .filter_map(|i| Some((i, smi::AmdSmiDevice::new(s, i).ok()?)))
        .find(|(_, d)| d.identity().pci_bus_id == bus_id)
        .ok_or_else(|| anyhow::anyhow!("amd-smi doesn't list the GPU at {bus_id}"))?;
    let name = device.identity().name.clone();
    if let Some(why) = refusal(Some(arch), &name, device.device_id()) {
        anyhow::bail!("{why}");
    }
    let chip = device.device_id().and_then(chips::by_id);
    let chip = chip.expect("refusal() passed this GPU");
    let reader = need_hbm(smi::hbm_reader(s, index), &name)?;
    let layout = if calibrate {
        rocprof::calibrate_layout(Some(arch), &name)
    } else {
        units::layout_for(Some(arch), &name)
    };
    let expected = layout.len() - layout.engines.len();
    if values != expected {
        anyhow::bail!(
            "the parent expects {values} values a sample, and this layout has {expected}"
        );
    }
    let cus = sampler_cus(cus, device.compute_units(), bus_id)?;
    let note = units::hbm_note(reader.source());
    let reader = std::sync::Arc::new(reader);
    let restarted = std::sync::Arc::clone(&reader);
    let hbm = rocprof::Hbm {
        read: Box::new(move || reader.read()),
        restart: Box::new(move || restarted.restart()),
        note,
    };
    let interval = std::time::Duration::from_millis(cadence.interval_ms.max(1));
    let cus = f64::from(cus);
    Ok(Box::new(if calibrate {
        rocprof::open_calibrate(bus_id, chip, cus, interval, hbm)?
    } else {
        rocprof::RocprofChip::open(bus_id, chip, cus, interval, hbm)?
    }))
}

#[cfg(test)]
mod tests;
