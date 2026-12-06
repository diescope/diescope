use super::*;
use crate::calibrate::rig::finish::StampClock;

pub(super) fn blocks_span(smid: u64, from: u64, to: u64, ns: u64) -> Stamp {
    Stamp {
        cycles: ns,
        ns,
        smid,
        first_start_ns: Some(from),
        last_end_ns: Some(to),
    }
}

pub(super) fn recorded(json: &str) -> Timing {
    serde_json::from_str(json).unwrap()
}

pub(super) fn recorded_a100_load() -> Timing {
    recorded(include_str!("../testdata/a100_tensor_load0_timing.json"))
}

#[test]
fn loads_are_all_sms_then_half_a_quarter_and_one() {
    assert_eq!(block_counts(72), [72, 36, 18, 1]);
    assert_eq!(block_counts(4), [4, 2, 1]);
    assert_eq!(block_counts(1), [1]);
}

/// A backend that launches nothing and times every launch at `ms`.
struct Fake {
    ms: f32,
}

struct FakeBuffer;
struct FakeTimer(f32);

impl DeviceBuffer for FakeBuffer {
    fn zero(&self) -> Result<()> {
        Ok(())
    }
    fn read_u64s(&self, out: &mut [u64]) -> Result<()> {
        out.fill(7);
        Ok(())
    }
}

impl DeviceTimer for FakeTimer {
    fn start(&self) -> Result<()> {
        Ok(())
    }
    fn end(&self) -> Result<()> {
        Ok(())
    }
    fn done(&self) -> Result<bool> {
        Ok(true)
    }
    fn stop(&self) -> Result<f32> {
        Ok(self.0)
    }
    fn wait(&self) -> Result<f32> {
        Ok(self.0)
    }
}

impl Backend for Fake {
    type Buffer<'b> = FakeBuffer;
    type Timer<'b> = FakeTimer;
    type Function<'f> = ();
    const STAMPS: StampClock = StampClock::GlobalTimer;

    fn alloc(&self, _: usize) -> Result<FakeBuffer> {
        Ok(FakeBuffer)
    }
    fn timer(&self) -> Result<FakeTimer> {
        Ok(FakeTimer(self.ms))
    }
}

struct Count;

impl Pass<Fake> for Count {
    fn queue(&self, _: &(), blocks: u32, _: u32, passes: u32, _: &FakeBuffer) -> Result<()> {
        FAKE_LAUNCHES.with(|l| l.borrow_mut().push((blocks, passes)));
        Ok(())
    }
    fn work_per_pass(&self, blocks: u32) -> f64 {
        f64::from(blocks) * 10.0
    }
    fn probe_passes(&self) -> u32 {
        100
    }
    fn max_passes(&self) -> u32 {
        1_000_000
    }
}

thread_local! {
    static FAKE_LAUNCHES: std::cell::RefCell<Vec<(u32, u32)>> = const { std::cell::RefCell::new(Vec::new()) };
}

#[test]
fn a_batch_is_sized_through_any_backend_to_20_ms() {
    let gpu = Fake { ms: 4.0 };
    let mut work = Loop {
        f: &(),
        pass: &Count,
        passes: 1,
    };
    work.size(&gpu, 8, 0, &FakeBuffer).unwrap();
    assert_eq!(FAKE_LAUNCHES.with(|l| l.borrow().clone()), [(8, 100)]);
    assert_eq!(work.passes, 500);
    assert_eq!(work.queue(8, 0, &FakeBuffer).unwrap(), 8.0 * 10.0 * 500.0);
}

/// A counter source that is never asked for anything.
struct NoChip;

impl ChipSource for NoChip {
    fn label(&self) -> &'static str {
        "none"
    }
    fn chip(&self) -> &str {
        "none"
    }
    fn set(&mut self, _: bool, _: bool, _: &mut Vec<Sample>) -> Result<()> {
        unreachable!("no load starts")
    }
    fn drain(&mut self, _: &mut Vec<Sample>) -> Result<()> {
        unreachable!("no load starts")
    }
}

/// A heat source whose cool-down wait fails.
struct Unreadable;

impl Thermal for Unreadable {
    fn temperature(&self) -> Option<u32> {
        None
    }
    fn memory_clock(&self) -> Option<u32> {
        None
    }
    fn stop_reason(&self) -> Option<String> {
        None
    }
    fn wait_cool(&self) -> Result<Option<String>> {
        anyhow::bail!("amd-smi: injected")
    }
}

#[test]
fn a_heat_reading_that_fails_before_a_load_stops_the_measurement_with_its_text() {
    let layout = Layout::empty();
    let mut chip = NoChip;
    let (backend, buffer) = (Fake { ms: 4.0 }, FakeBuffer);
    let mut rig = Rig {
        ctx: &backend,
        heat: &Unreadable,
        chip: &mut chip,
        layout: &layout,
        unit: "FP32",
        unit_index: 0,
        sms: 8,
        shared: 0,
        steps: QUICK,
        settle_stamps: &buffer,
        steady_stamps: &buffer,
        on_reap: None,
    };
    let measured = rig.measure(&(), &Count);
    assert!(measured.points.is_empty());
    assert_eq!(measured.error.as_deref(), Some("amd-smi: injected"));
}

/// A heat source that stops the first load at once and has notes for it.
struct Noted;

impl Thermal for Noted {
    fn temperature(&self) -> Option<u32> {
        None
    }
    fn memory_clock(&self) -> Option<u32> {
        None
    }
    fn stop_reason(&self) -> Option<String> {
        Some("hot".into())
    }
    fn wait_cool(&self) -> Result<Option<String>> {
        Ok(None)
    }
    fn take_notes(&self) -> Vec<String> {
        vec!["heat note".into()]
    }
}

/// A counter source that takes any load and reads nothing.
struct QuietChip;

impl ChipSource for QuietChip {
    fn label(&self) -> &'static str {
        "none"
    }
    fn chip(&self) -> &str {
        "none"
    }
    fn set(&mut self, _: bool, _: bool, _: &mut Vec<Sample>) -> Result<()> {
        Ok(())
    }
    fn drain(&mut self, _: &mut Vec<Sample>) -> Result<()> {
        Ok(())
    }
}

#[test]
fn a_stopped_loads_point_carries_the_heat_sources_notes() {
    let layout = Layout::empty();
    let mut chip = QuietChip;
    let (backend, buffer) = (Fake { ms: 4.0 }, FakeBuffer);
    let mut rig = Rig {
        ctx: &backend,
        heat: &Noted,
        chip: &mut chip,
        layout: &layout,
        unit: "FP32",
        unit_index: 0,
        sms: 8,
        shared: 0,
        steps: QUICK,
        settle_stamps: &buffer,
        steady_stamps: &buffer,
        on_reap: None,
    };
    let measured = rig.measure(&(), &Count);
    assert_eq!(measured.error, None);
    assert_eq!(measured.points.len(), 1);
    assert_eq!(measured.points[0].stopped.as_deref(), Some("hot"));
    assert!(measured.points[0].notes.contains(&"heat note".to_string()));
}
