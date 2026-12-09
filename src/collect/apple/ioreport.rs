//! What IOReport's GPU channels mean, apart from reading them (`iokit`), so it is tested
//! on every platform with recorded readings.
//!
//! On a Mac, GPU-Util comes from IOReport's GPU performance-state residency, the powered
//! states over all states: residency in `GPU Stats` / `GPU Performance States` / `GPUPH`
//! outside its OFF state, over all its residency. powermetrics reports the same quantity as "GPU HW active residency".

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

#[cfg(test)]
mod tests;
