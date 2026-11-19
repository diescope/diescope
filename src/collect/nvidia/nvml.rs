//! NVML as a device source: identity, GPU-Util, video engines, and the processes holding
//! the GPU.

use crate::collect::{DeviceSource, Identity, UtilSource, UtilSpan};
use anyhow::{Context, Result};
use nvml_wrapper::enum_wrappers::device::Clock;
use nvml_wrapper::error::NvmlError;
use nvml_wrapper::{Device, Nvml};
use std::sync::OnceLock;

static NVML: OnceLock<Nvml> = OnceLock::new();

/// NVML for the life of the process, so devices can be held without a borrow. `None` when
/// libnvidia-ml isn't installed, which means no NVIDIA GPU here.
pub(crate) fn nvml() -> Result<Option<&'static Nvml>> {
    if let Some(n) = NVML.get() {
        return Ok(Some(n));
    }
    match Nvml::init() {
        Ok(n) => Ok(Some(NVML.get_or_init(|| n))),
        Err(NvmlError::LibloadingError(_) | NvmlError::LibraryNotFound) => Ok(None),
        // The library is installed but the kernel module isn't running: still no usable GPU,
        // with a reason worth stating.
        Err(NvmlError::DriverNotLoaded) => {
            anyhow::bail!("no NVIDIA GPU found (the NVIDIA driver is not loaded)")
        }
        Err(e) => Err(e).context("could not initialize NVML"),
    }
}

/// A GPU's DRAM moves data twice per clock NVML reports: GDDR6, GDDR6X, GDDR7 and HBM all
/// run at twice it (a T4's 5001 MHz is 10 Gb/s a pin, its 256-bit bus 320 GB/s).
const TRANSFERS_PER_CLOCK: f64 = 2.0;

/// The most a memory with a bus `bus_bits` wide and a highest clock of `clock_mhz` can
/// move, in bytes per second. `None` when NVML gave either as zero or not at all.
fn memory_peak(bus_bits: Option<u32>, clock_mhz: Option<u32>) -> Option<f64> {
    let (bits, mhz) = (bus_bits.filter(|b| *b > 0)?, clock_mhz.filter(|c| *c > 0)?);
    Some(f64::from(bits) / 8.0 * f64::from(mhz) * 1e6 * TRANSFERS_PER_CLOCK)
}

pub(crate) struct NvmlDevice {
    dev: Device<'static>,
    ident: Identity,
    reader: UtilReader,
}

impl NvmlDevice {
    pub(crate) fn new(nvml: &'static Nvml, index: u32) -> Result<Self> {
        let dev = nvml.device_by_index(index)?;
        let pci = dev.pci_info().ok();
        let ident = Identity {
            index,
            name: dev.name().unwrap_or_default(),
            pci_bus_id: pci.map(|p| p.bus_id).unwrap_or_default(),
            driver: nvml.sys_driver_version().ok(),
            // The variant names are NVIDIA's family names ("Blackwell", "Ampere").
            architecture: dev
                .architecture()
                .ok()
                .filter(|a| *a != nvml_wrapper::enums::device::DeviceArchitecture::Unknown)
                .map(|a| format!("{a:?}")),
            compute_capability: dev
                .cuda_compute_capability()
                .ok()
                .and_then(|c| Some((u32::try_from(c.major).ok()?, u32::try_from(c.minor).ok()?))),
            memory_peak: memory_peak(
                dev.memory_bus_width().ok(),
                dev.max_clock_info(Clock::Memory).ok(),
            ),
        };
        Ok(NvmlDevice {
            dev,
            ident,
            reader: UtilReader::new(),
        })
    }
}

impl DeviceSource for NvmlDevice {
    fn identity(&self) -> &Identity {
        &self.ident
    }

    fn read_util(&mut self, now_ns: u64, out: &mut Vec<UtilSpan>) {
        self.reader.read(&self.dev, now_ns, mono_ns(), out);
    }

    fn util_source(&self) -> UtilSource {
        self.reader.source()
    }

