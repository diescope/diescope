//! A real run's loads, kept in `testdata/`, for the fake device to judge in place of
//! launching kernels.

use super::judge::{self, Geometry, Point};
use super::kernels::WORKLOADS;
use super::live::{not_measured, UnitRun};
use anyhow::{bail, Context, Result};
use serde::Deserialize;
use std::collections::BTreeMap;

/// The recording keys a recording may lack: loads recorded before the unit had a workload.
const LEGACY_UNRECORDED: [&str; 5] = [
    "int_loads",
    "lsu_loads",
    "l1_loads",
    "tensor_loads",
    "l2_loads",
];

/// The loads of one run, cut from a calibration record: each unit's under its workload's `recording_key`.
#[derive(Deserialize)]
pub(super) struct Recording {
    pub(super) chip: String,
    /// The recorded GPU's compute capability, (major, minor).
    compute_capability: (i32, i32),
    /// The architecture NVML named, for a recording of one calibrate has no workloads for;
    /// absent, the compute capability picks the family.
    #[serde(default)]
    pub(super) architecture: Option<String>,
    pub(super) sms: u32,
    pub(super) fp32_lanes_per_sm: u32,
    #[serde(flatten)]
    loads: BTreeMap<String, Vec<Point>>,
}

impl Recording {
    /// The recorded GPU's compute capability.
    pub(super) fn cc(&self) -> (i32, i32) {
        self.compute_capability
    }

    /// The geometry the recorded run's loads were measured on.
    pub(super) fn geometry(&self, tensor: [&'static str; 2]) -> Geometry {
        Geometry {
            cc: self.compute_capability,
            sms: self.sms,
            lanes: self.fp32_lanes_per_sm,
            alu_peak: judge::int::alu_peak(self.compute_capability),
            tensor,
        }
    }

    /// The loads recorded for each workload, judged. A key in `LEGACY_UNRECORDED` may be
    /// absent, and its unit then reads as not calibrated; any other absent key is an error
    /// naming it, and so is a `compute_capability`
    /// with no FP32 lane count. Loads recorded for a
    /// unit not measured on the recorded GPU's compute capability read as not calibrated,
    /// naming `arch`.
    pub(super) fn runs(&self, arch: &str, tensor: [&'static str; 2]) -> Result<Vec<UnitRun>> {
        let geometry = self.geometry(tensor);
        let (major, minor) = geometry.cc;
        judge::lanes_per_sm(major, minor).with_context(|| {
            format!("the recording's compute_capability {major}.{minor} has no FP32 lane count")
        })?;
        let mut runs = Vec::new();
        for w in &WORKLOADS {
            let Some(points) = self.loads(w.recording_key) else {
                if LEGACY_UNRECORDED.contains(&w.recording_key) {
                    continue;
                }
                bail!("the recording has no \"{}\"", w.recording_key);
            };
            if let Some(judged) = not_measured(w, geometry.cc, arch) {
                runs.push(UnitRun {
                    unit: w.unit,
                    points: Vec::new(),
                    judged,
                });
                continue;
            }
            let judged = (w.judge)(&points, geometry);
            runs.push(UnitRun {
                unit: w.unit,
                points,
                judged,
            });
        }
        Ok(runs)
    }

    /// The loads under `key`, when the recording has them.
    pub(super) fn loads(&self, key: &str) -> Option<Vec<Point>> {
        self.loads.get(key).cloned()
    }
}

/// Reads the recording `name` names: a bare name is a file in this source tree's
/// `testdata/`, and anything else is a path, with `.json` added when the file lacks it.
/// Read when asked, not compiled in, since the published crate leaves `testdata/` out.
pub(super) fn load(name: &str) -> Result<Recording> {
    let bare = name
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
    let mut path = if bare {
        format!(
            "{}/src/calibrate/testdata/{name}.json",
            env!("CARGO_MANIFEST_DIR")
        )
    } else {
        name.to_string()
    };
    if !bare && !std::path::Path::new(&path).is_file() {
        path.push_str(".json");
    }
    let text = std::fs::read_to_string(&path).with_context(|| format!("could not read {path}"))?;
    parse(&text).with_context(|| format!("{path} is not a recording"))
}

pub(super) fn parse(text: &str) -> Result<Recording> {
    Ok(serde_json::from_str(text)?)
}

#[cfg(test)]
mod tests;
