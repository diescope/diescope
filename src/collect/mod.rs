//! Where measurements come from. A GPU has two small traits: a chip source (hardware
//! counters, per-unit throughput) and a device source (identity, GPU-Util, the engines
//! GPU-Util doesn't count, holders). The rest of Diescope works only with
//! these traits and the types here, never with NVML or CUPTI directly.

pub(crate) mod amd;
#[cfg(any(target_os = "macos", test))]
pub(crate) mod apple;
pub(crate) mod catalog;
pub(crate) mod fake;
pub(crate) mod nvidia;
pub(crate) mod plan;

pub(crate) mod sampler;

/// A libloading error with its cause. libloading 0.9 says only "dlopen failed" or "dlsym
/// failed" and keeps the file, the missing dependency or the symbol in `source()`, so every
/// place that loads a library shows the whole chain.
pub(crate) fn load_error_text(e: &dyn std::error::Error) -> String {
    let mut text = e.to_string();
    let mut cause = e.source();
    while let Some(c) = cause {
        text.push_str(": ");
        text.push_str(&c.to_string());
        cause = c.source();
    }
    text
}

/// `load_error_text` as an `anyhow` error, for `map_err` at a loading call.
pub(crate) fn load_error(e: libloading::Error) -> anyhow::Error {
    anyhow::Error::msg(load_error_text(&e))
}

use anyhow::Result;

/// How a chip note marking the counters as misbehaving begins.
pub(crate) const MARK_ON_RUN: &str = "the chip counters misbehaved on this run:";

/// The process sampling the chip counters is gone (`sampler`), so they stopped
/// mid-run. The text is the reader's note. Callers keep what was sampled before.
#[derive(Debug)]
pub(crate) struct SamplerDied(pub(crate) String);

impl std::fmt::Display for SamplerDied {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for SamplerDied {}

/// One timed sample. `values` follow the GPU's `Layout`. NaN in an engine slot means that
/// engine couldn't be read; NaN anywhere else marks a broken sample.
///
/// `start_ns` and `end_ns` are Unix wall-clock time in nanoseconds (`CLOCK_REALTIME`),
/// the clock GPU-Util spans use, so the two line up by time. A collector whose counters
/// stamp another clock (`CLOCK_BOOTTIME`) converts, or stamps each read itself, before
/// returning samples.
pub(crate) struct Sample {
    pub(crate) start_ns: u64,
    pub(crate) end_ns: u64,
    pub(crate) values: Vec<f64>,
}

/// How a value is read from the device, for reports and records: the method is public.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Recipe {
    /// One counter, already a percent of its peak.
    Metric(&'static str),
    /// The mean of two counters, each a percent of its own equal peak: a unit split in
    /// two halves of the same size, read together (FP32 on Ampere and Ada).
    MeanOf(&'static str, &'static str),
    /// The sum of two counters, each a percent of the same peak: work that shares one
    /// budget, read together (FP32 and FP16 on Apple G13X).
    #[allow(dead_code)]
    SumOf(&'static str, &'static str),
    /// One counter, a percent of a peak its unit can't reach, times `factor`: the share of
    /// what the unit does reach. L1 on Turing, whose data path tops out at half the
    /// counter's peak.
    Scaled { metric: &'static str, factor: f64 },
    /// Bytes read plus bytes written, two raw counters, as a share of the GPU's peak memory
    /// bandwidth over each sample: DRAM where the counter that gives a percent of peak
    /// doesn't fit one PM sampling pass beside the rest (Turing).
    BytesOverPeak {
        read: &'static str,
        write: &'static str,
    },
    /// A bandwidth counter in GiB/s as a percent of a peak in GB/s: 100 x GiB/s x
    /// 1.073741824 / `peak_gbs` (Apple GPUs' external memory); `plus` is a second counter
    /// summed to the first (the M1 Ultra's read and write).
    #[allow(dead_code)]
    GibPerSecOverPeak {
        counter: &'static str,
        plus: Option<&'static str>,
        peak_gbs: f64,
    },
    /// A field the device tool reports, already a percent: `tool` names the tool ("nvml")
    /// and `field` its field ("`encoder_utilization`").
    Device {
        tool: &'static str,
        field: &'static str,
    },
    /// A raw count over each sample, not a percent: `quantity` says what it counts, for
    /// example "bytes". Rates come from it, never from a percent times a peak.
    Count {
        metric: &'static str,
        quantity: &'static str,
    },
}

/// How one unit is measured.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct UnitInfo {
    /// `None` where the source doesn't read the unit yet.
    pub(crate) recipe: Option<Recipe>,
    /// A sentence or two for every report, starting with the unit's name.
    pub(crate) note: Option<&'static str>,
    /// What the unit is in this source's hardware, where the catalog's meaning names
    /// another vendor's.
    pub(crate) meaning: Option<&'static str>,
}

/// A raw count the source samples beside the percentages, for a unit's absolute rate.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Count {
    /// The unit it's a rate for, by slug, for example "dram".
    pub(crate) unit: &'static str,
    /// Always a `Recipe::Count`.
    pub(crate) recipe: Recipe,
}

