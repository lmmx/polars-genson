//! In-place block-local `SummaryArena` for non-forced JSON schema inference.
//!
//! Replaces per-row `RowStates` hash-consing, `SchemaBuilder`/`SchemaNode`/`ObjectStrategy`
//! tree cloning, per-node `Absorbed` hash sets, per-merge `KeySet` allocations, and repeated
//! `Dag::sym` string hashing with:
//! - `FlatKeys`: contiguous UTF-8 buffer + open-addressing hash table + positional cache
//!   (zero per-key `Box<str>` allocations).
//! - `SummaryArena`: compact 12-byte `SumNode`s merged in place along a cursor stack.
//! - Bitmask `u64` `required` intersection for objects with `<= 64` properties and
//!   epoch-stamped monotone `Vec<u32>` intersection for wider objects (amortized total
//!   evictions `<= |req_0|`, exact under duplicate keys within one object).
//! - One-shot `KeyId` remapping for cross-block merge and one-shot `KeyId -> Sym` mapping
//!   for direct `Dag` emission.
//!
//! Zero `unsafe`. Explicitly declines (`None` / `Err(Unsupported)`) whenever
//! `force_field_types` contains `"map"`, preserving full separation from M1.

use crate::dag::{kw, Dag, Id, Sym};
use crate::genson_rs::interned::{number_kind, read_whole, Unsupported};
use crate::tape::{read, unescape, Invalid, Sink};
use rustc_hash::FxHashMap;
use std::hash::Hasher;

pub(crate) type KeyId = u32;
pub(crate) type NodeId = u32;
pub(crate) type ObjId = u32;

const NONE: u32 = u32::MAX;
const WIDE: usize = 16;
const LONG_LIST: usize = 10;

pub(crate) const BIT_NULL: u8 = 1 << 0;
pub(crate) const BIT_BOOL: u8 = 1 << 1;
pub(crate) const BIT_INT: u8 = 1 << 2;
pub(crate) const BIT_FLOAT: u8 = 1 << 3;
pub(crate) const BIT_STR: u8 = 1 << 4;

// Compound strategy first-seen order (non-bare Object and List).
const ORD_NONE: u8 = 0;
const ORD_OBJ: u8 = 1;
const ORD_ARR: u8 = 2;
const ORD_OBJ_ARR: u8 = 3;
const ORD_ARR_OBJ: u8 = 4;

#[inline]
pub(crate) fn fx_hash_bytes(bytes: &[u8]) -> u64 {
    let mut h = rustc_hash::FxHasher::default();
    h.write(bytes);
    h.finish()
}

/// Contiguous UTF-8 key table with power-of-2 open-addressing lookup and positional cache.
/// Zero per-key heap allocations.
pub(crate) struct FlatKeys {
    bytes: Vec<u8>,
    offs: Vec<u32>,
    hashes: Vec<u64>,
    slots: Vec<u32>,
    last_keys: Vec<KeyId>,
    key_at: usize,
}

impl FlatKeys {
    pub(crate) fn new() -> Self {
        let mut offs = Vec::with_capacity(64);
        offs.push(0);
        FlatKeys {
            bytes: Vec::with_capacity(512),
            offs,
            hashes: Vec::with_capacity(64),
            slots: vec![NONE; 64],
            last_keys: Vec::new(),
            key_at: 0,
        }
    }

    #[inline]
    pub(crate) fn len(&self) -> usize {
        self.hashes.len()
    }

    #[inline]
    pub(crate) fn key_bytes(&self, id: KeyId) -> &[u8] {
        let i = id as usize;
        let s = self.offs[i] as usize;
        let e = self.offs[i + 1] as usize;
        &self.bytes[s..e]
    }

    #[inline]
    pub(crate) fn key_str(&self, id: KeyId) -> &str {
        // Every inserted slice originates from a valid `&str`.
        std::str::from_utf8(self.key_bytes(id)).expect("FlatKeys contains valid UTF-8")
    }

    #[inline]
    pub(crate) fn key_hash(&self, id: KeyId) -> u64 {
        self.hashes[id as usize]
    }

    #[inline]
    pub(crate) fn reset_row_cursor(&mut self) {
        self.key_at = 0;
    }

    #[inline]
    pub(crate) fn row_key(&mut self, key: &str) -> KeyId {
        let at = self.key_at;
        self.key_at += 1;
        let kb = key.as_bytes();
        if let Some(&last) = self.last_keys.get(at) {
            if self.key_bytes(last) == kb {
                return last;
            }
        }
        let id = self.intern_bytes(kb);
        match self.last_keys.get_mut(at) {
            Some(slot) => *slot = id,
            None => self.last_keys.push(id),
        }
        id
    }

    #[inline]
    pub(crate) fn intern(&mut self, key: &str) -> KeyId {
        self.intern_bytes(key.as_bytes())
    }

    #[inline]
    pub(crate) fn intern_with_hash(&mut self, kb: &[u8], hash: u64) -> KeyId {
        if self.hashes.len() * 4 >= self.slots.len() * 3 {
            self.grow();
        }
        let mask = self.slots.len() - 1;
        let mut idx = (hash as usize) & mask;
        loop {
            let entry = self.slots[idx];
            if entry == NONE {
                let id = self.hashes.len() as KeyId;
                self.bytes.extend_from_slice(kb);
                self.offs.push(self.bytes.len() as u32);
                self.hashes.push(hash);
                self.slots[idx] = id;
                return id;
            }
            if self.hashes[entry as usize] == hash && self.key_bytes(entry) == kb {
                return entry;
            }
            idx = (idx + 1) & mask;
        }
    }

