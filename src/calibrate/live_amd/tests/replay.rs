//! The whole calibration over a simulated MI300X: a GPU that works at the rates of the
//! recorded full run, in real time, with counters, heat and the HBM accumulator read from
//! the same simulation.

use super::super::*;
use crate::calibrate::judge::Verdict;
use crate::calibrate::kernels::amd::hip::tests::Fake;
use crate::calibrate::kernels::amd::{hip::Shape, Args};
use crate::calibrate::kernels::STAMP_WORDS;
use crate::calibrate::recording;
use crate::time::now_ns;
use std::cell::RefCell;
use std::collections::HashMap;
use std::time::Duration;

/// The memory runs this much below its steady utilization in the second half of a load's
/// measured batches, so a reading over only part of them differs from the whole.
const LATE: f64 = 0.998;
/// A launch shorter than this is a clock pair or a probe, not a measured batch.
const BATCH_FLOOR_NS: u64 = 1_000_000;
const LATE_AFTER_NS: u64 = 35_000_000;

/// What one unit's workload does per workgroup each second at the simulated GPU's rate.
struct Rate {
    work: f64,
    pct: f64,
    counts: Vec<(String, f64)>,
    /// The shader clock the recorded load ran at, in MHz.
    clock_mhz: f64,
}

/// A stretch of the GPU's timeline spent on one launch.
struct Busy {
    from: u64,
    to: u64,
    unit: usize,
    blocks: u32,
    /// How much of its steady utilization the GPU showed: settling batches run the
    /// memory at half of it, and the second half of a measured run at `LATE`.
    scale: f64,
}

#[derive(Default)]
struct Timeline {
    end: u64,
    events: HashMap<u64, u64>,
    busy: Vec<Busy>,
    funcs: HashMap<u64, usize>,
    /// The run of measured launches on one unit and block count, and when it began.
    steady: Option<(usize, u32, u64)>,
    launched: Vec<(usize, u32)>,
    /// Events recorded after a measured HBM launch: the host reaps them late.
    delayed: Vec<u64>,
    last_hbm: bool,
}

struct Sim {
    fake: Fake,
    rates: Vec<Rate>,
    line: RefCell<Timeline>,
    /// Host time zero of the accumulator's ticks.
    epoch: u64,
    /// How long after a measured HBM batch finishes the host sees it done.
    reap_delay: Duration,
}

/// The rates of the recorded full run's loads: its first load's work, counter, counts and
/// clock, over its blocks and window.
fn recorded_rates() -> Vec<Rate> {
    let run = recording::load("mi300x_full").unwrap();
    judge::amd::JUDGES
        .iter()
        .map(|j| {
            let p = &run.loads(j.recording_key).unwrap()[0];
            let blocks = f64::from(p.blocks);
            let counted = |k: &str| p.count_rates.get(k).copied();
            let hbm = match (p.mem_acc_before, p.mem_acc_after) {
                (Some((a, t)), Some((b, u))) => Some(f64::from(b - a) / (u - t) as f64),
                _ => None,
            };
            Rate {
                work: p.work / p.window_s / blocks,
                pct: hbm.or(p.counter_pct).unwrap() / blocks,
                clock_mhz: p.clock_mhz.unwrap(),
                counts: p
                    .count_rates
                    .keys()
                    .map(|k| (k.clone(), counted(k).unwrap() / blocks))
                    .collect(),
            }
        })
        .collect()
}

impl Sim {
    fn new() -> Sim {
        Sim {
            fake: Fake::new(),
            rates: recorded_rates(),
            line: RefCell::default(),
            epoch: now_ns(),
            reap_delay: Duration::ZERO,
        }
    }

    fn reaped_late(self, reap_delay: Duration) -> Sim {
        Sim { reap_delay, ..self }
    }

    /// The host time of the accumulator's tick `ticks`, a millisecond each.
    fn tick_ns(&self, ticks: u64) -> u64 {
        self.epoch + ticks * 1_000_000
    }

    fn launches(&self, unit: usize, blocks: u32) -> usize {
        let line = self.line.borrow();
        line.launched
            .iter()
            .filter(|l| **l == (unit, blocks))
            .count()
    }
}

impl HipRuntime for Sim {
    fn device(&self) -> i32 {
        self.fake.device()
    }