/// What a sample's values are, in order: chip units, then engines GPU-Util doesn't count
/// (video codecs, for example), then diagnostics, then raw counts.
#[derive(Clone)]
pub(crate) struct Layout {
    pub(crate) chip_units: Vec<&'static str>,
    /// Each unit's catalog slug, chip units then engines, in the same order: what
    /// records, reports, and Prometheus key the unit by, whatever its display name.
    /// Empty when the layout doesn't say, and then `key` derives it from the name.
    pub(crate) unit_slugs: Vec<&'static str>,
    pub(crate) engines: Vec<&'static str>,
    pub(crate) diagnostics: Vec<&'static str>,
    /// One sentence per diagnostic, in the same order, saying what it measures.
    pub(crate) diagnostic_definitions: Vec<&'static str>,
    /// How each unit is measured, chip units then engines. Empty when the source
    /// doesn't say, as for samples recorded before it did.
    pub(crate) unit_info: Vec<UnitInfo>,
    /// Each diagnostic's recipe, in order. Empty when the source doesn't say.
    pub(crate) diagnostic_recipes: Vec<Recipe>,
    /// Raw counts, each a value in every sample after the diagnostics: the total over
    /// the sample's span, not a percent.
    pub(crate) counts: Vec<Count>,
}

impl Layout {
    /// No units, diagnostics, or counts.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn empty() -> Layout {
        Layout {
            chip_units: Vec::new(),
            unit_slugs: Vec::new(),
            engines: Vec::new(),
            diagnostics: Vec::new(),
            diagnostic_definitions: Vec::new(),
            unit_info: Vec::new(),
            diagnostic_recipes: Vec::new(),
            counts: Vec::new(),
        }
    }

    /// Whether value `index` is a raw count, which a sample may lack: a missing count
    /// leaves the percentages usable.
    #[cfg(test)]
    pub(crate) fn is_count(&self, index: usize) -> bool {
        (self.diagnostic_range().end..self.len()).contains(&index)
    }

    /// The class of unit `index`: an engine by position, otherwise its catalog class.
    ///
    /// Panics on a chip unit whose slug the catalog doesn't list. Every vendor layout
    /// takes its slugs from catalog kinds, and a test over every table
    /// (`every_table_unit_has_a_class`) fails first, so a panic here is a layout built
    /// wrongly in code, never a data error.
    pub(crate) fn class(&self, index: usize) -> catalog::UnitClass {
        if self.is_engine(index) {
            return catalog::UnitClass::Engine;
        }
        let slug = match self.unit_slugs.get(index) {
            Some(s) => (*s).to_string(),
            None => slug(self.chip_units.get(index).copied().unwrap_or("")),
        };
        match catalog::class_of(&slug) {
            Some(class) => class,
            None => {
                panic!("unit {index} ({slug:?}) is not in the unit catalog, so it has no class")
            }
        }
    }

    /// Every unit, chip units then engines, including the engines DIE-Util leaves out.
    pub(crate) fn units(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.chip_units.iter().chain(&self.engines).copied()
    }

    pub(crate) fn n_units(&self) -> usize {
        self.chip_units.len() + self.engines.len()
    }

    /// Whether value `index` is an engine, which may be unavailable.
    pub(crate) fn is_engine(&self, index: usize) -> bool {
        (self.chip_units.len()..self.n_units()).contains(&index)
    }

    /// Values per sample.
    pub(crate) fn len(&self) -> usize {
        self.n_units() + self.diagnostics.len() + self.counts.len()
    }

    /// Where the diagnostics are in a sample's values.
    pub(crate) fn diagnostic_range(&self) -> std::ops::Range<usize> {
        self.n_units()..self.n_units() + self.diagnostics.len()
    }

    /// The key a unit or diagnostic named `name` goes by: a unit's catalog slug, or for
    /// a diagnostic, or a layout without slugs, the slug of its name.
    pub(crate) fn key(&self, name: &str) -> String {
        // A layout that gives slugs gives one per unit; a short list would key some units
        // by catalog and others by name.
        assert!(
            self.unit_slugs.is_empty() || self.unit_slugs.len() == self.n_units(),
            "{} unit slugs for {} units",
            self.unit_slugs.len(),
            self.n_units()
        );
        match self.units().position(|u| u == name) {
            Some(i) if !self.unit_slugs.is_empty() => self.unit_slugs[i].to_string(),
            _ => slug(name),
        }
    }
}

/// A unit's identifier: lowercase, with each run of other characters as one `_`.
/// "Load/store" is "`load_store`", "SM active" is "`sm_active`". Records, reports, and
/// Prometheus key units by it, since display names can change with copy edits.
pub(crate) fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('_') {
            out.push('_');
        }
    }
    out.trim_end_matches('_').to_string()
}

