//! What IOReport's GPU channels mean, apart from reading them (`iokit`), so it is tested
//! on every platform with recorded readings.
//!
//! On a Mac, GPU-Util comes from IOReport's GPU performance-state residency, the powered
//! states over all states: residency in `GPU Stats` / `GPU Performance States` / `GPUPH`
//! outside its OFF state, over all its residency. powermetrics reports the same quantity as "GPU HW active residency".

use crate::collect::{window_channel, Span, TrafficRow};

/// One interval between two IOReport reads.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Interval {
    /// Between the two IOReport samples the interval is the difference of, as measured.
    pub(crate) dt_ns: u64,
    /// From the call to read until the closing sample was taken; the interval ends then.
    pub(crate) taken_after_ns: u64,
    /// GPUPH residency per state, in the channel's order: OFF, then P1, P2, and so on.
    pub(crate) residency: Vec<u64>,
    /// Energy over the interval on the `GPU` channel, mJ; `None` without it in a known unit.
    pub(crate) gpu_mj: Option<f64>,
    /// The same on the `GPU Energy` channel.
    pub(crate) energy_mj: Option<f64>,
    /// Samples counted in each bin of `PMP` / `DCS BW` / `AMCC RD+WR`, lowest bin first.
    /// The total varies with load (about 70 to 190 idle, 480 to 620 on a copy), so a
    /// rate is the mean over the row's own total. Empty when the channel is absent.
    pub(crate) dcs: Vec<u64>,
}

/// What an interval says about the GPU.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Reading {
    /// GPU-Util over the interval, 0 to 100.
    pub(crate) util_pct: f64,
}

/// The GPU energy channel: "GPU" on the M4 Max, "GPU0_0" on the M1 Ultra; "GPU SRAM..."
/// and "GPU Energy" (nJ, another scale) don't count.
pub(crate) fn is_gpu_energy(name: &str) -> bool {
    name == "GPU" || name.starts_with("GPU0")
}

/// The GPU's energy over a delta, mJ, from its Energy Model channels as (name, unit,
/// value): on `GPU` and on `GPU Energy` (nJ), each `None` where absent or in an unknown
/// unit. `Span` and `window_channel` choose between them for a whole window.
pub(crate) fn gpu_energy_mj(channels: &[(String, String, i64)]) -> (Option<f64>, Option<f64>) {
    let read = |is: fn(&str) -> bool| {
        let mut named = channels.iter().filter(|c| is(&c.0));
        named.find_map(|(_, unit, value)| energy_mj(*value, unit))
    };
    (read(is_gpu_energy), read(|n| n == "GPU Energy"))
}

/// An energy in mJ from a value and its channel's unit label; `None` for an unknown unit,
/// so power is left out rather than scaled wrong.
pub(crate) fn energy_mj(value: i64, unit: &str) -> Option<f64> {
    let per_mj = match unit.trim() {
        "mJ" => 1.0,
        "uJ" | "µJ" => 1e3,
        "nJ" => 1e6,
        _ => return None,
    };
    Some(value as f64 / per_mj)
}

/// Adds a GPUPH channel's residencies to those already read in the same delta, so a chip
/// with one GPUPH per die reads as shares of all the dies' time. Channels with different
/// states can't be added: that is an error.
pub(crate) fn add_residency(total: &mut Vec<u64>, more: &[u64]) -> Result<(), String> {
    if total.is_empty() {
        total.extend_from_slice(more);
    } else if total.len() == more.len() {
        total.iter_mut().zip(more).for_each(|(t, m)| *t += m);
    } else {
        return Err(format!(
            "IOReport lists GPUPH twice, with {} and {} states",
            total.len(),
            more.len()
        ));
    }
    Ok(())
}

/// `iv` if it carries GPUPH (an OFF state and at least one powered state), else an error
/// naming the channel, so a source that drops out mid-run fails rather than reading as
/// an idle interval.
pub(crate) fn checked(iv: Interval) -> Result<Interval, String> {
    if iv.residency.len() < 2 {
        return Err("IOReport's delta has no GPU Stats / GPUPH channel".into());
    }
    Ok(iv)
}

/// The sum of MHz times ticks over the powered states `mhz` covers, and those ticks.
fn clock_ticks(iv: &Interval, mhz: &[u32]) -> (f64, u64) {
    let covered = iv.residency.iter().zip(mhz).skip(1).filter(|(_, &f)| f > 0);
    covered.fold((0.0, 0), |(w, t), (&r, &f)| {
        (w + f64::from(f) * r as f64, t + r)
    })
}

/// Decodes `iv`: `None` when the interval has no residency.
pub(crate) fn decode(iv: &Interval) -> Option<Reading> {
    let all: u64 = iv.residency.iter().sum();
    if all == 0 {
        return None;
    }
    let active = all - iv.residency[0];
    Some(Reading {
        util_pct: 100.0 * active as f64 / all as f64,
    })
}

/// Width of a bin of the DCS bandwidth histogram, GB/s: the first is 0 to 32.
pub(crate) const DCS_BIN_GBS: f64 = 32.0;

