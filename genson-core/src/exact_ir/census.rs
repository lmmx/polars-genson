//! Comprehensive structural census for Wikidata, held-out, and adverse JSON corpora.
//!
//! Quantifies exact algebraic compression, shape Zipf concentration, key-prediction
//! hit rates, absorption rates, repeated substructure factoring across sibling keys,
//! required-set dynamics, and Layer-2 `OnDag` redundancy before pricing or building IRs.

use crate::exact_ir::classify_long_number;
use crate::tape::{read, unescape, Invalid, Sink};
use crate::SchemaInferenceConfig;
use rustc_hash::{FxHashMap, FxHashSet};
use serde::Serialize;
use std::hash::Hasher;

type KeyId = u32;
type NodeId = u32;
type ObjId = u32;
type ShapeId = u32;

const NONE: u32 = u32::MAX;
const BIT_NULL: u8 = 1 << 0;
const BIT_BOOL: u8 = 1 << 1;
const BIT_INT: u8 = 1 << 2;
const BIT_FLOAT: u8 = 1 << 3;
const BIT_STR: u8 = 1 << 4;

const ORD_NONE: u8 = 0;
const ORD_OBJ: u8 = 1;
const ORD_ARR: u8 = 2;
const ORD_OBJ_ARR: u8 = 3;
const ORD_ARR_OBJ: u8 = 4;

#[inline]
fn fx_hash_bytes(b: &[u8]) -> u64 {
    let mut h = rustc_hash::FxHasher::default();
    h.write(b);
    h.finish()
}

#[inline]
fn fx_hash_u64s(words: &[u64]) -> u64 {
    let mut h = rustc_hash::FxHasher::default();
    for &w in words {
        h.write_u64(w);
    }
    h.finish()
}

#[derive(Clone, Copy, Debug)]
struct CNode {
    scalars: u8,
    compound_order: u8,
    arr: NodeId,
    obj: ObjId,
}

impl CNode {
    const fn empty() -> Self {
        Self {
            scalars: 0,
            compound_order: ORD_NONE,
            arr: NONE,
            obj: NONE,
        }
    }

    fn record_obj(&mut self) -> bool {
        let old = self.compound_order;
        self.compound_order = match old {
            ORD_NONE => ORD_OBJ,
            ORD_ARR => ORD_ARR_OBJ,
            other => other,
        };
        self.compound_order != old
    }

    fn record_arr(&mut self) -> bool {
        let old = self.compound_order;
        self.compound_order = match old {
            ORD_NONE => ORD_ARR,
            ORD_OBJ => ORD_OBJ_ARR,
            other => other,
        };
        self.compound_order != old
    }

    fn add_scalar(&mut self, bit: u8) -> bool {
        let old = self.scalars;
        if bit == BIT_INT {
            if self.scalars & BIT_FLOAT == 0 {
                self.scalars |= BIT_INT;
            }
        } else if bit == BIT_FLOAT {
            self.scalars = (self.scalars & !BIT_INT) | BIT_FLOAT;
        } else {
            self.scalars |= bit;
        }
        self.scalars != old
    }
}

struct CObj {
    props: Vec<(KeyId, NodeId)>,
    index: FxHashMap<KeyId, usize>,
    req: FxHashSet<KeyId>,
    initialized: bool,
    visits: u64,
    last_shape: ShapeId,
}

impl CObj {
    fn new() -> Self {
        Self {
            props: Vec::new(),
            index: FxHashMap::default(),
            req: FxHashSet::default(),
            initialized: false,
            visits: 0,
            last_shape: NONE,
        }
    }
}

#[derive(Default)]
struct ShapeTrie {
    /// (parent_shape, key_id) -> child_shape
    edges: FxHashMap<(ShapeId, KeyId), ShapeId>,
    /// Most-recently-followed / dominant next key from a shape
    hot_next: Vec<(KeyId, ShapeId)>,
    /// Counts per shape for Zipf distribution
    shape_obj_counts: Vec<u64>,
    shape_key_lens: Vec<u32>,
    /// Unordered key sets seen (sorted Vec<KeyId>)
    unordered_sets: FxHashSet<Vec<KeyId>>,
}

impl ShapeTrie {
    fn new() -> Self {
        Self {
            edges: FxHashMap::default(),
            hot_next: vec![(NONE, NONE)],
            shape_obj_counts: vec![0],
            shape_key_lens: vec![0],
            unordered_sets: FxHashSet::default(),
        }
    }

