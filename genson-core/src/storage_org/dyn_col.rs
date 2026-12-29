//! Org 3 (`DynColOnePass`): Single-pass schema-evolving columnar builder with late
//! zero-copy cross-block reconciliation.
//!
//! Eliminates both intermediate Stage 1 schema arenas (`RowStates`, `SchemaBuilder`) and
//! Stage 4's second full-corpus JSON lex pass by building Arrow column builders directly
//! during Pass 1 while tracking exact Layer-1 schema summaries (`field_names` in first-seen
//! order, `required` bitmasks, `saw_null`, `Int -> Float` lossless promotion [SE-6],
//! `NullOnly -> T` upgrade, `EmptyList -> List<T>`, and pre-classified `Map` streaming).
//!
//! After all parallel blocks complete:
//! 1. Merge only the `B` tiny block schemas in exact order `0..B-1` into a `Dag`.
//! 2. Run exact `OnDag::rewrite_objects` + `DirectPipeIR` compilation.
//! 3. Reconcile each block's `DynNode` in parallel:
//!    - Zero-copy O(num_fields) field-pointer permutation & null padding for Record drift (SE-8),
//!    - O(block_len) `Int64 -> Float64` cast for cross-block numeric widening (SE-6),
//!    - Per-block fallback ONLY where S2 performs a non-monotonic structural rewrite
//!      (e.g., Struct -> Map [SE-1], multi-type union, duplicate keys [SE-5], active `prune`),
//!      never re-running Stage 1 inference.

use super::direct_pipe::{
    compile_from_dag, decode_chunk_direct, decode_chunk_fallback,
    materialize_avro_value_for_fallback, push_offset_checked, push_str_builder, DirectNode,
    DirectRecord, FastScanner, StreamBail,
};
use super::{run_direct_pipe, ColdPipeOutput, OrgStats};
use crate::dag::{kw, Dag, Id};
use crate::genson_rs::{build_json_schema_into, get_builder, BuildConfig, SchemaBuilder};
use crate::normalise::{MapEncoding, NormaliseConfig, PrunedValue};
use crate::schema::core::SchemaInferenceConfig;
use crate::schema::{infer_to_rewritten_dag, rewrite_dag_root};
use crate::tape::{unescape_into, MAX_DEPTH};
use arrow::array::builder::{
    ArrayBuilder, BooleanBuilder, Float64Builder, Int64Builder, NullBufferBuilder, StringBuilder,
};
use arrow::array::{new_null_array, Array, ArrayRef, ListArray, MapArray, StructArray};
use arrow::buffer::{NullBuffer, OffsetBuffer};
use arrow::datatypes::{DataType, Fields};
use rayon::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet};
use std::borrow::Cow;
use std::collections::HashSet;
use std::sync::Arc;

// ---------------------------------------------------------------------------
// 1. Lightweight Map-Path Hint Tree (strictly advisory; verified by S2 + reconcile)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
enum MapHint {
    Any,
    Map {
        forced: bool,
        values: Box<MapHint>,
    },
    List(Box<MapHint>),
    Record(FxHashMap<Box<str>, MapHint>),
}

impl MapHint {
    fn from_direct_record(rec: &DirectRecord, infer_cfg: &SchemaInferenceConfig) -> Self {
        let mut map = FxHashMap::default();
        for f in &rec.fields {
            let forced = infer_cfg
                .force_field_types
                .get(f.name.as_ref())
                .map(String::as_str)
                == Some("map");
            map.insert(
                f.name.clone(),
                Self::from_direct_node(&f.node, forced, infer_cfg),
            );
        }
        MapHint::Record(map)
    }

    fn from_direct_node(
        node: &DirectNode,
        forced: bool,
        infer_cfg: &SchemaInferenceConfig,
    ) -> Self {
        match node {
            DirectNode::Map { values, .. } => {
                // Under unify_maps with complex record/array values, skip Map hint to respect SE-9
                let complex_unify = infer_cfg.unify_maps
                    && !matches!(
                        values.as_ref(),
                        DirectNode::String { .. }
                            | DirectNode::Int { .. }
                            | DirectNode::Float { .. }
                            | DirectNode::Boolean { .. }
                            | DirectNode::NullOnly { .. }
                    );
                if complex_unify {
                    MapHint::Any
                } else {
                    MapHint::Map {
                        forced,
                        values: Box::new(Self::from_direct_node(values, false, infer_cfg)),
                    }
                }
            }
            DirectNode::Array { items, .. } => {
                MapHint::List(Box::new(Self::from_direct_node(items, false, infer_cfg)))
            }
            DirectNode::Record { record, .. } => Self::from_direct_record(record, infer_cfg),
            _ => MapHint::Any,
        }
    }

    fn child_for_field(&self, name: &str, infer_cfg: &SchemaInferenceConfig) -> MapHint {
        if infer_cfg.force_field_types.get(name).map(String::as_str) == Some("map") {
            if let MapHint::Record(m) = self {
                if let Some(h) = m.get(name) {
                    return h.clone();
                }
            }
            return MapHint::Map {
                forced: true,
                values: Box::new(MapHint::Any),
            };
        }
        match self {
            MapHint::Record(m) => m.get(name).cloned().unwrap_or(MapHint::Any),
            _ => MapHint::Any,
        }
    }

    fn child_for_list(&self) -> &MapHint {
        match self {
            MapHint::List(inner) => inner,
            _ => &MapHint::Any,
        }
    }

    fn child_for_map(&self) -> &MapHint {
        match self {
            MapHint::Map { values, .. } => values,
            _ => &MapHint::Any,
        }
    }
}

// ---------------------------------------------------------------------------
// 2. Evolving Schema-Carrying Columnar Representation (`DynNode`)
// ---------------------------------------------------------------------------

enum DynNode {
    /// Only nulls (or 0 elements) seen so far.
    NullOnly { len: usize, saw_null: bool },
    Bool { b: BooleanBuilder, saw_null: bool },
    Int { b: Int64Builder, saw_null: bool },
    Float { b: Float64Builder, saw_null: bool },
    Utf8 { b: StringBuilder, saw_null: bool },
    List {
        offsets: Vec<i32>,
        valid: NullBufferBuilder,
        items: Box<DynNode>,
        saw_null: bool,
        saw_non_empty: bool,
    },
    Map {
        offsets: Vec<i32>,
        valid: NullBufferBuilder,
        keys: StringBuilder,
        values: Box<DynNode>,
        saw_null: bool,
        forced: bool,
    },
    Struct {
        len: usize,
        valid: NullBufferBuilder,
        saw_null: bool,
        field_names: Vec<Box<str>>,
        children: Vec<DynNode>,
        field_index: Option<FxHashMap<Box<str>, usize>>,
        req_lo: u64,
        req_hi: Vec<u64>,
        obj_count: usize,
        saw_empty_obj: bool,
    },
}

impl DynNode {
    fn new_null(len: usize, saw_null: bool) -> Self {
        DynNode::NullOnly { len, saw_null }
    }

    fn new_struct() -> Self {
        DynNode::Struct {
            len: 0,
            valid: NullBufferBuilder::new(0),
            saw_null: false,
            field_names: Vec::new(),
            children: Vec::new(),
            field_index: None,
            req_lo: 0,
            req_hi: Vec::new(),
            obj_count: 0,
            saw_empty_obj: false,
        }
    }

    fn new_map(forced: bool) -> Self {
        DynNode::Map {
            offsets: vec![0],
            valid: NullBufferBuilder::new(0),
            keys: StringBuilder::new(),
            values: Box::new(DynNode::new_null(0, false)),
            saw_null: false,
            forced,
        }
    }