/// How GPU-Util spans are produced.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum UtilSource {
    /// From the vendor's own timestamped samples. GPU-Util is known up to the newest one.
    Samples,
    /// One reading per poll, booked to the time since the previous poll. The vendor's
    /// averaging period isn't known, so the span is an estimate.
    Polls,
}

/// GPU-Util over one span of time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct UtilSpan {
    pub(crate) start_ns: u64,
    pub(crate) end_ns: u64,
    pub(crate) value: f64,
    pub(crate) source: UtilSource,
}

impl UtilSpan {
    /// The same check `metrics::gpu_util_over_samples` applies before using a span.
    pub(crate) fn is_usable(&self) -> bool {
        self.end_ns != u64::MAX && self.end_ns > self.start_ns && self.value.is_finite()
    }
}

pub(crate) struct Identity {
    pub(crate) index: u32,
    pub(crate) name: String,
    pub(crate) pci_bus_id: String,
    /// Driver version, when the device reports one.
    pub(crate) driver: Option<String>,
    /// The chip family, for example "Blackwell", when the device reports one it knows.
    pub(crate) architecture: Option<String>,
    /// CUDA compute capability, (major, minor), when known. It tells chips of one family
    /// apart where their units differ: GA100 is 8.0, GA102 to GA107 are 8.6, and GA10B is
    /// 8.7, all "Ampere" to NVML.
    pub(crate) compute_capability: Option<(u32, u32)>,
    /// The most the GPU's memory can move, in bytes per second, from its bus width and
    /// highest memory clock, when the device reports them.
    pub(crate) memory_peak: Option<f64>,
}

/// Chip counters: per-unit throughput sampled on a timer.
pub(crate) trait ChipSource {
    /// Value of `chip_source` in records, for example "cupti-pm".
    fn label(&self) -> &'static str;

    /// The chip's architecture name, for example "GB205".
    fn chip(&self) -> &str;

    /// Puts the source in one of three states. `on`: counters enabled and sampling.
    /// `on` false, `disable` false (paused): no sampling, counters stay enabled. `on`
    /// false, `disable` true (disabled): counters fully off.
    ///
    /// Asking for on while on, or for paused while paused or disabled, does nothing.
    /// Asking for disabled while paused disables. Leaving `on` appends the samples still
    /// buffered to `out`.
    ///
    /// Implementations may draw the same power while paused as while on. Only disabled
    /// guarantees the counters are off.
    ///
    /// On `Err` the source still reports its old state, but the counters may be partway
    /// through the change: sampling stopped but still enabled, for example. A failed
    /// disable may leave the counters on, and then the source refuses to turn them on
    /// again for the rest of the process: asking for on errors with the reason.
    fn set(&mut self, on: bool, disable: bool, out: &mut Vec<Sample>) -> Result<()>;

    /// Appends the samples finished since the last call to `out`, oldest first, without
    /// waiting for new ones. Chip-unit and diagnostic slots are filled; engine slots are
    /// not. Callers add them with `with_engines`.
    fn drain(&mut self, out: &mut Vec<Sample>) -> Result<()>;

    /// Things a reader of the results should know about how the counters behaved since
    /// the last call, one line each, for example samples that lost their timing. Counts
    /// restart, so each call describes only the samples drained since the one before.
    /// Empty when there's nothing to say.
    fn take_notes(&mut self) -> Vec<String> {
        Vec::new()
    }

    /// Whether this source ever yields samples. False for a GPU whose counters aren't
    /// read yet: its run has GPU-Util over the whole run and no DIE-Util.
    fn reads_counters(&self) -> bool {
        true
    }

    /// Whether the time between samples can differ from the interval asked for, so a
    /// reader needs it measured from the samples' own spans: the sys clock trigger on
    /// Turing and GA100, whose interval is a count of clocks.
    fn interval_varies(&self) -> bool {
        false
    }

    /// Ends the source for good, after its last samples were taken, and gives the CPU
    /// time a separate process sampling it used, when there is one: what the measurement
    /// cost discloses. Labels and notes still answer after.
    fn finish(&mut self) -> Option<std::time::Duration> {
        None
    }

    /// What `run` says about a capture's window, once the capture has ended: Apple's
    /// xctrace capture. `None` for a source without one.
    fn capture_facts(&self) -> Option<CaptureFacts> {
        None
    }

    /// Every counter's mean in every bin of the capture, kept or not, for counters.csv.
    fn counter_rows(&self) -> Vec<CounterRow> {
        Vec::new()
    }

    /// Called once after the run: moves what the source kept to the folder the user asked
    /// for, and deletes it only when `stored` says the run's records were written and
    /// read back. An `Err` says where the files stayed.
    fn keep_records(&mut self, _stored: bool) -> Result<()> {
        Ok(())
    }

