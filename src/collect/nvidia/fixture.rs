//! CUPTI's configured sizes, and the format of the CUPTI calls recorded in
//! `testdata/cupti`, which tests replay through `PmSampler` to check real driver behavior
//! without a GPU. A replay feeds the recorded answers back through the decode handling
//! `Real` uses. CUPTI itself (libcupti and `libnvperf_host`) doesn't run in a replay, so a
//! replay can't check how CUPTI decodes the counter data image; it checks everything
//! Diescope does with CUPTI's answers.

use crate::env;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

/// `Entry::trigger` for the sys clock trigger. The time trigger isn't written, so a
/// recording without one reads as time.
#[cfg(test)]
pub(crate) const TRIGGER_SYSCLK: &str = "sysclk";

/// Sizes CUPTI is configured with.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Limits {
    /// Samples the counter data image holds. CUPTI takes it as a u32.
    pub(crate) max_samples: u32,
    pub(crate) hw_buffer_bytes: usize,
}

/// The hardware buffer the sampler uses, and the image's size before the sampler resizes it. The sampler
/// replaces `max_samples` with `cupti::image_samples`, and `DIESCOPE_CUPTI_HW_BUFFER_MB`
/// replaces the buffer size.
impl Default for Limits {
    fn default() -> Self {
        Limits {
            max_samples: 4096,
            hw_buffer_bytes: HW_BUFFER_MB << 20,
        }
    }
}

/// The PM sampling hardware buffer, in MB. 64 MB held a 1 s drain at 10 ms on GB205
/// and AD104, but overflowed under load on every counted run on AD102 (L40S) and GB202
/// (RTX PRO 6000). CUPTI doesn't say how large a raw sample record is, so
/// the size can't be worked out from the chip: 512 MB is 8 times the size that
/// overflowed, chosen, not measured. It is host memory the driver maps into the sampler
/// for the run's length, not GPU memory: on an RTX A5500 the sampler's resident size
/// follows the buffer's, and nvidia-smi shows no more GPU memory in use.
pub(crate) const HW_BUFFER_MB: usize = 512;

/// One line of a recording.
#[cfg(test)]
#[derive(Debug, Default, Serialize, Deserialize)]
pub(crate) struct Entry {
    /// The `Ops` method, or "header" for the first line.
    pub(crate) call: String,
    /// CUPTI's result code: 0 for success, -1 for a failure CUPTI didn't report (a null
    /// output, for example).
    #[serde(default)]
    pub(crate) rc: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) size: Option<usize>,
    /// Decode's raw outputs: the overflow flag and the stop reason code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) overflow: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) stop_reason: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) completed: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) index: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) start_ns: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) end_ns: Option<u64>,
    /// Non-finite values, which CUPTI can return (at process exit, for example), are
    /// written as "NaN", "inf", and "-inf"; plain JSON has no number for them.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "values_with_non_finite"
    )]
    pub(crate) values: Option<Vec<f64>>,
    /// Inputs that matter, as `Real` passed them: the sampling interval and hardware
    /// buffer size (`set_config`), and the image's capacity (`counter_data_size`).
    /// Recordings made before these were recorded lack them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) hw_buffer_bytes: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) max_samples: Option<u32>,
    /// Header only, except `interval_ns`, which `set_config` records too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) chip: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) metrics: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) interval_ns: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) limits: Option<Limits>,
    /// `set_config` on the sys clock trigger: `TRIGGER_SYSCLK`, and the interval passed
    /// to CUPTI in sys clocks, in place of `interval_ns`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) trigger: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) interval_clocks: Option<u64>,
}

/// Sample values with non-finite ones as strings, so a recording keeps them exactly.
#[cfg(test)]
mod values_with_non_finite {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    #[derive(Serialize, Deserialize)]
    #[serde(untagged)]
    enum Value {
        Number(f64),
        Text(String),
    }

