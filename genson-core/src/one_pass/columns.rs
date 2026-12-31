//! Columns that take their types from the rows as they are read.
//!
//! A batch's rows are read straight into Arrow builders (`DynNode`), which keep what
//! inference needs to know of them: field names in the order first seen, which were always
//! present, whether a null was seen, and where integers became floats. Then:
//
//! 1. The batches' schemas (`DynSchema`) are merged in order and rewritten on the DAG by
//!    inference's own rules.
//! 2. Each batch's columns are fitted to the result: fields put in its order and missing
//!    ones filled with nulls, neither copying a value, and integer columns cast to float.
//!
//! Where any batch cannot be read so (a union, a repeated key), or an object has as many keys
//! as a map may, the batches are dropped, for the rows to be inferred and then decoded.

use super::direct::{
    compile_from_dag, push_offset_checked, push_str_builder, DirectNode, DirectRecord, FastScanner,
    StreamBail,
};
use super::{Decoded, GIANT_ROW_BYTES};
use crate::dag::{kw, Dag, Id};
use crate::normalise::{MapEncoding, NormaliseConfig};
use crate::schema::core::SchemaInferenceConfig;
use crate::schema::rewrite_dag_root;
use crate::tape::{unescape_into, MAX_DEPTH};
use arrow::array::builder::{
    ArrayBuilder, BooleanBuilder, Float64Builder, Int64Builder, NullBufferBuilder, StringBuilder,
};
use arrow::array::{new_null_array, Array, ArrayRef, ListArray, StructArray};
use arrow::buffer::{NullBuffer, OffsetBuffer};
use arrow::datatypes::{DataType, Fields};
use rayon::prelude::*;
use rustc_hash::FxHasher;
use std::hash::Hasher;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;

/// Per-block reusable scratch buffers (zero per-row heap allocations even on wide objects).
struct IngestScratch {
    /// Keys an object may be a map from (`map_threshold`)
    map_threshold: usize,
    /// Whether the root object may be one
    root_may_be_map: bool,
    key_buf: String,
    seen_hi_stack: Vec<Vec<u64>>,
    cap_hint: usize,
    /// Slots the builders were made with room for
    reserved: usize,
    /// Nulls that fields absent from earlier rows were padded with
    padded: usize,
    /// Bytes of the rows read so far
    bytes: usize,
    /// Fields added so far, over all objects
    fields: usize,
}

/// Nulls a batch may be padded with, beyond one for each byte of its rows. An object whose
/// keys are ever new (a map read as a record) would otherwise take the square of its rows.
const PADDING_ALLOWANCE: usize = 1 << 18;

/// Fields a batch may have, over all its objects. More are rather the keys of maps, which cost
/// far less as a schema than as a column each.
const MAX_FIELDS: usize = 1 << 13;

/// Slots a batch's builders are given room for before each starts small.
const RESERVE_LIMIT: usize = 1 << 20;

impl IngestScratch {
    fn new(cap_hint: usize, map_threshold: usize, root_may_be_map: bool) -> Self {
        Self {
            map_threshold,
            root_may_be_map,
            key_buf: String::new(),
            seen_hi_stack: Vec::new(),
            cap_hint: cap_hint.clamp(16, 1024),
            reserved: 0,
            padded: 0,
            bytes: 0,
            fields: 0,
        }
    }

    /// The room to give a builder that starts with `len` nulls.
    fn capacity(&mut self, len: usize) -> usize {
        let hint = match self.reserved < RESERVE_LIMIT {
            true => self.cap_hint,
            false => 16,
        };
        let capacity = hint.max(len + 1);
        self.reserved += capacity;
        capacity
    }

    /// Count `nulls` of padding, giving the batch up once they outgrow its rows.
    fn pad(&mut self, nulls: usize) -> Result<(), StreamBail> {
        self.padded += nulls;
        match self.padded > PADDING_ALLOWANCE + self.bytes {
            true => Err(StreamBail),
            false => Ok(()),
        }
    }
}

