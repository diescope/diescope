//! When a GPU may start a load and when a load must stop, from its readings, for every
//! backend. A backend reads its sensors and says what its limit is called; the margins,
//! the cool-down wait and the wording of the verdicts are here.

use anyhow::Result;
use std::time::Duration;

/// Before a load starts, the GPU must be this far under its limit, when it reports one.
pub(super) const START_MARGIN_C: u32 = 10;

/// How long to wait for that.
pub(super) const COOL_WAIT: Duration = Duration::from_secs(60);

/// A load stops when the GPU comes this close to its limit.
pub(super) const STOP_MARGIN_C: u32 = 5;

/// Reads the temperature once a `pause`, for up to `COOL_WAIT` seconds, until the GPU may
/// start a load.
pub(super) fn cool_down(
    mut temp: impl FnMut() -> Result<Option<u32>>,
    limit_c: u32,
    mut pause: impl FnMut(),
) -> Result<Option<String>> {
    for _ in 0..COOL_WAIT.as_secs() {
        if cool_enough(temp()?, limit_c) {
            return Ok(None);
        }
        pause();
    }
    Ok(still_hot(temp()?, limit_c))
}

/// Why a load must stop: the GPU is within `STOP_MARGIN_C` of its limit, which `name`
/// calls what the backend does ("slowdown point").
pub(super) fn near_limit(temp_c: Option<u32>, limit_c: Option<u32>, name: &str) -> Option<String> {
    let (t, s) = (temp_c?, limit_c?);
    (t + STOP_MARGIN_C >= s).then(|| format!("the GPU reached {t} °C, near its {s} °C {name}"))
}

/// An unreadable temperature doesn't hold a load up; the stop check still runs during it.
pub(super) fn cool_enough(temp_c: Option<u32>, limit_c: u32) -> bool {
    temp_c.is_none_or(|t| t + START_MARGIN_C <= limit_c)
}

/// Why a GPU that waited `COOL_WAIT` may still not start a load.
pub(super) fn still_hot(temp_c: Option<u32>, limit_c: u32) -> Option<String> {
    let t = temp_c.filter(|_| !cool_enough(temp_c, limit_c))?;
    Some(format!(
        "GPU at {t} °C after {} s; needed {} °C or less",
        COOL_WAIT.as_secs(),
        limit_c - START_MARGIN_C
    ))
}

#[cfg(test)]
mod tests;