    /// The run's bounds, once it has ended: the source's records say which of its bins
    /// the run left out.
    fn clip_to_run(&mut self, _start_ns: u64, _end_ns: u64) {}

    /// Once the run has decided which bins count: the samples it kept and, by reason, how
    /// many bins it left out. The source's own diagnostics read from this, not from its
    /// own idea of which bins count.
    fn settled(&mut self, _kept: &[Sample], _left_out: &[(&'static str, u64)]) {}

    /// Files a source keeps about its run, as (name, bytes), for the report folder.
    fn diagnostics(&self) -> Vec<(&'static str, Vec<u8>)> {
        Vec::new()
    }

    /// Whether its results are experimental (Apple's xctrace capture): reports say so.
    fn experimental(&self) -> bool {
        false
    }

    /// Turns the counters off for a run that's given up on them (the counters failed, or
    /// the command couldn't be waited for): no samples are wanted. By default, disabled,
    /// with the samples dropped.
    fn abort(&mut self) {
        let _ = self.set(false, true, &mut Vec::new());
    }
}

/// One counter's mean over one bin of a capture: a row of counters.csv.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CounterRow {
    /// The bin, Unix ns on the run's clock, like `Sample::start_ns`.
    pub(crate) start_ns: u64,
    pub(crate) end_ns: u64,
    pub(crate) id: u32,
    pub(crate) name: String,
    pub(crate) samples: u64,
    pub(crate) incomplete: u64,
    pub(crate) rows: u64,
    pub(crate) mean: Option<f64>,
    pub(crate) left_out: Option<&'static str>,
}

/// A capture's window and the bins it left out, in plain numbers.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CaptureFacts {
    pub(crate) capture_start_ns: u64,
    pub(crate) pause: std::time::Duration,
    pub(crate) limit_s: u64,
    pub(crate) bin_ms: u64,
    pub(crate) trace_stop_save: std::time::Duration,
}

/// Device-level readings.
pub(crate) trait DeviceSource {
    /// Fixed for the life of the source.
    fn identity(&self) -> &Identity;

    /// Appends the GPU-Util spans produced since the last call, oldest first and
    /// non-overlapping (`metrics` relies on this). `now_ns` is the current time on the
    /// same clock as `Sample::start_ns`; polling sources book their reading up to it.
    fn read_util(&mut self, now_ns: u64, out: &mut Vec<UtilSpan>);

    /// Whether spans come from timestamped samples or from polling. It can change to
    /// polling after a failure, and doesn't change back; `util_fallback` says why.
    fn util_source(&self) -> UtilSource;

    /// The label for spans from `source` in records and dumps, for example "nvml-samples".
    fn util_label(&self, source: UtilSource) -> &'static str;

    /// Why GPU-Util is polled rather than sampled, if it is.
    fn util_fallback(&self) -> Option<&'static str>;

    /// True when the spans read so far cover up to `t_ns`, inclusive: a span ending
    /// exactly at `t_ns` reaches it.
    fn util_reaches(&self, t_ns: u64) -> bool;

    /// Current engine readings, in `Layout::engines` order. `None` is unavailable, not
    /// idle.
    fn engines_now(&self) -> Vec<Option<f64>>;

    /// The processes holding the GPU, compute and graphics, by pid. `None` when the list
    /// couldn't be read, which differs from an empty list: nobody holds it.
    fn compute_holders(&self) -> Option<Vec<u32>>;

    /// The libraries this source read the GPU through and their versions, for the
    /// report, for example ("amd_smi", "26.2.2"). Empty when it has none to name.
    fn libraries(&self) -> Vec<(&'static str, String)> {
        Vec::new()
    }

    /// Why GPU-Util couldn't be read for the run, when the device never read it; the run
    /// then fails with this instead of reporting nothing.
    fn util_error(&self) -> Option<String> {
        None
    }

    /// The GPU clock and power averaged over the window from `start_ns` to `end_ns`, on the
    /// clock of `UtilSpan`. `None` when this source reads neither.
    fn clock_power_over(&self, _start_ns: u64, _end_ns: u64) -> Option<ClockPower> {
        None
    }

    /// The memory traffic over the window from `start_ns` to `end_ns`: `None` when this
    /// source doesn't try to read it, `Err` with the reason when it tried and can't.
    fn memory_traffic_over(
        &self,
        _start_ns: u64,
        _end_ns: u64,
    ) -> Option<Result<MemoryTraffic, String>> {
        None
    }

    /// The DCS histogram of each interval the source read, empty bins for one that had
    /// none; empty when the source has no such channel.
    fn traffic_rows(&self) -> &[TrafficRow] {
        &[]
    }

