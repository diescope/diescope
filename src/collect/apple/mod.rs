//! Apple silicon GPUs: GPU-Util from IOReport, and the GPU's name and chip from IORegistry
//! and sysctl. No chip counters, no root, no Xcode. The arithmetic (`ioreport`) builds on
//! every platform; only the calls into IOKit (`iokit`) are macOS's.

use crate::collect::{self, ChipSource, DeviceSource, Identity, Layout, Sample};
use crate::collect::{UtilSource, UtilSpan};

#[cfg(any(target_os = "macos", test))]
pub(crate) mod calibrate;
#[cfg(any(target_os = "macos", test))]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod iokit;
mod ioreport;
mod plist;
pub(crate) mod units;
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) mod xctrace;
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) mod xctrace_chip;
pub(crate) mod xctrace_parse;
#[allow(dead_code)]
mod xctrace_store;
#[allow(dead_code)]
mod xctrace_template;

/// The `gpu_util_source` of a Mac run: GPU Stats / GPU Performance States / GPUPH.
pub(crate) const UTIL_SOURCE: &str = "ioreport-gpuph";

/// The Mac has no Apple GPU to read; the only open failure that isn't an error.
#[derive(Debug)]
pub(crate) struct NoAppleGpu;

impl std::fmt::Display for NoAppleGpu {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("no Apple GPU (no AGXAccelerator in IORegistry)")
    }
}

impl std::error::Error for NoAppleGpu {}

/// What a Mac run says before the reason GPU-Util couldn't be read.
const UNREAD: &str = "GPU-Util couldn't be read, so no report was written";

/// Why a Mac run has no GPU-Util though IOReport answered.
const NO_RESIDENCY: &str = "GPU-Util couldn't be read, so no report was written: IOReport's GPUPH residency was zero in every interval";

/// What a Mac's GPU is called in a report.
#[derive(Debug, PartialEq)]
pub(crate) struct Names {
    /// The chip with the GPU's core count, "Apple M4 Max (40-core GPU)".
    pub(crate) gpu: String,
    /// The chip, "Apple M4 Max"; `None` without a brand string.
    pub(crate) chip: Option<String>,
}

/// The names from the CPU brand string and the GPU's core count. The M1 Ultra comes with
/// 48 or 64 GPU cores, so the name says which. Without a brand string the GPU is "Apple
/// GPU" and the chip is unnamed.
pub(crate) fn names(brand: Option<&str>, cores: Option<u32>) -> Names {
    let chip = brand.map(str::trim).filter(|b| !b.is_empty());
    let base = chip.unwrap_or("Apple GPU");
    Names {
        gpu: cores.map_or_else(|| base.to_string(), |n| format!("{base} ({n}-core GPU)")),
        chip: chip.map(str::to_string),
    }
}

/// The GPU family from its AGX class: "AGXAcceleratorG13X" is "G13X".
pub(crate) fn architecture(class: &str) -> Option<String> {
    class.strip_prefix("AGXAccelerator").map(str::to_string)
}

/// Where a Mac GPU's IOReport intervals come from: one per call, covering the time since
/// the call before.
pub(crate) trait Intervals {
    fn read(&mut self) -> anyhow::Result<ioreport::Interval>;
}

#[cfg(target_os = "macos")]
impl Intervals for iokit::Reader {
    fn read(&mut self) -> anyhow::Result<ioreport::Interval> {
        iokit::Reader::read(self)
    }
}

/// The Mac GPU as a device source: GPU-Util from each interval.
struct Device<R> {
    ident: Identity,
    reader: R,
    /// Where the last interval ended; `None` before the first read, which only marks the
    /// start.
    baselined: bool,
    /// Where the last interval that gave GPU-Util ended.
    reached_ns: Option<u64>,
    /// Intervals read, with or without a GPU-Util reading.
    intervals: usize,
    /// Intervals that gave a GPU-Util reading.
    usable: usize,
    /// Reads that failed.
    failures: usize,
    /// The latest read failure.
    error: Option<String>,
    /// A read failed, so the next good one only sets the baseline again.
    stale: bool,
    /// The P-state frequency table, MHz; empty when the chip has none.
    mhz: Vec<u32>,
    /// Each interval's clock and powered ticks, in the order read.
    spans: Vec<collect::Span>,
}

impl<R: Intervals> DeviceSource for Device<R> {
    fn identity(&self) -> &Identity {
        &self.ident
    }