/// Contiguous single-slab key table with flat open-addressed `u32` hash index.
///
/// Eliminates per-field `Box<str>` and `FxHashMap<Box<str>, usize>` heap allocations on wide
/// schemas: all key bytes for a struct live in one `String` slab indexed by `(u32, u32)` spans,
/// and lookup uses an O(1) positional check before falling back to linear scan (`<= 8` keys) or
/// a flat power-of-two open-addressed `Vec<u32>` table (`> 8` keys).
#[derive(Clone, Debug)]
struct KeyTable {
    slab: String,
    spans: Vec<(u32, u32)>,
    /// Open-addressed linear-probing table storing `idx + 1` (`0` = empty).
    buckets: Vec<u32>,
}

#[inline(always)]
fn fxhash_str(s: &str) -> usize {
    let mut h = FxHasher::default();
    h.write(s.as_bytes());
    h.finish() as usize
}

impl KeyTable {
    #[inline]
    fn new() -> Self {
        Self {
            slab: String::new(),
            spans: Vec::new(),
            buckets: Vec::new(),
        }
    }

    #[inline(always)]
    fn len(&self) -> usize {
        self.spans.len()
    }

    #[inline(always)]
    fn is_empty(&self) -> bool {
        self.spans.is_empty()
    }

    #[inline(always)]
    fn get(&self, idx: usize) -> &str {
        let (s, l) = self.spans[idx];
        let s = s as usize;
        &self.slab[s..s + l as usize]
    }

    /// Raw UTF-8 byte slice without char-boundary checking (safe because every span was pushed
    /// from valid `&str` slices). Eliminates per-key UTF-8 boundary checks on the hot path.
    #[inline(always)]
    fn get_bytes(&self, idx: usize) -> &[u8] {
        let (s, l) = self.spans[idx];
        let s = s as usize;
        &self.slab.as_bytes()[s..s + l as usize]
    }

    /// Clone only the contiguous `slab` + `spans` (2 allocations total, no hash table).
    fn clone_without_index(&self) -> Self {
        Self {
            slab: self.slab.clone(),
            spans: self.spans.clone(),
            buckets: Vec::new(),
        }
    }

    #[inline(always)]
    fn find(&self, key: &str, pos_hint: usize) -> Option<usize> {
        let kb = key.as_bytes();
        if pos_hint < self.spans.len() && self.get_bytes(pos_hint) == kb {
            return Some(pos_hint);
        }
        if self.buckets.is_empty() {
            for i in 0..self.spans.len() {
                if self.get_bytes(i) == kb {
                    return Some(i);
                }
            }
            None
        } else {
            let mask = self.buckets.len() - 1;
            let mut slot = fxhash_str(key) & mask;
            loop {
                let entry = self.buckets[slot];
                if entry == 0 {
                    return None;
                }
                let idx = (entry - 1) as usize;
                if self.get_bytes(idx) == kb {
                    return Some(idx);
                }
                slot = (slot + 1) & mask;
            }
        }
    }

    fn ensure_index(&mut self) {
        if self.buckets.is_empty() && self.spans.len() > 8 {
            let cap = (self.spans.len() * 2).next_power_of_two().max(16);
            self.rebuild_buckets(cap);
        }
    }

    fn rebuild_buckets(&mut self, cap: usize) {
        let mut buckets = vec![0u32; cap];
        let mask = cap - 1;
        for i in 0..self.spans.len() {
            let kb = self.get_bytes(i);
            let mut h = FxHasher::default();
            h.write(kb);
            let mut slot = (h.finish() as usize) & mask;
            while buckets[slot] != 0 {
                slot = (slot + 1) & mask;
            }
            buckets[slot] = (i as u32) + 1;
        }
        self.buckets = buckets;
    }

    #[inline]
    fn insert(&mut self, key: &str) -> Result<usize, StreamBail> {
        let start = u32::try_from(self.slab.len()).map_err(|_| StreamBail)?;
        let len = u32::try_from(key.len()).map_err(|_| StreamBail)?;
        let idx = self.spans.len();
        if idx >= (u32::MAX - 1) as usize {
            return Err(StreamBail);
        }
        self.slab.push_str(key);
        self.spans.push((start, len));
        if !self.buckets.is_empty() {
            if (self.spans.len() * 3) >= (self.buckets.len() * 2) {
                let new_cap = self.buckets.len() * 2;
                self.rebuild_buckets(new_cap);
            } else {
                let mask = self.buckets.len() - 1;
                let mut slot = fxhash_str(key) & mask;
                while self.buckets[slot] != 0 {
                    slot = (slot + 1) & mask;
                }
                self.buckets[slot] = (idx as u32) + 1;
            }
        } else if self.spans.len() > 8 {
            let cap = (self.spans.len() * 2).next_power_of_two().max(32);
            self.rebuild_buckets(cap);
        }
        Ok(idx)
    }
}