    /// The intervals `clock_power_over` averages, each on the clock of `UtilSpan`; empty
    /// when this source reads neither. They need not align with the `UtilSpan`s.
    fn spans(&self) -> &[Span] {
        &[]
    }
}

/// One interval of a source's clock and power readings placed in time, for the means over
/// a window of a run. `start_ns` and `end_ns` are on the caller's clock, whatever it is,
/// as long as a window uses the same.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Span {
    pub(crate) start_ns: u64,
    pub(crate) end_ns: u64,
    /// MHz times ticks, summed over the powered states the frequency table covers.
    pub(crate) mhz_ticks: f64,
    /// Those ticks.
    pub(crate) covered: u64,
    /// Ticks in every powered state, whether or not the frequency table covers it.
    pub(crate) powered: u64,
    /// Energy over the interval on the `GPU` channel, mJ; `None` when it was not read.
    pub(crate) gpu_mj: Option<f64>,
    /// The same on the `GPU Energy` channel, mJ.
    pub(crate) energy_mj: Option<f64>,
}

impl Span {
    /// The share of the span inside `start_ns` to `end_ns`, 0 to 1.
    pub(crate) fn share(&self, start_ns: u64, end_ns: u64) -> f64 {
        let inside = self
            .end_ns
            .min(end_ns)
            .saturating_sub(self.start_ns.max(start_ns));
        match self.end_ns.checked_sub(self.start_ns) {
            Some(len) if len > 0 => inside as f64 / len as f64,
            _ => 0.0,
        }
    }
}

/// The energy channel one window reads, the same for all its spans so that a counter
/// that advances in delayed steps is never counted on both: `GPU` when it reads above 0
/// in at least half the window's powered spans, else `GPU Energy` where any span in the
/// window read it, else `GPU`. A window with no powered span skips the first test.
pub(crate) fn window_channel(
    spans: &[Span],
    start_ns: u64,
    end_ns: u64,
) -> fn(&Span) -> Option<f64> {
    let inside = || spans.iter().filter(|s| s.share(start_ns, end_ns) > 0.0);
    let moving = |s: &&Span| s.gpu_mj.is_some_and(|mj| mj > 0.0);
    let powered = inside().filter(|s| s.powered > 0).count();
    let live = inside().filter(|s| s.powered > 0).filter(moving).count();
    let gpu = powered > 0 && 2 * live >= powered;
    if gpu || inside().all(|s| s.energy_mj.is_none()) {
        |s| s.gpu_mj
    } else {
        |s| s.energy_mj
    }
}

/// What a source read of the GPU's clock and power over a window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ClockPower {
    /// Mean clock over the time the GPU was powered, MHz; `None` when it never was.
    pub(crate) clock_mhz: Option<f64>,
    /// Mean power over the window, W; `None` when the machine gives no GPU energy.
    pub(crate) power_w: Option<f64>,
    /// The share of the window the intervals received cover, 0 to 1.
    pub(crate) time_coverage: f64,
    /// The share of the GPU's powered time the clock table covers, 0 to 1.
    pub(crate) clock_coverage: f64,
}

/// Whole-run memory traffic as a source reads it: a diagnostic, never a unit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct MemoryTraffic {
    /// Mean rate over the window, GB/s.
    pub(crate) gbs: f64,
    /// Half the width of the source's bins, GB/s.
    pub(crate) resolution_gbs: f64,
    /// The chip's published peak, GB/s, where it is known.
    pub(crate) peak_gbs: Option<f64>,
}

impl MemoryTraffic {
    /// `gbs` as a percent of the published peak.
    pub(crate) fn share_of(&self, gbs: f64) -> Option<f64> {
        self.peak_gbs.map(|p| 100.0 * gbs / p)
    }
}

/// One interval's DCS histogram placed in time, on the clock of `Span`: the samples
/// counted in each bin, lowest first; no bins when the interval had no channel.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TrafficRow {
    pub(crate) start_ns: u64,
    pub(crate) end_ns: u64,
    pub(crate) bins: Vec<u64>,
}

/// How a caller reads chip counters, so sources can size their buffers to it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Cadence {
    /// Sampling interval.
    pub(crate) interval_ms: u64,
    /// How often the caller drains, about.
    pub(crate) drain_ms: u64,
    /// The longest stall in draining the caller wants to lose nothing over.
    pub(crate) hold_ms: u64,
}

/// Opens chip counters for a cadence.
pub(crate) type ChipOpener = Box<dyn Fn(Cadence) -> Result<Box<dyn ChipSource>>>;

/// The name of Apple's opt-in xctrace capture: `run --counters xctrace`.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) const XCTRACE: &str = "xctrace";

