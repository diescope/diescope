//! CUPTI PM sampling as a chip source.

use super::cupti::{chip_name, image_samples, PmSampler};
use super::units::{layout_for, table_for, UnitTable};
use crate::collect::plan::Plan;
use crate::collect::{Cadence, ChipSource, Sample};
use crate::time::ms_to_ns;
use anyhow::Result;

/// Chip counter sampling. Pausing only stops sampling; disabling also disables PM
/// sampling on the device. CUPTI's profiler can't be initialized twice in one process, so
/// it stays up.
pub(crate) struct CuptiChip {
    sampler: PmSampler,
    /// Values in each sample: the layout's chip values.
    values: usize,
    /// How the chip's metrics become the layout's values.
    plan: Plan,
    /// Where each of the plan's metrics is in a sample, `None` for one the device can't
    /// count; `None` when it counts them all, so samples pass as they come.
    sampled_at: Option<Vec<Option<usize>>>,
    /// Which diagnostics are blank because the device can't count them, if any.
    blank: Vec<String>,
    on: bool,
    /// PM sampling is enabled on the device: on, or paused.
    enabled: bool,
    /// Chip units in each sample, the first values (`Plan::unit_values`): what `Screen`
    /// guards.
    units: usize,
    screen: Screen,
}

impl CuptiChip {
    /// Samples the unit table for the device's chip (`units::table_for`). A chip without a
    /// table is refused, with the reason. So is one whose table doesn't fit the layout's
    /// unit names, which came from `arch`, the table key NVML's architecture and compute
    /// capability gave (`units::key_for`), or NVML's architecture where there's no table.
    /// `calibrate` adds the table's calibrate counts after its own.
    /// `memory_peak` is the GPU's peak memory bandwidth in bytes per second, which a table
    /// that reads DRAM as traffic needs. Diagnostics the device can't count are blank, with
    /// a note; a unit it can't count fails the open.
    pub(crate) fn new(
        device: usize,
        cadence: Cadence,
        arch: Option<&str>,
        memory_peak: Option<f64>,
        calibrate: bool,
    ) -> Result<Self> {
        let chip = chip_name(device)?;
        let table = table_for(&chip)?;
        check_arch(table, &chip, arch)?;
        let extra = if calibrate {
            table.calibrate_counts()
        } else {
            &[]
        };
        let plan = (table.plan_with(memory_peak, extra)).map_err(anyhow::Error::msg)?;
        let optional = table.optional_diagnostics();
        let optional_metrics: Vec<&str> = optional.iter().map(|d| d.1).collect();
        let sampler = PmSampler::new(
            device,
            plan.metrics(),
            &optional_metrics,
            ms_to_ns(cadence.interval_ms)?,
            image_samples(cadence),
        )?;
        Ok(CuptiChip {
            values: plan.values(&[]).len(),
            units: plan.unit_values(),
            sampled_at: sampled_at(plan.metrics(), &sampler.left_out),
            blank: blank_note(&optional, &sampler.left_out)
                .into_iter()
                .collect(),
            sampler,
            plan,
            on: false,
            enabled: false,
            screen: Screen::default(),
        })
    }
}

/// A unit reading over this percent of its peak is a misread, not work: the sample is
/// discarded. Real readings run a little over 100 at most; on GH100 the misreads were
/// 100 to 500 times the sample's neighbors, up to 17,518% (H100 PCIe).
const OVER_PEAK_PCT: f64 = 200.0;

/// A unit reading from this many points below 0 up to 0 is noise around zero: it reads 0
/// and its sample is kept. GB205's FP32 aggregate, a difference of two raw counters, reads
/// -0.0x% while its pipe idles; anything lower is a misread and discards the sample.
const FLOOR_PCT: f64 = -1.0;

/// The note's words for samples dropped at drain boundaries, after "N chip samples were".
/// The evidence is per chip (low on GB205, zero on AD102, 100 to 500 times high on GH100);
/// the drop is on every chip.
const BOUNDARY_WHY: &str = "dropped at drain boundaries, one per drain: the first sample \
                            after a counter drain reads unreliably";