    fn select(&self) -> Result<()> {
        self.fake.select()
    }

    fn compute_units(&self) -> Result<u32> {
        self.fake.compute_units()
    }

    fn alloc(&self, bytes: usize) -> Result<u64> {
        self.fake.alloc(bytes)
    }

    fn free(&self, ptr: u64) -> Result<()> {
        self.fake.free(ptr)
    }

    fn zero(&self, ptr: u64, bytes: usize) -> Result<()> {
        self.fake.zero(ptr, bytes)
    }

    fn read(&self, ptr: u64, out: &mut [u64]) -> Result<()> {
        self.fake.read(ptr, out)
    }

    fn sync(&self) -> Result<()> {
        self.fake.sync()
    }

    fn load(&self) -> Result<u64> {
        self.fake.load()
    }

    fn unload(&self, module: u64) -> Result<()> {
        self.fake.unload(module)
    }

    fn function(&self, module: u64, name: &str) -> Result<u64> {
        let f = self.fake.function(module, name)?;
        let unit = AMD_WORKLOADS.iter().position(|w| w.entry == name).unwrap();
        self.line.borrow_mut().funcs.insert(f, unit);
        Ok(f)
    }

    fn launch(&self, func: u64, shape: Shape, args: &Args) -> Result<()> {
        let mut line = self.line.borrow_mut();
        let unit = line.funcs[&func];
        let work =
            AMD_WORKLOADS[unit].work(shape.blocks, u64::from(args.vecs), args.iters as u64)?;
        let rate = self.rates[unit].work * f64::from(shape.blocks);
        let (from, ns) = (line.end.max(now_ns()), (work / rate * 1e9) as u64);
        let to = from + ns.max(1);
        line.end = to;
        let mut mem = self.fake.mem.borrow_mut();
        let settling = mem.keys().min() == Some(&args.stamps);
        let since = match line.steady {
            Some((u, b, at)) if (u, b) == (unit, shape.blocks) => at,
            _ if settling => from,
            _ => from,
        };
        if !settling {
            line.steady = Some((unit, shape.blocks, since));
        }
        let hbm = judge::amd::JUDGES[unit].unit == hbm::UNIT;
        let late = hbm && !settling && from >= since + LATE_AFTER_NS;
        line.busy.push(Busy {
            from,
            to,
            unit,
            blocks: shape.blocks,
            scale: if settling {
                0.5
            } else if late {
                LATE
            } else {
                1.0
            },
        });
        line.last_hbm = hbm && !settling && ns >= BATCH_FLOOR_NS;
        line.launched.push((unit, shape.blocks));
        let buf = mem.get_mut(&args.stamps).unwrap();
        for b in 0..shape.blocks as usize {
            let at = b * STAMP_WORDS * 8;
            let mut words = [0u64; STAMP_WORDS];
            for (i, w) in words.iter_mut().enumerate() {
                let bytes = buf[at + i * 8..at + i * 8 + 8].try_into().unwrap();
                *w = u64::from_le_bytes(bytes);
            }
            let ticks = |t: u64| t / 10;
            words[0] += (ns as f64 * self.rates[unit].clock_mhz / 1e3) as u64;
            words[1] += ticks(ns);
            words[2] = b as u64;
            let first = (words[3] != 0).then(|| !words[3]);
            words[3] = !first.map_or(ticks(from), |f| f.min(ticks(from)));
            words[4] = words[4].max(ticks(to));
            for (i, w) in words.iter().enumerate() {
                buf[at + i * 8..at + i * 8 + 8].copy_from_slice(&w.to_le_bytes());
            }
        }
        Ok(())
    }

    fn event(&self) -> Result<u64> {
        self.fake.event()
    }

    fn record(&self, event: u64) -> Result<()> {
        let mut line = self.line.borrow_mut();
        let at = line.end.max(now_ns());
        line.events.insert(event, at);
        if line.last_hbm {
            line.delayed.push(event);
        }
        Ok(())
    }

    fn finished(&self, event: u64) -> Result<bool> {
        Ok(self.line.borrow().events[&event] <= now_ns())
    }