    #[inline]
    pub(crate) fn intern_bytes(&mut self, kb: &[u8]) -> KeyId {
        let h = fx_hash_bytes(kb);
        self.intern_with_hash(kb, h)
    }

    fn grow(&mut self) {
        let new_len = self.slots.len() * 2;
        let mut slots = vec![NONE; new_len];
        let mask = new_len - 1;
        for (id, &h) in self.hashes.iter().enumerate() {
            let mut idx = (h as usize) & mask;
            while slots[idx] != NONE {
                idx = (idx + 1) & mask;
            }
            slots[idx] = id as KeyId;
        }
        self.slots = slots;
    }
}

/// Compact summary node (12 bytes).
#[derive(Clone, Copy, Debug)]
pub(crate) struct SumNode {
    pub(crate) scalars: u8,
    pub(crate) compound_order: u8,
    pub(crate) arr: NodeId,
    pub(crate) obj: ObjId,
}

impl SumNode {
    #[inline]
    const fn empty() -> Self {
        SumNode {
            scalars: 0,
            compound_order: ORD_NONE,
            arr: NONE,
            obj: NONE,
        }
    }

    #[inline]
    fn record_obj(&mut self) {
        self.compound_order = match self.compound_order {
            ORD_NONE => ORD_OBJ,
            ORD_ARR => ORD_ARR_OBJ,
            other => other,
        };
    }

    #[inline]
    fn record_arr(&mut self) {
        self.compound_order = match self.compound_order {
            ORD_NONE => ORD_ARR,
            ORD_OBJ => ORD_OBJ_ARR,
            other => other,
        };
    }

    #[inline]
    fn add_scalar(&mut self, bit: u8) {
        if bit == BIT_INT {
            if self.scalars & BIT_FLOAT == 0 {
                self.scalars |= BIT_INT;
            }
        } else if bit == BIT_FLOAT {
            self.scalars = (self.scalars & !BIT_INT) | BIT_FLOAT;
        } else {
            self.scalars |= bit;
        }
    }

    #[inline]
    fn merge_scalars(&mut self, other: u8) {
        self.scalars |= other;
        if self.scalars & BIT_FLOAT != 0 {
            self.scalars &= !BIT_INT;
        }
    }
}

/// Object summary with bitmask `required` (first 64 properties) and monotone `req_wide`
/// (`props >= 64`). Property order strictly preserves first-seen order.
pub(crate) struct SumObj {
    pub(crate) props: Vec<(KeyId, NodeId)>,
    pub(crate) req_mask: u64,
    pub(crate) req_wide: Vec<u32>,
    pub(crate) wide_index: Option<Box<FxHashMap<KeyId, u32>>>,
    pub(crate) initialized: bool,
}

impl SumObj {
    #[inline]
    fn new() -> Self {
        SumObj {
            props: Vec::new(),
            req_mask: 0,
            req_wide: Vec::new(),
            wide_index: None,
            initialized: false,
        }
    }

    #[inline]
    fn find_prop(&self, key: KeyId, hint: usize) -> Option<usize> {
        if hint < self.props.len() && self.props[hint].0 == key {
            return Some(hint);
        }
        if let Some(map) = &self.wide_index {
            return map.get(&key).map(|&i| i as usize);
        }
        self.props.iter().position(|&(k, _)| k == key)
    }

    #[inline]
    fn insert_prop(&mut self, key: KeyId, node: NodeId) -> usize {
        let idx = self.props.len();
        self.props.push((key, node));
        if self.wide_index.is_none() && self.props.len() > WIDE {
            let mut map: FxHashMap<KeyId, u32> =
                FxHashMap::with_capacity_and_hasher(self.props.len() * 2, Default::default());
            for (i, &(k, _)) in self.props.iter().enumerate() {
                map.insert(k, i as u32);
            }
            self.wide_index = Some(Box::new(map));
        } else if let Some(map) = &mut self.wide_index {
            map.insert(key, idx as u32);
        }
        idx
    }

    #[inline]
    fn has_any_required(&self) -> bool {
        self.req_mask != 0 || !self.req_wide.is_empty()
    }
}

/// Block-local in-place summary arena.
pub(crate) struct SummaryArena {
    pub(crate) keys: FlatKeys,
    pub(crate) nodes: Vec<SumNode>,
    pub(crate) objs: Vec<SumObj>,
    pub(crate) root: NodeId,
    pub(crate) non_empty_rows: usize,
    // Scratch state for required-set intersection, cursor stack, and bare-obj/arr guard
    epoch: u32,
    epoch_stamps: Vec<u32>,
    wide_hits: Vec<u32>,
    row_new_empty_obj: Vec<NodeId>,
    stack: Vec<StackKind>,
}

impl SummaryArena {
    pub(crate) fn new() -> Self {
        let mut nodes = Vec::with_capacity(64);
        nodes.push(SumNode::empty());
        SummaryArena {
            keys: FlatKeys::new(),
            nodes,
            objs: Vec::with_capacity(32),
            root: 0,
            non_empty_rows: 0,
            epoch: 0,
            epoch_stamps: Vec::new(),
            wide_hits: Vec::new(),
            row_new_empty_obj: Vec::new(),
            stack: Vec::with_capacity(16),
        }
    }