    #[inline(always)]
    fn len(&self) -> usize {
        match self {
            DynNode::NullOnly { len, .. } => *len,
            DynNode::Bool { b, .. } => b.len(),
            DynNode::Int { b, .. } => b.len(),
            DynNode::Float { b, .. } => b.len(),
            DynNode::Utf8 { b, .. } => b.len(),
            DynNode::List { offsets, .. } | DynNode::Map { offsets, .. } => offsets.len() - 1,
            DynNode::Struct { len, .. } => *len,
        }
    }

    /// Append `n` nulls for missing field / null parent padding (does NOT set `saw_null`,
    /// which only records explicit JSON `null` values observed at this node).
    #[inline(always)]
    fn pad(&mut self, target_len: usize) {
        let missing = target_len - self.len();
        if missing == 0 {
            return;
        }
        match self {
            DynNode::NullOnly { len, .. } => *len += missing,
            DynNode::Bool { b, .. } => b.append_nulls(missing),
            DynNode::Int { b, .. } => b.append_nulls(missing),
            DynNode::Float { b, .. } => b.append_nulls(missing),
            DynNode::Utf8 { b, .. } => b.append_nulls(missing),
            DynNode::List { offsets, valid, .. } | DynNode::Map { offsets, valid, .. } => {
                let last = *offsets.last().unwrap();
                offsets.extend(std::iter::repeat_n(last, missing));
                valid.append_n_nulls(missing);
            }
            DynNode::Struct { valid, len, .. } => {
                valid.append_n_nulls(missing);
                *len += missing;
            }
        }
    }

    /// Append an explicit JSON `null` value (sets `saw_null = true`!).
    #[inline(always)]
    fn push_explicit_null(&mut self) -> Result<(), StreamBail> {
        match self {
            DynNode::NullOnly { len, saw_null } => {
                *len += 1;
                *saw_null = true;
            }
            DynNode::Bool { b, saw_null } => {
                b.append_null();
                *saw_null = true;
            }
            DynNode::Int { b, saw_null } => {
                b.append_null();
                *saw_null = true;
            }
            DynNode::Float { b, saw_null } => {
                b.append_null();
                *saw_null = true;
            }
            DynNode::Utf8 { b, saw_null } => {
                b.append_null();
                *saw_null = true;
            }
            DynNode::List {
                offsets,
                valid,
                saw_null,
                saw_non_empty,
                ..
            } => {
                // Guard `core.rs:289` nullable empty array rule: if a list has seen `[]` and
                // now sees `null` (with no non-empty items), bail so `avrotize` matches exactly!
                if !*saw_non_empty && offsets.len() > 1 {
                    return Err(StreamBail);
                }
                offsets.push(*offsets.last().unwrap());
                valid.append_null();
                *saw_null = true;
            }
            DynNode::Map {
                offsets,
                valid,
                saw_null,
                ..
            } => {
                offsets.push(*offsets.last().unwrap());
                valid.append_null();
                *saw_null = true;
            }
            DynNode::Struct {
                valid,
                len,
                saw_null,
                ..
            } => {
                valid.append_null();
                *len += 1;
                *saw_null = true;
            }
        }
        Ok(())
    }

    /// Lossless online widening `Int64 -> Float64` (SE-6).
    fn widen_int_to_float(&mut self) {
        let DynNode::Int { b, saw_null } = self else {
            unreachable!("widen_int_to_float on non-Int");
        };
        let arr = b.finish();
        let sn = *saw_null;
        let mut fb = Float64Builder::with_capacity(arr.len() + 16);
        for i in 0..arr.len() {
            if arr.is_null(i) {
                fb.append_null();
            } else {
                fb.append_value(arr.value(i) as f64);
            }
        }
        *self = DynNode::Float {
            b: fb,
            saw_null: sn,
        };
    }