    fn wait(&self, event: u64) -> Result<()> {
        let line = self.line.borrow();
        let late = line.delayed.contains(&event);
        let at = line.events[&event]
            + if late {
                self.reap_delay.as_nanos() as u64
            } else {
                0
            };
        drop(line);
        std::thread::sleep(Duration::from_nanos(at.saturating_sub(now_ns())));
        Ok(())
    }

    fn elapsed_ms(&self, from: u64, to: u64) -> Result<f32> {
        let line = self.line.borrow();
        Ok((line.events[&to] - line.events[&from]) as f32 / 1e6)
    }

    fn drop_event(&self, event: u64) -> Result<()> {
        self.fake.drop_event(event)
    }
}

/// A counter source that reads the simulated GPU: a sample for each stretch it was busy
/// with one launch, and one of zeros for each gap, between the last read and now.
struct SimChip<'s> {
    sim: &'s Sim,
    layout: &'s Layout,
    on_since: Option<u64>,
}

impl SimChip<'_> {
    fn values(&self, busy: Option<&Busy>, from: u64, to: u64) -> Vec<f64> {
        let l = self.layout;
        let mut v = vec![0.0; l.len() - l.engines.len()];
        let Some(b) = busy else { return v };
        let rate = &self.sim.rates[b.unit];
        let secs = (to - from) as f64 / 1e9;
        let name = judge::amd::JUDGES[b.unit].unit;
        let slot = l.chip_units.iter().position(|u| *u == name).unwrap();
        v[slot] = rate.pct * f64::from(b.blocks) * b.scale;
        for (k, c) in l.counts.iter().enumerate() {
            let crate::collect::Recipe::Count { metric, .. } = c.recipe else {
                continue;
            };
            let per = rate.counts.iter().find(|(m, _)| m == metric);
            let per = per.map_or(2.1e9, |(_, r)| *r);
            v[l.diagnostic_range().end + k] = per * f64::from(b.blocks) * secs;
        }
        v
    }

    fn flush(&mut self, out: &mut Vec<Sample>) {
        let (Some(since), now) = (self.on_since, now_ns()) else {
            return;
        };
        let line = self.sim.line.borrow();
        let mut at = since;
        let mut push = |this: &Self, busy: Option<&Busy>, from: u64, to: u64| {
            out.push(Sample {
                start_ns: from,
                end_ns: to,
                values: this.values(busy, from, to),
            });
        };
        for b in line.busy.iter().filter(|b| b.to > since && b.from < now) {
            let (from, to) = (b.from.max(at), b.to.min(now));
            if from > at {
                push(self, None, at, from);
            }
            if to > from {
                push(self, Some(b), from, to);
            }
            at = at.max(to);
        }
        if now > at {
            push(self, None, at, now);
        }
        drop(line);
        self.on_since = Some(now);
    }
}

impl ChipSource for SimChip<'_> {
    fn label(&self) -> &'static str {
        "simulated"
    }

    fn chip(&self) -> &str {
        "MI300X"
    }

    fn set(&mut self, on: bool, _: bool, out: &mut Vec<Sample>) -> Result<()> {
        if on {
            self.on_since = Some(now_ns());
        } else {
            self.flush(out);
            self.on_since = None;
        }
        Ok(())
    }

    fn drain(&mut self, out: &mut Vec<Sample>) -> Result<()> {
        self.flush(out);
        Ok(())
    }
}

/// The accumulator of the simulated GPU: its ticks are the milliseconds since the
/// simulation began, busy or idle, and it adds the HBM percent each busy millisecond
/// brings. A read is as of the next whole tick, so it never counts time before the read.
struct SimAcc<'s>(&'s Sim, Option<&'static str>);

impl Accumulator for SimAcc<'_> {
    fn endpoints(&self) -> Result<(u32, u64), String> {
        if let Some(why) = self.1 {
            return Err(why.to_string());
        }
        let sim = self.0;
        let ticks = (now_ns() - sim.epoch).div_ceil(1_000_000);
        let at = sim.tick_ns(ticks);
        let line = sim.line.borrow();
        let mut acc = 0.0;
        for b in line.busy.iter().filter(|b| b.from < at) {
            if judge::amd::JUDGES[b.unit].unit == hbm::UNIT {
                let ms = (b.to.min(at) - b.from) as f64 / 1e6;
                acc += ms * sim.rates[b.unit].pct * f64::from(b.blocks) * b.scale;
            }
        }
        Ok((acc as u32, ticks))
    }
}

