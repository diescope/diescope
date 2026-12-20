//! A device for tests that need `run` to open a GPU on a machine with none. It reads a
//! steady GPU-Util, and its chip counters are the sampler's fake source, so a run on it
//! goes through the whole path a run on a GPU does. `collect::open` returns it only when
//! `DIESCOPE_TEST` is `fake-device`, and its name says what it is, so a report from it
//! can't pass for a real one.

use super::{DeviceSource, Gpu, Identity, UtilSource, UtilSpan};

/// The value of `DIESCOPE_TEST` that asks for the fake device.
pub(crate) const HOOK_VALUE: &str = "fake-device";

/// What the device calls itself, in every report.
const NAME: &str = "Fake device (diescope test)";

/// Whether the test hook asks for the fake device.
pub(crate) fn requested() -> bool {
    std::env::var(crate::env::TEST).as_deref() == Ok(HOOK_VALUE)
}

/// Whether `calibrate` replays a recording: `DIESCOPE_CALIBRATE_RECORDING` is set, or the
/// test hook asks for the fake device.
pub(crate) fn replaying() -> bool {
    requested() || std::env::var_os(crate::env::CALIBRATE_RECORDING).is_some()
}

/// The recording `calibrate` judges: the one `DIESCOPE_CALIBRATE_RECORDING` names, or
/// `ga10x_a10_full_l1`.
pub(crate) fn recording() -> String {
    std::env::var(crate::env::CALIBRATE_RECORDING).unwrap_or_else(|_| "ga10x_a10_full_l1".into())
}

/// The folder of a Mac calibrate run to judge, when the test hook asks for the fake device
/// and the recording is `apple:<folder>`.
#[cfg(any(target_os = "macos", test))]
pub(crate) fn apple_replay() -> Option<std::path::PathBuf> {
    if !requested() {
        return None;
    }
    let recording = recording();
    recording.strip_prefix("apple:").map(Into::into)
}

#[cfg(not(any(target_os = "macos", test)))]
pub(crate) fn apple_replay() -> Option<std::path::PathBuf> {
    None
}

pub(crate) fn open() -> Gpu {
    let (architecture, cc) = match std::env::var(crate::env::FAKE_ARCH).as_deref() {
        Ok("Turing") => ("Turing", (7, 5)),
        _ => ("Ampere", (8, 6)),
    };
    let ident = Identity {
        index: 0,
        name: NAME.into(),
        pci_bus_id: "0000:00:00.0".into(),
        driver: None,
        architecture: Some(architecture.into()),
        compute_capability: Some(cc),
        memory_peak: None,
    };
    let layout = super::layout_for(&ident);
    // The sampler's fake source, a sample every 10 ms; `DIESCOPE_SAMPLER_ARGS` says what
    // it reads.
    let opener = super::nvidia::chip_opener(&ident, &layout, vec!["--fake".into(), "0".into()]);
    let device = FakeDevice {
        ident,
        last_ns: None,
    };
    Gpu::new(Box::new(device), layout, opener)
}

struct FakeDevice {
    ident: Identity,
    /// Where the last span ended.
    last_ns: Option<u64>,
}

const UTIL_PCT: f64 = 50.0;

impl DeviceSource for FakeDevice {
    fn identity(&self) -> &Identity {
        &self.ident
    }

    fn read_util(&mut self, now_ns: u64, out: &mut Vec<UtilSpan>) {
        if let Some(start_ns) = self.last_ns.filter(|s| *s < now_ns) {
            out.push(UtilSpan {
                start_ns,
                end_ns: now_ns,
                value: UTIL_PCT,
                source: UtilSource::Polls,
            });
        }
        self.last_ns = Some(now_ns);
    }

    fn util_source(&self) -> UtilSource {
        UtilSource::Polls
    }

    fn util_label(&self, _source: UtilSource) -> &'static str {
        "amdsmi-polls"
    }

    fn util_fallback(&self) -> Option<&'static str> {
        None
    }

    fn util_reaches(&self, t_ns: u64) -> bool {
        self.last_ns.is_some_and(|l| l >= t_ns)
    }

    fn engines_now(&self) -> Vec<Option<f64>> {
        vec![None, None]
    }

    fn compute_holders(&self) -> Option<Vec<u32>> {
        Some(Vec::new())
    }
}
