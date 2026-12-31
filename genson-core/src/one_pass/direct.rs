//! A schema on the DAG compiled straight to what decoding needs: the Avro schema's text,
//! the Arrow fields and a record of the fields (`DirectRecord`), with no `Value` of either
//! schema between. And the decoder that reads rows against that record in one go.

use crate::dag::{kw, Dag, Id, Sym};
use crate::extract::scan::{plain_prefix, HEX};
#[cfg(not(feature = "dag-typed-ir"))]
use crate::schema::reorder_unions;
use crate::tape::unescape_into;
use arrow::array::builder::StringBuilder;
use arrow::datatypes::{DataType, Field, Fields};
use avrotize::common::avro_name;
use rustc_hash::{FxHashSet, FxHasher};
use serde_json::Number;
use std::hash::Hasher;
use std::sync::Arc;

#[inline(always)]
pub(crate) fn fxhash_bytes(b: &[u8]) -> usize {
    let mut h = FxHasher::default();
    h.write(b);
    h.finish() as usize
}

/// Owned, compact schema IR compiled directly from a rewritten `Dag` (zero `serde_json::Value`).
#[derive(Clone, Debug)]
pub(crate) enum DirectNode {
    NullOnly {
        optional: bool,
    },
    Boolean {
        optional: bool,
    },
    Int {
        optional: bool,
    },
    Float {
        optional: bool,
    },
    String {
        optional: bool,
    },
    Array {
        items: Box<DirectNode>,
        optional: bool,
        null_second: bool,
        empty_items: bool,
    },
    Map {
        values: Box<DirectNode>,
        optional: bool,
        null_second: bool,
    },
    Record {
        record: Box<DirectRecord>,
        optional: bool,
        null_second: bool,
    },
}

#[derive(Clone, Debug)]
pub(crate) struct DirectRecord {
    pub(crate) fields: Vec<DirectField>,
    /// Flat power-of-two open-addressed lookup table for wide records (`> 8` fields), storing
    /// `field_idx + 1` (`0` = empty). Zero per-field `Box<str>` clones.
    pub(crate) slots: Vec<u32>,
}

#[derive(Clone, Debug)]
pub(crate) struct DirectField {
    pub(crate) name: Box<str>,
    /// Whether this field was in `required` in the inferred JSON Schema.
    pub(crate) required: bool,
    pub(crate) node: DirectNode,
}

impl DirectNode {
    pub(crate) fn is_optional(&self) -> bool {
        match self {
            DirectNode::NullOnly { optional }
            | DirectNode::Boolean { optional }
            | DirectNode::Int { optional }
            | DirectNode::Float { optional }
            | DirectNode::String { optional }
            | DirectNode::Array { optional, .. }
            | DirectNode::Map { optional, .. }
            | DirectNode::Record { optional, .. } => *optional,
        }
    }

    pub(crate) fn is_null_second(&self) -> bool {
        match self {
            DirectNode::Array { null_second, .. }
            | DirectNode::Map { null_second, .. }
            | DirectNode::Record { null_second, .. } => *null_second,
            _ => false,
        }
    }

    pub(crate) fn to_arrow_type(&self, native_map: bool) -> DataType {
        match self {
            DirectNode::NullOnly { .. } => DataType::Null,
            DirectNode::Boolean { .. } => DataType::Boolean,
            DirectNode::Int { .. } => DataType::Int64,
            DirectNode::Float { .. } => DataType::Float64,
            DirectNode::String { .. } => DataType::Utf8,
            DirectNode::Array { items, .. } => {
                DataType::new_list(items.to_arrow_type(native_map), true)
            }
            DirectNode::Map { values, .. } => {
                let v = values.to_arrow_type(native_map);
                if native_map {
                    let entries = DataType::Struct(
                        vec![
                            Field::new("key", DataType::Utf8, false),
                            Field::new("value", v, true),
                        ]
                        .into(),
                    );
                    DataType::Map(Arc::new(Field::new("entries", entries, false)), false)
                } else {
                    let entry = DataType::Struct(
                        vec![
                            Field::new("key", DataType::Utf8, true),
                            Field::new("value", v, true),
                        ]
                        .into(),
                    );
                    DataType::new_list(entry, true)
                }
            }
            DirectNode::Record { record, .. } => {
                DataType::Struct(record.to_arrow_fields(native_map))
            }
        }
    }
}

