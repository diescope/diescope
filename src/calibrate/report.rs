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
    for u in &record.units {
        let _ = write!(out, "{}: {}", u.name, u.verdict.label());
        if u.peak_unconfirmed {
            let reading = u
                .ceiling_pct
                .map(|c| format!(" {c:.1}%"))
                .unwrap_or_default();
            let min = judge::measured(&u.name, record.cc()).map(|m| m.ceiling_pct);
            let min = min.map(|m| format!("ceiling {m:.0}, ")).unwrap_or_default();
            let _ = write!(out, "{reading} ({min}set from the run; peak unconfirmed)");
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