    fn util_label(&self, source: UtilSource) -> &'static str {
        match source {
            UtilSource::Samples => "nvml-samples",
            UtilSource::Polls => "nvml-polls",
        }
    }

    fn util_fallback(&self) -> Option<&'static str> {
        self.reader.fallback_reason()
    }

    fn util_reaches(&self, t_ns: u64) -> bool {
        self.reader.reaches(t_ns)
    }

    /// NVML reports video engine use over its own recent window, so each drain tags its
    /// new samples with the current reading. `None` when NVML can't read an engine (no
    /// video engine, or a failed read): that engine is unavailable, which is not the same
    /// as idle.
    fn engines_now(&self) -> Vec<Option<f64>> {
        vec![
            self.dev
                .encoder_utilization()
                .ok()
                .map(|u| u.utilization as f64),
            self.dev
                .decoder_utilization()
                .ok()
                .map(|u| u.utilization as f64),
        ]
    }

    /// The processes with a compute context on the GPU, by pid.
    fn compute_holders(&self) -> Option<Vec<u32>> {
        let list = self.dev.running_compute_processes().ok()?;
        Some(list.into_iter().map(|p| p.pid).collect())
    }
}

/// NVML documents its utilization period as 1/6 s to 1 s depending on the product, so a
/// reading is booked to at most the second before it.
const MAX_NVML_PERIOD_NS: u64 = 1_000_000_000;

/// Reads GPU-Util as timestamped spans. Uses NVML's own samples (`nvmlDeviceGetSamples`,
/// about every 200 ms on the GPUs tested) and falls back to polling
/// `nvmlDeviceGetUtilizationRates`, for good, on a GPU or driver that doesn't support them
/// or when reading them keeps failing.
struct UtilReader {
    source: UtilSource,
    /// Why polling replaced samples, once it has.
    fallback: Option<&'static str>,
    last_sample_us: Option<u64>,
    last_poll_ns: Option<u64>,
    // The timers below run on the monotonic clock (`mono_ns`), which stands still while
    // the machine is suspended and doesn't step with the wall clock.
    /// Errors in a row from `nvmlDeviceGetSamples`, and when the streak began.
    failures: u32,
    failing_since_mono: Option<u64>,
    /// The stall clock: when it last restarted, and reads since then that brought no new
    /// sample.
    progress_mono: Option<u64>,
    empty_reads: u32,
    /// Whether any of those reads was an error, for the stall's reason.
    errors_in_stall: bool,
    /// When a stall was first checked, with the timestamps in NVML's whole buffer then,
    /// sorted.
    probe_buffer: Option<(u64, Vec<u64>)>,
    last_read_mono: Option<u64>,
}

/// Monotonic ns since the first call in this process. On Linux, `Instant` doesn't advance
/// while the machine is suspended.
fn mono_ns() -> u64 {
    static START: OnceLock<std::time::Instant> = OnceLock::new();
    let ns = START
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_nanos();
    u64::try_from(ns).unwrap_or(u64::MAX)
}

/// `nvmlDeviceGetSamples` failing this many reads in a row, over at least
/// `MAX_SAMPLE_FAILURE_NS`, switches a GPU to polling. Both, so the policy holds whether
/// reads come every 100 ms (`run`) or every few seconds (a slow caller). Chosen, not
/// measured.
const MIN_SAMPLE_FAILURES: u32 = 3;
/// Half of NVML's roughly 14 s buffer, so samples missed while failing could still be
/// caught up if reads recover before the switch. Chosen, not measured.
const MAX_SAMPLE_FAILURE_NS: u64 = 7_000_000_000;
/// No new sample for this long, over at least `MIN_EMPTY_READS` reads, switches a GPU to
/// polling. Samples come every 1/6 s to 1 s, so this is a stall, not a slow GPU. Longer
/// than `MAX_SAMPLE_FAILURE_NS`, so a run of errors is named as errors first. A gap this
/// long between two reads restarts the clock instead, since it says nothing about the GPU.
/// Chosen, not measured.
const STALL_NS: u64 = 10_000_000_000;
/// Reads in a row without a new sample before a stall can switch, so one read after a
/// pause can't. Chosen, not measured.
const MIN_EMPTY_READS: u32 = 3;
/// The reasons for a stall. Must match `STALL_NS`.
pub(crate) const STALL_REASON: &str = "no GPU-Util samples for 10 s";
pub(crate) const STALL_REASON_ERRORS: &str = "no GPU-Util samples for 10 s (read errors seen)";

