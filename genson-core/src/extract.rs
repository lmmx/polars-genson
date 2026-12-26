//! Move fields that are invariant per key out of JSON rows into a lookup table.
//!
//! With `spec = [("labels", "id")]`, `labels` is declared invariant for its determinant
//! `id`: every object holding both has `labels` removed, and each distinct `(labels, <id>)`
//! value is kept once in the lookup table, in first-seen order.

use rayon::prelude::*;
use rustc_hash::FxHashMap;
use serde_json::Value;
use std::borrow::Cow;

pub(crate) mod scan;

/// One distinct subtree removed from the rows.
#[derive(Debug, Clone, PartialEq)]
pub struct LookupEntry {
    /// The removed field's name, e.g. `labels`.
    pub field: String,
    /// The determinant's value, e.g. `Q5`.
    pub key: String,
    /// The removed subtree.
    pub value: Value,
}

/// Slim rows (one per input row, `None` kept as `None`) and their lookup table.
#[derive(Debug)]
pub struct Extracted {
    pub rows: Vec<Option<String>>,
    pub lookup: Vec<LookupEntry>,
}

/// [`Extracted`] with each slim row borrowed from its row where nothing was removed from it.
#[derive(Debug)]
pub struct ExtractedRows<'r> {
    pub rows: Vec<Option<Cow<'r, str>>>,
    pub lookup: Vec<LookupEntry>,
    /// Whether a row was kept unscanned ([`Scan::Keyed`])
    pub unscanned: bool,
}

/// Which rows [`extract_invariants_rows`] scans.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Scan {
    /// Every row, as [`extract_invariants_from`] does.
    All,
    /// Only the rows in which a key can be one of the fields: a field's name in quotes, or
    /// an escape that can spell one of its characters (`\\u`, or any escape where a name
    /// has a character only a short escape spells: a quote, a backslash, a slash or a
    /// control character). The others hold no field to remove and
    /// are kept as they are, unread, where the scan would give up on one that is not valid
    /// JSON (kept as it is too), or has a key twice or a line break (written again as
    /// `serde_json` writes its `Value`). Each slim row has the `Value` that `All` gives
    /// it, so this is for rows read as `Value`s (as the typed decoder reads them), not for
    /// inference, which reads a repeated key's values and may split rows at line breaks.
    Keyed,
}

/// A chunk of rows extracted: its slim rows, its lookup entries, and whether a row was
/// kept unscanned.
type Chunk<'r> = (Vec<Option<Cow<'r, str>>>, Lookup, bool);

/// A removed field's value as a lookup holds it: its JSON text where the row was scanned,
/// and its `Value`, parsed from the text only once it is needed.
struct Held {
    text: Option<String>,
    value: Option<Value>,
    /// How deeply the text nests, where it was scanned.
    nesting: usize,
}

impl Held {
    fn value(&mut self) -> &Value {
        let Held { text, value, .. } = self;
        value.get_or_insert_with(|| {
            let text = text
                .as_deref()
                .expect("a held value has its text or its value");
            serde_json::from_str(text).expect("a field's text was validated by the scan")
        })
    }

    /// Whether two held values are equal: by their texts when both have one and they are
    /// the same, else by their values.
    fn same(&mut self, other: &mut Held) -> bool {
        match (&self.text, &other.text) {
            (Some(a), Some(b)) if a == b => true,
            _ => self.value() == other.value(),
        }
    }
}

/// Distinct entries in first-seen order.
#[derive(Default)]
struct Lookup {
    ids: Vec<(String, String)>,
    held: Vec<Held>,
    /// Each entry's index, by field and then key.
    index: FxHashMap<String, FxHashMap<String, usize>>,
}

fn not_invariant(field: &str, determinant: &str, key: &str) -> String {
    format!(
        "extract_invariants: field '{}' is not invariant for its determinant '{}' \
         ('{}' has two different values)",
        field, determinant, key
    )
}

impl Lookup {
    fn position(&self, field: &str, key: &str) -> Option<usize> {
        self.index.get(field)?.get(key).copied()
    }

    fn insert_held(
        &mut self,
        field: &str,
        key: &str,
        mut held: Held,
        determinant: &str,
    ) -> Result<(), String> {
        match self.position(field, key) {
            Some(i) if !self.held[i].same(&mut held) => Err(not_invariant(field, determinant, key)),
            Some(_) => Ok(()),
            None => {
                let at = self.held.len();
                self.index
                    .entry(field.to_string())
                    .or_default()
                    .insert(key.to_string(), at);
                self.ids.push((field.to_string(), key.to_string()));
                self.held.push(held);
                Ok(())
            }
        }
    }

