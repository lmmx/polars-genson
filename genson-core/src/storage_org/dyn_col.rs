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
    admitted, compile_from_dag, decode_chunk_direct, kind, materialize_avro_value_for_fallback,
    push_offset_checked, push_str_builder, unwrap_anyof_null, DirectNode, DirectRecord,
    FallbackDecoder, FastScanner, StreamBail,
};
use super::{run_direct_pipe, run_direct_pipe_with_mode, ColdPipeOutput, OrgStats, GIANT_ROW_BYTES};
use crate::dag::{kw, Dag, Id};
use crate::genson_rs::get_builder;
use crate::normalise::{MapEncoding, NormaliseConfig, PrunedValue};
use crate::schema::core::SchemaInferenceConfig;
use crate::schema::{infer_to_builder, infer_to_rewritten_dag, rewrite_dag_root};
use crate::tape::{unescape_into, MAX_DEPTH};
use arrow::array::builder::{
    ArrayBuilder, BooleanBuilder, Float64Builder, Int64Builder, NullBufferBuilder, StringBuilder,
};
use arrow::array::{new_null_array, Array, ArrayRef, ListArray, MapArray, StructArray};
use arrow::buffer::{NullBuffer, OffsetBuffer};
use arrow::datatypes::{DataType, Fields};
use rayon::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet, FxHasher};
use std::borrow::Cow;
use std::collections::HashSet;
use std::hash::Hasher;
use std::sync::Arc;

// ---------------------------------------------------------------------------
// 1. Zero-Allocation Flat Map-Path Hint Arena (strictly advisory; verified by S2 + reconcile)
// ---------------------------------------------------------------------------

const NO_HINT: u32 = u32::MAX;

#[derive(Debug)]
enum MapHintNode {
    Map {
        forced: bool,
        allow_fixed_record: bool,
        values: u32,
    },
    List(u32),
    Record(FxHashMap<Box<str>, u32>),
}

#[inline]
fn is_plain_non_null_scalar_dag(dag: &Dag, id: Id) -> bool {
    if unwrap_anyof_null(dag, id).is_some() {
        return false;
    }
    matches!(
        kind(dag, id),
        Some((kw::STRING | kw::INTEGER | kw::NUMBER | kw::BOOLEAN, false))
    )
}

#[inline]
fn is_fixed_flat_scalar_record_dag(dag: &Dag, id: Id, infer_cfg: &SchemaInferenceConfig) -> bool {
    if unwrap_anyof_null(dag, id).is_some() {
        return false;
    }
    if !matches!(kind(dag, id), Some((kw::OBJECT, false))) {
        return false;
    }
    if dag.get(id, kw::ADDITIONAL_PROPERTIES).is_some() {
        return false;
    }
    let Some(props) = dag.get(id, kw::PROPERTIES).and_then(|p| dag.as_object(p)) else {
        return false;
    };
    if props.is_empty() || props.len() > 64 {
        return false;
    }
    let Some(req) = dag.get(id, kw::REQUIRED).and_then(|r| dag.as_array(r)) else {
        return false;
    };
    if req.len() < props.len() {
        return false;
    }
    props.iter().all(|(key, child)| {
        let name = dag.name(key);
        req.iter().any(|&s| dag.is_sym(s, key))
            && is_plain_non_null_scalar_dag(dag, child)
            && !infer_cfg.force_field_types.contains_key(name)
            && !infer_cfg.force_parent_field_types.contains_key(name)
            && !infer_cfg.no_unify.contains(name)
    })
}

#[derive(Debug)]
struct MapHintArena {
    nodes: Vec<MapHintNode>,
    root: u32,
}

impl MapHintArena {
    fn empty() -> Self {
        Self {
            nodes: Vec::new(),
            root: NO_HINT,
        }
    }

    /// Build `MapHintArena` directly from an admitted rewritten `Dag` without compiling
    /// throwaway `DirectRecord`s, Arrow `Fields`, or Avro JSON strings.
    fn from_dag(dag: &Dag, root: Id, infer_cfg: &SchemaInferenceConfig) -> Self {
        let mut arena = Self::empty();
        arena.root = arena.insert_record_dag(dag, root, infer_cfg);
        arena
    }

    fn insert_record_dag(&mut self, dag: &Dag, id: Id, infer_cfg: &SchemaInferenceConfig) -> u32 {
        let Some(props) = dag.get(id, kw::PROPERTIES).and_then(|p| dag.as_object(p)) else {
            return NO_HINT;
        };
        let mut map: FxHashMap<Box<str>, u32> = FxHashMap::default();
        for (key, child) in props.iter() {
            let name = dag.name(key);
            let forced = infer_cfg
                .force_field_types
                .get(name)
                .map(String::as_str)
                == Some("map");
            let cid = self.insert_node_dag(dag, child, forced, infer_cfg);
            if cid != NO_HINT {
                map.insert(name.into(), cid);
            }
        }
        if map.is_empty() {
            NO_HINT
        } else {
            let nid = self.nodes.len() as u32;
            self.nodes.push(MapHintNode::Record(map));
            nid
        }
    }