/// What `UtilReader` reads from a GPU, so tests can stand in for one.
trait UtilApi {
    /// NVML's GPU-Util samples newer than `since_us`, as (timestamp in µs, value).
    fn util_samples(&self, since_us: Option<u64>) -> Result<Vec<(u64, f64)>, NvmlError>;

    /// GPU-Util right now, 0 to 100.
    fn util_now(&self) -> Result<f64, NvmlError>;
}

impl UtilApi for Device<'_> {
    fn util_samples(&self, since_us: Option<u64>) -> Result<Vec<(u64, f64)>, NvmlError> {
        use nvml_wrapper::enum_wrappers::device::Sampling;
        use nvml_wrapper::enums::device::SampleValue;
        let samples = self.samples(Sampling::GpuUtilization, since_us)?;
        Ok(samples
            .iter()
            .map(|s| {
                let v = match s.value {
                    SampleValue::F64(v) => v,
                    SampleValue::U32(v) => v as f64,
                    SampleValue::U64(v) => v as f64,
                    SampleValue::I64(v) => v as f64,
                };
                (s.timestamp, v)
            })
            .collect())
    }

    fn util_now(&self) -> Result<f64, NvmlError> {
        self.utilization_rates().map(|u| u.gpu as f64)
    }
}

impl UtilReader {
    pub(crate) fn new() -> Self {
        UtilReader {
            source: UtilSource::Samples,
            fallback: None,
            last_sample_us: None,
            last_poll_ns: None,
            failures: 0,
            failing_since_mono: None,
            progress_mono: None,
            empty_reads: 0,
            errors_in_stall: false,
            probe_buffer: None,
            last_read_mono: None,
        }
    }

    pub(crate) fn source(&self) -> UtilSource {
        self.source
    }

