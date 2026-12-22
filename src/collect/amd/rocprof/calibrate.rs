//! The AMD chip source calibrate reads: `RocprofChip` with raw counts beside the units.
//!
//! Contract for the code that opens it:
//! - `calibrate_layout(arch, name)` is `units::layout_for` plus one `Count` per entry of
//!   `count_metrics`: GRBM_COUNT and every count the gfx942 judges require
//!   (`REQUIRED_COUNTS`), so a sample holds the units, HBM, the diagnostics, then the counts.
//!   It has no counts for a GPU without a table.
//! - `open_calibrate(bus_id, chip, cus, interval, hbm)` opens device counting as
//!   `RocprofChip::open` does, in the sampler child, and its samples hold the values
//!   `calibrate_layout` lists. `Served::values` says how many.
//! - The keys `crate::metrics::count_rates` returns over a window are `count_metrics`'
//!   names. Each is the counter's increase over a sample, summed over its instances, so
//!   GRBM_COUNT counts every XCD's clocks. They are what the hardware counts; no peak is
//!   derived and none is invented.
//! - Errors are those of `RocprofChip::open`, plus a counter missing from `COUNTERS`.

use super::{Hbm, RocprofChip};
use crate::calibrate::judge::amd::REQUIRED_COUNTS;
use crate::collect::amd::chips::Chip;
use crate::collect::amd::units::{layout_for, COUNTERS};
use crate::collect::catalog;
use crate::collect::{Count, Layout, Recipe};
use anyhow::{anyhow, Result};
use std::time::Duration;

/// The counters a calibrate sample carries as counts: unit slug, counter, what it counts.
/// The elapsed clocks, then every count a gfx942 judge requires.
pub(super) fn count_metrics() -> Vec<(&'static str, &'static str, &'static str)> {
    let judged = REQUIRED_COUNTS.iter().flat_map(|(unit, counts)| {
        let quantity = match *unit {
            u if u == catalog::FP32.slug => "instructions",
            u if u == catalog::L2.slug => "requests",
            _ => "cycles",
        };
        counts.iter().map(move |c| (*unit, *c, quantity))
    });
    [("grbm", "GRBM_COUNT", "cycles")]
        .into_iter()
        .chain(judged)
        .collect()
}

/// The layout of a calibrate sample on `name`: its table's, and the counts.
#[allow(dead_code)]
pub(crate) fn calibrate_layout(arch: Option<&str>, name: &str) -> Layout {
    let mut layout = layout_for(arch, name);
    if layout.chip_units.is_empty() {
        return layout;
    }
    layout.counts = count_metrics()
        .iter()
        .map(|(unit, metric, quantity)| Count {
            unit,
            recipe: Recipe::Count { metric, quantity },
        })
        .collect();
    layout
}

/// Where each of `COUNT_METRICS` sits in `COUNTERS`.
pub(super) fn count_positions() -> Result<Vec<usize>> {
    positions_in(COUNTERS)
}

fn positions_in(counters: &[&str]) -> Result<Vec<usize>> {
    count_metrics()
        .iter()
        .map(|(_, metric, _)| {
            (counters.iter().position(|c| c == metric))
                .ok_or_else(|| anyhow!("{metric} isn't a counter the AMD source reads"))
        })
        .collect()
}

/// Opens device counting on the MI300X at `bus_id` for calibrate, sampling every
/// `interval`, with `cus` compute units and `hbm` as the memory unit.
#[allow(dead_code)]
pub(crate) fn open_calibrate(
    bus_id: &str,
    chip: &'static Chip,
    cus: f64,
    interval: Duration,
    hbm: Hbm,
) -> Result<RocprofChip> {
    RocprofChip::open_counted(bus_id, chip, cus, interval, hbm, count_positions()?)
}

#[cfg(test)]
mod tests;
