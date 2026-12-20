//! Apple's published memory bandwidth per chip, as data: `chips.json`, embedded in the
//! binary, replaceable by the cache `diescope setup` fills or by `run --peaks FILE`.
//! A chip with no row gets no memory unit, never a guessed figure.

use anyhow::{bail, Context, Result};
use serde::Deserialize;
use std::path::Path;
use std::sync::OnceLock;

const EMBEDDED: &str = include_str!("apple/chips.json");

/// The file's schema number this binary reads.
const SCHEMA: u64 = 1;

/// One published figure: the chip as the Mac reports it, the GPU core count and memory
/// size it applies to (`None`: every one), Apple's GB/s, and where and when it was read.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Row {
    pub(crate) chip: String,
    #[serde(deserialize_with = "key_or_null")]
    pub(crate) cores: Option<u32>,
    #[serde(deserialize_with = "key_or_null")]
    pub(crate) memory_gb: Option<u32>,
    pub(crate) gbs: f64,
    pub(crate) source: String,
    pub(crate) date: String,
}

/// A key that must be present: null says "every one" on purpose, absent says nothing.
fn key_or_null<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<u32>, D::Error> {
    Option::deserialize(d)
}

/// A chip where FP16 is checked on known work, with the run that showed it.
#[derive(Debug, Deserialize)]
pub(crate) struct Fp16 {
    pub(crate) family: String,
    pub(crate) chip: String,
    pub(crate) key: String,
    pub(crate) evidence: String,
}

#[derive(Debug, Deserialize)]
pub(crate) struct Table {
    schema: u64,
    pub(crate) version: String,
    #[serde(default)]
    pub(crate) fp16_checked: Vec<Fp16>,
    pub(crate) rows: Vec<Row>,
    /// Where `pick` got the table: "embedded", "cache" or "override".
    #[serde(skip)]
    pub(crate) origin: &'static str,
}

/// Whether an `https` URL's host is apple.com or one of its subdomains. The host is what
/// follows the scheme up to the first `/`, `?` or `#`; userinfo, a port, a backslash or
/// any character a hostname lacks refuses it.
fn apple_host(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    let plain = host
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
    let labels = host.split('.').all(|l| !l.is_empty());
    plain && labels && (host == "apple.com" || host.ends_with(".apple.com"))
}

/// Whether one machine could match both rows.
fn overlap(a: &Row, b: &Row) -> bool {
    let fits = |x: Option<u32>, y: Option<u32>| x.is_none() || y.is_none() || x == y;
    a.chip == b.chip && fits(a.cores, b.cores) && fits(a.memory_gb, b.memory_gb)
}

fn specific(r: &Row) -> u8 {
    r.cores.is_some() as u8 + r.memory_gb.is_some() as u8
}

/// Reads and checks a table's text.
pub(crate) fn parse(text: &str) -> Result<Table> {
    let t: Table = serde_json::from_str(text).context("not a chip table")?;
    if t.schema != SCHEMA {
        bail!("schema is {}, not {SCHEMA}", t.schema);
    }
    if t.version.is_empty() || t.rows.is_empty() {
        bail!("no version or no rows");
    }
    for (i, r) in t.rows.iter().enumerate() {
        let who = format!("row {i} ({})", r.chip);
        if !(r.gbs.is_finite() && r.gbs > 0.0) {
            bail!("{who} has no positive gbs");
        }
        if !apple_host(&r.source) || r.date.is_empty() {
            bail!("{who} has no apple.com https source or no date");
        }
        let same = |o: &Row| (&o.chip, o.cores, o.memory_gb) == (&r.chip, r.cores, r.memory_gb);
        if t.rows[..i].iter().any(same) {
            bail!("{who} repeats an earlier row");
        }
        let clash = |o: &&Row| specific(o) == specific(r) && overlap(o, r);
        if t.rows[..i].iter().find(clash).is_some() {
            bail!("{who} overlaps an earlier row of the same specificity");
        }
    }
    Ok(t)
}

