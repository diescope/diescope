//! The note `run` ends with: which calibration record fits the measured GPU, and what it
//! says of each unit.

use super::kernels;
use super::record::{self, data_dir};
use crate::collect::{self, Identity, Layout};
use serde::Deserialize;
use serde_json::Value;
use std::ffi::OsString;
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

const MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;
const NONE: &str = "Calibration: unvalidated; record: none for this GPU, driver and unit table";
const RECORD_SCHEMA: u32 = 7;

/// The fields of a record that decide whether it fits.
#[derive(Deserialize)]
struct File {
    kind: String,
    schema: u32,
    quick: bool,
    date: String,
    method: Option<u32>,
    gpu: Gpu,
    units: Vec<Unit>,
}

#[derive(Deserialize)]
struct Gpu {
    name: String,
    driver: Option<String>,
    unit_table: String,
}

#[derive(Deserialize)]
struct Unit {
    key: String,
    recipe: Option<Value>,
    verdict: Verdict,
    #[serde(default)]
    peak_unconfirmed: bool,
}

/// The verdicts a record writes; any other word fails the record's parse.
#[derive(Deserialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Verdict {
    Pass,
    Fail,
    Inconclusive,
    NotCalibrated,
}

/// What a report is, as a record must match it.
struct Want<'a> {
    name: &'a str,
    driver: Option<&'a str>,
    table: String,
    /// Each compute and memory unit: display name, key and recipe, in table order.
    units: Vec<(&'a str, String, Option<Value>)>,
    /// Unit names the source knows for this GPU; the table may lack some.
    known: Vec<&'a str>,
}

/// What `run` reports of calibration: the note line and its parts as `report.json` has them.
pub(crate) struct Found {
    pub(crate) note: String,
    pub(crate) label: String,
    pub(crate) record: Option<String>,
    pub(crate) method: Option<u32>,
}

impl Found {
    fn none() -> Self {
        Self {
            note: NONE.into(),
            label: "unvalidated".into(),
            record: None,
            method: None,
        }
    }
}

/// What a report says of the GPU `id`, measured with `layout`. Never an error: whatever
/// keeps the records from being read reads as no record.
pub(crate) fn found(id: &Identity, layout: &Layout) -> Found {
    match data_dir(std::env::var_os("XDG_DATA_HOME"), std::env::var_os("HOME")) {
        Ok(dir) => found_in(&dir, id, layout),
        Err(_) => Found::none(),
    }
}

/// `found`, reading the records in `dir`.
fn found_in(dir: &Path, id: &Identity, layout: &Layout) -> Found {
    let Some(table) = collect::unit_table(id) else {
        return Found::none();
    };
    let units = layout.chip_units.iter().enumerate().map(|(i, name)| {
        let recipe =
            (layout.unit_info.get(i)).and_then(|u| u.recipe.as_ref().map(crate::run::recipe_json));
        (*name, layout.key(name), recipe)
    });
    let want = Want {
        name: &id.name,
        driver: id.driver.as_deref(),
        table,
        units: units.collect(),
        known: known_names(id),
    };
    label(dir, &want)
}

#[cfg(not(any(target_os = "macos", test)))]
fn known_names(_: &Identity) -> Vec<&'static str> {
    Vec::new()
}

#[cfg(any(target_os = "macos", test))]
fn known_names(id: &Identity) -> Vec<&'static str> {
    crate::collect::apple::units::known_unit_names(&id.name, id.architecture.as_deref())
}

fn label(dir: &Path, want: &Want) -> Found {
    let mut names: Vec<OsString> = (std::fs::read_dir(dir).into_iter().flatten())
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| e.file_name())
        .filter(|n| Path::new(n).extension().is_some_and(|x| x == "json"))
        .collect();
    names.sort();
    let best = (names.into_iter())
        .filter_map(|n| Some((read(&dir.join(&n))?, n)))
        .filter(|(f, _)| fits(f, want))
        .max_by(|(a, _), (b, _)| (!a.quick, &a.date).cmp(&(!b.quick, &b.date)));
    best.map_or_else(Found::none, |(f, n)| {
        describe(&f, &n.to_string_lossy(), want)
    })
}

/// The record in `path`, when it is a regular file of at most 16 MB that holds one.
fn read(path: &Path) -> Option<File> {
    let opened = (std::fs::OpenOptions::new().read(true))
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    if !opened.metadata().ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    opened
        .take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return None;
    }
    serde_json::from_slice(&bytes).ok()
}

/// Whether the record is for this GPU, driver and unit table, and read each unit it
/// checked the way the report does.
fn fits(f: &File, want: &Want) -> bool {
    f.kind == "calibration"
        && f.schema == RECORD_SCHEMA
        && f.gpu.name == want.name
        && f.gpu.driver.as_deref() == want.driver
        && f.gpu.unit_table == want.table
        && (f.units.iter())
            .filter(|u| u.verdict != Verdict::NotCalibrated)
            .all(|u| {
                let mine = want.units.iter().find(|(_, key, _)| *key == u.key);
                let set = |v: &Option<Value>| v.as_ref().filter(|v| !v.is_null()).cloned();
                mine.is_some_and(|(_, _, recipe)| {
                    (recipe.is_some() || kernels::table_name(&want.table).is_some())
                        && set(recipe) == set(&u.recipe)
                })
            })
}

/// The note "Calibration: partial; pass: FP32, DRAM; not calibrated: ...; record: a.json"
/// with its status, file and method.
fn describe(f: &File, file: &str, want: &Want) -> Found {
    let verdict = |key: &str| {
        (f.units.iter())
            .find(|u| u.key == key)
            .map_or(Verdict::NotCalibrated, |u| u.verdict)
    };
    let absent = (want.known.iter()).filter(|k| !want.units.iter().any(|(n, _, _)| n == *k));
    let given: Vec<(&str, Verdict)> = (want.units.iter())
        .filter(|(_, key, _)| *key != "l1" || verdict(key) != Verdict::NotCalibrated)
        .map(|(name, key, _)| (*name, verdict(key)))
        .chain(absent.map(|k| (*k, Verdict::NotCalibrated)))
        .collect();
    let passed = given.iter().filter(|(_, v)| *v == Verdict::Pass).count();
    let flagged: Vec<&str> = (want.units.iter())
        .filter(|(_, key, _)| f.units.iter().any(|u| u.key == *key && u.peak_unconfirmed))
        .map(|(name, _, _)| *name)
        .filter(|name| given.contains(&(*name, Verdict::Pass)))
        .collect();
    let validated = match record::unconfirmed(&flagged) {
        Some(q) => format!("validated, {q}"),
        None => "validated".to_string(),
    };
    let status = match (f.quick, passed) {
        (false, n) if n == given.len() => validated.as_str(),
        (false, 1..) => "partial",
        _ => "unvalidated",
    };
    let mut parts = vec![format!("Calibration: {status}")];
    for (word, text) in [
        (Verdict::Pass, "pass"),
        (Verdict::Fail, "fail"),
        (Verdict::Inconclusive, "inconclusive"),
        (Verdict::NotCalibrated, "not calibrated"),
    ] {
        let named: Vec<&str> = (given.iter())
            .filter(|(_, v)| *v == word)
            .map(|(n, _)| *n)
            .collect();
        if !named.is_empty() {
            parts.push(format!("{text}: {}", named.join(", ")));
        }
    }
    let quick = if f.quick { ", quick" } else { "" };
    parts.push(format!("record: {file}{quick}"));
    Found {
        note: parts.join("; "),
        label: status.into(),
        record: Some(file.into()),
        method: f.method,
    }
}

#[cfg(test)]
mod tests;