    /// Extract a lightweight schema-only summary from this `DynNode` (zero buffer copies!).
    fn extract_schema(&self) -> DynSchema {
        match self {
            DynNode::NullOnly { saw_null, .. } => {
                if *saw_null {
                    DynSchema::NullOnly
                } else {
                    DynSchema::Empty
                }
            }
            DynNode::Bool { saw_null, .. } => DynSchema::Bool {
                saw_null: *saw_null,
            },
            DynNode::Int { saw_null, .. } => DynSchema::Int {
                saw_null: *saw_null,
            },
            DynNode::Float { saw_null, .. } => DynSchema::Float {
                saw_null: *saw_null,
            },
            DynNode::Utf8 { saw_null, .. } => DynSchema::String {
                saw_null: *saw_null,
            },
            DynNode::List {
                items,
                saw_null,
                saw_non_empty,
                ..
            } => DynSchema::List {
                items: Box::new(if *saw_non_empty {
                    items.extract_schema()
                } else {
                    DynSchema::Empty
                }),
                saw_null: *saw_null,
            },
            DynNode::Map {
                values,
                saw_null,
                forced,
                ..
            } => DynSchema::Map {
                values: Box::new(values.extract_schema()),
                saw_null: *saw_null,
                forced: *forced,
            },
            DynNode::Struct {
                field_names,
                children,
                req_lo,
                req_hi,
                saw_null,
                obj_count,
                ..
            } => {
                let mut fields = Vec::with_capacity(field_names.len());
                for (i, (name, child)) in field_names.iter().zip(children.iter()).enumerate() {
                    let req = if *obj_count == 0 {
                        false
                    } else if i < 64 {
                        (*req_lo & (1u64 << i)) != 0
                    } else {
                        (req_hi[(i - 64) / 64] & (1u64 << ((i - 64) % 64))) != 0
                    };
                    fields.push((name.clone(), child.extract_schema(), req));
                }
                DynSchema::Struct {
                    fields,
                    saw_null: *saw_null,
                    obj_count: *obj_count,
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// 3. Lightweight Per-Block Schema Summary & Exact Order-Preserving Merge
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
enum DynSchema {
    Empty,
    NullOnly,
    Bool { saw_null: bool },
    Int { saw_null: bool },
    Float { saw_null: bool },
    String { saw_null: bool },
    List {
        items: Box<DynSchema>,
        saw_null: bool,
    },
    Map {
        values: Box<DynSchema>,
        saw_null: bool,
        forced: bool,
    },
    Struct {
        fields: Vec<(Box<str>, DynSchema, bool)>,
        saw_null: bool,
        obj_count: usize,
    },
}

impl DynSchema {
    fn set_null(&mut self) {
        match self {
            DynSchema::Empty => *self = DynSchema::NullOnly,
            DynSchema::NullOnly => {}
            DynSchema::Bool { saw_null }
            | DynSchema::Int { saw_null }
            | DynSchema::Float { saw_null }
            | DynSchema::String { saw_null }
            | DynSchema::List { saw_null, .. }
            | DynSchema::Map { saw_null, .. }
            | DynSchema::Struct { saw_null, .. } => *saw_null = true,
        }
    }

    /// Merge `other` into `self` in exact block order. Returns `false` if a cross-block
    /// multi-type union or `Struct`/`Map` mismatch occurs (caller falls back to exact `SchemaBuilder`).
    fn merge_from(&mut self, other: DynSchema) -> bool {
        match (&mut *self, other) {
            (_, DynSchema::Empty) => true,
            (DynSchema::Empty, o) => {
                *self = o;
                true
            }
            (_, DynSchema::NullOnly) => {
                self.set_null();
                true
            }
            (DynSchema::NullOnly, mut o) => {
                o.set_null();
                *self = o;
                true
            }
            (DynSchema::Bool { saw_null: a }, DynSchema::Bool { saw_null: b }) => {
                *a |= b;
                true
            }
            (DynSchema::Int { saw_null: a }, DynSchema::Int { saw_null: b }) => {
                *a |= b;
                true
            }
            (DynSchema::Float { saw_null: a }, DynSchema::Float { saw_null: b }) => {
                *a |= b;
                true
            }
            (DynSchema::Int { saw_null: a }, DynSchema::Float { saw_null: b }) => {
                *self = DynSchema::Float { saw_null: *a || b };
                true
            }
            (DynSchema::Float { saw_null: a }, DynSchema::Int { saw_null: b }) => {
                *a |= b;
                true
            }
            (DynSchema::String { saw_null: a }, DynSchema::String { saw_null: b }) => {
                *a |= b;
                true
            }
            (
                DynSchema::List {
                    items: ia,
                    saw_null: sa,
                },
                DynSchema::List {
                    items: ib,
                    saw_null: sb,
                },
            ) => {
                *sa |= sb;
                ia.merge_from(*ib)
            }
            (
                DynSchema::Map {
                    values: va,
                    saw_null: sa,
                    forced: fa,
                },
                DynSchema::Map {
                    values: vb,
                    saw_null: sb,
                    forced: fb,
                },
            ) => {
                *sa |= sb;
                *fa |= fb;
                va.merge_from(*vb)
            }
            (
                DynSchema::Struct {
                    fields: fa,
                    saw_null: sa,
                    obj_count: ca,
                },
                DynSchema::Struct {
                    fields: fb,
                    saw_null: sb,
                    obj_count: cb,
                },
            ) => {
                *sa |= sb;
                if cb == 0 {
                    return true;
                }
                if *ca == 0 {
                    *fa = fb;
                    *ca = cb;
                    return true;
                }
                let idx_map: Option<FxHashMap<Box<str>, usize>> = (fa.len() > 8).then(|| {
                    fa.iter()
                        .enumerate()
                        .map(|(i, (k, _, _))| (k.clone(), i))
                        .collect()
                });
                let mut seen_in_b = vec![false; fa.len()];
                for (kb, vb, req_b) in fb {
                    let pos = match &idx_map {
                        Some(m) => m.get(kb.as_ref()).copied(),
                        None => fa.iter().position(|(ka, _, _)| ka == &kb),
                    };
                    match pos {
                        Some(p) => {
                            seen_in_b[p] = true;
                            fa[p].2 &= req_b;
                            if !fa[p].1.merge_from(vb) {
                                return false;
                            }
                        }
                        None => {
                            // New field introduced in later block: not required!
                            fa.push((kb, vb, false));
                        }
                    }
                }
                for (i, was_seen) in seen_in_b.into_iter().enumerate() {
                    if !was_seen {
                        fa[i].2 = false;
                    }
                }
                *ca += cb;
                true
            }
            _ => false,
        }
    }

    fn to_dag(&self, dag: &mut Dag) -> Option<Id> {
        self.to_dag_impl(dag, false)
    }

    fn to_dag_for_merge(&self, dag: &mut Dag) -> Option<Id> {
        self.to_dag_impl(dag, true)
    }

    fn to_dag_impl(&self, dag: &mut Dag, emit_empty_required: bool) -> Option<Id> {
        let make_type = |dag: &mut Dag, sym: crate::dag::Sym, saw_null: bool| -> Id {
            if saw_null && sym != kw::NULL {
                let n = dag.string(kw::NULL);
                let t = dag.string(sym);
                dag.array(&[n, t])
            } else {
                dag.string(sym)
            }
        };
        let wrap_anyof_null = |dag: &mut Dag, inner: Id, saw_null: bool| -> Id {
            if saw_null {
                let nt = dag.string(kw::NULL);
                let null_schema = dag.object(&[(kw::TYPE, nt)]);
                let branches = dag.array(&[inner, null_schema]);
                dag.object(&[(kw::ANY_OF, branches)])
            } else {
                inner
            }
        };
        Some(match self {
            DynSchema::Empty => dag.object(&[]),
            DynSchema::NullOnly => {
                let t = dag.string(kw::NULL);
                dag.object(&[(kw::TYPE, t)])
            }
            DynSchema::Bool { saw_null } => {
                let t = make_type(dag, kw::BOOLEAN, *saw_null);
                dag.object(&[(kw::TYPE, t)])
            }
            DynSchema::Int { saw_null } => {
                let t = make_type(dag, kw::INTEGER, *saw_null);
                dag.object(&[(kw::TYPE, t)])
            }
            DynSchema::Float { saw_null } => {
                let t = make_type(dag, kw::NUMBER, *saw_null);
                dag.object(&[(kw::TYPE, t)])
            }
            DynSchema::String { saw_null } => {
                let t = make_type(dag, kw::STRING, *saw_null);
                dag.object(&[(kw::TYPE, t)])
            }
            DynSchema::List { items, saw_null } => {
                let t = dag.string(kw::ARRAY);
                let iid = items.to_dag_impl(dag, emit_empty_required)?;
                let arr = dag.object(&[(kw::TYPE, t), (kw::ITEMS, iid)]);
                wrap_anyof_null(dag, arr, *saw_null)
            }
            DynSchema::Map {
                values, saw_null, ..
            } => {
                let t = dag.string(kw::OBJECT);
                let vid = match values.as_ref() {
                    DynSchema::Empty => {
                        let nt = dag.string(kw::NULL);
                        dag.object(&[(kw::TYPE, nt)])
                    }
                    other => other.to_dag_impl(dag, emit_empty_required)?,
                };
                let map_obj = dag.object(&[(kw::TYPE, t), (kw::ADDITIONAL_PROPERTIES, vid)]);
                wrap_anyof_null(dag, map_obj, *saw_null)
            }
            DynSchema::Struct {
                fields,
                saw_null,
                obj_count,
            } => {
                if fields.is_empty() {
                    if emit_empty_required && *obj_count > 0 {
                        let t = dag.string(kw::OBJECT);
                        let req_id = dag.array(&[]);
                        let rec = dag.object(&[(kw::TYPE, t), (kw::REQUIRED, req_id)]);
                        return Some(wrap_anyof_null(dag, rec, *saw_null));
                    }
                    let t = make_type(dag, kw::OBJECT, *saw_null);
                    return Some(dag.object(&[(kw::TYPE, t)]));
                }
                let t = dag.string(kw::OBJECT);
                let mut prop_entries = Vec::with_capacity(fields.len());
                let mut req_names: Vec<&str> = Vec::new();
                for (name, child, req) in fields {
                    let cid = child.to_dag_impl(dag, emit_empty_required)?;
                    let sym = dag.sym(name);
                    prop_entries.push((sym, cid));
                    if *req {
                        req_names.push(name);
                    }
                }
                let props_id = dag.object(&prop_entries);
                let mut entries = vec![(kw::TYPE, t), (kw::PROPERTIES, props_id)];
                if !req_names.is_empty() {
                    req_names.sort_unstable();
                    let req_ids: Vec<Id> = req_names.into_iter().map(|s| dag.str(s)).collect();
                    let req_id = dag.array(&req_ids);
                    entries.push((kw::REQUIRED, req_id));
                } else if emit_empty_required && *obj_count > 0 {
                    let req_id = dag.array(&[]);
                    entries.push((kw::REQUIRED, req_id));
                }
                let rec = dag.object(&entries);
                wrap_anyof_null(dag, rec, *saw_null)
            }
        })
    }
}

/// Remove synthetic empty `"required": []` entries introduced solely to force `ObjectStrategy::merge_required`
/// to intersect with the empty set during hybrid fast+fallback block merging, and re-collapse
/// `{"anyOf": [{"type": "object"}, {"type": "null"}]}` back to `{"type": ["null", "object"]}`.
fn strip_empty_required(dag: &mut Dag, id: Id) -> Id {
    if let Some(arr) = dag.as_array(id) {
        let items: Vec<Id> = arr.to_vec();
        let new_items: Vec<Id> = items
            .into_iter()
            .map(|c| strip_empty_required(dag, c))
            .collect();
        return dag.array(&new_items);
    }
    let Some(obj) = dag.as_object(id) else {
        return id;
    };
    let entries: Vec<(crate::dag::Sym, Id)> = obj.iter().collect();
    let mut new_entries = Vec::with_capacity(entries.len());
    for (k, v) in entries {
        if k == kw::REQUIRED && dag.as_array(v).is_some_and(|a| a.is_empty()) {
            continue;
        }
        let nv = strip_empty_required(dag, v);
        new_entries.push((k, nv));
    }
    // Check for `{"anyOf": [{"type": "object"}, {"type": "null"}]}` after stripping empty required
    if new_entries.len() == 1 && new_entries[0].0 == kw::ANY_OF {
        if let Some(&[a, b]) = dag.as_array(new_entries[0].1) {
            let a_is_bare_obj = dag.as_object(a).is_some_and(|o| {
                o.len() == 1 && dag.get(a, kw::TYPE).and_then(|t| dag.as_sym(t)) == Some(kw::OBJECT)
            });
            let b_is_bare_null = dag.as_object(b).is_some_and(|o| {
                o.len() == 1 && dag.get(b, kw::TYPE).and_then(|t| dag.as_sym(t)) == Some(kw::NULL)
            });
            if a_is_bare_obj && b_is_bare_null {
                let n = dag.string(kw::NULL);
                let o = dag.string(kw::OBJECT);
                let ty = dag.array(&[n, o]);
                return dag.object(&[(kw::TYPE, ty)]);
            }
        }
    }
    dag.object(&new_entries)
}

// ---------------------------------------------------------------------------
// 4. Single-Pass Ingestion Into `DynNode`
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn ingest_dyn_value<'r>(
    sc: &mut FastScanner<'r>,
    node: &mut DynNode,
    hint: &MapHint,
    infer_cfg: &SchemaInferenceConfig,
    norm_cfg: &NormaliseConfig,
    prune: &HashSet<String>,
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
            node.push_explicit_null()
        }
        Some(b'"') => {
            let (s, e, esc) = sc.scan_string()?;
            let raw = &sc.row[s..e];
            match node {
                DynNode::Utf8 { b, .. } => push_str_builder(b, raw, esc),
                DynNode::NullOnly { len, saw_null } => {
                    let mut b = StringBuilder::new();
                    if *len > 0 {
                        b.append_nulls(*len);
                    }
                    push_str_builder(&mut b, raw, esc)?;
                    *node = DynNode::Utf8 {
                        b,
                        saw_null: *saw_null,
                    };
                    Ok(())
                }
                _ => Err(StreamBail), // multi-type union -> block fallback
            }
        }
        Some(b't') => {
            sc.literal(b"true")?;
            match node {
                DynNode::Bool { b, .. } => {
                    b.append_value(true);
                    Ok(())
                }
                DynNode::NullOnly { len, saw_null } => {
                    let mut b = BooleanBuilder::new();
                    if *len > 0 {
                        b.append_nulls(*len);
                    }
                    b.append_value(true);
                    *node = DynNode::Bool {
                        b,
                        saw_null: *saw_null,
                    };
                    Ok(())
                }
                _ => Err(StreamBail),
            }
        }
        Some(b'f') => {
            sc.literal(b"false")?;
            match node {
                DynNode::Bool { b, .. } => {
                    b.append_value(false);
                    Ok(())
                }
                DynNode::NullOnly { len, saw_null } => {
                    let mut b = BooleanBuilder::new();
                    if *len > 0 {
                        b.append_nulls(*len);
                    }
                    b.append_value(false);
                    *node = DynNode::Bool {
                        b,
                        saw_null: *saw_null,
                    };
                    Ok(())
                }
                _ => Err(StreamBail),
            }
        }
        Some(b'-' | b'0'..=b'9') => {
            let n = sc.scan_number()?;
            if n.is_i64() {
                let v = n.as_i64().unwrap();
                match node {
                    DynNode::Int { b, .. } => {
                        b.append_value(v);
                        Ok(())
                    }
                    DynNode::Float { b, .. } => {
                        b.append_value(v as f64);
                        Ok(())
                    }
                    DynNode::NullOnly { len, saw_null } => {
                        let mut b = Int64Builder::new();
                        if *len > 0 {
                            b.append_nulls(*len);
                        }
                        b.append_value(v);
                        *node = DynNode::Int {
                            b,
                            saw_null: *saw_null,
                        };
                        Ok(())
                    }
                    _ => Err(StreamBail),
                }
            } else {
                let f = n.as_f64().ok_or(StreamBail)?;
                match node {
                    DynNode::Float { b, .. } => {
                        b.append_value(f);
                        Ok(())
                    }
                    DynNode::Int { .. } => {
                        // Online lossless Int64 -> Float64 widening (SE-6)!
                        node.widen_int_to_float();
                        let DynNode::Float { b, .. } = node else {
                            unreachable!()
                        };
                        b.append_value(f);
                        Ok(())
                    }
                    DynNode::NullOnly { len, saw_null } => {
                        let mut b = Float64Builder::new();
                        if *len > 0 {
                            b.append_nulls(*len);
                        }
                        b.append_value(f);
                        *node = DynNode::Float {
                            b,
                            saw_null: *saw_null,
                        };
                        Ok(())
                    }
                    _ => Err(StreamBail),
                }
            }
        }
        Some(b'[') => {
            if let DynNode::NullOnly { len, saw_null } = node {
                let l = *len;
                let sn = *saw_null;
                let mut offsets = Vec::with_capacity(l + 16);
                offsets.resize(l + 1, 0);
                let mut valid = NullBufferBuilder::new(l + 16);
                if l > 0 {
                    valid.append_n_nulls(l);
                }
                *node = DynNode::List {
                    offsets,
                    valid,
                    items: Box::new(DynNode::new_null(0, false)),
                    saw_null: sn,
                    saw_non_empty: false,
                };
            }
            let DynNode::List {
                offsets,
                valid,
                items,
                saw_null,
                saw_non_empty,
            } = node
            else {
                return Err(StreamBail);
            };
            sc.i += 1;
            sc.ws();
            if sc.peek() == Some(b']') {
                sc.i += 1;
                // Guard `core.rs:289` nullable-empty-array rule
                if *saw_null && !*saw_non_empty {
                    return Err(StreamBail);
                }
                if norm_cfg.empty_as_null {
                    offsets.push(*offsets.last().unwrap());
                    valid.append_null();
                } else {
                    push_offset_checked(offsets, 0)?;
                    valid.append_non_null();
                }
                return Ok(());
            }
            *saw_non_empty = true;
            let item_hint = hint.child_for_list();
            let mut count = 0usize;
            loop {
                sc.ws();
                ingest_dyn_value(
                    sc,
                    items,
                    item_hint,
                    infer_cfg,
                    norm_cfg,
                    prune,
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
        Some(b'{') => {
            if let DynNode::NullOnly { len, saw_null } = node {
                let l = *len;
                let sn = *saw_null;
                if let MapHint::Map { forced, .. } = hint {
                    let mut m = DynNode::new_map(*forced);
                    m.pad(l);
                    if let DynNode::Map { saw_null: msn, .. } = &mut m {
                        *msn = sn;
                    }
                    *node = m;
                } else {
                    let mut st = DynNode::new_struct();
                    st.pad(l);
                    if let DynNode::Struct { saw_null: ssn, .. } = &mut st {
                        *ssn = sn;
                    }
                    *node = st;
                }
            }
            match node {
                DynNode::Struct { .. } => ingest_dyn_struct(
                    sc, node, hint, infer_cfg, norm_cfg, prune, depth, key_buf, map_keys, map_seen,
                    map_depth,
                ),
                DynNode::Map { .. } => ingest_dyn_map(
                    sc, node, hint, infer_cfg, norm_cfg, prune, depth, key_buf, map_keys, map_seen,
                    map_depth,
                ),
                _ => Err(StreamBail),
            }
        }
        _ => Err(StreamBail),
    }
}

#[allow(clippy::too_many_arguments)]
fn ingest_dyn_struct<'r>(
    sc: &mut FastScanner<'r>,
    node: &mut DynNode,
    hint: &MapHint,
    infer_cfg: &SchemaInferenceConfig,
    norm_cfg: &NormaliseConfig,
    prune: &HashSet<String>,
    depth: usize,
    key_buf: &mut String,
    map_keys: &mut Vec<Cow<'r, str>>,
    map_seen: &mut Vec<FxHashSet<Cow<'r, str>>>,
    map_depth: usize,
) -> Result<(), StreamBail> {
    if depth + 1 > MAX_DEPTH {
        return Err(StreamBail);
    }
    let DynNode::Struct {
        len,
        valid,
        field_names,
        children,
        field_index,
        req_lo,
        req_hi,
        obj_count,
        saw_empty_obj,
        ..
    } = node
    else {
        return Err(StreamBail);
    };
    let target_row = *len;
    let is_first_obj = *obj_count == 0;
    sc.i += 1;
    sc.ws();
    if sc.peek() == Some(b'}') {
        sc.i += 1;
        *saw_empty_obj = true;
        *req_lo = 0;
        for w in req_hi.iter_mut() {
            *w = 0;
        }
        *obj_count += 1;
        valid.append_non_null();
        *len += 1;
        return Ok(());
    }

    let mut seen_lo: u64 = 0;
    let mut seen_hi: Vec<u64> = if field_names.len() > 64 {
        vec![0u64; (field_names.len() - 64).div_ceil(64)]
    } else {
        Vec::new()
    };
    let mut pos_hint = 0usize;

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
        if !prune.is_empty() && prune.contains(key) {
            return Err(StreamBail); // Active prune field -> block fallback for exact PrunedValue
        }
        if key.starts_with("#/") {
            return Err(StreamBail); // avrotize $defs pointer edge case
        }

        // Fast positional check (0 hashes on in-order keys!)
        let found = if let Some(nm) = field_names.get(pos_hint) {
            if nm.as_ref() == key {
                Some(pos_hint)
            } else if let Some(ref map) = field_index {
                map.get(key).copied()
            } else {
                field_names.iter().position(|n| n.as_ref() == key)
            }
        } else if let Some(ref map) = field_index {
            map.get(key).copied()
        } else {
            field_names.iter().position(|n| n.as_ref() == key)
        };

        let idx = match found {
            Some(i) => {
                // Duplicate key check (SE-5)
                if i < 64 {
                    let bit = 1u64 << i;
                    if seen_lo & bit != 0 {
                        return Err(StreamBail);
                    }
                    seen_lo |= bit;
                } else {
                    let wi = (i - 64) / 64;
                    let bit = 1u64 << ((i - 64) % 64);
                    if seen_hi.len() <= wi {
                        seen_hi.resize(wi + 1, 0);
                    }
                    if seen_hi[wi] & bit != 0 {
                        return Err(StreamBail);
                    }
                    seen_hi[wi] |= bit;
                }
                i
            }
            None => {
                // Monotonic field addition! O(1) lazy pad via `target_row`!
                let i = field_names.len();
                let owned: Box<str> = key.into();
                if let Some(ref mut map) = field_index {
                    map.insert(owned.clone(), i);
                }
                field_names.push(owned);
                children.push(DynNode::new_null(target_row, false));
                if field_index.is_none() && field_names.len() > 8 {
                    *field_index = Some(
                        field_names
                            .iter()
                            .enumerate()
                            .map(|(k, nm)| (nm.clone(), k))
                            .collect(),
                    );
                }
                if i < 64 {
                    let bit = 1u64 << i;
                    seen_lo |= bit;
                    if is_first_obj {
                        *req_lo |= bit;
                    }
                } else {
                    let wi = (i - 64) / 64;
                    let bit = 1u64 << ((i - 64) % 64);
                    if seen_hi.len() <= wi {
                        seen_hi.resize(wi + 1, 0);
                    }
                    seen_hi[wi] |= bit;
                    if req_hi.len() <= wi {
                        req_hi.resize(wi + 1, 0);
                    }
                    if is_first_obj {
                        req_hi[wi] |= bit;
                    }
                }
                i
            }
        };
        pos_hint = idx + 1;

        sc.ws();
        sc.expect(b':')?;
        sc.ws();

        children[idx].pad(target_row);
        let child_hint = hint.child_for_field(field_names[idx].as_ref(), infer_cfg);
        ingest_dyn_value(
            sc,
            &mut children[idx],
            &child_hint,
            infer_cfg,
            norm_cfg,
            prune,
            depth + 1,
            key_buf,
            map_keys,
            map_seen,
            map_depth,
        )?;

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

    if !is_first_obj {
        *req_lo &= seen_lo;
        for (wi, w) in req_hi.iter_mut().enumerate() {
            let sw = seen_hi.get(wi).copied().unwrap_or(0);
            *w &= sw;
        }
    }
    *obj_count += 1;
    valid.append_non_null();
    *len += 1;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn ingest_dyn_map<'r>(
    sc: &mut FastScanner<'r>,
    node: &mut DynNode,
    hint: &MapHint,
    infer_cfg: &SchemaInferenceConfig,
    norm_cfg: &NormaliseConfig,
    prune: &HashSet<String>,
    depth: usize,
    key_buf: &mut String,
    map_keys: &mut Vec<Cow<'r, str>>,
    map_seen: &mut Vec<FxHashSet<Cow<'r, str>>>,
    map_depth: usize,
) -> Result<(), StreamBail> {
    if depth + 1 > MAX_DEPTH {
        return Err(StreamBail);
    }
    let DynNode::Map {
        offsets,
        valid,
        keys,
        values,
        forced,
        ..
    } = node
    else {
        return Err(StreamBail);
    };
    let is_forced = *forced;
    sc.i += 1;
    sc.ws();
    if sc.peek() == Some(b'}') {
        sc.i += 1;
        if norm_cfg.empty_as_null {
            offsets.push(*offsets.last().unwrap());
            valid.append_null();
        } else {
            push_offset_checked(offsets, 0)?;
            valid.append_non_null();
        }
        return Ok(());
    }

    let val_hint = hint.child_for_map();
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
        if !infer_cfg.force_parent_field_types.is_empty()
            && infer_cfg
                .force_parent_field_types
                .contains_key(k_cow.as_ref())
        {
            map_keys.truncate(keys_start);
            return Err(StreamBail);
        }
        if !infer_cfg.no_unify.is_empty() && infer_cfg.no_unify.contains(k_cow.as_ref()) {
            map_keys.truncate(keys_start);
            return Err(StreamBail);
        }
        if using_set {
            if !map_seen[map_depth].insert(k_cow.clone()) {
                map_keys.truncate(keys_start);
                return Err(StreamBail);
            }
        } else if count < 16 {
            if map_keys[keys_start..].iter().any(|p| *p == k_cow) {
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
            for p in map_keys.drain(keys_start..) {
                set.insert(p);
            }
            using_set = true;
            if !set.insert(k_cow.clone()) {
                map_keys.truncate(keys_start);
                return Err(StreamBail);
            }
        }

        sc.ws();
        sc.expect(b':')?;
        sc.ws();

        // Soundness check for unforced maps when `unify_maps == false`:
        // guard `null` value or `Int -> Float` widening (see STORAGE-EFFECTS.md §3)
        let was_int = matches!(values.as_ref(), DynNode::Int { .. });
        if !is_forced && sc.peek() == Some(b'n') {
            map_keys.truncate(keys_start);
            return Err(StreamBail);
        }

        push_str_builder(keys, raw_k, kesc)?;
        ingest_dyn_value(
            sc,
            values,
            val_hint,
            infer_cfg,
            norm_cfg,
            prune,
            depth + 1,
            key_buf,
            map_keys,
            map_seen,
            map_depth + 1,
        )?;
        if !is_forced
            && !infer_cfg.unify_maps
            && was_int
            && matches!(values.as_ref(), DynNode::Float { .. })
        {
            map_keys.truncate(keys_start);
            return Err(StreamBail);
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
    push_offset_checked(offsets, count)?;
    valid.append_non_null();
    Ok(())
}

// ---------------------------------------------------------------------------
// 5. Zero-Copy Cross-Block Reconciliation (`DynNode` -> `ArrayRef` matching `DirectNode`)
// ---------------------------------------------------------------------------

/// Check whether `dyn_node` can be reconciled directly into `target` without re-lexing JSON.
fn can_reconcile(dyn_node: &DynNode, target: &DirectNode) -> bool {
    match (dyn_node, target) {
        (DynNode::NullOnly { .. }, _) => true,
        (DynNode::Bool { .. }, DirectNode::Boolean { .. }) => true,
        (DynNode::Int { .. }, DirectNode::Int { .. }) => true,
        (DynNode::Int { .. }, DirectNode::Float { .. }) => true, // SE-6 lossless cast!
        (DynNode::Float { .. }, DirectNode::Float { .. }) => true,
        (DynNode::Utf8 { .. }, DirectNode::String { .. }) => true,
        (DynNode::List { items, .. }, DirectNode::Array { items: t_items, .. }) => {
            can_reconcile(items, t_items)
        }
        (DynNode::Map { values, .. }, DirectNode::Map { values: t_vals, .. }) => {
            can_reconcile(values, t_vals)
        }
        (
            DynNode::Struct {
                field_names,
                children,
                ..
            },
            DirectNode::Record { record, .. },
        ) => {
            // Every field in block must exist in target (none pruned away), and reconcile recursively
            for (nm, ch) in field_names.iter().zip(children.iter()) {
                let Some(slot) = record.find_slot(nm.as_ref(), 0) else {
                    return false;
                };
                if !can_reconcile(ch, &record.fields[slot].node) {
                    return false;
                }
            }
            true
        }
        _ => false, // e.g., Struct vs Map (SE-1), scalar promotion, union -> per-block fallback!
    }
}

/// Build an all-null Arrow array matching `target`'s exact nullability contract:
/// non-nullable Records (`optional: false`) materialize as a non-null Struct (`nulls: None`)
/// whose children are all null (matching `values_to_struct_array` / `normalise.rs`).
fn new_null_for_target(
    target: &DirectNode,
    target_dt: &DataType,
    len: usize,
) -> Result<ArrayRef, String> {
    if let (
        DirectNode::Record {
            record,
            optional: false,
            ..
        },
        DataType::Struct(fields),
    ) = (target, target_dt)
    {
        if fields.is_empty() {
            return Ok(Arc::new(StructArray::new_empty_fields(len, None)));
        }
        let mut cols = Vec::with_capacity(fields.len());
        for (f, tf) in record.fields.iter().zip(fields.iter()) {
            cols.push(new_null_for_target(&f.node, tf.data_type(), len)?);
        }
        return StructArray::try_new(fields.clone(), cols, None)
            .map(|a| Arc::new(a) as ArrayRef)
            .map_err(|e| e.to_string());
    }
    Ok(new_null_array(target_dt, len))
}

/// Reconcile `dyn_node` (already verified by `can_reconcile`) into an exact Arrow `ArrayRef`
/// matching `target_dt` and `target`!
fn reconcile_node(
    dyn_node: DynNode,
    target: &DirectNode,
    target_dt: &DataType,
    native_map: bool,
) -> Result<ArrayRef, String> {
    match (dyn_node, target, target_dt) {
        (DynNode::NullOnly { len, .. }, target, dt) => new_null_for_target(target, dt, len),
        (DynNode::Bool { mut b, .. }, DirectNode::Boolean { .. }, DataType::Boolean) => {
            Ok(Arc::new(b.finish()))
        }
        (DynNode::Int { mut b, .. }, DirectNode::Int { .. }, DataType::Int64) => {
            Ok(Arc::new(b.finish()))
        }
        (DynNode::Int { mut b, .. }, DirectNode::Float { .. }, DataType::Float64) => {
            // SE-6: exact IEEE-754 cast on this single leaf column (zero JSON re-lexing!)
            let arr = b.finish();
            let mut fb = Float64Builder::with_capacity(arr.len());
            for i in 0..arr.len() {
                if arr.is_null(i) {
                    fb.append_null();
                } else {
                    fb.append_value(arr.value(i) as f64);
                }
            }
            Ok(Arc::new(fb.finish()))
        }
        (DynNode::Float { mut b, .. }, DirectNode::Float { .. }, DataType::Float64) => {
            Ok(Arc::new(b.finish()))
        }
        (DynNode::Utf8 { mut b, .. }, DirectNode::String { .. }, DataType::Utf8) => {
            Ok(Arc::new(b.finish()))
        }
        (
            DynNode::List {
                offsets,
                mut valid,
                items,
                ..
            },
            DirectNode::Array { items: t_items, .. },
            DataType::List(field),
        ) => {
            let item_arr = reconcile_node(*items, t_items, field.data_type(), native_map)?;
            let nulls = valid.finish().filter(|n| n.null_count() > 0);
            Ok(Arc::new(
                ListArray::try_new(
                    field.clone(),
                    OffsetBuffer::new(offsets.into()),
                    item_arr,
                    nulls,
                )
                .map_err(|e| e.to_string())?,
            ))
        }
        (
            DynNode::Map {
                offsets,
                mut valid,
                mut keys,
                values,
                ..
            },
            DirectNode::Map { values: t_vals, .. },
            dt,
        ) => {
            let nulls = valid.finish().filter(|n| n.null_count() > 0);
            match dt {
                DataType::Map(entry_field, false) => {
                    let DataType::Struct(kv_fields) = entry_field.data_type() else {
                        return Err("map entries not struct".into());
                    };
                    let val_arr =
                        reconcile_node(*values, t_vals, kv_fields[1].data_type(), native_map)?;
                    let key_arr: ArrayRef = Arc::new(keys.finish());
                    let entries = StructArray::try_new(kv_fields.clone(), vec![key_arr, val_arr], None)
                        .map_err(|e| e.to_string())?;
                    Ok(Arc::new(
                        MapArray::try_new(
                            entry_field.clone(),
                            OffsetBuffer::new(offsets.into()),
                            entries,
                            nulls,
                            false,
                        )
                        .map_err(|e| e.to_string())?,
                    ))
                }
                DataType::List(entry_field) => {
                    let DataType::Struct(kv_fields) = entry_field.data_type() else {
                        return Err("kv entries not struct".into());
                    };
                    let val_arr =
                        reconcile_node(*values, t_vals, kv_fields[1].data_type(), native_map)?;
                    let key_arr: ArrayRef = Arc::new(keys.finish());
                    let entries: ArrayRef = Arc::new(
                        StructArray::try_new(kv_fields.clone(), vec![key_arr, val_arr], None)
                            .map_err(|e| e.to_string())?,
                    );
                    Ok(Arc::new(
                        ListArray::try_new(
                            entry_field.clone(),
                            OffsetBuffer::new(offsets.into()),
                            entries,
                            nulls,
                        )
                        .map_err(|e| e.to_string())?,
                    ))
                }
                _ => Err("unexpected map target type".into()),
            }
        }
        (
            DynNode::Struct {
                len,
                mut valid,
                field_names,
                children,
                ..
            },
            DirectNode::Record {
                record, optional, ..
            },
            DataType::Struct(target_fields),
        ) => {
            let nulls = if *optional {
                valid.finish().filter(|n| n.null_count() > 0)
            } else {
                let _ = valid.finish();
                None
            };
            let arr = reconcile_struct(
                len,
                nulls,
                field_names,
                children,
                record,
                target_fields,
                native_map,
            )?;
            Ok(Arc::new(arr))
        }
        _ => Err("reconcile mismatch".into()),
    }
}

/// Zero-copy O(num_fields) field-order permutation & missing-field null insertion (SE-8).
fn reconcile_struct(
    len: usize,
    nulls: Option<NullBuffer>,
    field_names: Vec<Box<str>>,
    children: Vec<DynNode>,
    target_rec: &DirectRecord,
    target_fields: &Fields,
    native_map: bool,
) -> Result<StructArray, String> {
    if target_fields.is_empty() {
        return Ok(StructArray::new_empty_fields(len, nulls));
    }
    let mut by_slot: Vec<Option<DynNode>> = (0..target_fields.len()).map(|_| None).collect();
    for (name, child) in field_names.into_iter().zip(children.into_iter()) {
        let slot = target_rec
            .find_slot(name.as_ref(), 0)
            .ok_or_else(|| format!("missing slot for {name}"))?;
        by_slot[slot] = Some(child);
    }
    let mut out_cols = Vec::with_capacity(target_fields.len());
    for (slot, (opt_child, tf)) in by_slot.into_iter().zip(target_fields.iter()).enumerate() {
        let col_arr = match opt_child {
            Some(mut ch) => {
                ch.pad(len);
                reconcile_node(ch, &target_rec.fields[slot].node, tf.data_type(), native_map)?
            }
            None => new_null_for_target(&target_rec.fields[slot].node, tf.data_type(), len)?,
        };
        out_cols.push(col_arr);
    }
    StructArray::try_new(target_fields.clone(), out_cols, nulls).map_err(|e| e.to_string())
}

// ---------------------------------------------------------------------------
// 6. Full Parallel Execution Driver (`run_dyn_col_one_pass`)
// ---------------------------------------------------------------------------

enum BlockOutcome {
    Fast {
        root: DynNode,
        schema: DynSchema,
    },
    /// Block hit duplicate key, union, syntax error, active prune, or map-homogeneity bail.
    /// Exact Layer-1 `SchemaBuilder` computed for ONLY this block (never re-inferring fast blocks).
    Fallback { builder: Option<SchemaBuilder> },
}

fn infer_block_fallback_builder(
    chunk: &[Option<&str>],
    cfg: &SchemaInferenceConfig,
) -> Result<Option<SchemaBuilder>, String> {
    let present: Vec<&str> = chunk
        .iter()
        .flatten()
        .copied()
        .filter(|s| !s.trim().is_empty())
        .collect();
    if present.is_empty() {
        return Ok(None);
    }
    let mut builder = get_builder(cfg.schema_uri.as_deref());
    let bcfg = BuildConfig {
        delimiter: cfg.delimiter,
        ignore_outer_array: cfg.ignore_outer_array,
    };
    let ndjson = cfg.delimiter == Some(b'\n');
    for s in present {
        // Validate via serde_json (matching prepare_json_bytes)
        if ndjson {
            for line in s.lines() {
                let t = line.trim();
                if !t.is_empty() {
                    let mut de = serde_json::Deserializer::from_str(t);
                    serde::de::IgnoredAny::deserialize(&mut de).map_err(|e| e.to_string())?;
                    de.end().map_err(|e| e.to_string())?;
                }
            }
        } else {
            let mut de = serde_json::Deserializer::from_str(s);
            serde::de::IgnoredAny::deserialize(&mut de).map_err(|e| e.to_string())?;
            de.end().map_err(|e| e.to_string())?;
        }
        let mut bytes = match &cfg.wrap_root {
            Some(field) => {
                let key = serde_json::to_string(field).unwrap();
                let mut w = Vec::with_capacity(s.len() + key.len() + 4);
                w.push(b'{');
                w.extend_from_slice(key.as_bytes());
                w.push(b':');
                w.extend_from_slice(s.as_bytes());
                w.push(b'}');
                w
            }
            None => s.as_bytes().to_vec(),
        };
        build_json_schema_into(&mut builder, &mut bytes, &bcfg);
    }
    Ok(Some(builder))
}

use serde::Deserialize as _;

/// Run Org 3 (`DynColOnePass`): single-pass schema-evolving columnar ingestion + late
/// zero-copy reconciliation + `DirectPipeIR`.
pub(crate) fn run_dyn_col_one_pass(
    rows: &[Option<&str>],
    infer_cfg: &SchemaInferenceConfig,
    norm_cfg: &NormaliseConfig,
    prune: &HashSet<String>,
) -> Result<ColdPipeOutput, String> {
    let native_map = norm_cfg.map_encoding == MapEncoding::Mapping;

    // Eligibility guard for single-pass ingestion
    let eligible = !rows.is_empty()
        && !infer_cfg.debug
        && matches!(infer_cfg.delimiter, None | Some(b'\n'))
        && norm_cfg.map_encoding != MapEncoding::Entries
        && !norm_cfg.coerce_string
        && infer_cfg.force_scalar_promotion.is_empty();

    if !eligible {
        return run_direct_pipe(rows, infer_cfg, norm_cfg, prune);
    }

    // Build advisory MapHint from static `force_field_types` + tiny 8-row sample probe
    let mut map_hint = MapHint::Any;
    {
        let mut probe: Vec<&str> = Vec::with_capacity(8);
        for s in rows.iter().flatten() {
            if !s.trim().is_empty() {
                probe.push(s);
                if probe.len() == 8 {
                    break;
                }
            }
        }
        if !probe.is_empty() {
            let mut pcfg = infer_cfg.clone();
            pcfg.avro = true;
            if let Ok((pdag, proot, _)) = infer_to_rewritten_dag(&probe, &pcfg) {
                if let Ok(pcomp) = compile_from_dag(&pdag, proot, &HashSet::new(), native_map) {
                    if pcomp.direct_admitted {
                        map_hint = MapHint::from_direct_record(&pcomp.root, infer_cfg);
                    }
                }
            }
        }
    }

    let ndjson = infer_cfg.delimiter == Some(b'\n');
    let batch_rows = rows
        .len()
        .div_ceil(rayon::current_num_threads() * 4)
        .max(1);

    // PASS 1: Single parallel pass simultaneously inferring block schema AND building Arrow buffers!
    let outcomes: Vec<Result<BlockOutcome, String>> = rows
        .par_chunks(batch_rows)
        .map(|chunk| {
            let mut root = DynNode::new_struct();
            let mut key_buf = String::new();
            let mut map_keys: Vec<Cow<'_, str>> = Vec::new();
            let mut map_seen: Vec<FxHashSet<Cow<'_, str>>> = Vec::new();
            let mut ok = true;

            for opt_row in chunk {
                let Some(raw) = opt_row else {
                    root.pad(root.len() + 1);
                    continue;
                };
                if raw.trim().is_empty() || (ndjson && raw.contains('\n')) {
                    ok = false;
                    break;
                }
                let mut sc = FastScanner::new(raw);
                sc.ws();
                let res = if let Some(ref field) = norm_cfg.wrap_root {
                    // Wrap row under single required field `field`
                    let DynNode::Struct {
                        len,
                        valid,
                        field_names,
                        children,
                        req_lo,
                        obj_count,
                        ..
                    } = &mut root
                    else {
                        unreachable!()
                    };
                    let target_row = *len;
                    if field_names.is_empty() {
                        field_names.push(field.as_str().into());
                        children.push(DynNode::new_null(target_row, false));
                        *req_lo = 1;
                    }
                    children[0].pad(target_row);
                    let ch_hint = map_hint.child_for_field(field.as_str(), infer_cfg);
                    let r = ingest_dyn_value(
                        &mut sc,
                        &mut children[0],
                        &ch_hint,
                        infer_cfg,
                        norm_cfg,
                        prune,
                        0,
                        &mut key_buf,
                        &mut map_keys,
                        &mut map_seen,
                        0,
                    )
                    .and_then(|_| sc.end());
                    if r.is_ok() {
                        *obj_count += 1;
                        valid.append_non_null();
                        *len += 1;
                    }
                    r
                } else if sc.peek() == Some(b'{') {
                    ingest_dyn_struct(
                        &mut sc,
                        &mut root,
                        &map_hint,
                        infer_cfg,
                        norm_cfg,
                        prune,
                        0,
                        &mut key_buf,
                        &mut map_keys,
                        &mut map_seen,
                        0,
                    )
                    .and_then(|_| sc.end())
                } else {
                    Err(StreamBail)
                };
                if res.is_err() {
                    ok = false;
                    break;
                }
            }

            if ok {
                let schema = root.extract_schema();
                Ok(BlockOutcome::Fast { root, schema })
            } else {
                // Drop partial buffers FIRST to keep peak live heap minimal!
                drop(root);
                let builder = infer_block_fallback_builder(chunk, infer_cfg)?;
                Ok(BlockOutcome::Fallback { builder })
            }
        })
        .collect();

    let mut outcomes: Vec<BlockOutcome> = outcomes.into_iter().collect::<Result<Vec<_>, _>>()?;
    let total_blocks = outcomes.len();

    // STAGE 2: Merge ONLY the B tiny per-block schemas in exact order 0..B-1!
    let all_fast = outcomes
        .iter()
        .all(|o| matches!(o, BlockOutcome::Fast { .. }));
    let merged_dag_pair: Option<(Dag, Id)> = if all_fast {
        let mut merged = DynSchema::Empty;
        let mut merge_ok = true;
        for o in &outcomes {
            if let BlockOutcome::Fast { schema, .. } = o {
                if !merged.merge_from(schema.clone()) {
                    merge_ok = false;
                    break;
                }
            }
        }
        if merge_ok {
            let mut dag = Dag::new();
            merged.to_dag(&mut dag).map(|raw_root| rewrite_dag_root(dag, raw_root, infer_cfg))
        } else {
            None
        }
    } else {
        None
    };

    // If any block fell back OR cross-block merge hit a multi-type union, merge block schemas
    // via exact `SchemaBuilder` (still O(schema) for fast blocks, never re-lexing them for S1!).
    let (dag, rewritten_root) = match merged_dag_pair {
        Some(pair) => pair,
        None => {
            let mut builder = get_builder(infer_cfg.schema_uri.as_deref());
            let mut tmp_dag = Dag::new();
            for o in &mut outcomes {
                match o {
                    BlockOutcome::Fast { schema, .. } => {
                        if let Some(id) = schema.to_dag_for_merge(&mut tmp_dag) {
                            let val = tmp_dag.to_value(id);
                            builder.add_schema(val);
                        }
                    }
                    BlockOutcome::Fallback { builder: fb } => {
                        if let Some(b) = fb.take() {
                            builder.add_builder(b);
                        }
                    }
                }
            }
            drop(tmp_dag);
            let mut dag = Dag::new();
            let raw_root = builder.to_dag(&mut dag);
            let raw_root = strip_empty_required(&mut dag, raw_root);
            rayon::spawn(move || drop(builder));
            rewrite_dag_root(dag, raw_root, infer_cfg)
        }
    };

    // STAGE 3: Direct zero-Value compilation (`DirectPipeIR`)!
    let compiled = compile_from_dag(&dag, rewritten_root, prune, native_map)?;
    let target_root_node = DirectNode::Record {
        record: Box::new(compiled.root.clone()),
        optional: true,
        null_second: false,
    };
    let target_root_dt = DataType::Struct(compiled.fields.clone());

    // Pre-check which blocks need fallback so we only materialize Avro Value lazily if needed!
    let needs_any_fallback = !compiled.direct_admitted
        || compiled.fields.is_empty()
        || outcomes.iter().any(|o| match o {
            BlockOutcome::Fast { root, .. } => !can_reconcile(root, &target_root_node),
            BlockOutcome::Fallback { .. } => true,
        });
    let fallback_avro_val = needs_any_fallback
        .then(|| materialize_avro_value_for_fallback(Some((&dag, rewritten_root)), &compiled));
    drop(dag);

    // STAGE 4 (RECONCILE): Parallel zero-copy reconciliation for fast blocks, per-block fallback
    // ONLY for blocks whose DynNode cannot reconcile (SE-1/SE-5/SE-9), never re-running S1!
    let final_blocks: Result<Vec<(StructArray, Vec<PrunedValue>, bool)>, String> = outcomes
        .into_par_iter()
        .zip(rows.par_chunks(batch_rows))
        .enumerate()
        .map(|(b_idx, (outcome, chunk))| {
            if compiled.direct_admitted && !compiled.fields.is_empty() {
                if let BlockOutcome::Fast { root, .. } = outcome {
                    if can_reconcile(&root, &target_root_node) {
                        let arr_ref = reconcile_node(
                            root,
                            &target_root_node,
                            &target_root_dt,
                            native_map,
                        )?;
                        let struct_arr = arr_ref
                            .as_any()
                            .downcast_ref::<StructArray>()
                            .ok_or_else(|| "reconciled root not StructArray".to_string())?
                            .clone();
                        return Ok((struct_arr, Vec::new(), true));
                    }
                    // Drop incompatible DynNode BEFORE fallback decode to bound peak live heap!
                    drop(root);
                }
            }
            // Per-block fallback decode using already-computed final schema!
            if compiled.direct_admitted && !compiled.root.has_pruning {
                if let Some(arr) = decode_chunk_direct(&compiled.root, &compiled.fields, norm_cfg, chunk) {
                    return Ok((arr, Vec::new(), false));
                }
            }
            let (arr, pr) = decode_chunk_fallback(
                fallback_avro_val.as_ref().unwrap(),
                &compiled.fields,
                norm_cfg,
                prune,
                true,
                chunk,
                b_idx * batch_rows,
            )?;
            Ok((arr, pr, false))
        })
        .collect();

    let mut batches = Vec::with_capacity(total_blocks);
    let mut pruned = Vec::new();
    let mut blocks_fast = 0usize;
    let mut blocks_fb = 0usize;
    for (arr, pr, was_fast) in final_blocks? {
        if was_fast {
            blocks_fast += 1;
        } else {
            blocks_fb += 1;
        }
        batches.push(arr);
        pruned.extend(pr);
    }

    let lex_passes_est = 1.0 + (blocks_fb as f64 / total_blocks.max(1) as f64);
    Ok(ColdPipeOutput {
        avro_schema_json: compiled.avro_schema_json,
        fields: compiled.fields,
        batches,
        pruned,
        stats: OrgStats {
            blocks_total: total_blocks,
            blocks_fast,
            blocks_fallback: blocks_fb,
            direct_schema_admitted: compiled.direct_admitted,
            spec_aborted: false,
            lex_passes_est,
        },
    })
}