    fn insert(&mut self, entry: LookupEntry, determinant: &str) -> Result<(), String> {
        let held = Held {
            text: None,
            value: Some(entry.value),
            nesting: 0,
        };
        self.insert_held(&entry.field, &entry.key, held, determinant)
    }

    /// `insert` of a field's value given as its JSON text, held as text: nothing is copied
    /// when the entry already holds this text.
    fn insert_text(
        &mut self,
        field: &str,
        key: &str,
        text: &str,
        nesting: usize,
        determinant: &str,
    ) -> Result<(), String> {
        if let Some(i) = self.position(field, key) {
            if self.held[i].text.as_deref() == Some(text) {
                return Ok(());
            }
        }
        let held = Held {
            text: Some(text.to_string()),
            value: None,
            nesting,
        };
        self.insert_held(field, key, held, determinant)
    }

    fn into_entries(self) -> Vec<LookupEntry> {
        self.ids
            .into_iter()
            .zip(self.held)
            .map(|((field, key), mut held)| {
                held.value();
                LookupEntry {
                    field,
                    key,
                    value: held.value.unwrap(),
                }
            })
            .collect()
    }
}

/// Remove each `field` whose determinant (its sibling key field) is present, at any depth.
fn strip(node: &mut Value, spec: &[(String, String)], out: &mut Lookup) -> Result<(), String> {
    match node {
        Value::Object(obj) => {
            for (field, key_field) in spec {
                if !obj.contains_key(field) {
                    continue;
                }
                let key = match obj.get(key_field) {
                    Some(Value::String(s)) => s.clone(),
                    Some(Value::Null) | None => continue,
                    Some(other) => other.to_string(),
                };
                // shift_remove keeps the order of the remaining keys
                let value = obj.shift_remove(field).unwrap();
                out.insert(
                    LookupEntry {
                        field: field.clone(),
                        key,
                        value,
                    },
                    key_field,
                )?;
            }
            obj.values_mut().try_for_each(|v| strip(v, spec, out))
        }
        Value::Array(arr) => arr.iter_mut().try_for_each(|v| strip(v, spec, out)),
        _ => Ok(()),
    }
}

/// Extract the `spec` fields, given as `(field, determinant)` pairs, from every row. Fields
/// found in the same object are recorded in `spec` order. Rows that are not valid JSON
/// pass through unchanged. Errors if a field is not invariant for its determinant, i.e. one
/// determinant value is seen with two different values of the field.
pub fn extract_invariants(
    rows: Vec<Option<String>>,
    spec: &[(String, String)],
) -> Result<Extracted, String> {
    extract_invariants_from(&rows, spec)
}

/// [`extract_invariants`] on borrowed rows, such as those of a
/// [`crate::parquet::StringColumn`].
pub fn extract_invariants_from<S: AsRef<str> + Sync>(
    rows: &[Option<S>],
    spec: &[(String, String)],
) -> Result<Extracted, String> {
    extract(rows, spec, Some(Scan::All)).map(Extracted::from)
}

/// [`extract_invariants_from`] with the slim rows borrowed where nothing was removed, and
/// the rows to scan given by `scan`.
pub fn extract_invariants_rows<'r, S: AsRef<str> + Sync>(
    rows: &'r [Option<S>],
    spec: &[(String, String)],
    scan: Scan,
) -> Result<ExtractedRows<'r>, String> {
    extract(rows, spec, Some(scan))
}

impl From<ExtractedRows<'_>> for Extracted {
    fn from(e: ExtractedRows<'_>) -> Self {
        Extracted {
            rows: e
                .rows
                .into_par_iter()
                .map(|r| {
                    r.map(|s| {
                        #[cfg(feature = "cost-counters")]
                        crate::cost_counters::add(
                            &crate::cost_counters::ids::extract_row_copy_byte,
                            s.len() as u64,
                        );
                        s.into_owned()
                    })
                })
                .collect(),
            lookup: e.lookup,
        }
    }
}

/// [`extract_invariants_from`] with every row read as a `Value`, never by scanning its
/// text: the reference the scan is tested against. The slim rows are written as
/// `serde_json` writes them, where the scan keeps the row's own text.
#[doc(hidden)]
pub fn extract_invariants_by_value<S: AsRef<str> + Sync>(
    rows: &[Option<S>],
    spec: &[(String, String)],
) -> Result<Extracted, String> {
    extract(rows, spec, None).map(Extracted::from)
}

