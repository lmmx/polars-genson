//! Org 1 (`DirectPipeIR`): zero-`Value` compilation from a rewritten `Dag` directly into
//! `(avro_schema_json, Arrow Fields, DirectSchema)` plus a direct single-pass streaming
//! decoder without intermediate `JSON Schema Value`, `Avro Value`, `clone()`, `prune_schema()`,
//! or `NormalisePlan` materialisations.

use crate::dag::{kw, Dag, Id, Sym};
use crate::extract::scan::{plain_prefix, HEX};
use crate::normalise::{MapEncoding, NormaliseConfig, NormalisePlan, PrunedValue};
use crate::parquet::{avro_record_fields, values_to_struct_array};
use crate::schema::core::SchemaInferenceResult;
#[cfg(not(feature = "dag-typed-ir"))]
use crate::schema::reorder_unions;
use crate::tape::{unescape_into, MAX_DEPTH};
use crate::value::object;
use arrow::array::builder::{
    ArrayBuilder, BooleanBuilder, Float64Builder, Int64Builder, NullBufferBuilder, StringBuilder,
};
use arrow::array::{ArrayRef, ListArray, MapArray, NullArray, StructArray};
use arrow::buffer::{NullBuffer, OffsetBuffer};
use arrow::datatypes::{DataType, Field, FieldRef, Fields};
use avrotize::common::avro_name;
use avrotize::converter::{
    postprocess::disambiguate_named_types,
    structs::{create_array_type, create_avro_record, create_map_type, nullable},
};
use avrotize::dependency_resolver::adjust_resolved_dependencies;
use rustc_hash::{FxHashSet, FxHasher};
use serde_json::{Number, Value};
use std::borrow::Cow;
use std::collections::HashSet;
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
    NullOnly { optional: bool },
    Boolean { optional: bool },
    Int { optional: bool },
    Float { optional: bool },
    String { optional: bool },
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
    /// Field names matched by `prune` (excluded from output `fields` and Avro JSON,
    /// tracked so active pruning cleanly triggers exact row/batch fallback).
    pub(crate) pruning: Vec<Box<str>>,
    /// Flat power-of-two open-addressed lookup table for wide records (`> 8` fields), storing
    /// `field_idx + 1` (`0` = empty). Zero per-field `Box<str>` clones.
    pub(crate) slots: Vec<u32>,
    pub(crate) has_pruning: bool,
    pub(crate) has_non_nullable_record_child: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct DirectField {
    pub(crate) name: Box<str>,
    /// Whether this field was in `required` in the inferred JSON Schema.
    pub(crate) required: bool,
    /// Whether the prefix JSON Schema explicitly permitted `null` (`"type": ["null", T]`,
    /// `"type": "null"`, or `"anyOf": [Container, {"type": "null"}]`), distinct from `!required`.
    pub(crate) explicit_null: bool,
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

    /// Record an explicit JSON `null` observed at this node (SE-3).
    /// Scalars and empty objects (`{}`) merge into `type: ["null", T]` (`["null", T]` in Avro),
    /// while non-empty containers emit `anyOf: [Container, {"type": "null"}]` (`[Container, "null"]`).
    pub(crate) fn set_explicit_null(&mut self) {
        match self {
            DirectNode::NullOnly { optional }
            | DirectNode::Boolean { optional }
            | DirectNode::Int { optional }
            | DirectNode::Float { optional }
            | DirectNode::String { optional } => *optional = true,
            DirectNode::Array {
                optional,
                null_second,
                ..
            }
            | DirectNode::Map {
                optional,
                null_second,
                ..
            } => {
                *optional = true;
                *null_second = true;
            }
            DirectNode::Record {
                record,
                optional,
                null_second,
            } => {
                *optional = true;
                if !record.fields.is_empty() {
                    *null_second = true;
                }
            }
        }
    }

    pub(crate) fn can_prune(&self) -> bool {
        match self {
            DirectNode::Record { record, .. } => record.has_pruning,
            DirectNode::Array { items, .. } => items.can_prune(),
            DirectNode::Map { values, .. } => values.can_prune(),
            _ => false,
        }
    }

    /// Whether a JSON `null` appends a null alone (false for non-nullable records).
    #[inline(always)]
    pub(crate) fn null_is_null(&self) -> bool {
        !matches!(self, DirectNode::Record { optional: false, .. })
    }

    pub(crate) fn to_arrow_type(&self, native_map: bool) -> DataType {
        match self {
            DirectNode::NullOnly { .. } => DataType::Null,
            DirectNode::Boolean { .. } => DataType::Boolean,
            DirectNode::Int { .. } => DataType::Int64,
            DirectNode::Float { .. } => DataType::Float64,
            DirectNode::String { .. } => DataType::Utf8,
            DirectNode::Array { items, .. } => DataType::new_list(items.to_arrow_type(native_map), true),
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
            DirectNode::Record { record, .. } => DataType::Struct(record.to_arrow_fields(native_map)),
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

    #[inline(always)]
    pub(crate) fn is_pruned_key(&self, key: &str) -> bool {
        !self.pruning.is_empty() && self.pruning.iter().any(|p| p.as_ref() == key)
    }
}

/// Result of compiling a rewritten `Dag` via `DirectPipeIR`.
pub(crate) struct CompiledDirect {
    pub(crate) avro_schema_json: String,
    pub(crate) fields: Fields,
    pub(crate) root: DirectRecord,
    /// True iff `DirectPipeIR` compiled without falling back to `avrotize`.
    pub(crate) direct_admitted: bool,
    /// Retained lazily only if `direct_admitted == false` (exotic schema fallback).
    pub(crate) fallback_unpruned_avro: Option<Value>,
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

        fn field_type(&mut self, node: &DirectNode, parent: &str, name: &str, ns: &str, required: bool) {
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
                    items,
                    empty_items,
                    ..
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

/// Fallback when Avro record name collision occurs (SE-7): disambiguate Avro JSON string only,
/// keeping the already-compiled `DirectRecord` and Arrow `Fields`.
pub(crate) fn emit_avro_json_disambiguated(root: &DirectRecord) -> String {
    fn build_record(rec: &DirectRecord, raw: &str, ns: &str) -> Value {
        let name = avro_name(raw);
        let child_ns = format!("{ns}.{name}_types");
        let mut fields = Vec::with_capacity(rec.fields.len());
        for f in &rec.fields {
            let ty = build_type(&f.node, &name, &f.name, &child_ns, f.required);
            fields.push(object([("name", f.name.as_ref().into()), ("type", ty)]));
        }
        create_avro_record(&name, ns, fields)
    }

    fn build_type(node: &DirectNode, parent: &str, name: &str, ns: &str, required: bool) -> Value {
        let optional = node.is_optional();
        if matches!(node, DirectNode::NullOnly { .. }) && !required {
            return Value::Array(vec!["null".into()]);
        }
        let val = match node {
            DirectNode::NullOnly { .. } => "null".into(),
            DirectNode::Boolean { .. } => "boolean".into(),
            DirectNode::Int { .. } => "int".into(),
            DirectNode::Float { .. } => "float".into(),
            DirectNode::String { .. } => "string".into(),
            DirectNode::Array {
                items,
                empty_items,
                ..
            } => {
                let inner = if *empty_items {
                    "null".into()
                } else {
                    build_type(items, parent, name, ns, true)
                };
                create_array_type(inner)
            }
            DirectNode::Map { values, .. } => {
                let inner = build_type(values, parent, &format!("{name}_values"), ns, true);
                create_map_type(inner, Some(name))
            }
            DirectNode::Record { record, .. } => {
                build_record(record, if name.is_empty() { parent } else { name }, ns)
            }
        };
        if node.is_null_second() {
            Value::Array(vec![val, "null".into()])
        } else if optional || !required {
            nullable(val)
        } else {
            val
        }
    }

    let mut val = build_record(root, "document", "genson");
    disambiguate_named_types(std::slice::from_mut(&mut val));
    adjust_resolved_dependencies(&mut val);
    serde_json::to_string(&val).expect("avro value serialises")
}

/// Compile a `Dag` node into a `DirectNode` + pruned Arrow `Fields` in one pass.
fn build_direct_node(dag: &Dag, id: Id, prune: &HashSet<String>, field_required: bool) -> DirectNode {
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
                    items: Box::new(build_direct_node(dag, items, prune, true)),
                    optional: effective_optional,
                    null_second,
                    empty_items: false,
                }
            }
        }
        kw::OBJECT => match dag.get(target_id, kw::ADDITIONAL_PROPERTIES) {
            Some(values) => DirectNode::Map {
                values: Box::new(build_direct_node(dag, values, prune, true)),
                optional: effective_optional,
                null_second,
            },
            None => DirectNode::Record {
                record: Box::new(build_direct_record(dag, target_id, prune)),
                optional: effective_optional,
                null_second,
            },
        },
        _ => unreachable!("admitted node"),
    }
}

