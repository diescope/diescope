//! What IOReport's GPU channels mean, apart from reading them (`iokit`), so it is tested
//! on every platform with recorded readings.
//!
//! On a Mac, GPU-Util comes from IOReport's GPU performance-state residency, the powered
//! states over all states: residency in `GPU Stats` / `GPU Performance States` / `GPUPH`
//! outside its OFF state, over all its residency. powermetrics reports the same quantity as "GPU HW active residency".

use crate::collect::Span;

/// One interval between two IOReport reads.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Interval {
    /// Between the two IOReport samples the interval is the difference of, as measured.
    pub(crate) dt_ns: u64,
    /// From the call to read until the closing sample was taken; the interval ends then.
    pub(crate) taken_after_ns: u64,
    /// GPUPH residency per state, in the channel's order: OFF, then P1, P2, and so on.
    pub(crate) residency: Vec<u64>,
}

/// What an interval says about the GPU.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Reading {
    /// GPU-Util over the interval, 0 to 100.
    pub(crate) util_pct: f64,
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

/// `iv` as a span from `start_ns` to `end_ns`, clocked by `mhz`, the P-state frequency
/// table (`freq_table_mhz`): state n runs at `mhz[n]`. A state past the table counts toward
/// `powered` but is left out of the clock.
pub(crate) fn span(iv: &Interval, mhz: &[u32], start_ns: u64, end_ns: u64) -> Span {
    let (mhz_ticks, covered) = clock_ticks(iv, mhz);
    Span {
        start_ns,
        end_ns,
        mhz_ticks,
        covered,
        powered: iv.residency.iter().skip(1).sum(),
    }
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
