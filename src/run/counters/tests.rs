use super::*;
use crate::collect::nvidia::units;
use crate::run::POLL_MS;
use anyhow::Result;

/// A drained sample: chip units and diagnostics, no engines yet.
fn sample(start: u64, end: u64) -> Sample {
    let layout = units::layout();
    Sample {
        start_ns: start,
        end_ns: end,
        values: vec![1.0; layout.chip_units.len() + layout.diagnostics.len()],
    }
}

/// The loop runs every `POLL_MS`, and the counters drain once a second within it. A
/// counting chip over 2.5 s of passes sees two drains, then the final one.
#[test]
fn the_counters_drain_once_a_second() {
    struct Counting {
        drains: u32,
    }
    impl collect::ChipSource for Counting {
        fn label(&self) -> &'static str {
            "test"
        }
        fn chip(&self) -> &str {
            "test"
        }
        fn set(&mut self, on: bool, _disable: bool, out: &mut Vec<Sample>) -> Result<()> {
            if !on {
                self.drain(out)?;
            }
            Ok(())
        }
        fn drain(&mut self, _out: &mut Vec<Sample>) -> Result<()> {
            self.drains += 1;
            Ok(())
        }
    }
    let start = Instant::now();
    let mut gate = DrainGate::new(start);
    let mut counters = Counters::new(Box::new(Counting { drains: 0 }), units::layout());
    let mut samples = Vec::new();
    for pass in 1..=25u64 {
        let now = start + Duration::from_millis(pass * POLL_MS);
        if gate.due(now) {
            counters.drain(&mut samples).unwrap();
        }
    }
    // The final switch-off drains what's left.
    counters.set(false, &mut samples).unwrap();
    assert_eq!(DRAIN_MS, 1000);
    assert_eq!(POLL_MS, 100);
    let mut gate = DrainGate::new(start);
    let due: Vec<u64> = (1..=25u64)
        .filter(|pass| gate.due(start + Duration::from_millis(pass * POLL_MS)))
        .map(|pass| pass * POLL_MS)
        .collect();
    assert_eq!(due, [1000, 2000], "at 1.0 s and 2.0 s");
}

/// Samples drained a second at a time each take the engine reading from just after them,
/// and old readings go.
#[test]
fn engine_readings_follow_each_sample() {
    let layout = units::layout();
    let chip_only = sample;
    let mut reads = EngineReads::default();
    for (t, encode) in [(100, 10.0), (200, 20.0), (300, 30.0)] {
        reads.push(t, vec![Some(encode), None]);
    }
    let mut samples = vec![chip_only(0, 90), chip_only(90, 150), chip_only(150, 250)];
    reads.fill(&layout, &mut samples);
    let encode = layout.chip_units.len();
    let got: Vec<f64> = samples.iter().map(|s| s.values[encode]).collect();
    assert_eq!(got, [10.0, 20.0, 30.0]);
    assert!(samples.iter().all(|s| s.values.len() == layout.len()));
    assert!(
        samples[0].values[encode + 1].is_nan(),
        "an unread engine is NaN"
    );
    // Only the reading the next samples may need is kept.
    assert_eq!(reads.reads.len(), 1);
    // A sample past every reading takes the latest.
    let mut late = vec![chip_only(250, 400)];
    reads.fill(&layout, &mut late);
    assert_eq!(late[0].values[encode], 30.0);
}

/// Every call that can hand back samples gives them their engine values.
#[test]
fn samples_from_every_counter_call_get_engines() {
    struct Chip;
    impl collect::ChipSource for Chip {
        fn label(&self) -> &'static str {
            "test"
        }
        fn chip(&self) -> &str {
            "test"
        }
        fn set(&mut self, _on: bool, _disable: bool, out: &mut Vec<Sample>) -> Result<()> {
            out.push(sample(0, 10));
            Ok(())
        }
        fn drain(&mut self, out: &mut Vec<Sample>) -> Result<()> {
            out.push(sample(10, 20));
            Ok(())
        }
    }
    let layout = units::layout();
    let mut c = Counters::new(Box::new(Chip), layout.clone());
    c.read_engines(100, vec![Some(40.0), Some(50.0)]);
    let mut samples = Vec::new();
    c.set(true, &mut samples).unwrap();
    c.drain(&mut samples).unwrap();
    let at = layout.chip_units.len();
    assert!(samples.iter().all(|s| s.values.len() == layout.len()));
    assert!(samples.iter().all(|s| s.values[at..at + 2] == [40.0, 50.0]));
}

/// A failed call still hands back the samples it took.
#[test]
fn a_failed_call_keeps_its_samples() {
    struct Failing;
    impl collect::ChipSource for Failing {
        fn label(&self) -> &'static str {
            "test"
        }
        fn chip(&self) -> &str {
            "test"
        }
        fn set(&mut self, _on: bool, _disable: bool, _out: &mut Vec<Sample>) -> Result<()> {
            Ok(())
        }
        fn drain(&mut self, out: &mut Vec<Sample>) -> Result<()> {
            out.push(sample(0, 10));
            anyhow::bail!("the counters stopped")
        }
    }
    let mut c = Counters::new(Box::new(Failing), units::layout());
    c.read_engines(100, vec![None, None]);
    let mut samples = Vec::new();
    let e = c.drain(&mut samples).unwrap_err();
    assert_eq!(e.to_string(), "the counters stopped");
    assert_eq!(samples.len(), 1);
    assert_eq!(samples[0].values.len(), units::layout().len());
}

/// A source with no counters yields no samples to fill, so the engine readings polled
/// through a long run are not kept.
#[test]
fn a_counterless_source_keeps_no_engine_readings() {
    struct Off;
    impl collect::ChipSource for Off {
        fn label(&self) -> &'static str {
            "off"
        }
        fn chip(&self) -> &str {
            "off"
        }
        fn set(&mut self, _on: bool, _disable: bool, _out: &mut Vec<Sample>) -> Result<()> {
            Ok(())
        }
        fn drain(&mut self, _out: &mut Vec<Sample>) -> Result<()> {
            Ok(())
        }
        fn reads_counters(&self) -> bool {
            false
        }
    }
    let mut counters = Counters::new(Box::new(Off), units::layout());
    let mut samples = Vec::new();
    for pass in 0..1000u64 {
        counters.read_engines(pass, vec![Some(1.0)]);
        if pass % 100 == 0 {
            counters.drain(&mut samples).unwrap();
        }
    }
    assert!(counters.engine_reads.reads.is_empty());
    assert!(samples.is_empty());
}
