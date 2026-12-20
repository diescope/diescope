use super::plist;
use anyhow::{bail, Context, Result};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::BufRead;

const ROW_MAX: usize = 1 << 16;
pub(super) const ARENA_MAX: usize = 256 << 20;
// Spans are u32 offsets into the text, so what's held stays under 4 GiB.
const _: () = assert!(ARENA_MAX < u32::MAX as usize);
const SPAN_BYTES: usize = 8;
// A row this far from an open sample is a reused index: counted, not grouped.
const SAMPLE_SPAN_NS: u64 = 1_000_000_000;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Kind {
    Percentage,
    Value,
    Other,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Counter {
    pub(crate) id: u32,
    pub(crate) name: String,
    pub(crate) kind: Kind,
    pub(crate) rings: u32,
    pub(crate) weighted: bool,
}

struct Cache {
    text: String,
    spans: Vec<(u32, u32)>,
    stray: HashMap<u64, (u32, u32)>,
    missed: u64,
    limit: usize,
    full: bool,
}

impl Cache {
    fn new() -> Self {
        Cache {
            text: String::new(),
            spans: Vec::new(),
            stray: HashMap::new(),
            missed: 0,
            limit: ARENA_MAX,
            full: false,
        }
    }

    fn held(&self, text: usize, spans: usize, stray: usize) -> usize {
        text + SPAN_BYTES * (spans + stray)
    }

    fn put(&mut self, id: u64, value: &str) -> Result<()> {
        if self.get(id).is_some() {
            bail!("the export defines id={id} twice");
        }
        let slot = usize::try_from(id)
            .ok()
            .filter(|&i| i < self.spans.len() + (1 << 16));
        let (spans, stray) = match slot {
            Some(i) => (self.spans.len().max(i + 1), self.stray.len()),
            None => (self.spans.len(), self.stray.len() + 1),
        };
        if self.held(self.text.len() + value.len(), spans, stray) > self.limit {
            self.full = true;
            bail!(
                "the export holds more than {} MiB of distinct values",
                self.limit >> 20
            );
        }
        let span = (self.text.len() as u32, value.len() as u32);
        self.text.push_str(value);
        match slot {
            Some(i) => {
                if i >= self.spans.len() {
                    self.spans.resize(i + 1, (u32::MAX, 0));
                }
                self.spans[i] = span;
            }
            None => {
                self.stray.insert(id, span);
            }
        }
        Ok(())
    }

    fn get(&self, id: u64) -> Option<&str> {
        let (at, len) = usize::try_from(id)
            .ok()
            .and_then(|i| self.spans.get(i).copied())
            .filter(|&(at, _)| at != u32::MAX)
            .or_else(|| self.stray.get(&id).copied())?;
        self.text.get(at as usize..(at + len) as usize)
    }
}

pub(crate) struct Rows<R> {
    input: R,
    buf: Vec<u8>,
    pos: usize,
    read: u64,
    cache: Cache,
}

impl<R: BufRead> Rows<R> {
    pub(crate) fn new(input: R) -> Self {
        Rows {
            input,
            buf: Vec::new(),
            pos: 0,
            read: 0,
            cache: Cache::new(),
        }
    }

    /// The rows still unread, counted without parsing them.
    fn rows_unread(&mut self) -> Result<u64> {
        let mut n = 0;
        let mut window = self.buf[self.pos..].to_vec();
        loop {
            let mut at = 0;
            while let Some(i) = find(&window[at..], b"<row>") {
                n += 1;
                at += i + b"<row>".len();
            }
            window.drain(..window.len().saturating_sub(4).max(at));
            let chunk = self.input.fill_buf()?;
            if chunk.is_empty() {
                return Ok(n);
            }
            window.extend_from_slice(chunk);
            let len = chunk.len();
            self.input.consume(len);
        }
    }

    pub(super) fn next_row(&mut self) -> Result<Option<Vec<Option<String>>>> {
        loop {
            let unread = &self.buf[self.pos..];
            match find(unread, b"<row>") {
                Some(start) => {
                    let body = start + b"<row>".len();
                    if let Some(len) = find(&unread[body..], b"</row>") {
                        if body + len + b"</row>".len() - start > ROW_MAX {
                            bail!("a row runs past {ROW_MAX} bytes");
                        }
                        let row = std::str::from_utf8(&unread[body..body + len])
                            .context("a row isn't UTF-8")?
                            .to_string();
                        self.pos += body + len + b"</row>".len();
                        self.read += 1;
                        return cells(&row, &mut self.cache).map(Some);
                    }
                    if unread.len() - start > ROW_MAX {
                        bail!("a row runs past {ROW_MAX} bytes");
                    }
                    self.pos += start;
                }
                None => self.pos = self.buf.len().saturating_sub(4).max(self.pos),
            }
            if self.pos > self.buf.len() / 2 {
                self.buf.drain(..self.pos);
                self.pos = 0;
            }
            let chunk = self.input.fill_buf()?;
            if chunk.is_empty() {
                let tail = &self.buf[self.pos..];
                let cut = (1..=b"<row>".len()).any(|n| tail.ends_with(&b"<row>"[..n]));
                if cut || find(tail, b"<row>").is_some() {
                    bail!("the export ends inside row {}", self.read + 1);
                }
                return Ok(None);
            }
            let n = chunk.len().min(ROW_MAX);
            self.buf.extend_from_slice(&chunk[..n]);
            self.input.consume(n);
        }
    }
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

fn tag_end(s: &str, from: usize) -> Option<usize> {
    let mut quote = None;
    for (i, ch) in s[from..].char_indices() {
        match (quote, ch) {
            (None, '"' | '\'') => quote = Some(ch),
            (Some(q), c) if c == q => quote = None,
            (None, '>') => return Some(from + i),
            _ => {}
        }
    }
    None
}

fn cells(row: &str, cache: &mut Cache) -> Result<Vec<Option<String>>> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(open) = row[at..].find('<').map(|i| at + i) {
        let close = tag_end(row, open).context("an unclosed tag in a row")?;
        let head = &row[open + 1..close];
        let id = attr(head, "id")
            .map(|v| v.parse::<u64>().context("a bad id"))
            .transpose()?;
        if let Some(head) = head.strip_suffix('/') {
            let cell = match attr(head, "ref") {
                Some(r) => {
                    let got = cache
                        .get(r.parse::<u64>().context("a bad ref")?)
                        .map(str::to_string);
                    cache.missed += u64::from(got.is_none());
                    got
                }
                None => id.map(|_| String::new()),
            };
            if let (Some(id), Some(text)) = (id, &cell) {
                cache.put(id, text)?;
            }
            out.push(cell);
            at = close + 1;
            continue;
        }
        let tag = head.split_whitespace().next().unwrap_or("");
        // xctrace escapes '<' in text, so a value's text runs to the next tag.
        let end_tag = format!("</{tag}>");
        let end = row[close..]
            .find('<')
            .map(|i| close + i)
            .filter(|&e| row[e..].starts_with(&end_tag))
            .with_context(|| format!("no {end_tag} after a value"))?;
        let text = plist::unescape(&row[close + 1..end])?;
        if let Some(id) = id {
            cache.put(id, &text)?;
        }
        out.push(Some(text));
        at = end + end_tag.len();
    }
    Ok(out)
}

fn attr<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    for q in ['"', '\''] {
        let key = format!(" {name}={q}");
        if let Some(at) = head.find(&key) {
            return head[at + key.len()..].split(q).next();
        }
    }
    None
}

