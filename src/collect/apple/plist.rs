//! Reads and writes XML property lists, as `plutil -convert xml1` writes them, enough to
//! edit an Instruments template: dictionaries, arrays, keys, strings, integers,
//! reals and booleans. Anything else (data, dates) is an error, not a silent loss.

use anyhow::{bail, Context, Result};
use std::fmt::Write as _;

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Value {
    /// Entries in file order; keys can repeat in principle, and order is kept on write.
    Dict(Vec<(String, Value)>),
    Array(Vec<Value>),
    String(String),
    /// Wide enough for the unsigned 64-bit values Instruments writes.
    Integer(i128),
    /// Kept as written, so a write doesn't change its digits.
    Real(String),
    Bool(bool),
}

impl Value {
    /// The entry under `key`, for a dictionary.
    pub(crate) fn get(&self, key: &str) -> Option<&Value> {
        match self {
            Value::Dict(d) => d.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    pub(crate) fn get_mut(&mut self, key: &str) -> Option<&mut Value> {
        match self {
            Value::Dict(d) => d.iter_mut().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }
}

/// The deepest nesting accepted. Instruments' templates nest a few levels; this keeps a
/// malformed file from exhausting the stack.
const DEPTH_MAX: usize = 64;

/// Parses an XML property list.
pub(crate) fn parse(xml: &str) -> Result<Value> {
    let start = xml.find("<plist").context("no <plist> element")?;
    let body = xml[start..].find('>').context("an unclosed <plist>")? + start + 1;
    let mut p = Parser {
        s: xml,
        at: body,
        depth: 0,
    };
    let v = p.value()?;
    p.skip_space();
    if !p.rest().starts_with("</plist>") {
        bail!("more than one value in the plist, or no </plist>");
    }
    Ok(v)
}

struct Parser<'a> {
    s: &'a str,
    at: usize,
    depth: usize,
}

impl Parser<'_> {
    fn rest(&self) -> &str {
        &self.s[self.at..]
    }

    fn skip_space(&mut self) {
        let skipped = self.rest().len() - self.rest().trim_start().len();
        self.at += skipped;
    }

    /// The next tag's name and whether it closes itself, consuming it.
    fn open_tag(&mut self) -> Result<(String, bool)> {
        self.skip_space();
        if !self.rest().starts_with('<') {
            bail!("expected a tag at byte {}", self.at);
        }
        let end = self.rest().find('>').context("an unclosed tag")?;
        let inner = &self.rest()[1..end];
        let (name, empty) = match inner.strip_suffix('/') {
            Some(n) => (n.trim().to_string(), true),
            None => (inner.trim().to_string(), false),
        };
        self.at += end + 1;
        Ok((name, empty))
    }

    /// Text up to `</name>`, consuming the end tag.
    fn text_until(&mut self, name: &str) -> Result<String> {
        let end_tag = format!("</{name}>");
        let end = self
            .rest()
            .find(&end_tag)
            .with_context(|| format!("no {end_tag}"))?;
        let text = unescape(&self.rest()[..end])?;
        self.at += end + end_tag.len();
        Ok(text)
    }

    fn value(&mut self) -> Result<Value> {
        self.depth += 1;
        if self.depth > DEPTH_MAX {
            bail!("the plist nests deeper than {DEPTH_MAX} levels");
        }
        let v = self.value_inner();
        self.depth -= 1;
        v
    }

    fn value_inner(&mut self) -> Result<Value> {
        let (name, empty) = self.open_tag()?;
        Ok(match (name.as_str(), empty) {
            ("dict", true) => Value::Dict(Vec::new()),
            ("dict", false) => {
                let mut entries = Vec::new();
                loop {
                    self.skip_space();
                    if self.rest().starts_with("</dict>") {
                        self.at += "</dict>".len();
                        break;
                    }
                    let (k, k_empty) = self.open_tag()?;
                    if k != "key" {
                        bail!("a dict entry starts with <{k}>, not <key>");
                    }
                    let key = if k_empty {
                        String::new()
                    } else {
                        self.text_until("key")?
                    };
                    entries.push((key, self.value()?));
                }
                Value::Dict(entries)
            }
            ("array", true) => Value::Array(Vec::new()),
            ("array", false) => {
                let mut items = Vec::new();
                loop {
                    self.skip_space();
                    if self.rest().starts_with("</array>") {
                        self.at += "</array>".len();
                        break;
                    }
                    items.push(self.value()?);
                }
                Value::Array(items)
            }
            ("string", true) => Value::String(String::new()),
            ("string", false) => Value::String(self.text_until("string")?),
            ("integer", false) => {
                let t = self.text_until("integer")?;
                Value::Integer(
                    t.trim()
                        .parse()
                        .with_context(|| format!("a bad integer {t:?}"))?,
                )
            }
            ("real", false) => Value::Real(self.text_until("real")?.trim().to_string()),
            ("true", true) => Value::Bool(true),
            ("false", true) => Value::Bool(false),
            (other, _) => bail!("<{other}> isn't a plist value this reads"),
        })
    }
}

pub(super) fn unescape(s: &str) -> Result<String> {
    if !s.contains('&') {
        return Ok(s.to_string());
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let semi = rest[amp..].find(';').context("an unterminated entity")? + amp;
        let name = &rest[amp + 1..semi];
        let ch = match name {
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            "amp" => '&',
            _ => {
                let code = match name.strip_prefix("#x").or_else(|| name.strip_prefix("#X")) {
                    Some(hex) => u32::from_str_radix(hex, 16).ok(),
                    None => name.strip_prefix('#').and_then(|d| d.parse().ok()),
                };
                // NUL isn't allowed in XML text.
                code.filter(|&c| c != 0)
                    .and_then(char::from_u32)
                    .with_context(|| format!("an unknown entity &{name};"))?
            }
        };
        out.push(ch);
        rest = &rest[semi + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// Writes `v` as an XML property list, as plutil lays it out.
pub(crate) fn write(v: &Value) -> String {
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD \
         PLIST 1.0/\
         /EN\" \"http:/\
         /www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n",
    );
    write_value(v, 0, &mut out);
    out.push_str("</plist>\n");
    out
}

fn write_value(v: &Value, depth: usize, out: &mut String) {
    let pad = "\t".repeat(depth);
    match v {
        Value::Dict(d) if d.is_empty() => {
            let _ = writeln!(out, "{pad}<dict/>");
        }
        Value::Dict(d) => {
            let _ = writeln!(out, "{pad}<dict>");
            for (k, v) in d {
                let _ = writeln!(out, "{pad}\t<key>{}</key>", escape(k));
                write_value(v, depth + 1, out);
            }
            let _ = writeln!(out, "{pad}</dict>");
        }
        Value::Array(a) if a.is_empty() => {
            let _ = writeln!(out, "{pad}<array/>");
        }
        Value::Array(a) => {
            let _ = writeln!(out, "{pad}<array>");
            for v in a {
                write_value(v, depth + 1, out);
            }
            let _ = writeln!(out, "{pad}</array>");
        }
        Value::String(s) => {
            let _ = writeln!(out, "{pad}<string>{}</string>", escape(s));
        }
        Value::Integer(i) => {
            let _ = writeln!(out, "{pad}<integer>{i}</integer>");
        }
        Value::Real(r) => {
            let _ = writeln!(out, "{pad}<real>{r}</real>");
        }
        Value::Bool(true) => {
            let _ = writeln!(out, "{pad}<true/>");
        }
        Value::Bool(false) => {
            let _ = writeln!(out, "{pad}<false/>");
        }
    }
}

#[cfg(test)]
mod tests;