struct Cool;

impl Thermal for Cool {
    fn temperature(&self) -> Option<u32> {
        Some(60)
    }

    fn memory_clock(&self) -> Option<u32> {
        None
    }

    fn stop_reason(&self) -> Option<String> {
        None
    }

    fn wait_cool(&self) -> Result<Option<String>> {
        Ok(None)
    }
}

const FAST: Steps = Steps {
    sample_ms: 5,
    drain_ms: 10,
    full_s: 0.12,
    point_s: 0.25,
    settle_s: 0.03,
};

fn replay(sim: &Sim, acc: &SimAcc<'_>) -> Live {
    let layout = crate::collect::amd::rocprof::calibrate_layout(Some("gfx942"), "MI300X");
    let mut chip = SimChip {
        sim,
        layout: &layout,
        on_since: None,
    };
    calibrate(Sources {
        hip: sim,
        heat: &Cool,
        acc,
        chip: &mut chip,
        layout: &layout,
        table: "gfx942",
        steps: FAST,
        hbm_vecs: 100,
    })
    .unwrap()
}

#[test]
#[cfg_attr(
    not(target_os = "linux"),
    ignore = "real-time simulation needs Linux sleep precision"
)]
fn a_simulated_mi300x_replays_all_five_workloads_at_the_recorded_rates() {
    let sim = Sim::new();
    let live = replay(&sim, &SimAcc(&sim, None));
    assert_eq!(live.geometry.sms, 304);
    let units: Vec<&str> = live.runs.iter().map(|r| r.unit).collect();
    assert_eq!(units, ["Matrix", "Vector (FP32, int)", "L2", "LDS", "HBM"]);
    let recorded = [
        Verdict::Pass,
        Verdict::Pass,
        Verdict::Fail,
        Verdict::Pass,
        Verdict::Pass,
    ];
    for (unit, run) in live.runs.iter().enumerate() {
        for blocks in [304, 152, 76, 1] {
            assert!(sim.launches(unit, blocks) > 1, "{} on {blocks}", run.unit);
        }
        let blocks: Vec<u32> = run.points.iter().map(|p| p.blocks).collect();
        assert_eq!(blocks, [304, 152, 76, 1], "{}", run.unit);
        assert_eq!(
            run.judged.verdict, recorded[unit],
            "{}: {:?}",
            run.unit, run.judged.reasons
        );
    }
    for p in &live.runs[4].points {
        let timing = p.timing.as_ref().unwrap();
        let (from, to) = timing.counter_window_ns().unwrap();
        let (host_from, _) = timing.host_window_ns().unwrap();
        let tick = |e: Option<(u32, u64)>| e.unwrap().1;
        let (before, after) = (tick(p.mem_acc_before), tick(p.mem_acc_after));
        let ms = 1_000_000;
        let (b_ns, a_ns) = (sim.tick_ns(before), sim.tick_ns(after));
        assert!(
            b_ns + ms > from && b_ns <= host_from + 2 * ms,
            "{} CUs: before {} ns from the window start, {} ns from the host's reap",
            p.blocks,
            b_ns as i64 - from as i64,
            b_ns as i64 - host_from as i64
        );
        let batch = 20 * ms;
        assert!(
            a_ns + 2 * ms + batch >= to && a_ns <= to + ms,
            "{} CUs: after {} ns from the window end",
            p.blocks,
            a_ns as i64 - to as i64
        );
        let (b, a) = (p.mem_acc_before.unwrap(), p.mem_acc_after.unwrap());
        let read = f64::from(a.0 - b.0) / (a.1 - b.1) as f64;
        let mean = p.counter_pct.unwrap();
        assert!(
            (read - mean).abs() < 0.05,
            "{} CUs: reads {read}, the window's mean {mean}",
            p.blocks
        );
    }
    let hbm = &live.runs[4].points[0];
    let reading = hbm.mem_acc_after.unwrap().0 - hbm.mem_acc_before.unwrap().0;
    assert!(reading > 0);
    let layout = crate::collect::amd::rocprof::calibrate_layout(Some("gfx942"), "MI300X");
    let record = crate::calibrate::record::build(
        crate::calibrate::record::Input {
            gpu: crate::calibrate::record::GpuInfo {
                name: "AMD Instinct MI300X".into(),
                driver: None,
                chip: live.chip.clone(),
                unit_table: "gfx942".into(),
            },
            layout: &layout,
            quick: false,
            steps: FAST,
            geometry: live.geometry,
            runs: live.runs,
            heat_limit: None,
        },
        0,
    );
    assert!(!record.passed());
    let json = serde_json::to_value(&record).unwrap();
    assert_eq!(json["gpu"]["unit_table"], "gfx942");
    assert_eq!(json["sms"], 304);
}