    #[inline]
    fn alloc_node(&mut self) -> NodeId {
        let id = self.nodes.len() as NodeId;
        self.nodes.push(SumNode::empty());
        id
    }

    #[inline]
    fn alloc_obj(&mut self) -> ObjId {
        let id = self.objs.len() as ObjId;
        self.objs.push(SumObj::new());
        id
    }

    #[inline]
    fn ensure_obj(&mut self, node_id: NodeId) -> (ObjId, bool) {
        let cur = self.nodes[node_id as usize].obj;
        if cur != NONE {
            return (cur, false);
        }
        let oid = self.alloc_obj();
        self.nodes[node_id as usize].obj = oid;
        self.nodes[node_id as usize].record_obj();
        (oid, true)
    }

    #[inline]
    fn ensure_arr(&mut self, node_id: NodeId) -> NodeId {
        let cur = self.nodes[node_id as usize].arr;
        if cur != NONE {
            return cur;
        }
        let child = self.alloc_node();
        self.nodes[node_id as usize].arr = child;
        self.nodes[node_id as usize].record_arr();
        child
    }

    #[inline]
    fn next_epoch(&mut self, max_wide_idx: usize) -> u32 {
        if self.epoch_stamps.len() <= max_wide_idx {
            self.epoch_stamps.resize(max_wide_idx + 1, 0);
        }
        self.epoch = self.epoch.wrapping_add(1);
        if self.epoch == 0 {
            self.epoch_stamps.fill(0);
            self.epoch = 1;
        }
        self.epoch
    }

    /// Check whether a subtree holds a node containing BOTH an object and a list
    /// (matching `RowStates::mixed` for `LONG_LIST >= 10` fallback).
    fn node_is_mixed(&self, node_id: NodeId) -> bool {
        let n = self.nodes[node_id as usize];
        if n.obj != NONE && n.arr != NONE {
            return true;
        }
        if n.obj != NONE {
            for &(_, child) in &self.objs[n.obj as usize].props {
                if self.node_is_mixed(child) {
                    return true;
                }
            }
        }
        if n.arr != NONE && self.node_is_mixed(n.arr) {
            return true;
        }
        false
    }

    /// Ingest a single JSON document string directly into `self.root` (or `wrap_child` when
    /// `wrap_root` is set). Returns `Ok(true)` for a processed non-empty row, `Ok(false)` for
    /// whitespace-only, or `Err(Unsupported)` when baseline semantics require fallback.
    pub(crate) fn add_row(
        &mut self,
        row: &str,
        ndjson: bool,
        wrap_child: Option<NodeId>,
    ) -> Result<bool, Unsupported> {
        if row.trim().is_empty() {
            return Ok(false);
        }
        let text = if ndjson {
            if row.contains('\n') {
                return Err(Unsupported);
            }
            row.trim()
        } else {
            row
        };
        let is_object = text.trim_start().starts_with('{');
        if wrap_child.is_none() && !is_object {
            return Err(Unsupported);
        }
        if !ndjson && !read_whole(text, wrap_child.is_some()) {
            return Err(Unsupported);
        }

        self.keys.reset_row_cursor();
        self.row_new_empty_obj.clear();
        let target = wrap_child.unwrap_or(self.root);
        let mut stack = std::mem::take(&mut self.stack);
        stack.clear();
        let mut sink = InPlaceSummarySink {
            arena: self,
            text,
            stack,
            root_target: target,
        };
        let res = read(text, &mut sink);
        let stack = sink.stack;
        self.stack = stack;
        res.map_err(|_| Unsupported)?;
        self.non_empty_rows += 1;
        Ok(true)
    }

    /// Prepare the single root wrapper object for `wrap_root`, returning its child `NodeId`.
    pub(crate) fn init_wrap_root(&mut self, field: &str) -> NodeId {
        let (oid, _) = self.ensure_obj(self.root);
        let kid = self.keys.intern(field);
        let child = self.alloc_node();
        let obj = &mut self.objs[oid as usize];
        let idx = obj.insert_prop(kid, child);
        debug_assert_eq!(idx, 0);
        obj.req_mask = 1;
        obj.initialized = true;
        child
    }

    /// Merge `other` in place into `self` using a one-shot `KeyId` remap table
    /// (`O(|other.keys|)` string hashing; zero string hashing during recursive node merge).
    pub(crate) fn merge_from(&mut self, other: SummaryArena) {
        if other.non_empty_rows == 0 {
            return;
        }
        if self.non_empty_rows == 0 {
            *self = other;
            return;
        }
        let mut remap: Vec<KeyId> = Vec::with_capacity(other.keys.len());
        for i in 0..other.keys.len() as KeyId {
            let kb = other.keys.key_bytes(i);
            let kh = other.keys.key_hash(i);
            remap.push(self.keys.intern_with_hash(kb, kh));
        }
        self.non_empty_rows += other.non_empty_rows;
        self.merge_node(self.root, &other, other.root, &remap);
    }