impl DirectRecord {
    pub(crate) fn to_arrow_fields(&self, native_map: bool) -> Fields {
        self.fields
            .iter()
            .map(|f| Field::new(f.name.as_ref(), f.node.to_arrow_type(native_map), true))
            .collect::<Vec<_>>()
            .into()
    }

    #[inline(always)]
    pub(crate) fn find_slot(&self, key: &str, hint: usize) -> Option<usize> {
        if let Some(f) = self.fields.get(hint) {
            if f.name.as_ref() == key {
                return Some(hint);
            }
        }
        if !self.slots.is_empty() {
            let mask = self.slots.len() - 1;
            let mut slot = fxhash_bytes(key.as_bytes()) & mask;
            loop {
                let entry = self.slots[slot];
                if entry == 0 {
                    return None;
                }
                let idx = (entry - 1) as usize;
                if self.fields[idx].name.as_ref() == key {
                    return Some(idx);
                }
                slot = (slot + 1) & mask;
            }
        } else {
            self.fields.iter().position(|f| f.name.as_ref() == key)
        }
    }
}

/// Result of compiling a rewritten `Dag`.
pub(crate) struct CompiledDirect {
    pub(crate) avro_schema_json: String,
    pub(crate) fields: Fields,
    pub(crate) root: DirectRecord,
}

/// Unwrap `{"anyOf": [<container>, {"type": "null"}]}` emitted by `genson_rs::SchemaNode::to_dag`
/// when a non-empty container (`object` with `properties`/`additionalProperties`, or `array`)
/// also observed an explicit JSON `null`.
pub(crate) fn unwrap_anyof_null(dag: &Dag, id: Id) -> Option<Id> {
    let obj = dag.as_object(id)?;
    if obj.len() != 1 {
        return None;
    }
    let arr = dag.get(id, kw::ANY_OF).and_then(|v| dag.as_array(v))?;
    let &[a, b] = arr else {
        return None;
    };
    let b_obj = dag.as_object(b)?;
    if b_obj.len() != 1 || dag.get(b, kw::TYPE).and_then(|t| dag.as_sym(t)) != Some(kw::NULL) {
        return None;
    }
    let (ty, opt) = kind(dag, a)?;
    if opt {
        return None;
    }
    match ty {
        kw::ARRAY => Some(a),
        kw::OBJECT
            if dag.get(a, kw::PROPERTIES).is_some()
                || dag.get(a, kw::ADDITIONAL_PROPERTIES).is_some() =>
        {
            Some(a)
        }
        _ => None,
    }
}

/// Admission check matching `record_avro::admitted` (depth < 16, simple record/map/array/scalar),
/// extended to admit 2-branch `anyOf: [Container, {"type": "null"}]` directly on the zero-`Value` path.
pub(crate) fn admitted(dag: &Dag, id: Id, depth: u8, seen: &mut FxHashSet<(Id, u8)>) -> bool {
    if depth >= 16 {
        return false;
    }
    if !seen.insert((id, depth)) {
        return true;
    }
    if depth > 0 {
        if let Some(inner) = unwrap_anyof_null(dag, id) {
            return admitted(dag, inner, depth, seen);
        }
    }
    let Some(obj) = dag.as_object(id) else {
        return false;
    };
    let Some((ty, optional)) = kind(dag, id) else {
        return false;
    };
    if depth == 0 && (ty != kw::OBJECT || optional) {
        return false;
    }
    if !obj.keys().all(|k| match k {
        kw::TYPE => true,
        kw::SCHEMA => depth == 0,
        kw::PROPERTIES | kw::REQUIRED | kw::ADDITIONAL_PROPERTIES => ty == kw::OBJECT,
        kw::ITEMS => ty == kw::ARRAY,
        _ => false,
    }) {
        return false;
    }
    match ty {
        kw::BOOLEAN | kw::INTEGER | kw::NUMBER | kw::STRING | kw::NULL => true,
        kw::ARRAY => {
            let Some(items) = dag.get(id, kw::ITEMS) else {
                return false;
            };
            if dag.as_object(items).is_some_and(|o| o.is_empty()) {
                !optional
            } else {
                admitted(dag, items, depth + 1, seen)
            }
        }
        kw::OBJECT => {
            if let Some(values) = dag.get(id, kw::ADDITIONAL_PROPERTIES) {
                return depth != 0 && obj.len() == 2 && admitted(dag, values, depth + 1, seen);
            }
            if let Some(req) = dag.get(id, kw::REQUIRED) {
                if !dag
                    .as_array(req)
                    .is_some_and(|r| r.iter().all(|&k| dag.as_sym(k).is_some()))
                {
                    return false;
                }
            }
            let Some(props) = dag.get(id, kw::PROPERTIES) else {
                return depth != 0;
            };
            let Some(props) = dag.as_object(props) else {
                return false;
            };
            (depth != 0 || !props.is_empty())
                && props.iter().all(|(key, field)| {
                    !dag.name(key).starts_with("#/") && admitted(dag, field, depth + 1, seen)
                })
        }
        _ => false,
    }
}