/// The note's words for samples discarded by the guard, after "N chip samples were".
fn over_peak_why() -> String {
    format!(
        "discarded because a unit read below {FLOOR_PCT:.0}% or over {OVER_PEAK_PCT:.0}% of peak"
    )
}

/// What a `CuptiChip` keeps of each drain, and counts of what it dropped since the last
/// `take_noted`.
///
/// The first sample each `drain` call decodes read unreliably on three chips, differently
/// on each: on GB205 load/store and occupancy
/// read about 0.3 of their neighbors, on AD102 SM active reads 0, and on GH100 the
/// instruction-pipe counters read 100 to 500 times too high. So it's dropped on every
/// chip, as a precaution where it wasn't measured. A drain that loops because the image
/// filled is still one call: the samples decoded after a reset follow on from the ones
/// before, so only the call's first sample is a boundary. After a start, the first sample
/// spans setup instead; it's dropped too, but isn't a boundary and isn't counted.
///
/// A dropped sample is uncovered time, not idle time: averages leave it out of both
/// sides. That's unbiased while the workload's phase is independent of the drains'. A
/// workload locked to the drain period (timer-batched work, a fixed frame rate) loses
/// the same phase every drain, which moves a mean by at most the dropped share times
/// that phase's deviation: about 1% of the range at 1 s drains, 10% at 100 ms.
#[derive(Debug, Default)]
struct Screen {
    /// The next sample out is the first since sampling started.
    after_start: bool,
    boundary: u64,
    over_peak: u64,
}

impl Screen {
    /// Screens one drain's samples, `out[before..]`: drops the first, maps the rest to
    /// layout values with `map`, and discards those in which one of the first `units`
    /// values reads below `FLOOR_PCT` or over `OVER_PEAK_PCT`. A unit in [`FLOOR_PCT`, 0)
    /// reads 0 and its sample is kept. A non-finite unit passes: the
    /// summary already treats it as unusable (`metrics::span`), and it isn't a misread.
    fn drain(
        &mut self,
        out: &mut Vec<Sample>,
        before: usize,
        units: usize,
        mut map: impl FnMut(&mut Sample),
    ) {
        if out.len() <= before {
            return;
        }
        let after_start = std::mem::take(&mut self.after_start);
        // The first sample after a start spans setup, not a boundary.
        let boundary = !after_start;
        if boundary {
            self.boundary += 1;
        }
        let skip = usize::from(after_start || boundary);
        let misread = |v: &f64| v.is_finite() && (*v > OVER_PEAK_PCT || *v < FLOOR_PCT);
        for mut s in out.split_off(before).into_iter().skip(skip) {
            map(&mut s);
            for v in s.values.iter_mut().take(units) {
                if (FLOOR_PCT..0.0).contains(v) {
                    *v = 0.0;
                }
            }
            if s.values.iter().take(units).any(misread) {
                self.over_peak += 1;
            } else {
                out.push(s);
            }
        }
    }

    /// The drops since the last call, as `Served::take_noted` gives them; counts restart.
    /// Only the guard's discards mark the run: boundary drops are expected, one per drain.
    fn take_noted(&mut self) -> Vec<(String, u64, bool)> {
        let boundary = std::mem::take(&mut self.boundary);
        let over_peak = std::mem::take(&mut self.over_peak);
        [
            (BOUNDARY_WHY.to_string(), boundary, false),
            (over_peak_why(), over_peak, true),
        ]
        .into_iter()
        .filter(|d| d.1 > 0)
        .collect()
    }
}

/// Where each of `metrics` is in a sample without the `left_out` ones, `None` for one
/// left out. `None` when none is.
fn sampled_at(metrics: &[&str], left_out: &[String]) -> Option<Vec<Option<usize>>> {
    if left_out.is_empty() {
        return None;
    }
    let mut next = 0..;
    Some(
        (metrics.iter())
            .map(|m| match left_out.iter().any(|l| l == m) {
                true => None,
                false => next.next(),
            })
            .collect(),
    )
}