    fn merge_node(
        &mut self,
        dst_id: NodeId,
        other: &SummaryArena,
        src_id: NodeId,
        remap: &[KeyId],
    ) {
        let src = other.nodes[src_id as usize];
        self.nodes[dst_id as usize].merge_scalars(src.scalars);
        match src.compound_order {
            ORD_OBJ => {
                let (dst_oid, _) = self.ensure_obj(dst_id);
                self.merge_obj(dst_oid, other, src.obj, remap);
            }
            ORD_ARR => {
                let dst_arr = self.ensure_arr(dst_id);
                self.merge_node(dst_arr, other, src.arr, remap);
            }
            ORD_OBJ_ARR => {
                let (dst_oid, _) = self.ensure_obj(dst_id);
                self.merge_obj(dst_oid, other, src.obj, remap);
                let dst_arr = self.ensure_arr(dst_id);
                self.merge_node(dst_arr, other, src.arr, remap);
            }
            ORD_ARR_OBJ => {
                let dst_arr = self.ensure_arr(dst_id);
                self.merge_node(dst_arr, other, src.arr, remap);
                let (dst_oid, _) = self.ensure_obj(dst_id);
                self.merge_obj(dst_oid, other, src.obj, remap);
            }
            _ => {}
        }
    }

    fn merge_obj(
        &mut self,
        dst_oid: ObjId,
        other: &SummaryArena,
        src_oid: ObjId,
        remap: &[KeyId],
    ) {
        let src_obj = &other.objs[src_oid as usize];
        if !src_obj.initialized {
            return;
        }
        let was_init = self.objs[dst_oid as usize].initialized;
        if !was_init {
            // Fast path: move/copy entire object structure directly on first touch
            let n_props = src_obj.props.len();
            let mut dst_props = Vec::with_capacity(n_props);
            for &(sk, sn) in &src_obj.props {
                let dk = remap[sk as usize];
                let dn = self.alloc_node();
                self.merge_node(dn, other, sn, remap);
                dst_props.push((dk, dn));
            }
            let wide_index = if n_props > WIDE {
                let mut map: FxHashMap<KeyId, u32> =
                    FxHashMap::with_capacity_and_hasher(n_props * 2, Default::default());
                for (i, &(k, _)) in dst_props.iter().enumerate() {
                    map.insert(k, i as u32);
                }
                Some(Box::new(map))
            } else {
                None
            };
            let dst_obj = &mut self.objs[dst_oid as usize];
            dst_obj.props = dst_props;
            dst_obj.req_mask = src_obj.req_mask;
            dst_obj.req_wide = src_obj.req_wide.clone();
            dst_obj.wide_index = wide_index;
            dst_obj.initialized = true;
            return;
        }

        // General path: merge properties in first-seen order and intersect `required`.
        let track_req = self.objs[dst_oid as usize].has_any_required();
        let mut row_mask: u64 = 0;
        let has_dst_wide_req = !self.objs[dst_oid as usize].req_wide.is_empty();
        let wide_start = self.wide_hits.len();
        let mut max_wide_idx: usize = 0;

        for (src_idx, &(sk, sn)) in src_obj.props.iter().enumerate() {
            let dk = remap[sk as usize];
            let src_is_req = if src_idx < 64 {
                (src_obj.req_mask & (1u64 << src_idx)) != 0
            } else {
                !src_obj.req_wide.is_empty() && src_obj.req_wide.binary_search(&(src_idx as u32)).is_ok()
            };
            let existing = self.objs[dst_oid as usize].find_prop(dk, src_idx);
            let dn = match existing {
                Some(dst_idx) => {
                    if track_req && src_is_req {
                        if dst_idx < 64 {
                            row_mask |= 1u64 << dst_idx;
                        } else if has_dst_wide_req {
                            let wi = dst_idx - 64;
                            if wi > max_wide_idx {
                                max_wide_idx = wi;
                            }
                            self.wide_hits.push(dst_idx as u32);
                        }
                    }
                    self.objs[dst_oid as usize].props[dst_idx].1
                }
                None => {
                    let dn = self.alloc_node();
                    self.objs[dst_oid as usize].insert_prop(dk, dn);
                    dn
                }
            };
            self.merge_node(dn, other, sn, remap);
        }

        if track_req {
            if has_dst_wide_req {
                let epoch = self.next_epoch(max_wide_idx);
                for &idx in &self.wide_hits[wide_start..] {
                    self.epoch_stamps[(idx - 64) as usize] = epoch;
                }
                self.wide_hits.truncate(wide_start);
                let stamps = &self.epoch_stamps;
                self.objs[dst_oid as usize]
                    .req_wide
                    .retain(|&idx| ((idx - 64) as usize) < stamps.len() && stamps[(idx - 64) as usize] == epoch);
            }
            self.objs[dst_oid as usize].req_mask &= row_mask;
        }
    }

    /// Emit `self.root` directly into `dag` with one-shot `KeyId -> Sym` mapping,
    /// preserving exact `CE1` keyword order (`$schema` first when present, then
    /// `properties`, `required`, `type`).
    pub(crate) fn to_dag(&self, dag: &mut Dag, schema_uri: Option<&str>) -> Id {
        let mut key_to_sym: Vec<Sym> = Vec::with_capacity(self.keys.len());
        for i in 0..self.keys.len() as KeyId {
            key_to_sym.push(dag.sym(self.keys.key_str(i)));
        }
        let mut props_scratch: Vec<(Sym, Id)> = Vec::new();
        let root_id = self.node_to_dag(self.root, dag, &key_to_sym, &mut props_scratch);
        match schema_uri {
            None => root_id,
            Some(uri) => {
                let uri_id = dag.str(uri);
                let start = dag.entries.len();
                dag.entries.push((kw::SCHEMA, uri_id));
                let entries: Vec<(Sym, Id)> = dag
                    .as_object(root_id)
                    .expect("root schema must be an object")
                    .to_vec();
                for (k, v) in entries {
                    if k != kw::SCHEMA {
                        dag.entries.push((k, v));
                    }
                }
                dag.object_from(start)
            }
        }
    }

