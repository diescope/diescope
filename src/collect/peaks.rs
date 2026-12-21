#![allow(dead_code)]
use anyhow::{anyhow, bail, Context, Result};
use serde::Deserialize;
use std::collections::HashSet;
use std::path::Path;
use std::sync::OnceLock;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Row {
    chip: String,
    cores: Option<u32>,
    memory_gb: Option<u32>,
    pub(crate) gbs: f64,
    source: String,
    date: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Fp16 {
    pub(crate) family: String,
    pub(crate) chip: String,
    pub(crate) key: String,
    evidence: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Table {
    schema: u64,
    version: String,
    pub(crate) fp16_checked: Vec<Fp16>,
    rows: Vec<Row>,
}

pub(crate) fn parse(text: &str) -> Result<Table> {
    let t: Table = serde_json::from_str(text).context("not a chip table")?;
    if t.schema != 1 {
        bail!("schema {} is not 1", t.schema);
    }
    let mut seen = HashSet::new();
    let key = |r: &Row| (r.chip.clone(), r.cores, r.memory_gb);
    if let Some(r) = t.rows.iter().find(|r| !seen.insert(key(r))) {
        bail!("row repeats an earlier row: {:?}", key(r));
    }
    Ok(t)
}

const EMBEDDED: &str = include_str!("apple/chips.json");
static ACTIVE: OnceLock<Table> = OnceLock::new();

pub(crate) fn embedded() -> &'static Table {
    ACTIVE.get_or_init(|| parse(EMBEDDED).expect("chips.json is valid"))
}

pub(crate) fn activate(table: Table) {
    let _ = ACTIVE.set(table);
}

pub(crate) fn pick(over: Option<&Path>, cache: Option<&Path>) -> Result<Table> {
    if let Some(path) = over {
        let read = std::fs::read_to_string(path).map_err(anyhow::Error::from);
        let table = read.and_then(|text| parse(&text));
        return table.map_err(|e| anyhow!("--peaks file {}: {e:#}", path.display()));
    }
    let built_in = parse(EMBEDDED)?;
    let cached = cache.and_then(|p| std::fs::read_to_string(p).ok());
    let newer = |t: &Table| t.version >= built_in.version;
    Ok(cached
        .and_then(|t| parse(&t).ok())
        .filter(newer)
        .unwrap_or(built_in))
}

impl Table {
    pub fn lookup(&self, chip: Option<&str>, n: Option<u32>, gb: Option<u32>) -> Option<&Row> {
        let fits = |want: Option<u32>, have| want.is_none() || want == have;
        let on_chip = self.rows.iter().filter(|r| Some(&*r.chip) == chip);
        let fit = on_chip.filter(|r| fits(r.cores, n) && fits(r.memory_gb, gb));
        fit.max_by_key(|r| r.cores.is_some() as u8 + r.memory_gb.is_some() as u8)
    }

    pub(crate) fn missing_note(&self, chip: &str) -> String {
        format!(
            "External memory isn't measured: Apple's published memory bandwidth for {chip} \
             isn't in the chip data (version {}). Run `diescope setup` to fetch newer chip \
             data, or pass `--peaks FILE`.",
            self.version
        )
    }
}

#[cfg(test)]
mod tests;