pub(crate) fn kind(dag: &Dag, id: Id) -> Option<(Sym, bool)> {
    let ty = dag.get(id, kw::TYPE)?;
    if let Some(sym) = dag.as_sym(ty) {
        return Some((sym, false));
    }
    let &[a, b] = dag.as_array(ty)? else {
        return None;
    };
    let inner = match (dag.as_sym(a)?, dag.as_sym(b)?) {
        (kw::NULL, kw::NULL) => return None,
        (kw::NULL, t) | (t, kw::NULL) => t,
        _ => return None,
    };
    Some((inner, true))
}

/// Write a JSON-escaped string (with quotes) directly to `out`.
#[inline]
fn push_json_str(out: &mut String, s: &str) {
    out.push('"');
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let run = plain_prefix(&b[i..]);
        if run > 0 {
            out.push_str(&s[i..i + run]);
            i += run;
            if i == b.len() {
                break;
            }
        }
        match b[i] {
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            0x08 => out.push_str("\\b"),
            0x0c => out.push_str("\\f"),
            b'\n' => out.push_str("\\n"),
            b'\r' => out.push_str("\\r"),
            b'\t' => out.push_str("\\t"),
            c => {
                use std::fmt::Write as _;
                let _ = write!(out, "\\u{:04x}", c);
            }
        }
        i += 1;
    }
    out.push('"');
}

/// Emit the pruned Avro JSON string directly from a `DirectRecord` (zero `Value` allocations).
/// Returns `(json_string, collision_detected)`.
pub(crate) fn emit_avro_json_from_direct(root: &DirectRecord) -> (String, bool) {
    struct Emitter {
        out: String,
        names: FxHashSet<(String, String)>,
        collision: bool,
    }
    impl Emitter {
        fn record(&mut self, rec: &DirectRecord, raw: &str, ns: &str) {
            let name = avro_name(raw);
            let child_ns = format!("{ns}.{name}_types");
            self.out.push_str("{\"type\":\"record\",\"name\":");
            push_json_str(&mut self.out, &name);
            self.out.push_str(",\"namespace\":");
            push_json_str(&mut self.out, ns);
            self.out.push_str(",\"fields\":[");
            for (idx, f) in rec.fields.iter().enumerate() {
                if idx > 0 {
                    self.out.push(',');
                }
                self.out.push_str("{\"name\":");
                push_json_str(&mut self.out, &f.name);
                self.out.push_str(",\"type\":");
                self.field_type(&f.node, &name, &f.name, &child_ns, f.required);
                self.out.push('}');
            }
            self.out.push_str("]}");
            self.collision |= !self.names.insert((ns.to_owned(), name));
        }

        fn field_type(
            &mut self,
            node: &DirectNode,
            parent: &str,
            name: &str,
            ns: &str,
            required: bool,
        ) {
            let optional = node.is_optional();
            if matches!(node, DirectNode::NullOnly { .. }) && !required {
                self.out.push_str("[\"null\"]");
                return;
            }
            let null_second = node.is_null_second();
            let wrap_null_first = !null_second && (optional || !required);
            if null_second {
                self.out.push('[');
            } else if wrap_null_first {
                self.out.push_str("[\"null\",");
            }
            match node {
                DirectNode::NullOnly { .. } => self.out.push_str("\"null\""),
                DirectNode::Boolean { .. } => self.out.push_str("\"boolean\""),
                DirectNode::Int { .. } => self.out.push_str("\"int\""),
                DirectNode::Float { .. } => self.out.push_str("\"float\""),
                DirectNode::String { .. } => self.out.push_str("\"string\""),
                DirectNode::Array {
                    items, empty_items, ..
                } => {
                    self.out.push_str("{\"type\":\"array\",\"items\":");
                    if *empty_items {
                        self.out.push_str("\"null\"");
                    } else {
                        self.field_type(items, parent, name, ns, true);
                    }
                    self.out.push('}');
                }
                DirectNode::Map { values, .. } => {
                    self.out.push_str("{\"name\":");
                    push_json_str(&mut self.out, name);
                    self.out.push_str(",\"type\":\"map\",\"values\":");
                    let val_name = format!("{name}_values");
                    self.field_type(values, parent, &val_name, ns, true);
                    self.out.push('}');
                }
                DirectNode::Record { record, .. } => {
                    let raw = if name.is_empty() { parent } else { name };
                    self.record(record, raw, ns);
                }
            }
            if null_second {
                self.out.push_str(",\"null\"]");
            } else if wrap_null_first {
                self.out.push(']');
            }
        }
    }

    let mut em = Emitter {
        out: String::with_capacity(256),
        names: FxHashSet::default(),
        collision: false,
    };
    em.record(root, "document", "genson");
    (em.out, em.collision)
}