    pub(crate) fn serialize<S: Serializer>(v: &Option<Vec<f64>>, s: S) -> Result<S::Ok, S::Error> {
        let encoded: Option<Vec<Value>> = v.as_ref().map(|vals| {
            vals.iter()
                .map(|&x| match x {
                    x if x.is_finite() => Value::Number(x),
                    x if x.is_nan() => Value::Text("NaN".into()),
                    x if x > 0.0 => Value::Text("inf".into()),
                    _ => Value::Text("-inf".into()),
                })
                .collect()
        });
        encoded.serialize(s)
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(
        d: D,
    ) -> Result<Option<Vec<f64>>, D::Error> {
        let encoded: Option<Vec<Value>> = Option::deserialize(d)?;
        encoded
            .map(|vals| {
                vals.into_iter()
                    .map(|v| match v {
                        Value::Number(x) => Ok(x),
                        Value::Text(t) => match t.as_str() {
                            "NaN" => Ok(f64::NAN),
                            "inf" => Ok(f64::INFINITY),
                            "-inf" => Ok(f64::NEG_INFINITY),
                            other => Err(serde::de::Error::custom(format!(
                                "not a sample value: {other:?}"
                            ))),
                        },
                    })
                    .collect()
            })
            .transpose()
    }
}

#[cfg(test)]
impl Entry {
    pub(crate) fn new(call: &str, rc: i64) -> Self {
        Entry {
            call: call.to_string(),
            rc,
            ..Default::default()
        }
    }
}

/// The limits to run with: `defaults`, with the hardware buffer from `env::CUPTI_HW_BUFFER_MB` if
/// `get` gives it. Unset or empty keeps the default. Zero, a non-number, and a size that
/// overflows are errors, so a typo can't silently run with the default.
pub(crate) fn run_limits(get: impl Fn(&str) -> Option<String>, defaults: Limits) -> Result<Limits> {
    let mut limits = defaults;
    if let Some(v) = get(env::CUPTI_HW_BUFFER_MB).filter(|v| !v.is_empty()) {
        let mb = v
            .trim()
            .parse::<usize>()
            .ok()
            .filter(|&mb| mb > 0)
            .with_context(|| {
                format!(
                    "{}={v}: expected a size in MB above 0",
                    env::CUPTI_HW_BUFFER_MB
                )
            })?;
        limits.hw_buffer_bytes = mb
            .checked_mul(1 << 20)
            .with_context(|| format!("{}={mb}: too large", env::CUPTI_HW_BUFFER_MB))?;
    }
    Ok(limits)
}

#[cfg(test)]
pub(crate) use replay::Replay;

#[cfg(test)]
mod replay {
    use super::{Entry, TRIGGER_SYSCLK};
    use crate::collect::nvidia::cupti::{
        decoded, CuptiError, Decoded, HostObject, Ops, SamplerObject, Trigger,
    };
    use crate::collect::nvidia::cupti_sys::{CUptiResult, CUpti_PmSampling_DecodeStopReason};
    use crate::collect::Sample;
    use anyhow::{bail, Result};
    use std::cell::RefCell;
    use std::collections::VecDeque;
    use std::ffi::{c_char, CStr};
    use std::ptr;

    /// Plays a recording back as `Ops`. Each call must be the next one recorded, so a
    /// change in what `PmSampler` calls, or in what order, fails the replay.
    pub(crate) struct Replay {
        entries: RefCell<VecDeque<Entry>>,
        /// From the header.
        pub(crate) header: Entry,
        /// Decodes served so far, and the completed counts served, in order.
        pub(crate) decodes: std::cell::Cell<usize>,
        pub(crate) completed: RefCell<Vec<usize>>,
    }

    impl Replay {
        pub(crate) fn new(recording: &str) -> Self {
            let mut entries: VecDeque<Entry> = recording
                .lines()
                .filter(|l| !l.trim().is_empty())
                .map(|l| serde_json::from_str(l).expect("a recording line"))
                .collect();
            let header = entries.pop_front().expect("a header line");
            assert_eq!(header.call, "header");
            Replay {
                entries: RefCell::new(entries),
                header,
                decodes: Default::default(),
                completed: Default::default(),
            }
        }

        /// The next recorded call, without taking it.
        pub(crate) fn peek(&self) -> Option<String> {
            self.entries.borrow().front().map(|e| e.call.clone())
        }

        pub(crate) fn remaining(&self) -> usize {
            self.entries.borrow().len()
        }

        /// Takes the next entry, which must be `call`, and turns a recorded failure into
        /// the error `Real` would return.
        fn next(&self, call: &str) -> Result<Entry> {
            let e = self
                .entries
                .borrow_mut()
                .pop_front()
                .unwrap_or_else(|| panic!("{call} called, but the recording has ended"));
            assert_eq!(e.call, call, "calls out of order");
            match e.rc {
                0 => Ok(e),
                -1 => bail!("{call}: recorded failure"),
                rc => {
                    let rc = CUptiResult(rc as u32);
                    let message = format!("{call}: recorded CUPTI error ({})", rc.0);
                    Err(CuptiError::new(rc, message).into())
                }
            }
        }
    }

