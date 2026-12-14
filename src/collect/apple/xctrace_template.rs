//! The Instruments template the xctrace chip source records with, and which GPU
//! counter profile to set in it. Built on every platform, so it's tested without a Mac.
//!
//! The template is Xcode's stock "Metal System Trace", never shipped (it's Apple's file),
//! with two settings changed the way the Instruments GUI saves them: the counter profile
//! (`counterscounterprofile`) and the shader profiler off (`countersshaderprofiler`).
//! The file is an NSKeyedArchiver property list, so a setting is an index into
//! `$objects`: the new values are appended there and the setting repointed at them, never
//! changing a value other settings may share (`set_profile`).
//!
//! Profile numbers differ by chip (13 on the M4 Max, 4 on the M1 Ultra), so the source
//! probes `CANDIDATES` once per chip, Xcode version and core count, keeps the one that
//! gives the most unit counters, and caches the choice.

use super::plist::Value;
use super::xctrace_parse::Counter;
use anyhow::{bail, Context, Result};
use std::collections::BTreeMap;

/// Profiles to probe, most likely first: the M1 Ultra's, then the M4 Max's, then the
/// others that gave counters on the M1 Ultra. Unused off macOS: only xctrace probes them.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) const CANDIDATES: [i64; 6] = [4, 13, 0, 1, 2, 3];

/// The counters a unit of DIE-Util can come from. A profile without F32 is no use.
const UNIT_COUNTERS: [&str; 5] = [
    "F32 Utilization",
    "F16 Utilization",
    "Integer and Conditional Utilization",
    "Integer and Complex Utilization",
    "L1 Cache Utilization",
];

/// Sets the counter profile and turns the shader profiler off in a template's root.
pub(crate) fn set_profile(root: &mut Value, profile: i64) -> Result<()> {
    let Some(Value::Array(objects)) = root.get("$objects") else {
        bail!("the template has no $objects; it isn't the keyed archive expected");
    };
    let uid = |v: &Value| match v.get("CF$UID") {
        Some(Value::Integer(i)) => usize::try_from(*i).ok(),
        _ => None,
    };
    let mut found = Vec::new();
    for (i, o) in objects.iter().enumerate() {
        let Some(Value::Array(keys)) = o.get("NS.keys") else {
            continue;
        };
        let slot = |name: &str| {
            keys.iter().position(|k| {
                uid(k).and_then(|n| objects.get(n)) == Some(&Value::String(name.into()))
            })
        };
        match (
            slot("counterscounterprofile"),
            slot("countersshaderprofiler"),
        ) {
            (Some(p), Some(s)) => {
                let Some(Value::Array(slots)) = o.get("NS.objects") else {
                    bail!("a settings dictionary has keys but no NS.objects");
                };
                if slots.len() <= p.max(s) {
                    bail!("a settings dictionary has fewer objects than keys");
                }
                found.push((i, p, s));
            }
            (Some(_), None) => bail!("the template has no countersshaderprofiler setting"),
            (None, Some(_)) => bail!("the template has no counterscounterprofile setting"),
            (None, None) => {}
        }
    }
    if found.is_empty() {
        bail!("the template has no counterscounterprofile setting");
    }
    let Some(Value::Array(objects)) = root.get_mut("$objects") else {
        unreachable!("checked above");
    };
    let uid_of = |n: usize| Value::Dict(vec![("CF$UID".into(), Value::Integer(n as i128))]);
    objects.push(Value::Integer(i128::from(profile)));
    let profile_uid = objects.len() - 1;
    objects.push(Value::Bool(false));
    let off_uid = objects.len() - 1;
    for (i, p, s) in found {
        let Some(Value::Array(slots)) = objects[i].get_mut("NS.objects") else {
            unreachable!("checked above");
        };
        slots[p] = uid_of(profile_uid);
        slots[s] = uid_of(off_uid);
    }
    Ok(())
}

/// The profile to use from those probed: the most unit counters, then the fewest
/// counters in all (a cheaper export), then the first in `CANDIDATES` order. `None` when
/// none gives F32 Utilization.
pub(crate) fn choose(probed: &[(i64, Vec<Counter>)]) -> Option<&(i64, Vec<Counter>)> {
    let score = |cs: &[Counter]| {
        UNIT_COUNTERS
            .iter()
            .filter(|n| cs.iter().any(|c| c.name == **n))
            .count()
    };
    // max_by_key keeps the last of equals, so the list is walked backwards.
    probed
        .iter()
        .rev()
        .filter(|(_, cs)| cs.iter().any(|c| c.name == UNIT_COUNTERS[0]))
        .max_by_key(|(_, cs)| (score(cs), std::cmp::Reverse(cs.len())))
}

/// A cached choice, by "chip|cores|macOS version|xctrace version".
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Cached {
    pub(crate) profile: i64,
    /// The counter names it gave, so a change shows.
    pub(crate) counters: Vec<String>,
}

pub(crate) fn cache_key(chip: &str, cores: Option<u32>, macos: &str, xctrace: &str) -> String {
    let cores = cores.map_or("?".into(), |c| c.to_string());
    format!("{chip}|{cores}|{macos}|{xctrace}")
}

/// Reads the cache file's text; a missing or unreadable file is an empty cache.
pub(crate) fn read_cache(text: Option<&str>) -> BTreeMap<String, Cached> {
    text.and_then(|t| serde_json::from_str(t).ok())
        .unwrap_or_default()
}

pub(crate) fn write_cache(cache: &BTreeMap<String, Cached>) -> Result<String> {
    serde_json::to_string_pretty(cache).context("couldn't write the profile cache")
}

#[cfg(test)]
pub(super) mod tests;
