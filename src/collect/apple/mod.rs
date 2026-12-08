//! Apple silicon GPUs: GPU-Util, the GPU clock and GPU power from IOReport, and the GPU's
//! name and chip from IORegistry and sysctl. No chip counters, no root, no Xcode. The
//! arithmetic (`ioreport`) builds on every platform; only the calls into IOKit
//! (`iokit`) are macOS's.

use crate::collect::{self, ChipSource, ClockPower, DeviceSource, Identity, Layout, Sample};
use crate::collect::{MemoryTraffic, TrafficRow};
use crate::collect::{UtilSource, UtilSpan};

pub(crate) mod calibrate;
#[cfg(target_os = "macos")]
mod iokit;
pub(crate) mod ioreport;
#[allow(dead_code)]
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

/// Why a Mac run reports no memory traffic.
const NO_DCS: &str = "no memory traffic: IOReport has no PMP / DCS BW / AMCC RD+WR on this Mac";

/// The share of a run DCS samples must cover for its memory traffic to be reported.
const MIN_DCS_COVERAGE: f64 = 0.9;

/// Why a Mac run has no GPU-Util though IOReport answered.
const NO_RESIDENCY: &str = "GPU-Util couldn't be read, so no report was written: IOReport's GPUPH residency was zero in every interval";

/// Why a Mac run reports no memory traffic though the channel was there.
const NO_DCS_SAMPLES: &str = "no memory traffic: IOReport's DCS histogram counted no samples";

/// What a Mac's GPU is called in a report.
#[derive(Debug, PartialEq)]
pub(crate) struct Names {
    /// The chip with the GPU's core count, "Apple M4 Max (40-core GPU)".
    pub(crate) gpu: String,
    /// The chip, "Apple M4 Max"; `None` without a brand string.
    pub(crate) chip: Option<String>,
    /// The GPU's core count, when known.
    pub(crate) cores: Option<u32>,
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
        cores,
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

/// The Mac GPU as a device source: GPU-Util from each interval, and the clock and power
/// kept per interval for the means over the run.
struct Device<R> {
    ident: Identity,
    mhz: Vec<u32>,
    reader: R,
    /// Where the last interval ended; `None` before the first read, which only marks the
    /// start.
    baselined: bool,
    /// Where the last interval that gave GPU-Util ended.
    reached_ns: Option<u64>,
    spans: Vec<collect::Span>,
    /// The DCS histogram of each interval, for the run's memory traffic.
    traffic: Vec<TrafficRow>,
    /// An interval carried the DCS channel, whether or not it counted a sample.
    dcs_seen: bool,
    /// The chip's published memory bandwidth, GB/s.
    peak_gbs: Option<f64>,
    /// Intervals that gave a GPU-Util reading.
    usable: usize,
    /// The latest read failure, as `util_error` words it.
    error: Option<String>,
    /// A read failed, so the next good one only sets the baseline again.
    stale: bool,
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
                self.error = Some(format!(
                    "GPU-Util couldn't be read, so no report was written: {e:#}"
                ));
                return;
            }
        };
        if first || std::mem::take(&mut self.stale) {
            return;
        }
        // The energy covers the samples' span, not the calls'.
        let end_ns = now_ns + iv.taken_after_ns;
        let start_ns = end_ns.saturating_sub(iv.dt_ns);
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
        self.dcs_seen |= !iv.dcs.is_empty();
        self.traffic.push(TrafficRow {
            start_ns,
            end_ns,
            bins: iv.dcs.clone(),
        });
        self.spans
            .push(ioreport::span(&iv, &self.mhz, start_ns, end_ns));
    }

    fn util_source(&self) -> UtilSource {
        UtilSource::Samples
    }

    fn util_label(&self, _source: UtilSource) -> &'static str {
        UTIL_SOURCE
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
        self.error
            .clone()
            .or_else(|| (!self.spans.is_empty()).then(|| NO_RESIDENCY.to_string()))
    }

    fn spans(&self) -> &[collect::Span] {
        &self.spans
    }

    fn traffic_rows(&self) -> &[TrafficRow] {
        if self.dcs_seen {
            &self.traffic
        } else {
            &[]
        }
    }

    fn memory_traffic_over(
        &self,
        start_ns: u64,
        end_ns: u64,
    ) -> Option<Result<MemoryTraffic, String>> {
        let read = ioreport::traffic_over(&self.traffic, start_ns, end_ns);
        Some(match read {
            _ if !self.dcs_seen => Err(NO_DCS.to_string()),
            None => Err(NO_DCS_SAMPLES.to_string()),
            Some((_, share)) if share < MIN_DCS_COVERAGE => Err(format!(
                "no memory traffic: IOReport's DCS histogram covered {} of the run, under the {:.0}% needed",
                crate::metrics::floored_pct(share),
                MIN_DCS_COVERAGE * 100.0
            )),
            Some((gbs, _)) => Ok(MemoryTraffic {
                gbs,
                resolution_gbs: ioreport::DCS_BIN_GBS / 2.0,
                peak_gbs: self.peak_gbs,
            }),
        })
    }

    fn clock_power_over(&self, start_ns: u64, end_ns: u64) -> Option<ClockPower> {
        let m = ioreport::means_over(&self.spans, start_ns, end_ns)?;
        Some(ClockPower {
            clock_mhz: m.clock_mhz,
            power_w: m.power_w,
            time_coverage: m.coverage,
            clock_coverage: m.clock_coverage,
        })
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
    let peak_gbs = units::published_peak_gbs(names.chip.as_deref(), names.cores);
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
        mhz,
        reader,
        baselined: false,
        reached_ns: None,
        spans: Vec::new(),
        traffic: Vec::new(),
        dcs_seen: false,
        peak_gbs,
        usable: 0,
        error: None,
        stale: false,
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
