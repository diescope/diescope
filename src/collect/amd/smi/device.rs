//! An AMD GPU's device readings: identity and GPU-Util booked from polls.

use super::{Handle, Smi};
use crate::collect::{DeviceSource, Identity, UtilSource, UtilSpan};
use anyhow::{bail, Result};

/// GPU-Util readings are booked to at most this much time before the poll: the
/// firmware's averaging window isn't documented, and it updates far faster than this.
const MAX_PERIOD_NS: u64 = 1_000_000_000;

/// Books polled GPU-Util readings as spans: each from the previous poll to this one, at
/// most `MAX_PERIOD_NS` long, so spans don't overlap and leave no gaps between polls.
#[derive(Default)]
pub(super) struct PollBook {
    last_poll_ns: Option<u64>,
}

impl PollBook {
    /// The span for a reading taken at `now_ns`, if there is one. A failed read books
    /// nothing but still moves the start of the next span, so a gap stays a gap.
    pub(super) fn book(&mut self, now_ns: u64, value: Option<f64>, out: &mut Vec<UtilSpan>) {
        if let Some(value) = value {
            let start = self
                .last_poll_ns
                .unwrap_or(now_ns)
                .max(now_ns.saturating_sub(MAX_PERIOD_NS));
            if now_ns > start {
                out.push(UtilSpan {
                    start_ns: start,
                    end_ns: now_ns,
                    value,
                    source: UtilSource::Polls,
                });
            }
        }
        self.last_poll_ns = Some(now_ns);
    }

    fn reaches(&self, t_ns: u64) -> bool {
        self.last_poll_ns.is_some_and(|t| t >= t_ns)
    }
}

/// The library versions the recorded MI300X runs used, as the prefix a version starts with.
const RECORDED: &[(&str, &str)] = &[("amd_smi", "26.2."), ("rocprofiler_sdk", "1.1.0")];

/// The one reading the device source takes from amd-smi, behind a trait so tests can
/// replay recorded ones.
pub(crate) trait Readings {
    fn gfx_activity(&self) -> Option<f64>;
}

/// One GPU's readings through amd-smi.
pub(crate) struct Processor {
    smi: &'static Smi,
    h: Handle,
}

impl Readings for Processor {
    fn gfx_activity(&self) -> Option<f64> {
        self.smi.gfx_activity(self.h)
    }
}

/// An AMD GPU's device numbers, from amd-smi.
pub(crate) struct AmdSmiDevice<R = Processor> {
    readings: R,
    ident: Identity,
    device_id: Option<u64>,
    cus: Option<u32>,
    /// The libamd_smi version this device is read through.
    version: String,
    /// Other libraries the run reads, with their versions.
    libraries: Vec<(&'static str, String)>,
    polls: PollBook,
    polled: u64,
    booked: u64,
}

impl AmdSmiDevice {
    /// The GPU at amd-smi index `index`, in PCI bus order.
    pub(crate) fn new(smi: &'static Smi, index: u32) -> Result<Self> {
        let Some(&(bdf, h)) = smi.gpus.get(index as usize) else {
            bail!("no AMD GPU {index}: amd-smi lists {}", smi.gpus.len());
        };
        let (ident, device_id) = smi.identity(index, bdf, h);
        let version = smi.version_text();
        let mut device = Self::with(Processor { smi, h }, ident, device_id, version);
        device.cus = smi.compute_units(h);
        Ok(device)
    }
}

impl<R> AmdSmiDevice<R> {
    pub(super) fn with(
        readings: R,
        ident: Identity,
        device_id: Option<u64>,
        version: String,
    ) -> Self {
        AmdSmiDevice {
            readings,
            ident,
            device_id,
            cus: None,
            version,
            libraries: Vec::new(),
            polls: PollBook::default(),
            polled: 0,
            booked: 0,
        }
    }

    /// The GPU's compute units, where amd-smi gives them.
    pub(crate) fn compute_units(&self) -> Option<u32> {
        self.cus
    }

    /// Names another library the run reads through, for the report.
    pub(crate) fn with_library(mut self, name: &'static str, version: String) -> Self {
        self.libraries.push((name, version));
        self
    }

    /// The PCI device ID (0x74a1 for MI300X, 0x74b5 for its virtual function).
    pub(crate) fn device_id(&self) -> Option<u64> {
        self.device_id
    }
}

impl<R: Readings> DeviceSource for AmdSmiDevice<R> {
    fn identity(&self) -> &Identity {
        &self.ident
    }

    fn read_util(&mut self, now_ns: u64, out: &mut Vec<UtilSpan>) {
        let value = self.readings.gfx_activity();
        self.polled += 1;
        let before = out.len();
        self.polls.book(now_ns, value, out);
        self.booked += (out.len() - before) as u64;
    }

    fn util_source(&self) -> UtilSource {
        UtilSource::Polls
    }

    fn util_label(&self, _source: UtilSource) -> &'static str {
        "amdsmi-polls"
    }

    fn util_fallback(&self) -> Option<&'static str> {
        Some("amd-smi gives a running average with no timestamps, so it's polled")
    }

    fn util_error(&self) -> Option<String> {
        (self.polled > 0 && self.booked == 0).then(|| {
            format!(
                "amd-smi gave no usable gfx_activity span in {} polls; GPU-Util can't be measured",
                self.polled
            )
        })
    }

    fn util_reaches(&self, t_ns: u64) -> bool {
        self.polls.reaches(t_ns)
    }

    fn libraries(&self) -> Vec<(&'static str, String)> {
        let mut libs = vec![("amd_smi", self.version.clone())];
        libs.extend(self.libraries.iter().cloned());
        libs
    }

    fn util_notes(&self) -> Vec<String> {
        let outside: Vec<String> = self
            .libraries()
            .into_iter()
            .filter_map(|(name, version)| {
                let (_, recorded) = RECORDED.iter().find(|(n, _)| *n == name)?;
                (!version.starts_with(recorded)).then(|| {
                    format!(
                        "{name} {version} (recorded: {})",
                        recorded.trim_end_matches('.')
                    )
                })
            })
            .collect();
        match outside.is_empty() {
            true => Vec::new(),
            false => vec![format!(
                "library versions outside the recorded runs: {}",
                outside.join(", ")
            )],
        }
    }

    fn engines_now(&self) -> Vec<Option<f64>> {
        Vec::new()
    }

    /// Unknown: amd-smi's process list isn't read, so no holder is claimed.
    fn compute_holders(&self) -> Option<Vec<u32>> {
        None
    }
}