    fn step(&mut self, cur: ShapeId, key: KeyId, cur_len: u32) -> (ShapeId, bool) {
        let (hk, hs) = self.hot_next[cur as usize];
        let hit = hk == key && hs != NONE;
        let next = if hit {
            hs
        } else if let Some(&s) = self.edges.get(&(cur, key)) {
            self.hot_next[cur as usize] = (key, s);
            s
        } else {
            let s = self.shape_obj_counts.len() as ShapeId;
            self.shape_obj_counts.push(0);
            self.shape_key_lens.push(cur_len + 1);
            self.hot_next.push((NONE, NONE));
            self.edges.insert((cur, key), s);
            self.hot_next[cur as usize] = (key, s);
            s
        };
        (next, hit)
    }
}

#[derive(Serialize, Debug, Clone)]
pub struct CensusReport {
    pub workload: String,
    pub rows_total: u64,
    pub rows_non_empty: u64,
    pub rows_unsupported: u64,
    pub total_bytes: u64,
    pub total_tokens: u64,
    pub total_objects: u64,
    pub total_empty_objects: u64,
    pub total_arrays: u64,
    pub total_array_items: u64,
    pub total_nulls: u64,
    pub total_keys: u64,
    pub distinct_keys: u64,
    pub escaped_keys: u64,
    pub dup_key_objects: u64,
    pub dup_key_occurrences: u64,

    // Uniqueness & dedup opportunities
    pub unique_raw_rows: u64,
    pub raw_row_u_over_n: f64,
    pub unique_skel_rows: u64,
    pub skel_row_u_over_n: f64,
    pub unique_obj_value_skels: u64,
    pub obj_skel_u_over_n: f64,

    // Ordered shape (Hidden Class) Zipf concentration
    pub unique_ordered_shapes: u64,
    pub unique_unordered_key_sets: u64,
    pub shape_top1_obj_pct: f64,
    pub shape_top4_obj_pct: f64,
    pub shape_top16_obj_pct: f64,
    pub shape_top64_obj_pct: f64,
    pub shape_top1_key_pct: f64,
    pub shape_top4_key_pct: f64,
    pub shape_top16_key_pct: f64,
    pub shape_top64_key_pct: f64,

    // Key discovery prediction hit rates
    pub global_last_key_hit_pct: f64,
    pub node_slot_key_hit_pct: f64,
    pub shape_pred_key_hit_pct: f64,
    pub node_first_key_hit_pct: f64,

    // Exact absorption rates (Left-Regular Band no-op visits)
    pub absorbed_rows_pct: f64,
    pub absorbed_objs_any_order_pct: f64,
    pub absorbed_objs_same_shape_pct: f64,
    pub absorbed_objs_same_shape_key_share_pct: f64,
    pub absorbed_array_items_pct: f64,

    // Required-set dynamics
    pub obj_visits_empty_req_pct: f64,
    pub obj_visits_full_req_pct: f64,
    pub obj_visits_wide_gt64_pct: f64,
    pub total_req_evictions: u64,

    // Final merged Layer-1 Summary tree vs canonical factored DAG
    pub tree_nodes: u64,
    pub dag_unique_nodes: u64,
    pub node_factoring_ratio: f64,
    pub tree_objs: u64,
    pub dag_unique_objs: u64,
    pub obj_factoring_ratio: f64,
    pub root_props: u64,
    pub root_distinct_child_classes: u64,
    pub wide_objs_count: u64,
    pub wide_objs_uniform_count: u64,
    pub wide_objs_total_slots: u64,
    pub wide_objs_distinct_child_classes: u64,
    pub wide_objs_uniform_slot_pct: f64,

    // Layer-2 field-independence & sibling redundancy on merged Summary
    pub l2_prop_edges_total: u64,
    pub l2_prop_edges_field_independent_dup: u64,
    pub l2_prop_edges_special_field: u64,
    pub l2_wide_obj_sibling_dup_ratio: f64,
}

struct ObjFrame {
    obj_id: ObjId,
    mutated: bool,
    member_pos: usize,
    cur_key: KeyId,
    seen_keys: FxHashSet<KeyId>,
    seen_ordered: Vec<KeyId>,
    has_dup: bool,
    shape: ShapeId,
    skel_hash: u64,
    key_count_in_obj: u64,
}

struct ListFrame {
    items_node: NodeId,
    mutated: bool,
    skel_hash: u64,
}

enum Frame {
    Obj(ObjFrame),
    List(ListFrame),
}

struct CensusState {
    // Key table
    key_bytes: Vec<Box<[u8]>>,
    key_map: FxHashMap<Box<[u8]>, KeyId>,
    last_keys: Vec<KeyId>,
    key_at: usize,

    // Exact Layer-1 Summary tree
    nodes: Vec<CNode>,
    objs: Vec<CObj>,
    root: NodeId,