pub(crate) fn counters(input: impl BufRead) -> Result<Vec<Counter>> {
    let mut rows = Rows::new(input);
    let mut table = Vec::new();
    while let Some(c) = rows.next_row()? {
        table.push(c);
    }
    let width = table.iter().map(Vec::len).max().unwrap_or(0);
    let mut out = Vec::new();
    for c in &table {
        let text = |i: usize| c.get(i).and_then(|x| x.as_deref());
        let (Some(id), Some(name)) = (text(1), text(2)) else {
            bail!("a counter info row without an id and a name");
        };
        let id: u32 = id.parse().context("a bad counter id")?;
        // Older exports (xctrace 16) lack these columns: one ring each.
        let kind = if width <= 7 {
            Kind::Other
        } else {
            kind_of(id, text(7))?
        };
        let rings = if width <= 8 {
            1
        } else {
            text(8)
                .and_then(|r| r.parse().ok())
                .filter(|&r| r > 0)
                .with_context(|| format!("counter {id} has no usable ring buffer count"))?
        };
        let weighted = match (width <= 9, text(9)) {
            (true, _) => false,
            (false, Some("1")) => true,
            (false, Some("0")) => false,
            _ => bail!("counter {id} has an unreadable weighted-accumulation flag"),
        };
        out.push(Counter {
            id,
            name: name.to_string(),
            kind,
            rings,
            weighted,
        });
    }
    if out.is_empty() {
        bail!("the export holds no counters");
    }
    unique(&out)?;
    Ok(out)
}