/// Checks DIR before any capture: a new folder or an empty one, which the check proves
/// writable by writing in it (a new one is made).
pub(crate) fn check_keep_dir(dir: &std::path::Path) -> Result<()> {
    use anyhow::{bail, Context};
    let name = dir.display();
    match std::fs::read_dir(dir) {
        Ok(mut entries) => {
            if entries.next().is_some() {
                bail!("--keep-capture {name}: the folder isn't empty");
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => std::fs::create_dir_all(dir)
            .with_context(|| format!("--keep-capture {name}: can't create the folder"))?,
        Err(e) => bail!("--keep-capture {name}: not an empty folder or a new one ({e})"),
    }
    let probe = dir.join(".diescope-write-test");
    std::fs::write(&probe, b"")
        .and_then(|()| std::fs::remove_file(&probe))
        .with_context(|| format!("--keep-capture {name}: can't write to the folder"))
}

/// What a source says before the folder where it kept its records.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) const RECORDS_STAY: &str = "diescope: xctrace's records stay in";

/// What an opt-in capture is asked for: its longest length, and the folder that keeps
/// its trace, if one was asked for.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) struct Capture {
    pub(crate) limit: std::time::Duration,
    pub(crate) keep: Option<std::path::PathBuf>,
}

/// Opens an opt-in chip source for a cadence and a capture: the layout its samples
/// follow, which its chip decides, and the source.
pub(crate) type OptInOpener =
    Box<dyn Fn(Cadence, Capture) -> Result<(Layout, Box<dyn ChipSource>)>>;

/// A GPU on this machine, with the sources it supports.
pub(crate) struct Gpu {
    /// The GPU's number: the one `--device` takes, and nvidia-smi shows.
    pub(crate) index: u32,
    pub(crate) device: Box<dyn DeviceSource>,
    pub(crate) layout: Layout,
    open_chip: ChipOpener,
    opt_in: Option<(&'static str, OptInOpener)>,
}

impl Gpu {
    pub(crate) fn new(
        device: Box<dyn DeviceSource>,
        layout: Layout,
        open_chip: ChipOpener,
    ) -> Self {
        Gpu {
            index: device.identity().index,
            device,
            layout,
            open_chip,
            opt_in: None,
        }
    }

    /// The GPU with a chip source `run` uses only when asked by `name` (`--counters
    /// NAME`): Apple's xctrace capture.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(crate) fn with_opt_in(mut self, name: &'static str, opener: OptInOpener) -> Self {
        self.opt_in = Some((name, opener));
        self
    }

    /// Opens the opt-in chip source `name` for `cadence`, capturing at most `capture`:
    /// the layout its samples follow, and the source.
    pub(crate) fn open_opt_in(
        &self,
        name: &str,
        cadence: Cadence,
        capture: Capture,
    ) -> Result<(Layout, Box<dyn ChipSource>)> {
        match &self.opt_in {
            Some((n, open)) if *n == name => open(cadence, capture),
            _ => anyhow::bail!("this GPU has no '{name}' chip source"),
        }
    }

    /// Opens the chip counters for `cadence`. Can fail (no permission, another profiler
    /// holding them); device numbers still work when it does.
    pub(crate) fn open_chip(&self, cadence: Cadence) -> Result<Box<dyn ChipSource>> {
        (self.open_chip)(cadence)
    }
}

/// The GPU at `index`, numbered as nvidia-smi numbers them. No other GPU is opened, so a
/// broken one elsewhere stays silent.
pub(crate) fn open(index: u32) -> Result<Gpu> {
    if fake::requested() {
        return open_fake(index);
    }
    #[cfg(target_os = "macos")]
    if let Some(mut gpu) = apple_or_none(open_one(1, index, |_| apple::open_gpu()))? {
        gpu.index = index;
        return Ok(gpu);
    }
    let mut gpu = pick(nvidia::count(), || nvidia::open(index), || amd::open(index))?;
    gpu.index = index;
    Ok(gpu)
}

/// An Apple GPU that opened, or `None` on a Mac with no supported Apple GPU, where the
/// NVIDIA path may still find one. Any other failure keeps its text.
#[cfg(any(target_os = "macos", test))]
fn apple_or_none(opened: Result<Gpu>) -> Result<Option<Gpu>> {
    match opened {
        Ok(gpu) => Ok(Some(gpu)),
        Err(e) if e.is::<apple::NoAppleGpu>() => Ok(None),
        Err(e) => Err(e),
    }
}

/// The GPU to open: NVIDIA's where NVML counts any, else AMD's. When NVML can't be used
/// at all (no driver loaded), AMD is still tried, and if it has no GPU either, NVML's
/// error is the one said, since it says what to fix.
fn pick<T>(
    nvidia_count: Result<u32>,
    nvidia: impl FnOnce() -> Result<Option<T>>,
    amd: impl FnOnce() -> Result<Option<T>>,
) -> Result<T> {
    let found = match nvidia_count {
        Ok(n) if n > 0 => nvidia()?,
        Ok(_) => amd()?,
        Err(e) => return amd()?.ok_or(e),
    };
    found.ok_or_else(|| anyhow::anyhow!(NO_GPU))
}

/// The fake GPU. One, so another index fails as a missing GPU does.
pub(crate) fn open_fake(index: u32) -> Result<Gpu> {
    let mut gpu = open_one(1, index, |_| Ok(fake::open()))?;
    gpu.index = index;
    Ok(gpu)
}

/// The sample layout of a GPU, from its identity alone: the table for its architecture.
/// Chosen before counters open, since opening them can fail and the layout must not.
pub(crate) fn layout_for(id: &Identity) -> Layout {
    if amd::units::has_table(id.architecture.as_deref(), &id.name) {
        return amd::units::layout_for(id.architecture.as_deref(), &id.name);
    }
    nvidia::units::layout_for(nvidia::units::key_for(
        id.architecture.as_deref(),
        id.compute_capability,
    ))
}

/// The unit table that measures a GPU, from its architecture and compute capability
/// (`nvidia::units::key_for`). `None` without one. One architecture can have two tables.
pub(crate) fn unit_table(id: &Identity) -> Option<String> {
    nvidia::units::key_for(id.architecture.as_deref(), id.compute_capability)
        .map(str::to_string)
        .or_else(|| amd::units::table_key(id.architecture.as_deref(), &id.name))
        .or_else(|| apple_table(id))
}

#[cfg(not(any(target_os = "macos", test)))]
fn apple_table(_: &Identity) -> Option<String> {
    None
}

/// A Mac GPU's table: the checked chip's key, else "xctrace". The chip is the name
/// without its "(N-core GPU)".
#[cfg(any(target_os = "macos", test))]
fn apple_table(id: &Identity) -> Option<String> {
    let chip = apple::units::chip_of(&id.name)?;
    let checked = apple::units::checked(id.architecture.as_deref(), Some(chip));
    Some(checked.map_or("xctrace", |c| c.key).to_string())
}

/// Opens device `index` of `count`, and no other.
fn open_one<T>(count: u32, index: u32, open: impl FnOnce(u32) -> Result<T>) -> Result<T> {
    if count == 0 {
        anyhow::bail!(NO_GPU);
    }
    if index >= count {
        anyhow::bail!("no GPU {index} here; GPUs are numbered 0 to {}", count - 1);
    }
    // The caller names the GPU by the number it was asked for, which across vendors
    // isn't `index`.
    open(index)
}

/// Prints a line to stderr. Everything Diescope prints about devices goes through here.
pub(crate) fn say(text: String) {
    #[cfg(test)]
    SAID.with(|s| s.borrow_mut().push(text.clone()));
    eprintln!("{text}");
}

#[cfg(test)]
thread_local! {
    /// What `say` printed on this thread, for tests.
    pub(crate) static SAID: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The one-line error when there is no NVIDIA GPU to open.
pub(crate) const NO_GPU: &str =
    "no NVIDIA GPU found, and no AMD GPU found (needs a GPU and its driver)";

/// Fills the engine slots of `samples` with `readings`, in `Layout::engines` order. An
/// unavailable reading is stored as NaN. There must be one reading per engine; a missing
/// one is a bug in the source, caught in debug builds and stored as unavailable otherwise,
/// so the samples keep their layout instead of being dropped as malformed.
pub(crate) fn with_engines(layout: &Layout, samples: &mut [Sample], readings: &[Option<f64>]) {
    debug_assert_eq!(
        readings.len(),
        layout.engines.len(),
        "one reading per engine"
    );
    let at = layout.chip_units.len();
    let values: Vec<f64> = (0..layout.engines.len())
        .map(|i| readings.get(i).copied().flatten().unwrap_or(f64::NAN))
        .collect();
    for s in samples {
        s.values.splice(at..at, values.iter().copied());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout() -> Layout {
        Layout {
            chip_units: vec!["a", "b"],
            unit_slugs: Vec::new(),
            engines: vec!["e1", "e2"],
            diagnostics: vec!["d"],
            diagnostic_definitions: vec!["what d measures"],
            unit_info: Vec::new(),
            diagnostic_recipes: Vec::new(),
            counts: Vec::new(),
        }
    }

    /// A unit's key is its catalog slug, whatever its display name; anything else, or a
    /// layout without slugs, keys by its name.
    #[test]
    fn units_key_by_catalog_slug() {
        let mut l = layout();
        assert_eq!(l.key("a"), "a");
        l.chip_units = vec!["Tensor+FP16", "FP32"];
        l.unit_slugs = vec!["tensor", "fp32", "video_encode", "video_decode"];
        assert_eq!(l.key("Tensor+FP16"), "tensor");
        assert_eq!(l.key("e2"), "video_decode");
        // Diagnostics key by their names.
        assert_eq!(l.key("d"), "d");
        assert_eq!(l.key("SM active"), "sm_active");
    }

    #[test]
    fn engines_go_between_chip_units_and_diagnostics() {
        // A drained sample holds chip units, then diagnostics.
        let mut samples = vec![Sample {
            start_ns: 0,
            end_ns: 1,
            values: vec![1.0, 2.0, 9.0],
        }];
        with_engines(&layout(), &mut samples, &[Some(50.0), None]);
        let v = &samples[0].values;
        assert_eq!(v.len(), layout().len());
        assert_eq!(&v[..3], &[1.0, 2.0, 50.0]);
        assert!(v[3].is_nan(), "unavailable engine is NaN");
        assert_eq!(v[4], 9.0);
    }

    #[test]
    fn an_opt_in_source_that_fails_to_open_or_is_unknown_says_why() {
        let cadence = Cadence {
            interval_ms: 10,
            drain_ms: 1000,
            hold_ms: 1000,
        };
        let capture = || Capture {
            limit: std::time::Duration::from_secs(1),
            keep: None,
        };
        let failing: OptInOpener = Box::new(|_, _| anyhow::bail!("xctrace is not installed"));
        let gpu = open_fake(0).unwrap().with_opt_in(XCTRACE, failing);
        let e = gpu.open_opt_in(XCTRACE, cadence, capture()).err().unwrap();
        assert_eq!(e.to_string(), "xctrace is not installed");
        let e = gpu.open_opt_in("other", cadence, capture()).err().unwrap();
        assert_eq!(e.to_string(), "this GPU has no 'other' chip source");
        let e = open_fake(0)
            .unwrap()
            .open_opt_in(XCTRACE, cadence, capture());
        assert_eq!(
            e.err().unwrap().to_string(),
            "this GPU has no 'xctrace' chip source"
        );
    }

    #[test]
    fn the_keep_folder_is_new_or_empty_and_writable() {
        let base = std::env::temp_dir().join(format!("diescope-keep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let fresh = base.join("a/b");
        check_keep_dir(&fresh).unwrap();
        assert!(fresh.is_dir());
        check_keep_dir(&fresh).unwrap();
        assert_eq!(std::fs::read_dir(&fresh).unwrap().count(), 0);
        std::fs::write(fresh.join("x"), "1").unwrap();
        let e = check_keep_dir(&fresh).unwrap_err().to_string();
        assert!(e.ends_with("the folder isn't empty"), "{e}");
        let file = base.join("file");
        std::fs::write(&file, "1").unwrap();
        let e = check_keep_dir(&file).unwrap_err().to_string();
        assert!(e.contains("not an empty folder or a new one"), "{e}");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn only_a_missing_apple_gpu_falls_through_to_nvidia() {
        let none = apple_or_none(Err(apple::NoAppleGpu.into()));
        assert!(none.unwrap().is_none());
        let lost = "couldn't subscribe to IOReport's GPU channels";
        let e = apple_or_none(Err(anyhow::anyhow!(lost))).err().unwrap();
        assert_eq!(e.to_string(), lost);
        let bad = open_one(1, 3, |_| -> Result<Gpu> { unreachable!() });
        let e = apple_or_none(bad).err().unwrap();
        assert_eq!(e.to_string(), "no GPU 3 here; GPUs are numbered 0 to 0");
    }

    #[test]
    fn open_one_touches_only_the_device_asked_for() {
        // GPU 1 is broken; asking for GPU 0 never opens it, so nothing about it is said.
        let mut tried = Vec::new();
        let gpu = open_one(2, 0, |i| {
            tried.push(i);
            if i == 1 {
                anyhow::bail!("device lost");
            }
            Ok(i)
        });
        assert_eq!(gpu.unwrap(), 0);
        assert_eq!(tried, [0]);
        let e = open_one(2, 1, |_| -> Result<u32> { anyhow::bail!("device lost") }).unwrap_err();
        assert_eq!(format!("{e:#}"), "device lost");
        let e = open_one(2, 5, Ok).unwrap_err();
        assert_eq!(e.to_string(), "no GPU 5 here; GPUs are numbered 0 to 1");
        assert_eq!(open_one(0, 0, Ok).unwrap_err().to_string(), NO_GPU);
    }

    /// Where NVML has no GPU or can't be used, AMD is tried; NVML's error is said only
    /// when AMD has none either.
    #[test]
    fn amd_is_tried_where_nvidia_is_not_usable() {
        let nvidia = || Ok(Some("nvidia"));
        let amd = || Ok(Some("amd"));
        let none = || Ok(None);
        assert_eq!(pick(Ok(2), nvidia, amd).unwrap(), "nvidia");
        assert_eq!(pick(Ok(0), nvidia, amd).unwrap(), "amd");
        let loaded = || anyhow::anyhow!("no NVIDIA GPU found (the NVIDIA driver is not loaded)");
        assert_eq!(pick(Err(loaded()), nvidia, amd).unwrap(), "amd");
        let e = pick(Err(loaded()), nvidia, none).unwrap_err();
        assert_eq!(e.to_string(), loaded().to_string());
        assert_eq!(pick(Ok(0), nvidia, none).unwrap_err().to_string(), NO_GPU);
        let broken = || -> Result<Option<&str>> { anyhow::bail!("amd-smi failed") };
        let e = pick(Err(loaded()), nvidia, broken).unwrap_err();
        assert_eq!(e.to_string(), "amd-smi failed");
    }
}