    fn read_util(&mut self, now_ns: u64, out: &mut Vec<UtilSpan>) {
        // A failed read may or may not have moved the reader's baseline.
        let read = self.reader.read();
        let first = !std::mem::replace(&mut self.baselined, true);
        let iv = match read {
            Ok(iv) => iv,
            Err(e) => {
                self.stale = true;
                self.failures += 1;
                self.error = Some(format!("{e:#}"));
                return;
            }
        };
        if first || std::mem::take(&mut self.stale) {
            return;
        }
        let end_ns = now_ns + iv.taken_after_ns;
        let start_ns = end_ns.saturating_sub(iv.dt_ns);
        self.spans
            .push(ioreport::span(&iv, &self.mhz, start_ns, end_ns));
        if let Some(r) = ioreport::decode(&iv) {
            self.usable += 1;
            self.reached_ns = Some(end_ns);
            out.push(UtilSpan {
                start_ns,
                end_ns,
                value: r.util_pct,
                source: UtilSource::Samples,
            });
        }
        self.intervals += 1;
    }

    fn util_source(&self) -> UtilSource {
        UtilSource::Samples
    }

    fn util_label(&self, _source: UtilSource) -> &'static str {
        UTIL_SOURCE
    }

    fn gpu_util_label(&self) -> &'static str {
        "GPU-Util (IOReport)"
    }

    fn util_fallback(&self) -> Option<&'static str> {
        None
    }

    fn util_reaches(&self, t_ns: u64) -> bool {
        self.reached_ns.is_some_and(|l| l >= t_ns)
    }

    fn engines_now(&self) -> Vec<Option<f64>> {
        Vec::new()
    }

    fn compute_holders(&self) -> Option<Vec<u32>> {
        None
    }

    fn util_error(&self) -> Option<String> {
        if self.usable > 0 {
            return None;
        }
        let failed = (self.error.as_ref()).map(|e| format!("{UNREAD}: {e}"));
        failed.or_else(|| (self.intervals > 0).then(|| NO_RESIDENCY.to_string()))
    }

    fn spans(&self) -> &[collect::Span] {
        &self.spans
    }

    fn util_notes(&self) -> Vec<String> {
        let last = self.error.as_deref().filter(|_| self.usable > 0);
        let named = |e: &str| {
            format!(
                "{} IOReport reads failed during the run; the last: {e}",
                self.failures
            )
        };
        last.map(named).into_iter().collect()
    }
}

/// The chip source of a Mac: it reads no counters, so a run has GPU-Util alone.
struct NoCounters {
    chip: String,
}

impl ChipSource for NoCounters {
    fn label(&self) -> &'static str {
        "off"
    }

    fn chip(&self) -> &str {
        &self.chip
    }

    fn set(&mut self, _on: bool, _disable: bool, _out: &mut Vec<Sample>) -> anyhow::Result<()> {
        Ok(())
    }

    fn drain(&mut self, _out: &mut Vec<Sample>) -> anyhow::Result<()> {
        Ok(())
    }

    fn reads_counters(&self) -> bool {
        false
    }
}

/// A Mac GPU read through `reader`, as `run` opens it.
fn gpu_from<R: Intervals + 'static>(
    names: Names,
    driver: Option<String>,
    architecture: Option<String>,
    mhz: Vec<u32>,
    reader: R,
) -> collect::Gpu {
    let ident = Identity {
        index: 0,
        name: names.gpu,
        pci_bus_id: String::new(),
        driver,
        architecture,
        compute_capability: None,
        memory_peak: None,
    };
    let chip = names.chip.unwrap_or_default();
    let device = Device {
        ident,
        reader,
        baselined: false,
        reached_ns: None,
        intervals: 0,
        usable: 0,
        failures: 0,
        error: None,
        stale: false,
        mhz,
        spans: Vec::new(),
    };
    let opener = Box::new(move |_| Ok(Box::new(NoCounters { chip: chip.clone() }) as _));
    collect::Gpu::new(Box::new(device), Layout::empty(), opener)
}

/// Opens the Mac's GPU; an error names what is missing.
#[cfg(target_os = "macos")]
pub(crate) fn open_gpu() -> anyhow::Result<collect::Gpu> {
    let info = iokit::gpu_info()?;
    let brand = iokit::sysctl(c"machdep.cpu.brand_string");
    let macos = iokit::sysctl(c"kern.osproductversion").unwrap_or_default();
    let names = names(brand.as_deref(), info.cores);
    let family = info.agx_class.as_deref().and_then(architecture);
    let chip = names.chip.clone().unwrap_or_default();
    let (cores, version, fam) = (info.cores, macos.clone(), family.clone());
    let gpu = gpu_from(
        names,
        (!macos.is_empty()).then(|| format!("macOS {macos}")),
        family,
        info.mhz,
        iokit::Reader::open()?,
    );
    let xctrace: collect::OptInOpener = Box::new(move |_, capture| {
        xctrace_chip::open(&chip, fam.as_deref(), cores, &version, capture)
    });
    Ok(gpu.with_opt_in(collect::XCTRACE, xctrace))
}

#[cfg(test)]
mod tests;
