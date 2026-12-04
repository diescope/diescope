//! Tests of the batch loop against a simulated GPU and recorded loads.

use super::*;
use crate::calibrate::rig::tests::recorded;

/// A simulated GPU and counter source for the batch loop: batches run back to back, the
/// `n`th queued taking `lengths_ms[n]` (the last repeats); a wait advances the clock to
/// the batch's end, `finished` is whether that end has passed, and each drain takes the
/// next of `drains` (the last repeats), noting the work the GPU still had queued.
struct Sim {
    now: u64,
    gpu_free: u64,
    queued: usize,
    lengths_ms: Vec<f64>,
    fifo: VecDeque<(u64, f64)>,
    drains: Vec<u64>,
    taken: usize,
    unfinished_ns: Vec<u64>,
    longest_before_ns: Vec<u64>,
}

impl Sim {
    fn new(lengths_ms: Vec<f64>, drains_ms: &[f64]) -> Sim {
        Sim {
            now: 1_000_000_000_000,
            gpu_free: 0,
            queued: 0,
            lengths_ms,
            fifo: VecDeque::new(),
            drains: drains_ms.iter().map(|d| (d * 1e6) as u64).collect(),
            taken: 0,
            unfinished_ns: Vec::new(),
            longest_before_ns: Vec::new(),
        }
    }
}

impl Stage for Sim {
    fn now_ns(&self) -> u64 {
        self.now
    }

    fn queue(&mut self, _: bool, _: usize) -> Result<f64> {
        let ms = self.lengths_ms[self.queued.min(self.lengths_ms.len() - 1)];
        self.queued += 1;
        let end = self.gpu_free.max(self.now) + (ms * 1e6) as u64;
        self.gpu_free = end;
        self.fifo.push_back((end, ms));
        Ok(1.0)
    }

    fn wait_oldest(&mut self) -> Result<f64> {
        let (end, ms) = self.fifo.pop_front().unwrap();
        self.now = self.now.max(end);
        Ok(ms)
    }

    fn finished(&mut self, n: usize) -> Result<bool> {
        Ok(self.fifo[n].0 <= self.now)
    }

    fn drain(&mut self) -> Result<()> {
        self.unfinished_ns
            .push(self.gpu_free.saturating_sub(self.now));
        let seen = &self.drains[..self.taken.min(self.drains.len())];
        self.longest_before_ns
            .push(seen.iter().copied().max().unwrap_or(0));
        self.now += self.drains[self.taken.min(self.drains.len() - 1)];
        self.taken += 1;
        Ok(())
    }

    fn resize(&mut self, _: f64) {}

    fn watch(&mut self, _: &mut Point) {}

    fn stop_reason(&self) -> Option<String> {
        None
    }
}

fn replay(lengths_ms: Vec<f64>, drains_ms: &[f64], pool: usize) -> (Sim, Batches) {
    let mut sim = Sim::new(lengths_ms, drains_ms);
    let pace = Pace {
        seconds: 3.0,
        settle_s: 0.5,
        drain_ms: 100,
        pool,
    };
    let out = run_batches(&mut sim, pace, &mut Point::default()).unwrap();
    (sim, out)
}

fn recorded_drains_ms(json: &str) -> Vec<f64> {
    let t = recorded(json);
    let n = t.drains.len() - 1;
    (t.drains[..n].iter())
        .map(|d| d.duration_us as f64 / 1e3)
        .collect()
}

/// The recorded load's measured batches' GPU times in ms, in order.
fn recorded_lengths_ms(json: &str) -> Vec<f64> {
    let t = recorded(json);
    let steady = t.batches.iter().filter(|b| b.steady);
    let spans: Vec<f64> = steady
        .filter_map(|b| Some((b.gpu_end_us? - b.gpu_start_us?) as f64 / 1e3))
        .collect();
    let settling = t.batches.iter().filter(|b| !b.steady).count();
    std::iter::repeat_n(spans[0], settling)
        .chain(spans)
        .collect()
}

fn replay_recorded(json: &str) -> (Sim, Batches) {
    replay(recorded_lengths_ms(json), &recorded_drains_ms(json), 258)
}

/// Each drain after the first found at least twice the longest drain before it of work
/// the GPU had not finished.
fn assert_covered(sim: &Sim) {
    assert_covered_by(sim, 2);
}

/// As `assert_covered`, with `times` the longest drain before.
fn assert_covered_by(sim: &Sim, times: u64) {
    let seen = sim.unfinished_ns.iter().zip(&sim.longest_before_ns);
    assert!(sim.unfinished_ns.len() > 5, "{:?}", sim.unfinished_ns);
    for (i, (unfinished, longest)) in seen.enumerate().skip(1) {
        let need = times * longest;
        assert!(
            *unfinished >= need,
            "drain {i}: {unfinished} against {need}"
        );
    }
}

#[test]
fn drains_of_150_ms_find_300_ms_of_unfinished_work_queued_after_the_first() {
    let (sim, out) = replay(vec![20.0], &[150.0], 258);
    assert_covered(&sim);
    for ns in &sim.unfinished_ns[1..] {
        assert!(*ns >= 300_000_000, "{ns}");
    }
    assert!(!out.timing.queue_capped);
    assert!(out.timing.queue_depth >= 16, "{}", out.timing.queue_depth);
}

#[test]
fn batches_that_halve_at_once_still_leave_the_gpu_a_whole_drain_of_work() {
    let lengths = (0..400).map(|i| if i < 25 { 20.0 } else { 10.0 }).collect();
    let (sim, _) = replay(lengths, &[150.0], 258);
    assert_covered_by(&sim, 1);
}

#[test]
fn the_recorded_gb205_dram_batches_shortening_are_covered() {
    let dram = include_str!("../../testdata/gb205_dram_load0_timing.json");
    let (sim, out) = replay_recorded(dram);
    assert_covered(&sim);
    assert!(!out.timing.queue_capped);
}

#[test]
fn the_recorded_gb205_fp32_batches_lengthening_are_covered() {
    let fp32 = include_str!("../../testdata/gb205_fp32_load0_timing.json");
    let (sim, out) = replay_recorded(fp32);
    assert_covered(&sim);
    assert_eq!(out.timing.queue_depth, QUEUE_DEPTH);
}

#[test]
fn the_recorded_l40s_drains_are_covered() {
    let l40s = include_str!("../../testdata/l40s_tensor_load0_timing.json");
    let (sim, out) = replay_recorded(l40s);
    assert_covered(&sim);
    assert!(sim.longest_before_ns.iter().any(|l| *l > 40_000_000));
    assert!(!out.timing.queue_capped);
    assert!(out.timing.queue_depth > QUEUE_DEPTH);
}

#[test]
fn the_recorded_gb205_tensor_drains_keep_todays_depth() {
    let json = include_str!("../../testdata/gb205_tensor_load0_timing.json");
    let (_, out) = replay_recorded(json);
    assert_eq!(out.timing.queue_depth, QUEUE_DEPTH);
    assert!(!out.timing.queue_capped);
}

#[test]
fn a_pool_that_cannot_hold_the_queue_caps_it_and_says_so() {
    let (_, out) = replay(vec![20.0], &[150.0], 5);
    assert!(out.timing.queue_capped);
    assert!(out.timing.queue_depth <= 5, "{}", out.timing.queue_depth);
}