/// The mean rate of a DCS histogram, GB/s, each bin weighted at its midpoint by its
/// share of the row's samples; `None` for a row with none. Its resolution is half a bin.
pub(crate) fn dcs_gbs(bins: &[u64]) -> Option<f64> {
    let all: u64 = bins.iter().sum();
    let weighted: f64 = (bins.iter().enumerate())
        .map(|(i, &t)| t as f64 * (i as f64 + 0.5) * DCS_BIN_GBS)
        .sum();
    (all > 0).then(|| weighted / all as f64)
}

/// The mean rate of `rows` over `start_ns` to `end_ns`, GB/s, weighted by the time each
/// row with samples lies inside the window, and the share of the window those rows
/// cover; `None` when none has samples inside it.
pub(crate) fn traffic_over(rows: &[TrafficRow], start_ns: u64, end_ns: u64) -> Option<(f64, f64)> {
    let inside = |r: &TrafficRow| {
        r.end_ns
            .min(end_ns)
            .saturating_sub(r.start_ns.max(start_ns))
    };
    let read = || {
        rows.iter()
            .filter_map(|r| Some((dcs_gbs(&r.bins)?, inside(r))))
    };
    let secs: u64 = read().map(|(_, t)| t).sum();
    let sum: f64 = read().map(|(g, t)| g * t as f64).sum();
    let window = end_ns.saturating_sub(start_ns);
    (secs > 0).then(|| (sum / secs as f64, secs as f64 / window as f64))
}

/// `iv` as a span from `start_ns` to `end_ns`, clocked by `mhz`, the P-state frequency table (`freq_table_mhz`): state n runs at
/// `mhz[n]`. A state past the table counts toward `powered` but is left out of the clock.
pub(crate) fn span(iv: &Interval, mhz: &[u32], start_ns: u64, end_ns: u64) -> Span {
    let (mhz_ticks, covered) = clock_ticks(iv, mhz);
    Span {
        start_ns,
        end_ns,
        mhz_ticks,
        covered,
        powered: iv.residency.iter().skip(1).sum(),
        gpu_mj: iv.gpu_mj.filter(|&mj| mj >= 0.0),
        energy_mj: iv.energy_mj.filter(|&mj| mj >= 0.0),
    }
}

/// The GPU's means over a window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Means {
    /// MHz, weighted by powered residency; `None` when the GPU was off throughout the
    /// window or no powered state it used has a frequency.
    pub(crate) clock_mhz: Option<f64>,
    /// W: GPU energy over the time the spans cover in the window, from the one channel
    /// `window_channel` picks; `None` when any of them has no reading on it.
    pub(crate) power_w: Option<f64>,
    /// The share of the window the spans cover, 0 to 1.
    pub(crate) coverage: f64,
    /// The share of powered ticks the frequency table covers, 0 to 1; 1 when none.
    pub(crate) clock_coverage: f64,
}

/// The means over `start_ns` to `end_ns`. A span partly inside counts by its share inside
/// the window, so nothing before the start or after the end weighs in. `None` when no
/// span lies in the window.
pub(crate) fn means_over(spans: &[Span], start_ns: u64, end_ns: u64) -> Option<Means> {
    let (mut ticks, mut covered, mut mj, mut secs) = (0.0, 0.0, Some(0.0), 0.0);
    let mut powered = 0.0;
    let energy = window_channel(spans, start_ns, end_ns);
    for s in spans.iter().filter(|s| s.share(start_ns, end_ns) > 0.0) {
        let share = s.share(start_ns, end_ns);
        ticks += s.mhz_ticks * share;
        covered += s.covered as f64 * share;
        powered += s.powered as f64 * share;
        secs += share * (s.end_ns - s.start_ns) as f64 / 1e9;
        mj = mj.zip(energy(s)).map(|(t, e)| t + e * share);
    }
    (secs > 0.0).then(|| Means {
        clock_mhz: (covered > 0.0).then(|| ticks / covered),
        power_w: mj.map(|e| e / 1e3 / secs),
        clock_coverage: if powered > 0.0 {
            covered / powered
        } else {
            1.0
        },
        coverage: (secs / ((end_ns - start_ns) as f64 / 1e9)).min(1.0),
    })
}

/// The MHz table from an IORegistry `voltage-states` property: little-endian u32 pairs of
/// a frequency and millivolts. The frequency is Hz on the M4 Max and M1 Ultra and kHz on
/// some other chips, so the unit is decided from the table as a whole. `None` when it
/// isn't a frequency table or is too short to be one.
pub(crate) fn freq_table_mhz(raw: &[u8]) -> Option<Vec<u32>> {
    let values: Vec<u32> = raw
        .as_chunks::<8>()
        .0
        .iter()
        .map(|p| u32::from_le_bytes([p[0], p[1], p[2], p[3]]))
        .collect();
    let nonzero: Vec<u32> = values.iter().copied().filter(|&v| v > 0).collect();
    let divisor = match nonzero.iter().max()? {
        &m if m >= 100_000_000 => 1_000_000,
        _ if nonzero.iter().all(|&v| (100_000..100_000_000).contains(&v)) => 1000,
        _ => return None,
    };
    (values.len() >= 2).then(|| values.iter().map(|v| v / divisor).collect())
}

#[cfg(test)]
mod tests;