    // Shape trie
    shapes: ShapeTrie,

    // Uniqueness sets
    raw_row_hashes: FxHashSet<u64>,
    skel_row_hashes: FxHashSet<u64>,
    obj_skel_hashes: FxHashSet<u64>,

    // Counters
    total_tokens: u64,
    total_objects: u64,
    total_empty_objects: u64,
    total_arrays: u64,
    total_array_items: u64,
    total_nulls: u64,
    total_keys: u64,
    escaped_keys: u64,
    dup_key_objects: u64,
    dup_key_occurrences: u64,

    global_last_key_hits: u64,
    node_slot_key_hits: u64,
    shape_pred_key_hits: u64,
    node_first_key_checks: u64,
    node_first_key_hits: u64,

    absorbed_rows: u64,
    absorbed_objs_any: u64,
    absorbed_objs_same_shape: u64,
    absorbed_objs_same_shape_keys: u64,
    absorbed_array_items: u64,
    array_items_after_first: u64,

    obj_visits_empty_req: u64,
    obj_visits_full_req: u64,
    obj_visits_wide_gt64: u64,
    total_req_evictions: u64,
}

impl CensusState {
    fn new() -> Self {
        Self {
            key_bytes: Vec::new(),
            key_map: FxHashMap::default(),
            last_keys: Vec::new(),
            key_at: 0,
            nodes: vec![CNode::empty()],
            objs: Vec::new(),
            root: 0,
            shapes: ShapeTrie::new(),
            raw_row_hashes: FxHashSet::default(),
            skel_row_hashes: FxHashSet::default(),
            obj_skel_hashes: FxHashSet::default(),
            total_tokens: 0,
            total_objects: 0,
            total_empty_objects: 0,
            total_arrays: 0,
            total_array_items: 0,
            total_nulls: 0,
            total_keys: 0,
            escaped_keys: 0,
            dup_key_objects: 0,
            dup_key_occurrences: 0,
            global_last_key_hits: 0,
            node_slot_key_hits: 0,
            shape_pred_key_hits: 0,
            node_first_key_checks: 0,
            node_first_key_hits: 0,
            absorbed_rows: 0,
            absorbed_objs_any: 0,
            absorbed_objs_same_shape: 0,
            absorbed_objs_same_shape_keys: 0,
            absorbed_array_items: 0,
            array_items_after_first: 0,
            obj_visits_empty_req: 0,
            obj_visits_full_req: 0,
            obj_visits_wide_gt64: 0,
            total_req_evictions: 0,
        }
    }

    fn intern_key(&mut self, kb: &[u8]) -> KeyId {
        if let Some(&id) = self.key_map.get(kb) {
            return id;
        }
        let id = self.key_bytes.len() as KeyId;
        let owned: Box<[u8]> = kb.into();
        self.key_bytes.push(owned.clone());
        self.key_map.insert(owned, id);
        id
    }

    fn alloc_node(&mut self) -> NodeId {
        let id = self.nodes.len() as NodeId;
        self.nodes.push(CNode::empty());
        id
    }

    fn ensure_obj(&mut self, nid: NodeId) -> (ObjId, bool) {
        let cur = self.nodes[nid as usize].obj;
        if cur != NONE {
            return (cur, false);
        }
        let oid = self.objs.len() as ObjId;
        self.objs.push(CObj::new());
        self.nodes[nid as usize].obj = oid;
        self.nodes[nid as usize].record_obj();
        (oid, true)
    }

    fn ensure_arr(&mut self, nid: NodeId) -> (NodeId, bool) {
        let cur = self.nodes[nid as usize].arr;
        if cur != NONE {
            return (cur, false);
        }
        let child = self.alloc_node();
        self.nodes[nid as usize].arr = child;
        self.nodes[nid as usize].record_arr();
        (child, true)
    }
}

struct CensusSink<'a, 't> {
    st: &'a mut CensusState,
    text: &'t str,
    stack: Vec<Frame>,
    root_target: NodeId,
    root_mutated: bool,
    root_skel: u64,
}

impl<'a, 't> CensusSink<'a, 't> {
    fn target_node(&mut self) -> (NodeId, bool) {
        match self.stack.last_mut() {
            None => (self.root_target, false),
            Some(Frame::List(l)) => (l.items_node, false),
            Some(Frame::Obj(o)) => {
                let key = o.cur_key;
                let obj = &mut self.st.objs[o.obj_id as usize];
                if let Some(&idx) = obj.index.get(&key) {
                    (obj.props[idx].1, false)
                } else {
                    let child = self.st.alloc_node();
                    let obj = &mut self.st.objs[o.obj_id as usize];
                    let idx = obj.props.len();
                    obj.props.push((key, child));
                    obj.index.insert(key, idx);
                    o.mutated = true;
                    (child, true)
                }
            }
        }
    }