// ---------------------------------------------------------------------------
// 2. Evolving Schema-Carrying Columnar Representation (`DynNode`)
// ---------------------------------------------------------------------------

enum DynNode {
    /// Only nulls (or 0 elements) seen so far.
    NullOnly {
        len: usize,
        saw_null: bool,
    },
    Bool {
        b: BooleanBuilder,
        saw_null: bool,
    },
    Int {
        b: Int64Builder,
        saw_null: bool,
    },
    Float {
        b: Float64Builder,
        saw_null: bool,
    },
    Utf8 {
        b: StringBuilder,
        saw_null: bool,
    },
    List {
        offsets: Vec<i32>,
        valid: NullBufferBuilder,
        items: Box<DynNode>,
        saw_null: bool,
        saw_non_empty: bool,
    },
    Struct {
        len: usize,
        valid: NullBufferBuilder,
        saw_null: bool,
        keys: KeyTable,
        children: Vec<DynNode>,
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
            keys: KeyTable::new(),
            children: Vec::new(),
            req_lo: 0,
            req_hi: Vec::new(),
            obj_count: 0,
            saw_empty_obj: false,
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
            DynNode::List { offsets, .. } => offsets.len() - 1,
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
            DynNode::List { offsets, valid, .. } => {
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
                // now sees `null` (with no non-empty items), bail so `avrotize` matches exactly.
                if !*saw_non_empty && offsets.len() > 1 {
                    return Err(StreamBail);
                }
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

    /// Lossless online widening `Int64 -> Float64`.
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
            DynNode::Struct {
                keys,
                children,
                req_lo,
                req_hi,
                saw_null,
                obj_count,
                ..
            } => {
                if *obj_count == 0 {
                    return if *saw_null {
                        DynSchema::NullOnly
                    } else {
                        DynSchema::Empty
                    };
                }
                let mut fields = Vec::with_capacity(keys.len());
                for (i, child) in children.iter().enumerate() {
                    let req = if i < 64 {
                        (*req_lo & (1u64 << i)) != 0
                    } else {
                        (req_hi[(i - 64) / 64] & (1u64 << ((i - 64) % 64))) != 0
                    };
                    fields.push((child.extract_schema(), req));
                }
                DynSchema::Struct {
                    keys: keys.clone_without_index(),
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
    Bool {
        saw_null: bool,
    },
    Int {
        saw_null: bool,
    },
    Float {
        saw_null: bool,
    },
    String {
        saw_null: bool,
    },
    List {
        items: Box<DynSchema>,
        saw_null: bool,
    },
    Struct {
        keys: KeyTable,
        fields: Vec<(DynSchema, bool)>,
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
            | DynSchema::Struct { saw_null, .. } => *saw_null = true,
        }
    }

    /// Whether inference may make a map of any object: one of `map_threshold` keys or more,
    /// over all the rows.
    fn may_be_map(&self, map_threshold: usize, root_may_be_map: bool) -> bool {
        match self {
            DynSchema::List { items, .. } => items.may_be_map(map_threshold, true),
            DynSchema::Struct { fields, .. } => {
                (root_may_be_map && fields.len() >= map_threshold)
                    || fields
                        .iter()
                        .any(|(child, _)| child.may_be_map(map_threshold, true))
            }
            _ => false,
        }
    }

    /// Merge `other` into `self` in exact block order. Returns `false` if a cross-block
    /// multi-type union, `Struct`/`Map` mismatch, or unforced map value heterogeneity
    /// under `unify_maps == false` occurs (caller falls back cleanly).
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
                DynSchema::Struct {
                    keys: ka,
                    fields: fa,
                    saw_null: sa,
                    obj_count: ca,
                },
                DynSchema::Struct {
                    keys: kb,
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
                    *ka = kb;
                    *fa = fb;
                    *ca = cb;
                    return true;
                }
                let orig_a_len = fa.len();
                // Zero-allocation fast path when block schemas have identical field names in
                // identical order (the 99% case on wide schemas!). Falls back lazily to general
                // indexed merge on the first positional mismatch or length difference.
                let mut seen_in_b: Option<Vec<bool>> = None;
                for (j, (vb, req_b)) in fb.into_iter().enumerate() {
                    let name_b = kb.get(j);
                    if seen_in_b.is_none() && j < orig_a_len && ka.get(j) == name_b {
                        fa[j].1 &= req_b;
                        if !fa[j].0.merge_from(vb) {
                            return false;
                        }
                        continue;
                    }
                    // General path: initialize `seen_in_b` once with `0..j` already matched.
                    let seen = seen_in_b.get_or_insert_with(|| {
                        let mut v = vec![false; orig_a_len];
                        for s in v.iter_mut().take(j.min(orig_a_len)) {
                            *s = true;
                        }
                        ka.ensure_index();
                        v
                    });
                    match ka.find(name_b, j) {
                        Some(p) => {
                            if p < orig_a_len {
                                seen[p] = true;
                            }
                            fa[p].1 &= req_b;
                            if !fa[p].0.merge_from(vb) {
                                return false;
                            }
                        }
                        None => {
                            // New field introduced in later block: not required.
                            if ka.insert(name_b).is_err() {
                                return false;
                            }
                            fa.push((vb, false));
                        }
                    }
                }
                if let Some(seen) = seen_in_b {
                    for (i, was_seen) in seen.into_iter().enumerate() {
                        if !was_seen {
                            fa[i].1 = false;
                        }
                    }
                } else if kb.len() < orig_a_len {
                    // Block `b` was a strict prefix of `a`: trailing fields of `a` were absent in `b`.
                    for field in fa.iter_mut().take(orig_a_len).skip(kb.len()) {
                        field.1 = false;
                    }
                }
                *ca += cb;
                true
            }
            _ => false,
        }
    }