/// A sample's values in the plan's metric order, with NaN for a metric left out, so
/// every diagnostic that reads one is NaN and the layout keeps its shape.
fn in_plan_order(at: &[Option<usize>], raw: &[f64]) -> Vec<f64> {
    (at.iter())
        .map(|i| i.and_then(|i| raw.get(i).copied()).unwrap_or(f64::NAN))
        .collect()
}

/// The note naming the `optional` diagnostics, as (name, metric), whose metric was
/// `left_out`. `None` when none was.
fn blank_note(optional: &[(&str, &str)], left_out: &[String]) -> Option<String> {
    let names: Vec<&str> = (optional.iter())
        .filter(|(_, m)| left_out.iter().any(|l| l == m))
        .map(|(n, _)| *n)
        .collect();
    let (was, which, is) = match names.len() {
        0 => return None,
        1 => ("was", "that diagnostic", "is"),
        _ => ("were", "those diagnostics", "are"),
    };
    Some(format!(
        "{} {was} refused by this device's counter availability, so {which} {is} blank",
        names.join(", ")
    ))
}

/// The table fills the default layout, unit for unit and diagnostic for diagnostic.
fn same_layout(table: &UnitTable) -> bool {
    let (t, d) = (table.layout(), layout_for(None));
    t.chip_units == d.chip_units && t.diagnostics == d.diagnostics
}

/// The layout's unit names came from table `arch` (a key); the chip's table must be
/// the same, or values would show under another unit's name.
fn check_arch(table: &UnitTable, chip: &str, arch: Option<&str>) -> Result<()> {
    match arch {
        // One architecture, two tables: the driver gave no compute capability to pick by.
        Some(a) if a == table.arch && a != table.key => anyhow::bail!(
            "CUPTI's chip name {chip} needs the {} unit table, but the driver gave no compute \
             capability to choose it by, so Diescope can't label {a}'s units",
            table.key
        ),
        Some(a) if a != table.key => anyhow::bail!(
            "the driver's details make this GPU {a}, but CUPTI's chip name {chip} is {}, so \
             Diescope can't tell which unit counters apply",
            table.key
        ),
        None if !same_layout(table) => anyhow::bail!(
            "the driver doesn't name this GPU's architecture, and CUPTI's chip name {chip} \
             is {}, whose units and diagnostics differ from the default, so Diescope \
             can't label them",
            table.arch
        ),
        _ => Ok(()),
    }
}

impl ChipSource for CuptiChip {
    fn label(&self) -> &'static str {
        super::units::CHIP_LABEL
    }

    fn chip(&self) -> &str {
        &self.sampler.chip
    }

    fn set(&mut self, on: bool, disable: bool, out: &mut Vec<Sample>) -> Result<()> {
        if on == self.on {
            // Paused to disabled: sampling has stopped but the counters are still enabled.
            if !on && disable && self.enabled {
                self.sampler.disable()?;
                self.enabled = false;
            }
            return Ok(());
        }
        if on {
            self.sampler.enable()?;
            self.enabled = true;
            self.sampler.start()?;
            self.screen.after_start = true;
        } else {
            self.sampler.stop()?;
            self.drain(out)?;
            if disable {
                self.sampler.disable()?;
                self.enabled = false;
            }
        }
        self.on = on;
        Ok(())
    }

    fn drain(&mut self, out: &mut Vec<Sample>) -> Result<()> {
        let before = out.len();
        // Samples drained before a failure are kept by callers, so they're mapped to
        // the layout whether or not the drain finished.
        let result = self.sampler.drain(out);
        let (plan, at) = (&self.plan, &self.sampled_at);
        self.screen.drain(out, before, self.units, |s| {
            if let Some(at) = at {
                s.values = in_plan_order(at, &s.values);
            }
            s.values = plan.values_over(&s.values, Some(s.end_ns.saturating_sub(s.start_ns)));
        });
        result
    }

    /// The sampler's notes on this run, such as a filled buffer, and the diagnostics
    /// left blank. How each unit is measured is in the layout (`Layout::unit_info`),
    /// which reports and records write.
    fn take_notes(&mut self) -> Vec<String> {
        let mut notes = self.sampler.take_notes();
        notes.extend(self.blank.iter().cloned());
        notes
    }

    fn interval_varies(&self) -> bool {
        self.sampler.interval_varies()
    }
}

