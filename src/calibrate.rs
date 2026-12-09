//! `diescope calibrate`: checks a GPU's FP32, DRAM, Int/logic, Load/store, Tensor and L2
//! counters against work Diescope counts itself, and writes the result to a calibration
//! record that `run` can find.
//!
//! Each unit in `kernels::WORKLOADS` runs its workload (`kernels.rs`, launched through
//! `launch.rs`) on all SMs and on fewer.
//! `rig.rs` keeps work queued and takes the windows from the blocks' own timestamps,
//! `judge.rs` compares the counter with the reading the work implies, and `record.rs` and
//! `report.rs` write and print the verdicts. On the
//! fake device (`DIESCOPE_TEST=fake-device`) a recording of a real run's loads
//! (`recording.rs`) is judged in place of launching kernels.

mod backend;
mod device;
pub(crate) mod judge;
mod kernels;
mod launch;
mod live;
mod live_amd;
#[allow(dead_code)]
pub(crate) mod lookup;
mod record;
mod recording;
mod refuse;
mod report;
mod rig;
pub(crate) mod thermal;

use crate::collect::nvidia::units;
use crate::collect::{self, fake};
use anyhow::{bail, Result};
use std::path::PathBuf;
use std::process::ExitCode;

pub(crate) const USAGE: &str = "\
Usage: diescope calibrate [--device N] [--out FILE] [--quick] [--allow-no-fan]
                          [--allow-vm]

Checks the chip counters, on NVIDIA GPUs and AMD Instinct MI300X (gfx942): drives FP32,
DRAM, Int/logic, Load/store, Tensor and L2 on NVIDIA, and Matrix, Vector, L2, LDS and HBM
on AMD, each with a workload whose work Diescope counts itself, at full
load and on fewer SMs, and checks that the counter reads what that work implies. Takes
under a minute and keeps the GPU fully busy, so nothing else should run on it. A unit of
the table with no workload is listed as not calibrated.

Options:
  --device N   Calibrate GPU N, numbered as nvidia-smi numbers them (0 by default)
  --out FILE   Write the record to FILE. The default is one file per GPU model, driver
               and unit table in $XDG_DATA_HOME/diescope/calibrations (else
               ~/.local/share/diescope/calibrations)
  --quick      Short loads, for checking the setup. A quick record is not a calibration
  --allow-no-fan
               Load a datacenter GPU that reports no fan, which calibrate refuses
               otherwise. Use it only with an agreed thermal margin: a full load can trip
               a thermal shutdown on a GPU that relies on its chassis for cooling
  --allow-vm   Load a GPU that runs in a VM, which calibrate refuses otherwise. Use it
               only with the host admin's agreement: calibrate can't see the host's
               cooling or the other tenants

calibrate also refuses a GPU that other processes compute on, and a Turing GPU, which
has no workloads: it runs on Ampere, Ada, Hopper, Blackwell and the MI300X. The NVIDIA
checks of a GPU's fan, VM and other processes are not made on AMD.

Exit status: 0 when every unit checked passed, 1 when one failed or was inconclusive.";

/// `calibrate`'s flags.
#[derive(clap::Args)]
pub(crate) struct Options {
    /// Calibrate GPU N, numbered as nvidia-smi numbers them (0 by default)
    #[arg(long, value_name = "N", default_value_t = 0, hide_default_value = true)]
    device: u32,
    /// Write the record to FILE, in place of the data folder
    #[arg(long, value_name = "FILE")]
    out: Option<PathBuf>,
    /// Run short loads: a setup check, never a calibration
    #[arg(long)]
    quick: bool,
    /// Load a datacenter GPU that reports no fan, with a warning
    #[arg(long)]
    allow_no_fan: bool,
    /// Load a GPU that runs in a VM, with a warning
    #[arg(long)]
    allow_vm: bool,
    /// Taken only to refuse it: calibrate runs no command
    #[arg(trailing_var_arg = true, hide = true, value_name = "COMMAND")]
    command: Vec<String>,
}

pub(crate) fn run(opts: Options) -> Result<ExitCode> {
    if !opts.command.is_empty() {
        bail!("calibrate takes no command; got {}", opts.command.join(" "));
    }
    let replay = fake::replaying();
    let gpu = if replay {
        collect::open_fake(opts.device)?
    } else {
        collect::open(opts.device)?
    };
    let id = gpu.device.identity();
    let unit_table = refuse::unit_table(id)?;
    let amd = id.architecture.as_deref().is_some_and(refuse::is_amd);
    if !replay && !amd {
        let facts = refuse::read(id.index, opts.allow_no_fan, opts.allow_vm)?;
        for warning in refuse::decide(&facts).map_err(anyhow::Error::msg)? {
            eprintln!("diescope: {warning}");
        }
    }
    let mut info = record::GpuInfo {
        name: id.name.clone(),
        driver: id.driver.clone(),
        chip: String::new(),
        unit_table,
    };
    // Resolved before any load, so a run with nowhere to write stops first.
    let path = record::path(opts.out.as_deref(), &info)?;
    let steps = if opts.quick { rig::QUICK } else { rig::FULL };
    let mut replayed = None;
    let mut heat_limit = None;
    let (geometry, runs) = if replay {
        let r = recording::load(&fake::recording())?;
        info.chip = r.chip.clone();
        let cc = r.cc();
        let family = match r.table() {
            Some(table) => Some(table.to_string()),
            None => refuse::family(cc).map(str::to_string),
        };
        let architecture = (r.architecture.clone())
            .or(family)
            .or_else(|| id.architecture.clone());
        let arch = architecture.as_deref().unwrap_or("this architecture");
        let recorded = collect::Identity {
            index: id.index,
            name: if r.table().is_some() {
                r.chip.clone()
            } else {
                id.name.clone()
            },
            pci_bus_id: id.pci_bus_id.clone(),
            driver: id.driver.clone(),
            architecture: architecture.clone(),
            compute_capability: r.table().is_none().then_some((cc.0 as u32, cc.1 as u32)),
            memory_peak: id.memory_peak,
        };
        info.unit_table = refuse::unit_table(&recorded)?;
        let table = units::table_by_key(Some(&info.unit_table));
        let tensor = table.map_or_else(Default::default, units::UnitTable::tensor_counts);
        replayed = Some(collect::layout_for(&recorded));
        (r.geometry(tensor), r.runs(arch, tensor)?)
    } else {
        let live = if amd {
            live_amd::run(&gpu, steps, opts.quick)?
        } else {
            live::run(&gpu, steps, opts.quick)?
        };
        info.chip = live.chip;
        heat_limit = live.heat_limit;
        (live.geometry, live.runs)
    };
    let input = record::Input {
        gpu: info,
        layout: replayed.as_ref().unwrap_or(&gpu.layout),
        quick: opts.quick,
        steps,
        geometry,
        runs,
        heat_limit,
    };
    let record = record::build(input, crate::time::now_ns() / 1_000_000_000);
    print!("{}", report::render(&record));
    record::write(&path, &record)?;
    println!("Calibration record: {}", path.display());
    Ok(if record.passed() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    })
}