fn hbm_after(delay_ms: u64) -> (Live, Sim) {
    let sim = Sim::new().reaped_late(Duration::from_millis(delay_ms));
    let live = replay(&sim, &SimAcc(&sim, None));
    (live, sim)
}

#[test]
#[cfg_attr(
    not(target_os = "linux"),
    ignore = "real-time simulation needs Linux sleep precision"
)]
fn a_host_10_ms_late_to_reap_a_batch_still_reads_the_windows_mean() {
    let (live, _) = hbm_after(10);
    let hbm = &live.runs[4];
    assert_eq!(
        hbm.judged.verdict,
        Verdict::Pass,
        "{:?}",
        hbm.judged.reasons
    );
    for p in &hbm.points {
        let (b, a) = (p.mem_acc_before.unwrap(), p.mem_acc_after.unwrap());
        let read = f64::from(a.0 - b.0) / (a.1 - b.1) as f64;
        let mean = p.counter_pct.unwrap();
        assert!(
            (read - mean).abs() < 0.05,
            "{} CUs: {read} vs {mean}",
            p.blocks
        );
    }
}

#[test]
fn a_host_30_ms_late_to_reap_leaves_hbm_inconclusive_naming_the_excess() {
    let (live, _) = hbm_after(30);
    let hbm = &live.runs[4];
    assert_eq!(hbm.judged.verdict, Verdict::Inconclusive);
    assert!(hbm
        .judged
        .reasons
        .iter()
        .any(|r| r.contains("ms over): the final read came after the load")));
}

#[test]
#[cfg_attr(
    not(target_os = "linux"),
    ignore = "real-time simulation needs Linux sleep precision"
)]
fn an_accumulator_that_cannot_be_read_leaves_hbm_inconclusive_with_its_text() {
    let sim = Sim::new();
    let live = replay(&sim, &SimAcc(&sim, Some("amd-smi: injected")));
    let hbm = &live.runs[4];
    assert_eq!(hbm.judged.verdict, Verdict::Inconclusive);
    for p in &hbm.points {
        assert!(p
            .notes
            .iter()
            .any(|n| n == "HBM accumulator: amd-smi: injected"));
    }
    assert_eq!(live.runs[0].judged.verdict, Verdict::Pass);
}

#[test]
fn the_recorded_work_stays_in_flops_and_bytes_while_the_judge_counts_events() {
    let sim = Sim::new();
    let live = replay(&sim, &SimAcc(&sim, None));
    let factors = [1.0, 128.0, 128.0, 1.0, 1.0];
    for ((run, j), factor) in live.runs.iter().zip(&judge::amd::JUDGES).zip(factors) {
        let p = &run.points[0];
        assert_eq!(j.counted(p).work * factor, p.work, "{}", run.unit);
    }
}

#[test]
fn a_runtime_that_cannot_give_its_cu_count_stops_before_any_allocation() {
    let sim = Sim::new();
    let sim = Sim {
        fake: Fake::failing("hipGetDeviceProperties", 1),
        ..sim
    };
    let layout = crate::collect::amd::rocprof::calibrate_layout(Some("gfx942"), "MI300X");
    let mut chip = SimChip {
        sim: &sim,
        layout: &layout,
        on_since: None,
    };
    let why = calibrate(Sources {
        hip: &sim,
        heat: &Cool,
        acc: &SimAcc(&sim, None),
        chip: &mut chip,
        layout: &layout,
        table: "gfx942",
        steps: FAST,
        hbm_vecs: 100,
    })
    .err()
    .unwrap();
    assert_eq!(
        why.to_string(),
        "hipGetDeviceProperties: injected (HIP error 2)"
    );
    assert!(sim.fake.mem.borrow().is_empty());
}