    fn node_to_dag(
        &self,
        node_id: NodeId,
        dag: &mut Dag,
        key_to_sym: &[Sym],
        props_scratch: &mut Vec<(Sym, Id)>,
    ) -> Id {
        let n = self.nodes[node_id as usize];
        let mut non_bare_0: Id = NONE;
        let mut non_bare_1: Id = NONE;
        let mut n_non_bare = 0usize;
        let mut bare_obj = false;

        let push_nb = |id: Id, nb0: &mut Id, nb1: &mut Id, cnt: &mut usize| {
            if *cnt == 0 {
                *nb0 = id;
            } else {
                *nb1 = id;
            }
            *cnt += 1;
        };

        let emit_obj = |oid: ObjId, dag: &mut Dag, props_scratch: &mut Vec<(Sym, Id)>| -> Option<Id> {
            let obj = &self.objs[oid as usize];
            if obj.props.is_empty() {
                return None;
            }
            let base = props_scratch.len();
            for &(kid, child) in &obj.props {
                let cid = self.node_to_dag(child, dag, key_to_sym, props_scratch);
                props_scratch.push((key_to_sym[kid as usize], cid));
            }
            let props_start = dag.entries.len();
            dag.entries.extend_from_slice(&props_scratch[base..]);
            props_scratch.truncate(base);
            let props_id = dag.object_from(props_start);
            let req_id = if obj.has_any_required() {
                let start = dag.items.len();
                let mut mask = obj.req_mask;
                while mask != 0 {
                    let bit = mask.trailing_zeros() as usize;
                    mask &= mask - 1;
                    let kid = obj.props[bit].0;
                    let s = dag.string(key_to_sym[kid as usize]);
                    dag.items.push(s);
                }
                for &idx in &obj.req_wide {
                    let kid = obj.props[idx as usize].0;
                    let s = dag.string(key_to_sym[kid as usize]);
                    dag.items.push(s);
                }
                dag.sort_string_items(start);
                Some(dag.array_from(start))
            } else {
                None
            };
            // Exact CE1 keyword order: properties, (required if non-empty), type.
            let obj_sym = dag.string(kw::OBJECT);
            let s = dag.entries.len();
            dag.entries.push((kw::PROPERTIES, props_id));
            if let Some(rid) = req_id {
                dag.entries.push((kw::REQUIRED, rid));
            }
            dag.entries.push((kw::TYPE, obj_sym));
            Some(dag.object_from(s))
        };

        let emit_arr = |arr_child: NodeId, dag: &mut Dag, props_scratch: &mut Vec<(Sym, Id)>| -> Id {
            let items_id = self.node_to_dag(arr_child, dag, key_to_sym, props_scratch);
            let arr_sym = dag.string(kw::ARRAY);
            let s = dag.entries.len();
            dag.entries.push((kw::TYPE, arr_sym));
            dag.entries.push((kw::ITEMS, items_id));
            dag.object_from(s)
        };

        match n.compound_order {
            ORD_OBJ => match emit_obj(n.obj, dag, props_scratch) {
                Some(id) => push_nb(id, &mut non_bare_0, &mut non_bare_1, &mut n_non_bare),
                None => bare_obj = true,
            },
            ORD_ARR => {
                let id = emit_arr(n.arr, dag, props_scratch);
                push_nb(id, &mut non_bare_0, &mut non_bare_1, &mut n_non_bare);
            }
            ORD_OBJ_ARR => {
                match emit_obj(n.obj, dag, props_scratch) {
                    Some(id) => push_nb(id, &mut non_bare_0, &mut non_bare_1, &mut n_non_bare),
                    None => bare_obj = true,
                }
                let id = emit_arr(n.arr, dag, props_scratch);
                push_nb(id, &mut non_bare_0, &mut non_bare_1, &mut n_non_bare);
            }
            ORD_ARR_OBJ => {
                let id = emit_arr(n.arr, dag, props_scratch);
                push_nb(id, &mut non_bare_0, &mut non_bare_1, &mut n_non_bare);
                match emit_obj(n.obj, dag, props_scratch) {
                    Some(id) => push_nb(id, &mut non_bare_0, &mut non_bare_1, &mut n_non_bare),
                    None => bare_obj = true,
                }
            }
            _ => {}
        }

        // Bare types in alphabetical order matching `SchemaNode::schema_order`:
        // boolean, integer, null, number, object, string.
        let mut bare: [Sym; 6] = [0; 6];
        let mut n_bare = 0usize;
        if n.scalars & BIT_BOOL != 0 {
            bare[n_bare] = kw::BOOLEAN;
            n_bare += 1;
        }
        if n.scalars & BIT_INT != 0 {
            bare[n_bare] = kw::INTEGER;
            n_bare += 1;
        }
        if n.scalars & BIT_NULL != 0 {
            bare[n_bare] = kw::NULL;
            n_bare += 1;
        }
        if n.scalars & BIT_FLOAT != 0 {
            bare[n_bare] = kw::NUMBER;
            n_bare += 1;
        }
        if bare_obj {
            bare[n_bare] = kw::OBJECT;
            n_bare += 1;
        }
        if n.scalars & BIT_STR != 0 {
            bare[n_bare] = kw::STRING;
            n_bare += 1;
        }

        let bare_id = match n_bare {
            0 => NONE,
            1 => dag.typed(bare[0]),
            _ => {
                let start = dag.items.len();
                for &sym in &bare[..n_bare] {
                    let s = dag.string(sym);
                    dag.items.push(s);
                }
                let arr = dag.array_from(start);
                let s = dag.entries.len();
                dag.entries.push((kw::TYPE, arr));
                dag.object_from(s)
            }
        };

        let total = n_non_bare + usize::from(bare_id != NONE);
        match total {
            0 => dag.object(&[]),
            1 => {
                if n_non_bare == 1 {
                    non_bare_0
                } else {
                    bare_id
                }
            }
            _ => {
                let start = dag.items.len();
                if n_non_bare >= 1 {
                    dag.items.push(non_bare_0);
                }
                if n_non_bare >= 2 {
                    dag.items.push(non_bare_1);
                }
                if bare_id != NONE {
                    dag.items.push(bare_id);
                }
                let any_of = dag.array_from(start);
                let s = dag.entries.len();
                dag.entries.push((kw::ANY_OF, any_of));
                dag.object_from(s)
            }
        }
    }
}