    fn finish_value(&mut self, mutated: bool, skel: u64) {
        match self.stack.last_mut() {
            None => {
                self.root_mutated |= mutated;
                self.root_skel = skel;
            }
            Some(Frame::List(l)) => {
                l.mutated |= mutated;
                l.skel_hash = fx_hash_u64s(&[l.skel_hash, skel]);
            }
            Some(Frame::Obj(o)) => {
                o.mutated |= mutated;
                o.skel_hash = fx_hash_u64s(&[o.skel_hash, u64::from(o.cur_key), skel]);
            }
        }
    }

    fn record_scalar(&mut self, bit: u8, tag: u64) -> (bool, u64) {
        self.st.total_tokens += 1;
        let (nid, added_prop) = self.target_node();
        let changed = self.st.nodes[nid as usize].add_scalar(bit) || added_prop;
        (changed, tag)
    }
}

impl Sink for CensusSink<'_, '_> {
    type Value = (bool, u64);
    type List = ();
    type Object = ();

    fn null(&mut self) -> (bool, u64) {
        self.st.total_nulls += 1;
        self.record_scalar(BIT_NULL, 0x101)
    }

    fn boolean(&mut self, _: bool) -> (bool, u64) {
        self.record_scalar(BIT_BOOL, 0x102)
    }

    fn string(&mut self, _: u32, _: u32, _: bool) -> (bool, u64) {
        self.record_scalar(BIT_STR, 0x105)
    }

    fn number(&mut self, start: u32, end: u32, short: bool) -> Result<(bool, u64), Invalid> {
        let (bit, tag) = if short {
            (BIT_INT, 0x103)
        } else {
            match classify_long_number(&self.text[start as usize..end as usize]) {
                Ok(false) => (BIT_INT, 0x103),
                Ok(true) => (BIT_FLOAT, 0x104),
                Err(()) => return Err(Invalid),
            }
        };
        Ok(self.record_scalar(bit, tag))
    }

    fn open_list(&mut self) {
        self.st.total_tokens += 1;
        self.st.total_arrays += 1;
        let (nid, added_prop) = self.target_node();
        let (items_node, created) = self.st.ensure_arr(nid);
        self.stack.push(Frame::List(ListFrame {
            items_node,
            mutated: added_prop || created,
            skel_hash: 0x2001,
        }));
    }

    fn item(&mut self, _: &mut (), val: (bool, u64)) {
        self.st.total_array_items += 1;
        let had_content = match self.stack.last() {
            Some(Frame::List(l)) => {
                let n = self.st.nodes[l.items_node as usize];
                n.scalars != 0 || n.obj != NONE || n.arr != NONE
            }
            _ => false,
        };
        if had_content {
            self.st.array_items_after_first += 1;
            if !val.0 {
                self.st.absorbed_array_items += 1;
            }
        }
        self.finish_value(val.0, val.1);
    }

    fn close_list(&mut self, _: (), _len: u32) -> Result<(bool, u64), Invalid> {
        let Some(Frame::List(l)) = self.stack.pop() else {
            unreachable!()
        };
        Ok((l.mutated, fx_hash_u64s(&[0x2002, l.skel_hash])))
    }

    fn open_object(&mut self) {
        self.st.total_tokens += 1;
        self.st.total_objects += 1;
        let (nid, added_prop) = self.target_node();
        let (oid, created) = self.st.ensure_obj(nid);
        self.stack.push(Frame::Obj(ObjFrame {
            obj_id: oid,
            mutated: added_prop || created,
            member_pos: 0,
            cur_key: NONE,
            seen_keys: FxHashSet::default(),
            seen_ordered: Vec::new(),
            has_dup: false,
            shape: 0,
            skel_hash: 0x3001,
            key_count_in_obj: 0,
        }));
    }