impl Table {
    /// The row for a chip with `cores` GPU cores and `memory_gb` of memory: the most
    /// specific one that applies.
    pub(crate) fn lookup(
        &self,
        chip: Option<&str>,
        cores: Option<u32>,
        memory_gb: Option<u32>,
    ) -> Option<&Row> {
        let fits = |want: Option<u32>, have: Option<u32>| want.is_none() || want == have;
        self.rows
            .iter()
            .filter(|r| Some(r.chip.as_str()) == chip)
            .filter(|r| fits(r.cores, cores) && fits(r.memory_gb, memory_gb))
            .max_by_key(|r| specific(r))
    }

    /// The one notes line for a chip with no row: what is missing and the two fixes.
    pub(crate) fn missing_note(
        &self,
        chip: &str,
        cores: Option<u32>,
        memory_gb: Option<u32>,
    ) -> String {
        let with = |n: Option<u32>, unit: &str| n.map_or(String::new(), |n| format!(", {n}{unit}"));
        format!(
            "External memory isn't measured: Apple's published memory bandwidth for {chip}{}{} \
             isn't in the chip data (version {}). Run `diescope setup` to fetch newer chip \
             data, or pass `--peaks FILE`.",
            with(cores, "-core GPU"),
            with(memory_gb, " GB"),
            self.version
        )
    }
}

fn embedded_copy() -> Table {
    Table {
        origin: "embedded",
        ..parse(EMBEDDED).expect("chips.json is valid")
    }
}

fn embedded() -> &'static Table {
    static T: OnceLock<Table> = OnceLock::new();
    T.get_or_init(embedded_copy)
}

/// The table `run` reads: `--peaks FILE` if given (an error names the path), else the
/// cache file if it parses and is no older than the embedded table, else the embedded one.
pub(crate) fn pick(file: Option<&Path>, cache: Option<&Path>) -> Result<Table> {
    if let Some(p) = file {
        let text = std::fs::read_to_string(p)
            .with_context(|| format!("couldn't read --peaks file {}", p.display()))?;
        let t = parse(&text).with_context(|| format!("--peaks file {}", p.display()))?;
        return Ok(Table {
            origin: "override",
            ..t
        });
    }
    let cached = cache
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| parse(&t).ok())
        .map(|t| Table {
            origin: "cache",
            ..t
        })
        .filter(|t| t.version >= embedded().version);
    Ok(cached.unwrap_or_else(embedded_copy))
}

static ACTIVE: OnceLock<Table> = OnceLock::new();
static MEMORY_GB: OnceLock<u32> = OnceLock::new();

/// Sets the table this run reads; `run` calls it once, before the GPU opens.
pub(crate) fn activate(t: Table) {
    let _ = ACTIVE.set(t);
}

/// This Mac's memory in GB, rounded up from `hw.memsize`; an unread size is an error,
/// since a row may be keyed by it.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn memory_gb(memsize: Option<u64>) -> Result<u32> {
    let bytes = memsize.context("couldn't read hw.memsize, the Mac's memory size")?;
    Ok(bytes.div_ceil(1 << 30) as u32)
}

/// Sets this Mac's memory in GB.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn set_memory(gb: u32) {
    let _ = MEMORY_GB.set(gb);
}

/// The table in use and this Mac's memory: `run`'s pick, else the embedded table.
pub(crate) fn current() -> (&'static Table, Option<u32>) {
    (
        ACTIVE.get().unwrap_or_else(|| embedded()),
        MEMORY_GB.get().copied(),
    )
}

/// A table that lists no chip a test uses, with M1 Ultra's FP16 check: layouts built on
/// it hold the compute unit alone.
#[cfg(test)]
pub(crate) fn without_memory_rows() -> Table {
    parse(
        r#"{"schema":1,"version":"t","fp16_checked":[{"family":"G13X","chip":"Apple M1 Ultra",
        "key":"xctrace:m1-ultra","evidence":"test"}],"rows":[{"chip":"Apple M0","cores":null,
        "memory_gb":null,"gbs":1,"source":"https://apple.com","date":"t"}]}"#,
    )
    .unwrap()
}

#[cfg(test)]
mod tests;