/// Cursor-stack frame for reading a JSON object directly into `SummaryArena`.
pub(crate) struct ObjCursor {
    node_id: NodeId,
    obj_id: ObjId,
    was_initialized: bool,
    was_new_empty_check: bool,
    track_req: bool,
    has_wide_req: bool,
    row_mask: u64,
    wide_start: usize,
    max_wide_idx: usize,
    member_pos: usize,
    key: KeyId,
}

/// Cursor-stack frame for reading a JSON list directly into `SummaryArena`.
pub(crate) struct ListCursor {
    node_id: NodeId,
    items_node: NodeId,
}

enum StackKind {
    Obj(ObjCursor),
    List(ListCursor),
}

/// Streaming `tape::Sink` that updates `SummaryArena` strictly in place along a cursor stack.
pub(crate) struct InPlaceSummarySink<'a, 't> {
    arena: &'a mut SummaryArena,
    text: &'t str,
    stack: Vec<StackKind>,
    root_target: NodeId,
}

impl<'a, 't> InPlaceSummarySink<'a, 't> {
    #[inline]
    fn current_target_node(&mut self) -> NodeId {
        match self.stack.last_mut() {
            None => self.root_target,
            Some(StackKind::List(l)) => l.items_node,
            Some(StackKind::Obj(o)) => {
                let key = o.key;
                let hint = o.member_pos;
                o.member_pos += 1;
                let obj = &mut self.arena.objs[o.obj_id as usize];
                match obj.find_prop(key, hint) {
                    Some(idx) => {
                        if o.track_req {
                            if idx < 64 {
                                o.row_mask |= 1u64 << idx;
                            } else if o.has_wide_req {
                                let wi = idx - 64;
                                if wi > o.max_wide_idx {
                                    o.max_wide_idx = wi;
                                }
                                self.arena.wide_hits.push(idx as u32);
                            }
                        }
                        obj.props[idx].1
                    }
                    None => {
                        let child = self.arena.alloc_node();
                        let obj = &mut self.arena.objs[o.obj_id as usize];
                        let idx = obj.insert_prop(key, child);
                        if !o.was_initialized {
                            if idx < 64 {
                                obj.req_mask |= 1u64 << idx;
                            } else {
                                obj.req_wide.push(idx as u32);
                            }
                        }
                        child
                    }
                }
            }
        }
    }

    #[inline]
    fn record_scalar(&mut self, bit: u8) {
        let nid = self.current_target_node();
        self.arena.nodes[nid as usize].add_scalar(bit);
    }
}

impl Sink for InPlaceSummarySink<'_, '_> {
    type Value = ();
    type List = ();
    type Object = ();

    #[inline]
    fn null(&mut self) {
        self.record_scalar(BIT_NULL);
    }

    #[inline]
    fn boolean(&mut self, _: bool) {
        self.record_scalar(BIT_BOOL);
    }

    #[inline]
    fn string(&mut self, _: u32, _: u32, _: bool) {
        self.record_scalar(BIT_STR);
    }

    #[inline]
    fn number(&mut self, start: u32, end: u32, short_integer: bool) -> Result<(), Invalid> {
        let bit = if short_integer {
            BIT_INT
        } else {
            // `INTEGER = 3`, `FLOAT = 4` in `interned.rs`
            match number_kind(&self.text[start as usize..end as usize]).map_err(|_| Invalid)? {
                3 => BIT_INT,
                _ => BIT_FLOAT,
            }
        };
        self.record_scalar(bit);
        Ok(())
    }

    #[inline]
    fn open_list(&mut self) {
        let nid = self.current_target_node();
        let items_node = self.arena.ensure_arr(nid);
        self.stack.push(StackKind::List(ListCursor {
            node_id: nid,
            items_node,
        }));
    }

    #[inline]
    fn item(&mut self, _: &mut (), _: ()) {}