/// Compile a `Dag` node into a `DirectNode` + pruned Arrow `Fields` in one pass.
fn build_direct_node(dag: &Dag, id: Id, field_required: bool) -> DirectNode {
    let (target_id, null_second) = match unwrap_anyof_null(dag, id) {
        Some(inner) => (inner, true),
        None => (id, false),
    };
    let (ty, optional) = kind(dag, target_id).expect("admitted node");
    let effective_optional = optional || null_second || !field_required;
    match ty {
        kw::NULL => DirectNode::NullOnly {
            optional: effective_optional,
        },
        kw::BOOLEAN => DirectNode::Boolean {
            optional: effective_optional,
        },
        kw::INTEGER => DirectNode::Int {
            optional: effective_optional,
        },
        kw::NUMBER => DirectNode::Float {
            optional: effective_optional,
        },
        kw::STRING => DirectNode::String {
            optional: effective_optional,
        },
        kw::ARRAY => {
            let items = dag.get(target_id, kw::ITEMS).unwrap();
            if dag.as_object(items).unwrap().is_empty() {
                DirectNode::Array {
                    items: Box::new(DirectNode::NullOnly { optional: false }),
                    optional: effective_optional,
                    null_second,
                    empty_items: true,
                }
            } else {
                DirectNode::Array {
                    items: Box::new(build_direct_node(dag, items, true)),
                    optional: effective_optional,
                    null_second,
                    empty_items: false,
                }
            }
        }
        kw::OBJECT => match dag.get(target_id, kw::ADDITIONAL_PROPERTIES) {
            Some(values) => DirectNode::Map {
                values: Box::new(build_direct_node(dag, values, true)),
                optional: effective_optional,
                null_second,
            },
            None => DirectNode::Record {
                record: Box::new(build_direct_record(dag, target_id)),
                optional: effective_optional,
                null_second,
            },
        },
        _ => unreachable!("admitted node"),
    }
}

fn build_direct_record(dag: &Dag, id: Id) -> DirectRecord {
    let required = dag
        .get(id, kw::REQUIRED)
        .and_then(|r| dag.as_array(r))
        .unwrap_or_default();
    let req_set = (required.len() > 8).then(|| {
        required
            .iter()
            .filter_map(|&s| dag.as_sym(s))
            .collect::<FxHashSet<_>>()
    });
    let mut fields = Vec::new();
    if let Some(props) = dag.get(id, kw::PROPERTIES).and_then(|p| dag.as_object(p)) {
        fields.reserve(props.len());
        for (key, child) in props.iter() {
            let name = dag.name(key);
            let req = match &req_set {
                Some(set) => set.contains(&key),
                None => required.iter().any(|&s| dag.is_sym(s, key)),
            };
            let node = build_direct_node(dag, child, req);
            fields.push(DirectField {
                name: name.into(),
                required: req,
                node,
            });
        }
    }
    let slots = if fields.len() > 8 {
        let cap = (fields.len() * 2).next_power_of_two().max(16);
        let mut table = vec![0u32; cap];
        let mask = cap - 1;
        for (i, f) in fields.iter().enumerate() {
            let mut slot = fxhash_bytes(f.name.as_bytes()) & mask;
            while table[slot] != 0 {
                slot = (slot + 1) & mask;
            }
            table[slot] = (i as u32) + 1;
        }
        table
    } else {
        Vec::new()
    };
    DirectRecord { fields, slots }
}