fn build_direct_record(dag: &Dag, id: Id, prune: &HashSet<String>) -> DirectRecord {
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
    let mut pruning = Vec::new();
    let mut has_child_pruning = false;
    let mut has_non_nullable_record_child = false;
    if let Some(props) = dag.get(id, kw::PROPERTIES).and_then(|p| dag.as_object(p)) {
        fields.reserve(props.len());
        for (key, child) in props.iter() {
            let name = dag.name(key);
            if !prune.is_empty() && prune.contains(name) {
                pruning.push(name.into());
                continue;
            }
            let req = match &req_set {
                Some(set) => set.contains(&key),
                None => required.iter().any(|&s| dag.is_sym(s, key)),
            };
            let (child_target, child_null_second) = match unwrap_anyof_null(dag, child) {
                Some(inner) => (inner, true),
                None => (child, false),
            };
            let (child_ty, child_opt) = kind(dag, child_target).expect("admitted node");
            let explicit_null = child_null_second || child_opt || child_ty == kw::NULL;
            let node = build_direct_node(dag, child, prune, req);
            has_child_pruning |= node.can_prune();
            if !node.null_is_null() {
                has_non_nullable_record_child = true;
            }
            fields.push(DirectField {
                name: name.into(),
                required: req,
                explicit_null,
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
    let has_pruning = !pruning.is_empty() || has_child_pruning;
    DirectRecord {
        fields,
        pruning,
        slots,
        has_pruning,
        has_non_nullable_record_child,
    }
}

/// Compile a rewritten `Dag` directly into `(avro_schema_json, Arrow Fields, DirectRecord)`
/// without materialising JSON Schema `Value` or Avro `Value`, falling back cleanly to `avrotize`
/// when `admitted` returns false.
pub(crate) fn compile_from_dag(
    dag: &mut Dag,
    root: Id,
    prune: &HashSet<String>,
    native_map: bool,
) -> Result<CompiledDirect, String> {
    #[cfg(feature = "dag-typed-ir")]
    let mat_root = dag.materialize_tree_for_avro(root);
    #[cfg(not(feature = "dag-typed-ir"))]
    let mat_root = root;

    if admitted(dag, mat_root, 0, &mut FxHashSet::default()) {
        // Check if pruning occurs anywhere inside the tree — notice: `emit_avro_json_from_direct`
        // omits pruned fields, matching `prune_schema(&mut out_schema, &prune)`, EXCEPT if a
        // name collision happened BEFORE pruning (e.g. a pruned record collided with a kept one).
        // When `prune` is non-empty we check collisions against the unpruned DAG names so we
        // stay 100% byte-exact with `record_avro` + `prune_schema`!
        let direct_root = build_direct_record(dag, mat_root, prune);
        let fields = direct_root.to_arrow_fields(native_map);
        let (avro_schema_json, collision) = if prune.is_empty() {
            emit_avro_json_from_direct(&direct_root)
        } else {
            let unpruned_root = build_direct_record(dag, mat_root, &HashSet::new());
            let (_, unpruned_collision) = emit_avro_json_from_direct(&unpruned_root);
            if unpruned_collision {
                // Disambiguate unpruned first, then prune (matching `parquet_io.rs`)
                let mut val: Value =
                    serde_json::from_str(&emit_avro_json_disambiguated(&unpruned_root))
                        .map_err(|e| e.to_string())?;
                crate::normalise::prune_schema(&mut val, prune);
                (serde_json::to_string(&val).map_err(|e| e.to_string())?, false)
            } else {
                emit_avro_json_from_direct(&direct_root)
            }
        };
        let avro_schema_json = if collision {
            emit_avro_json_disambiguated(&direct_root)
        } else {
            avro_schema_json
        };
        return Ok(CompiledDirect {
            avro_schema_json,
            fields,
            root: direct_root,
            direct_admitted: true,
            fallback_unpruned_avro: None,
        });
    }

    // Exotic fallback: exact shipped path (`Dag::to_value_reordered` under `dag-typed-ir`,
    // or `Dag::to_value` + `reorder_unions` on legacy `dag.rs`, then `to_avro_schema`)
    #[cfg(feature = "dag-typed-ir")]
    let json_schema = dag.to_value_reordered(root);
    #[cfg(not(feature = "dag-typed-ir"))]
    let json_schema = {
        let mut s = dag.to_value(root);
        reorder_unions(&mut s);
        s
    };
    let avro_schema = SchemaInferenceResult {
        schema: json_schema,
        processed_count: 0,
    }
    .to_avro_schema("genson", Some(""), Some(""), false);
    let (fields, avro_schema_json) = if prune.is_empty() {
        let fields = avro_record_fields(&avro_schema, native_map)?;
        let json = serde_json::to_string(&avro_schema).map_err(|e| e.to_string())?;
        (fields, json)
    } else {
        let mut out_schema = avro_schema.clone();
        crate::normalise::prune_schema(&mut out_schema, prune);
        let fields = avro_record_fields(&out_schema, native_map)?;
        let json = serde_json::to_string(&out_schema).map_err(|e| e.to_string())?;
        (fields, json)
    };
    Ok(CompiledDirect {
        avro_schema_json,
        fields,
        root: DirectRecord {
            fields: Vec::new(),
            pruning: Vec::new(),
            slots: Vec::new(),
            has_pruning: !prune.is_empty(),
            has_non_nullable_record_child: false,
        },
        direct_admitted: false,
        fallback_unpruned_avro: Some(avro_schema),
    })
}

/// Reconstruct an unpruned Avro `serde_json::Value` lazily from a `DirectRecord` ONLY when
/// a batch triggers `Value` / `NormalisePlan` fallback.
pub(crate) fn materialize_avro_value_for_fallback(
    dag: Option<(&mut Dag, Id)>,
    compiled: &CompiledDirect,
) -> Value {
    if let Some(ref v) = compiled.fallback_unpruned_avro {
        return v.clone();
    }
    if let Some((dag, root)) = dag {
        #[cfg(feature = "dag-typed-ir")]
        let mat_root = dag.materialize_tree_for_avro(root);
        #[cfg(not(feature = "dag-typed-ir"))]
        let mat_root = root;
        if admitted(dag, mat_root, 0, &mut FxHashSet::default()) {
            let unpruned = build_direct_record(dag, mat_root, &HashSet::new());
            let (s, coll) = emit_avro_json_from_direct(&unpruned);
            let s = if coll {
                emit_avro_json_disambiguated(&unpruned)
            } else {
                s
            };
            return serde_json::from_str(&s).expect("valid avro json");
        }
        #[cfg(feature = "dag-typed-ir")]
        let js = dag.to_value_reordered(root);
        #[cfg(not(feature = "dag-typed-ir"))]
        let js = {
            let mut s = dag.to_value(root);
            reorder_unions(&mut s);
            s
        };
        return SchemaInferenceResult {
            schema: js,
            processed_count: 0,
        }
        .to_avro_schema("genson", Some(""), Some(""), false);
    }
    serde_json::from_str(&compiled.avro_schema_json).expect("valid avro json")
}

// ---------------------------------------------------------------------------
// Direct Arrow Column Builder + Zero-Tape Streaming Decoder (reused by Org 1/2/3)
// ---------------------------------------------------------------------------

pub(crate) enum DirectCol {
    Utf8(StringBuilder),
    Int(Int64Builder),
    Float(Float64Builder),
    Bool(BooleanBuilder),
    Null(usize),
    List {
        field: FieldRef,
        offsets: Vec<i32>,
        valid: NullBufferBuilder,
        items: Box<DirectCol>,
    },
    Struct {
        fields: Fields,
        valid: NullBufferBuilder,
        len: usize,
        children: Vec<DirectCol>,
    },
    Map {
        field: FieldRef,
        offsets: Vec<i32>,
        valid: NullBufferBuilder,
        keys: StringBuilder,
        values: Box<DirectCol>,
    },
}

impl DirectCol {
    pub(crate) fn new(dt: &DataType) -> Option<Self> {
        Some(match dt {
            DataType::Utf8 => DirectCol::Utf8(StringBuilder::new()),
            DataType::Int64 => DirectCol::Int(Int64Builder::new()),
            DataType::Float64 => DirectCol::Float(Float64Builder::new()),
            DataType::Boolean => DirectCol::Bool(BooleanBuilder::new()),
            DataType::Null => DirectCol::Null(0),
            DataType::List(f) => DirectCol::List {
                field: f.clone(),
                offsets: vec![0],
                valid: NullBufferBuilder::new(0),
                items: Box::new(DirectCol::new(f.data_type())?),
            },
            DataType::Struct(fields) => DirectCol::Struct {
                fields: fields.clone(),
                valid: NullBufferBuilder::new(0),
                len: 0,
                children: fields
                    .iter()
                    .map(|f| DirectCol::new(f.data_type()))
                    .collect::<Option<Vec<_>>>()?,
            },
            DataType::Map(f, false) => {
                let DataType::Struct(entry) = f.data_type() else {
                    return None;
                };
                if entry.len() != 2 {
                    return None;
                }
                DirectCol::Map {
                    field: f.clone(),
                    offsets: vec![0],
                    valid: NullBufferBuilder::new(0),
                    keys: StringBuilder::new(),
                    values: Box::new(DirectCol::new(entry[1].data_type())?),
                }
            }
            _ => return None,
        })
    }

    #[inline(always)]
    pub(crate) fn len(&self) -> usize {
        match self {
            DirectCol::Utf8(b) => b.len(),
            DirectCol::Int(b) => b.len(),
            DirectCol::Float(b) => b.len(),
            DirectCol::Bool(b) => b.len(),
            DirectCol::Null(n) => *n,
            DirectCol::List { offsets, .. } | DirectCol::Map { offsets, .. } => offsets.len() - 1,
            DirectCol::Struct { len, .. } => *len,
        }
    }

    #[inline(always)]
    pub(crate) fn append_nulls(&mut self, n: usize) {
        if n == 0 {
            return;
        }
        match self {
            DirectCol::Utf8(b) => b.append_nulls(n),
            DirectCol::Int(b) => b.append_nulls(n),
            DirectCol::Float(b) => b.append_nulls(n),
            DirectCol::Bool(b) => b.append_nulls(n),
            DirectCol::Null(k) => *k += n,
            DirectCol::List { offsets, valid, .. } | DirectCol::Map { offsets, valid, .. } => {
                let last = *offsets.last().unwrap();
                offsets.extend(std::iter::repeat_n(last, n));
                valid.append_n_nulls(n);
            }
            DirectCol::Struct { valid, len, .. } => {
                valid.append_n_nulls(n);
                *len += n;
            }
        }
    }

    #[inline(always)]
    pub(crate) fn pad(&mut self, rows: usize) {
        let missing = rows - self.len();
        if missing > 0 {
            self.append_nulls(missing);
        }
    }

    pub(crate) fn finish(self) -> Result<ArrayRef, String> {
        Ok(match self {
            DirectCol::Utf8(mut b) => Arc::new(b.finish()),
            DirectCol::Int(mut b) => Arc::new(b.finish()),
            DirectCol::Float(mut b) => Arc::new(b.finish()),
            DirectCol::Bool(mut b) => Arc::new(b.finish()),
            DirectCol::Null(n) => Arc::new(NullArray::new(n)),
            DirectCol::List {
                field,
                offsets,
                mut valid,
                items,
            } => {
                let nulls = valid.finish().filter(|n| n.null_count() > 0);
                Arc::new(
                    ListArray::try_new(
                        field,
                        OffsetBuffer::new(offsets.into()),
                        items.finish()?,
                        nulls,
                    )
                    .map_err(|e| e.to_string())?,
                )
            }
            DirectCol::Struct {
                fields,
                mut valid,
                len,
                children,
            } => {
                let nulls = valid.finish().filter(|n| n.null_count() > 0);
                Arc::new(Self::finish_struct(fields, nulls, len, children)?)
            }
            DirectCol::Map {
                field,
                offsets,
                mut valid,
                keys,
                values,
            } => {
                let DataType::Struct(entry) = field.data_type() else {
                    return Err("map entry not struct".into());
                };
                let len = keys.len();
                let entries =
                    Self::finish_struct(entry.clone(), None, len, vec![DirectCol::Utf8(keys), *values])?;
                let nulls = valid.finish().filter(|n| n.null_count() > 0);
                Arc::new(
                    MapArray::try_new(
                        field,
                        OffsetBuffer::new(offsets.into()),
                        entries,
                        nulls,
                        false,
                    )
                    .map_err(|e| e.to_string())?,
                )
            }
        })
    }

    pub(crate) fn finish_struct_root(self) -> Result<StructArray, String> {
        let DirectCol::Struct {
            fields,
            mut valid,
            len,
            children,
        } = self
        else {
            return Err("root not struct".into());
        };
        let nulls = valid.finish().filter(|n| n.null_count() > 0);
        Self::finish_struct(fields, nulls, len, children)
    }

    fn finish_struct(
        fields: Fields,
        nulls: Option<NullBuffer>,
        len: usize,
        children: Vec<DirectCol>,
    ) -> Result<StructArray, String> {
        let cols = children
            .into_iter()
            .map(|mut c| {
                c.pad(len);
                c.finish()
            })
            .collect::<Result<Vec<_>, _>>()?;
        if cols.is_empty() {
            return Ok(StructArray::new_empty_fields(len, nulls));
        }
        StructArray::try_new(fields, cols, nulls).map_err(|e| e.to_string())
    }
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
        let n: Number = serde_json::from_str(token).map_err(|_| StreamBail)?;
        Ok(ScannedNum::Other(n))
    }

    pub(crate) fn skip_value(&mut self, depth: usize) -> Result<(), StreamBail> {
        if depth > MAX_DEPTH {
            return Err(StreamBail);
        }
        match self.peek() {
            Some(b'{') => {
                self.i += 1;
                self.ws();
                if self.peek() == Some(b'}') {
                    self.i += 1;
                    return Ok(());
                }
                loop {
                    self.ws();
                    let _ = self.scan_string()?;
                    self.ws();
                    self.expect(b':')?;
                    self.ws();
                    self.skip_value(depth + 1)?;
                    self.ws();
                    match self.peek() {
                        Some(b',') => self.i += 1,
                        Some(b'}') => {
                            self.i += 1;
                            return Ok(());
                        }
                        _ => return Err(StreamBail),
                    }
                }
            }
            Some(b'[') => {
                self.i += 1;
                self.ws();
                if self.peek() == Some(b']') {
                    self.i += 1;
                    return Ok(());
                }
                loop {
                    self.ws();
                    self.skip_value(depth + 1)?;
                    self.ws();
                    match self.peek() {
                        Some(b',') => self.i += 1,
                        Some(b']') => {
                            self.i += 1;
                            return Ok(());
                        }
                        _ => return Err(StreamBail),
                    }
                }
            }
            Some(b'"') => {
                let _ = self.scan_string()?;
                Ok(())
            }
            Some(b't') => self.literal(b"true"),
            Some(b'f') => self.literal(b"false"),
            Some(b'n') => self.literal(b"null"),
            Some(b'-' | b'0'..=b'9') => {
                let _ = self.scan_number()?;
                Ok(())
            }
            _ => Err(StreamBail),
        }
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

/// Decode a batch of rows straight from `&str` into a `StructArray` using `DirectRecord`
/// (zero `Value`, zero `NormalisePlan`, zero `Vec<Tok>`). Returns `None` if any row
/// requires full fallback (duplicate key, coercion, active pruning, syntax error, overflow).
pub(crate) fn decode_chunk_direct(
    root: &DirectRecord,
    fields: &Fields,
    cfg: &NormaliseConfig,
    rows: &[Option<&str>],
) -> Option<StructArray> {
    if fields.is_empty() || cfg.map_encoding == MapEncoding::Entries || root.has_pruning {
        return None;
    }
    let root_dt = DataType::Struct(fields.clone());
    let mut col = DirectCol::new(&root_dt)?;
    let wrap_slot = match &cfg.wrap_root {
        Some(name) => Some(root.find_slot(name, 0)?),
        None => None,
    };
    let mut key_buf = String::new();
    let mut map_keys: Vec<Cow<'_, str>> = Vec::new();
    let mut map_seen: Vec<FxHashSet<Cow<'_, str>>> = Vec::new();

    for opt_row in rows {
        let Some(row) = opt_row else {
            col.append_nulls(1);
            continue;
        };
        let mut sc = FastScanner::new(row);
        sc.ws();
        if let Some(slot) = wrap_slot {
            let DirectCol::Struct {
                valid,
                len,
                children,
                ..
            } = &mut col
            else {
                return None;
            };
            let target_row = *len;
            children[slot].pad(target_row);
            decode_direct_value(
                &mut sc,
                &root.fields[slot].node,
                &mut children[slot],
                cfg,
                0,
                &mut key_buf,
                &mut map_keys,
                &mut map_seen,
                0,
            )
            .ok()?;
            sc.end().ok()?;
            valid.append_non_null();
            *len += 1;
        } else {
            if sc.peek() != Some(b'{') {
                return None;
            }
            decode_direct_record(
                &mut sc,
                root,
                &mut col,
                cfg,
                0,
                &mut key_buf,
                &mut map_keys,
                &mut map_seen,
                0,
            )
            .ok()?;
            sc.end().ok()?;
        }
    }
    col.finish_struct_root().ok()
}

#[allow(clippy::too_many_arguments)]
fn decode_direct_value<'r>(
    sc: &mut FastScanner<'r>,
    node: &DirectNode,
    col: &mut DirectCol,
    cfg: &NormaliseConfig,
    depth: usize,
    key_buf: &mut String,
    map_keys: &mut Vec<Cow<'r, str>>,
    map_seen: &mut Vec<FxHashSet<Cow<'r, str>>>,
    map_depth: usize,
) -> Result<(), StreamBail> {
    if depth > MAX_DEPTH {
        return Err(StreamBail);
    }
    match sc.peek() {
        Some(b'n') => {
            sc.literal(b"null")?;
            if node.null_is_null() {
                col.append_nulls(1);
                Ok(())
            } else {
                // Non-nullable record receiving null: valid struct of nulls -> bail to exact path
                Err(StreamBail)
            }
        }
        Some(b'"') => {
            let (s, e, esc) = sc.scan_string()?;
            let raw = &sc.row[s..e];
            match node {
                DirectNode::String { .. } => {
                    let DirectCol::Utf8(b) = col else {
                        return Err(StreamBail);
                    };
                    push_str_builder(b, raw, esc)
                }
                DirectNode::NullOnly { .. } => {
                    col.append_nulls(1);
                    Ok(())
                }
                _ => Err(StreamBail),
            }
        }
        Some(b't') => {
            sc.literal(b"true")?;
            match node {
                DirectNode::Boolean { .. } => {
                    let DirectCol::Bool(b) = col else {
                        return Err(StreamBail);
                    };
                    b.append_value(true);
                    Ok(())
                }
                DirectNode::NullOnly { .. } => {
                    col.append_nulls(1);
                    Ok(())
                }
                _ => Err(StreamBail),
            }
        }
        Some(b'f') => {
            sc.literal(b"false")?;
            match node {
                DirectNode::Boolean { .. } => {
                    let DirectCol::Bool(b) = col else {
                        return Err(StreamBail);
                    };
                    b.append_value(false);
                    Ok(())
                }
                DirectNode::NullOnly { .. } => {
                    col.append_nulls(1);
                    Ok(())
                }
                _ => Err(StreamBail),
            }
        }
        Some(b'-' | b'0'..=b'9') => {
            let n = sc.scan_number()?;
            match node {
                DirectNode::Int { .. } => {
                    let DirectCol::Int(b) = col else {
                        return Err(StreamBail);
                    };
                    b.append_option(n.as_i64());
                    Ok(())
                }
                DirectNode::Float { .. } => {
                    let DirectCol::Float(b) = col else {
                        return Err(StreamBail);
                    };
                    b.append_option(n.as_f64());
                    Ok(())
                }
                DirectNode::NullOnly { .. } => {
                    col.append_nulls(1);
                    Ok(())
                }
                _ => Err(StreamBail),
            }
        }
        Some(b'[') => {
            let DirectNode::Array { items, .. } = node else {
                return Err(StreamBail);
            };
            let DirectCol::List {
                offsets,
                valid,
                items: item_col,
                ..
            } = col
            else {
                return Err(StreamBail);
            };
            sc.i += 1;
            sc.ws();
            if sc.peek() == Some(b']') {
                sc.i += 1;
                if cfg.empty_as_null {
                    offsets.push(*offsets.last().unwrap());
                    valid.append_null();
                } else {
                    push_offset_checked(offsets, 0)?;
                    valid.append_non_null();
                }
                return Ok(());
            }
            let mut count = 0usize;
            loop {
                sc.ws();
                decode_direct_value(
                    sc,
                    items,
                    item_col,
                    cfg,
                    depth + 1,
                    key_buf,
                    map_keys,
                    map_seen,
                    map_depth,
                )?;
                count += 1;
                sc.ws();
                match sc.peek() {
                    Some(b',') => sc.i += 1,
                    Some(b']') => {
                        sc.i += 1;
                        break;
                    }
                    _ => return Err(StreamBail),
                }
            }
            push_offset_checked(offsets, count)?;
            valid.append_non_null();
            Ok(())
        }
        Some(b'{') => match node {
            DirectNode::Record { record, .. } => decode_direct_record(
                sc, record, col, cfg, depth, key_buf, map_keys, map_seen, map_depth,
            ),
            DirectNode::Map { values, .. } => decode_direct_map(
                sc, values, col, cfg, depth, key_buf, map_keys, map_seen, map_depth,
            ),
            DirectNode::NullOnly { .. } => {
                sc.skip_value(depth)?;
                col.append_nulls(1);
                Ok(())
            }
            _ => Err(StreamBail),
        },
        _ => Err(StreamBail),
    }
}

#[allow(clippy::too_many_arguments)]
fn decode_direct_record<'r>(
    sc: &mut FastScanner<'r>,
    record: &DirectRecord,
    col: &mut DirectCol,
    cfg: &NormaliseConfig,
    depth: usize,
    key_buf: &mut String,
    map_keys: &mut Vec<Cow<'r, str>>,
    map_seen: &mut Vec<FxHashSet<Cow<'r, str>>>,
    map_depth: usize,
) -> Result<(), StreamBail> {
    if depth + 1 > MAX_DEPTH {
        return Err(StreamBail);
    }
    let DirectCol::Struct {
        valid,
        len,
        children,
        ..
    } = col
    else {
        return Err(StreamBail);
    };
    let target_row = *len;
    sc.i += 1;
    sc.ws();
    if sc.peek() == Some(b'}') {
        sc.i += 1;
        if record.has_non_nullable_record_child {
            return Err(StreamBail);
        }
        valid.append_non_null();
        *len += 1;
        return Ok(());
    }

    let mut seen_lo: u64 = 0;
    let mut seen_hi: Vec<u64> = if record.fields.len() > 64 {
        vec![0u64; (record.fields.len() - 64).div_ceil(64)]
    } else {
        Vec::new()
    };
    let mut hint = 0usize;
    loop {
        sc.ws();
        let (ks, ke, kesc) = sc.scan_string()?;
        let key: &str = if kesc {
            key_buf.clear();
            unescape_into(&sc.row[ks..ke], key_buf);
            key_buf.as_str()
        } else {
            &sc.row[ks..ke]
        };
        if record.is_pruned_key(key) {
            return Err(StreamBail);
        }
        let slot = record.find_slot(key, hint);
        sc.ws();
        sc.expect(b':')?;
        sc.ws();
        if let Some(idx) = slot {
            hint = idx + 1;
            if idx < 64 {
                let bit = 1u64 << idx;
                if seen_lo & bit != 0 {
                    return Err(StreamBail); // duplicate key (SE-5)
                }
                seen_lo |= bit;
            } else {
                let wi = (idx - 64) / 64;
                let bit = 1u64 << ((idx - 64) % 64);
                if seen_hi[wi] & bit != 0 {
                    return Err(StreamBail);
                }
                seen_hi[wi] |= bit;
            }
            children[idx].pad(target_row);
            decode_direct_value(
                sc,
                &record.fields[idx].node,
                &mut children[idx],
                cfg,
                depth + 1,
                key_buf,
                map_keys,
                map_seen,
                map_depth,
            )?;
        } else {
            // Extra key not in record schema: validate and skip
            sc.skip_value(depth + 1)?;
        }
        sc.ws();
        match sc.peek() {
            Some(b',') => sc.i += 1,
            Some(b'}') => {
                sc.i += 1;
                break;
            }
            _ => return Err(StreamBail),
        }
    }
    if record.has_non_nullable_record_child {
        for (idx, f) in record.fields.iter().enumerate() {
            if !f.node.null_is_null() {
                let present = if idx < 64 {
                    (seen_lo & (1u64 << idx)) != 0
                } else {
                    (seen_hi[(idx - 64) / 64] & (1u64 << ((idx - 64) % 64))) != 0
                };
                if !present {
                    return Err(StreamBail);
                }
            }
        }
    }
    valid.append_non_null();
    *len += 1;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn decode_direct_map<'r>(
    sc: &mut FastScanner<'r>,
    values_node: &DirectNode,
    col: &mut DirectCol,
    cfg: &NormaliseConfig,
    depth: usize,
    key_buf: &mut String,
    map_keys: &mut Vec<Cow<'r, str>>,
    map_seen: &mut Vec<FxHashSet<Cow<'r, str>>>,
    map_depth: usize,
) -> Result<(), StreamBail> {
    if depth + 1 > MAX_DEPTH {
        return Err(StreamBail);
    }
    sc.i += 1;
    sc.ws();
    if sc.peek() == Some(b'}') {
        sc.i += 1;
        match col {
            DirectCol::List { offsets, valid, .. } | DirectCol::Map { offsets, valid, .. } => {
                if cfg.empty_as_null {
                    offsets.push(*offsets.last().unwrap());
                    valid.append_null();
                } else {
                    push_offset_checked(offsets, 0)?;
                    valid.append_non_null();
                }
                return Ok(());
            }
            _ => return Err(StreamBail),
        }
    }

    let keys_start = map_keys.len();
    let mut using_set = false;
    let mut count = 0usize;
    loop {
        sc.ws();
        let (ks, ke, kesc) = sc.scan_string()?;
        let raw_k = &sc.row[ks..ke];
        let k_cow: Cow<'r, str> = if kesc {
            let mut s = String::with_capacity(raw_k.len());
            unescape_into(raw_k, &mut s);
            Cow::Owned(s)
        } else {
            Cow::Borrowed(raw_k)
        };
        // Duplicate key check (SE-5)
        if using_set {
            if !map_seen[map_depth].insert(k_cow.clone()) {
                map_keys.truncate(keys_start);
                return Err(StreamBail);
            }
        } else if count < 16 {
            if map_keys[keys_start..].contains(&k_cow) {
                map_keys.truncate(keys_start);
                return Err(StreamBail);
            }
            map_keys.push(k_cow.clone());
        } else {
            if map_seen.len() <= map_depth {
                map_seen.resize_with(map_depth + 1, FxHashSet::default);
            }
            let set = &mut map_seen[map_depth];
            set.clear();
            for prev in map_keys.drain(keys_start..) {
                set.insert(prev);
            }
            using_set = true;
            if !set.insert(k_cow.clone()) {
                return Err(StreamBail);
            }
        }

        sc.ws();
        sc.expect(b':')?;
        sc.ws();

        match col {
            DirectCol::Map { keys, values, .. } => {
                push_str_builder(keys, raw_k, kesc)?;
                decode_direct_value(
                    sc,
                    values_node,
                    values,
                    cfg,
                    depth + 1,
                    key_buf,
                    map_keys,
                    map_seen,
                    map_depth + 1,
                )?;
            }
            DirectCol::List { items, .. } => {
                let DirectCol::Struct {
                    valid: entry_valid,
                    len: entry_len,
                    children,
                    ..
                } = items.as_mut()
                else {
                    return Err(StreamBail);
                };
                let [DirectCol::Utf8(keys), val_col] = &mut children[..] else {
                    return Err(StreamBail);
                };
                push_str_builder(keys, raw_k, kesc)?;
                decode_direct_value(
                    sc,
                    values_node,
                    val_col,
                    cfg,
                    depth + 1,
                    key_buf,
                    map_keys,
                    map_seen,
                    map_depth + 1,
                )?;
                entry_valid.append_non_null();
                *entry_len += 1;
            }
            _ => return Err(StreamBail),
        }
        count += 1;
        sc.ws();
        match sc.peek() {
            Some(b',') => sc.i += 1,
            Some(b'}') => {
                sc.i += 1;
                break;
            }
            _ => {
                map_keys.truncate(keys_start);
                return Err(StreamBail);
            }
        }
    }
    map_keys.truncate(keys_start);

    match col {
        DirectCol::List { offsets, valid, .. } | DirectCol::Map { offsets, valid, .. } => {
            push_offset_checked(offsets, count)?;
            valid.append_non_null();
            Ok(())
        }
        _ => Err(StreamBail),
    }
}

/// Shared fallback batch decoder holding pre-compiled `TypedPlan` borrowing `&NormalisePlan`
/// ONCE outside parallel chunk loops (eliminating redundant per-chunk schema compilation).
pub(crate) struct FallbackDecoder<'a, 's> {
    plan: &'a NormalisePlan<'s>,
    typed: Option<crate::normalise::TypedPlan<'a>>,
    fields: Fields,
}

impl<'a, 's> FallbackDecoder<'a, 's> {
    pub(crate) fn new(
        plan: &'a NormalisePlan<'s>,
        fields: &Fields,
        streamed: bool,
    ) -> Self {
        let typed = plan.to_typed(fields, false, streamed);
        Self {
            plan,
            typed,
            fields: fields.clone(),
        }
    }

    pub(crate) fn decode_chunk(
        &self,
        chunk: &[Option<&str>],
        first_row: usize,
    ) -> Result<(StructArray, Vec<PrunedValue>), String> {
        if let Some(ref typed) = self.typed {
            if let Some((array, pruned)) = typed.normalise(chunk, first_row) {
                return Ok((array, pruned));
            }
        }
        let mut rows = Vec::with_capacity(chunk.len());
        let mut all_pruned = Vec::new();
        for (i, s) in chunk.iter().enumerate() {
            let Some(s) = s else {
                rows.push(Value::Null);
                continue;
            };
            let v = serde_json::from_str(s).unwrap_or(Value::Null);
            let (norm, mut pruned) = self.plan.normalise(v);
            for p in &mut pruned {
                p.row = first_row + i;
            }
            all_pruned.extend(pruned);
            rows.push(norm);
        }
        let array = values_to_struct_array(&rows, &self.fields)?;
        Ok((array, all_pruned))
    }
}