/// The rows extracted: by scanning those `scan` gives, or each read as a `Value` (`None`).
fn extract<'r, S: AsRef<str> + Sync>(
    rows: &'r [Option<S>],
    spec: &[(String, String)],
    scan: Option<Scan>,
) -> Result<ExtractedRows<'r>, String> {
    let scan_rows = scan.is_some();
    // The fields' names in quotes, as a key that is one is written without an escape
    let names: Vec<memchr::memmem::Finder> = spec
        .iter()
        .map(|(field, _)| {
            memchr::memmem::Finder::new(format!("\"{field}\"").as_bytes()).into_owned()
        })
        .collect();
    // An escape in a key spelling a name: `\u` spells any character, the short escapes
    // only quotes, backslashes, slashes and control characters
    let short = spec.iter().any(|(field, _)| {
        field
            .bytes()
            .any(|c| matches!(c, b'"' | b'\\' | b'/') || c < 0x20)
    });
    let unicode = memchr::memmem::Finder::new(b"\\u");
    let escaped = |s: &[u8]| match short {
        true => memchr::memchr(b'\\', s).is_some(),
        false => unicode.find(s).is_some(),
    };
    let keyed =
        |s: &str| escaped(s.as_bytes()) || names.iter().any(|n| n.find(s.as_bytes()).is_some());
    let chunk = rows.len().div_ceil(rayon::current_num_threads() * 4).max(1);
    // Each chunk keeps its own distinct entries, so repeats are dropped as they are seen
    // Each chunk's result is kept, so that the error reported is the first in row order
    // rather than whichever chunk failed first
    let chunks: Vec<Result<Chunk, String>> = rows
        .par_chunks(chunk)
        .map(|rows| {
            let mut lookup = Lookup::default();
            let mut unscanned = false;
            let slim = rows
                .iter()
                .map(|row| {
                    let Some(s) = row else { return Ok(None) };
                    let s = s.as_ref();
                    if scan == Some(Scan::Keyed) {
                        #[cfg(feature = "cost-counters")]
                        crate::cost_counters::add(&crate::cost_counters::ids::extract_keyed_memmem_byte, s.len() as u64);
                        if !keyed(s) {
                            unscanned = true;
                            return Ok(Some(Cow::Borrowed(s)));
                        }
                    }
                    // One pass over the row's text when it can be read exactly so, else
                    // the row as a `Value`
                    // A value this chunk's lookup holds as scanned text is validated
                    let known = |field: usize, key: &str| {
                        let held = &lookup.held[lookup.position(&spec[field].0, key)?];
                        Some((held.text.as_deref()?, held.nesting))
                    };
                    if let Some(Ok(scanned)) = scan_rows.then(|| scan::scan_known(s, spec, &known))
                    {
                        for removed in &scanned.removed {
                            let (field, key_field) = &spec[removed.field];
                            let text = &s[removed.value.clone()];
                            let nesting = removed.nesting;
                            lookup.insert_text(field, &removed.key, text, nesting, key_field)?;
                        }
                        return Ok(Some(scanned.slim));
                    }
                    #[cfg(feature = "cost-counters")]
                    crate::cost_counters::inc(&crate::cost_counters::ids::extract_value_fallback_row);
                    let Ok(mut v) = serde_json::from_str::<Value>(s) else {
                        return Ok(Some(Cow::Borrowed(s)));
                    };
                    strip(&mut v, spec, &mut lookup)?;
                    Ok(Some(Cow::Owned(serde_json::to_string(&v).unwrap())))
                })
                .collect::<Result<Vec<_>, String>>()?;
            Ok((slim, lookup, unscanned))
        })
        .collect();

    let mut slim_rows = Vec::new();
    let mut lookup = Lookup::default();
    let mut unscanned = false;
    for chunk in chunks {
        let (rows, part, kept) = chunk?;
        slim_rows.extend(rows);
        unscanned |= kept;
        for ((field, key), held) in part.ids.into_iter().zip(part.held) {
            let determinant = spec
                .iter()
                .find(|(f, _)| *f == field)
                .map_or("", |(_, k)| k.as_str());
            lookup.insert_held(&field, &key, held, determinant)?;
        }
    }
    Ok(ExtractedRows {
        rows: slim_rows,
        lookup: lookup.into_entries(),
        unscanned,
    })
}

#[cfg(test)]
mod tests {
    include!("tests/extract.rs");
}
