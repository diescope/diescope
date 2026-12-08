use super::plist;
use super::xctrace_parse::{kind_of, unique, Binned, Binner, Counter, Reading};
use anyhow::{bail, Context, Result};
use std::io::Read;
use std::path::{Path, PathBuf};

// A bulkstore, inflated, starts with this magic; version 3 is the one read.
const MAGIC: [u8; 4] = [0x0a, 0x0a, 0x34, 0x12];
const VERSION: u32 = 3;
const DATA_START: usize = 4096;
// Row sizes in bytes: a 16 byte header, then the table's columns.
const VALUE_ROW: usize = 44;
const INFO_ROW: usize = 64;
const TIME_ROW: usize = 48;
// A fixed-decimal's zero: raw - (2^63 - 1) is the number times 1e9.
const FIXED_ZERO: u64 = i64::MAX as u64;

pub(super) type Columns = &'static [(&'static str, &'static str)];
// Row offsets assume these exact columns; another order or type is refused.
const VALUE_COLUMNS: Columns = &[
    ("timestamp", "XRRecordedEventTimestampTypeID"),
    ("counter-id", "XRGenericUInt32TypeID"),
    ("value", "XRPrototypeFixedDecimalValueTypeID"),
    ("accelerator-id", "XRPrototypeValueTypeID"),
    ("sample-index", "XRGenericUInt32TypeID"),
    ("ring-buffer-index", "XRGenericUInt32TypeID"),
];
const INFO_COLUMNS: Columns = &[
    ("timestamp", "XRRecordedEventTimestampTypeID"),
    ("counter-id", "XRGenericUInt32TypeID"),
    ("name", "XRGPUCounterNameTypeID"),
    ("max-value", "XRPrototypeValueTypeID"),
    ("accelerator-id", "XRPrototypeValueTypeID"),
    ("description", "XRPrototypeStringTypeID"),
    ("group-index", "XRGenericUInt32TypeID"),
    ("type", "XRPrototypeStringTypeID"),
    ("ring-buffer-count", "XRGenericUInt32TypeID"),
    ("require-weighted-accumulation", "XRBooleanTypeID"),
    ("sample-interval", "XRGenericUInt32TypeID"),
];
const TIME_COLUMNS: Columns = &[
    ("update-time", "XRSampleTimestampTypeID"),
    ("mabs-epoch", "XRMachAbsoluteTimeTypeID"),
    ("mct-epoch", "XRMachContinuousTimeTypeID"),
    ("timebase-info", "XRMachTimebaseInfoTypeID"),
    ("trace-start-time", "XRTimeSinceEpochTypeID"),
];
const SMALL_MAX: u64 = 64 << 20;

fn fixed(raw: u64) -> f64 {
    (i128::from(raw) - i128::from(i64::MAX)) as f64 / 1e9
}

pub(super) fn u32_at(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes(b[i..i + 4].try_into().expect("4 bytes"))
}

pub(super) fn u64_at(b: &[u8], i: usize) -> u64 {
    u64::from_le_bytes(b[i..i + 8].try_into().expect("8 bytes"))
}

fn stores_dir(trace: &Path) -> PathBuf {
    trace.join("corespace/run1/core/stores")
}

fn inflate_small(path: &Path) -> Result<Vec<u8>> {
    let file = std::fs::File::open(path).with_context(|| format!("no {}", path.display()))?;
    let mut out = Vec::new();
    flate2::read::ZlibDecoder::new(file)
        .take(SMALL_MAX + 1)
        .read_to_end(&mut out)
        .with_context(|| format!("{} isn't zlib", path.display()))?;
    if out.len() as u64 > SMALL_MAX {
        bail!("{} is larger than this reads", path.display());
    }
    Ok(out)
}