impl crate::collect::sampler::Served for CuptiChip {
    fn values(&self) -> usize {
        self.values
    }
    fn room(&self) -> Option<u32> {
        Some(self.sampler.image_samples())
    }
    fn static_notes(&self) -> Vec<String> {
        let mut notes = self.sampler.static_notes();
        notes.extend(self.blank.iter().cloned());
        notes
    }
    fn take_timing(&mut self) -> (u64, u64) {
        let t = self.sampler.take_timing();
        (t.fills, t.untimed)
    }
    fn take_noted(&mut self) -> Vec<(String, u64, bool)> {
        self.screen.take_noted()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// On an A100 VM the links' counters aren't exposed. Their diagnostics read NaN in
    /// every sample, everything else reads as sampled, and the note names them.
    #[test]
    fn diagnostics_the_device_cannot_count_are_blank() {
        let t = table_for("GA100").unwrap();
        let plan = t.plan(Some(1e12)).unwrap();
        let optional = t.optional_diagnostics();
        let left_out: Vec<String> = (optional.iter())
            .filter(|(n, _)| n.starts_with("NVLink") || n.starts_with("PCIe"))
            .map(|(_, m)| m.to_string())
            .collect();
        assert_eq!(left_out.len(), 3);
        let at = sampled_at(plan.metrics(), &left_out).unwrap();
        let sampled = plan.metrics().len() - 3;
        assert_eq!(
            at.iter().flatten().copied().collect::<Vec<_>>(),
            (0..sampled).collect::<Vec<_>>()
        );
        let values = plan.values(&in_plan_order(&at, &vec![7.0; sampled]));
        assert_eq!(
            values.len(),
            plan.values(&[]).len(),
            "the layout keeps its shape"
        );
        let names = t.names().into_iter().chain(t.diagnostic_names());
        for (name, v) in names.zip(&values) {
            let blank = name.starts_with("NVLink") || name.starts_with("PCIe");
            assert_eq!(v.is_nan(), blank, "{name} {v}");
        }
        assert_eq!(
            blank_note(&optional, &left_out).unwrap(),
            "NVLink receive, NVLink transmit, PCIe throughput were refused by this device's \
             counter availability, so those diagnostics are blank"
        );
        assert_eq!(
            blank_note(&optional, &left_out[2..]).unwrap(),
            "PCIe throughput was refused by this device's counter availability, so that \
             diagnostic is blank"
        );
    }

    fn copy(s: &Sample) -> Sample {
        Sample {
            start_ns: s.start_ns,
            end_ns: s.end_ns,
            values: s.values.clone(),
        }
    }

    /// Runs `screen` over each drain of a replay, as `CuptiChip::drain` does, with
    /// sampling started just before the first. Samples pass as recorded.
    fn screened(
        drained: &[usize],
        samples: &[Sample],
        screen: &mut Screen,
        units: usize,
    ) -> Vec<Sample> {
        screen.after_start = true;
        let (mut out, mut at) = (Vec::new(), 0);
        for &n in drained {
            let before = out.len();
            out.extend(samples[at..at + n].iter().map(copy));
            at += n;
            screen.drain(&mut out, before, units, |_| {});
        }
        out
    }

    /// The RTX 5070 Ti laptop's recording (GB205, 100 ms drains): each drain's first sample is dropped,
    /// the one after the start uncounted. Only those go, so every other sample comes
    /// out, in order. The dropped ones are where Load/store and occupancy read low.
    #[test]
    fn each_drains_first_sample_is_dropped_in_a_replay() {
        let r =
            super::super::cupti::tests::replay(include_str!("testdata/cupti/normal.jsonl"), 9201);
        // The recording's metrics: six units, then SM active and occupancy.
        let (lsu, occupancy) = (3, 7);
        let mut screen = Screen::default();
        let out = screened(&r.drained, &r.samples, &mut screen, 6);
        let mut at = 0;
        let firsts: Vec<usize> = (r.drained.iter())
            .filter_map(|&n| {
                let first = (n > 0).then_some(at);
                at += n;
                first
            })
            .collect();
        assert_eq!(firsts.len(), 56, "drains that decoded a sample");
        assert_eq!((screen.boundary, screen.over_peak), (55, 0));
        let rest: Vec<&Sample> = (r.samples.iter().enumerate())
            .filter(|(i, _)| !firsts.contains(i))
            .map(|(_, s)| s)
            .collect();
        assert_eq!(out.len(), rest.len());
        assert!(out.iter().zip(&rest).all(|(a, b)| a.start_ns == b.start_ns));

        // Time-weighted means, before (only the first after the start dropped) and after.
        let mean = |ss: &[&Sample], i: usize| {
            let w = |s: &Sample| (s.end_ns - s.start_ns) as f64;
            let total: f64 = ss.iter().map(|s| w(s)).sum();
            ss.iter().map(|s| s.values[i] * w(s)).sum::<f64>() / total
        };
        let before: Vec<&Sample> = r.samples[firsts[0] + 1..].iter().collect();
        let after: Vec<&Sample> = out.iter().collect();
        for i in [lsu, occupancy] {
            let (b, a) = (mean(&before, i), mean(&after, i));
            assert!(a > b * 1.06, "{i}: {b} to {a}");
        }

        let noted = screen.take_noted();
        assert_eq!(noted, [(BOUNDARY_WHY.to_string(), 55, false)]);
        assert_eq!(
            crate::collect::sampler::noted_notes(&noted, out.len() as u64),
            [
                "55 chip samples were dropped at drain boundaries, one per drain: the first \
                 sample after a counter drain reads unreliably"
            ]
        );
        assert!(screen.take_noted().is_empty(), "the counts restart");
    }

    /// A drain that decodes nothing drops nothing, and the next drain's first sample is
    /// still the one dropped: after a start, uncounted, until a drain has a sample.
    #[test]
    fn an_empty_drain_drops_nothing() {
        let s = |t: u64| Sample {
            start_ns: t,
            end_ns: t + 1,
            values: vec![1.0],
        };
        let samples: Vec<Sample> = (0..5).map(s).collect();
        let mut screen = Screen::default();
        let out = screened(&[0, 2, 0, 3], &samples, &mut screen, 1);
        let starts: Vec<u64> = out.iter().map(|s| s.start_ns).collect();
        assert_eq!(starts, [1, 3, 4]);
        assert_eq!(screen.boundary, 1);
    }

    /// Recorded on an H100 PCIe VM (GH100, `run` at 10 ms with 1 s drains, a llama.cpp
    /// prompt-processing run): samples.csv rows 200 to 214 and 308 to 322.
    /// Rows 205 and 313 are misreads, with Tensor, FP32, and the FMA halves at 100 to
    /// 500 times their neighbors, while SM active and DRAM read normally. The guard
    /// discards them, so DIE-Util and FP32 average near the other samples' median, not
    /// over 100.
    #[test]
    fn the_guard_discards_gh100s_misreads() {
        // Recorded before L1 was a unit, so in the layout of then.
        let layout = crate::fixtures::before_l1(table_for("GH100").unwrap().layout());
        let csv = include_str!("testdata/h100_boundary_samples.csv");
        let mut lines = csv.lines();
        let header: Vec<&str> = lines.next().unwrap().split(',').collect();
        let col = |name: &str| header.iter().position(|h| *h == name).unwrap();
        // samples.csv's columns after the times and DIE-Util: units, engines, then
        // diagnostics and the count. The sampler sends no engine values.
        let units = layout.chip_units.len();
        let engines = layout.engines.len();
        assert_eq!(header.len(), 3 + layout.len());
        assert_eq!(header[3 + units], "video_encode_pct");
        let fp32 = col("fp32_pct") - 3;
        let die = col("die_util_pct");
        let mut samples = Vec::new();
        let mut die_utils = Vec::new();
        for line in lines {
            let f: Vec<f64> = (line.split(','))
                .map(|v| v.parse().unwrap_or(f64::NAN))
                .collect();
            let ns = |s: f64| (s * 1e9).round() as u64;
            let mut values = f[3..].to_vec();
            values.drain(units..units + engines);
            samples.push(Sample {
                start_ns: ns(f[0]),
                end_ns: ns(f[1]),
                values,
            });
            die_utils.push(f[die]);
        }
        assert_eq!(samples.len(), 30);
        let misread: Vec<usize> = (0..30).filter(|&i| die_utils[i] > 10_000.0).collect();
        assert_eq!(misread, [5, 20]);

        let summary = |samples: &[Sample]| {
            let mut s: Vec<Sample> = samples.iter().map(copy).collect();
            crate::collect::with_engines(&layout, &mut s, &[None, None]);
            crate::metrics::summarize(&layout, &s, 0, u64::MAX).unwrap()
        };
        // Unguarded, DIE-Util clamps at 100 and FP32 reads over 1,000%.
        let raw = summary(&samples);
        assert_eq!(raw.die_util, 100.0);
        assert!(raw.units[fp32].unwrap() > 1000.0);

        // As one drain, so the screen drops the first sample too, as it would.
        let mut screen = Screen::default();
        let out = screened(&[30], &samples, &mut screen, units);
        assert_eq!((screen.boundary, screen.over_peak, out.len()), (0, 2, 27));
        let guarded = summary(&out);
        let mut sane: Vec<f64> = (1..30)
            .filter(|i| !misread.contains(i))
            .map(|i| die_utils[i])
            .collect();
        sane.sort_by(f64::total_cmp);
        let median = sane[sane.len() / 2];
        let near = |v: f64| (v - median).abs() < 3.0;
        assert!(near(guarded.die_util), "{} vs {median}", guarded.die_util);
        assert!(near(guarded.units[fp32].unwrap()));

        // 2 of the 29 the guard read marks the run: a boundary drop isn't in the share.
        // The first sample, after the start, isn't counted as a boundary; one is set
        // here to show it stays out.
        screen.boundary = 1;
        let noted = screen.take_noted();
        assert_eq!(
            crate::collect::sampler::noted_notes(&noted, 27),
            [
                "1 chip sample was dropped at drain boundaries, one per drain: the first \
                 sample after a counter drain reads unreliably",
                "2 chip samples were discarded because a unit read below -1% or over 200% of \
                 peak",
                "the chip counters misbehaved on this run: 6.9% of samples were discarded \
                 because a unit read below -1% or over 200% of peak",
            ]
        );
    }

    /// The guard looks only at units: a diagnostic over 200% (GH100's FMA halves read
    /// over 10,000% in a misread sample) discards nothing, and NaN and infinity pass, for
    /// the summary to treat as unusable. A negative unit is a misread. Discards mark the
    /// run only past 1% of the samples.
    #[test]
    fn the_guard_reads_units_only_and_marks_past_one_percent() {
        let s = |t: u64, v: Vec<f64>| Sample {
            start_ns: t,
            end_ns: t + 1,
            values: v,
        };
        let mut samples = vec![s(0, vec![50.0, 50.0])];
        samples.extend((1..=200).map(|t| s(t, vec![50.0, 900.0])));
        samples.push(s(201, vec![f64::NAN, 1.0]));
        samples.push(s(202, vec![f64::INFINITY, 1.0]));
        samples.push(s(203, vec![201.0, 1.0]));
        samples.push(s(204, vec![200.0, 1.0]));
        samples.push(s(205, vec![-0.0, 1.0]));
        samples.push(s(206, vec![-1.5, 1.0]));
        let mut screen = Screen::default();
        let out = screened(&[samples.len()], &samples, &mut screen, 1);
        assert_eq!(screen.over_peak, 2);
        assert_eq!(out.len(), 204);
        // 2 of 206: no mark.
        let noted = screen.take_noted();
        assert_eq!(
            crate::collect::sampler::noted_notes(&noted, 204),
            ["2 chip samples were discarded because a unit read below -1% or over 200% of peak"]
        );
        // 3 of 204 (1.5%): marked.
        let three = vec![(over_peak_why(), 3, true)];
        assert_eq!(
            crate::collect::sampler::noted_notes(&three, 201)[1],
            "the chip counters misbehaved on this run: 1.5% of samples were discarded \
             because a unit read below -1% or over 200% of peak"
        );
    }

    /// GB205's FP32 reads -0.0x% while its pipe idles: that unit reads 0 and its sample is
    /// kept, with its other values untouched, and nothing is discarded. -1 is the edge;
    /// below it, and over 200%, the whole sample is still discarded. The rows have the
    /// GB205 layout, with the reading at FP32's own index.
    #[test]
    fn a_gb205_fp32_a_hair_below_zero_reads_zero_and_keeps_its_sample() {
        let t = table_for("GB205").unwrap();
        let units = t.plan(Some(1e12)).unwrap().unit_values();
        let fp32 = t.names().iter().position(|n| *n == "FP32").unwrap();
        let width = t.names().len() + t.diagnostic_names().len();
        assert_eq!(units, t.names().len());
        let row = |t: u64, fp32_pct: f64| Sample {
            start_ns: t,
            end_ns: t + 1,
            values: (0..width)
                .map(|i| if i == fp32 { fp32_pct } else { 10.0 + i as f64 })
                .collect(),
        };
        let samples = [
            row(0, 50.0),
            row(1, -0.05),
            row(2, -1.0),
            row(3, -1.5),
            row(4, -1.0001),
            row(5, 250.0),
            row(6, 0.0),
        ];
        let mut screen = Screen::default();
        let out = screened(&[samples.len()], &samples, &mut screen, units);
        assert_eq!(screen.over_peak, 3);
        let kept: Vec<(u64, Vec<f64>)> = out.into_iter().map(|s| (s.start_ns, s.values)).collect();
        let want = |t: u64, fp32_pct: f64| row(t, fp32_pct).values;
        assert_eq!(
            kept,
            [(1, want(1, 0.0)), (2, want(2, 0.0)), (6, want(6, 0.0))]
        );
        assert!(kept[0].1[fp32].is_sign_positive());
    }

    #[test]
    fn a_chip_from_another_architecture_is_refused() {
        let t = table_for("TU104").unwrap();
        assert!(check_arch(t, "TU104", Some("Turing")).is_ok());
        // With no architecture from the driver the layout is the default, which no
        // table fills: Turing names its units differently, and the others add the FMA
        // halves as diagnostics.
        let e = check_arch(t, "TU104", None).unwrap_err().to_string();
        assert_eq!(
            e,
            "the driver doesn't name this GPU's architecture, and CUPTI's chip name TU104 \
             is Turing, whose units and diagnostics differ from the default, so Diescope \
             can't label them"
        );
        assert!(check_arch(table_for("GA102").unwrap(), "GA102", None).is_err());
        assert!(check_arch(table_for("GB205").unwrap(), "GB205", Some("Blackwell")).is_ok());
        // An A100 whose compute capability couldn't be read got GA102's layout: its chip
        // is refused, not labeled with GA102's units.
        let e = check_arch(table_for("GA100").unwrap(), "GA100", Some("Ampere"))
            .unwrap_err()
            .to_string();
        assert!(e.contains("the driver gave no compute capability"), "{e}");
        assert!(check_arch(table_for("GA100").unwrap(), "GA100", Some("Ampere GA100")).is_ok());
        let e = check_arch(t, "TU104", Some("Ampere"))
            .unwrap_err()
            .to_string();
        assert_eq!(
            e,
            "the driver's details make this GPU Ampere, but CUPTI's chip name TU104 is Turing, \
             so Diescope can't tell which unit counters apply"
        );
    }
}
