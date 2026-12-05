//! The report `calibrate` prints: each unit's verdict and the checks behind it.

use super::judge::{self, Verdict};
use super::record::{self, Record};
use std::fmt::Write as _;

/// The record as text: the mode, then a verdict per unit with its checks.
pub(super) fn render(record: &Record) -> String {
    let mut out = String::new();
    let (mode, eligible) = if record.quick {
        ("quick", false)
    } else {
        ("full", true)
    };
    let _ = write!(
        out,
        "Calibration mode: {mode}; eligible for validation: {eligible}"
    );
    if let Some(q) = record::unconfirmed(&record.unconfirmed()) {
        let _ = write!(out, "; {q}");
    }
    out.push('\n');
    if let Some(limit) = &record.hotspot_limit {
        let _ = writeln!(out, "{limit}");
    }
    for u in &record.units {
        let _ = write!(out, "{}: {}", u.name, u.verdict.label());
        let row = judge::measured_on(&u.name, record.cc(), record.table());
        let copied = row.and_then(|m| m.copied_from);
        let started =
            |from| format!("a starting value copied from {from}, not yet measured on this chip");
        if u.peak_unconfirmed {
            let reading = u
                .ceiling_pct
                .map(|c| format!(" {c:.1}%"))
                .unwrap_or_default();
            let min = row.map(|m| format!("ceiling {:.0}, ", m.ceiling_pct));
            let source = copied.map_or("set from the run".to_string(), started);
            let _ = write!(
                out,
                "{reading} ({}{source}; peak unconfirmed)",
                min.unwrap_or_default()
            );
        } else if let (Some(from), true) = (copied, u.verdict != Verdict::NotCalibrated) {
            let _ = write!(out, " ({})", started(from));
        }
        if u.verdict == Verdict::NotCalibrated {
            for line in &u.checks {
                let _ = write!(out, "; {line}");
            }
        }
        out.push('\n');
        if u.verdict != Verdict::NotCalibrated {
            for line in &u.checks {
                let _ = writeln!(out, "  {line}");
            }
        }
    }
    out
}

#[cfg(test)]
mod tests;