pub(crate) fn find_stores(trace: &Path, schema: &str, columns: Columns) -> Result<Vec<PathBuf>> {
    let dir = stores_dir(trace);
    let entries = std::fs::read_dir(&dir)
        .with_context(|| format!("the trace has no stores folder at {}", dir.display()))?;
    let want = format!("<schema name=\"{schema}\"");
    let mut found = Vec::new();
    for entry in entries {
        let path = entry
            .with_context(|| format!("reading {}", dir.display()))?
            .path();
        let Some(n) = path
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n.strip_prefix("indexed-store-"))
            .and_then(|n| n.parse::<u32>().ok())
        else {
            continue;
        };
        let text = inflate_small(&path.join("schema.xml"))?;
        let text = String::from_utf8_lossy(&text);
        if !text.contains(&want) {
            continue;
        }
        let got = schema_columns(&text);
        let same = got.len() == columns.len()
            && got
                .iter()
                .zip(columns)
                .all(|((m, t), (em, et))| m == em && t == et);
        if !same {
            bail!(
                "{}: the {schema} store's columns aren't the ones this reads: {got:?} \
                 (expected {columns:?})",
                path.join("schema.xml").display()
            );
        }
        found.push((n, path));
    }
    found.sort();
    Ok(found.into_iter().map(|(_, p)| p).collect())
}

/// The one store of `schema`, or an error naming how many the trace has.
fn one_store(trace: &Path, schema: &str, columns: Columns) -> Result<PathBuf> {
    let mut stores = find_stores(trace, schema, columns)?;
    if stores.len() != 1 {
        bail!(
            "{}: the trace has {} {schema} stores, not one",
            trace.display(),
            stores.len()
        );
    }
    Ok(stores.remove(0))
}

fn schema_columns(xml: &str) -> Vec<(String, String)> {
    let attr = |tag: &str, name: &str| -> Option<String> {
        let key = format!(" {name}=\"");
        let at = tag.find(&key)? + key.len();
        tag[at..].split('"').next().map(str::to_string)
    };
    xml.split("<column ")
        .skip(1)
        .filter_map(|rest| {
            let tag = format!(" {}", rest.split('>').next()?);
            Some((attr(&tag, "mnemonic")?, attr(&tag, "engineeringType")?))
        })
        .collect()
}

pub(super) fn rows(
    store: &Path,
    row: usize,
    mut each: impl FnMut(&[u8]) -> Result<()>,
) -> Result<()> {
    let path = store.join("bulkstore");
    let file = std::fs::File::open(&path).with_context(|| format!("no {}", path.display()))?;
    let mut input =
        flate2::read::ZlibDecoder::new(std::io::BufReader::with_capacity(1 << 20, file));
    let mut header = [0u8; DATA_START];
    input
        .read_exact(&mut header)
        .with_context(|| format!("{} is shorter than a store's header", path.display()))?;
    if header[..4] != MAGIC {
        bail!("{} doesn't start as a store does", path.display());
    }
    let (version, start, size) = (u32_at(&header, 4), u32_at(&header, 12), u32_at(&header, 16));
    if version != VERSION || start as usize != DATA_START || size as usize != row {
        bail!(
            "{} isn't the layout this reads (version {version}, rows from {start}, {size} \
             bytes each; expected {VERSION}, {DATA_START}, {row})",
            path.display()
        );
    }
    let mut buf = vec![0u8; row * 4096];
    let mut filled = 0usize;
    loop {
        let n = input
            .read(&mut buf[filled..])
            .with_context(|| format!("{} couldn't be inflated", path.display()))?;
        if n == 0 {
            break;
        }
        filled += n;
        let whole = filled / row * row;
        for r in buf[..whole].chunks_exact(row) {
            if r.iter().any(|&b| b != 0) {
                each(r).with_context(|| path.display().to_string())?;
            }
        }
        buf.copy_within(whole..filled, 0);
        filled -= whole;
    }
    if filled != 0 {
        bail!("{} ends inside a row ({filled} bytes over)", path.display());
    }
    Ok(())
}