    /// Why GPU-Util is polled: "this GPU reports no utilization samples", "the driver
    /// lacks nvmlDeviceGetSamples", "nvmlDeviceGetSamples kept failing", `STALL_REASON`, or
    /// `STALL_REASON_ERRORS`. `None` while samples are in use.
    fn fallback_reason(&self) -> Option<&'static str> {
        self.fallback
    }

    /// Whether the spans read so far reach `t_ns`. Polling reaches the time of each read.
    pub(crate) fn reaches(&self, t_ns: u64) -> bool {
        match self.source {
            UtilSource::Samples => self
                .last_sample_us
                .is_some_and(|t| t.saturating_mul(1000) >= t_ns),
            UtilSource::Polls => self.last_poll_ns.is_some_and(|t| t >= t_ns),
        }
    }

    /// Appends the spans NVML has produced since the last read. `now_ns` is wall-clock
    /// time, for spans; `mono` is `mono_ns()`, for the failure and stall timers.
    pub(crate) fn read(
        &mut self,
        gpu: &impl UtilApi,
        now_ns: u64,
        mono: u64,
        out: &mut Vec<UtilSpan>,
    ) {
        if self.source == UtilSource::Samples {
            // A long gap between reads (a stopped process, a slow caller) is no evidence
            // about the GPU.
            if self
                .last_read_mono
                .is_none_or(|l| mono.saturating_sub(l) >= STALL_NS)
            {
                self.restart_stall(mono);
            }
            self.last_read_mono = Some(mono);
            let result = gpu.util_samples(self.last_sample_us);
            if matches!(result, Ok(_) | Err(NvmlError::NotFound)) {
                // The call worked, even if nothing was new, so the error streak ends.
                self.failures = 0;
                self.failing_since_mono = None;
            }
            match result {
                Ok(points) => {
                    let before = self.last_sample_us;
                    self.last_sample_us = spans_from_samples(before, points.into_iter(), out);
                    if self.last_sample_us != before {
                        self.restart_stall(mono);
                        return;
                    }
                    if !self.stalled(gpu, mono) {
                        return;
                    }
                }
                Err(NvmlError::NotSupported) => {
                    self.source = UtilSource::Polls;
                    self.fallback = Some("this GPU reports no utilization samples");
                }
                Err(NvmlError::FunctionNotFound | NvmlError::FailedToLoadSymbol(_)) => {
                    self.source = UtilSource::Polls;
                    self.fallback = Some("the driver lacks nvmlDeviceGetSamples");
                }
                // No new samples yet. Not a failure: reads can come faster than samples.
                // Only a stall switches.
                Err(NvmlError::NotFound) => {
                    if !self.stalled(gpu, mono) {
                        return;
                    }
                }
                // Other errors are taken as transient at first: NVML's buffer holds about
                // 14 s, so the next read catches up, and any time it doesn't shows up as
                // lower coverage. While they last, GPU-Util stays known only up to the
                // last sample, which would leave the end of a run without it. So errors
                // that persist switch this GPU to polling for good, and so does a stall
                // with errors in it.
                Err(_) => {
                    self.errors_in_stall = true;
                    let since = *self.failing_since_mono.get_or_insert(mono);
                    self.failures += 1;
                    if self.failures >= MIN_SAMPLE_FAILURES
                        && mono.saturating_sub(since) >= MAX_SAMPLE_FAILURE_NS
                    {
                        self.source = UtilSource::Polls;
                        self.fallback = Some("nvmlDeviceGetSamples kept failing");
                    } else if !self.stalled(gpu, mono) {
                        return;
                    }
                }
            }
        }
        if let Ok(value) = gpu.util_now() {
            // The first poll after the switch starts where the samples ended, so the switch
            // itself loses no time.
            let start = self
                .last_poll_ns
                .or(self.last_sample_us.map(|t| t.saturating_mul(1000)))
                .unwrap_or(now_ns)
                .max(now_ns.saturating_sub(MAX_NVML_PERIOD_NS));
            out.push(UtilSpan {
                start_ns: start,
                end_ns: now_ns,
                value,
                source: UtilSource::Polls,
            });
        }
        self.last_poll_ns = Some(now_ns);
    }

    fn restart_stall(&mut self, mono: u64) {
        self.progress_mono = Some(mono);
        self.empty_reads = 0;
        self.errors_in_stall = false;
        self.probe_buffer = None;
    }

    /// Counts a read that brought no new sample, and switches to polling if that makes a
    /// stall. Returns whether it did.
    fn stalled(&mut self, gpu: &impl UtilApi, mono: u64) -> bool {
        self.empty_reads += 1;
        let since = self.progress_mono.unwrap_or(mono);
        if self.empty_reads < MIN_EMPTY_READS || mono.saturating_sub(since) < STALL_NS {
            return false;
        }
        // NVML stamps samples with wall-clock time and returns only those newer than the
        // last one seen. After the wall clock steps back, new samples are older, so every
        // read comes back empty while samples still flow. They still add timestamps to
        // the whole buffer; a real stall doesn't. The newest timestamp alone won't do:
        // samples from before the step stay newest until they age out. Comparing takes
        // two checks at least one sample period apart.
        let buffer: Option<Vec<u64>> = gpu.util_samples(None).ok().map(|p| {
            let mut ts: Vec<u64> = p.iter().map(|(t, _)| *t).filter(|t| *t != 0).collect();
            ts.sort_unstable();
            ts.dedup();
            ts
        });
        match (self.probe_buffer.take(), buffer) {
            (Some((_, prev)), Some(now)) if now.iter().any(|t| prev.binary_search(t).is_err()) => {
                self.restart_stall(mono);
                self.probe_buffer = Some((mono, now));
                return false;
            }
            (Some((at, prev)), _) if mono.saturating_sub(at) < MAX_NVML_PERIOD_NS => {
                self.probe_buffer = Some((at, prev));
                return false;
            }
            (None, Some(now)) if !now.is_empty() => {
                self.probe_buffer = Some((mono, now));
                return false;
            }
            _ => {}
        }
        self.source = UtilSource::Polls;
        self.fallback = Some(if self.errors_in_stall {
            STALL_REASON_ERRORS
        } else {
            STALL_REASON
        });
        true
    }
}