    fn key(&mut self, _: &mut (), start: u32, end: u32, escaped: bool) {
        self.st.total_tokens += 1;
        self.st.total_keys += 1;
        let raw = &self.text[start as usize..end as usize];
        let kid = if escaped {
            self.st.escaped_keys += 1;
            let dec = unescape(raw);
            self.st.intern_key(dec.as_bytes())
        } else {
            self.st.intern_key(raw.as_bytes())
        };

        // 1. Global positional cache hit (FlatKeys::row_key / RowStates::row_key)
        let at = self.st.key_at;
        self.st.key_at += 1;
        if let Some(&last) = self.st.last_keys.get(at) {
            if last == kid {
                self.st.global_last_key_hits += 1;
            } else {
                self.st.last_keys[at] = kid;
            }
        } else {
            self.st.last_keys.push(kid);
        }

        // 2. Node-local slot prediction + first-key prediction + shape transition prediction
        let Some(Frame::Obj(o)) = self.stack.last_mut() else {
            unreachable!()
        };
        let pos = o.member_pos;
        o.member_pos += 1;
        o.cur_key = kid;
        o.key_count_in_obj += 1;

        let obj = &self.st.objs[o.obj_id as usize];
        if pos < obj.props.len() && obj.props[pos].0 == kid {
            self.st.node_slot_key_hits += 1;
        }
        if pos == 0 && obj.initialized && !obj.props.is_empty() {
            self.st.node_first_key_checks += 1;
            if obj.props[0].0 == kid {
                self.st.node_first_key_hits += 1;
            }
        }

        if o.seen_keys.insert(kid) {
            let (next_shape, pred_hit) =
                self.st
                    .shapes
                    .step(o.shape, kid, o.seen_ordered.len() as u32);
            if pred_hit {
                self.st.shape_pred_key_hits += 1;
            }
            o.shape = next_shape;
            o.seen_ordered.push(kid);
        } else {
            o.has_dup = true;
            self.st.dup_key_occurrences += 1;
        }
    }

    fn member(&mut self, _: &mut (), val: (bool, u64)) {
        self.finish_value(val.0, val.1);
    }

    fn close_object(&mut self, _: (), len: u32, _: bool) -> (bool, u64) {
        let Some(Frame::Obj(mut o)) = self.stack.pop() else {
            unreachable!()
        };
        if len == 0 {
            self.st.total_empty_objects += 1;
        }
        if o.has_dup {
            self.st.dup_key_objects += 1;
        }

        // Record ordered shape + unordered key set
        self.st.shapes.shape_obj_counts[o.shape as usize] += 1;
        let mut sorted = o.seen_ordered.clone();
        sorted.sort_unstable();
        self.st.shapes.unordered_sets.insert(sorted);

        let obj_skel = fx_hash_u64s(&[0x3002, o.skel_hash]);
        self.st.obj_skel_hashes.insert(obj_skel);

        let obj = &mut self.st.objs[o.obj_id as usize];
        let prev_visits = obj.visits;
        let prev_shape = obj.last_shape;
        obj.visits += 1;
        obj.last_shape = o.shape;

        if obj.props.len() > 64 {
            self.st.obj_visits_wide_gt64 += 1;
        }

        if !obj.initialized {
            obj.req = o.seen_keys;
            obj.initialized = true;
            o.mutated = true;
        } else {
            if obj.req.is_empty() {
                self.st.obj_visits_empty_req += 1;
            } else if obj.req.len() == obj.props.len() {
                self.st.obj_visits_full_req += 1;
            }
            let before = obj.req.len();
            obj.req.retain(|k| o.seen_keys.contains(k));
            let evicted = before - obj.req.len();
            if evicted > 0 {
                self.st.total_req_evictions += evicted as u64;
                o.mutated = true;
            }
        }

        if prev_visits > 0 && !o.mutated {
            self.st.absorbed_objs_any += 1;
            if prev_shape == o.shape {
                self.st.absorbed_objs_same_shape += 1;
                self.st.absorbed_objs_same_shape_keys += o.key_count_in_obj;
            }
        }

        (o.mutated, obj_skel)
    }
}

/// Canonical bottom-up hash-consing of the final Layer-1 Summary tree to measure
/// exact repeated substructure factoring and Layer-2 field-independence redundancy.
struct SummaryFactorAudit {
    node_canon_id: Vec<u32>,
    obj_canon_id: Vec<u32>,
    unique_nodes: FxHashMap<(u8, u8, u32, u32), u32>,
    unique_objs: FxHashMap<(Vec<(KeyId, u32)>, Vec<KeyId>), u32>,
    /// Whether a canonical node ID contains a top-level clashing union or anyOf that
    /// depends on the enclosing field name during Layer-2 rewrite_objects.
    node_field_dep: Vec<bool>,
}