    // Objects are opaque tokens, checked only for order. The one pointer read is the
    // metric names in `counter_data_size`.
    impl Ops for Replay {
        fn enable(&self, _device: usize) -> Result<SamplerObject> {
            self.next("enable")?;
            Ok(ptr::without_provenance_mut(0x100))
        }
        unsafe fn set_config(&self, _: SamplerObject, _: &[u8], trigger: Trigger) -> Result<()> {
            let e = self.next("set_config")?;
            match trigger {
                Trigger::Time { ns } => {
                    // The sampler passes the interval it was made with, which must be the
                    // one recorded.
                    assert_eq!(Some(ns), self.header.interval_ns, "interval");
                    assert_eq!(e.trigger, None, "trigger passed to CUPTI");
                    if let Some(recorded) = e.interval_ns {
                        assert_eq!(recorded, ns, "interval passed to CUPTI");
                    }
                }
                Trigger::SysClock { clocks } => {
                    assert_eq!(e.trigger.as_deref(), Some(TRIGGER_SYSCLK), "trigger");
                    assert_eq!(e.interval_clocks, Some(clocks), "clocks passed to CUPTI");
                }
            }
            if let (Some(passed), Some(limits)) = (e.hw_buffer_bytes, self.header.limits) {
                assert_eq!(
                    passed, limits.hw_buffer_bytes,
                    "hardware buffer passed to CUPTI"
                );
            }
            Ok(())
        }
        unsafe fn counter_data_size(
            &self,
            _: SamplerObject,
            metrics: &mut [*const c_char],
        ) -> Result<usize> {
            let names: Vec<String> = metrics
                .iter()
                .map(|&p| {
                    // SAFETY: the trait's contract: each pointer is to a NUL-terminated
                    // metric name that outlives the sampler.
                    unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
                })
                .collect();
            assert_eq!(Some(&names), self.header.metrics.as_ref(), "metric names");
            let e = self.next("counter_data_size")?;
            if let (Some(passed), Some(limits)) = (e.max_samples, self.header.limits) {
                assert_eq!(passed, limits.max_samples, "image capacity passed to CUPTI");
            }
            Ok(e.size.expect("recording lacks size"))
        }
        unsafe fn init_counter_data(&self, _: SamplerObject, _: &mut [u8]) -> Result<()> {
            self.next("init_counter_data").map(drop)
        }
        unsafe fn start(&self, _: SamplerObject) -> Result<()> {
            self.next("start").map(drop)
        }
        unsafe fn stop(&self, _: SamplerObject) -> Result<()> {
            self.next("stop").map(drop)
        }
        unsafe fn disable(&self, _: SamplerObject) -> Result<()> {
            self.next("disable").map(drop)
        }
        unsafe fn decode(&self, _: SamplerObject, _: &mut [u8]) -> Result<Decoded> {
            self.decodes.set(self.decodes.get() + 1);
            let e = self.next("decode")?;
            Ok(decoded(
                e.overflow.expect("recording lacks overflow"),
                CUpti_PmSampling_DecodeStopReason(
                    e.stop_reason.expect("recording lacks stop_reason"),
                ),
            ))
        }
        fn completed(&self, _: &[u8]) -> Result<usize> {
            let n = self
                .next("completed")?
                .completed
                .expect("recording lacks completed");
            self.completed.borrow_mut().push(n);
            Ok(n)
        }
        unsafe fn sample(
            &self,
            _: SamplerObject,
            _: HostObject,
            _: &[u8],
            index: usize,
            _: &[*const c_char],
        ) -> Result<Sample> {
            let e = self.next("sample")?;
            assert_eq!(e.index, Some(index), "sample index");
            Ok(Sample {
                start_ns: e.start_ns.expect("recording lacks start_ns"),
                end_ns: e.end_ns.expect("recording lacks end_ns"),
                values: e.values.expect("recording lacks values"),
            })
        }
        unsafe fn host_deinit(&self, _: HostObject) -> Result<()> {
            self.next("host_deinit").map(drop)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The hardware buffer is 512 MB unless `env::CUPTI_HW_BUFFER_MB` says otherwise, and a bad
    /// value is an error, not the default.
    #[test]
    fn the_run_buffer_setting_parses_and_checks() {
        let run = |v: Option<&str>| {
            run_limits(
                |k| {
                    (k == env::CUPTI_HW_BUFFER_MB)
                        .then(|| v.map(str::to_string))
                        .flatten()
                },
                Limits::default(),
            )
        };
        assert_eq!(Limits::default().hw_buffer_bytes, 512 << 20);
        assert_eq!(run(None).unwrap(), Limits::default());
        assert_eq!(run(Some("")).unwrap(), Limits::default());
        assert_eq!(run(Some("1024")).unwrap().hw_buffer_bytes, 1 << 30);
        assert_eq!(run(Some(" 64 ")).unwrap().hw_buffer_bytes, 64 << 20);
        for bad in ["0", "-1", "lots", "1.5"] {
            let e = format!("{:#}", run(Some(bad)).unwrap_err());
            assert!(
                e.contains(env::CUPTI_HW_BUFFER_MB) && e.contains(bad),
                "{e}"
            );
        }
        let huge = (usize::MAX / 2).to_string();
        assert!(format!("{:#}", run(Some(&huge)).unwrap_err()).contains("too large"));
    }

    #[test]
    fn non_finite_values_survive_a_recording() {
        let mut e = Entry::new("sample", 0);
        e.values = Some(vec![1.5, f64::NAN, f64::INFINITY, f64::NEG_INFINITY]);
        let line = serde_json::to_string(&e).unwrap();
        assert!(
            line.contains(r#""values":[1.5,"NaN","inf","-inf"]"#),
            "{line}"
        );
        let back: Entry = serde_json::from_str(&line).unwrap();
        let v = back.values.unwrap();
        assert_eq!(v[0], 1.5);
        assert!(v[1].is_nan());
        assert_eq!(v[2], f64::INFINITY);
        assert_eq!(v[3], f64::NEG_INFINITY);
        // Anything else as text is an error, not a guess.
        assert!(serde_json::from_str::<Entry>(r#"{"call":"sample","values":["oops"]}"#).is_err());
    }
}