    fn insert_node_dag(
        &mut self,
        dag: &Dag,
        id: Id,
        forced: bool,
        infer_cfg: &SchemaInferenceConfig,
    ) -> u32 {
        let target = unwrap_anyof_null(dag, id).unwrap_or(id);
        let Some((ty, _)) = kind(dag, target) else {
            return NO_HINT;
        };
        match ty {
            kw::OBJECT => {
                if let Some(values) = dag.get(target, kw::ADDITIONAL_PROPERTIES) {
                    // Unified map soundness invariant (audits B1 / R2-B1a,b,c):
                    // Both forced and unforced maps stream as `DynNode::Map` ONLY when probe values
                    // are strictly homogeneous non-null scalars OR fixed flat non-null scalar Records,
                    // enforced per entry (with `strict_numeric = true`, zero `null`/`{}`, exact field
                    // & required-mask invariance) and across blocks (`exact_unforced_map_val_eq`).
                    let plain_scalar = is_plain_non_null_scalar_dag(dag, values);
                    let fixed_rec = !infer_cfg.unify_maps
                        && is_fixed_flat_scalar_record_dag(dag, values, infer_cfg);
                    if !plain_scalar && !fixed_rec {
                        NO_HINT
                    } else {
                        let val_id = self.insert_node_dag(dag, values, false, infer_cfg);
                        let nid = self.nodes.len() as u32;
                        self.nodes.push(MapHintNode::Map {
                            forced,
                            allow_fixed_record: fixed_rec,
                            values: val_id,
                        });
                        nid
                    }
                } else {
                    self.insert_record_dag(dag, target, infer_cfg)
                }
            }
            kw::ARRAY => {
                let Some(items) = dag.get(target, kw::ITEMS) else {
                    return NO_HINT;
                };
                if dag.as_object(items).is_some_and(|o| o.is_empty()) {
                    return NO_HINT;
                }
                let inner = self.insert_node_dag(dag, items, false, infer_cfg);
                if inner == NO_HINT {
                    NO_HINT
                } else {
                    let nid = self.nodes.len() as u32;
                    self.nodes.push(MapHintNode::List(inner));
                    nid
                }
            }
            _ => NO_HINT,
        }
    }

    /// Resolve child hint ID ONCE when a field is first discovered (zero per-row work).
    #[inline]
    fn resolve_field(&self, parent_hint: u32, name: &str) -> u32 {
        if parent_hint != NO_HINT {
            if let MapHintNode::Record(ref m) = self.nodes[parent_hint as usize] {
                if let Some(&cid) = m.get(name) {
                    return cid;
                }
            }
        }
        NO_HINT
    }

    #[inline(always)]
    fn list_item(&self, hint: u32) -> u32 {
        if hint == NO_HINT {
            return NO_HINT;
        }
        match self.nodes[hint as usize] {
            MapHintNode::List(inner) => inner,
            _ => NO_HINT,
        }
    }

    #[inline(always)]
    fn map_info(&self, hint: u32) -> Option<(bool, bool, u32)> {
        if hint == NO_HINT {
            return None;
        }
        match self.nodes[hint as usize] {
            MapHintNode::Map {
                forced,
                allow_fixed_record,
                values,
            } => Some((forced, allow_fixed_record, values)),
            _ => None,
        }
    }
}

/// Per-block reusable scratch buffers (zero per-row heap allocations even on wide objects).
struct IngestScratch<'r> {
    key_buf: String,
    map_keys: Vec<Cow<'r, str>>,
    map_seen: Vec<FxHashSet<Cow<'r, str>>>,
    seen_hi_stack: Vec<Vec<u64>>,
    cap_hint: usize,
}

impl<'r> IngestScratch<'r> {
    fn with_capacity_hint(cap_hint: usize) -> Self {
        Self {
            key_buf: String::new(),
            map_keys: Vec::new(),
            map_seen: Vec::new(),
            seen_hi_stack: Vec::new(),
            cap_hint: cap_hint.clamp(16, 1024),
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

    #[inline]
    fn iter(&self) -> impl Iterator<Item = &str> + '_ {
        self.spans.iter().map(|&(s, l)| {
            let s = s as usize;
            &self.slab[s..s + l as usize]
        })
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
        item_hint: u32,
    },
    Map {
        offsets: Vec<i32>,
        valid: NullBufferBuilder,
        keys: StringBuilder,
        values: Box<DynNode>,
        saw_null: bool,
        forced: bool,
        allow_fixed_record: bool,
        val_hint: u32,
    },
    Struct {
        len: usize,
        valid: NullBufferBuilder,
        saw_null: bool,
        keys: KeyTable,
        children: Vec<DynNode>,
        /// Cached `MapHintArena` ID per field (resolved ONCE on field insertion).
        child_hints: Vec<u32>,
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
            child_hints: Vec::new(),
            req_lo: 0,
            req_hi: Vec::new(),
            obj_count: 0,
            saw_empty_obj: false,
        }
    }

    fn new_map(forced: bool, allow_fixed_record: bool, val_hint: u32) -> Self {
        DynNode::Map {
            offsets: vec![0],
            valid: NullBufferBuilder::new(0),
            keys: StringBuilder::new(),
            values: Box::new(DynNode::new_null(0, false)),
            saw_null: false,
            forced,
            allow_fixed_record,
            val_hint,
        }
    }

    /// Returns a non-zero scalar tag iff `self` is a plain non-null scalar (`Bool`/`Int`/`Float`/`Utf8`).
    #[inline(always)]
    fn non_null_scalar_tag(&self) -> u8 {
        match self {
            DynNode::Bool { saw_null: false, .. } => 1,
            DynNode::Int { saw_null: false, .. } => 2,
            DynNode::Float { saw_null: false, .. } => 3,
            DynNode::Utf8 { saw_null: false, .. } => 4,
            _ => 0,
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
            | DynSchema::Map { saw_null, .. }
            | DynSchema::Struct { saw_null, .. } => *saw_null = true,
        }
    }

    fn has_any_map(&self) -> bool {
        match self {
            DynSchema::Map { .. } => true,
            DynSchema::List { items, .. } => items.has_any_map(),
            DynSchema::Struct { fields, .. } => fields.iter().any(|(c, _)| c.has_any_map()),
            _ => false,
        }
    }