impl SummaryFactorAudit {
    fn run(st: &CensusState, cfg: &SchemaInferenceConfig) -> (Self, FactorStats) {
        let mut audit = Self {
            node_canon_id: vec![NONE; st.nodes.len()],
            obj_canon_id: vec![NONE; st.objs.len()],
            unique_nodes: FxHashMap::default(),
            unique_objs: FxHashMap::default(),
            node_field_dep: Vec::new(),
        };
        audit.canon_node(st, st.root);

        // Compute wide-object sibling value factoring & Layer-2 field-independent duplicates
        let mut root_props = 0u64;
        let mut root_distinct = 0u64;
        if st.nodes[st.root as usize].obj != NONE {
            let root_oid = st.nodes[st.root as usize].obj as usize;
            // If wrap_root is active, root has 1 prop whose child is the actual data root
            let target_oid = if st.objs[root_oid].props.len() == 1 {
                let child_nid = st.objs[root_oid].props[0].1;
                if st.nodes[child_nid as usize].obj != NONE {
                    st.nodes[child_nid as usize].obj as usize
                } else {
                    root_oid
                }
            } else {
                root_oid
            };
            let props = &st.objs[target_oid].props;
            root_props = props.len() as u64;
            let distinct: FxHashSet<u32> = props
                .iter()
                .map(|&(_, c)| audit.node_canon_id[c as usize])
                .collect();
            root_distinct = distinct.len() as u64;
        }

        let mut wide_objs_count = 0u64;
        let mut wide_objs_uniform_count = 0u64;
        let mut wide_objs_total_slots = 0u64;
        let mut wide_objs_distinct_child_classes = 0u64;
        let mut wide_objs_uniform_slots = 0u64;

        let mut l2_prop_edges_total = 0u64;
        let mut l2_prop_edges_field_independent_dup = 0u64;
        let mut l2_prop_edges_special_field = 0u64;

        // Track unique (parent_obj_canon, child_canon) vs total prop edges across all objs
        let mut seen_indep_classes: FxHashSet<u32> = FxHashSet::default();

        for obj in &st.objs {
            if obj.props.len() >= 2 {
                wide_objs_count += 1;
                wide_objs_total_slots += obj.props.len() as u64;
                let distinct: FxHashSet<u32> = obj
                    .props
                    .iter()
                    .map(|&(_, c)| audit.node_canon_id[c as usize])
                    .collect();
                wide_objs_distinct_child_classes += distinct.len() as u64;
                if distinct.len() == 1 {
                    wide_objs_uniform_count += 1;
                    wide_objs_uniform_slots += obj.props.len() as u64;
                }
            }
            for &(kid, child) in &obj.props {
                l2_prop_edges_total += 1;
                let kstr = std::str::from_utf8(&st.key_bytes[kid as usize]).unwrap_or("");
                let is_special = cfg.force_field_types.contains_key(kstr)
                    || cfg.force_scalar_promotion.contains(kstr)
                    || cfg.force_parent_field_types.contains_key(kstr)
                    || cfg.no_unify.contains(kstr);
                if is_special {
                    l2_prop_edges_special_field += 1;
                    continue;
                }
                let cc = audit.node_canon_id[child as usize];
                if !audit.node_field_dep[cc as usize] {
                    if !seen_indep_classes.insert(cc) {
                        l2_prop_edges_field_independent_dup += 1;
                    }
                }
            }
        }

        let stats = FactorStats {
            root_props,
            root_distinct,
            wide_objs_count,
            wide_objs_uniform_count,
            wide_objs_total_slots,
            wide_objs_distinct_child_classes,
            wide_objs_uniform_slots,
            l2_prop_edges_total,
            l2_prop_edges_field_independent_dup,
            l2_prop_edges_special_field,
        };
        (audit, stats)
    }

    fn canon_node(&mut self, st: &CensusState, nid: NodeId) -> u32 {
        if self.node_canon_id[nid as usize] != NONE {
            return self.node_canon_id[nid as usize];
        }
        let n = st.nodes[nid as usize];
        let arr_c = if n.arr != NONE {
            self.canon_node(st, n.arr)
        } else {
            NONE
        };
        let obj_c = if n.obj != NONE {
            self.canon_obj(st, n.obj)
        } else {
            NONE
        };
        let key = (n.scalars, n.compound_order, arr_c, obj_c);
        let id = if let Some(&existing) = self.unique_nodes.get(&key) {
            existing
        } else {
            let id = self.unique_nodes.len() as u32;
            self.unique_nodes.insert(key, id);
            // Field-dependent if multiple non-null strategies / clashing scalar union at top level
            let non_null_scalars = (n.scalars & !BIT_NULL).count_ones();
            let non_bare_count = u32::from(n.arr != NONE)
                + u32::from(n.obj != NONE && !st.objs[n.obj as usize].props.is_empty());
            let bare_obj = u32::from(n.obj != NONE && st.objs[n.obj as usize].props.is_empty());
            let field_dep = (non_null_scalars + non_bare_count + bare_obj) >= 2;
            self.node_field_dep.push(field_dep);
            id
        };
        self.node_canon_id[nid as usize] = id;
        id
    }

