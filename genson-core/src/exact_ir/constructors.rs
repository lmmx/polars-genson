//! Isolated constructor-first pricing ladder (`L0`, `L1`, `L2_s1`, `L4_rowstates`,
//! and candidate exact IR constructors `C1`..`C5`).
//!
//! Zero `unsafe`. Zero consumers wired here — every candidate is priced in isolation
//! on deterministic Callgrind `Ir`/`D1m`/`DLm`, allocation counts/bytes, primitive
//! operation counts, and 1T/4T wall time BEFORE any consumer is built.

use crate::exact_ir::{classify_long_number, read_whole_doc};
use crate::genson_rs::interned::RowStates;
use crate::tape::{read, unescape, Invalid, Sink};
use rayon::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet};
use serde::Serialize;
use std::hash::Hasher;
use std::hint::black_box;

pub(crate) type KeyId = u32;
pub(crate) type NodeId = u32;
pub(crate) type ObjId = u32;

pub(crate) const NONE: u32 = u32::MAX;
const WIDE: usize = 16;
const LONG_LIST: usize = 10;

pub(crate) const BIT_NULL: u8 = 1 << 0;
pub(crate) const BIT_BOOL: u8 = 1 << 1;
pub(crate) const BIT_INT: u8 = 1 << 2;
pub(crate) const BIT_FLOAT: u8 = 1 << 3;
pub(crate) const BIT_STR: u8 = 1 << 4;

pub(crate) const ORD_NONE: u8 = 0;
pub(crate) const ORD_OBJ: u8 = 1;
pub(crate) const ORD_ARR: u8 = 2;
pub(crate) const ORD_OBJ_ARR: u8 = 3;
pub(crate) const ORD_ARR_OBJ: u8 = 4;

#[inline]
pub(crate) fn fx_hash_bytes(bytes: &[u8]) -> u64 {
    let mut h = rustc_hash::FxHasher::default();
    h.write(bytes);
    h.finish()
}

#[derive(Default, Clone, Debug, Serialize)]
pub struct CtorPrimitives {
    pub rows_processed: u64,
    pub total_keys: u64,
    pub key_hashes: u64,
    pub flat_key_probes: u64,
    pub wide_table_probes: u64,
    pub local_slot_hits: u64,
    pub template_obj_hits: u64,
    pub template_bailouts: u64,
    pub proto_share_hits: u64,
    pub cow_clones: u64,
    pub skel_dedup_skips: u64,
    pub nodes_allocated: u64,
    pub objs_allocated: u64,
    pub distinct_keys: u64,
    pub checksum: u64,
}

impl CtorPrimitives {
    fn add_assign(&mut self, o: &Self) {
        self.rows_processed += o.rows_processed;
        self.total_keys += o.total_keys;
        self.key_hashes += o.key_hashes;
        self.flat_key_probes += o.flat_key_probes;
        self.wide_table_probes += o.wide_table_probes;
        self.local_slot_hits += o.local_slot_hits;
        self.template_obj_hits += o.template_obj_hits;
        self.template_bailouts += o.template_bailouts;
        self.proto_share_hits += o.proto_share_hits;
        self.cow_clones += o.cow_clones;
        self.skel_dedup_skips += o.skel_dedup_skips;
        self.nodes_allocated += o.nodes_allocated;
        self.objs_allocated += o.objs_allocated;
        self.distinct_keys += o.distinct_keys;
        self.checksum = self.checksum.wrapping_add(o.checksum);
    }
}

/// Shared contiguous UTF-8 key table (identical to `9feb4328`'s `FlatKeys` for exact L1/L2 parity).
pub(crate) struct FlatKeys {
    pub(crate) bytes: Vec<u8>,
    pub(crate) offs: Vec<u32>,
    pub(crate) hashes: Vec<u64>,
    slots: Vec<u32>,
    last_keys: Vec<KeyId>,
    key_at: usize,
}

