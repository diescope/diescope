#![allow(dead_code)]
use anyhow::{bail, Context, Result};
use serde::Deserialize;
use std::collections::HashSet;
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
    let mut seen = HashSet::new();
    let key = |r: &Row| (r.chip.clone(), r.cores, r.memory_gb);
    if let Some(r) = t.rows.iter().find(|r| !seen.insert(key(r))) {
        bail!("row repeats an earlier row: {:?}", key(r));
    }
    Ok(t)
}

pub(crate) fn embedded() -> &'static Table {
    static T: OnceLock<Table> = OnceLock::new();
    T.get_or_init(|| parse(include_str!("apple/chips.json")).expect("chips.json is valid"))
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