    fn canon_obj(&mut self, st: &CensusState, oid: ObjId) -> u32 {
        if self.obj_canon_id[oid as usize] != NONE {
            return self.obj_canon_id[oid as usize];
        }
        let obj = &st.objs[oid as usize];
        let mut cprops = Vec::with_capacity(obj.props.len());
        for &(k, child) in &obj.props {
            let cc = self.canon_node(st, child);
            cprops.push((k, cc));
        }
        let mut req: Vec<KeyId> = obj.req.iter().copied().collect();
        req.sort_unstable();
        let key = (cprops, req);
        let id = if let Some(&existing) = self.unique_objs.get(&key) {
            existing
        } else {
            let id = self.unique_objs.len() as u32;
            self.unique_objs.insert(key, id);
            id
        };
        self.obj_canon_id[oid as usize] = id;
        id
    }
}

struct FactorStats {
    root_props: u64,
    root_distinct: u64,
    wide_objs_count: u64,
    wide_objs_uniform_count: u64,
    wide_objs_total_slots: u64,
    wide_objs_distinct_child_classes: u64,
    wide_objs_uniform_slots: u64,
    l2_prop_edges_total: u64,
    l2_prop_edges_field_independent_dup: u64,
    l2_prop_edges_special_field: u64,
}

fn pct(num: u64, den: u64) -> f64 {
    if den == 0 {
        0.0
    } else {
        (num as f64) * 100.0 / (den as f64)
    }
}