/// Turns NVML samples, as (timestamp in µs, value), into spans: each covers the time since
/// the sample before it, up to a second. Returns the newest timestamp seen. The first
/// sample ever seen only marks a start, since what came before it is unknown.
fn spans_from_samples(
    last_us: Option<u64>,
    points: impl Iterator<Item = (u64, f64)>,
    out: &mut Vec<UtilSpan>,
) -> Option<u64> {
    // NVML returns its ring buffer as stored: not in time order, with empty slots at 0.
    let mut points: Vec<(u64, f64)> = points
        .filter(|(t, v)| *t != 0 && last_us.is_none_or(|l| *t > l) && v.is_finite())
        .collect();
    points.sort_by_key(|(t, _)| *t);
    points.dedup_by_key(|(t, _)| *t);
    let mut prev = last_us;
    for (t, v) in points {
        let end_ns = t.saturating_mul(1000);
        if let Some(p) = prev {
            out.push(UtilSpan {
                start_ns: p
                    .saturating_mul(1000)
                    .max(end_ns.saturating_sub(MAX_NVML_PERIOD_NS)),
                end_ns,
                value: v,
                source: UtilSource::Samples,
            });
        }
        prev = Some(t);
    }
    prev
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: u64 = 1_000_000;

    fn util(start_ms: u64, end_ms: u64, value: f64) -> UtilSpan {
        UtilSpan {
            start_ns: start_ms * MS,
            end_ns: end_ms * MS,
            value,
            source: UtilSource::Samples,
        }
    }

    #[test]
    fn nvml_samples_become_back_to_back_spans() {
        // As NVML returns its ring buffer: out of order, with empty slots at 0.
        let raw = [
            (1_400_000, 40.0),
            (0, 0.0),
            (1_000_000, 10.0),
            (1_200_000, 20.0),
            (0, 0.0),
        ];
        let mut out = Vec::new();
        let last = spans_from_samples(None, raw.into_iter(), &mut out);
        assert_eq!(last, Some(1_400_000));
        // The first sample only marks a start.
        assert_eq!(out, [util(1000, 1200, 20.0), util(1200, 1400, 40.0)]);

        // The next read continues from the last timestamp and skips what it has seen.
        let mut out = Vec::new();
        let raw = [(1_200_000, 20.0), (1_400_000, 40.0), (1_600_000, 70.0)];
        let last = spans_from_samples(last, raw.into_iter(), &mut out);
        assert_eq!(last, Some(1_600_000));
        assert_eq!(out, [util(1400, 1600, 70.0)]);
    }

    type Answer = Result<Vec<(u64, f64)>, NvmlError>;

    /// A GPU whose sample reads answer as `script` says for the time of the read, in ms.
    /// GPU-Util is 37 when polled.
    struct Scripted {
        script: fn(u64) -> Answer,
        now_ms: std::cell::Cell<u64>,
    }

    impl UtilApi for Scripted {
        fn util_samples(&self, _since_us: Option<u64>) -> Answer {
            (self.script)(self.now_ms.get())
        }
        fn util_now(&self) -> Result<f64, NvmlError> {
            Ok(37.0)
        }
    }

    /// One new sample, stamped at the time of the read.
    fn fresh(t_ms: u64) -> Answer {
        Ok(vec![(t_ms * 1000, 50.0)])
    }

    /// Reads every `step_ms` from 0 to `until_ms`. Returns the first poll span, if any.
    fn read_until(
        r: &mut UtilReader,
        script: fn(u64) -> Answer,
        step_ms: u64,
        until_ms: u64,
    ) -> Option<UtilSpan> {
        let gpu = Scripted {
            script,
            now_ms: Default::default(),
        };
        let mut out = Vec::new();
        for t in (0..=until_ms).step_by(step_ms as usize) {
            gpu.now_ms.set(t);
            r.read(&gpu, t * MS, t * MS, &mut out);
            if let Some(s) = out.iter().find(|s| s.source == UtilSource::Polls) {
                assert_eq!(s.value, 37.0);
                return Some(*s);
            }
        }
        None
    }

    fn switched_at_ms(span: Option<UtilSpan>) -> Option<u64> {
        span.map(|s| s.end_ns / MS)
    }

    #[test]
    fn persistent_sample_failures_switch_to_polling() {
        // `run` reads every 100 ms: many failures, but the switch waits out the time.
        let mut r = UtilReader::new();
        let span = read_until(&mut r, |_| Err(NvmlError::Unknown), 100, 30_000);
        assert_eq!(switched_at_ms(span), Some(7000));
        assert_eq!(r.source(), UtilSource::Polls);
        assert_eq!(
            r.fallback_reason(),
            Some("nvmlDeviceGetSamples kept failing")
        );
    }

    #[test]
    fn a_stall_switches_to_polling_with_its_own_reason() {
        assert_eq!(
            STALL_REASON,
            format!("no GPU-Util samples for {} s", STALL_NS / 1_000_000_000)
        );
        // NotFound forever, and empty answers forever, both from the first read.
        for script in [|_| Err(NvmlError::NotFound), |_| Ok(Vec::new())] as [fn(u64) -> Answer; 2] {
            let mut r = UtilReader::new();
            let span = read_until(&mut r, script, 100, 60_000);
            assert_eq!(switched_at_ms(span), Some(10_000));
            assert_eq!(r.fallback_reason(), Some(STALL_REASON));
        }
        // Samples flow, then stop.
        let mut r = UtilReader::new();
        let span = read_until(
            &mut r,
            |t| {
                if t <= 3000 {
                    fresh(t)
                } else {
                    Err(NvmlError::NotFound)
                }
            },
            100,
            60_000,
        );
        assert_eq!(switched_at_ms(span), Some(13_000));
        assert_eq!(r.fallback_reason(), Some(STALL_REASON));
    }

    #[test]
    fn a_gap_between_reads_is_not_a_stall() {
        // Samples flow for 5 s, then the process sleeps 15 s (stopped, or a slow caller;
        // a suspend doesn't advance the monotonic clock at all). The first read after
        // says NotFound, as the newest sample is a moment old.
        let gpu = Scripted {
            script: |t| {
                if t <= 5000 {
                    fresh(t)
                } else {
                    Err(NvmlError::NotFound)
                }
            },
            now_ms: Default::default(),
        };
        let mut r = UtilReader::new();
        let mut out = Vec::new();
        let mut read = |r: &mut UtilReader, t: u64| {
            gpu.now_ms.set(t);
            r.read(&gpu, t * MS, t * MS, &mut out);
        };
        for t in (0..=5000).step_by(100) {
            read(&mut r, t);
        }
        read(&mut r, 20_000);
        assert_eq!(r.source(), UtilSource::Samples);
        // A real stall after the gap is still caught, 10 s after it.
        for t in (20_100..=29_900).step_by(100) {
            read(&mut r, t);
        }
        assert_eq!(r.source(), UtilSource::Samples);
        read(&mut r, 30_000);
        assert_eq!(r.fallback_reason(), Some(STALL_REASON));
    }

    #[test]
    fn a_wall_clock_step_back_is_not_a_stall() {
        /// NVML's buffer: samples every 200 ms stamped with wall time, returning those
        /// newer than `since`.
        struct Ring(std::cell::RefCell<Vec<(u64, f64)>>);
        impl UtilApi for Ring {
            fn util_samples(&self, since_us: Option<u64>) -> Answer {
                let newer: Vec<_> = self
                    .0
                    .borrow()
                    .iter()
                    .filter(|(t, _)| since_us.is_none_or(|s| *t > s))
                    .copied()
                    .collect();
                if newer.is_empty() {
                    Err(NvmlError::NotFound)
                } else {
                    Ok(newer)
                }
            }
            fn util_now(&self) -> Result<f64, NvmlError> {
                Ok(37.0)
            }
        }
        // Wall time starts at 10,000 s and steps back an hour at 20 s of monotonic time.
        let wall_ms =
            |mono_ms: u64| 10_000_000 + mono_ms - if mono_ms >= 20_000 { 3_600_000 } else { 0 };
        let gpu = Ring(Default::default());
        let mut r = UtilReader::new();
        let mut out = Vec::new();
        for t in (0..=120_000).step_by(100) {
            if t % 200 == 0 {
                let mut buf = gpu.0.borrow_mut();
                buf.push((wall_ms(t) * 1000, 50.0));
                // About 14 s of samples.
                if buf.len() > 70 {
                    buf.remove(0);
                }
            }
            r.read(&gpu, wall_ms(t) * MS, t * MS, &mut out);
        }
        assert_eq!(r.source(), UtilSource::Samples);
        assert_eq!(r.fallback_reason(), None);

        // A real stall leaves the buffer full but unchanged, and still switches: samples
        // stop at 5 s, the stall check starts at 15 s, and the buffer is compared a
        // second later.
        let gpu = Ring(Default::default());
        let mut r = UtilReader::new();
        let mut switched = None;
        for t in (0..=60_000).step_by(100) {
            if t % 200 == 0 && t <= 5000 {
                gpu.0.borrow_mut().push((wall_ms(t) * 1000, 50.0));
            }
            r.read(&gpu, wall_ms(t) * MS, t * MS, &mut out);
            if r.source() == UtilSource::Polls {
                switched = Some(t);
                break;
            }
        }
        assert_eq!(switched, Some(16_000));
        assert_eq!(r.fallback_reason(), Some(STALL_REASON));
    }

    #[test]
    fn the_first_poll_starts_where_the_samples_ended() {
        // Samples until 3.0 s, then errors from 3.1 s switch at 10.1 s. The poll can book
        // at most a second, but never starts at the switch itself.
        let mut r = UtilReader::new();
        let span = read_until(
            &mut r,
            |t| {
                if t <= 3000 {
                    fresh(t)
                } else {
                    Err(NvmlError::Unknown)
                }
            },
            100,
            60_000,
        )
        .unwrap();
        assert_eq!((span.start_ns / MS, span.end_ns / MS), (9100, 10_100));

        // A switch right after the last sample starts the poll at that sample.
        let mut r = UtilReader::new();
        let gpu = Scripted {
            script: |_| Err(NvmlError::NotSupported),
            now_ms: Default::default(),
        };
        r.last_sample_us = Some(4_800_000);
        let mut out = Vec::new();
        r.read(&gpu, 5000 * MS, 5000 * MS, &mut out);
        assert_eq!((out[0].start_ns / MS, out[0].end_ns / MS), (4800, 5000));
    }

    #[test]
    fn a_success_resets_the_failure_streak() {
        // Fails four reads in five, so each streak lasts 4 s, short of the 7 s that
        // switches.
        let mut r = UtilReader::new();
        let span = read_until(
            &mut r,
            |t| match (t / 1000) % 5 {
                4 => fresh(t),
                _ => Err(NvmlError::Unknown),
            },
            1000,
            60_000,
        );
        assert_eq!(span, None);
        assert_eq!(r.source(), UtilSource::Samples);
    }

    #[test]
    fn a_sample_after_a_long_gap_covers_at_most_a_second() {
        let mut out = Vec::new();
        spans_from_samples(Some(1_000_000), [(5_000_000, 50.0)].into_iter(), &mut out);
        assert_eq!(out, [util(4000, 5000, 50.0)]);
    }

    /// The peak follows from the bus and the clock: a T4's 256 bits at 5001 MHz is 320 GB/s,
    /// an RTX 3090's 384 bits at 9751 MHz 936 GB/s, an A100's 5120 bits at 1215 MHz 1.555
    /// TB/s. Without either, it's unknown.
    #[test]
    fn the_memory_peak_comes_from_the_bus_and_the_clock() {
        let gb = |b, m| memory_peak(Some(b), Some(m)).map(|p| p / 1e9);
        assert!((gb(256, 5001).unwrap() - 320.064).abs() < 1e-6);
        assert!((gb(384, 9751).unwrap() - 936.096).abs() < 1e-6);
        assert!((gb(5120, 1215).unwrap() - 1555.2).abs() < 1e-6);
        assert_eq!(memory_peak(None, Some(5001)), None);
        assert_eq!(memory_peak(Some(256), None), None);
        assert_eq!(memory_peak(Some(0), Some(5001)), None);
        assert_eq!(memory_peak(Some(256), Some(0)), None);
    }
}