    /// Detect any field forced to `"map"` in `infer_cfg.force_field_types` whose merged `DynSchema`
    /// could diverge from `Org 0a`'s per-row `merge_forced_rows` (audits R3-B1 / R4-B1).
    fn has_forced_map_ambiguity(&self, infer_cfg: &SchemaInferenceConfig) -> bool {
        match self {
            DynSchema::List { items, .. } => items.has_forced_map_ambiguity(infer_cfg),
            DynSchema::Map { values, .. } => values.has_forced_map_ambiguity(infer_cfg),
            DynSchema::Struct { keys, fields, .. } => {
                for (i, (child, _)) in fields.iter().enumerate() {
                    let k = keys.get(i);
                    if infer_cfg
                        .force_field_types
                        .get(k)
                        .map(String::as_str)
                        == Some("map")
                    {
                        match child {
                            DynSchema::Map {
                                saw_null: false,
                                values,
                                ..
                            } if !matches!(values.as_ref(), DynSchema::Empty)
                                && !values.has_forced_map_ambiguity(infer_cfg) => {}
                            _ => return true,
                        }
                    } else if child.has_forced_map_ambiguity(infer_cfg) {
                        return true;
                    }
                }
                false
            }
            _ => false,
        }
    }

    /// Exact schema equality for unforced heuristic map values under `unify_maps == false`:
    /// matches `OnDag::same` for plain non-null scalars and fixed flat non-null scalar records.
    fn exact_unforced_map_val_eq(&self, other: &DynSchema) -> bool {
        match (self, other) {
            (DynSchema::Bool { saw_null: false }, DynSchema::Bool { saw_null: false })
            | (DynSchema::Int { saw_null: false }, DynSchema::Int { saw_null: false })
            | (DynSchema::Float { saw_null: false }, DynSchema::Float { saw_null: false })
            | (DynSchema::String { saw_null: false }, DynSchema::String { saw_null: false }) => {
                true
            }
            (
                DynSchema::Struct {
                    keys: ka,
                    fields: fa,
                    saw_null: false,
                    ..
                },
                DynSchema::Struct {
                    keys: kb,
                    fields: fb,
                    saw_null: false,
                    ..
                },
            ) => {
                !fa.is_empty()
                    && fa.len() == fb.len()
                    && fa.iter().enumerate().all(|(i, (va, ra))| {
                        let name_a = ka.get(i);
                        *ra && kb
                            .find(name_a, i)
                            .is_some_and(|j| fb[j].1 && va.exact_unforced_map_val_eq(&fb[j].0))
                    })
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
                let any_forced = *fa || fb;
                if !matches!(va.as_ref(), DynSchema::Empty)
                    && !matches!(vb.as_ref(), DynSchema::Empty)
                    && !va.exact_unforced_map_val_eq(vb.as_ref())
                {
                    // Audits B1 / R2-B1a,c: cross-block map value drift (including Int vs Float
                    // under unify_maps = true or forced maps, and Record field drift) must fall
                    // back so OnDag::same / map_value_schema / unify_record_schemas stays exact!
                    return false;
                }
                *sa |= sb;
                *fa = any_forced;
                va.merge_from(*vb)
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
                            // New field introduced in later block: not required!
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
                    // Block `b` was a strict prefix of `a`: trailing fields of `a` were absent in `b`!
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
                keys,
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
                for (i, (child, req)) in fields.iter().enumerate() {
                    let name = keys.get(i);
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
/// to intersect with the empty set during hybrid fast+fallback block merging, and re-apply
/// `SchemaNode::to_dag`'s 1-key `{"type": ...}` collapsing rule across all `anyOf` branches so
/// stripped bare `{"type": "object"}` branches merge identically with `Org 0a`.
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
    // Re-collapse 1-key `{"type": ...}` branches inside `anyOf` (matching `SchemaNode::to_dag`
    // in `genson_rs/node.rs:647-680`), unwrapping `anyOf` if only one branch remains.
    if let Some(anyof_pos) = new_entries.iter().position(|(k, _)| *k == kw::ANY_OF) {
        if let Some(branches_slice) = dag.as_array(new_entries[anyof_pos].1) {
            let branches: Vec<Id> = branches_slice.to_vec();
            let mut type_syms: Vec<crate::dag::Sym> = Vec::new();
            let mut type_branch_count = 0usize;
            let mut other_branches: Vec<Id> = Vec::with_capacity(branches.len());
            for b in branches {
                let mut extracted: Option<Vec<crate::dag::Sym>> = None;
                if let Some(bo) = dag.as_object(b) {
                    if bo.len() == 1 {
                        if let Some(tv) = dag.get(b, kw::TYPE) {
                            if let Some(sym) = dag.as_sym(tv) {
                                extracted = Some(vec![sym]);
                            } else if let Some(arr) = dag.as_array(tv) {
                                let syms: Option<Vec<crate::dag::Sym>> =
                                    arr.iter().map(|&x| dag.as_sym(x)).collect();
                                if let Some(s) = syms {
                                    if !s.is_empty() {
                                        extracted = Some(s);
                                    }
                                }
                            }
                        }
                    }
                }
                if let Some(syms) = extracted {
                    type_branch_count += 1;
                    type_syms.extend(syms);
                } else {
                    other_branches.push(b);
                }
            }
            if type_branch_count >= 2 {
                type_syms.sort_unstable_by(|&a, &b| dag.name(a).cmp(dag.name(b)));
                type_syms.dedup();
                let collapsed_type_id = if type_syms.len() == 1 {
                    dag.string(type_syms[0])
                } else {
                    let ids: Vec<Id> = type_syms.into_iter().map(|s| dag.string(s)).collect();
                    dag.array(&ids)
                };
                if other_branches.is_empty() {
                    new_entries[anyof_pos] = (kw::TYPE, collapsed_type_id);
                } else {
                    let collapsed_branch = dag.object(&[(kw::TYPE, collapsed_type_id)]);
                    other_branches.push(collapsed_branch);
                    let new_anyof = dag.array(&other_branches);
                    new_entries[anyof_pos] = (kw::ANY_OF, new_anyof);
                }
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
    arena: &MapHintArena,
    hint: u32,
    infer_cfg: &SchemaInferenceConfig,
    norm_cfg: &NormaliseConfig,
    depth: usize,
    scratch: &mut IngestScratch<'r>,
    map_depth: usize,
    strict_numeric: bool,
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
                    let cap = scratch.cap_hint.max(*len + 1);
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
                    let mut b = BooleanBuilder::with_capacity(scratch.cap_hint.max(*len + 1));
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
                    let mut b = BooleanBuilder::with_capacity(scratch.cap_hint.max(*len + 1));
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
            // whereas serde_json parses `-0` as f64(-0.0)): bail for exact parity (audit B4a).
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
                        if strict_numeric {
                            // Audit R2-B1a/c: Int into Map<Float> breaks OnDag::same / map_value_schema!
                            return Err(StreamBail);
                        }
                        b.append_value(v as f64);
                        Ok(())
                    }
                    DynNode::NullOnly { len, saw_null } => {
                        let mut b = Int64Builder::with_capacity(scratch.cap_hint.max(*len + 1));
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
                        if strict_numeric {
                            // Audit R2-B1a/c: Float into Map<Int> breaks OnDag::same / map_value_schema!
                            return Err(StreamBail);
                        }
                        // Online lossless Int64 -> Float64 widening (SE-6)!
                        node.widen_int_to_float();
                        let DynNode::Float { b, .. } = node else {
                            unreachable!()
                        };
                        b.append_value(f);
                        Ok(())
                    }
                    DynNode::NullOnly { len, saw_null } => {
                        let mut b = Float64Builder::with_capacity(scratch.cap_hint.max(*len + 1));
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
                    item_hint: arena.list_item(hint),
                };
            }
            let DynNode::List {
                offsets,
                valid,
                items,
                saw_null,
                saw_non_empty,
                item_hint,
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
            let ih = *item_hint;
            let mut count = 0usize;
            loop {
                sc.ws();
                ingest_dyn_value(
                    sc,
                    items,
                    arena,
                    ih,
                    infer_cfg,
                    norm_cfg,
                    depth + 1,
                    scratch,
                    map_depth,
                    strict_numeric,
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
                if let Some((forced, allow_fixed_record, val_hint)) = arena.map_info(hint) {
                    let mut m = DynNode::new_map(forced, allow_fixed_record, val_hint);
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
                    sc,
                    node,
                    arena,
                    hint,
                    infer_cfg,
                    norm_cfg,
                    depth,
                    scratch,
                    map_depth,
                    strict_numeric,
                ),
                DynNode::Map { .. } => ingest_dyn_map(
                    sc, node, arena, infer_cfg, norm_cfg, depth, scratch, map_depth,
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
    arena: &MapHintArena,
    hint: u32,
    infer_cfg: &SchemaInferenceConfig,
    norm_cfg: &NormaliseConfig,
    depth: usize,
    scratch: &mut IngestScratch<'r>,
    map_depth: usize,
    strict_numeric: bool,
) -> Result<(), StreamBail> {
    if depth + 1 > MAX_DEPTH {
        return Err(StreamBail);
    }
    let DynNode::Struct {
        len,
        valid,
        keys,
        children,
        child_hints,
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
                // Monotonic field addition! Zero per-key Box<str> heap allocations!
                let i = keys.insert(key)?;
                let ch_hint = arena.resolve_field(hint, key);
                children.push(DynNode::new_null(target_row, false));
                child_hints.push(ch_hint);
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
            child.pad(target_row);
        }
        let ch_hint = child_hints[idx];
        ingest_dyn_value(
            sc,
            child,
            arena,
            ch_hint,
            infer_cfg,
            norm_cfg,
            depth + 1,
            scratch,
            map_depth,
            strict_numeric,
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

#[allow(clippy::too_many_arguments)]
fn ingest_dyn_map<'r>(
    sc: &mut FastScanner<'r>,
    node: &mut DynNode,
    arena: &MapHintArena,
    infer_cfg: &SchemaInferenceConfig,
    norm_cfg: &NormaliseConfig,
    depth: usize,
    scratch: &mut IngestScratch<'r>,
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
        allow_fixed_record,
        val_hint,
        ..
    } = node
    else {
        return Err(StreamBail);
    };
    let is_fixed_rec = *allow_fixed_record;
    let vh = *val_hint;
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

    let check_force = !infer_cfg.force_field_types.is_empty();
    let check_parent_force = !infer_cfg.force_parent_field_types.is_empty();
    let check_no_unify = !infer_cfg.no_unify.is_empty();
    let keys_start = scratch.map_keys.len();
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
        if (check_force && infer_cfg.force_field_types.contains_key(k_cow.as_ref()))
            || (check_parent_force
                && infer_cfg
                    .force_parent_field_types
                    .contains_key(k_cow.as_ref()))
            || (check_no_unify && infer_cfg.no_unify.contains(k_cow.as_ref()))
        {
            scratch.map_keys.truncate(keys_start);
            return Err(StreamBail);
        }
        if using_set {
            if !scratch.map_seen[map_depth].insert(k_cow) {
                scratch.map_keys.truncate(keys_start);
                return Err(StreamBail);
            }
        } else if count < 16 {
            if scratch.map_keys[keys_start..].contains(&k_cow) {
                scratch.map_keys.truncate(keys_start);
                return Err(StreamBail);
            }
            scratch.map_keys.push(k_cow);
        } else {
            if scratch.map_seen.len() <= map_depth {
                scratch.map_seen.resize_with(map_depth + 1, FxHashSet::default);
            }
            let set = &mut scratch.map_seen[map_depth];
            set.clear();
            for p in scratch.map_keys.drain(keys_start..) {
                set.insert(p);
            }
            using_set = true;
            if !set.insert(k_cow) {
                scratch.map_keys.truncate(keys_start);
                return Err(StreamBail);
            }
        }

        sc.ws();
        sc.expect(b':')?;
        sc.ws();

        push_str_builder(keys, raw_k, kesc)?;

        // Hot fast path for map-of-strings: zero recursion!
        if let DynNode::Utf8 { b, .. } = values.as_mut() {
            if sc.peek() == Some(b'"') {
                let (vs, ve, vesc) = sc.scan_string()?;
                push_str_builder(b, &sc.row[vs..ve], vesc)?;
            } else {
                // Any non-string value in a string map (null, container, or scalar union) bails!
                scratch.map_keys.truncate(keys_start);
                return Err(StreamBail);
            }
        } else if is_fixed_rec {
            // Fixed flat non-null scalar Record map (forced or unforced, e.g. Wikidata `labels`):
            // enforce exact per-entry schema invariance (same field set, all required, same
            // non-null scalar leaf types, `strict_numeric = true`, zero `{}` or `null`),
            // guaranteeing exact `OnDag::same` / `map_value_schema` / `unify_record_schemas` parity!
            if sc.peek() != Some(b'{') {
                scratch.map_keys.truncate(keys_start);
                return Err(StreamBail);
            }
            let mut prev_n = 0usize;
            let mut prev_req = 0u64;
            let mut prev_tags = [0u8; 64];
            if let DynNode::Struct {
                keys,
                children,
                req_lo,
                ..
            } = values.as_ref()
            {
                prev_n = keys.len();
                prev_req = *req_lo;
                for (j, ch) in children.iter().enumerate().take(64) {
                    prev_tags[j] = ch.non_null_scalar_tag();
                }
            }
            ingest_dyn_value(
                sc,
                values,
                arena,
                vh,
                infer_cfg,
                norm_cfg,
                depth + 1,
                scratch,
                map_depth + 1,
                true,
            )?;
            let ok_inv = match values.as_ref() {
                DynNode::Struct {
                    keys,
                    children,
                    req_lo,
                    saw_null,
                    saw_empty_obj,
                    obj_count,
                    ..
                } if !*saw_null
                    && !*saw_empty_obj
                    && !keys.is_empty()
                    && keys.len() <= 64 =>
                {
                    if *obj_count == 1 {
                        let full = if keys.len() == 64 {
                            u64::MAX
                        } else {
                            (1u64 << keys.len()) - 1
                        };
                        let no_field_overrides = (!check_force
                            && !check_parent_force
                            && !check_no_unify)
                            || keys.iter().all(|nm| {
                                !infer_cfg.force_field_types.contains_key(nm)
                                    && !infer_cfg.force_parent_field_types.contains_key(nm)
                                    && !infer_cfg.no_unify.contains(nm)
                            });
                        *req_lo == full
                            && no_field_overrides
                            && children.iter().all(|c| c.non_null_scalar_tag() != 0)
                    } else {
                        keys.len() == prev_n
                            && *req_lo == prev_req
                            && children
                                .iter()
                                .enumerate()
                                .all(|(j, c)| c.non_null_scalar_tag() == prev_tags[j])
                    }
                }
                _ => false,
            };
            if !ok_inv {
                scratch.map_keys.truncate(keys_start);
                return Err(StreamBail);
            }
        } else {
            // Plain non-null scalar map (forced or unforced): reject null/{}/[, and enforce
            // `strict_numeric = true` so Int <-> Float never coerces in either direction!
            if matches!(sc.peek(), Some(b'n' | b'{' | b'[')) {
                scratch.map_keys.truncate(keys_start);
                return Err(StreamBail);
            }
            ingest_dyn_value(
                sc,
                values,
                arena,
                vh,
                infer_cfg,
                norm_cfg,
                depth + 1,
                scratch,
                map_depth + 1,
                true,
            )?;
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
                scratch.map_keys.truncate(keys_start);
                return Err(StreamBail);
            }
        }
    }
    scratch.map_keys.truncate(keys_start);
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
            DynNode::Struct { keys, children, .. },
            DirectNode::Record { record, .. },
        ) => {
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
        _ => false, // e.g., Struct vs Map (SE-1), scalar promotion, union -> per-block fallback!
    }
}

/// Build an all-null Arrow array matching `target`'s exact nullability contract:
/// non-nullable Records (`optional: false`) are null at row `i` iff their parent Struct is null
/// at row `i` (`parent_nulls`), matching `normalise/typed.rs:416-443` for top-level `None` rows
/// AND `normalise/plan.rs` for absent/null fields inside non-null parent objects.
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
/// matching `target_dt` and `target`!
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
                    let val_arr = reconcile_node(
                        *values,
                        t_vals,
                        kv_fields[1].data_type(),
                        native_map,
                        None,
                    )?;
                    let key_arr: ArrayRef = Arc::new(keys.finish());
                    let entries =
                        StructArray::try_new(kv_fields.clone(), vec![key_arr, val_arr], None)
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
                    let val_arr = reconcile_node(
                        *values,
                        t_vals,
                        kv_fields[1].data_type(),
                        native_map,
                        None,
                    )?;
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

/// Zero-copy O(num_fields) field-order permutation & missing-field null insertion (SE-8).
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
// 6. Full Parallel Execution Driver (`run_dyn_col_one_pass`)
// ---------------------------------------------------------------------------

#[allow(clippy::large_enum_variant)]
enum BlockOutcome {
    Fast {
        root: DynNode,
        schema: Option<DynSchema>,
    },
    /// Block hit duplicate key, union, syntax error, or map-homogeneity bail.
    /// Partial buffers are dropped immediately; fast interned `infer_to_builder` runs
    /// ONLY if at least one sibling block stayed fast (otherwise `run_direct_pipe` handles all).
    Fallback,
}

/// Fast O(schema_nodes) check whether a probed `DynNode` contains any object
/// meeting `map_threshold` (zero `extract_schema` / `Dag` / `SchemaBuilder` allocations when false).
fn has_map_candidate_node(node: &DynNode, infer_cfg: &SchemaInferenceConfig, depth: usize) -> bool {
    match node {
        DynNode::List { items, .. } => has_map_candidate_node(items, infer_cfg, depth + 1),
        DynNode::Map { values, .. } => has_map_candidate_node(values, infer_cfg, depth + 1),
        DynNode::Struct { keys, children, .. } => {
            if (depth >= 1 || !infer_cfg.no_root_map) && keys.len() >= infer_cfg.map_threshold {
                return true;
            }
            children
                .iter()
                .any(|ch| has_map_candidate_node(ch, infer_cfg, depth + 1))
        }
        _ => false,
    }
}

/// Root-level reconciliation admissibility check directly against `&DirectRecord`
/// (avoids cloning `compiled.root` on wide schemas).
fn can_reconcile_root(dyn_node: &DynNode, target_rec: &DirectRecord) -> bool {
    match dyn_node {
        DynNode::NullOnly { .. } => true,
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
    let eligible = rows.iter().any(|r| r.is_some_and(|s| !s.trim().is_empty()))
        && prune.is_empty()
        && infer_cfg.wrap_root == norm_cfg.wrap_root
        && !infer_cfg.debug
        && matches!(infer_cfg.delimiter, None | Some(b'\n'))
        && norm_cfg.map_encoding != MapEncoding::Entries
        && !norm_cfg.coerce_string
        && infer_cfg.force_scalar_promotion.is_empty();

    if !eligible {
        return run_direct_pipe(rows, infer_cfg, norm_cfg, prune);
    }

    let first_non_empty_idx = rows
        .iter()
        .position(|r| r.is_some_and(|s| !s.trim().is_empty()));
    let is_giant_row = first_non_empty_idx
        .and_then(|idx| rows[idx])
        .is_some_and(|s| s.len() >= GIANT_ROW_BYTES);
    let has_forced_map_cfg = infer_cfg.force_field_types.values().any(|t| t == "map");

    let ndjson = infer_cfg.delimiter == Some(b'\n');
    let batch_rows = rows
        .len()
        .div_ceil(rayon::current_num_threads() * 4)
        .max(1);

    let ingest_rows_into = |root: &mut DynNode,
                            chunk: &[Option<&str>],
                            arena_ref: &MapHintArena,
                            cap_hint: usize|
     -> bool {
        let mut scratch = IngestScratch::with_capacity_hint(cap_hint);
        for opt_row in chunk {
            let Some(raw) = opt_row else {
                root.pad(root.len() + 1);
                continue;
            };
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
                    child_hints,
                    req_lo,
                    obj_count,
                    ..
                } = root
                else {
                    unreachable!()
                };
                let target_row = *len;
                let init_ok = if keys.is_empty() {
                    let ch_hint = arena_ref.resolve_field(arena_ref.root, field.as_str());
                    match keys.insert(field.as_str()) {
                        Ok(_) => {
                            children.push(DynNode::new_null(target_row, false));
                            child_hints.push(ch_hint);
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
                    let ch_hint = child_hints[0];
                    let r = ingest_dyn_value(
                        &mut sc,
                        &mut children[0],
                        arena_ref,
                        ch_hint,
                        infer_cfg,
                        norm_cfg,
                        0,
                        &mut scratch,
                        0,
                        false,
                    )
                    .and_then(|_| sc.end());
                    if r.is_ok() {
                        *obj_count += 1;
                        valid.append_non_null();
                        *len += 1;
                    }
                    r
                }
            } else if sc.peek() == Some(b'{') {
                ingest_dyn_struct(
                    &mut sc,
                    root,
                    arena_ref,
                    arena_ref.root,
                    infer_cfg,
                    norm_cfg,
                    0,
                    &mut scratch,
                    0,
                    false,
                )
                .and_then(|_| sc.end())
            } else {
                Err(StreamBail)
            };
            if res.is_err() {
                return false;
            }
        }
        true
    };

    let ingest_block = |chunk: &[Option<&str>], arena_ref: &MapHintArena| -> BlockOutcome {
        let mut root = DynNode::new_struct();
        if ingest_rows_into(&mut root, chunk, arena_ref, chunk.len()) {
            let schema = root.extract_schema();
            BlockOutcome::Fast {
                root,
                schema: Some(schema),
            }
        } else {
            // Drop partial buffers immediately to keep peak live heap minimal!
            drop(root);
            BlockOutcome::Fallback
        }
    };

    // Zero-Throwaway `DynNode` Prefix Probe (replaces throwaway `infer_to_rewritten_dag` /
    // `SchemaBuilder` / `ObjectStrategy` 8-row probe!):
    // - Normal rows (>= 24): ingest first 8 non-empty rows directly into `DynNode` (using
    //   `KeyTable` with zero per-field `Box<str>` allocs).
    //   * If it bails on a union/syntax error: delegate straight to parallel `StreamPlan`.
    //   * If no map candidates exist (e.g. wide/flat/nested records) and `probe_end <= batch_rows`:
    //     KEEP `probe_root` as Block 0's prefix (0% wasted work, 0 wasted probe allocations!).
    //   * If map candidates exist (forced map or nested struct >= `map_threshold`): derive
    //     `MapHintArena` via `to_dag` -> `rewrite_dag_root` -> `MapHintArena::from_dag`
    //     (still zero `SchemaBuilder` / `simd-json`!).
    // - Giant rows with forced maps: 1-row `infer_to_rewritten_dag` probe for forced map hints.
    // - Giant rows without forced maps: Target A2 Single-Row Pass-1 Scout below.
    let mut arena = MapHintArena::empty();
    let mut block0_prefix: Option<(DynNode, usize)> = None;

    if !is_giant_row && rows.len() >= 24 {
        let mut probe_end = 0usize;
        let mut non_empty = 0usize;
        for (idx, opt_row) in rows.iter().enumerate() {
            probe_end = idx + 1;
            if opt_row.is_some_and(|s| !s.trim().is_empty()) {
                non_empty += 1;
                if non_empty == 8 {
                    break;
                }
            }
        }
        if non_empty > 0 {
            let mut probe_root = DynNode::new_struct();
            let cap_for_b0 = batch_rows.min(rows.len());
            if !ingest_rows_into(&mut probe_root, &rows[..probe_end], &arena, cap_for_b0) {
                drop(probe_root);
                return run_direct_pipe_with_mode(rows, infer_cfg, norm_cfg, prune, false);
            }
            let needs_map_probe = has_forced_map_cfg
                || !infer_cfg.force_parent_field_types.is_empty()
                || has_map_candidate_node(&probe_root, infer_cfg, 0);
            if needs_map_probe {
                let pschema = probe_root.extract_schema();
                drop(probe_root);
                let mut pdag = Dag::new();
                if let Some(raw_proot) = pschema.to_dag(&mut pdag) {
                    #[cfg_attr(not(feature = "dag-typed-ir"), allow(unused_mut))]
                    let (mut pdag, proot) = rewrite_dag_root(pdag, raw_proot, infer_cfg);
                    #[cfg(feature = "dag-typed-ir")]
                    let mat_proot = pdag.materialize_tree_for_avro(proot);
                    #[cfg(not(feature = "dag-typed-ir"))]
                    let mat_proot = proot;
                    if !admitted(&pdag, mat_proot, 0, &mut FxHashSet::default()) {
                        return run_direct_pipe_with_mode(rows, infer_cfg, norm_cfg, prune, false);
                    }
                    arena = MapHintArena::from_dag(&pdag, mat_proot, infer_cfg);
                }
            } else if probe_end <= batch_rows {
                // Zero wasted work: Block 0 resumes directly at `rows[probe_end..batch_rows]`!
                block0_prefix = Some((probe_root, probe_end));
            } else {
                drop(probe_root);
            }
        }
    } else if is_giant_row && has_forced_map_cfg && rows.len() >= 2 {
        if let Some(first_row) = first_non_empty_idx.and_then(|i| rows[i]) {
            let mut pcfg = infer_cfg.clone();
            pcfg.avro = true;
            #[cfg_attr(not(feature = "dag-typed-ir"), allow(unused_mut))]
            if let Ok((mut pdag, proot, _)) = infer_to_rewritten_dag(&[first_row], &pcfg) {
                #[cfg(feature = "dag-typed-ir")]
                let mat_proot = pdag.materialize_tree_for_avro(proot);
                #[cfg(not(feature = "dag-typed-ir"))]
                let mat_proot = proot;
                if !admitted(&pdag, mat_proot, 0, &mut FxHashSet::default()) {
                    return run_direct_pipe_with_mode(rows, infer_cfg, norm_cfg, prune, false);
                }
                arena = MapHintArena::from_dag(&pdag, mat_proot, infer_cfg);
            }
        }
    }

    // PASS 1: Single parallel pass simultaneously inferring block schema AND building Arrow buffers!
    let num_blocks = rows.len().div_ceil(batch_rows);
    let mut outcomes: Vec<BlockOutcome> = if let Some((mut b0_root, b0_done)) = block0_prefix {
        let b0_end = batch_rows.min(rows.len());
        let (b0_out, mut rest) = rayon::join(
            || {
                let tail = &rows[b0_done..b0_end];
                if tail.is_empty() || ingest_rows_into(&mut b0_root, tail, &arena, b0_end) {
                    let schema = b0_root.extract_schema();
                    BlockOutcome::Fast {
                        root: b0_root,
                        schema: Some(schema),
                    }
                } else {
                    drop(b0_root);
                    BlockOutcome::Fallback
                }
            },
            || {
                rows[b0_end..]
                    .par_chunks(batch_rows)
                    .map(|chunk| ingest_block(chunk, &arena))
                    .collect::<Vec<BlockOutcome>>()
            },
        );
        let mut all = Vec::with_capacity(rest.len() + 1);
        all.push(b0_out);
        all.append(&mut rest);
        all
    } else if is_giant_row && !has_forced_map_cfg && num_blocks > 1 {
        let scout_b = first_non_empty_idx.unwrap_or(0) / batch_rows;
        let scout_start = scout_b * batch_rows;
        let scout_end = (scout_start + batch_rows).min(rows.len());
        let scout_out = ingest_block(&rows[scout_start..scout_end], &arena);
        if matches!(scout_out, BlockOutcome::Fallback) {
            return run_direct_pipe_with_mode(rows, infer_cfg, norm_cfg, prune, false);
        }
        let mut scout_slot = Some(scout_out);
        let mut rest: Vec<BlockOutcome> = (0..num_blocks)
            .into_par_iter()
            .filter(|&b| b != scout_b)
            .map(|b| {
                let s = b * batch_rows;
                let e = (s + batch_rows).min(rows.len());
                ingest_block(&rows[s..e], &arena)
            })
            .collect();
        let mut all = Vec::with_capacity(num_blocks);
        let mut rest_iter = rest.drain(..);
        for b in 0..num_blocks {
            if b == scout_b {
                all.push(scout_slot.take().unwrap());
            } else {
                all.push(rest_iter.next().unwrap());
            }
        }
        all
    } else {
        rows.par_chunks(batch_rows)
            .map(|chunk| ingest_block(chunk, &arena))
            .collect()
    };

    let total_blocks = outcomes.len();
    let fast_blocks_pass1 = outcomes
        .iter()
        .filter(|o| matches!(o, BlockOutcome::Fast { .. }))
        .count();

    // If ZERO blocks survived Pass 1 (e.g., corpus-wide union or deep exotic schema),
    // delegate directly to `Org 1` (fast interned S1 + shared FallbackDecoder) with zero extra work!
    if fast_blocks_pass1 == 0 {
        drop(outcomes);
        return run_direct_pipe_with_mode(rows, infer_cfg, norm_cfg, prune, false);
    }

    // STAGE 2: Merge ONLY the B tiny per-block schemas in exact order 0..B-1 (zero-clone move)!
    let all_fast = fast_blocks_pass1 == total_blocks;
    let merged_dag_pair: Option<(Dag, Id)> = if all_fast {
        let mut merged = DynSchema::Empty;
        let mut merge_ok = true;
        for o in &mut outcomes {
            if let BlockOutcome::Fast { schema, .. } = o {
                if let Some(sc) = schema.take() {
                    if !merged.merge_from(sc) {
                        merge_ok = false;
                        break;
                    }
                }
            }
        }
        if merge_ok && has_forced_map_cfg && merged.has_forced_map_ambiguity(infer_cfg) {
            // Audit R3-B1: Org 0a runs per-row `merge_forced_rows` when `force_field_types`
            // has `"map"`; delegate cleanly whenever a forced map field was ingested as a
            // heterogeneous/nullable `DynSchema::Struct` or saw explicit `null`!
            drop(outcomes);
            return run_direct_pipe(rows, infer_cfg, norm_cfg, prune);
        }
        if merge_ok {
            let mut dag = Dag::new();
            merged
                .to_dag(&mut dag)
                .map(|raw_root| rewrite_dag_root(dag, raw_root, infer_cfg))
        } else {
            None
        }
    } else {
        None
    };

    // If some blocks fell back OR cross-block merge hit a multi-type union, merge block schemas
    // via exact `SchemaBuilder` using fast interned `infer_to_builder` ONLY for failed blocks!
    let (mut dag, rewritten_root) = match merged_dag_pair {
        Some(pair) => pair,
        None => {
            // Audits B1b/B1c/R3-B1: if any fast block collapsed an object into `DynSchema::Map`,
            // OR `force_field_types` contains `"map"` (requiring per-row `merge_forced_rows`),
            // delegate cleanly to `Org 1` for exact full-corpus Layer-1 inference!
            let any_fast_map = has_forced_map_cfg
                || outcomes.iter_mut().any(|o| match o {
                    BlockOutcome::Fast { root, schema } => {
                        schema.get_or_insert_with(|| root.extract_schema()).has_any_map()
                    }
                    BlockOutcome::Fallback => false,
                });
            if any_fast_map {
                drop(outcomes);
                return run_direct_pipe(rows, infer_cfg, norm_cfg, prune);
            }
            let mut builder = get_builder(infer_cfg.schema_uri.as_deref());
            let mut tmp_dag = Dag::new();
            let mut added_any = false;
            for (b_idx, o) in outcomes.iter_mut().enumerate() {
                match o {
                    BlockOutcome::Fast { root, schema } => {
                        let sc = schema.get_or_insert_with(|| root.extract_schema());
                        if !matches!(sc, DynSchema::Empty) {
                            if let Some(id) = sc.to_dag_for_merge(&mut tmp_dag) {
                                let val = tmp_dag.to_value(id);
                                builder.add_schema(val);
                                added_any = true;
                            }
                        }
                    }
                    BlockOutcome::Fallback => {
                        let start = b_idx * batch_rows;
                        let end = (start + batch_rows).min(rows.len());
                        let present: Vec<&str> = rows[start..end]
                            .iter()
                            .flatten()
                            .copied()
                            .filter(|s| !s.trim().is_empty())
                            .collect();
                        if !present.is_empty() {
                            let fb = infer_to_builder(&present, infer_cfg)?;
                            builder.add_builder(fb);
                            added_any = true;
                        }
                    }
                }
            }
            drop(tmp_dag);
            if !added_any {
                drop(outcomes);
                return run_direct_pipe(rows, infer_cfg, norm_cfg, prune);
            }
            let mut dag = Dag::new();
            let raw_root = builder.to_dag(&mut dag);
            #[cfg(feature = "dag-typed-ir")]
            let raw_root = dag.materialize_tree_for_avro(raw_root);
            let raw_root = strip_empty_required(&mut dag, raw_root);
            rayon::spawn(move || drop(builder));
            rewrite_dag_root(dag, raw_root, infer_cfg)
        }
    };

    // STAGE 3: Direct zero-Value compilation (`DirectPipeIR`) without cloning `compiled.root`!
    let compiled = compile_from_dag(&mut dag, rewritten_root, prune, native_map)?;

    // Pre-check which blocks need fallback so we compile FallbackDecoder ONCE lazily if needed!
    let needs_any_fallback = !compiled.direct_admitted
        || compiled.fields.is_empty()
        || outcomes.iter().any(|o| match o {
            BlockOutcome::Fast { root, .. } => !can_reconcile_root(root, &compiled.root),
            BlockOutcome::Fallback => true,
        });
    let fallback_avro_val = needs_any_fallback
        .then(|| materialize_avro_value_for_fallback(Some((&mut dag, rewritten_root)), &compiled));
    let fallback_plan = fallback_avro_val
        .as_ref()
        .map(|avro_val| crate::normalise::NormalisePlan::new(avro_val, norm_cfg, prune));
    let fb_decoder = fallback_plan
        .as_ref()
        .map(|plan| FallbackDecoder::new(plan, &compiled.fields, true));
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
                    if can_reconcile_root(&root, &compiled.root) {
                        let struct_arr = reconcile_root_struct(
                            root,
                            &compiled.root,
                            &compiled.fields,
                            native_map,
                        )?;
                        return Ok((struct_arr, Vec::new(), true));
                    }
                    // Drop incompatible DynNode BEFORE fallback decode to bound peak live heap!
                    drop(root);
                }
            }
            // Per-block fallback decode using already-computed final schema!
            if compiled.direct_admitted && !compiled.root.has_pruning {
                if let Some(arr) =
                    decode_chunk_direct(&compiled.root, &compiled.fields, norm_cfg, chunk)
                {
                    return Ok((arr, Vec::new(), false));
                }
            }
            let (arr, pr) = fb_decoder
                .as_ref()
                .unwrap()
                .decode_chunk(chunk, b_idx * batch_rows)?;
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