pub(super) fn strings(trace: &Path) -> Result<Vec<String>> {
    let path = trace.join("corespace/run1/core/uniquing/strings");
    let at = path.display();
    let text = String::from_utf8(inflate_small(&path)?)
        .with_context(|| format!("{at}: the strings aren't UTF-8"))?;
    let parsed =
        plist::parse(&text).with_context(|| format!("{at}: the strings aren't a plist"))?;
    let plist::Value::Array(items) = parsed else {
        bail!("{at}: the strings plist isn't an array");
    };
    items
        .into_iter()
        .map(|v| match v {
            plist::Value::String(s) => Ok(s),
            other => bail!("{at}: a string table entry isn't a string: {other:?}"),
        })
        .collect()
}

pub(crate) fn counters(trace: &Path) -> Result<Vec<Counter>> {
    let stores = find_stores(trace, "gpu-counter-info", INFO_COLUMNS)?;
    if stores.is_empty() {
        bail!(
            "{}: the trace has no gpu-counter-info store",
            trace.display()
        );
    }
    let names = strings(trace)?;
    let name = |i: u32, field: &str| -> Result<&str> {
        names.get(i as usize).map(String::as_str).with_context(|| {
            format!(
                "the {field} column holds string {i}, past the table's {}",
                names.len()
            )
        })
    };
    let mut out = Vec::new();
    for store in &stores {
        rows(store, INFO_ROW, |r| {
            let id = u32_at(r, 16);
            let kind = kind_of(id, Some(name(u32_at(r, 48), "type")?))?;
            let rings = match u32_at(r, 52) {
                0 => bail!("counter {id} has no ring buffer count"),
                n => n,
            };
            let weighted = match u32_at(r, 56) {
                0 => false,
                1 => true,
                _ => bail!("counter {id} has an unreadable weighted-accumulation flag"),
            };
            out.push(Counter {
                id,
                name: name(u32_at(r, 20), "name")?.to_string(),
                kind,
                rings,
                weighted,
            });
            Ok(())
        })?;
    }
    if out.is_empty() {
        bail!(
            "{}: the trace's gpu-counter-info stores hold no counters",
            trace.display()
        );
    }
    unique(&out).with_context(|| trace.display().to_string())?;
    Ok(out)
}

pub(crate) fn start_unix_ns(trace: &Path) -> Result<u64> {
    let store = &one_store(trace, "time-info", TIME_COLUMNS)?;
    let mut starts = Vec::new();
    rows(store, TIME_ROW, |r| {
        // The trace start is the row's last u64, at byte 40.
        starts.push(u64_at(r, 40));
        Ok(())
    })?;
    let [raw] = starts.as_slice() else {
        bail!(
            "{}: time-info has {} rows, not one",
            store.display(),
            starts.len()
        );
    };
    // The start is a fixed-decimal of Unix seconds, so ns on the Unix clock.
    let ns = i128::from(*raw) - i128::from(i64::MAX);
    if !(0..4_000_000_000_000_000_000).contains(&ns) {
        bail!(
            "{}: time-info's trace start, {} s, isn't a Unix time",
            store.display(),
            fixed(*raw)
        );
    }
    Ok(ns as u64)
}

pub(crate) fn value_store_bytes(trace: &Path) -> Result<u64> {
    let store = one_store(trace, "gpu-counter-value", VALUE_COLUMNS)?;
    let path = store.join("bulkstore");
    let meta = std::fs::metadata(&path).with_context(|| format!("no {}", path.display()))?;
    Ok(meta.len())
}

pub(crate) fn bins(trace: &Path, counters: &[Counter], interval_ns: u64) -> Result<Binned> {
    let store = &one_store(trace, "gpu-counter-value", VALUE_COLUMNS)?;
    let mut binner = Binner::new(counters, interval_ns)
        .with_context(|| store.join("bulkstore").display().to_string())?;
    rows(store, VALUE_ROW, |r| {
        binner.add(Reading {
            t: u64_at(r, 0),
            id: u32_at(r, 16),
            v: fixed(u64_at(r, 20)),
            accel: u64_at(r, 28),
            sample: u64::from(u32_at(r, 36)),
            ring: u32_at(r, 40),
        })
    })?;
    Ok(binner.finish(0, 0))
}

#[cfg(test)]
mod tests;