impl FlatKeys {
    pub(crate) fn new() -> Self {
        let mut offs = Vec::with_capacity(64);
        offs.push(0);
        Self {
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
    pub(crate) fn key_span(&self, id: KeyId) -> (u32, u32) {
        let i = id as usize;
        let s = self.offs[i];
        let e = self.offs[i + 1];
        (s, e - s)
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
    pub(crate) fn row_key<const COUNT: bool>(&mut self, key: &str, p: &mut CtorPrimitives) -> KeyId {
        let at = self.key_at;
        self.key_at += 1;
        let kb = key.as_bytes();
        if let Some(&last) = self.last_keys.get(at) {
            if self.key_bytes(last) == kb {
                if COUNT {
                    p.local_slot_hits += 1;
                }
                return last;
            }
        }
        let id = self.intern_bytes::<COUNT>(kb, p);
        match self.last_keys.get_mut(at) {
            Some(slot) => *slot = id,
            None => self.last_keys.push(id),
        }
        id
    }

    #[inline]
    pub(crate) fn intern_bytes<const COUNT: bool>(&mut self, kb: &[u8], p: &mut CtorPrimitives) -> KeyId {
        if COUNT {
            p.key_hashes += 1;
        }
        let h = fx_hash_bytes(kb);
        self.intern_with_hash::<COUNT>(kb, h, p)
    }

    #[inline]
    pub(crate) fn intern_with_hash<const COUNT: bool>(
        &mut self,
        kb: &[u8],
        hash: u64,
        p: &mut CtorPrimitives,
    ) -> KeyId {
        if self.hashes.len() * 4 >= self.slots.len() * 3 {
            self.grow();
        }
        let mask = self.slots.len() - 1;
        let mut idx = (hash as usize) & mask;
        loop {
            if COUNT {
                p.flat_key_probes += 1;
            }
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

#[derive(Clone, Copy, Debug)]
pub(crate) struct SumNode {
    pub(crate) scalars: u8,
    pub(crate) compound_order: u8,
    pub(crate) arr: NodeId,
    pub(crate) obj: ObjId,
}

impl SumNode {
    #[inline]
    pub(crate) const fn empty() -> Self {
        Self {
            scalars: 0,
            compound_order: ORD_NONE,
            arr: NONE,
            obj: NONE,
        }
    }

    #[inline]
    pub(crate) fn record_obj(&mut self) {
        self.compound_order = match self.compound_order & 0x7F {
            ORD_NONE => (self.compound_order & 0x80) | ORD_OBJ,
            ORD_ARR => (self.compound_order & 0x80) | ORD_ARR_OBJ,
            _ => self.compound_order,
        };
    }

    #[inline]
    pub(crate) fn record_arr(&mut self) {
        self.compound_order = match self.compound_order & 0x7F {
            ORD_NONE => (self.compound_order & 0x80) | ORD_ARR,
            ORD_OBJ => (self.compound_order & 0x80) | ORD_OBJ_ARR,
            _ => self.compound_order,
        };
    }

    #[inline]
    pub(crate) fn add_scalar(&mut self, bit: u8) {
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
    pub(crate) fn absorbs_scalar(&self, bit: u8) -> bool {
        if bit == BIT_INT {
            (self.scalars & (BIT_INT | BIT_FLOAT)) != 0
        } else {
            (self.scalars & bit) != 0
        }
    }
}

#[inline]
pub(crate) fn prep_row_pub<'a>(
    row: &'a str,
    ndjson: bool,
    wrap_root: Option<&str>,
) -> Option<Option<&'a str>> {
    prep_row(row, ndjson, wrap_root)
}

fn prep_row<'a>(row: &'a str, ndjson: bool, wrap_root: Option<&str>) -> Option<Option<&'a str>> {
    if row.trim().is_empty() {
        return Some(None);
    }
    let text = if ndjson {
        if row.contains('\n') {
            return None;
        }
        row.trim()
    } else {
        row
    };
    let is_object = text.trim_start().starts_with('{');
    if wrap_root.is_none() && !is_object {
        return None;
    }
    if !ndjson && !read_whole_doc(text, wrap_root.is_some()) {
        return None;
    }
    Some(Some(text))
}

// ============================================================================
// BASELINE L0: `tape::read` -> `NoopSink`
// ============================================================================

struct NoopSink {
    tokens: u64,
    checksum: u64,
}

impl Sink for NoopSink {
    type Value = ();
    type List = ();
    type Object = ();
    #[inline]
    fn null(&mut self) {
        self.tokens += 1;
        self.checksum = self.checksum.wrapping_add(1);
    }
    #[inline]
    fn boolean(&mut self, v: bool) {
        self.tokens += 1;
        self.checksum = self.checksum.wrapping_add(2 + u64::from(v));
    }
    #[inline]
    fn string(&mut self, s: u32, e: u32, _: bool) {
        self.tokens += 1;
        self.checksum = self.checksum.wrapping_add(u64::from(e - s));
    }
    #[inline]
    fn number(&mut self, s: u32, e: u32, short: bool) -> Result<(), Invalid> {
        self.tokens += 1;
        self.checksum = self.checksum.wrapping_add(u64::from(e - s) + u64::from(short));
        Ok(())
    }
    #[inline]
    fn open_list(&mut self) {
        self.tokens += 1;
    }
    #[inline]
    fn item(&mut self, _: &mut (), _: ()) {}
    #[inline]
    fn close_list(&mut self, _: (), len: u32) -> Result<(), Invalid> {
        self.checksum = self.checksum.wrapping_add(u64::from(len));
        Ok(())
    }
    #[inline]
    fn open_object(&mut self) {
        self.tokens += 1;
    }
    #[inline]
    fn key(&mut self, _: &mut (), s: u32, e: u32, _: bool) {
        self.tokens += 1;
        self.checksum = self.checksum.wrapping_add(u64::from(e - s));
    }
    #[inline]
    fn member(&mut self, _: &mut (), _: ()) {}
    #[inline]
    fn close_object(&mut self, _: (), len: u32, _: bool) {
        self.checksum = self.checksum.wrapping_add(u64::from(len));
    }
}

fn run_l0_block<const COUNT: bool>(rows: &[String], ndjson: bool, wrap: Option<&str>) -> CtorPrimitives {
    let mut p = CtorPrimitives::default();
    let mut sink = NoopSink { tokens: 0, checksum: 0 };
    for r in rows {
        if let Some(Some(text)) = prep_row(r, ndjson, wrap) {
            if read(text, &mut sink).is_ok() {
                p.rows_processed += 1;
            }
        }
    }
    p.checksum = sink.tokens.wrapping_add(sink.checksum);
    p
}

// ============================================================================
// BASELINE L1: `tape::read` -> `FlatKeyInternSink`
// ============================================================================

struct L1Sink<'a, 't, const COUNT: bool> {
    keys: &'a mut FlatKeys,
    p: &'a mut CtorPrimitives,
    text: &'t str,
    acc: u64,
}

impl<const COUNT: bool> Sink for L1Sink<'_, '_, COUNT> {
    type Value = ();
    type List = ();
    type Object = ();
    #[inline]
    fn null(&mut self) {}
    #[inline]
    fn boolean(&mut self, _: bool) {}
    #[inline]
    fn string(&mut self, _: u32, _: u32, _: bool) {}
    #[inline]
    fn number(&mut self, _: u32, _: u32, _: bool) -> Result<(), Invalid> {
        Ok(())
    }
    #[inline]
    fn open_list(&mut self) {}
    #[inline]
    fn item(&mut self, _: &mut (), _: ()) {}
    #[inline]
    fn close_list(&mut self, _: (), _: u32) -> Result<(), Invalid> {
        Ok(())
    }
    #[inline]
    fn open_object(&mut self) {}
    #[inline]
    fn key(&mut self, _: &mut (), s: u32, e: u32, escaped: bool) {
        if COUNT {
            self.p.total_keys += 1;
        }
        let raw = &self.text[s as usize..e as usize];
        let kid = if escaped {
            self.keys.row_key::<COUNT>(&unescape(raw), self.p)
        } else {
            self.keys.row_key::<COUNT>(raw, self.p)
        };
        self.acc = self.acc.wrapping_add(u64::from(kid));
    }
    #[inline]
    fn member(&mut self, _: &mut (), _: ()) {}
    #[inline]
    fn close_object(&mut self, _: (), _: u32, _: bool) {}
}

fn run_l1_block<const COUNT: bool>(rows: &[String], ndjson: bool, wrap: Option<&str>) -> CtorPrimitives {
    let mut p = CtorPrimitives::default();
    let mut keys = FlatKeys::new();
    let mut acc = 0u64;
    for r in rows {
        if let Some(Some(text)) = prep_row(r, ndjson, wrap) {
            keys.reset_row_cursor();
            let mut sink = L1Sink::<COUNT> { keys: &mut keys, p: &mut p, text, acc };
            let ok = read(text, &mut sink).is_ok();
            acc = sink.acc;
            if ok {
                p.rows_processed += 1;
            }
        }
    }
    p.distinct_keys = keys.len() as u64;
    p.checksum = acc.wrapping_add(p.distinct_keys);
    p
}

// ============================================================================
// BASELINE L2 (`S1` in-place `SummaryArena` ctor reproduced from `9feb4328`)
// ============================================================================

pub(crate) struct S1Obj {
    pub(crate) props: Vec<(KeyId, NodeId)>,
    pub(crate) req_mask: u64,
    pub(crate) req_wide: Vec<u32>,
    pub(crate) wide_index: Option<Box<FxHashMap<KeyId, u32>>>,
    pub(crate) initialized: bool,
    pub(crate) first_row: u32,
}

impl S1Obj {
    pub(crate) fn new() -> Self {
        Self {
            props: Vec::new(),
            req_mask: 0,
            req_wide: Vec::new(),
            wide_index: None,
            initialized: false,
            first_row: u32::MAX,
        }
    }

    #[inline]
    pub(crate) fn find_prop<const COUNT: bool>(
        &self,
        key: KeyId,
        hint: usize,
        p: &mut CtorPrimitives,
    ) -> Option<usize> {
        if hint < self.props.len() && self.props[hint].0 == key {
            return Some(hint);
        }
        if let Some(map) = &self.wide_index {
            if COUNT {
                p.wide_table_probes += 1;
            }
            return map.get(&key).map(|&i| i as usize);
        }
        self.props.iter().position(|&(k, _)| k == key)
    }

    #[inline]
    pub(crate) fn insert_prop(&mut self, key: KeyId, node: NodeId) -> usize {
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
    pub(crate) fn has_any_required(&self) -> bool {
        self.req_mask != 0 || !self.req_wide.is_empty()
    }
}

struct S1ObjFrame {
    node_id: NodeId,
    obj_id: ObjId,
    was_initialized: bool,
    track_req: bool,
    has_wide_req: bool,
    row_mask: u64,
    wide_start: usize,
    max_wide_idx: usize,
    member_pos: usize,
    key: KeyId,
}

enum S1Frame {
    Obj(S1ObjFrame),
    List(NodeId),
}

pub(crate) struct S1Arena {
    pub(crate) keys: FlatKeys,
    pub(crate) nodes: Vec<SumNode>,
    pub(crate) objs: Vec<S1Obj>,
    pub(crate) root: NodeId,
    cur_row_id: u32,
    epoch: u32,
    epoch_stamps: Vec<u32>,
    wide_hits: Vec<u32>,
    stack: Vec<S1Frame>,
}

impl S1Arena {
    pub(crate) fn new() -> Self {
        let mut nodes = Vec::with_capacity(64);
        nodes.push(SumNode::empty());
        Self {
            keys: FlatKeys::new(),
            nodes,
            objs: Vec::with_capacity(32),
            root: 0,
            cur_row_id: 0,
            epoch: 0,
            epoch_stamps: Vec::new(),
            wide_hits: Vec::new(),
            stack: Vec::with_capacity(16),
        }
    }

    #[inline]
    pub(crate) fn alloc_node(&mut self) -> NodeId {
        let id = self.nodes.len() as NodeId;
        self.nodes.push(SumNode::empty());
        id
    }

    #[inline]
    pub(crate) fn ensure_obj(&mut self, nid: NodeId) -> ObjId {
        let cur = self.nodes[nid as usize].obj;
        if cur != NONE {
            return cur;
        }
        let oid = self.objs.len() as ObjId;
        let mut obj = S1Obj::new();
        obj.first_row = self.cur_row_id;
        self.objs.push(obj);
        self.nodes[nid as usize].obj = oid;
        self.nodes[nid as usize].record_obj();
        oid
    }

    #[inline]
    pub(crate) fn ensure_arr(&mut self, nid: NodeId) -> NodeId {
        let cur = self.nodes[nid as usize].arr;
        if cur != NONE {
            return cur;
        }
        let child = self.alloc_node();
        self.nodes[nid as usize].arr = child;
        let obj_id = self.nodes[nid as usize].obj;
        if self.cur_row_id != 0
            && obj_id != NONE
            && (self.nodes[nid as usize].compound_order & 0x7F) == ORD_OBJ
            && self.objs[obj_id as usize].props.is_empty()
            && self.objs[obj_id as usize].first_row == self.cur_row_id
        {
            self.nodes[nid as usize].compound_order =
                crate::exact_ir::c6_ctor::ORD_ARR_OBJ_BARE_SAME_ROW;
        } else {
            self.nodes[nid as usize].record_arr();
        }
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

    fn node_is_mixed(&self, nid: NodeId) -> bool {
        let n = self.nodes[nid as usize];
        if n.obj != NONE && n.arr != NONE {
            return true;
        }
        if n.obj != NONE {
            for &(_, c) in &self.objs[n.obj as usize].props {
                if self.node_is_mixed(c) {
                    return true;
                }
            }
        }
        if n.arr != NONE && self.node_is_mixed(n.arr) {
            return true;
        }
        false
    }

    #[inline]
    pub(crate) fn enter_merge_mode(&mut self) {
        self.cur_row_id = 0;
    }

    pub(crate) fn ingest_block<S: AsRef<str>>(
        rows: &[S],
        ndjson: bool,
        wrap: Option<&str>,
        track_same_row_bare: bool,
    ) -> Option<(Self, usize)> {
        let mut p = CtorPrimitives::default();
        let mut arena = S1Arena::new();
        let wrap_child = wrap.map(|field| {
            let oid = arena.ensure_obj(arena.root);
            let kid = arena.keys.intern_bytes::<false>(field.as_bytes(), &mut p);
            let c = arena.alloc_node();
            arena.objs[oid as usize].insert_prop(kid, c);
            arena.objs[oid as usize].req_mask = 1;
            arena.objs[oid as usize].initialized = true;
            c
        });
        let target = wrap_child.unwrap_or(arena.root);
        let mut seen = 0usize;
        for r in rows {
            let text = match prep_row(r.as_ref(), ndjson, wrap)? {
                Some(t) => t,
                None => continue,
            };
            if track_same_row_bare {
                arena.cur_row_id = arena.cur_row_id.wrapping_add(1);
                if arena.cur_row_id == 0 {
                    arena.cur_row_id = 1;
                }
            } else {
                arena.cur_row_id = 0;
            }
            arena.keys.reset_row_cursor();
            let mut stack = std::mem::take(&mut arena.stack);
            stack.clear();
            arena.wide_hits.clear();
            let mut sink = S1Sink::<false> {
                arena: &mut arena,
                p: &mut p,
                text,
                stack,
                root_target: target,
            };
            read(text, &mut sink).ok()?;
            arena.stack = sink.stack;
            seen += 1;
        }
        Some((arena, seen))
    }
}

struct S1Sink<'a, 't, const COUNT: bool> {
    arena: &'a mut S1Arena,
    p: &'a mut CtorPrimitives,
    text: &'t str,
    stack: Vec<S1Frame>,
    root_target: NodeId,
}

impl<const COUNT: bool> S1Sink<'_, '_, COUNT> {
    #[inline]
    fn target_node(&mut self) -> NodeId {
        match self.stack.last_mut() {
            None => self.root_target,
            Some(S1Frame::List(items)) => *items,
            Some(S1Frame::Obj(o)) => {
                let key = o.key;
                let hint = o.member_pos;
                o.member_pos += 1;
                let obj = &mut self.arena.objs[o.obj_id as usize];
                match obj.find_prop::<COUNT>(key, hint, self.p) {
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
                        if idx == 0
                            && self.arena.cur_row_id != 0
                            && obj.first_row == self.arena.cur_row_id
                            && (self.arena.nodes[o.node_id as usize].compound_order & 0x7F)
                                == crate::exact_ir::c6_ctor::ORD_ARR_OBJ_BARE_SAME_ROW
                        {
                            self.arena.nodes[o.node_id as usize].compound_order = ORD_OBJ_ARR;
                        }
                        if !o.was_initialized {
                            let obj = &mut self.arena.objs[o.obj_id as usize];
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
        let nid = self.target_node();
        self.arena.nodes[nid as usize].add_scalar(bit);
    }
}

impl<const COUNT: bool> Sink for S1Sink<'_, '_, COUNT> {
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
    fn number(&mut self, s: u32, e: u32, short: bool) -> Result<(), Invalid> {
        let bit = if short {
            BIT_INT
        } else {
            match classify_long_number(&self.text[s as usize..e as usize]) {
                Ok(false) => BIT_INT,
                Ok(true) => BIT_FLOAT,
                Err(()) => return Err(Invalid),
            }
        };
        self.record_scalar(bit);
        Ok(())
    }
    #[inline]
    fn open_list(&mut self) {
        let nid = self.target_node();
        let items = self.arena.ensure_arr(nid);
        self.stack.push(S1Frame::List(items));
    }
    #[inline]
    fn item(&mut self, _: &mut (), _: ()) {}
    #[inline]
    fn close_list(&mut self, _: (), len: u32) -> Result<(), Invalid> {
        let Some(S1Frame::List(items)) = self.stack.pop() else { unreachable!() };
        if len as usize >= LONG_LIST && self.arena.node_is_mixed(items) {
            return Err(Invalid);
        }
        Ok(())
    }
    #[inline]
    fn open_object(&mut self) {
        let nid = self.target_node();
        let oid = self.arena.ensure_obj(nid);
        let obj = &self.arena.objs[oid as usize];
        let was_initialized = obj.initialized;
        let track_req = was_initialized && obj.has_any_required();
        let has_wide_req = track_req && !obj.req_wide.is_empty();
        self.stack.push(S1Frame::Obj(S1ObjFrame {
            node_id: nid,
            obj_id: oid,
            was_initialized,
            track_req,
            has_wide_req,
            row_mask: 0,
            wide_start: self.arena.wide_hits.len(),
            max_wide_idx: 0,
            member_pos: 0,
            key: 0,
        }));
    }
    #[inline]
    fn key(&mut self, _: &mut (), s: u32, e: u32, escaped: bool) {
        if COUNT {
            self.p.total_keys += 1;
        }
        let raw = &self.text[s as usize..e as usize];
        let kid = if escaped {
            self.arena.keys.row_key::<COUNT>(&unescape(raw), self.p)
        } else {
            self.arena.keys.row_key::<COUNT>(raw, self.p)
        };
        if let Some(S1Frame::Obj(o)) = self.stack.last_mut() {
            o.key = kid;
        }
    }
    #[inline]
    fn member(&mut self, _: &mut (), _: ()) {}
    #[inline]
    fn close_object(&mut self, _: (), _: u32, _: bool) {
        let Some(S1Frame::Obj(o)) = self.stack.pop() else { unreachable!() };
        if !o.was_initialized {
            self.arena.objs[o.obj_id as usize].initialized = true;
            return;
        }
        if !o.track_req {
            return;
        }
        self.arena.objs[o.obj_id as usize].req_mask &= o.row_mask;
        if o.has_wide_req {
            let hit_count = self.arena.wide_hits.len() - o.wide_start;
            if hit_count == 0 {
                self.arena.objs[o.obj_id as usize].req_wide.clear();
            } else {
                let epoch = self.arena.next_epoch(o.max_wide_idx);
                for &idx in &self.arena.wide_hits[o.wide_start..] {
                    self.arena.epoch_stamps[(idx - 64) as usize] = epoch;
                }
                let stamps = &self.arena.epoch_stamps;
                self.arena.objs[o.obj_id as usize]
                    .req_wide
                    .retain(|&idx| stamps.get((idx - 64) as usize) == Some(&epoch));
            }
            self.arena.wide_hits.truncate(o.wide_start);
        }
    }
}

fn run_l2_s1_block<const COUNT: bool>(rows: &[String], ndjson: bool, wrap: Option<&str>) -> CtorPrimitives {
    let mut p = CtorPrimitives::default();
    let mut arena = S1Arena::new();
    let wrap_child = wrap.map(|field| {
        let oid = arena.ensure_obj(arena.root);
        let kid = arena.keys.intern_bytes::<COUNT>(field.as_bytes(), &mut p);
        let c = arena.alloc_node();
        arena.objs[oid as usize].insert_prop(kid, c);
        arena.objs[oid as usize].req_mask = 1;
        arena.objs[oid as usize].initialized = true;
        c
    });
    for r in rows {
        if let Some(Some(text)) = prep_row(r, ndjson, wrap) {
            arena.keys.reset_row_cursor();
            let mut stack = std::mem::take(&mut arena.stack);
            stack.clear();
            let mut sink = S1Sink::<COUNT> {
                arena: &mut arena,
                p: &mut p,
                text,
                stack,
                root_target: wrap_child.unwrap_or(0),
            };
            let ok = read(text, &mut sink).is_ok();
            arena.stack = sink.stack;
            if ok {
                p.rows_processed += 1;
            }
        }
    }
    p.nodes_allocated = arena.nodes.len() as u64;
    p.objs_allocated = arena.objs.len() as u64;
    p.distinct_keys = arena.keys.len() as u64;
    p.checksum = p.nodes_allocated ^ (p.objs_allocated << 16) ^ (p.distinct_keys << 32);
    p
}

// ============================================================================
// BASELINE L4: Shipped `RowStates::row`
// ============================================================================

fn run_l4_rowstates_block(rows: &[String], ndjson: bool, wrap: Option<&str>) -> CtorPrimitives {
    let mut p = CtorPrimitives::default();
    let mut rs = RowStates::new();
    let mut acc = 0u64;
    for r in rows {
        if let Ok(Some((sid, h))) = rs.row(r, ndjson, wrap) {
            p.rows_processed += 1;
            acc = acc.wrapping_add(u64::from(sid) ^ h);
        }
    }
    p.checksum = acc;
    p
}

// ============================================================================
// CANDIDATE C1 (`SlotGuardIR`): Context-Sensitive Local-Slot Direct-Byte Key
// Verification + Absorbed-Template Short-Circuit (`row_mask = (1<<j)-1` bailout)
// ============================================================================

#[derive(Clone, Copy)]
struct SlotProp {
    key_off: u32,
    key_len: u32,
    key_id: KeyId,
    child: NodeId,
}

struct C1Obj {
    props: Vec<SlotProp>,
    req_mask: u64,
    req_wide: Vec<u32>,
    wide_index: Option<Box<FxHashMap<KeyId, u32>>>,
    initialized: bool,
    /// Hysteresis counter: disables local-slot direct compare on shuffled/wide maps
    /// where consecutive misses exceed threshold (re-zeroed on hit).
    miss_streak: u8,
}

impl C1Obj {
    fn new() -> Self {
        Self {
            props: Vec::new(),
            req_mask: 0,
            req_wide: Vec::new(),
            wide_index: None,
            initialized: false,
            miss_streak: 0,
        }
    }

    #[inline]
    fn find_prop<const COUNT: bool>(&self, key: KeyId, p: &mut CtorPrimitives) -> Option<usize> {
        if let Some(map) = &self.wide_index {
            if COUNT {
                p.wide_table_probes += 1;
            }
            return map.get(&key).map(|&i| i as usize);
        }
        self.props.iter().position(|s| s.key_id == key)
    }

    #[inline]
    fn insert_prop(&mut self, key_off: u32, key_len: u32, key_id: KeyId, child: NodeId) -> usize {
        let idx = self.props.len();
        self.props.push(SlotProp { key_off, key_len, key_id, child });
        if self.wide_index.is_none() && self.props.len() > WIDE {
            let mut map: FxHashMap<KeyId, u32> =
                FxHashMap::with_capacity_and_hasher(self.props.len() * 2, Default::default());
            for (i, s) in self.props.iter().enumerate() {
                map.insert(s.key_id, i as u32);
            }
            self.wide_index = Some(Box::new(map));
        } else if let Some(map) = &mut self.wide_index {
            map.insert(key_id, idx as u32);
        }
        idx
    }

    #[inline]
    fn has_any_required(&self) -> bool {
        self.req_mask != 0 || !self.req_wide.is_empty()
    }
}

struct C1ObjFrame {
    obj_id: ObjId,
    was_initialized: bool,
    track_req: bool,
    has_wide_req: bool,
    /// True while every key `0..member_pos` matched `props[0..member_pos]` directly by bytes!
    /// On close, `row_mask` is `(1<<member_pos)-1` in 1 instruction (zero per-key bit ops!).
    in_slot_lockstep: bool,
    slot_check_enabled: bool,
    row_mask: u64,
    wide_start: usize,
    max_wide_idx: usize,
    member_pos: usize,
    /// Directly resolved child NodeId on local-slot hit (`NONE` on miss -> resolved via `miss_key`)
    resolved_child: NodeId,
    miss_key: KeyId,
}

enum C1Frame {
    Obj(C1ObjFrame),
    List(NodeId),
}

struct C1Arena {
    keys: FlatKeys,
    nodes: Vec<SumNode>,
    objs: Vec<C1Obj>,
    root: NodeId,
    epoch: u32,
    epoch_stamps: Vec<u32>,
    wide_hits: Vec<u32>,
    stack: Vec<C1Frame>,
}

impl C1Arena {
    fn new() -> Self {
        let mut nodes = Vec::with_capacity(64);
        nodes.push(SumNode::empty());
        Self {
            keys: FlatKeys::new(),
            nodes,
            objs: Vec::with_capacity(32),
            root: 0,
            epoch: 0,
            epoch_stamps: Vec::new(),
            wide_hits: Vec::new(),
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
    fn ensure_obj(&mut self, nid: NodeId) -> ObjId {
        let cur = self.nodes[nid as usize].obj;
        if cur != NONE {
            return cur;
        }
        let oid = self.objs.len() as ObjId;
        self.objs.push(C1Obj::new());
        self.nodes[nid as usize].obj = oid;
        self.nodes[nid as usize].record_obj();
        oid
    }

    #[inline]
    fn ensure_arr(&mut self, nid: NodeId) -> NodeId {
        let cur = self.nodes[nid as usize].arr;
        if cur != NONE {
            return cur;
        }
        let child = self.alloc_node();
        self.nodes[nid as usize].arr = child;
        self.nodes[nid as usize].record_arr();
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

    fn node_is_mixed(&self, nid: NodeId) -> bool {
        let n = self.nodes[nid as usize];
        if n.obj != NONE && n.arr != NONE {
            return true;
        }
        if n.obj != NONE {
            for s in &self.objs[n.obj as usize].props {
                if self.node_is_mixed(s.child) {
                    return true;
                }
            }
        }
        if n.arr != NONE && self.node_is_mixed(n.arr) {
            return true;
        }
        false
    }
}

struct C1Sink<'a, 't, const COUNT: bool> {
    arena: &'a mut C1Arena,
    p: &'a mut CtorPrimitives,
    text: &'t str,
    stack: Vec<C1Frame>,
    root_target: NodeId,
}

impl<const COUNT: bool> C1Sink<'_, '_, COUNT> {
    #[inline]
    fn target_node(&mut self) -> NodeId {
        match self.stack.last_mut() {
            None => self.root_target,
            Some(C1Frame::List(items)) => *items,
            Some(C1Frame::Obj(o)) => {
                if o.resolved_child != NONE {
                    return o.resolved_child;
                }
                let key = o.miss_key;
                let obj = &mut self.arena.objs[o.obj_id as usize];
                match obj.find_prop::<COUNT>(key, self.p) {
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
                        obj.props[idx].child
                    }
                    None => {
                        let (off, len) = self.arena.keys.key_span(key);
                        let child = self.arena.alloc_node();
                        let obj = &mut self.arena.objs[o.obj_id as usize];
                        let idx = obj.insert_prop(off, len, key, child);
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
        let nid = self.target_node();
        let node = &mut self.arena.nodes[nid as usize];
        if !node.absorbs_scalar(bit) {
            node.add_scalar(bit);
        }
    }
}

impl<const COUNT: bool> Sink for C1Sink<'_, '_, COUNT> {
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
    fn number(&mut self, s: u32, e: u32, short: bool) -> Result<(), Invalid> {
        let bit = if short {
            BIT_INT
        } else {
            match classify_long_number(&self.text[s as usize..e as usize]) {
                Ok(false) => BIT_INT,
                Ok(true) => BIT_FLOAT,
                Err(()) => return Err(Invalid),
            }
        };
        self.record_scalar(bit);
        Ok(())
    }
    #[inline]
    fn open_list(&mut self) {
        let nid = self.target_node();
        let items = self.arena.ensure_arr(nid);
        self.stack.push(C1Frame::List(items));
    }
    #[inline]
    fn item(&mut self, _: &mut (), _: ()) {}
    #[inline]
    fn close_list(&mut self, _: (), len: u32) -> Result<(), Invalid> {
        let Some(C1Frame::List(items)) = self.stack.pop() else { unreachable!() };
        if len as usize >= LONG_LIST && self.arena.node_is_mixed(items) {
            return Err(Invalid);
        }
        Ok(())
    }
    #[inline]
    fn open_object(&mut self) {
        let nid = self.target_node();
        let oid = self.arena.ensure_obj(nid);
        let obj = &self.arena.objs[oid as usize];
        let was_initialized = obj.initialized;
        let track_req = was_initialized && obj.has_any_required();
        let has_wide_req = track_req && !obj.req_wide.is_empty();
        let slot_check_enabled = was_initialized && obj.miss_streak < 8 && obj.props.len() <= 64;
        self.stack.push(C1Frame::Obj(C1ObjFrame {
            obj_id: oid,
            was_initialized,
            track_req,
            has_wide_req,
            in_slot_lockstep: slot_check_enabled,
            slot_check_enabled,
            row_mask: 0,
            wide_start: self.arena.wide_hits.len(),
            max_wide_idx: 0,
            member_pos: 0,
            resolved_child: NONE,
            miss_key: 0,
        }));
    }
    #[inline]
    fn key(&mut self, _: &mut (), s: u32, e: u32, escaped: bool) {
        if COUNT {
            self.p.total_keys += 1;
        }
        let Some(C1Frame::Obj(o)) = self.stack.last_mut() else { unreachable!() };
        let pos = o.member_pos;
        o.member_pos = pos + 1;
        let raw_bytes = &self.text.as_bytes()[s as usize..e as usize];

        // Context-sensitive local-slot direct-byte check (ZERO hashing, ZERO FlatKeys probe!)
        if !escaped && o.slot_check_enabled {
            let obj = &self.arena.objs[o.obj_id as usize];
            if pos < obj.props.len() {
                let slot = obj.props[pos];
                let expected = &self.arena.keys.bytes
                    [slot.key_off as usize..(slot.key_off + slot.key_len) as usize];
                if expected == raw_bytes {
                    if COUNT {
                        self.p.local_slot_hits += 1;
                    }
                    o.resolved_child = slot.child;
                    if !o.in_slot_lockstep && o.track_req && pos < 64 {
                        o.row_mask |= 1u64 << pos;
                    }
                    return;
                }
            }
            // Exact 1-instruction bailout from lockstep template mode
            if o.in_slot_lockstep {
                o.in_slot_lockstep = false;
                if COUNT {
                    self.p.template_bailouts += 1;
                }
                if o.track_req {
                    o.row_mask = if pos >= 64 { u64::MAX } else { (1u64 << pos) - 1 };
                }
            }
        }

        // Fallback: exact hash-intern into FlatKeys
        o.resolved_child = NONE;
        let kid = if escaped {
            let dec = unescape(&self.text[s as usize..e as usize]);
            self.arena.keys.intern_bytes::<COUNT>(dec.as_bytes(), self.p)
        } else {
            self.arena.keys.intern_bytes::<COUNT>(raw_bytes, self.p)
        };
        o.miss_key = kid;
    }
    #[inline]
    fn member(&mut self, _: &mut (), _: ()) {}
    #[inline]
    fn close_object(&mut self, _: (), _: u32, _: bool) {
        let Some(C1Frame::Obj(o)) = self.stack.pop() else { unreachable!() };
        let obj = &mut self.arena.objs[o.obj_id as usize];
        if !o.was_initialized {
            obj.initialized = true;
            return;
        }
        if o.in_slot_lockstep {
            if COUNT {
                self.p.template_obj_hits += 1;
            }
            obj.miss_streak = 0;
            if o.track_req {
                let mask = if o.member_pos >= 64 {
                    u64::MAX
                } else {
                    (1u64 << o.member_pos) - 1
                };
                if obj.req_mask & !mask != 0 {
                    obj.req_mask &= mask;
                }
            }
            return;
        }
        if o.slot_check_enabled {
            obj.miss_streak = obj.miss_streak.saturating_add(1);
        }
        if !o.track_req {
            return;
        }
        obj.req_mask &= o.row_mask;
        if o.has_wide_req {
            let hit_count = self.arena.wide_hits.len() - o.wide_start;
            if hit_count == 0 {
                obj.req_wide.clear();
            } else {
                let epoch = self.arena.next_epoch(o.max_wide_idx);
                for &idx in &self.arena.wide_hits[o.wide_start..] {
                    self.arena.epoch_stamps[(idx - 64) as usize] = epoch;
                }
                let stamps = &self.arena.epoch_stamps;
                self.arena.objs[o.obj_id as usize]
                    .req_wide
                    .retain(|&idx| stamps.get((idx - 64) as usize) == Some(&epoch));
            }
            self.arena.wide_hits.truncate(o.wide_start);
        }
    }
}

fn run_c1_block<const COUNT: bool>(rows: &[String], ndjson: bool, wrap: Option<&str>) -> CtorPrimitives {
    let mut p = CtorPrimitives::default();
    let mut arena = C1Arena::new();
    let wrap_child = wrap.map(|field| {
        let oid = arena.ensure_obj(arena.root);
        let kid = arena.keys.intern_bytes::<COUNT>(field.as_bytes(), &mut p);
        let (off, len) = arena.keys.key_span(kid);
        let c = arena.alloc_node();
        arena.objs[oid as usize].insert_prop(off, len, kid, c);
        arena.objs[oid as usize].req_mask = 1;
        arena.objs[oid as usize].initialized = true;
        c
    });
    for r in rows {
        if let Some(Some(text)) = prep_row(r, ndjson, wrap) {
            let mut stack = std::mem::take(&mut arena.stack);
            stack.clear();
            let mut sink = C1Sink::<COUNT> {
                arena: &mut arena,
                p: &mut p,
                text,
                stack,
                root_target: wrap_child.unwrap_or(0),
            };
            let ok = read(text, &mut sink).is_ok();
            arena.stack = sink.stack;
            if ok {
                p.rows_processed += 1;
            }
        }
    }
    p.nodes_allocated = arena.nodes.len() as u64;
    p.objs_allocated = arena.objs.len() as u64;
    p.distinct_keys = arena.keys.len() as u64;
    p.checksum = p.nodes_allocated ^ (p.objs_allocated << 16) ^ (p.distinct_keys << 32);
    p
}

// ============================================================================
// CANDIDATE C2 (`FreqCountIR`): Frequency-Aware Monotone-Count `Required`
// Homomorphism `(obj_count, pres_count)` + per-object dup-key epoch guard
// ============================================================================

struct FreqProp {
    key: KeyId,
    child: NodeId,
    pres_count: u32,
    last_epoch: u32,
}

struct C2Obj {
    props: Vec<FreqProp>,
    obj_count: u32,
    wide_index: Option<Box<FxHashMap<KeyId, u32>>>,
}

impl C2Obj {
    fn new() -> Self {
        Self {
            props: Vec::new(),
            obj_count: 0,
            wide_index: None,
        }
    }

    #[inline]
    fn find_prop<const COUNT: bool>(&self, key: KeyId, hint: usize, p: &mut CtorPrimitives) -> Option<usize> {
        if hint < self.props.len() && self.props[hint].key == key {
            return Some(hint);
        }
        if let Some(map) = &self.wide_index {
            if COUNT {
                p.wide_table_probes += 1;
            }
            return map.get(&key).map(|&i| i as usize);
        }
        self.props.iter().position(|f| f.key == key)
    }

    #[inline]
    fn insert_prop(&mut self, key: KeyId, child: NodeId, epoch: u32) -> usize {
        let idx = self.props.len();
        self.props.push(FreqProp { key, child, pres_count: 1, last_epoch: epoch });
        if self.wide_index.is_none() && self.props.len() > WIDE {
            let mut map: FxHashMap<KeyId, u32> =
                FxHashMap::with_capacity_and_hasher(self.props.len() * 2, Default::default());
            for (i, f) in self.props.iter().enumerate() {
                map.insert(f.key, i as u32);
            }
            self.wide_index = Some(Box::new(map));
        } else if let Some(map) = &mut self.wide_index {
            map.insert(key, idx as u32);
        }
        idx
    }
}

struct C2ObjFrame {
    obj_id: ObjId,
    epoch: u32,
    member_pos: usize,
    key: KeyId,
}

enum C2Frame {
    Obj(C2ObjFrame),
    List(NodeId),
}

struct C2Arena {
    keys: FlatKeys,
    nodes: Vec<SumNode>,
    objs: Vec<C2Obj>,
    root: NodeId,
    global_epoch: u32,
    stack: Vec<C2Frame>,
}

impl C2Arena {
    fn new() -> Self {
        let mut nodes = Vec::with_capacity(64);
        nodes.push(SumNode::empty());
        Self {
            keys: FlatKeys::new(),
            nodes,
            objs: Vec::with_capacity(32),
            root: 0,
            global_epoch: 0,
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
    fn ensure_obj(&mut self, nid: NodeId) -> ObjId {
        let cur = self.nodes[nid as usize].obj;
        if cur != NONE {
            return cur;
        }
        let oid = self.objs.len() as ObjId;
        self.objs.push(C2Obj::new());
        self.nodes[nid as usize].obj = oid;
        self.nodes[nid as usize].record_obj();
        oid
    }

    #[inline]
    fn ensure_arr(&mut self, nid: NodeId) -> NodeId {
        let cur = self.nodes[nid as usize].arr;
        if cur != NONE {
            return cur;
        }
        let child = self.alloc_node();
        self.nodes[nid as usize].arr = child;
        self.nodes[nid as usize].record_arr();
        child
    }

    fn node_is_mixed(&self, nid: NodeId) -> bool {
        let n = self.nodes[nid as usize];
        if n.obj != NONE && n.arr != NONE {
            return true;
        }
        if n.obj != NONE {
            for f in &self.objs[n.obj as usize].props {
                if self.node_is_mixed(f.child) {
                    return true;
                }
            }
        }
        if n.arr != NONE && self.node_is_mixed(n.arr) {
            return true;
        }
        false
    }
}

struct C2Sink<'a, 't, const COUNT: bool> {
    arena: &'a mut C2Arena,
    p: &'a mut CtorPrimitives,
    text: &'t str,
    stack: Vec<C2Frame>,
    root_target: NodeId,
}

impl<const COUNT: bool> C2Sink<'_, '_, COUNT> {
    #[inline]
    fn target_node(&mut self) -> NodeId {
        match self.stack.last_mut() {
            None => self.root_target,
            Some(C2Frame::List(items)) => *items,
            Some(C2Frame::Obj(o)) => {
                let key = o.key;
                let hint = o.member_pos;
                o.member_pos += 1;
                let epoch = o.epoch;
                let obj = &mut self.arena.objs[o.obj_id as usize];
                match obj.find_prop::<COUNT>(key, hint, self.p) {
                    Some(idx) => {
                        let prop = &mut obj.props[idx];
                        if prop.last_epoch != epoch {
                            prop.last_epoch = epoch;
                            prop.pres_count += 1;
                        }
                        prop.child
                    }
                    None => {
                        let child = self.arena.alloc_node();
                        self.arena.objs[o.obj_id as usize].insert_prop(key, child, epoch);
                        child
                    }
                }
            }
        }
    }
}

impl<const COUNT: bool> Sink for C2Sink<'_, '_, COUNT> {
    type Value = ();
    type List = ();
    type Object = ();
    #[inline]
    fn null(&mut self) {
        let nid = self.target_node();
        self.arena.nodes[nid as usize].add_scalar(BIT_NULL);
    }
    #[inline]
    fn boolean(&mut self, _: bool) {
        let nid = self.target_node();
        self.arena.nodes[nid as usize].add_scalar(BIT_BOOL);
    }
    #[inline]
    fn string(&mut self, _: u32, _: u32, _: bool) {
        let nid = self.target_node();
        self.arena.nodes[nid as usize].add_scalar(BIT_STR);
    }
    #[inline]
    fn number(&mut self, s: u32, e: u32, short: bool) -> Result<(), Invalid> {
        let bit = if short {
            BIT_INT
        } else {
            match classify_long_number(&self.text[s as usize..e as usize]) {
                Ok(false) => BIT_INT,
                Ok(true) => BIT_FLOAT,
                Err(()) => return Err(Invalid),
            }
        };
        let nid = self.target_node();
        self.arena.nodes[nid as usize].add_scalar(bit);
        Ok(())
    }
    #[inline]
    fn open_list(&mut self) {
        let nid = self.target_node();
        let items = self.arena.ensure_arr(nid);
        self.stack.push(C2Frame::List(items));
    }
    #[inline]
    fn item(&mut self, _: &mut (), _: ()) {}
    #[inline]
    fn close_list(&mut self, _: (), len: u32) -> Result<(), Invalid> {
        let Some(C2Frame::List(items)) = self.stack.pop() else { unreachable!() };
        if len as usize >= LONG_LIST && self.arena.node_is_mixed(items) {
            return Err(Invalid);
        }
        Ok(())
    }
    #[inline]
    fn open_object(&mut self) {
        let nid = self.target_node();
        let oid = self.arena.ensure_obj(nid);
        self.arena.global_epoch = self.arena.global_epoch.wrapping_add(1);
        if self.arena.global_epoch == 0 {
            for o in &mut self.arena.objs {
                for f in &mut o.props {
                    f.last_epoch = 0;
                }
            }
            self.arena.global_epoch = 1;
        }
        let epoch = self.arena.global_epoch;
        self.arena.objs[oid as usize].obj_count += 1;
        self.stack.push(C2Frame::Obj(C2ObjFrame {
            obj_id: oid,
            epoch,
            member_pos: 0,
            key: 0,
        }));
    }
    #[inline]
    fn key(&mut self, _: &mut (), s: u32, e: u32, escaped: bool) {
        if COUNT {
            self.p.total_keys += 1;
        }
        let raw = &self.text[s as usize..e as usize];
        let kid = if escaped {
            self.arena.keys.row_key::<COUNT>(&unescape(raw), self.p)
        } else {
            self.arena.keys.row_key::<COUNT>(raw, self.p)
        };
        if let Some(C2Frame::Obj(o)) = self.stack.last_mut() {
            o.key = kid;
        }
    }
    #[inline]
    fn member(&mut self, _: &mut (), _: ()) {}
    #[inline]
    fn close_object(&mut self, _: (), _: u32, _: bool) {
        let _ = self.stack.pop();
    }
}

fn run_c2_block<const COUNT: bool>(rows: &[String], ndjson: bool, wrap: Option<&str>) -> CtorPrimitives {
    let mut p = CtorPrimitives::default();
    let mut arena = C2Arena::new();
    let wrap_child = wrap.map(|field| {
        let oid = arena.ensure_obj(arena.root);
        let kid = arena.keys.intern_bytes::<COUNT>(field.as_bytes(), &mut p);
        let c = arena.alloc_node();
        arena.objs[oid as usize].obj_count = 1;
        arena.objs[oid as usize].insert_prop(kid, c, 0);
        c
    });
    for r in rows {
        if let Some(Some(text)) = prep_row(r, ndjson, wrap) {
            arena.keys.reset_row_cursor();
            let mut stack = std::mem::take(&mut arena.stack);
            stack.clear();
            let mut sink = C2Sink::<COUNT> {
                arena: &mut arena,
                p: &mut p,
                text,
                stack,
                root_target: wrap_child.unwrap_or(0),
            };
            let ok = read(text, &mut sink).is_ok();
            arena.stack = sink.stack;
            if ok {
                p.rows_processed += 1;
            }
        }
    }
    p.nodes_allocated = arena.nodes.len() as u64;
    p.objs_allocated = arena.objs.len() as u64;
    p.distinct_keys = arena.keys.len() as u64;
    p.checksum = p.nodes_allocated ^ (p.objs_allocated << 16) ^ (p.distinct_keys << 32);
    p
}

// ============================================================================
// CANDIDATE C3 (`DedupSkelIR`): Value-Blind Row-Skeleton Stream Dedup Quotient
// (Optimistic 128-bit streaming skeleton hash Pass 1 -> skip S1 fold on hit)
// ============================================================================

struct SkelHashSink<'t> {
    text: &'t str,
    h1: rustc_hash::FxHasher,
    h2: rustc_hash::FxHasher,
}

impl SkelHashSink<'_> {
    #[inline]
    fn mix(&mut self, tag: u8) {
        self.h1.write_u8(tag);
        self.h2.write_u8(tag ^ 0xA5);
    }
}

impl Sink for SkelHashSink<'_> {
    type Value = ();
    type List = ();
    type Object = ();
    #[inline]
    fn null(&mut self) {
        self.mix(1);
    }
    #[inline]
    fn boolean(&mut self, _: bool) {
        self.mix(2);
    }
    #[inline]
    fn string(&mut self, _: u32, _: u32, _: bool) {
        self.mix(5);
    }
    #[inline]
    fn number(&mut self, s: u32, e: u32, short: bool) -> Result<(), Invalid> {
        let tag = if short {
            3
        } else {
            match classify_long_number(&self.text[s as usize..e as usize]) {
                Ok(false) => 3,
                Ok(true) => 4,
                Err(()) => return Err(Invalid),
            }
        };
        self.mix(tag);
        Ok(())
    }
    #[inline]
    fn open_list(&mut self) {
        self.mix(6);
    }
    #[inline]
    fn item(&mut self, _: &mut (), _: ()) {}
    #[inline]
    fn close_list(&mut self, _: (), _: u32) -> Result<(), Invalid> {
        self.mix(7);
        Ok(())
    }
    #[inline]
    fn open_object(&mut self) {
        self.mix(8);
    }
    #[inline]
    fn key(&mut self, _: &mut (), s: u32, e: u32, escaped: bool) {
        let raw = &self.text[s as usize..e as usize];
        if escaped {
            let dec = unescape(raw);
            self.h1.write_usize(dec.len());
            self.h1.write(dec.as_bytes());
            self.h2.write(dec.as_bytes());
            self.h2.write_usize(dec.len());
        } else {
            let b = raw.as_bytes();
            self.h1.write_usize(b.len());
            self.h1.write(b);
            self.h2.write(b);
            self.h2.write_usize(b.len());
        }
    }
    #[inline]
    fn member(&mut self, _: &mut (), _: ()) {}
    #[inline]
    fn close_object(&mut self, _: (), _: u32, _: bool) {
        self.mix(9);
    }
}

fn run_c3_block<const COUNT: bool>(rows: &[String], ndjson: bool, wrap: Option<&str>) -> CtorPrimitives {
    let mut p = CtorPrimitives::default();
    let mut arena = S1Arena::new();
    let wrap_child = wrap.map(|field| {
        let oid = arena.ensure_obj(arena.root);
        let kid = arena.keys.intern_bytes::<COUNT>(field.as_bytes(), &mut p);
        let c = arena.alloc_node();
        arena.objs[oid as usize].insert_prop(kid, c);
        arena.objs[oid as usize].req_mask = 1;
        arena.objs[oid as usize].initialized = true;
        c
    });
    let mut seen_skels: FxHashSet<(u64, u64)> = FxHashSet::default();
    for r in rows {
        if let Some(Some(text)) = prep_row(r, ndjson, wrap) {
            let mut hs = SkelHashSink {
                text,
                h1: rustc_hash::FxHasher::default(),
                h2: rustc_hash::FxHasher::default(),
            };
            if read(text, &mut hs).is_err() {
                continue;
            }
            let sig = (hs.h1.finish(), hs.h2.finish());
            if !seen_skels.insert(sig) {
                if COUNT {
                    p.skel_dedup_skips += 1;
                }
                p.rows_processed += 1;
                continue;
            }
            arena.keys.reset_row_cursor();
            let mut stack = std::mem::take(&mut arena.stack);
            stack.clear();
            let mut sink = S1Sink::<COUNT> {
                arena: &mut arena,
                p: &mut p,
                text,
                stack,
                root_target: wrap_child.unwrap_or(0),
            };
            let ok = read(text, &mut sink).is_ok();
            arena.stack = sink.stack;
            if ok {
                p.rows_processed += 1;
            }
        }
    }
    p.nodes_allocated = arena.nodes.len() as u64;
    p.objs_allocated = arena.objs.len() as u64;
    p.distinct_keys = arena.keys.len() as u64;
    p.checksum = p.nodes_allocated ^ (seen_skels.len() as u64);
    p
}

// ============================================================================
// CANDIDATE C4 (`DirectWideIR`): Single-Probe Direct-Byte Wide-Object Table +
// Uniform-Scalar Sibling Compression (fuses FlatKeys + wide_index into 1 probe!)
// ============================================================================

/// Pre-allocated immutable canonical scalar nodes (0..=5).
const CANON_EMPTY: NodeId = 0; // root is allocated after canon nodes
const CANON_NULL: NodeId = 1;
const CANON_BOOL: NodeId = 2;
const CANON_INT: NodeId = 3;
const CANON_FLOAT: NodeId = 4;
const CANON_STR: NodeId = 5;
const FIRST_DYNAMIC_NODE: NodeId = 6;

#[inline]
fn canon_scalar_node(bit: u8) -> NodeId {
    match bit {
        BIT_NULL => CANON_NULL,
        BIT_BOOL => CANON_BOOL,
        BIT_INT => CANON_INT,
        BIT_FLOAT => CANON_FLOAT,
        BIT_STR => CANON_STR,
        _ => NONE,
    }
}

/// Contiguous byte slab for direct-key storage without a global string hash table!
struct KeySlab {
    bytes: Vec<u8>,
}

impl KeySlab {
    fn new() -> Self {
        Self { bytes: Vec::with_capacity(1024) }
    }

    #[inline]
    fn push(&mut self, kb: &[u8]) -> (u32, u32) {
        let off = self.bytes.len() as u32;
        self.bytes.extend_from_slice(kb);
        (off, kb.len() as u32)
    }

    #[inline]
    fn slice(&self, off: u32, len: u32) -> &[u8] {
        &self.bytes[off as usize..(off + len) as usize]
    }
}

#[derive(Clone, Copy)]
struct DirectProp {
    off: u32,
    len: u32,
    hash: u64,
    child: NodeId,
}

/// Open-addressing hash table keyed DIRECTLY by raw UTF-8 bytes in `KeySlab`!
/// Single hash + single probe finds BOTH key identity and property index.
struct DirectWideTable {
    slots: Vec<u32>,
}

impl DirectWideTable {
    fn from_props(props: &[DirectProp]) -> Self {
        let cap = (props.len() * 2).next_power_of_two().max(32);
        let mut slots = vec![NONE; cap];
        let mask = cap - 1;
        for (i, p) in props.iter().enumerate() {
            let mut idx = (p.hash as usize) & mask;
            while slots[idx] != NONE {
                idx = (idx + 1) & mask;
            }
            slots[idx] = i as u32;
        }
        Self { slots }
    }

    #[inline]
    fn grow(&mut self, props: &[DirectProp]) {
        let cap = self.slots.len() * 2;
        let mut slots = vec![NONE; cap];
        let mask = cap - 1;
        for (i, p) in props.iter().enumerate() {
            let mut idx = (p.hash as usize) & mask;
            while slots[idx] != NONE {
                idx = (idx + 1) & mask;
            }
            slots[idx] = i as u32;
        }
        self.slots = slots;
    }

    #[inline]
    fn find<const COUNT: bool>(
        &self,
        props: &[DirectProp],
        slab: &KeySlab,
        kb: &[u8],
        hash: u64,
        cnt: &mut CtorPrimitives,
    ) -> Result<usize, usize> {
        let mask = self.slots.len() - 1;
        let mut slot_idx = (hash as usize) & mask;
        loop {
            if COUNT {
                cnt.wide_table_probes += 1;
            }
            let e = self.slots[slot_idx];
            if e == NONE {
                return Err(slot_idx);
            }
            let prop = &props[e as usize];
            if prop.hash == hash && slab.slice(prop.off, prop.len) == kb {
                return Ok(e as usize);
            }
            slot_idx = (slot_idx + 1) & mask;
        }
    }
}

struct C4Obj {
    props: Vec<DirectProp>,
    req_mask: u64,
    req_wide: Vec<u32>,
    wide_table: Option<Box<DirectWideTable>>,
    initialized: bool,
}

impl C4Obj {
    fn new() -> Self {
        Self {
            props: Vec::new(),
            req_mask: 0,
            req_wide: Vec::new(),
            wide_table: None,
            initialized: false,
        }
    }

    #[inline]
    fn has_any_required(&self) -> bool {
        self.req_mask != 0 || !self.req_wide.is_empty()
    }

    /// Single-probe lookup/insert directly by raw key bytes (zero global FlatKeys hash table!).
    #[inline]
    fn find_or_prepare<const COUNT: bool>(
        &self,
        slab: &KeySlab,
        kb: &[u8],
        hint: usize,
        cnt: &mut CtorPrimitives,
    ) -> Result<usize, (u64, Option<usize>)> {
        if hint < self.props.len() {
            let p = &self.props[hint];
            if slab.slice(p.off, p.len) == kb {
                if COUNT {
                    cnt.local_slot_hits += 1;
                }
                return Ok(hint);
            }
        }
        if let Some(table) = &self.wide_table {
            if COUNT {
                cnt.key_hashes += 1;
            }
            let h = fx_hash_bytes(kb);
            match table.find::<COUNT>(&self.props, slab, kb, h, cnt) {
                Ok(idx) => Ok(idx),
                Err(empty_slot) => Err((h, Some(empty_slot))),
            }
        } else {
            for (i, p) in self.props.iter().enumerate() {
                if slab.slice(p.off, p.len) == kb {
                    return Ok(i);
                }
            }
            Err((0, None))
        }
    }

    #[inline]
    fn insert_new(
        &mut self,
        slab: &mut KeySlab,
        kb: &[u8],
        mut hash: u64,
        empty_slot: Option<usize>,
        child: NodeId,
    ) -> usize {
        let idx = self.props.len();
        if hash == 0 && self.wide_table.is_some() {
            hash = fx_hash_bytes(kb);
        }
        let (off, len) = slab.push(kb);
        self.props.push(DirectProp { off, len, hash, child });
        if let Some(table) = &mut self.wide_table {
            if self.props.len() * 4 >= table.slots.len() * 3 {
                table.grow(&self.props);
            } else if let Some(es) = empty_slot {
                table.slots[es] = idx as u32;
            } else {
                table.grow(&self.props);
            }
        } else if self.props.len() > WIDE {
            // Compute hashes once when promoting narrow -> wide
            for p in &mut self.props {
                p.hash = fx_hash_bytes(slab.slice(p.off, p.len));
            }
            self.wide_table = Some(Box::new(DirectWideTable::from_props(&self.props)));
        }
        idx
    }
}

struct C4ObjFrame {
    obj_id: ObjId,
    was_initialized: bool,
    track_req: bool,
    has_wide_req: bool,
    row_mask: u64,
    wide_start: usize,
    max_wide_idx: usize,
    member_pos: usize,
    /// Deferred key state until scalar/container arrives (enables zero-alloc scalar sibling sharing!)
    found_idx: usize, // usize::MAX if new key
    pending_hash: u64,
    pending_slot: Option<usize>,
    key_start: u32,
    key_end: u32,
    key_escaped: bool,
}

enum C4Frame {
    Obj(C4ObjFrame),
    List(NodeId),
}

struct C4Arena {
    slab: KeySlab,
    nodes: Vec<SumNode>,
    objs: Vec<C4Obj>,
    root: NodeId,
    epoch: u32,
    epoch_stamps: Vec<u32>,
    wide_hits: Vec<u32>,
    stack: Vec<C4Frame>,
    esc_buf: String,
}

impl C4Arena {
    fn new() -> Self {
        let mut nodes = Vec::with_capacity(64);
        // 0..=5 canonical immutable scalar nodes
        nodes.push(SumNode::empty()); // 0 CANON_EMPTY
        nodes.push(SumNode { scalars: BIT_NULL, compound_order: ORD_NONE, arr: NONE, obj: NONE });
        nodes.push(SumNode { scalars: BIT_BOOL, compound_order: ORD_NONE, arr: NONE, obj: NONE });
        nodes.push(SumNode { scalars: BIT_INT, compound_order: ORD_NONE, arr: NONE, obj: NONE });
        nodes.push(SumNode { scalars: BIT_FLOAT, compound_order: ORD_NONE, arr: NONE, obj: NONE });
        nodes.push(SumNode { scalars: BIT_STR, compound_order: ORD_NONE, arr: NONE, obj: NONE });
        // 6 = root
        nodes.push(SumNode::empty());
        Self {
            slab: KeySlab::new(),
            nodes,
            objs: Vec::with_capacity(32),
            root: FIRST_DYNAMIC_NODE,
            epoch: 0,
            epoch_stamps: Vec::new(),
            wide_hits: Vec::new(),
            stack: Vec::with_capacity(16),
            esc_buf: String::new(),
        }
    }

    #[inline]
    fn alloc_node(&mut self) -> NodeId {
        let id = self.nodes.len() as NodeId;
        self.nodes.push(SumNode::empty());
        id
    }

    #[inline]
    fn clone_canon_node(&mut self, canon: NodeId) -> NodeId {
        let id = self.nodes.len() as NodeId;
        self.nodes.push(self.nodes[canon as usize]);
        id
    }

    #[inline]
    fn ensure_obj(&mut self, nid: NodeId) -> ObjId {
        let cur = self.nodes[nid as usize].obj;
        if cur != NONE {
            return cur;
        }
        let oid = self.objs.len() as ObjId;
        self.objs.push(C4Obj::new());
        self.nodes[nid as usize].obj = oid;
        self.nodes[nid as usize].record_obj();
        oid
    }

    #[inline]
    fn ensure_arr(&mut self, nid: NodeId) -> NodeId {
        let cur = self.nodes[nid as usize].arr;
        if cur != NONE {
            return cur;
        }
        let child = self.alloc_node();
        self.nodes[nid as usize].arr = child;
        self.nodes[nid as usize].record_arr();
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

    fn node_is_mixed(&self, nid: NodeId) -> bool {
        let n = self.nodes[nid as usize];
        if n.obj != NONE && n.arr != NONE {
            return true;
        }
        if n.obj != NONE {
            for p in &self.objs[n.obj as usize].props {
                if self.node_is_mixed(p.child) {
                    return true;
                }
            }
        }
        if n.arr != NONE && self.node_is_mixed(n.arr) {
            return true;
        }
        false
    }
}

struct C4Sink<'a, 't, const COUNT: bool> {
    arena: &'a mut C4Arena,
    p: &'a mut CtorPrimitives,
    text: &'t str,
    stack: Vec<C4Frame>,
    root_target: NodeId,
}

impl<const COUNT: bool> C4Sink<'_, '_, COUNT> {
    #[inline]
    fn record_scalar(&mut self, bit: u8) {
        match self.stack.last_mut() {
            None => self.arena.nodes[self.root_target as usize].add_scalar(bit),
            Some(C4Frame::List(items)) => self.arena.nodes[*items as usize].add_scalar(bit),
            Some(C4Frame::Obj(o)) => {
                if o.found_idx != usize::MAX {
                    let child = self.arena.objs[o.obj_id as usize].props[o.found_idx].child;
                    if self.arena.nodes[child as usize].absorbs_scalar(bit) {
                        return;
                    }
                    // CoW if pointing to a canonical immutable scalar node!
                    let target = if child < FIRST_DYNAMIC_NODE {
                        if COUNT {
                            self.p.cow_clones += 1;
                        }
                        let new_id = self.arena.clone_canon_node(child);
                        self.arena.objs[o.obj_id as usize].props[o.found_idx].child = new_id;
                        new_id
                    } else {
                        child
                    };
                    self.arena.nodes[target as usize].add_scalar(bit);
                } else {
                    // NEW key with scalar value: share canonical scalar node ZERO-ALLOCATION!
                    if COUNT {
                        self.p.proto_share_hits += 1;
                    }
                    let child = canon_scalar_node(bit);
                    let kb: &[u8] = if o.key_escaped {
                        self.arena.esc_buf.as_bytes()
                    } else {
                        &self.text.as_bytes()[o.key_start as usize..o.key_end as usize]
                    };
                    let idx = self.arena.objs[o.obj_id as usize].insert_new(
                        &mut self.arena.slab,
                        kb,
                        o.pending_hash,
                        o.pending_slot,
                        child,
                    );
                    if !o.was_initialized {
                        let obj = &mut self.arena.objs[o.obj_id as usize];
                        if idx < 64 {
                            obj.req_mask |= 1u64 << idx;
                        } else {
                            obj.req_wide.push(idx as u32);
                        }
                    }
                }
            }
        }
    }

    #[inline]
    fn target_node_mutable(&mut self) -> NodeId {
        match self.stack.last_mut() {
            None => self.root_target,
            Some(C4Frame::List(items)) => *items,
            Some(C4Frame::Obj(o)) => {
                if o.found_idx != usize::MAX {
                    let child = self.arena.objs[o.obj_id as usize].props[o.found_idx].child;
                    if child < FIRST_DYNAMIC_NODE {
                        if COUNT {
                            self.p.cow_clones += 1;
                        }
                        let new_id = self.arena.clone_canon_node(child);
                        self.arena.objs[o.obj_id as usize].props[o.found_idx].child = new_id;
                        new_id
                    } else {
                        child
                    }
                } else {
                    let child = self.arena.alloc_node();
                    let kb: &[u8] = if o.key_escaped {
                        self.arena.esc_buf.as_bytes()
                    } else {
                        &self.text.as_bytes()[o.key_start as usize..o.key_end as usize]
                    };
                    let idx = self.arena.objs[o.obj_id as usize].insert_new(
                        &mut self.arena.slab,
                        kb,
                        o.pending_hash,
                        o.pending_slot,
                        child,
                    );
                    if !o.was_initialized {
                        let obj = &mut self.arena.objs[o.obj_id as usize];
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

impl<const COUNT: bool> Sink for C4Sink<'_, '_, COUNT> {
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
    fn number(&mut self, s: u32, e: u32, short: bool) -> Result<(), Invalid> {
        let bit = if short {
            BIT_INT
        } else {
            match classify_long_number(&self.text[s as usize..e as usize]) {
                Ok(false) => BIT_INT,
                Ok(true) => BIT_FLOAT,
                Err(()) => return Err(Invalid),
            }
        };
        self.record_scalar(bit);
        Ok(())
    }
    #[inline]
    fn open_list(&mut self) {
        let nid = self.target_node_mutable();
        let items = self.arena.ensure_arr(nid);
        self.stack.push(C4Frame::List(items));
    }
    #[inline]
    fn item(&mut self, _: &mut (), _: ()) {}
    #[inline]
    fn close_list(&mut self, _: (), len: u32) -> Result<(), Invalid> {
        let Some(C4Frame::List(items)) = self.stack.pop() else { unreachable!() };
        if len as usize >= LONG_LIST && self.arena.node_is_mixed(items) {
            return Err(Invalid);
        }
        Ok(())
    }
    #[inline]
    fn open_object(&mut self) {
        let nid = self.target_node_mutable();
        let oid = self.arena.ensure_obj(nid);
        let obj = &self.arena.objs[oid as usize];
        let was_initialized = obj.initialized;
        let track_req = was_initialized && obj.has_any_required();
        let has_wide_req = track_req && !obj.req_wide.is_empty();
        self.stack.push(C4Frame::Obj(C4ObjFrame {
            obj_id: oid,
            was_initialized,
            track_req,
            has_wide_req,
            row_mask: 0,
            wide_start: self.arena.wide_hits.len(),
            max_wide_idx: 0,
            member_pos: 0,
            found_idx: usize::MAX,
            pending_hash: 0,
            pending_slot: None,
            key_start: 0,
            key_end: 0,
            key_escaped: false,
        }));
    }
    #[inline]
    fn key(&mut self, _: &mut (), s: u32, e: u32, escaped: bool) {
        if COUNT {
            self.p.total_keys += 1;
        }
        let Some(C4Frame::Obj(o)) = self.stack.last_mut() else { unreachable!() };
        let hint = o.member_pos;
        o.member_pos = hint + 1;
        o.key_start = s;
        o.key_end = e;
        o.key_escaped = escaped;
        let kb: &[u8] = if escaped {
            self.arena.esc_buf = unescape(&self.text[s as usize..e as usize]);
            self.arena.esc_buf.as_bytes()
        } else {
            &self.text.as_bytes()[s as usize..e as usize]
        };
        let obj = &self.arena.objs[o.obj_id as usize];
        match obj.find_or_prepare::<COUNT>(&self.arena.slab, kb, hint, self.p) {
            Ok(idx) => {
                o.found_idx = idx;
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
            }
            Err((h, slot)) => {
                o.found_idx = usize::MAX;
                o.pending_hash = h;
                o.pending_slot = slot;
            }
        }
    }
    #[inline]
    fn member(&mut self, _: &mut (), _: ()) {}
    #[inline]
    fn close_object(&mut self, _: (), _: u32, _: bool) {
        let Some(C4Frame::Obj(o)) = self.stack.pop() else { unreachable!() };
        if !o.was_initialized {
            self.arena.objs[o.obj_id as usize].initialized = true;
            return;
        }
        if !o.track_req {
            return;
        }
        self.arena.objs[o.obj_id as usize].req_mask &= o.row_mask;
        if o.has_wide_req {
            let hit_count = self.arena.wide_hits.len() - o.wide_start;
            if hit_count == 0 {
                self.arena.objs[o.obj_id as usize].req_wide.clear();
            } else {
                let epoch = self.arena.next_epoch(o.max_wide_idx);
                for &idx in &self.arena.wide_hits[o.wide_start..] {
                    self.arena.epoch_stamps[(idx - 64) as usize] = epoch;
                }
                let stamps = &self.arena.epoch_stamps;
                self.arena.objs[o.obj_id as usize]
                    .req_wide
                    .retain(|&idx| stamps.get((idx - 64) as usize) == Some(&epoch));
            }
            self.arena.wide_hits.truncate(o.wide_start);
        }
    }
}

fn run_c4_block<const COUNT: bool>(rows: &[String], ndjson: bool, wrap: Option<&str>) -> CtorPrimitives {
    let mut p = CtorPrimitives::default();
    let mut arena = C4Arena::new();
    let wrap_child = wrap.map(|field| {
        let oid = arena.ensure_obj(arena.root);
        let c = arena.alloc_node();
        arena.objs[oid as usize].insert_new(&mut arena.slab, field.as_bytes(), 0, None, c);
        arena.objs[oid as usize].req_mask = 1;
        arena.objs[oid as usize].initialized = true;
        c
    });
    for r in rows {
        if let Some(Some(text)) = prep_row(r, ndjson, wrap) {
            let mut stack = std::mem::take(&mut arena.stack);
            stack.clear();
            let root_target = wrap_child.unwrap_or(arena.root);
            let mut sink = C4Sink::<COUNT> {
                arena: &mut arena,
                p: &mut p,
                text,
                stack,
                root_target,
            };
            let ok = read(text, &mut sink).is_ok();
            arena.stack = sink.stack;
            if ok {
                p.rows_processed += 1;
            }
        }
    }
    p.nodes_allocated = (arena.nodes.len() - FIRST_DYNAMIC_NODE as usize) as u64;
    p.objs_allocated = arena.objs.len() as u64;
    p.distinct_keys = arena.objs.iter().map(|o| o.props.len() as u64).sum();
    p.checksum = p.nodes_allocated ^ (p.objs_allocated << 16) ^ (p.distinct_keys << 32);
    p
}

// ============================================================================
// CANDIDATE C5 (`CowFactoredIR`): Copy-on-Write Shared-Subtree Prototype DAG
// Factors repeated subtrees across sibling properties (P1..P6447, enwiki..zuwiki,
// d_0..d_4000, k_0_0..k_2999_19) WITHOUT per-row hash-consing tables!
// ============================================================================

const SHARED_FLAG: u8 = 0x80;

#[inline]
fn is_shared(n: SumNode) -> bool {
    (n.compound_order & SHARED_FLAG) != 0
}

#[inline]
fn mark_shared(n: &mut SumNode) {
    n.compound_order |= SHARED_FLAG;
}

/// Checks if a subtree is a pure singleton-shape (every scalar has 1 bit, every object
/// has `req == all props` and `<= 64` props, no mixed compound_order), so exact structural
/// match against an incoming JSON value guarantees `Summary.ofVal(v) == proto`!
struct C5Obj {
    props: Vec<DirectProp>,
    req_mask: u64,
    req_wide: Vec<u32>,
    wide_table: Option<Box<DirectWideTable>>,
    initialized: bool,
    /// Last sibling child NodeId eligible as a prototype for new sibling keys in this object.
    last_proto_child: NodeId,
}

impl C5Obj {
    fn new() -> Self {
        Self {
            props: Vec::new(),
            req_mask: 0,
            req_wide: Vec::new(),
            wide_table: None,
            initialized: false,
            last_proto_child: NONE,
        }
    }

    #[inline]
    fn has_any_required(&self) -> bool {
        self.req_mask != 0 || !self.req_wide.is_empty()
    }

    #[inline]
    fn find_or_prepare<const COUNT: bool>(
        &self,
        slab: &KeySlab,
        kb: &[u8],
        hint: usize,
        cnt: &mut CtorPrimitives,
    ) -> Result<usize, (u64, Option<usize>)> {
        if hint < self.props.len() {
            let p = &self.props[hint];
            if slab.slice(p.off, p.len) == kb {
                if COUNT {
                    cnt.local_slot_hits += 1;
                }
                return Ok(hint);
            }
        }
        if let Some(table) = &self.wide_table {
            if COUNT {
                cnt.key_hashes += 1;
            }
            let h = fx_hash_bytes(kb);
            match table.find::<COUNT>(&self.props, slab, kb, h, cnt) {
                Ok(idx) => Ok(idx),
                Err(empty_slot) => Err((h, Some(empty_slot))),
            }
        } else {
            for (i, p) in self.props.iter().enumerate() {
                if slab.slice(p.off, p.len) == kb {
                    return Ok(i);
                }
            }
            Err((0, None))
        }
    }

    #[inline]
    fn insert_new(
        &mut self,
        slab: &mut KeySlab,
        kb: &[u8],
        mut hash: u64,
        empty_slot: Option<usize>,
        child: NodeId,
    ) -> usize {
        let idx = self.props.len();
        if hash == 0 && self.wide_table.is_some() {
            hash = fx_hash_bytes(kb);
        }
        let (off, len) = slab.push(kb);
        self.props.push(DirectProp { off, len, hash, child });
        if let Some(table) = &mut self.wide_table {
            if self.props.len() * 4 >= table.slots.len() * 3 {
                table.grow(&self.props);
            } else if let Some(es) = empty_slot {
                table.slots[es] = idx as u32;
            } else {
                table.grow(&self.props);
            }
        } else if self.props.len() > WIDE {
            for p in &mut self.props {
                p.hash = fx_hash_bytes(slab.slice(p.off, p.len));
            }
            self.wide_table = Some(Box::new(DirectWideTable::from_props(&self.props)));
        }
        idx
    }
}

/// Frame for `C5Sink`: supports both normal mutable ingestion AND speculative read-only
/// prototype matching (exact equality for new sibling keys, exact absorption for existing shared nodes).
enum C5Frame {
    Obj {
        node_id: NodeId,
        obj_id: ObjId,
        was_initialized: bool,
        track_req: bool,
        has_wide_req: bool,
        row_mask: u64,
        wide_start: usize,
        max_wide_idx: usize,
        member_pos: usize,
        found_idx: usize,
        pending_hash: u64,
        pending_slot: Option<usize>,
        key_start: u32,
        key_end: u32,
        key_escaped: bool,
        /// If true, this object node is currently SHARED (read-only until CoW clone on mutation!)
        shared_ro: bool,
        parent_link: (ObjId, usize), // (NONE, 0) if root or list item
    },
    List {
        node_id: NodeId,
        items_node: NodeId,
        shared_ro: bool,
        parent_link: (ObjId, usize),
    },
    /// Speculative EXACT-EQUALITY match of a NEW sibling key's container against `proto_node`!
    /// Matches flat/nested objects & arrays zero-allocation; on ANY mismatch, lazily allocates
    /// a private node copying the already-verified prefix `0..pos` from `proto_node`!
    ProtoNewObj {
        parent_oid: ObjId,
        proto_node: NodeId,
        proto_oid: ObjId,
        pos: usize,
        /// Key metadata for inserting into `parent_oid` on close (or on bailout!)
        parent_was_init: bool,
        pending_hash: u64,
        pending_slot: Option<usize>,
        key_start: u32,
        key_end: u32,
        key_escaped: bool,
        /// Current child proto expected for the member value
        cur_child_proto: NodeId,
    },
    ProtoNewList {
        parent_oid: ObjId,
        proto_node: NodeId,
        proto_items: NodeId,
        parent_was_init: bool,
        pending_hash: u64,
        pending_slot: Option<usize>,
        key_start: u32,
        key_end: u32,
        key_escaped: bool,
        saw_item: bool,
    },
}

struct C5Arena {
    slab: KeySlab,
    nodes: Vec<SumNode>,
    objs: Vec<C5Obj>,
    root: NodeId,
    epoch: u32,
    epoch_stamps: Vec<u32>,
    wide_hits: Vec<u32>,
    stack: Vec<C5Frame>,
    esc_buf: String,
}

impl C5Arena {
    fn new() -> Self {
        let mut nodes = Vec::with_capacity(64);
        // 0..=5 canonical immutable SHARED scalar nodes
        nodes.push(SumNode { scalars: 0, compound_order: SHARED_FLAG, arr: NONE, obj: NONE });
        nodes.push(SumNode { scalars: BIT_NULL, compound_order: SHARED_FLAG, arr: NONE, obj: NONE });
        nodes.push(SumNode { scalars: BIT_BOOL, compound_order: SHARED_FLAG, arr: NONE, obj: NONE });
        nodes.push(SumNode { scalars: BIT_INT, compound_order: SHARED_FLAG, arr: NONE, obj: NONE });
        nodes.push(SumNode { scalars: BIT_FLOAT, compound_order: SHARED_FLAG, arr: NONE, obj: NONE });
        nodes.push(SumNode { scalars: BIT_STR, compound_order: SHARED_FLAG, arr: NONE, obj: NONE });
        nodes.push(SumNode::empty()); // 6 = root
        Self {
            slab: KeySlab::new(),
            nodes,
            objs: Vec::with_capacity(32),
            root: FIRST_DYNAMIC_NODE,
            epoch: 0,
            epoch_stamps: Vec::new(),
            wide_hits: Vec::new(),
            stack: Vec::with_capacity(16),
            esc_buf: String::new(),
        }
    }

    #[inline]
    fn alloc_node(&mut self) -> NodeId {
        let id = self.nodes.len() as NodeId;
        self.nodes.push(SumNode::empty());
        id
    }

    #[inline]
    fn ensure_obj(&mut self, nid: NodeId) -> ObjId {
        let cur = self.nodes[nid as usize].obj;
        if cur != NONE {
            return cur;
        }
        let oid = self.objs.len() as ObjId;
        self.objs.push(C5Obj::new());
        self.nodes[nid as usize].obj = oid;
        self.nodes[nid as usize].record_obj();
        oid
    }

    #[inline]
    fn ensure_arr(&mut self, nid: NodeId) -> NodeId {
        let cur = self.nodes[nid as usize].arr;
        if cur != NONE {
            return cur;
        }
        let child = self.alloc_node();
        self.nodes[nid as usize].arr = child;
        self.nodes[nid as usize].record_arr();
        child
    }

    /// Shallow Copy-on-Write clone of a shared node (marks all children as shared so cloning is O(props.len()), NOT deep!).
    fn cow_clone_node<const COUNT: bool>(&mut self, src: NodeId, p: &mut CtorPrimitives) -> NodeId {
        if COUNT {
            p.cow_clones += 1;
        }
        let mut n = self.nodes[src as usize];
        n.compound_order &= !SHARED_FLAG;
        if n.obj != NONE {
            let src_obj = &self.objs[n.obj as usize];
            let new_props = src_obj.props.clone();
            let req_mask = src_obj.req_mask;
            let req_wide = src_obj.req_wide.clone();
            let initialized = src_obj.initialized;
            let last_proto_child = src_obj.last_proto_child;
            // Mark every child node shared so our shallow clone shares all subtrees safely!
            for prop in &new_props {
                mark_shared(&mut self.nodes[prop.child as usize]);
            }
            let wide_table = if new_props.len() > WIDE {
                Some(Box::new(DirectWideTable::from_props(&new_props)))
            } else {
                None
            };
            let new_oid = self.objs.len() as ObjId;
            self.objs.push(C5Obj {
                props: new_props,
                req_mask,
                req_wide,
                wide_table,
                initialized,
                last_proto_child,
            });
            n.obj = new_oid;
        }
        if n.arr != NONE {
            mark_shared(&mut self.nodes[n.arr as usize]);
        }
        let new_id = self.nodes.len() as NodeId;
        self.nodes.push(n);
        new_id
    }

    /// Checks whether `nid` is a pure single-object prototype eligible for O(1) exact matching
    /// (zero scalar bits, zero arr, `initialized`, `<= 64` props, all props required!).
    #[inline]
    fn is_pure_obj_proto(&self, nid: NodeId) -> Option<ObjId> {
        let n = self.nodes[nid as usize];
        if n.scalars != 0 || n.arr != NONE || n.obj == NONE {
            return None;
        }
        let obj = &self.objs[n.obj as usize];
        if !obj.initialized || obj.props.len() > 64 {
            return None;
        }
        let full = if obj.props.len() == 64 {
            u64::MAX
        } else {
            (1u64 << obj.props.len()) - 1
        };
        if obj.req_mask == full && obj.req_wide.is_empty() {
            Some(n.obj)
        } else {
            None
        }
    }

    /// Checks whether `nid` is a pure array-of-single-scalar prototype (e.g., `aliases` `array<string>`!).
    #[inline]
    fn is_pure_scalar_arr_proto(&self, nid: NodeId) -> Option<NodeId> {
        let n = self.nodes[nid as usize];
        if n.scalars != 0 || n.obj != NONE || n.arr == NONE {
            return None;
        }
        let it = self.nodes[n.arr as usize];
        if it.obj == NONE && it.arr == NONE && it.scalars.count_ones() == 1 {
            Some(n.arr)
        } else {
            None
        }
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

    fn node_is_mixed(&self, nid: NodeId) -> bool {
        let n = self.nodes[nid as usize];
        if n.obj != NONE && n.arr != NONE {
            return true;
        }
        if n.obj != NONE {
            for p in &self.objs[n.obj as usize].props {
                if self.node_is_mixed(p.child) {
                    return true;
                }
            }
        }
        if n.arr != NONE && self.node_is_mixed(n.arr) {
            return true;
        }
        false
    }
}

struct C5Sink<'a, 't, const COUNT: bool> {
    arena: &'a mut C5Arena,
    p: &'a mut CtorPrimitives,
    text: &'t str,
    stack: Vec<C5Frame>,
    root_target: NodeId,
}

impl<const COUNT: bool> C5Sink<'_, '_, COUNT> {
    /// Materializes a `ProtoNewObj` frame into a normal mutable `C5Frame::Obj` copying ONLY
    /// the already-verified prefix `0..pos` (all children marked shared — O(pos) shallow copy!).
    fn bailout_proto_new_obj(&mut self) {
        let Some(C5Frame::ProtoNewObj {
            parent_oid,
            proto_oid,
            pos,
            parent_was_init,
            pending_hash,
            pending_slot,
            key_start,
            key_end,
            key_escaped,
            ..
        }) = self.stack.pop()
        else {
            unreachable!()
        };
        if COUNT {
            self.p.template_bailouts += 1;
        }
        let nid = self.arena.alloc_node();
        let oid = self.arena.ensure_obj(nid);
        // Copy verified prefix `0..pos` from proto_oid, marking children shared!
        let prefix_props: Vec<DirectProp> = self.arena.objs[proto_oid as usize].props[..pos].to_vec();
        for prop in &prefix_props {
            mark_shared(&mut self.arena.nodes[prop.child as usize]);
        }
        let wide_table = if prefix_props.len() > WIDE {
            Some(Box::new(DirectWideTable::from_props(&prefix_props)))
        } else {
            None
        };
        let req_mask = if pos >= 64 { u64::MAX } else { (1u64 << pos) - 1 };
        let obj = &mut self.arena.objs[oid as usize];
        obj.props = prefix_props;
        obj.req_mask = req_mask;
        obj.wide_table = wide_table;

        // Insert new property into parent_oid right now!
        let kb: &[u8] = if key_escaped {
            self.arena.esc_buf.as_bytes()
        } else {
            &self.text.as_bytes()[key_start as usize..key_end as usize]
        };
        let pidx = self.arena.objs[parent_oid as usize].insert_new(
            &mut self.arena.slab,
            kb,
            pending_hash,
            pending_slot,
            nid,
        );
        self.arena.objs[parent_oid as usize].last_proto_child = nid;
        if !parent_was_init {
            let pobj = &mut self.arena.objs[parent_oid as usize];
            if pidx < 64 {
                pobj.req_mask |= 1u64 << pidx;
            } else {
                pobj.req_wide.push(pidx as u32);
            }
        }
        self.stack.push(C5Frame::Obj {
            node_id: nid,
            obj_id: oid,
            was_initialized: false,
            track_req: false,
            has_wide_req: false,
            row_mask: 0,
            wide_start: self.arena.wide_hits.len(),
            max_wide_idx: 0,
            member_pos: pos,
            found_idx: usize::MAX,
            pending_hash: 0,
            pending_slot: None,
            key_start: 0,
            key_end: 0,
            key_escaped: false,
            shared_ro: false,
            parent_link: (parent_oid, pidx),
        });
    }

    fn bailout_proto_new_list(&mut self) {
        let Some(C5Frame::ProtoNewList {
            parent_oid,
            proto_items,
            parent_was_init,
            pending_hash,
            pending_slot,
            key_start,
            key_end,
            key_escaped,
            saw_item,
            ..
        }) = self.stack.pop()
        else {
            unreachable!()
        };
        if COUNT {
            self.p.template_bailouts += 1;
        }
        let nid = self.arena.alloc_node();
        let items = self.arena.ensure_arr(nid);
        if saw_item {
            self.arena.nodes[items as usize].scalars = self.arena.nodes[proto_items as usize].scalars;
        }
        let kb: &[u8] = if key_escaped {
            self.arena.esc_buf.as_bytes()
        } else {
            &self.text.as_bytes()[key_start as usize..key_end as usize]
        };
        let pidx = self.arena.objs[parent_oid as usize].insert_new(
            &mut self.arena.slab,
            kb,
            pending_hash,
            pending_slot,
            nid,
        );
        self.arena.objs[parent_oid as usize].last_proto_child = nid;
        if !parent_was_init {
            let pobj = &mut self.arena.objs[parent_oid as usize];
            if pidx < 64 {
                pobj.req_mask |= 1u64 << pidx;
            } else {
                pobj.req_wide.push(pidx as u32);
            }
        }
        self.stack.push(C5Frame::List {
            node_id: nid,
            items_node: items,
            shared_ro: false,
            parent_link: (parent_oid, pidx),
        });
    }

    /// Ensures the top stack frame (if shared read-only) is CoW-cloned before mutating it!
    fn ensure_top_mutable(&mut self) {
        // Walk from bottom-most shared frame in stack down to top so parent links stay consistent.
        let mut first_shared = None;
        for (i, f) in self.stack.iter().enumerate() {
            let is_ro = match f {
                C5Frame::Obj { shared_ro, .. } => *shared_ro,
                C5Frame::List { shared_ro, .. } => *shared_ro,
                _ => false,
            };
            if is_ro {
                first_shared = Some(i);
                break;
            }
        }
        let Some(start) = first_shared else { return };
        for i in start..self.stack.len() {
            match self.stack[i] {
                C5Frame::Obj { node_id, parent_link, .. } => {
                    let cloned = self.arena.cow_clone_node::<COUNT>(node_id, self.p);
                    let cloned_oid = self.arena.nodes[cloned as usize].obj;
                    // Relink parent
                    if i > 0 {
                        match &mut self.stack[i - 1] {
                            C5Frame::Obj { obj_id: poid, found_idx, .. } => {
                                self.arena.objs[*poid as usize].props[*found_idx].child = cloned;
                            }
                            C5Frame::List { node_id: pnid, items_node, .. } => {
                                self.arena.nodes[*pnid as usize].arr = cloned;
                                *items_node = cloned;
                            }
                            _ => {}
                        }
                    } else if parent_link.0 != NONE {
                        self.arena.objs[parent_link.0 as usize].props[parent_link.1].child = cloned;
                    }
                    if let C5Frame::Obj { node_id: n, obj_id: o, shared_ro, .. } = &mut self.stack[i] {
                        *n = cloned;
                        *o = cloned_oid;
                        *shared_ro = false;
                    }
                }
                C5Frame::List { node_id, parent_link, .. } => {
                    let cloned = self.arena.cow_clone_node::<COUNT>(node_id, self.p);
                    let cloned_items = self.arena.nodes[cloned as usize].arr;
                    if i > 0 {
                        match &mut self.stack[i - 1] {
                            C5Frame::Obj { obj_id: poid, found_idx, .. } => {
                                self.arena.objs[*poid as usize].props[*found_idx].child = cloned;
                            }
                            C5Frame::List { node_id: pnid, items_node, .. } => {
                                self.arena.nodes[*pnid as usize].arr = cloned;
                                *items_node = cloned;
                            }
                            _ => {}
                        }
                    } else if parent_link.0 != NONE {
                        self.arena.objs[parent_link.0 as usize].props[parent_link.1].child = cloned;
                    }
                    if let C5Frame::List { node_id: n, items_node: it, shared_ro, .. } = &mut self.stack[i] {
                        *n = cloned;
                        *it = cloned_items;
                        *shared_ro = false;
                    }
                }
                _ => {}
            }
        }
    }

    #[inline]
    fn record_scalar(&mut self, bit: u8) {
        // Handle speculative prototype matching frames first!
        if let Some(C5Frame::ProtoNewObj { cur_child_proto, .. }) = self.stack.last() {
            let cnode = self.arena.nodes[*cur_child_proto as usize];
            if cnode.obj == NONE && cnode.arr == NONE && cnode.scalars == bit {
                // Exact scalar match inside new-sibling prototype!
                return;
            }
            // Mismatch: bailout only the verified prefix (pos-1), then insert this key normally!
            let (ks, ke, kesc) = match self.stack.last() {
                Some(C5Frame::ProtoNewObj { .. }) => (0u32, 0u32, false),
                _ => unreachable!(),
            };
            let _ = (ks, ke, kesc);
            // We need the key that just missed: it was `proto_oid.props[pos - 1]`!
            let prev_prop = match self.stack.last_mut() {
                Some(C5Frame::ProtoNewObj { proto_oid, pos, .. }) => {
                    *pos -= 1;
                    self.arena.objs[*proto_oid as usize].props[*pos]
                }
                _ => unreachable!(),
            };
            self.bailout_proto_new_obj();
            // Insert that mismatched key directly with our scalar node!
            if let Some(C5Frame::Obj { obj_id, was_initialized, .. }) = self.stack.last_mut() {
                let child = canon_scalar_node(bit);
                let kb = self.arena.slab.slice(prev_prop.off, prev_prop.len).to_vec();
                let idx = self.arena.objs[*obj_id as usize].insert_new(
                    &mut self.arena.slab,
                    &kb,
                    prev_prop.hash,
                    None,
                    child,
                );
                if !*was_initialized {
                    let obj = &mut self.arena.objs[*obj_id as usize];
                    if idx < 64 {
                        obj.req_mask |= 1u64 << idx;
                    } else {
                        obj.req_wide.push(idx as u32);
                    }
                }
            }
            return;
        }
        if let Some(C5Frame::ProtoNewList { proto_items, saw_item, .. }) = self.stack.last_mut() {
            if self.arena.nodes[*proto_items as usize].scalars == bit {
                *saw_item = true;
                return;
            }
            self.bailout_proto_new_list();
            if let Some(C5Frame::List { items_node, .. }) = self.stack.last() {
                self.arena.nodes[*items_node as usize].add_scalar(bit);
            }
            return;
        }

        // Normal or shared_ro frames
        match self.stack.last() {
            None => {
                self.arena.nodes[self.root_target as usize].add_scalar(bit);
            }
            Some(C5Frame::List { items_node, .. }) => {
                let it = *items_node;
                if self.arena.nodes[it as usize].absorbs_scalar(bit) {
                    return;
                }
                self.ensure_top_mutable();
                if let Some(C5Frame::List { items_node, .. }) = self.stack.last() {
                    let it2 = *items_node;
                    if is_shared(self.arena.nodes[it2 as usize]) {
                        let cloned = self.arena.cow_clone_node::<COUNT>(it2, self.p);
                        if let Some(C5Frame::List { node_id, items_node, .. }) = self.stack.last_mut() {
                            self.arena.nodes[*node_id as usize].arr = cloned;
                            *items_node = cloned;
                        }
                        self.arena.nodes[cloned as usize].add_scalar(bit);
                    } else {
                        self.arena.nodes[it2 as usize].add_scalar(bit);
                    }
                }
            }
            Some(C5Frame::Obj { obj_id, found_idx, .. }) => {
                let (oid, fidx) = (*obj_id, *found_idx);
                if fidx != usize::MAX {
                    let child = self.arena.objs[oid as usize].props[fidx].child;
                    if self.arena.nodes[child as usize].absorbs_scalar(bit) {
                        return;
                    }
                    // Non-absorbed mutation! Ensure top obj is mutable, then CoW child if shared.
                    self.ensure_top_mutable();
                    let oid = match self.stack.last() {
                        Some(C5Frame::Obj { obj_id, .. }) => *obj_id,
                        _ => unreachable!(),
                    };
                    let child = self.arena.objs[oid as usize].props[fidx].child;
                    let target = if is_shared(self.arena.nodes[child as usize]) {
                        let c = self.arena.cow_clone_node::<COUNT>(child, self.p);
                        self.arena.objs[oid as usize].props[fidx].child = c;
                        c
                    } else {
                        child
                    };
                    self.arena.nodes[target as usize].add_scalar(bit);
                } else {
                    // New key on an object -> mutates object! Ensure mutable first.
                    self.ensure_top_mutable();
                    let Some(C5Frame::Obj {
                        obj_id,
                        was_initialized,
                        pending_hash,
                        pending_slot,
                        key_start,
                        key_end,
                        key_escaped,
                        ..
                    }) = self.stack.last()
                    else {
                        unreachable!()
                    };
                    let (oid, wi, ph, ps, ks, ke, kesc) = (
                        *obj_id,
                        *was_initialized,
                        *pending_hash,
                        *pending_slot,
                        *key_start,
                        *key_end,
                        *key_escaped,
                    );
                    if COUNT {
                        self.p.proto_share_hits += 1;
                    }
                    let child = canon_scalar_node(bit);
                    let kb: &[u8] = if kesc {
                        self.arena.esc_buf.as_bytes()
                    } else {
                        &self.text.as_bytes()[ks as usize..ke as usize]
                    };
                    let idx = self.arena.objs[oid as usize].insert_new(
                        &mut self.arena.slab,
                        kb,
                        ph,
                        ps,
                        child,
                    );
                    if !wi {
                        let obj = &mut self.arena.objs[oid as usize];
                        if idx < 64 {
                            obj.req_mask |= 1u64 << idx;
                        } else {
                            obj.req_wide.push(idx as u32);
                        }
                    }
                }
            }
            _ => unreachable!(),
        }
    }

    /// Resolves `(target_node_id, is_read_only_shared, parent_link)` for opening a container.
    /// If we're on a NEW key of a parent object whose `last_proto_child` matches, returns `None`
    /// and pushes a `ProtoNewObj` / `ProtoNewList` frame directly!
    fn open_container_target(&mut self, opening_obj: bool) -> Option<(NodeId, bool, (ObjId, usize))> {
        // Bail out of ProtoNewObj/ProtoNewList if nested container appears inside speculative proto
        if matches!(self.stack.last(), Some(C5Frame::ProtoNewObj { .. })) {
            let prev_prop = match self.stack.last_mut() {
                Some(C5Frame::ProtoNewObj { proto_oid, pos, .. }) => {
                    *pos -= 1;
                    self.arena.objs[*proto_oid as usize].props[*pos]
                }
                _ => unreachable!(),
            };
            self.bailout_proto_new_obj();
            if let Some(C5Frame::Obj { obj_id, was_initialized, .. }) = self.stack.last() {
                let (oid, wi) = (*obj_id, *was_initialized);
                let child = self.arena.alloc_node();
                let kb = self.arena.slab.slice(prev_prop.off, prev_prop.len).to_vec();
                let idx = self.arena.objs[oid as usize].insert_new(
                    &mut self.arena.slab,
                    &kb,
                    prev_prop.hash,
                    None,
                    child,
                );
                if !wi {
                    let obj = &mut self.arena.objs[oid as usize];
                    if idx < 64 {
                        obj.req_mask |= 1u64 << idx;
                    } else {
                        obj.req_wide.push(idx as u32);
                    }
                }
                return Some((child, false, (oid, idx)));
            }
        }
        if matches!(self.stack.last(), Some(C5Frame::ProtoNewList { .. })) {
            self.bailout_proto_new_list();
        }

        match self.stack.last() {
            None => Some((self.root_target, false, (NONE, 0))),
            Some(C5Frame::List { items_node, shared_ro, .. }) => {
                let it = *items_node;
                let ro = *shared_ro || is_shared(self.arena.nodes[it as usize]);
                Some((it, ro, (NONE, 0)))
            }
            Some(C5Frame::Obj {
                obj_id,
                found_idx,
                was_initialized,
                pending_hash,
                pending_slot,
                key_start,
                key_end,
                key_escaped,
                shared_ro,
                ..
            }) => {
                let (oid, fidx, wi, ph, ps, ks, ke, kesc, parent_ro) = (
                    *obj_id,
                    *found_idx,
                    *was_initialized,
                    *pending_hash,
                    *pending_slot,
                    *key_start,
                    *key_end,
                    *key_escaped,
                    *shared_ro,
                );
                if fidx != usize::MAX {
                    let child = self.arena.objs[oid as usize].props[fidx].child;
                    let ro = parent_ro || is_shared(self.arena.nodes[child as usize]);
                    Some((child, ro, (oid, fidx)))
                } else {
                    // NEW sibling key! Ensure parent is mutable first, then try prototype match!
                    if parent_ro {
                        self.ensure_top_mutable();
                    }
                    let oid = match self.stack.last() {
                        Some(C5Frame::Obj { obj_id, .. }) => *obj_id,
                        _ => unreachable!(),
                    };
                    let proto = self.arena.objs[oid as usize].last_proto_child;
                    if proto != NONE && !kesc {
                        if opening_obj {
                            if let Some(poid) = self.arena.is_pure_obj_proto(proto) {
                                self.stack.push(C5Frame::ProtoNewObj {
                                    parent_oid: oid,
                                    proto_node: proto,
                                    proto_oid: poid,
                                    pos: 0,
                                    parent_was_init: wi,
                                    pending_hash: ph,
                                    pending_slot: ps,
                                    key_start: ks,
                                    key_end: ke,
                                    key_escaped: kesc,
                                    cur_child_proto: NONE,
                                });
                                return None;
                            }
                        } else if let Some(pitems) = self.arena.is_pure_scalar_arr_proto(proto) {
                            self.stack.push(C5Frame::ProtoNewList {
                                parent_oid: oid,
                                proto_node: proto,
                                proto_items: pitems,
                                parent_was_init: wi,
                                pending_hash: ph,
                                pending_slot: ps,
                                key_start: ks,
                                key_end: ke,
                                key_escaped: kesc,
                                saw_item: false,
                            });
                            return None;
                        }
                    }
                    // No matching sibling prototype: allocate fresh mutable child node
                    let child = self.arena.alloc_node();
                    let kb: &[u8] = if kesc {
                        self.arena.esc_buf.as_bytes()
                    } else {
                        &self.text.as_bytes()[ks as usize..ke as usize]
                    };
                    let idx = self.arena.objs[oid as usize].insert_new(
                        &mut self.arena.slab,
                        kb,
                        ph,
                        ps,
                        child,
                    );
                    self.arena.objs[oid as usize].last_proto_child = child;
                    if !wi {
                        let obj = &mut self.arena.objs[oid as usize];
                        if idx < 64 {
                            obj.req_mask |= 1u64 << idx;
                        } else {
                            obj.req_wide.push(idx as u32);
                        }
                    }
                    Some((child, false, (oid, idx)))
                }
            }
            _ => unreachable!(),
        }
    }
}

impl<const COUNT: bool> Sink for C5Sink<'_, '_, COUNT> {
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
    fn number(&mut self, s: u32, e: u32, short: bool) -> Result<(), Invalid> {
        let bit = if short {
            BIT_INT
        } else {
            match classify_long_number(&self.text[s as usize..e as usize]) {
                Ok(false) => BIT_INT,
                Ok(true) => BIT_FLOAT,
                Err(()) => return Err(Invalid),
            }
        };
        self.record_scalar(bit);
        Ok(())
    }
    #[inline]
    fn open_list(&mut self) {
        let Some((mut nid, mut ro, plink)) = self.open_container_target(false) else {
            return;
        };
        if self.arena.nodes[nid as usize].arr == NONE {
            if ro {
                self.ensure_top_mutable();
                if is_shared(self.arena.nodes[nid as usize]) {
                    nid = self.arena.cow_clone_node::<COUNT>(nid, self.p);
                    if plink.0 != NONE {
                        let poid = match self.stack.last() {
                            Some(C5Frame::Obj { obj_id, .. }) => *obj_id,
                            _ => plink.0,
                        };
                        self.arena.objs[poid as usize].props[plink.1].child = nid;
                    } else if let Some(C5Frame::List { node_id, items_node, .. }) = self.stack.last_mut() {
                        self.arena.nodes[*node_id as usize].arr = nid;
                        *items_node = nid;
                    }
                }
                ro = false;
            }
            self.arena.ensure_arr(nid);
        }
        let items = self.arena.nodes[nid as usize].arr;
        self.stack.push(C5Frame::List {
            node_id: nid,
            items_node: items,
            shared_ro: ro,
            parent_link: plink,
        });
    }
    #[inline]
    fn item(&mut self, _: &mut (), _: ()) {}
    #[inline]
    fn close_list(&mut self, _: (), len: u32) -> Result<(), Invalid> {
        match self.stack.pop() {
            Some(C5Frame::ProtoNewList {
                parent_oid,
                proto_node,
                parent_was_init,
                pending_hash,
                pending_slot,
                key_start,
                key_end,
                key_escaped,
                saw_item,
                ..
            }) => {
                let child = if saw_item {
                    // Exact match! Share `proto_node` ZERO-ALLOCATION!
                    if COUNT {
                        self.p.proto_share_hits += 1;
                    }
                    mark_shared(&mut self.arena.nodes[proto_node as usize]);
                    proto_node
                } else {
                    // Empty array `[]` != `array<scalar>`: allocate empty array node!
                    let nid = self.arena.alloc_node();
                    self.arena.ensure_arr(nid);
                    nid
                };
                let kb: &[u8] = if key_escaped {
                    self.arena.esc_buf.as_bytes()
                } else {
                    &self.text.as_bytes()[key_start as usize..key_end as usize]
                };
                let idx = self.arena.objs[parent_oid as usize].insert_new(
                    &mut self.arena.slab,
                    kb,
                    pending_hash,
                    pending_slot,
                    child,
                );
                if !parent_was_init {
                    let obj = &mut self.arena.objs[parent_oid as usize];
                    if idx < 64 {
                        obj.req_mask |= 1u64 << idx;
                    } else {
                        obj.req_wide.push(idx as u32);
                    }
                }
                Ok(())
            }
            Some(C5Frame::List { items_node, .. }) => {
                if len as usize >= LONG_LIST && self.arena.node_is_mixed(items_node) {
                    return Err(Invalid);
                }
                Ok(())
            }
            _ => unreachable!(),
        }
    }
    #[inline]
    fn open_object(&mut self) {
        let Some((mut nid, mut ro, plink)) = self.open_container_target(true) else {
            return;
        };
        if self.arena.nodes[nid as usize].obj == NONE {
            if ro {
                self.ensure_top_mutable();
                if is_shared(self.arena.nodes[nid as usize]) {
                    nid = self.arena.cow_clone_node::<COUNT>(nid, self.p);
                    if plink.0 != NONE {
                        let poid = match self.stack.last() {
                            Some(C5Frame::Obj { obj_id, .. }) => *obj_id,
                            _ => plink.0,
                        };
                        self.arena.objs[poid as usize].props[plink.1].child = nid;
                    } else if let Some(C5Frame::List { node_id, items_node, .. }) = self.stack.last_mut() {
                        self.arena.nodes[*node_id as usize].arr = nid;
                        *items_node = nid;
                    }
                }
                ro = false;
            }
            self.arena.ensure_obj(nid);
        }
        let oid = self.arena.nodes[nid as usize].obj;
        let obj = &self.arena.objs[oid as usize];
        let was_initialized = obj.initialized;
        let track_req = was_initialized && obj.has_any_required();
        let has_wide_req = track_req && !obj.req_wide.is_empty();
        self.stack.push(C5Frame::Obj {
            node_id: nid,
            obj_id: oid,
            was_initialized,
            track_req,
            has_wide_req,
            row_mask: 0,
            wide_start: self.arena.wide_hits.len(),
            max_wide_idx: 0,
            member_pos: 0,
            found_idx: usize::MAX,
            pending_hash: 0,
            pending_slot: None,
            key_start: 0,
            key_end: 0,
            key_escaped: false,
            shared_ro: ro,
            parent_link: plink,
        });
    }
    #[inline]
    fn key(&mut self, _: &mut (), s: u32, e: u32, escaped: bool) {
        if COUNT {
            self.p.total_keys += 1;
        }
        // Speculative ProtoNewObj exact key-order match!
        if let Some(C5Frame::ProtoNewObj { proto_oid, pos, cur_child_proto, .. }) = self.stack.last_mut() {
            if !escaped {
                let raw = &self.text.as_bytes()[s as usize..e as usize];
                let pobj = &self.arena.objs[*proto_oid as usize];
                if *pos < pobj.props.len() {
                    let prop = pobj.props[*pos];
                    if self.arena.slab.slice(prop.off, prop.len) == raw {
                        if COUNT {
                            self.p.local_slot_hits += 1;
                        }
                        *cur_child_proto = prop.child;
                        *pos += 1;
                        return;
                    }
                }
            }
            // Key mismatch -> bail out and process this key normally on the newly materialized Obj!
            self.bailout_proto_new_obj();
        }

        let Some(C5Frame::Obj {
            obj_id,
            track_req,
            has_wide_req,
            row_mask,
            max_wide_idx,
            member_pos,
            found_idx,
            pending_hash,
            pending_slot,
            key_start,
            key_end,
            key_escaped,
            ..
        }) = self.stack.last_mut()
        else {
            unreachable!()
        };
        let hint = *member_pos;
        *member_pos = hint + 1;
        *key_start = s;
        *key_end = e;
        *key_escaped = escaped;
        let kb: &[u8] = if escaped {
            self.arena.esc_buf = unescape(&self.text[s as usize..e as usize]);
            self.arena.esc_buf.as_bytes()
        } else {
            &self.text.as_bytes()[s as usize..e as usize]
        };
        let obj = &self.arena.objs[*obj_id as usize];
        match obj.find_or_prepare::<COUNT>(&self.arena.slab, kb, hint, self.p) {
            Ok(idx) => {
                *found_idx = idx;
                if *track_req {
                    if idx < 64 {
                        *row_mask |= 1u64 << idx;
                    } else if *has_wide_req {
                        let wi = idx - 64;
                        if wi > *max_wide_idx {
                            *max_wide_idx = wi;
                        }
                        self.arena.wide_hits.push(idx as u32);
                    }
                }
            }
            Err((h, slot)) => {
                *found_idx = usize::MAX;
                *pending_hash = h;
                *pending_slot = slot;
            }
        }
    }
    #[inline]
    fn member(&mut self, _: &mut (), _: ()) {}
    #[inline]
    fn close_object(&mut self, _: (), _: u32, _: bool) {
        match self.stack.pop() {
            Some(C5Frame::ProtoNewObj {
                parent_oid,
                proto_node,
                proto_oid,
                pos,
                parent_was_init,
                pending_hash,
                pending_slot,
                key_start,
                key_end,
                key_escaped,
                ..
            }) => {
                let proto_len = self.arena.objs[proto_oid as usize].props.len();
                let child = if pos == proto_len {
                    // EXACT FULL MATCH! Share `proto_node` ZERO-ALLOCATION!
                    if COUNT {
                        self.p.proto_share_hits += 1;
                    }
                    mark_shared(&mut self.arena.nodes[proto_node as usize]);
                    proto_node
                } else {
                    // Strict prefix `pos < proto_len`: materialize private node with `0..pos`!
                    if COUNT {
                        self.p.template_bailouts += 1;
                    }
                    let nid = self.arena.alloc_node();
                    let oid = self.arena.ensure_obj(nid);
                    let prefix: Vec<DirectProp> = self.arena.objs[proto_oid as usize].props[..pos].to_vec();
                    for prop in &prefix {
                        mark_shared(&mut self.arena.nodes[prop.child as usize]);
                    }
                    let wide_table = if prefix.len() > WIDE {
                        Some(Box::new(DirectWideTable::from_props(&prefix)))
                    } else {
                        None
                    };
                    let req_mask = if pos >= 64 { u64::MAX } else { (1u64 << pos) - 1 };
                    let obj = &mut self.arena.objs[oid as usize];
                    obj.props = prefix;
                    obj.req_mask = req_mask;
                    obj.wide_table = wide_table;
                    obj.initialized = true;
                    nid
                };
                let kb: &[u8] = if key_escaped {
                    self.arena.esc_buf.as_bytes()
                } else {
                    &self.text.as_bytes()[key_start as usize..key_end as usize]
                };
                let idx = self.arena.objs[parent_oid as usize].insert_new(
                    &mut self.arena.slab,
                    kb,
                    pending_hash,
                    pending_slot,
                    child,
                );
                if !parent_was_init {
                    let obj = &mut self.arena.objs[parent_oid as usize];
                    if idx < 64 {
                        obj.req_mask |= 1u64 << idx;
                    } else {
                        obj.req_wide.push(idx as u32);
                    }
                }
            }
            Some(C5Frame::Obj {
                node_id,
                obj_id,
                was_initialized,
                track_req,
                has_wide_req,
                row_mask,
                wide_start,
                max_wide_idx,
                shared_ro,
                parent_link,
                ..
            }) => {
                if !was_initialized {
                    self.arena.objs[obj_id as usize].initialized = true;
                    return;
                }
                if !track_req {
                    return;
                }
                let mask_evicts = (self.arena.objs[obj_id as usize].req_mask & !row_mask) != 0;
                let wide_hit_count = if has_wide_req {
                    self.arena.wide_hits.len() - wide_start
                } else {
                    0
                };
                let needs_req_update = mask_evicts || has_wide_req;
                if !needs_req_update {
                    return;
                }
                let oid = if shared_ro {
                    // Check if wide_req actually evicts before cloning!
                    let mut wide_evicts = false;
                    if has_wide_req {
                        if wide_hit_count == 0 {
                            wide_evicts = true;
                        } else {
                            let epoch = self.arena.next_epoch(max_wide_idx);
                            for &idx in &self.arena.wide_hits[wide_start..] {
                                self.arena.epoch_stamps[(idx - 64) as usize] = epoch;
                            }
                            let stamps = &self.arena.epoch_stamps;
                            wide_evicts = self.arena.objs[obj_id as usize]
                                .req_wide
                                .iter()
                                .any(|&idx| stamps.get((idx - 64) as usize) != Some(&epoch));
                        }
                    }
                    if !mask_evicts && !wide_evicts {
                        if has_wide_req {
                            self.arena.wide_hits.truncate(wide_start);
                        }
                        return;
                    }
                    // Real required eviction on a shared node: CoW clone now!
                    self.ensure_top_mutable();
                    let cloned = self.arena.cow_clone_node::<COUNT>(node_id, self.p);
                    if let Some(C5Frame::Obj { obj_id: poid, found_idx, .. }) = self.stack.last() {
                        self.arena.objs[*poid as usize].props[*found_idx].child = cloned;
                    } else if let Some(C5Frame::List { node_id: pnid, items_node, .. }) = self.stack.last_mut() {
                        self.arena.nodes[*pnid as usize].arr = cloned;
                        *items_node = cloned;
                    } else if parent_link.0 != NONE {
                        self.arena.objs[parent_link.0 as usize].props[parent_link.1].child = cloned;
                    }
                    self.arena.nodes[cloned as usize].obj
                } else {
                    obj_id
                };
                self.arena.objs[oid as usize].req_mask &= row_mask;
                if has_wide_req {
                    if wide_hit_count == 0 {
                        self.arena.objs[oid as usize].req_wide.clear();
                    } else {
                        let epoch = self.arena.next_epoch(max_wide_idx);
                        for &idx in &self.arena.wide_hits[wide_start..] {
                            self.arena.epoch_stamps[(idx - 64) as usize] = epoch;
                        }
                        let stamps = &self.arena.epoch_stamps;
                        self.arena.objs[oid as usize]
                            .req_wide
                            .retain(|&idx| stamps.get((idx - 64) as usize) == Some(&epoch));
                    }
                    self.arena.wide_hits.truncate(wide_start);
                }
            }
            _ => unreachable!(),
        }
    }
}

fn run_c5_block<const COUNT: bool>(rows: &[String], ndjson: bool, wrap: Option<&str>) -> CtorPrimitives {
    let mut p = CtorPrimitives::default();
    let mut arena = C5Arena::new();
    let wrap_child = wrap.map(|field| {
        let oid = arena.ensure_obj(arena.root);
        let c = arena.alloc_node();
        arena.objs[oid as usize].insert_new(&mut arena.slab, field.as_bytes(), 0, None, c);
        arena.objs[oid as usize].req_mask = 1;
        arena.objs[oid as usize].initialized = true;
        c
    });
    for r in rows {
        if let Some(Some(text)) = prep_row(r, ndjson, wrap) {
            let mut stack = std::mem::take(&mut arena.stack);
            stack.clear();
            let root_target = wrap_child.unwrap_or(arena.root);
            let mut sink = C5Sink::<COUNT> {
                arena: &mut arena,
                p: &mut p,
                text,
                stack,
                root_target,
            };
            let ok = read(text, &mut sink).is_ok();
            arena.stack = sink.stack;
            if ok {
                p.rows_processed += 1;
            }
        }
    }
    p.nodes_allocated = (arena.nodes.len() - FIRST_DYNAMIC_NODE as usize) as u64;
    p.objs_allocated = arena.objs.len() as u64;
    p.distinct_keys = arena.objs.iter().map(|o| o.props.len() as u64).sum();
    p.checksum = p.nodes_allocated ^ (p.objs_allocated << 16) ^ (p.distinct_keys << 32);
    p
}

// ============================================================================
// Public Dispatcher for Isolated Constructor Ladder (1T / 4T, counted / uncounted)
// ============================================================================

#[inline(never)]
pub fn run_isolated_ctor(
    arm: &str,
    rows: &[String],
    ndjson: bool,
    wrap: Option<&str>,
    threads: usize,
    count_primitives: bool,
) -> CtorPrimitives {
    let block_len = rows.len().div_ceil((threads * 4).max(1)).max(1);
    let run_chunk = |chunk: &[String]| -> CtorPrimitives {
        if count_primitives {
            match arm {
                "L0_lex_noop" => run_l0_block::<true>(chunk, ndjson, wrap),
                "L1_lex_key_intern" => run_l1_block::<true>(chunk, ndjson, wrap),
                "L2_s1_in_place" => run_l2_s1_block::<true>(chunk, ndjson, wrap),
                "L4_shipped_rowstates" => run_l4_rowstates_block(chunk, ndjson, wrap),
                "C1_slot_guard" => run_c1_block::<true>(chunk, ndjson, wrap),
                "C2_freq_count" => run_c2_block::<true>(chunk, ndjson, wrap),
                "C3_dedup_skel" => run_c3_block::<true>(chunk, ndjson, wrap),
                "C4_direct_wide" => run_c4_block::<true>(chunk, ndjson, wrap),
                "C5_cow_factored" => run_c5_block::<true>(chunk, ndjson, wrap),
                "C6a_direct_template" => crate::exact_ir::c6_ctor::run_c6a_block::<true>(chunk, ndjson, wrap),
                "C6b_direct_template_cow" => crate::exact_ir::c6_ctor::run_c6b_block::<true>(chunk, ndjson, wrap),
                "C6c_direct_slot" => crate::exact_ir::c6_ctor::run_c6c_block::<true>(chunk, ndjson, wrap),
                other => panic!("unknown ctor arm: {other}"),
            }
        } else {
            match arm {
                "L0_lex_noop" => run_l0_block::<false>(chunk, ndjson, wrap),
                "L1_lex_key_intern" => run_l1_block::<false>(chunk, ndjson, wrap),
                "L2_s1_in_place" => run_l2_s1_block::<false>(chunk, ndjson, wrap),
                "L4_shipped_rowstates" => run_l4_rowstates_block(chunk, ndjson, wrap),
                "C1_slot_guard" => run_c1_block::<false>(chunk, ndjson, wrap),
                "C2_freq_count" => run_c2_block::<false>(chunk, ndjson, wrap),
                "C3_dedup_skel" => run_c3_block::<false>(chunk, ndjson, wrap),
                "C4_direct_wide" => run_c4_block::<false>(chunk, ndjson, wrap),
                "C5_cow_factored" => run_c5_block::<false>(chunk, ndjson, wrap),
                "C6a_direct_template" => crate::exact_ir::c6_ctor::run_c6a_block::<false>(chunk, ndjson, wrap),
                "C6b_direct_template_cow" => crate::exact_ir::c6_ctor::run_c6b_block::<false>(chunk, ndjson, wrap),
                "C6c_direct_slot" => crate::exact_ir::c6_ctor::run_c6c_block::<false>(chunk, ndjson, wrap),
                other => panic!("unknown ctor arm: {other}"),
            }
        }
    };

    crate::phase::rows(|| {
        let mut total = CtorPrimitives::default();
        if threads <= 1 {
            total = run_chunk(rows);
        } else {
            let pool = rayon::ThreadPoolBuilder::new()
                .num_threads(threads)
                .build()
                .expect("build rayon pool");
            let parts: Vec<CtorPrimitives> = pool.install(|| {
                rows.par_chunks(block_len).map(run_chunk).collect()
            });
            for part in parts {
                total.add_assign(&part);
            }
        }
        black_box(total)
    })
}