    #[inline]
    fn close_list(&mut self, _: (), len: u32) -> Result<(), Invalid> {
        let Some(StackKind::List(l)) = self.stack.pop() else {
            unreachable!("balanced list frame");
        };
        if len as usize >= LONG_LIST && self.arena.node_is_mixed(l.items_node) {
            return Err(Invalid);
        }
        // Guard against the single-row bare `{}` + `[...]` ordering divergence:
        // `RowStates::schema_order` places `List` before bare `Object`, whereas
        // `active_strategies` keeps `Object` first across distinct rows.
        let n = self.arena.nodes[l.node_id as usize];
        if n.obj != NONE
            && self.arena.objs[n.obj as usize].props.is_empty()
            && self.arena.row_new_empty_obj.contains(&l.node_id)
        {
            return Err(Invalid);
        }
        Ok(())
    }

    #[inline]
    fn open_object(&mut self) {
        let nid = self.current_target_node();
        let (obj_id, newly_created) = self.arena.ensure_obj(nid);
        let obj = &self.arena.objs[obj_id as usize];
        let was_initialized = obj.initialized;
        let track_req = was_initialized && obj.has_any_required();
        let has_wide_req = was_initialized && !obj.req_wide.is_empty();
        let wide_start = self.arena.wide_hits.len();
        let was_new_empty_check = newly_created && self.arena.nodes[nid as usize].arr == NONE;
        self.stack.push(StackKind::Obj(ObjCursor {
            node_id: nid,
            obj_id,
            was_initialized,
            was_new_empty_check,
            track_req,
            has_wide_req,
            row_mask: 0,
            wide_start,
            max_wide_idx: 0,
            member_pos: 0,
            key: 0,
        }));
    }

    #[inline]
    fn key(&mut self, _: &mut (), start: u32, end: u32, escaped: bool) {
        let text = &self.text[start as usize..end as usize];
        let kid = if escaped {
            self.arena.keys.row_key(&unescape(text))
        } else {
            self.arena.keys.row_key(text)
        };
        if let Some(StackKind::Obj(o)) = self.stack.last_mut() {
            o.key = kid;
        }
    }

    #[inline]
    fn member(&mut self, _: &mut (), _: ()) {}

    #[inline]
    fn close_object(&mut self, _: (), len: u32, _: bool) {
        let Some(StackKind::Obj(o)) = self.stack.pop() else {
            unreachable!("balanced object frame");
        };
        if o.was_new_empty_check && len == 0 {
            self.arena.row_new_empty_obj.push(o.node_id);
        }
        if !o.was_initialized {
            self.arena.objs[o.obj_id as usize].initialized = true;
        } else if o.track_req {
            if o.has_wide_req {
                let epoch = self.arena.next_epoch(o.max_wide_idx);
                for &idx in &self.arena.wide_hits[o.wide_start..] {
                    self.arena.epoch_stamps[(idx - 64) as usize] = epoch;
                }
                self.arena.wide_hits.truncate(o.wide_start);
                let stamps = &self.arena.epoch_stamps;
                self.arena.objs[o.obj_id as usize]
                    .req_wide
                    .retain(|&idx| ((idx - 64) as usize) < stamps.len() && stamps[(idx - 64) as usize] == epoch);
            }
            self.arena.objs[o.obj_id as usize].req_mask &= o.row_mask;
        }
    }
}

/// Research constructor-only entry point (`L2`: block-local `SummaryArena` fold, no merge/to_dag).
#[cfg(feature = "merge-research")]
pub fn bench_ctor_in_place_summary(
    rows: &[String],
    ndjson: bool,
    wrap_root: Option<&str>,
) -> (usize, usize, usize) {
    let mut arena = SummaryArena::new();
    let wrap_child = wrap_root.map(|f| arena.init_wrap_root(f));
    for r in rows {
        let _ = arena.add_row(r, ndjson, wrap_child);
    }
    (arena.non_empty_rows, arena.nodes.len(), arena.keys.len())
}

/// Research helper: run `SummaryArena` end-to-end (blocks -> merge -> to_dag -> to_value).
#[cfg(feature = "in-place-summary")]
pub(crate) fn infer_summary_to_dag(
    json_strings: &[impl AsRef<str> + Sync],
    ndjson: bool,
    wrap_root: Option<&str>,
    schema_uri: Option<&str>,
    dag: &mut Dag,
    parallel_merge: bool,
) -> Option<(Id, usize)> {
    use rayon::prelude::*;
    if !ndjson && wrap_root.is_some_and(|f| f.contains(['{', '}'])) {
        return None;
    }
    let block_len = json_strings
        .len()
        .div_ceil(rayon::current_num_threads() * 4)
        .max(1);
    let blocks: Vec<SummaryArena> = crate::phase::rows(|| {
        json_strings
            .par_chunks(block_len)
            .map(|rows| {
                let mut arena = SummaryArena::new();
                let wrap_child = wrap_root.map(|f| arena.init_wrap_root(f));
                for r in rows {
                    arena.add_row(r.as_ref(), ndjson, wrap_child).ok()?;
                }
                Some(arena)
            })
            .collect::<Option<Vec<_>>>()
    })?;
    let merged = crate::phase::merge(|| {
        if parallel_merge && blocks.len() >= 4 {
            blocks
                .into_par_iter()
                .reduce_with(|mut a, b| {
                    a.merge_from(b);
                    a
                })
                .unwrap_or_else(SummaryArena::new)
        } else {
            let mut it = blocks.into_iter();
            let mut acc = it.next().unwrap_or_else(SummaryArena::new);
            for b in it {
                acc.merge_from(b);
            }
            acc
        }
    });
    if merged.non_empty_rows == 0 {
        return None;
    }
    let non_empty = merged.non_empty_rows;
    let id = crate::phase::write_schema(|| merged.to_dag(dag, schema_uri));
    Some((id, non_empty))
}