pub fn run_census(
    workload: &str,
    rows: &[String],
    wrap_root: Option<&str>,
    cfg: &SchemaInferenceConfig,
) -> CensusReport {
    let mut st = CensusState::new();
    let wrap_child = wrap_root.map(|field| {
        let (oid, _) = st.ensure_obj(st.root);
        let kid = st.intern_key(field.as_bytes());
        let child = st.alloc_node();
        let obj = &mut st.objs[oid as usize];
        obj.props.push((kid, child));
        obj.index.insert(kid, 0);
        obj.req.insert(kid);
        obj.initialized = true;
        child
    });

    let mut rows_non_empty = 0u64;
    let mut rows_unsupported = 0u64;
    let mut total_bytes = 0u64;

    for row in rows {
        let trimmed = row.trim();
        if trimmed.is_empty() {
            continue;
        }
        rows_non_empty += 1;
        total_bytes += trimmed.len() as u64;
        st.raw_row_hashes.insert(fx_hash_bytes(trimmed.as_bytes()));
        st.key_at = 0;

        let target = wrap_child.unwrap_or(st.root);
        let mut sink = CensusSink {
            st: &mut st,
            text: trimmed,
            stack: Vec::with_capacity(16),
            root_target: target,
            root_mutated: false,
            root_skel: 0,
        };
        match read(trimmed, &mut sink) {
            Ok((mutated, skel)) => {
                if rows_non_empty > 1 && !mutated {
                    st.absorbed_rows += 1;
                }
                st.skel_row_hashes.insert(skel);
            }
            Err(_) => {
                rows_unsupported += 1;
            }
        }
    }

    // Shape Zipf distribution (exclude empty root shape 0 unless empty objects occurred)
    let mut shape_pairs: Vec<(u64, u64)> = st
        .shapes
        .shape_obj_counts
        .iter()
        .zip(st.shapes.shape_key_lens.iter())
        .filter(|&(&cnt, _)| cnt > 0)
        .map(|(&cnt, &klen)| (cnt, cnt * u64::from(klen)))
        .collect();
    let unique_ordered_shapes = shape_pairs.len() as u64;
    shape_pairs.sort_unstable_by(|a, b| b.0.cmp(&a.0));
    let top_obj = |k: usize| -> f64 {
        let sum: u64 = shape_pairs.iter().take(k).map(|x| x.0).sum();
        pct(sum, st.total_objects)
    };
    let mut shape_by_keys = shape_pairs.clone();
    shape_by_keys.sort_unstable_by(|a, b| b.1.cmp(&a.1));
    let top_key = |k: usize| -> f64 {
        let sum: u64 = shape_by_keys.iter().take(k).map(|x| x.1).sum();
        pct(sum, st.total_keys)
    };

    let (audit, fstats) = SummaryFactorAudit::run(&st, cfg);

    let tree_nodes = st.nodes.len() as u64;
    let dag_unique_nodes = audit.unique_nodes.len() as u64;
    let tree_objs = st.objs.len() as u64;
    let dag_unique_objs = audit.unique_objs.len() as u64;

    CensusReport {
        workload: workload.to_string(),
        rows_total: rows.len() as u64,
        rows_non_empty,
        rows_unsupported,
        total_bytes,
        total_tokens: st.total_tokens,
        total_objects: st.total_objects,
        total_empty_objects: st.total_empty_objects,
        total_arrays: st.total_arrays,
        total_array_items: st.total_array_items,
        total_nulls: st.total_nulls,
        total_keys: st.total_keys,
        distinct_keys: st.key_bytes.len() as u64,
        escaped_keys: st.escaped_keys,
        dup_key_objects: st.dup_key_objects,
        dup_key_occurrences: st.dup_key_occurrences,
        unique_raw_rows: st.raw_row_hashes.len() as u64,
        raw_row_u_over_n: if rows_non_empty > 0 {
            st.raw_row_hashes.len() as f64 / rows_non_empty as f64
        } else {
            0.0
        },
        unique_skel_rows: st.skel_row_hashes.len() as u64,
        skel_row_u_over_n: if rows_non_empty > 0 {
            st.skel_row_hashes.len() as f64 / rows_non_empty as f64
        } else {
            0.0
        },
        unique_obj_value_skels: st.obj_skel_hashes.len() as u64,
        obj_skel_u_over_n: if st.total_objects > 0 {
            st.obj_skel_hashes.len() as f64 / st.total_objects as f64
        } else {
            0.0
        },
        unique_ordered_shapes,
        unique_unordered_key_sets: st.shapes.unordered_sets.len() as u64,
        shape_top1_obj_pct: top_obj(1),
        shape_top4_obj_pct: top_obj(4),
        shape_top16_obj_pct: top_obj(16),
        shape_top64_obj_pct: top_obj(64),
        shape_top1_key_pct: top_key(1),
        shape_top4_key_pct: top_key(4),
        shape_top16_key_pct: top_key(16),
        shape_top64_key_pct: top_key(64),
        global_last_key_hit_pct: pct(st.global_last_key_hits, st.total_keys),
        node_slot_key_hit_pct: pct(st.node_slot_key_hits, st.total_keys),
        shape_pred_key_hit_pct: pct(st.shape_pred_key_hits, st.total_keys),
        node_first_key_hit_pct: pct(st.node_first_key_hits, st.node_first_key_checks),
        absorbed_rows_pct: pct(st.absorbed_rows, rows_non_empty.saturating_sub(1)),
        absorbed_objs_any_order_pct: pct(st.absorbed_objs_any, st.total_objects),
        absorbed_objs_same_shape_pct: pct(st.absorbed_objs_same_shape, st.total_objects),
        absorbed_objs_same_shape_key_share_pct: pct(st.absorbed_objs_same_shape_keys, st.total_keys),
        absorbed_array_items_pct: pct(st.absorbed_array_items, st.array_items_after_first),
        obj_visits_empty_req_pct: pct(st.obj_visits_empty_req, st.total_objects),
        obj_visits_full_req_pct: pct(st.obj_visits_full_req, st.total_objects),
        obj_visits_wide_gt64_pct: pct(st.obj_visits_wide_gt64, st.total_objects),
        total_req_evictions: st.total_req_evictions,
        tree_nodes,
        dag_unique_nodes,
        node_factoring_ratio: if dag_unique_nodes > 0 {
            tree_nodes as f64 / dag_unique_nodes as f64
        } else {
            1.0
        },
        tree_objs,
        dag_unique_objs,
        obj_factoring_ratio: if dag_unique_objs > 0 {
            tree_objs as f64 / dag_unique_objs as f64
        } else {
            1.0
        },
        root_props: fstats.root_props,
        root_distinct_child_classes: fstats.root_distinct,
        wide_objs_count: fstats.wide_objs_count,
        wide_objs_uniform_count: fstats.wide_objs_uniform_count,
        wide_objs_total_slots: fstats.wide_objs_total_slots,
        wide_objs_distinct_child_classes: fstats.wide_objs_distinct_child_classes,
        wide_objs_uniform_slot_pct: pct(fstats.wide_objs_uniform_slots, fstats.wide_objs_total_slots),
        l2_prop_edges_total: fstats.l2_prop_edges_total,
        l2_prop_edges_field_independent_dup: fstats.l2_prop_edges_field_independent_dup,
        l2_prop_edges_special_field: fstats.l2_prop_edges_special_field,
        l2_wide_obj_sibling_dup_ratio: if fstats.wide_objs_distinct_child_classes > 0 {
            fstats.wide_objs_total_slots as f64 / fstats.wide_objs_distinct_child_classes as f64
        } else {
            1.0
        },
    }
}