// ---------------------------------------------------------------------------
// Columns of a known schema, and the scanner that fills them
// ---------------------------------------------------------------------------

/// Compile the merged schema. `None` where it holds what batches' columns cannot be fitted to,
/// or two records whose names clash in Avro.
pub(crate) fn compile_from_dag(
    dag: &mut Dag,
    root: Id,
    native_map: bool,
) -> Option<CompiledDirect> {
    #[cfg(feature = "dag-typed-ir")]
    let root = dag.materialize_tree_for_avro(root);
    if !admitted(dag, root, 0, &mut FxHashSet::default()) {
        return None;
    }
    let root = build_direct_record(dag, root);
    let (avro_schema_json, clash) = emit_avro_json_from_direct(&root);
    (!clash).then(|| CompiledDirect {
        fields: root.to_arrow_fields(native_map),
        avro_schema_json,
        root,
    })
}

/// Reason a single-pass direct stream row could not be decoded directly.
#[derive(Clone, Copy, Debug)]
pub(crate) struct StreamBail;

/// Lightweight JSON scanner shared by `DirectStreamDecoder`, `SpecInferDecode`, and `DynColOnePass`.
pub(crate) struct FastScanner<'r> {
    pub(crate) b: &'r [u8],
    pub(crate) row: &'r str,
    pub(crate) i: usize,
}

pub(crate) enum ScannedNum {
    ShortInt(i64),
    Other(Number),
}

impl ScannedNum {
    #[inline(always)]
    pub(crate) fn as_i64(&self) -> Option<i64> {
        match self {
            ScannedNum::ShortInt(v) => Some(*v),
            ScannedNum::Other(n) => n.as_i64(),
        }
    }

    #[inline(always)]
    pub(crate) fn as_f64(&self) -> Option<f64> {
        match self {
            ScannedNum::ShortInt(v) => Some(*v as f64),
            ScannedNum::Other(n) => n.as_f64(),
        }
    }

    #[inline(always)]
    pub(crate) fn is_i64(&self) -> bool {
        match self {
            ScannedNum::ShortInt(_) => true,
            ScannedNum::Other(n) => n.is_i64(),
        }
    }
}

impl<'r> FastScanner<'r> {
    #[inline(always)]
    pub(crate) fn new(row: &'r str) -> Self {
        Self {
            b: row.as_bytes(),
            row,
            i: 0,
        }
    }

    #[inline(always)]
    pub(crate) fn peek(&self) -> Option<u8> {
        self.b.get(self.i).copied()
    }

    #[inline(always)]
    pub(crate) fn ws(&mut self) {
        while let Some(b' ' | b'\n' | b'\t' | b'\r') = self.peek() {
            self.i += 1;
        }
    }

    #[inline(always)]
    pub(crate) fn expect(&mut self, c: u8) -> Result<(), StreamBail> {
        if self.peek() == Some(c) {
            self.i += 1;
            Ok(())
        } else {
            Err(StreamBail)
        }
    }

    #[inline(always)]
    pub(crate) fn literal(&mut self, word: &[u8]) -> Result<(), StreamBail> {
        if self.b[self.i..].starts_with(word) {
            self.i += word.len();
            Ok(())
        } else {
            Err(StreamBail)
        }
    }

    #[inline(always)]
    pub(crate) fn end(&mut self) -> Result<(), StreamBail> {
        self.ws();
        if self.i == self.b.len() {
            Ok(())
        } else {
            Err(StreamBail)
        }
    }

    #[inline]
    fn hex4(&mut self) -> Result<u16, StreamBail> {
        let d = self.b.get(self.i..self.i + 4).ok_or(StreamBail)?;
        let [a, b, c, e] = [d[0], d[1], d[2], d[3]].map(|x| HEX[x as usize]);
        if (a | b | c | e) & 0xF0 != 0 {
            return Err(StreamBail);
        }
        self.i += 4;
        Ok(u16::from(a) << 12 | u16::from(b) << 8 | u16::from(c) << 4 | u16::from(e))
    }

    fn escape(&mut self) -> Result<(), StreamBail> {
        let c = self.peek().ok_or(StreamBail)?;
        self.i += 1;
        match c {
            b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't' => Ok(()),
            b'u' => match self.hex4()? {
                0xD800..=0xDBFF => {
                    self.expect(b'\\')?;
                    self.expect(b'u')?;
                    match self.hex4()? {
                        0xDC00..=0xDFFF => Ok(()),
                        _ => Err(StreamBail),
                    }
                }
                0xDC00..=0xDFFF => Err(StreamBail),
                _ => Ok(()),
            },
            _ => Err(StreamBail),
        }
    }