/// A counter's kind from its recorded type. `Other` is a type the table names and these
/// readers don't combine; a type that isn't there is an error, since the kind sets how
/// its rings combine.
pub(super) fn kind_of(id: u32, recorded: Option<&str>) -> Result<Kind> {
    match recorded {
        Some("Percentage") => Ok(Kind::Percentage),
        Some("Value") => Ok(Kind::Value),
        Some(other) if !other.is_empty() => Ok(Kind::Other),
        _ => bail!("counter {id} has no readable type"),
    }
}

/// Refuses a counter table that defines an id twice, naming it.
pub(super) fn unique(table: &[Counter]) -> Result<()> {
    let mut ids = HashSet::new();
    for c in table {
        if !ids.insert(c.id) {
            bail!("counter id {} is defined twice", c.id);
        }
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Bin {
    pub(crate) start_ns: u64,
    pub(crate) counter: u32,
    pub(crate) mean: f64,
    pub(crate) samples: u64,
    pub(crate) incomplete: u64,
    pub(crate) rows: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Binned {
    pub(crate) bins: Vec<Bin>,
    pub(crate) skipped_rows: u64,
    pub(crate) duplicate_rows: u64,
    pub(crate) bad_ring_rows: u64,
    pub(crate) reused_index_rows: u64,
    pub(crate) reused_samples: u64,
    pub(crate) missed_refs: u64,
    /// Where the export was cut for want of arena, and the rows left unread.
    pub(crate) cut_at_ns: Option<u64>,
    pub(crate) rows_left_out: u64,
    /// Rows with a value, by accelerator id, bad or repeated ones included.
    pub(crate) accelerators: BTreeMap<u64, u64>,
}

struct Sample {
    t: u64,
    sum: f64,
    mask: u32,
}

#[derive(Clone)]
pub(super) struct Reading {
    pub(super) t: u64,
    pub(super) id: u32,
    pub(super) v: f64,
    pub(super) accel: u64,
    pub(super) sample: u64,
    pub(super) ring: u32,
}

#[derive(Default)]
struct Finished {
    dense: HashMap<(u32, u64), Vec<u64>>,
    stray: HashSet<SampleKey>,
}

impl Finished {
    fn has(&self, k: &SampleKey) -> bool {
        let bit = usize::try_from(k.2).ok();
        let dense = self.dense.get(&(k.0, k.1)).zip(bit);
        dense.is_some_and(|(v, i)| v.get(i / 64).is_some_and(|w| w >> (i % 64) & 1 == 1))
            || self.stray.contains(k)
    }

    fn put(&mut self, k: SampleKey) {
        let v = self.dense.entry((k.0, k.1)).or_default();
        match usize::try_from(k.2)
            .ok()
            .filter(|&i| i < (v.len() + (1 << 10)) * 64)
        {
            Some(i) => {
                if i / 64 >= v.len() {
                    v.resize(i / 64 + 1, 0);
                }
                v[i / 64] |= 1 << (i % 64);
            }
            None => {
                self.stray.insert(k);
            }
        }
    }
}

/// The most rings a sample's mask holds.
const MAX_RINGS: u32 = 32;

type Acc = BTreeMap<(u64, u32), (f64, u64, u64, u64)>;
type SampleKey = (u32, u64, u64);

pub(super) struct Binner<'a> {
    by_id: HashMap<u32, &'a Counter>,
    interval_ns: u64,
    acc: Acc,
    open: HashMap<SampleKey, Sample>,
    finished: Finished,
    duplicates: u64,
    reused: u64,
    reused_keys: HashSet<SampleKey>,
    bad_rings: u64,
    accelerators: BTreeMap<u64, u64>,
}

impl<'a> Binner<'a> {
    pub(super) fn new(counters: &'a [Counter], interval_ns: u64) -> Result<Self> {
        if interval_ns == 0 {
            bail!("a bin interval of 0");
        }
        if let Some(c) = counters.iter().find(|c| c.rings > MAX_RINGS) {
            bail!(
                "counter {} has {} rings; at most {MAX_RINGS} are read",
                c.id,
                c.rings
            );
        }
        Ok(Binner {
            by_id: counters.iter().map(|c| (c.id, c)).collect(),
            interval_ns,
            acc: BTreeMap::new(),
            open: HashMap::new(),
            finished: Finished::default(),
            duplicates: 0,
            reused: 0,
            reused_keys: HashSet::new(),
            bad_rings: 0,
            accelerators: BTreeMap::new(),
        })
    }

    fn close(&mut self, id: u32, s: &Sample) {
        let k = self.by_id[&id];
        let rings = k.rings;
        let seen = s.mask.count_ones();
        let value = if k.kind == Kind::Value {
            s.sum
        } else {
            s.sum / f64::from(seen)
        };
        let a = self
            .acc
            .entry((s.t / self.interval_ns, id))
            .or_insert((0.0, 0, 0, 0));
        a.0 += value;
        a.1 += 1;
        a.2 += u64::from(seen < rings);
        a.3 += u64::from(seen);
    }

    fn close_all(&mut self) {
        let mut open: Vec<_> = self.open.drain().collect();
        open.sort_unstable_by_key(|(k, _)| *k);
        for (k, s) in open {
            self.close(k.0, &s);
        }
    }

    pub(super) fn add(&mut self, r: Reading) -> Result<()> {
        let Some(counter) = self.by_id.get(&r.id) else {
            bail!("counter {} has no definition in the counter table", r.id);
        };
        let rings = counter.rings;
        *self.accelerators.entry(r.accel).or_default() += 1;
        if self.accelerators.len() > 1 {
            bail!(
                "the capture has {} accelerators ({:?}); the readers bin one",
                self.accelerators.len(),
                self.accelerators.keys().collect::<Vec<_>>()
            );
        }
        if r.ring >= rings {
            self.bad_rings += 1;
            return Ok(());
        }
        let key = (r.id, r.accel, r.sample);
        if self.finished.has(&key) {
            self.duplicates += 1;
            return Ok(());
        }
        let s = self.open.entry(key).or_insert(Sample {
            t: r.t,
            sum: 0.0,
            mask: 0,
        });
        if r.t.abs_diff(s.t) > SAMPLE_SPAN_NS {
            self.reused += 1;
            self.reused_keys.insert(key);
            return Ok(());
        }
        if s.mask & (1 << r.ring) != 0 {
            self.duplicates += 1;
            return Ok(());
        }
        s.t = s.t.min(r.t);
        s.sum += r.v;
        s.mask |= 1 << r.ring;
        if s.mask.count_ones() == rings {
            let done = (self.open.remove(&key)).expect("the sample was opened above");
            self.close(r.id, &done);
            self.finished.put(key);
        }
        Ok(())
    }

    pub(super) fn finish(mut self, skipped_rows: u64, missed_refs: u64) -> Binned {
        self.close_all();
        let interval_ns = self.interval_ns;
        Binned {
            bins: self
                .acc
                .into_iter()
                .map(|((bin, counter), (sum, samples, incomplete, rows))| Bin {
                    start_ns: bin * interval_ns,
                    counter,
                    mean: sum / samples as f64,
                    samples,
                    incomplete,
                    rows,
                })
                .collect(),
            skipped_rows,
            duplicate_rows: self.duplicates,
            bad_ring_rows: self.bad_rings,
            reused_index_rows: self.reused,
            reused_samples: self.reused_keys.len() as u64,
            missed_refs,
            cut_at_ns: None,
            rows_left_out: 0,
            accelerators: self.accelerators,
        }
    }
}

impl Binned {
    /// Every row with a value, whether or not a bin kept it.
    pub(crate) fn value_rows(&self) -> u64 {
        self.accelerators.values().sum::<u64>() + self.skipped_rows
    }
}

pub(crate) fn bins(input: impl BufRead, counters: &[Counter], interval_ns: u64) -> Result<Binned> {
    bins_within(input, counters, interval_ns, ARENA_MAX)
}

pub(super) fn bins_within(
    input: impl BufRead,
    counters: &[Counter],
    interval_ns: u64,
    limit: usize,
) -> Result<Binned> {
    let mut binner = Binner::new(counters, interval_ns)?;
    let mut skipped = 0u64;
    let mut rows = Rows::new(input);
    rows.cache.limit = limit;
    let mut last_t = None;
    let mut cut = None;
    loop {
        let c = match rows.next_row() {
            Ok(Some(c)) => c,
            Ok(None) => break,
            Err(e) => match last_t {
                Some(t) if rows.cache.full => {
                    cut = Some((t, 1 + rows.rows_unread()?));
                    break;
                }
                _ => return Err(e),
            },
        };
        let text = |i: usize| c.get(i).and_then(|x| x.as_deref());
        let value = (|| {
            let t: u64 = text(0)?.parse().ok()?;
            let id: u32 = text(1)?.parse().ok()?;
            let v: f64 = text(2)?.parse().ok().filter(|v: &f64| v.is_finite())?;
            Some((t, id, v))
        })();
        let Some((t, id, v)) = value else {
            skipped += 1;
            continue;
        };
        last_t = Some(t);
        // Older exports (xctrace 16) have no ring columns: a sample per row.
        let (accel, sample, ring) = if c.len() <= 3 {
            (0, rows.read, 0)
        } else {
            let fields = (
                text(3).and_then(|a| a.parse().ok()),
                text(4).and_then(|s| s.parse().ok()),
                text(5),
            );
            let (Some(accel), Some(sample), Some(ring)) = fields else {
                skipped += 1;
                continue;
            };
            (accel, sample, ring.parse().unwrap_or(u32::MAX))
        };
        binner.add(Reading {
            t,
            id,
            v,
            accel,
            sample,
            ring,
        })?;
    }
    let mut binned = binner.finish(skipped, rows.cache.missed);
    if let Some((at, left)) = cut {
        binned.cut_at_ns = Some(at);
        binned.bins.retain(|b| b.start_ns + interval_ns <= at);
        binned.rows_left_out = left;
    }
    Ok(binned)
}

pub(crate) fn start_unix_ns(toc: &str) -> Result<u64> {
    let at = toc
        .find("<start-date>")
        .context("the TOC has no start-date")?
        + "<start-date>".len();
    let text = toc[at..].split('<').next().unwrap_or("");
    parse_date(text).with_context(|| format!("couldn't read the TOC's start-date {text:?}"))
}

fn parse_date(s: &str) -> Option<u64> {
    let b = s.as_bytes();
    let sep = |i: usize, c: u8| b.get(i) == Some(&c);
    if !(sep(4, b'-') && sep(7, b'-') && sep(10, b'T') && sep(13, b':') && sep(16, b':')) {
        return None;
    }
    let num = |a: usize, z: usize| -> Option<i64> {
        let t = s.get(a..z)?;
        t.bytes()
            .all(|c| c.is_ascii_digit())
            .then(|| t.parse().ok())?
    };
    let (y, mo, d) = (num(0, 4)?, num(5, 7)?, num(8, 10)?);
    let (h, mi, sec) = (num(11, 13)?, num(14, 16)?, num(17, 19)?);
    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let month_days = match mo {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    if !(1..=12).contains(&mo) || !(1..=month_days).contains(&d) || h > 23 || mi > 59 || sec > 60 {
        return None;
    }
    let rest = &s[19..];
    let (frac, zone) = match rest.strip_prefix('.') {
        Some(r) => {
            let digits = r.find(|ch: char| !ch.is_ascii_digit()).unwrap_or(r.len());
            (&r[..digits], &r[digits..])
        }
        None => ("", rest),
    };
    if rest.starts_with('.') && frac.is_empty() {
        return None;
    }
    let frac_ns = if frac.is_empty() {
        0
    } else {
        let f = &frac[..frac.len().min(9)];
        f.parse::<i64>().ok()? * 10i64.pow(9 - f.len() as u32)
    };
    let offset_s = match zone.as_bytes() {
        b"" | b"Z" => 0,
        [sign @ (b'+' | b'-'), _, _, b':', _, _] => {
            let (oh, om) = (
                zone[1..3].parse::<i64>().ok()?,
                zone[4..6].parse::<i64>().ok()?,
            );
            if oh > 23 || om > 59 {
                return None;
            }
            (oh * 3600 + om * 60) * if *sign == b'-' { -1 } else { 1 }
        }
        _ => return None,
    };
    // Days from the civil date: Howard Hinnant's algorithm.
    let y = if mo <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (mo + if mo > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era.checked_mul(146_097)?.checked_add(doe - 719_468)?;
    let secs = days
        .checked_mul(86_400)?
        .checked_add(h * 3600 + mi * 60 + sec)?
        .checked_sub(offset_s)?;
    let ns = secs.checked_mul(1_000_000_000)?.checked_add(frac_ns)?;
    u64::try_from(ns).ok()
}

#[cfg(test)]
mod tests;