    fn to_dag(&self, dag: &mut Dag) -> Option<Id> {
        let make_type = |dag: &mut Dag, sym: crate::dag::Sym, saw_null: bool| -> Id {
            if saw_null && sym != kw::NULL {
                // By name, as inference sorts them: what unifies depends on it
                let null_first = !matches!(sym, kw::BOOLEAN | kw::INTEGER);
                let n = dag.string(kw::NULL);
                let t = dag.string(sym);
                dag.array(&if null_first { [n, t] } else { [t, n] })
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
                let iid = items.to_dag(dag)?;
                let arr = dag.object(&[(kw::TYPE, t), (kw::ITEMS, iid)]);
                wrap_anyof_null(dag, arr, *saw_null)
            }
            DynSchema::Struct {
                keys,
                fields,
                saw_null,
                ..
            } => {
                if fields.is_empty() {
                    let t = make_type(dag, kw::OBJECT, *saw_null);
                    return Some(dag.object(&[(kw::TYPE, t)]));
                }
                let t = dag.string(kw::OBJECT);
                let mut prop_entries = Vec::with_capacity(fields.len());
                let mut req_names: Vec<&str> = Vec::new();
                for (i, (child, req)) in fields.iter().enumerate() {
                    let name = keys.get(i);
                    let cid = child.to_dag(dag)?;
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
                }
                let rec = dag.object(&entries);
                wrap_anyof_null(dag, rec, *saw_null)
            }
        })
    }
}