    #[inline]
    pub(crate) fn scan_string(&mut self) -> Result<(usize, usize, bool), StreamBail> {
        self.expect(b'"')?;
        let start = self.i;
        let mut escaped = false;
        loop {
            self.i += plain_prefix(&self.b[self.i..]);
            match self.peek() {
                Some(b'"') => {
                    let end = self.i;
                    self.i += 1;
                    return Ok((start, end, escaped));
                }
                Some(b'\\') => {
                    escaped = true;
                    while let Some(&[b'\\', b'u', d0, d1, d2, d3]) = self.b.get(self.i..self.i + 6)
                    {
                        let [a, b, c, e] = [d0, d1, d2, d3].map(|x| HEX[x as usize]);
                        let code = u16::from(a) << 12
                            | u16::from(b) << 8
                            | u16::from(c) << 4
                            | u16::from(e);
                        if (a | b | c | e) & 0xF0 != 0 || (0xD800..=0xDFFF).contains(&code) {
                            break;
                        }
                        self.i += 6;
                    }
                    if self.peek() == Some(b'\\') {
                        self.i += 1;
                        self.escape()?;
                    }
                }
                _ => return Err(StreamBail),
            }
        }
    }

    #[inline]
    pub(crate) fn scan_number(&mut self) -> Result<ScannedNum, StreamBail> {
        let start = self.i;
        let neg = self.peek() == Some(b'-');
        if neg {
            self.i += 1;
        }
        let mut acc: i64 = 0;
        let whole = match self.peek() {
            Some(b'0') => {
                self.i += 1;
                1
            }
            Some(c @ b'1'..=b'9') => {
                acc = i64::from(c - b'0');
                self.i += 1;
                let mut count = 1usize;
                while let Some(c @ b'0'..=b'9') = self.peek() {
                    if count < 18 {
                        acc = acc * 10 + i64::from(c - b'0');
                    }
                    self.i += 1;
                    count += 1;
                }
                count
            }
            _ => return Err(StreamBail),
        };
        let mut is_int = true;
        if self.peek() == Some(b'.') {
            is_int = false;
            self.i += 1;
            let fstart = self.i;
            while let Some(b'0'..=b'9') = self.peek() {
                self.i += 1;
            }
            if self.i == fstart {
                return Err(StreamBail);
            }
        }
        if let Some(b'e' | b'E') = self.peek() {
            is_int = false;
            self.i += 1;
            if let Some(b'+' | b'-') = self.peek() {
                self.i += 1;
            }
            let estart = self.i;
            while let Some(b'0'..=b'9') = self.peek() {
                self.i += 1;
            }
            if self.i == estart {
                return Err(StreamBail);
            }
        }
        if is_int && whole <= 18 && !(neg && acc == 0) {
            return Ok(ScannedNum::ShortInt(if neg { -acc } else { acc }));
        }
        let token = &self.row[start..self.i];
        // What inference rejects as simd-json does (see `number_kind`), or may
        let rejected = if is_int {
            neg && token.parse::<i64>().is_err()
        } else {
            token.parse::<f64>().map_or(true, |f| f.abs() >= 1e308)
        };
        if rejected {
            return Err(StreamBail);
        }
        let n: Number = serde_json::from_str(token).map_err(|_| StreamBail)?;
        Ok(ScannedNum::Other(n))
    }
}

#[inline(always)]
pub(crate) fn push_str_builder(
    b: &mut StringBuilder,
    raw: &str,
    escaped: bool,
) -> Result<(), StreamBail> {
    if b.values_slice().len() + raw.len() > i32::MAX as usize {
        return Err(StreamBail);
    }
    if escaped {
        unescape_into(raw, b);
        b.append_value("");
    } else {
        b.append_value(raw);
    }
    Ok(())
}

#[inline(always)]
pub(crate) fn push_offset_checked(offsets: &mut Vec<i32>, added: usize) -> Result<(), StreamBail> {
    let last = *offsets.last().unwrap() as usize;
    let next = i32::try_from(last + added).map_err(|_| StreamBail)?;
    offsets.push(next);
    Ok(())
}