#[cfg(feature = "merge-research")]
impl SummaryArena {
    /// Ensure a `SumNode` is populated with a scalar bit, object, or array while merging from
    /// an external state graph (`S2` / `S3` competing arms).
    pub(crate) fn merge_scalar_bits(&mut self, nid: NodeId, bits: u8) {
        self.nodes[nid as usize].merge_scalars(bits);
    }

    pub(crate) fn ensure_obj_pub(&mut self, nid: NodeId) -> ObjId {
        self.ensure_obj(nid).0
    }

    pub(crate) fn ensure_arr_pub(&mut self, nid: NodeId) -> NodeId {
        self.ensure_arr(nid)
    }

    /// Merge an object described by an iterator of `(dst_key_id, is_required)` pairs in exact
    /// first-seen order into `dst_oid`, returning the child `NodeId` for each property.
    pub(crate) fn merge_external_obj_props(
        &mut self,
        dst_oid: ObjId,
        props: &[(KeyId, bool)],
    ) -> Vec<NodeId> {
        let was_init = self.objs[dst_oid as usize].initialized;
        let mut children = Vec::with_capacity(props.len());
        if !was_init {
            for (i, &(dk, is_req)) in props.iter().enumerate() {
                let dn = self.alloc_node();
                let obj = &mut self.objs[dst_oid as usize];
                obj.insert_prop(dk, dn);
                if is_req {
                    if i < 64 {
                        obj.req_mask |= 1u64 << i;
                    } else {
                        obj.req_wide.push(i as u32);
                    }
                }
                children.push(dn);
            }
            self.objs[dst_oid as usize].initialized = true;
            return children;
        }

        let track_req = self.objs[dst_oid as usize].has_any_required();
        let has_dst_wide_req = !self.objs[dst_oid as usize].req_wide.is_empty();
        let wide_start = self.wide_hits.len();
        let mut max_wide_idx: usize = 0;
        let mut row_mask: u64 = 0;

        for (src_idx, &(dk, src_is_req)) in props.iter().enumerate() {
            let existing = self.objs[dst_oid as usize].find_prop(dk, src_idx);
            let dn = match existing {
                Some(dst_idx) => {
                    if track_req && src_is_req {
                        if dst_idx < 64 {
                            row_mask |= 1u64 << dst_idx;
                        } else if has_dst_wide_req {
                            let wi = dst_idx - 64;
                            if wi > max_wide_idx {
                                max_wide_idx = wi;
                            }
                            self.wide_hits.push(dst_idx as u32);
                        }
                    }
                    self.objs[dst_oid as usize].props[dst_idx].1
                }
                None => {
                    let dn = self.alloc_node();
                    self.objs[dst_oid as usize].insert_prop(dk, dn);
                    dn
                }
            };
            children.push(dn);
        }

        if track_req {
            if has_dst_wide_req {
                let epoch = self.next_epoch(max_wide_idx);
                for &idx in &self.wide_hits[wide_start..] {
                    self.epoch_stamps[(idx - 64) as usize] = epoch;
                }
                self.wide_hits.truncate(wide_start);
                let stamps = &self.epoch_stamps;
                self.objs[dst_oid as usize]
                    .req_wide
                    .retain(|&idx| ((idx - 64) as usize) < stamps.len() && stamps[(idx - 64) as usize] == epoch);
            }
            self.objs[dst_oid as usize].req_mask &= row_mask;
        }
        children
    }
}

/// Negative control `S4a`: construct one `SummaryArena` per row and reduce via balanced
/// binary tree merge (empirically testing `per_row_tree_merge_more_work_than_block_fold`).
#[cfg(feature = "merge-research")]
pub(crate) fn infer_per_row_tree_to_dag(
    json_strings: &[impl AsRef<str> + Sync],
    ndjson: bool,
    wrap_root: Option<&str>,
    schema_uri: Option<&str>,
    dag: &mut Dag,
) -> Option<(Id, usize)> {
    use rayon::prelude::*;
    if !ndjson && wrap_root.is_some_and(|f| f.contains(['{', '}'])) {
        return None;
    }
    let leaves: Vec<SummaryArena> = crate::phase::rows(|| {
        json_strings
            .par_iter()
            .map(|r| {
                let mut arena = SummaryArena::new();
                let wrap_child = wrap_root.map(|f| arena.init_wrap_root(f));
                arena.add_row(r.as_ref(), ndjson, wrap_child).ok()?;
                Some(arena)
            })
            .collect::<Option<Vec<_>>>()
    })?;
    let merged = crate::phase::merge(|| {
        leaves
            .into_par_iter()
            .reduce_with(|mut a, b| {
                a.merge_from(b);
                a
            })
            .unwrap_or_else(SummaryArena::new)
    });
    if merged.non_empty_rows == 0 {
        return None;
    }
    let non_empty = merged.non_empty_rows;
    let id = crate::phase::write_schema(|| merged.to_dag(dag, schema_uri));
    Some((id, non_empty))
}