// ---------------------------------------------------------------------------
// 4. Single-Pass Ingestion Into `DynNode`
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn ingest_dyn_value<'r>(
    sc: &mut FastScanner<'r>,
    node: &mut DynNode,
    norm_cfg: &NormaliseConfig,
    depth: usize,
    scratch: &mut IngestScratch,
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
                    let cap = scratch.capacity(*len);
                    let mut b = StringBuilder::with_capacity(cap, cap * 8);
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
                    let mut b = BooleanBuilder::with_capacity(scratch.capacity(*len));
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
                    let mut b = BooleanBuilder::with_capacity(scratch.capacity(*len));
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
            let num_start = sc.i;
            let n = sc.scan_number()?;
            // Guard `-0` (genson_rs::interned::number_kind classifies `-0` as integer,
            // whereas serde_json parses `-0` as f64(-0.0)): bail for exact parity.
            if sc.i - num_start == 2 && &sc.row[num_start..sc.i] == "-0" {
                return Err(StreamBail);
            }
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
                        let mut b = Int64Builder::with_capacity(scratch.capacity(*len));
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
                        // Online lossless Int64 -> Float64 widening.
                        node.widen_int_to_float();
                        let DynNode::Float { b, .. } = node else {
                            unreachable!()
                        };
                        b.append_value(f);
                        Ok(())
                    }
                    DynNode::NullOnly { len, saw_null } => {
                        let mut b = Float64Builder::with_capacity(scratch.capacity(*len));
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
            let mut count = 0usize;
            loop {
                sc.ws();
                ingest_dyn_value(sc, items, norm_cfg, depth + 1, scratch)?;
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
                let mut st = DynNode::new_struct();
                st.pad(l);
                if let DynNode::Struct { saw_null: ssn, .. } = &mut st {
                    *ssn = sn;
                }
                *node = st;
            }
            match node {
                DynNode::Struct { .. } => ingest_dyn_struct(sc, node, norm_cfg, depth, scratch),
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
    norm_cfg: &NormaliseConfig,
    depth: usize,
    scratch: &mut IngestScratch,
) -> Result<(), StreamBail> {
    if depth + 1 > MAX_DEPTH {
        return Err(StreamBail);
    }
    let DynNode::Struct {
        len,
        valid,
        keys,
        children,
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
    let mut wide_used = keys.len() > 64;
    if wide_used {
        let words = (keys.len() - 64).div_ceil(64);
        if scratch.seen_hi_stack.len() <= depth {
            scratch.seen_hi_stack.resize_with(depth + 1, Vec::new);
        }
        let sh = &mut scratch.seen_hi_stack[depth];
        sh.clear();
        sh.resize(words, 0);
    }
    let mut pos_hint = 0usize;

    loop {
        sc.ws();
        let (ks, ke, kesc) = sc.scan_string()?;
        let key: &str = if kesc {
            scratch.key_buf.clear();
            unescape_into(&sc.row[ks..ke], &mut scratch.key_buf);
            scratch.key_buf.as_str()
        } else {
            &sc.row[ks..ke]
        };

        // Fast positional check (0 hashes on in-order keys!) + flat open-addressed index
        let found = keys.find(key, pos_hint);

        let idx = match found {
            Some(i) => {
                // Duplicate key check
                if i < 64 {
                    let bit = 1u64 << i;
                    if seen_lo & bit != 0 {
                        return Err(StreamBail);
                    }
                    seen_lo |= bit;
                } else {
                    let wi = (i - 64) / 64;
                    let bit = 1u64 << ((i - 64) % 64);
                    if !wide_used {
                        wide_used = true;
                        if scratch.seen_hi_stack.len() <= depth {
                            scratch.seen_hi_stack.resize_with(depth + 1, Vec::new);
                        }
                        scratch.seen_hi_stack[depth].clear();
                    }
                    let sh = &mut scratch.seen_hi_stack[depth];
                    if sh.len() <= wi {
                        sh.resize(wi + 1, 0);
                    }
                    if sh[wi] & bit != 0 {
                        return Err(StreamBail);
                    }
                    sh[wi] |= bit;
                }
                i
            }
            None => {
                if key.starts_with("#/") {
                    return Err(StreamBail); // avrotize $defs pointer edge case
                }
                if scratch.fields == MAX_FIELDS {
                    return Err(StreamBail);
                }
                scratch.fields += 1;
                // Monotonic field addition!
                let i = keys.insert(key)?;
                if keys.len() >= scratch.map_threshold && (depth > 0 || scratch.root_may_be_map) {
                    return Err(StreamBail);
                }
                scratch.pad(target_row)?;
                children.push(DynNode::new_null(target_row, false));
                if i < 64 {
                    let bit = 1u64 << i;
                    seen_lo |= bit;
                    if is_first_obj {
                        *req_lo |= bit;
                    }
                } else {
                    let wi = (i - 64) / 64;
                    let bit = 1u64 << ((i - 64) % 64);
                    if !wide_used {
                        wide_used = true;
                        if scratch.seen_hi_stack.len() <= depth {
                            scratch.seen_hi_stack.resize_with(depth + 1, Vec::new);
                        }
                        scratch.seen_hi_stack[depth].clear();
                    }
                    let sh = &mut scratch.seen_hi_stack[depth];
                    if sh.len() <= wi {
                        sh.resize(wi + 1, 0);
                    }
                    sh[wi] |= bit;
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

        let child = &mut children[idx];
        if child.len() != target_row {
            scratch.pad(target_row - child.len())?;
            child.pad(target_row);
        }
        ingest_dyn_value(sc, child, norm_cfg, depth + 1, scratch)?;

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
        if !req_hi.is_empty() {
            let sh = scratch
                .seen_hi_stack
                .get(depth)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            for (wi, w) in req_hi.iter_mut().enumerate() {
                let sw = if wide_used {
                    sh.get(wi).copied().unwrap_or(0)
                } else {
                    0
                };
                *w &= sw;
            }
        }
    }
    *obj_count += 1;
    valid.append_non_null();
    *len += 1;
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
        (DynNode::Int { .. }, DirectNode::Float { .. }) => true, // lossless cast.
        (DynNode::Float { .. }, DirectNode::Float { .. }) => true,
        (DynNode::Utf8 { .. }, DirectNode::String { .. }) => true,
        (DynNode::List { items, .. }, DirectNode::Array { items: t_items, .. }) => {
            can_reconcile(items, t_items)
        }
        (DynNode::Struct { keys, children, .. }, DirectNode::Record { record, .. }) => {
            // Every field in block must exist in target (none pruned away), and reconcile recursively
            for (i, ch) in children.iter().enumerate() {
                let nm = keys.get(i);
                let Some(slot) = record.find_slot(nm, i) else {
                    return false;
                };
                if !can_reconcile(ch, &record.fields[slot].node) {
                    return false;
                }
            }
            true
        }
        _ => false, // a union, or a promoted scalar
    }
}

/// Build an all-null Arrow array matching `target`'s exact nullability contract:
/// non-nullable Records (`optional: false`) are null at row `i` iff their parent Struct is null
/// at row `i` (`parent_nulls`), matching `normalise/typed.rs:416-443` for top-level `None` rows
/// and `normalise/plan.rs` for absent/null fields inside non-null parent objects.
fn new_null_for_target(
    target: &DirectNode,
    target_dt: &DataType,
    len: usize,
    parent_nulls: Option<&NullBuffer>,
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
            return Ok(Arc::new(StructArray::new_empty_fields(
                len,
                parent_nulls.cloned(),
            )));
        }
        let mut cols = Vec::with_capacity(fields.len());
        for (f, tf) in record.fields.iter().zip(fields.iter()) {
            cols.push(new_null_for_target(
                &f.node,
                tf.data_type(),
                len,
                parent_nulls,
            )?);
        }
        return StructArray::try_new(fields.clone(), cols, parent_nulls.cloned())
            .map(|a| Arc::new(a) as ArrayRef)
            .map_err(|e| e.to_string());
    }
    Ok(new_null_array(target_dt, len))
}

/// Reconcile `dyn_node` (already verified by `can_reconcile`) into an exact Arrow `ArrayRef`
/// matching `target_dt` and `target`.
fn reconcile_node(
    dyn_node: DynNode,
    target: &DirectNode,
    target_dt: &DataType,
    native_map: bool,
    parent_nulls: Option<&NullBuffer>,
) -> Result<ArrayRef, String> {
    match (dyn_node, target, target_dt) {
        (DynNode::NullOnly { len, .. }, target, dt) => {
            new_null_for_target(target, dt, len, parent_nulls)
        }
        (DynNode::Bool { mut b, .. }, DirectNode::Boolean { .. }, DataType::Boolean) => {
            Ok(Arc::new(b.finish()))
        }
        (DynNode::Int { mut b, .. }, DirectNode::Int { .. }, DataType::Int64) => {
            Ok(Arc::new(b.finish()))
        }
        (DynNode::Int { mut b, .. }, DirectNode::Float { .. }, DataType::Float64) => {
            // Exact IEEE-754 cast on this single leaf column (zero JSON re-lexing!)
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
            let item_arr = reconcile_node(*items, t_items, field.data_type(), native_map, None)?;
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
            DynNode::Struct {
                len,
                mut valid,
                keys,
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
                parent_nulls.cloned()
            };
            let arr = reconcile_struct(
                len,
                nulls,
                &keys,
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

/// Zero-copy O(num_fields) field-order permutation & missing-field null insertion.
fn reconcile_struct(
    len: usize,
    nulls: Option<NullBuffer>,
    keys: &KeyTable,
    children: Vec<DynNode>,
    target_rec: &DirectRecord,
    target_fields: &Fields,
    native_map: bool,
) -> Result<StructArray, String> {
    if target_fields.is_empty() {
        return Ok(StructArray::new_empty_fields(len, nulls));
    }
    let in_order = keys.len() == target_fields.len()
        && target_rec
            .fields
            .iter()
            .enumerate()
            .all(|(i, f)| keys.get(i) == f.name.as_ref());
    let mut out_cols = Vec::with_capacity(target_fields.len());
    if in_order {
        for (slot, (mut ch, tf)) in children.into_iter().zip(target_fields.iter()).enumerate() {
            ch.pad(len);
            let col_arr = reconcile_node(
                ch,
                &target_rec.fields[slot].node,
                tf.data_type(),
                native_map,
                nulls.as_ref(),
            )?;
            out_cols.push(col_arr);
        }
        return StructArray::try_new(target_fields.clone(), out_cols, nulls)
            .map_err(|e| e.to_string());
    }
    let mut by_slot: Vec<Option<DynNode>> = (0..target_fields.len()).map(|_| None).collect();
    for (i, child) in children.into_iter().enumerate() {
        let name = keys.get(i);
        let slot = target_rec
            .find_slot(name, i)
            .ok_or_else(|| format!("missing slot for {name}"))?;
        by_slot[slot] = Some(child);
    }
    for (slot, (opt_child, tf)) in by_slot.into_iter().zip(target_fields.iter()).enumerate() {
        let col_arr = match opt_child {
            Some(mut ch) => {
                ch.pad(len);
                reconcile_node(
                    ch,
                    &target_rec.fields[slot].node,
                    tf.data_type(),
                    native_map,
                    nulls.as_ref(),
                )?
            }
            None => new_null_for_target(
                &target_rec.fields[slot].node,
                tf.data_type(),
                len,
                nulls.as_ref(),
            )?,
        };
        out_cols.push(col_arr);
    }
    StructArray::try_new(target_fields.clone(), out_cols, nulls).map_err(|e| e.to_string())
}

// ---------------------------------------------------------------------------
// 6. Full Parallel Execution Driver (`read_once`)
// ---------------------------------------------------------------------------

/// Root-level reconciliation admissibility check directly against `&DirectRecord`
/// (avoids cloning `compiled.root` on wide schemas).
fn can_reconcile_root(dyn_node: &DynNode, target_rec: &DirectRecord) -> bool {
    match dyn_node {
        DynNode::Struct { keys, children, .. } => {
            for (i, ch) in children.iter().enumerate() {
                let nm = keys.get(i);
                let Some(slot) = target_rec.find_slot(nm, i) else {
                    return false;
                };
                if !can_reconcile(ch, &target_rec.fields[slot].node) {
                    return false;
                }
            }
            true
        }
        _ => false,
    }
}

/// Root-level reconciliation directly into `StructArray` without cloning `compiled.root`
/// or wrapping/downcasting `Arc<dyn Array>`.
fn reconcile_root_struct(
    dyn_node: DynNode,
    target_rec: &DirectRecord,
    target_fields: &Fields,
    native_map: bool,
) -> Result<StructArray, String> {
    match dyn_node {
        DynNode::Struct {
            len,
            mut valid,
            keys,
            children,
            ..
        } => {
            let nulls = valid.finish().filter(|n| n.null_count() > 0);
            reconcile_struct(
                len,
                nulls,
                &keys,
                children,
                target_rec,
                target_fields,
                native_map,
            )
        }
        _ => Err("reconciled root not Struct".into()),
    }
}

/// `infer_and_decode`, once its options are known to be covered. `None` where the rows are to be
/// inferred and then decoded: a batch cannot be read into columns, or an object may be a map.
pub(crate) fn read_once(
    rows: &[Option<&str>],
    infer_cfg: &SchemaInferenceConfig,
    norm_cfg: &NormaliseConfig,
) -> Option<Decoded> {
    let native_map = norm_cfg.map_encoding == MapEncoding::Mapping;
    let ndjson = infer_cfg.delimiter == Some(b'\n');
    let batch_rows = rows.len().div_ceil(rayon::current_num_threads() * 4).max(1);
    // Maps are looked for in the root object only where it is wrapped, or asked for
    let root_may_be_map = !infer_cfg.no_root_map || norm_cfg.wrap_root.is_some();

    // Set once any batch cannot be read this way, for the others to stop
    let given_up = AtomicBool::new(false);

    let ingest_rows_into = |root: &mut DynNode, chunk: &[Option<&str>]| -> bool {
        let mut scratch = IngestScratch::new(chunk.len(), infer_cfg.map_threshold, root_may_be_map);
        for opt_row in chunk {
            if given_up.load(Relaxed) {
                return false;
            }
            let Some(raw) = opt_row else {
                root.pad(root.len() + 1);
                continue;
            };
            scratch.bytes += raw.len();
            if raw.trim().is_empty() || (ndjson && raw.contains('\n')) {
                return false;
            }
            let mut sc = FastScanner::new(raw);
            sc.ws();
            let res = if let Some(ref field) = norm_cfg.wrap_root {
                // Wrap row under single required field `field`
                let DynNode::Struct {
                    len,
                    valid,
                    keys,
                    children,
                    req_lo,
                    obj_count,
                    ..
                } = root
                else {
                    unreachable!()
                };
                let target_row = *len;
                let init_ok = if keys.is_empty() {
                    match keys.insert(field.as_str()) {
                        Ok(_) => {
                            children.push(DynNode::new_null(target_row, false));
                            *req_lo = 1;
                            Ok(())
                        }
                        Err(e) => Err(e),
                    }
                } else {
                    Ok(())
                };
                if init_ok.is_err() {
                    init_ok
                } else {
                    if children[0].len() != target_row {
                        children[0].pad(target_row);
                    }
                    let r = ingest_dyn_value(&mut sc, &mut children[0], norm_cfg, 0, &mut scratch)
                        .and_then(|_| sc.end());
                    if r.is_ok() {
                        *obj_count += 1;
                        valid.append_non_null();
                        *len += 1;
                    }
                    r
                }
            } else if sc.peek() == Some(b'{') {
                ingest_dyn_struct(&mut sc, root, norm_cfg, 0, &mut scratch).and_then(|_| sc.end())
            } else {
                Err(StreamBail)
            };
            if res.is_err() {
                return false;
            }
        }
        true
    };

    let ingest_block = |chunk: &[Option<&str>]| {
        let mut root = DynNode::new_struct();
        if !ingest_rows_into(&mut root, chunk) {
            given_up.store(true, Relaxed);
            return None;
        }
        let schema = root.extract_schema();
        Some((root, schema))
    };

    // Giant rows: one batch is tried alone, so that rows to be given up do not cost an attempt,
    // and its memory, on every thread.
    let first = rows.iter().flatten().find(|s| !s.trim().is_empty());
    let tried_alone = usize::from(first.is_some_and(|s| s.len() >= GIANT_ROW_BYTES));
    let mut read: Vec<(DynNode, DynSchema)> = Vec::new();
    for chunk in rows.chunks(batch_rows).take(tried_alone) {
        read.push(ingest_block(chunk)?);
    }
    let rest: Option<Vec<_>> = rows[(tried_alone * batch_rows).min(rows.len())..]
        .par_chunks(batch_rows)
        .map(ingest_block)
        .collect();
    read.append(&mut rest?);

    let (roots, schemas): (Vec<DynNode>, Vec<DynSchema>) = read.into_iter().unzip();
    let mut merged = DynSchema::Empty;
    if !schemas.into_iter().all(|schema| merged.merge_from(schema))
        || merged.may_be_map(infer_cfg.map_threshold, root_may_be_map)
    {
        return None;
    }
    let mut dag = Dag::new();
    let raw_root = merged.to_dag(&mut dag)?;
    let (mut dag, rewritten_root) = rewrite_dag_root(dag, raw_root, infer_cfg);
    let compiled = compile_from_dag(&mut dag, rewritten_root, native_map)?;
    drop(dag);
    if compiled.fields.is_empty()
        || !roots
            .iter()
            .all(|root| can_reconcile_root(root, &compiled.root))
    {
        return None;
    }

    // Fit each batch's columns to the schema of them all
    let batches = roots
        .into_par_iter()
        .map(|root| reconcile_root_struct(root, &compiled.root, &compiled.fields, native_map))
        .collect::<Result<Vec<StructArray>, String>>()
        .ok()?;
    Some(Decoded {
        avro_schema_json: compiled.avro_schema_json,
        fields: compiled.fields,
        batches,
    })
}
