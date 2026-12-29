//! Many rows read into one tree, in place: a value adds what it is to the node at its
//! position as the lexer reads it (`tape::read`), so a row makes no tree of its own and
//! nothing is merged but the trees of the blocks of rows that threads read side by side.
//!
//! The tree holds what `SchemaNode` holds after absorbing each row's schema in turn (rows
//! hold no schema keywords, so only objects, lists and scalars): properties in the order
//! first seen, those `required` the ones every object at that position held, `integer`
//! widened to `number`. It does not know the rows apart, so it cannot say how many had
//! distinct schemas (`SchemaInferenceResult::processed_count`): only the callers that want
//! the schema alone read rows this way (`infer_json_schema_only`).
//!
//! DirectSlot stores keys as spans in a block-local byte slab. A repeated
//! property at the expected position needs just a byte comparison. Look up
//! other keys by scanning narrow objects or probing a wide object's table.
//! A scalar child is its type mask. Only containers need a mutable node.
//!
//! What a row's own tree would settle within that row is settled here by noting the last
//! row to put a list and an object at each node:
//! - a row's bare objects (`{}`) come after its lists in the order its strategies are
//!   absorbed, wherever in the row they stood (`SchemaNode::schema_order`);
//! - a long list that puts a list at a node where the row has put an object, or the reverse,
//!   is refused: at least whenever `RowStates` refuses it.
//!
//! Rows that fill the tree with copies of the same few parts are refused too
//! (`Summary::has_copy_explosion`), for speed and memory.

use crate::dag::{kw, Dag, Id, Sym};
use crate::genson_rs::interned::{number_kind, row_text, INTEGER, LONG_LIST};
use crate::tape::{read, unescape, Invalid, Sink};
use rayon::prelude::*;
use rustc_hash::{FxHashSet, FxHasher};
use std::hash::{Hash, Hasher};

type NodeId = u32;
type ObjId = u32;

const NONE: u32 = u32::MAX;
const WIDE: usize = 16;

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
fn fx_hash_bytes(bytes: &[u8]) -> u64 {
    let mut h = FxHasher::default();
    h.write(bytes);
    h.finish()
}

/// All 32 pure-scalar combinations (`0..32`, indexed directly by 5-bit `scalars` mask) are
/// canonical zero-allocation singletons. Dynamic container/mixed nodes start at `32`.
const FIRST_DYNAMIC_NODE: NodeId = 32;

/// The id of the next of `len` things: a tree too large for its ids panics, which inference
/// catches, rather than giving two things the same one.
fn next_id(len: usize) -> u32 {
    u32::try_from(len)
        .ok()
        .filter(|&id| id != NONE)
        .expect("fewer than 2^32 - 1 parts of a summary")
}

struct KeySlab {
    bytes: Vec<u8>,
}

impl KeySlab {
    fn new() -> Self {
        Self {
            bytes: Vec::with_capacity(1024),
        }
    }

    #[inline]
    fn push(&mut self, kb: &[u8]) -> (u32, u32) {
        let span = (next_id(self.bytes.len()), next_id(kb.len()));
        self.bytes.extend_from_slice(kb);
        span
    }

    #[inline]
    fn slice(&self, off: u32, len: u32) -> &[u8] {
        let s = off as usize;
        &self.bytes[s..s + len as usize]
    }

    #[inline]
    fn eq_at(&self, off: u32, len: u32, kb: &[u8]) -> bool {
        if len as usize != kb.len() {
            return false;
        }
        let s = off as usize;
        &self.bytes[s..s + kb.len()] == kb
    }
}

/// A 12-byte property slot. Hash tags live only in the wide table.
#[derive(Clone, Copy)]
struct CompactProp {
    off: u32,
    len: u32,
    child: NodeId,
}

#[inline]
fn full_mask_for_len(n: usize) -> u64 {
    if n >= 64 {
        u64::MAX
    } else if n == 0 {
        0
    } else {
        (1u64 << n) - 1
    }
}

struct TagWideTable {
    /// Compact 8-byte open-addressing slots: `(hash_hi32, prop_idx)`; `NONE` = empty.
    slots: Vec<(u32, u32)>,
    used: usize,
}

impl TagWideTable {
    fn from_props(slab: &KeySlab, props: &[CompactProp]) -> Self {
        let cap = (props.len() * 2).next_power_of_two().max(32);
        let mut t = Self {
            slots: vec![(0, NONE); cap],
            used: 0,
        };
        for (i, p) in props.iter().enumerate() {
            let h = fx_hash_bytes(slab.slice(p.off, p.len));
            t.insert_unique(h, i as u32);
        }
        t
    }

    #[inline]
    fn insert_unique(&mut self, h: u64, idx: u32) {
        let mask = self.slots.len() - 1;
        let tag = (h >> 32) as u32;
        let mut pos = (h as usize) & mask;
        while self.slots[pos].1 != NONE {
            pos = (pos + 1) & mask;
        }
        self.slots[pos] = (tag, idx);
        self.used += 1;
    }

    #[inline]
    fn find_or_slot(
        &self,
        slab: &KeySlab,
        props: &[CompactProp],
        kb: &[u8],
        h: u64,
    ) -> Result<usize, usize> {
        let mask = self.slots.len() - 1;
        let tag = (h >> 32) as u32;
        let home = (h as usize) & mask;
        let (first_tag, first_slot) = self.slots[home];
        // Select the second slot only on a definite collision. An empty
        // home slot ends the probe and a matching tag still needs byte equality.
        let skip = (first_slot != NONE) & (first_tag != tag);
        let mut pos = (home + usize::from(skip)) & mask;
        loop {
            let (st, slot) = self.slots[pos];
            if slot == NONE {
                return Err(pos);
            }
            if st == tag {
                let pr = props[slot as usize];
                if slab.eq_at(pr.off, pr.len, kb) {
                    return Ok(slot as usize);
                }
            }
            pos = (pos + 1) & mask;
        }
    }

    #[inline]
    fn insert_at(
        &mut self,
        slab: &KeySlab,
        props: &[CompactProp],
        slot_pos: usize,
        h: u64,
        idx: u32,
    ) {
        self.slots[slot_pos] = ((h >> 32) as u32, idx);
        self.used += 1;
        if self.used * 10 >= self.slots.len() * 7 {
            self.rehash(slab, props);
        }
    }

    #[cold]
    fn rehash(&mut self, slab: &KeySlab, props: &[CompactProp]) {
        *self = Self::from_props(slab, props);
    }
}

/// Tentative `ORD_ARR_OBJ` when a bare `{}` and an array are both first seen on the same node
/// in the SAME row (`RowStates::schema_order` places non-bare `List` before bare `Object({})`,
/// unless the object gains a property later in that same row).
const ORD_ARR_OBJ_BARE_SAME_ROW: u8 = 5;

struct Object {
    props: Vec<CompactProp>,
    // Required slots in the first 64 properties, then indices beyond that.
    // Initialise from the first occurrence and intersect on each close and merge.
    req_mask: u64,
    req_wide: Vec<u32>,
    wide_table: Option<Box<TagWideTable>>,
    initialized: bool,
    wide_miss_streak: u8,
    wide_probe_tick: u8,
    first_row: u32,
}

impl Object {
    #[inline]
    fn new() -> Self {
        Self {
            props: Vec::new(),
            req_mask: 0,
            req_wide: Vec::new(),
            wide_table: None,
            initialized: false,
            wide_miss_streak: 0,
            wide_probe_tick: 0,
            first_row: u32::MAX,
        }
    }

    #[inline]
    fn has_any_required(&self) -> bool {
        self.req_mask != 0 || !self.req_wide.is_empty()
    }

    #[inline]
    fn find_miss(
        &self,
        slab: &KeySlab,
        kb: &[u8],
        skip_hint: usize,
    ) -> Result<usize, (u64, Option<usize>)> {
        if let Some(wt) = &self.wide_table {
            let h = fx_hash_bytes(kb);
            return match wt.find_or_slot(slab, &self.props, kb, h) {
                Ok(idx) => Ok(idx),
                Err(slot_pos) => Err((h, Some(slot_pos))),
            };
        }
        for (i, pr) in self.props.iter().enumerate() {
            if i != skip_hint && slab.eq_at(pr.off, pr.len, kb) {
                return Ok(i);
            }
        }
        Err((0, None))
    }

    #[inline]
    fn insert_new(
        &mut self,
        slab: &mut KeySlab,
        kb: &[u8],
        h: u64,
        slot_pos: Option<usize>,
        child: NodeId,
    ) -> usize {
        let idx = next_id(self.props.len());
        let (off, len) = slab.push(kb);
        self.props.push(CompactProp { off, len, child });
        if let Some(wt) = &mut self.wide_table {
            // Copying a subtree skips lookup, so there is no cached slot.
            let (hash, slot) = match slot_pos {
                Some(slot) => (h, slot),
                None => {
                    let hash = fx_hash_bytes(kb);
                    let slot = wt
                        .find_or_slot(slab, &self.props, kb, hash)
                        .expect_err("new property in a copied object");
                    (hash, slot)
                }
            };
            wt.insert_at(slab, &self.props, slot, hash, idx);
        } else if self.props.len() > WIDE {
            self.wide_table = Some(Box::new(TagWideTable::from_props(slab, &self.props)));
        }
        idx as usize
    }
}

/// Dynamic container/mixed node for `Summary`, adding O(1) same-row object/list
/// stamps for exact `LONG_LIST` mixed detection without subtree walks.
/// Pure-scalar leaves (`0..FIRST_DYNAMIC_NODE`) remain zero-allocation canonical singletons.
#[derive(Clone, Copy, Debug)]
struct Node {
    scalars: u8,
    ord: u8,
    obj: ObjId,
    arr: NodeId,
    object_row: u32,
    list_row: u32,
}

impl Node {
    #[inline]
    const fn from_scalars(scalars: u8) -> Self {
        Self {
            scalars,
            ord: ORD_NONE,
            obj: NONE,
            arr: NONE,
            object_row: 0,
            list_row: 0,
        }
    }

    #[inline]
    fn record_obj(&mut self) {
        self.ord = match self.ord {
            ORD_NONE => ORD_OBJ,
            ORD_ARR => ORD_ARR_OBJ,
            other => other,
        };
    }

    #[inline]
    fn record_arr(&mut self) {
        self.ord = match self.ord {
            ORD_NONE => ORD_ARR,
            ORD_OBJ => ORD_OBJ_ARR,
            other => other,
        };
    }
}

/// Start looking for repeated subtrees at 4096 equivalent nodes.
const GUARD_SMALL_EQUIV: usize = 4096;
const GUARD_COPIES: usize = 8;

/// Stack-resident open object frame for `Reading` (zero heap `Vec` push/pop).
struct OpenObject {
    read_key: ReadKey,
    node_id: NodeId,
    obj_id: ObjId,
    member_pos: u32,
    wide_start: u32,
    max_wide_idx: u32,
    req_need: u8,
    flags: u8,
    row_mask: u64,
}

const OF_WAS_INIT: u8 = 1 << 0;
const OF_TRACK_REQ: u8 = 1 << 1;
const OF_HAS_WIDE_REQ: u8 = 1 << 2;
const OF_IN_ORDER: u8 = 1 << 3;
const OF_HAD_SLOT_HIT: u8 = 1 << 5;
// A narrow object can skip intersection if the in-order prefix covers
// its last required slot. A gap or new key invalidates that prefix.
const OF_CLOSE_FAST_SKIP: u8 = 1 << 6;

/// Stack-resident open list frame for `Reading`.
struct OpenList {
    parent_node: NodeId,
    mixed: u32,
}

const TARGET_PROP: u8 = 0;
const TARGET_LIST: u8 = 1;
const TARGET_ROOT: u8 = 2;

pub(crate) struct Summary {
    slab: KeySlab,
    nodes: Vec<Node>,
    objs: Vec<Object>,
    root: NodeId,
    equiv_nodes: usize,
    looked_at_equiv: usize,
    looked_at_node: usize,
    // One-based in a block. Zero on empty blocks and while merging.
    cur_row_id: u32,
    epoch: u32,
    epoch_stamps: Vec<u32>,
    wide_hits: Vec<u32>,
    esc_buf: String,
}

impl Summary {
    fn new() -> Self {
        let mut nodes = Vec::with_capacity(64);
        for mask in 0..FIRST_DYNAMIC_NODE {
            nodes.push(Node::from_scalars(mask as u8));
        }
        let root = FIRST_DYNAMIC_NODE;
        nodes.push(Node::from_scalars(0));
        Self {
            slab: KeySlab::new(),
            nodes,
            objs: Vec::with_capacity(32),
            root,
            equiv_nodes: 1,
            looked_at_equiv: 0,
            looked_at_node: FIRST_DYNAMIC_NODE as usize,
            cur_row_id: 0,
            epoch: 0,
            epoch_stamps: Vec::new(),
            wide_hits: Vec::new(),
            esc_buf: String::new(),
        }
    }

    #[inline]
    fn alloc_node_with_scalars(&mut self, scalars: u8) -> NodeId {
        let id = next_id(self.nodes.len());
        self.nodes.push(Node::from_scalars(scalars));
        self.equiv_nodes += 1;
        id
    }

    #[inline(always)]
    fn ensure_obj(&mut self, nid: NodeId) -> ObjId {
        let cur = self.nodes[nid as usize].obj;
        if cur != NONE {
            return cur;
        }
        self.alloc_obj_at(nid)
    }

    #[cold]
    fn alloc_obj_at(&mut self, nid: NodeId) -> ObjId {
        let oid = next_id(self.objs.len());
        let mut obj = Object::new();
        obj.first_row = self.cur_row_id;
        self.objs.push(obj);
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
        self.nodes[nid as usize].arr = 0;
        let obj_id = self.nodes[nid as usize].obj;
        if self.cur_row_id != 0
            && obj_id != NONE
            && self.nodes[nid as usize].ord == ORD_OBJ
            && self.objs[obj_id as usize].props.is_empty()
            && self.objs[obj_id as usize].first_row == self.cur_row_id
        {
            self.nodes[nid as usize].ord = ORD_ARR_OBJ_BARE_SAME_ROW;
        } else {
            self.nodes[nid as usize].record_arr();
        }
        0
    }

    #[inline]
    fn on_first_prop_inserted(&mut self, nid: NodeId, oid: ObjId) {
        if self.cur_row_id != 0 && self.nodes[nid as usize].ord == ORD_ARR_OBJ_BARE_SAME_ROW {
            self.nodes[nid as usize].ord = if self.objs[oid as usize].first_row == self.cur_row_id {
                ORD_OBJ_ARR
            } else {
                ORD_ARR_OBJ
            };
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

    /// At each doubling, hash newly added containers in reverse order.
    /// Scalar leaves count towards the threshold but have no node of their own.
    /// Hash collisions can only send the call to the usual inference path.
    #[inline]
    fn has_copy_explosion(&mut self) -> bool {
        if self.equiv_nodes < GUARD_SMALL_EQUIV.max(self.looked_at_equiv.saturating_mul(2)) {
            return false;
        }
        self.check_copy_explosion_cold()
    }

    #[cold]
    fn check_copy_explosion_cold(&mut self) -> bool {
        let from = self.looked_at_node;
        let end = self.nodes.len();
        self.looked_at_equiv = self.equiv_nodes;
        self.looked_at_node = end;
        if end <= from {
            return false;
        }
        let n_added = end - from;
        let mut shapes = vec![0u64; n_added];
        let mut distinct: FxHashSet<u64> = FxHashSet::default();
        let mut total_equiv = 0usize;
        let mut distinct_size = 0usize;
        let mut inside_dyn = 0usize;

        for at in (0..n_added).rev() {
            let nid = from + at;
            let node = self.nodes[nid];
            let mut h = FxHasher::default();
            node.scalars.hash(&mut h);
            node.ord.hash(&mut h);
            let mut parts = 0usize;
            let mut self_equiv = 1usize;

            if node.arr != NONE {
                parts += 1;
                let arr = node.arr as usize;
                if node.arr < FIRST_DYNAMIC_NODE {
                    self_equiv += 1;
                    (1u8, node.arr).hash(&mut h);
                } else if arr >= from && arr < end {
                    inside_dyn += 1;
                    (2u8, shapes[arr - from]).hash(&mut h);
                } else {
                    (3u8, node.arr).hash(&mut h);
                }
            }
            if node.obj != NONE {
                let obj = &self.objs[node.obj as usize];
                for pr in &obj.props {
                    parts += 1;
                    self.slab.slice(pr.off, pr.len).hash(&mut h);
                    let ch = pr.child as usize;
                    if pr.child < FIRST_DYNAMIC_NODE {
                        self_equiv += 1;
                        (4u8, pr.child).hash(&mut h);
                    } else if ch >= from && ch < end {
                        inside_dyn += 1;
                        (5u8, shapes[ch - from]).hash(&mut h);
                    } else {
                        (6u8, pr.child).hash(&mut h);
                    }
                }
            }
            total_equiv += self_equiv;
            let sig = h.finish();
            shapes[at] = sig;
            if distinct.insert(sig) {
                distinct_size += 1 + parts;
            }
        }
        let outside_roots = n_added.saturating_sub(inside_dyn);
        distinct_size += outside_roots;
        total_equiv > distinct_size * GUARD_COPIES
    }

    /// Read a single row into the root or the child of a root wrapper.
    fn ingest_row_text(&mut self, text: &str, target_node: NodeId) -> Result<(), Invalid> {
        self.cur_row_id = self.cur_row_id.checked_add(1).ok_or(Invalid)?;
        self.wide_hits.clear();
        let mut sink = Reading {
            arena: self,
            text,
            mixed: 0,
            bailed: false,
            target_child: target_node,
            target_kind: TARGET_ROOT,
            parent_id: target_node,
            prop_idx: 0,
            pending_node_id: 0,
            pending_obj_id: 0,
            pending_was_init: false,
            pending_hash: 0,
            pending_slot: None,
            pending_key_start: 0,
            pending_key_end: 0,
            pending_key_escaped: false,
        };
        let res = read(text, &mut sink);
        if sink.bailed {
            return Err(Invalid);
        }
        res
    }
}

struct Reading<'a, 't> {
    arena: &'a mut Summary,
    text: &'t str,
    mixed: u32,
    // Numbers and close_list can stop the lexer early. Once the copy
    // guard trips, discard pending insertions and reject even a strings-only
    // row when read() returns. The summary is never emitted after bailout.
    bailed: bool,
    // The parent slot to update when the child gains a new type.
    target_child: NodeId,
    target_kind: u8,
    parent_id: u32,
    prop_idx: u32,
    // Cold pending new-property state (only written on key miss -> Err)
    pending_node_id: NodeId,
    pending_obj_id: ObjId,
    pending_was_init: bool,
    pending_hash: u64,
    pending_slot: Option<usize>,
    pending_key_start: u32,
    pending_key_end: u32,
    pending_key_escaped: bool,
}

impl Reading<'_, '_> {
    #[cold]
    fn write_back_scalar(&mut self, next: NodeId) {
        self.target_child = next;
        match self.target_kind {
            TARGET_PROP => {
                self.arena.objs[self.parent_id as usize].props[self.prop_idx as usize].child = next;
            }
            TARGET_LIST => {
                self.arena.nodes[self.parent_id as usize].arr = next;
            }
            _ => {
                self.arena.nodes[self.parent_id as usize].scalars |= next as u8;
            }
        }
    }

    #[cold]
    fn insert_pending(&mut self, child: NodeId) {
        let kb: &[u8] = if self.pending_key_escaped {
            self.arena.esc_buf.as_bytes()
        } else {
            &self.text.as_bytes()[self.pending_key_start as usize..self.pending_key_end as usize]
        };
        let oid = self.pending_obj_id;
        let idx = self.arena.objs[oid as usize].insert_new(
            &mut self.arena.slab,
            kb,
            self.pending_hash,
            self.pending_slot,
            child,
        );
        if idx == 0 {
            self.arena.on_first_prop_inserted(self.pending_node_id, oid);
        }
        if !self.pending_was_init {
            let obj = &mut self.arena.objs[oid as usize];
            if idx < 64 {
                obj.req_mask |= 1u64 << idx;
            } else {
                obj.req_wide.push(idx as u32);
            }
        }
        if self.arena.has_copy_explosion() {
            self.bailed = true;
            self.target_child = FIRST_DYNAMIC_NODE - 1;
        }
    }

    #[inline]
    fn record_scalar(&mut self, bit: u8) {
        let child = self.target_child;
        if child < FIRST_DYNAMIC_NODE {
            let next = child | (bit as NodeId);
            if next != child {
                self.write_back_scalar(next);
            }
            return;
        }
        if child != NONE {
            let node = &mut self.arena.nodes[child as usize];
            if (node.scalars & bit) == 0 {
                node.scalars |= bit;
            }
            return;
        }
        if !self.bailed {
            self.arena.equiv_nodes += 1;
            self.insert_pending(bit as NodeId);
        }
    }

    #[inline(always)]
    fn target_dynamic_node(&mut self) -> NodeId {
        let child = self.target_child;
        if child >= FIRST_DYNAMIC_NODE && child != NONE {
            return child;
        }
        self.target_dynamic_node_slow(child)
    }

    #[cold]
    fn target_dynamic_node_slow(&mut self, child: NodeId) -> NodeId {
        if self.bailed {
            self.target_child = FIRST_DYNAMIC_NODE - 1;
            return self.arena.root;
        }
        if child < FIRST_DYNAMIC_NODE {
            let dyn_id = self.arena.alloc_node_with_scalars(child as u8);
            self.target_child = dyn_id;
            if self.target_kind == TARGET_PROP {
                self.arena.objs[self.parent_id as usize].props[self.prop_idx as usize].child =
                    dyn_id;
            } else {
                self.arena.nodes[self.parent_id as usize].arr = dyn_id;
            }
            return dyn_id;
        }
        let id = self.arena.alloc_node_with_scalars(0);
        self.insert_pending(id);
        if self.bailed {
            return self.arena.root;
        }
        self.target_child = id;
        id
    }

    #[cold]
    fn key_miss(
        &mut self,
        o: &mut OpenObject,
        hint: usize,
        s: u32,
        e: u32,
        escaped: bool,
        probed: bool,
    ) {
        if self.bailed {
            self.target_child = FIRST_DYNAMIC_NODE - 1;
            return;
        }
        let kb: &[u8] = if escaped {
            self.arena.esc_buf = unescape(&self.text[s as usize..e as usize]);
            self.arena.esc_buf.as_bytes()
        } else {
            &self.text.as_bytes()[s as usize..e as usize]
        };
        let obj = &self.arena.objs[o.obj_id as usize];
        let skip_hint = if probed { hint } else { usize::MAX };
        if obj.wide_table.is_some() {
            o.read_key = general_key;
        }
        match obj.find_miss(&self.arena.slab, kb, skip_hint) {
            Ok(idx) => {
                self.target_child = obj.props[idx].child;
                self.target_kind = TARGET_PROP;
                self.parent_id = o.obj_id;
                self.prop_idx = idx as u32;
                if (o.flags & OF_TRACK_REQ) != 0 {
                    if (o.flags & OF_IN_ORDER) != 0 {
                        if idx == hint && hint < 64 {
                            return;
                        }
                        o.flags &= !(OF_IN_ORDER | OF_CLOSE_FAST_SKIP);
                        o.row_mask = full_mask_for_len(hint);
                    }
                    if idx < 64 {
                        o.row_mask |= 1u64 << idx;
                    } else if (o.flags & OF_HAS_WIDE_REQ) != 0 {
                        let wi = (idx - 64) as u32;
                        if wi > o.max_wide_idx {
                            o.max_wide_idx = wi;
                        }
                        self.arena.wide_hits.push(idx as u32);
                    }
                }
                o.member_pos = (idx + 1) as u32;
            }
            Err((h, slot)) => {
                self.target_child = NONE;
                self.pending_node_id = o.node_id;
                self.pending_obj_id = o.obj_id;
                self.pending_was_init = (o.flags & OF_WAS_INIT) != 0;
                self.pending_hash = h;
                self.pending_slot = slot;
                self.pending_key_start = s;
                self.pending_key_end = e;
                self.pending_key_escaped = escaped;
                if (o.flags & OF_IN_ORDER) != 0 {
                    o.flags &= !(OF_IN_ORDER | OF_CLOSE_FAST_SKIP);
                    o.row_mask = full_mask_for_len(hint);
                }
            }
        }
    }

    #[cold]
    fn close_object_cold(&mut self, o: OpenObject) {
        let obj = &mut self.arena.objs[o.obj_id as usize];
        if (o.flags & OF_WAS_INIT) == 0 {
            obj.initialized = true;
            return;
        }
        if obj.wide_table.is_some() {
            if (o.flags & OF_HAD_SLOT_HIT) != 0 {
                obj.wide_miss_streak = 0;
            } else if o.member_pos > 0 && obj.wide_miss_streak < 4 {
                obj.wide_miss_streak += 1;
            }
        }
        if (o.flags & OF_TRACK_REQ) == 0 {
            return;
        }
        let mask = if (o.flags & OF_IN_ORDER) != 0 {
            full_mask_for_len(o.member_pos as usize)
        } else {
            o.row_mask
        };
        if (obj.req_mask & !mask) != 0 {
            obj.req_mask &= mask;
        }
        if (o.flags & OF_HAS_WIDE_REQ) != 0 {
            let ws = o.wide_start as usize;
            let hit_count = self.arena.wide_hits.len() - ws;
            if hit_count == 0 {
                obj.req_wide.clear();
            } else {
                let epoch = self.arena.next_epoch(o.max_wide_idx as usize);
                for &idx in &self.arena.wide_hits[ws..] {
                    self.arena.epoch_stamps[(idx - 64) as usize] = epoch;
                }
                let stamps = &self.arena.epoch_stamps;
                self.arena.objs[o.obj_id as usize]
                    .req_wide
                    .retain(|&idx| stamps.get((idx - 64) as usize) == Some(&epoch));
            }
            self.arena.wide_hits.truncate(ws);
        }
    }
}

// The frame selects the lookup policy at object entry. Wide misses
// transition to general lookup for the rest of that occurrence.
type ReadKey = fn(&mut Reading<'_, '_>, &mut OpenObject, usize, u32, u32, bool);

fn general_key(
    reader: &mut Reading<'_, '_>,
    o: &mut OpenObject,
    hint: usize,
    s: u32,
    e: u32,
    escaped: bool,
) {
    reader.key_miss(o, hint, s, e, escaped, false);
}

fn positional_key(
    reader: &mut Reading<'_, '_>,
    o: &mut OpenObject,
    hint: usize,
    s: u32,
    e: u32,
    escaped: bool,
) {
    if !escaped {
        let obj = &reader.arena.objs[o.obj_id as usize];
        if hint < obj.props.len() {
            let pr = obj.props[hint];
            let raw = &reader.text.as_bytes()[s as usize..e as usize];
            if reader.arena.slab.eq_at(pr.off, pr.len, raw) {
                reader.target_child = pr.child;
                reader.target_kind = TARGET_PROP;
                reader.parent_id = o.obj_id;
                reader.prop_idx = hint as u32;
                o.flags |= OF_HAD_SLOT_HIT;
                if (o.flags & (OF_IN_ORDER | OF_TRACK_REQ)) == OF_TRACK_REQ {
                    if hint < 64 {
                        o.row_mask |= 1u64 << hint;
                    } else if (o.flags & OF_HAS_WIDE_REQ) != 0 {
                        let wi = (hint - 64) as u32;
                        if wi > o.max_wide_idx {
                            o.max_wide_idx = wi;
                        }
                        reader.arena.wide_hits.push(hint as u32);
                    }
                }
                return;
            }
        }
    }
    reader.key_miss(o, hint, s, e, escaped, !escaped);
}

impl Sink for Reading<'_, '_> {
    const TABLE_WHITESPACE: bool = true;
    const WORD_DIGITS: bool = true;
    type Value = ();
    type List = OpenList;
    type Object = OpenObject;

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
        if self.bailed {
            return Err(Invalid);
        }
        let bit = if short {
            BIT_INT
        } else {
            match number_kind(&self.text[s as usize..e as usize]) {
                Ok(INTEGER) => BIT_INT,
                Ok(_) => BIT_FLOAT,
                Err(_) => return Err(Invalid),
            }
        };
        self.record_scalar(bit);
        Ok(())
    }
    #[inline]
    fn bounded_number(&mut self, _: u32, _: u32, integer: bool) -> Result<(), Invalid> {
        if self.bailed {
            return Err(Invalid);
        }
        // Without an exponent, a 300-byte fraction has magnitude below
        // 10^300. It always passes number_kind's strict 10^308 bound.
        self.record_scalar(if integer { BIT_INT } else { BIT_FLOAT });
        Ok(())
    }
    #[inline]
    fn open_list(&mut self) -> OpenList {
        let nid = self.target_dynamic_node();
        let saved_mixed = self.mixed;
        let row = self.arena.cur_row_id;
        {
            let n = &mut self.arena.nodes[nid as usize];
            n.list_row = row;
            self.mixed += u32::from(n.object_row == row);
        }
        let items = self.arena.ensure_arr(nid);
        self.target_child = items;
        self.target_kind = TARGET_LIST;
        self.parent_id = nid;
        OpenList {
            parent_node: nid,
            mixed: saved_mixed,
        }
    }
    #[inline]
    fn item(&mut self, list: &mut OpenList, _: ()) {
        self.target_child = self.arena.nodes[list.parent_node as usize].arr;
        self.target_kind = TARGET_LIST;
        self.parent_id = list.parent_node;
    }
    #[inline]
    fn close_list(&mut self, list: OpenList, len: u32) -> Result<(), Invalid> {
        if self.bailed || (len as usize >= LONG_LIST && self.mixed != list.mixed) {
            return Err(Invalid);
        }
        Ok(())
    }
    #[inline]
    fn open_object(&mut self) -> OpenObject {
        let nid = self.target_dynamic_node();
        let oid = self.arena.ensure_obj(nid);
        let row = self.arena.cur_row_id;
        {
            let n = &mut self.arena.nodes[nid as usize];
            n.object_row = row;
            self.mixed += u32::from(n.list_row == row);
        }
        let obj = &mut self.arena.objs[oid as usize];
        let mut flags = 0u8;
        let mut read_key: ReadKey = general_key;
        let mut req_need = 0u8;
        let mut wide_start = 0u32;
        if obj.initialized {
            flags |= OF_WAS_INIT;
            let has_wide_req = !obj.req_wide.is_empty();
            let rm = obj.req_mask;
            if rm != 0 || has_wide_req {
                flags |= OF_TRACK_REQ;
                if has_wide_req {
                    flags |= OF_HAS_WIDE_REQ;
                    wide_start = self.arena.wide_hits.len() as u32;
                } else {
                    flags |= OF_IN_ORDER;
                    req_need = (64 - rm.leading_zeros()) as u8;
                }
            }
            if obj.wide_table.is_some() {
                let tick = obj.wide_probe_tick;
                obj.wide_probe_tick = tick.wrapping_add(1);
                if obj.wide_miss_streak < 4 || (tick & 31) == 0 {
                    read_key = positional_key;
                }
            } else {
                read_key = positional_key;
                if !has_wide_req {
                    flags |= OF_CLOSE_FAST_SKIP;
                }
            }
        }
        OpenObject {
            read_key,
            node_id: nid,
            obj_id: oid,
            member_pos: 0,
            wide_start,
            max_wide_idx: 0,
            req_need,
            flags,
            row_mask: 0,
        }
    }
    #[inline]
    fn key(&mut self, o: &mut OpenObject, s: u32, e: u32, escaped: bool) {
        let hint = o.member_pos as usize;
        o.member_pos = (hint + 1) as u32;
        (o.read_key)(self, o, hint, s, e, escaped);
    }
    #[inline]
    fn member(&mut self, _: &mut OpenObject, _: ()) {}
    #[inline(always)]
    fn close_object(&mut self, o: OpenObject, _: u32, _: bool) {
        if (o.flags & OF_CLOSE_FAST_SKIP) != 0 && o.member_pos >= o.req_need as u32 {
            return;
        }
        self.close_object_cold(o);
    }
}

/// Build a 32-entry lookup table of DAG `Id`s for every 5-bit pure-scalar combination (`0..32`).
fn build_scalar_dag_cache(dag: &mut Dag) -> [Id; 32] {
    let mut cache = [0u32; 32];
    for mask in 0u8..32 {
        cache[mask as usize] = emit_scalars_to_dag(mask, false, dag);
    }
    cache
}

/// Emit collapsed scalar schema (plus optional bare empty object `{"type": "object"}`)
/// in exact alphabetical order matching `SchemaNode::to_dag`.
#[inline]
fn emit_scalars_to_dag(scalars: u8, include_bare_obj: bool, dag: &mut Dag) -> Id {
    let mut syms = [0 as Sym; 6];
    let mut n = 0usize;
    if (scalars & BIT_BOOL) != 0 {
        syms[n] = kw::BOOLEAN;
        n += 1;
    }
    if (scalars & BIT_INT) != 0 && (scalars & BIT_FLOAT) == 0 {
        syms[n] = kw::INTEGER;
        n += 1;
    }
    if (scalars & BIT_NULL) != 0 {
        syms[n] = kw::NULL;
        n += 1;
    }
    if (scalars & BIT_FLOAT) != 0 {
        syms[n] = kw::NUMBER;
        n += 1;
    }
    if include_bare_obj {
        syms[n] = kw::OBJECT;
        n += 1;
    }
    if (scalars & BIT_STR) != 0 {
        syms[n] = kw::STRING;
        n += 1;
    }
    match n {
        0 => dag.object(&[]),
        1 => dag.typed(syms[0]),
        _ => {
            let mut ids = [0 as Id; 6];
            for i in 0..n {
                ids[i] = dag.string(syms[i]);
            }
            let arr = dag.array(&ids[..n]);
            dag.object(&[(kw::TYPE, arr)])
        }
    }
}

const DAG_KEY_CACHE_BITS: usize = 11; // 2048 slots (~24 KB, 1 alloc per to_dag)
const DAG_KEY_CACHE_LEN: usize = 1 << DAG_KEY_CACHE_BITS;
const DAG_KEY_CACHE_MASK: usize = DAG_KEY_CACHE_LEN - 1;

#[derive(Clone, Copy)]
struct DagKeySlot {
    off: u32,
    len: u32,
    sym: Sym,
}

#[inline]
fn dag_cache_idx(kb: &[u8]) -> usize {
    let h = fx_hash_bytes(kb);
    ((h ^ (h >> 21)) as usize) & DAG_KEY_CACHE_MASK
}

impl Summary {
    #[inline]
    fn intern_dag_key(&self, off: u32, len: u32, dag: &mut Dag, cache: &mut [DagKeySlot]) -> Sym {
        let kb = self.slab.slice(off, len);
        let idx = dag_cache_idx(kb);
        let slot = &mut cache[idx];
        if slot.len == len && self.slab.slice(slot.off, len) == kb {
            return slot.sym;
        }
        let key_str = std::str::from_utf8(kb).expect("valid UTF-8 key");
        let sym = dag.sym(key_str);
        *slot = DagKeySlot { off, len, sym };
        sym
    }

    /// Consume each block as it is merged. Only the final summary survives
    /// until schema emission. Even small blocks can collectively exceed the guard.
    pub(crate) fn of_rows<S: AsRef<str> + Sync>(
        rows: &[S],
        ndjson: bool,
        wrap_root: Option<&str>,
    ) -> Option<Self> {
        let threads = rayon::current_num_threads();
        if threads == 1 {
            return crate::phase::rows(|| Self::ingest_block(rows, ndjson, wrap_root))
                .filter(|block| block.cur_row_id != 0);
        }
        let block_len = rows.len().div_ceil(threads * 4).max(1);
        let blocks = crate::phase::rows(|| {
            rows.par_chunks(block_len)
                .map(|rows| Self::ingest_block(rows, ndjson, wrap_root))
                .collect::<Option<Vec<_>>>()
        })?;
        crate::phase::merge(|| {
            let mut blocks = blocks.into_iter().filter(|block| block.cur_row_id != 0);
            let mut merged = blocks.next()?;
            merged.cur_row_id = 0;
            for block in blocks {
                merged.root = merged.merge_node(merged.root, &block, block.root);
                if merged.has_copy_explosion() {
                    return None;
                }
            }
            Some(merged)
        })
    }

    fn ingest_block<S: AsRef<str>>(rows: &[S], ndjson: bool, wrap: Option<&str>) -> Option<Self> {
        let mut arena = Summary::new();
        let wrap_child = wrap.map(|field| {
            let oid = arena.ensure_obj(arena.root);
            let c = arena.alloc_node_with_scalars(0);
            arena.objs[oid as usize].insert_new(&mut arena.slab, field.as_bytes(), 0, None, c);
            arena.objs[oid as usize].req_mask = 1;
            arena.objs[oid as usize].initialized = true;
            c
        });
        let target = wrap_child.unwrap_or(arena.root);
        for r in rows {
            let text = match row_text(r.as_ref(), ndjson, wrap).ok()? {
                Some(t) => t,
                None => continue,
            };
            if text.len() >= u32::MAX as usize {
                return None;
            }
            arena.ingest_row_text(text, target).ok()?;
            if arena.has_copy_explosion() {
                return None;
            }
        }
        Some(arena)
    }

    /// Deep-clone a subtree from `src` into `self` when `self` did not yet have this branch.
    fn clone_subtree(&mut self, src: &Summary, sid: NodeId) -> NodeId {
        if sid < FIRST_DYNAMIC_NODE {
            return sid;
        }
        let sn = src.nodes[sid as usize];
        let dst = self.alloc_node_with_scalars(sn.scalars);
        self.nodes[dst as usize].ord = sn.ord;
        if sn.obj != NONE {
            let src_oid = sn.obj;
            let dst_oid = self.ensure_obj(dst);
            self.copy_object(dst_oid, src, &src.objs[src_oid as usize]);
        }
        if sn.arr != NONE {
            let cloned_items = self.clone_subtree(src, sn.arr);
            if cloned_items < FIRST_DYNAMIC_NODE {
                self.equiv_nodes += 1;
            }
            self.nodes[dst as usize].arr = cloned_items;
        }
        dst
    }

    fn merge_node(&mut self, dst: NodeId, src: &Summary, sid: NodeId) -> NodeId {
        if sid < FIRST_DYNAMIC_NODE {
            if dst < FIRST_DYNAMIC_NODE {
                return dst | sid;
            }
            self.nodes[dst as usize].scalars |= sid as u8;
            return dst;
        }
        let dst = if dst < FIRST_DYNAMIC_NODE {
            self.alloc_node_with_scalars(dst as u8)
        } else {
            dst
        };
        let sn = src.nodes[sid as usize];
        self.nodes[dst as usize].scalars |= sn.scalars;
        let list_first = matches!(sn.ord, ORD_ARR_OBJ | ORD_ARR_OBJ_BARE_SAME_ROW);
        if list_first {
            self.merge_arr_into_node(dst, src, sn.arr);
        }
        if sn.obj != NONE {
            self.merge_obj_into_node(dst, src, sn.obj);
        }
        if !list_first && sn.arr != NONE {
            self.merge_arr_into_node(dst, src, sn.arr);
        }
        dst
    }

    fn merge_arr_into_node(&mut self, dst: NodeId, src: &Summary, src_items: NodeId) {
        let dst_items = self.ensure_arr(dst);
        let merged = self.merge_node(dst_items, src, src_items);
        self.nodes[dst as usize].arr = merged;
    }

    fn copy_object(&mut self, dst_oid: ObjId, src: &Summary, sobj: &Object) {
        self.objs[dst_oid as usize].props.reserve(sobj.props.len());
        for pr in &sobj.props {
            let kb = src.slab.slice(pr.off, pr.len);
            let cloned = self.clone_subtree(src, pr.child);
            if cloned < FIRST_DYNAMIC_NODE {
                self.equiv_nodes += 1;
            }
            self.objs[dst_oid as usize].insert_new(&mut self.slab, kb, 0, None, cloned);
        }
        let dobj = &mut self.objs[dst_oid as usize];
        dobj.req_mask = sobj.req_mask;
        dobj.req_wide.clone_from(&sobj.req_wide);
        dobj.initialized = true;
    }

    fn merge_obj_into_node(&mut self, dst: NodeId, src: &Summary, src_oid: ObjId) {
        let dst_oid = self.ensure_obj(dst);
        let sobj = &src.objs[src_oid as usize];
        if !self.objs[dst_oid as usize].initialized {
            return self.copy_object(dst_oid, src, sobj);
        }
        let dst_has_req = self.objs[dst_oid as usize].has_any_required();
        let dst_has_wide_req = !self.objs[dst_oid as usize].req_wide.is_empty();
        let src_wide_req: Option<FxHashSet<u32>> = if dst_has_req && !sobj.req_wide.is_empty() {
            Some(sobj.req_wide.iter().copied().collect())
        } else {
            None
        };
        let mut seen_req_mask = 0u64;
        let mut seen_req_wide: FxHashSet<u32> = FxHashSet::default();
        let mut next = 0usize;

        for (src_idx, pr) in sobj.props.iter().enumerate() {
            let kb = src.slab.slice(pr.off, pr.len);
            // Advancing cursor `next` stays O(1) across shifted suffix runs.
            let found = {
                let dobj = &self.objs[dst_oid as usize];
                if next < dobj.props.len()
                    && self
                        .slab
                        .eq_at(dobj.props[next].off, dobj.props[next].len, kb)
                {
                    Ok(next)
                } else {
                    dobj.find_miss(&self.slab, kb, next)
                }
            };
            match found {
                Ok(dst_idx) => {
                    next = dst_idx + 1;
                    let dst_child = self.objs[dst_oid as usize].props[dst_idx].child;
                    let merged = self.merge_node(dst_child, src, pr.child);
                    self.objs[dst_oid as usize].props[dst_idx].child = merged;
                    if dst_has_req {
                        let src_is_req = if src_idx < 64 {
                            (sobj.req_mask & (1u64 << src_idx)) != 0
                        } else {
                            src_wide_req
                                .as_ref()
                                .is_some_and(|set| set.contains(&(src_idx as u32)))
                        };
                        if src_is_req {
                            if dst_idx < 64 {
                                seen_req_mask |= 1u64 << dst_idx;
                            } else if dst_has_wide_req {
                                seen_req_wide.insert(dst_idx as u32);
                            }
                        }
                    }
                }
                Err((h, slot)) => {
                    let cloned = self.clone_subtree(src, pr.child);
                    if cloned < FIRST_DYNAMIC_NODE {
                        self.equiv_nodes += 1;
                    }
                    let new_idx =
                        self.objs[dst_oid as usize].insert_new(&mut self.slab, kb, h, slot, cloned);
                    next = new_idx + 1;
                }
            }
        }
        if dst_has_req {
            let dobj = &mut self.objs[dst_oid as usize];
            dobj.req_mask &= seen_req_mask;
            if dst_has_wide_req {
                dobj.req_wide.retain(|idx| seen_req_wide.contains(idx));
            }
        }
    }

    /// Write the merged schema in the same keyword order as the parallel path,
    /// using a 2048-slot direct-mapped byte cache to eliminate repeated UTF-8 validation
    /// and `Dag::sym` hashing across objects.
    pub(crate) fn to_dag(&self, dag: &mut Dag) -> Id {
        let scalar_cache = build_scalar_dag_cache(dag);
        let mut key_cache = vec![
            DagKeySlot {
                off: 0,
                len: u32::MAX,
                sym: kw::EMPTY,
            };
            DAG_KEY_CACHE_LEN
        ];
        self.node_to_dag(self.root, dag, &scalar_cache, &mut key_cache)
    }

    fn obj_to_dag(
        &self,
        oid: ObjId,
        dag: &mut Dag,
        scalar_cache: &[Id; 32],
        key_cache: &mut [DagKeySlot],
    ) -> Id {
        let obj = &self.objs[oid as usize];
        let start = dag.entries.len();
        let object_sym = dag.string(kw::OBJECT);
        if !obj.props.is_empty() {
            let pstart = dag.entries.len();
            for pr in &obj.props {
                let child_id = self.node_to_dag(pr.child, dag, scalar_cache, key_cache);
                let ksym = self.intern_dag_key(pr.off, pr.len, dag, key_cache);
                dag.entries.push((ksym, child_id));
            }
            // Reuse already-interned `Sym` from `dag.entries[pstart + idx].0` before draining.
            let req_id = if obj.has_any_required() {
                let rstart = dag.items.len();
                let mut m = obj.req_mask;
                while m != 0 {
                    let idx = m.trailing_zeros() as usize;
                    m &= m - 1;
                    let ksym = dag.entries[pstart + idx].0;
                    let kid = dag.string(ksym);
                    dag.items.push(kid);
                }
                for &idx in &obj.req_wide {
                    let ksym = dag.entries[pstart + idx as usize].0;
                    let kid = dag.string(ksym);
                    dag.items.push(kid);
                }
                dag.sort_string_items(rstart);
                Some(dag.array_from(rstart))
            } else {
                None
            };
            let props_id = dag.object_from(pstart);
            dag.entries.push((kw::PROPERTIES, props_id));
            if let Some(req_id) = req_id {
                dag.entries.push((kw::REQUIRED, req_id));
            }
        }
        dag.entries.push((kw::TYPE, object_sym));
        dag.object_from(start)
    }

    fn arr_to_dag(
        &self,
        items_nid: NodeId,
        dag: &mut Dag,
        scalar_cache: &[Id; 32],
        key_cache: &mut [DagKeySlot],
    ) -> Id {
        let items_id = self.node_to_dag(items_nid, dag, scalar_cache, key_cache);
        let arr_sym = dag.string(kw::ARRAY);
        dag.object(&[(kw::TYPE, arr_sym), (kw::ITEMS, items_id)])
    }

    fn node_to_dag(
        &self,
        nid: NodeId,
        dag: &mut Dag,
        scalar_cache: &[Id; 32],
        key_cache: &mut [DagKeySlot],
    ) -> Id {
        if nid < FIRST_DYNAMIC_NODE {
            return scalar_cache[nid as usize];
        }
        let n = self.nodes[nid as usize];
        let bare_obj = n.obj != NONE && self.objs[n.obj as usize].props.is_empty();
        let non_empty_obj = n.obj != NONE && !bare_obj;
        let has_arr = n.arr != NONE;
        let has_scalars_or_bare = n.scalars != 0 || bare_obj;

        // Single strategy
        if non_empty_obj && !has_arr && !has_scalars_or_bare {
            return self.obj_to_dag(n.obj, dag, scalar_cache, key_cache);
        }
        if has_arr && !non_empty_obj && !has_scalars_or_bare {
            return self.arr_to_dag(n.arr, dag, scalar_cache, key_cache);
        }
        if !non_empty_obj && !has_arr {
            return emit_scalars_to_dag(n.scalars, bare_obj, dag);
        }

        // The non-empty containers keep their first-seen order. Collapsed
        // scalar types (including a bare object) always come last.
        let object = non_empty_obj.then(|| self.obj_to_dag(n.obj, dag, scalar_cache, key_cache));
        let list = has_arr.then(|| self.arr_to_dag(n.arr, dag, scalar_cache, key_cache));
        let bare = has_scalars_or_bare.then(|| emit_scalars_to_dag(n.scalars, bare_obj, dag));
        let branches = match n.ord {
            ORD_ARR_OBJ | ORD_ARR_OBJ_BARE_SAME_ROW => [list, object, bare],
            _ => [object, list, bare],
        };
        let start = dag.items.len();
        dag.items.extend(branches.iter().flatten());
        let branches = dag.array_from(start);
        dag.object(&[(kw::ANY_OF, branches)])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // A row-end guard would also decline both rows, but would first build
    // the whole tree. Check the amount actually retained at refusal.
    #[test]
    fn giant_row_stops_growing_at_the_first_checkpoint() {
        for value in ["1", "1.25", "1e2", r#""text""#] {
            let fields = (0..30)
                .map(|i| format!(r#""f{i}":{value}"#))
                .collect::<Vec<_>>()
                .join(",");
            let records = (0..220)
                .map(|i| format!(r#""id{i}":{{{fields}}}"#))
                .collect::<Vec<_>>()
                .join(",");
            let row = format!("{{{records}}}");
            let mut summary = Summary::new();
            assert!(summary.ingest_row_text(&row, summary.root).is_err());
            assert_eq!(summary.equiv_nodes, GUARD_SMALL_EQUIV);
        }
    }

    #[test]
    fn probe_collisions_verify_bytes_and_wrap() {
        let mut slab = KeySlab::new();
        let mut props = Vec::new();
        let mut table = TagWideTable::from_props(&slab, &props);
        // Alternate zero and nonzero tags at the last slot. Both equal-tag
        // and different-tag collisions must wrap around to the next slot.
        let home = (table.slots.len() - 1) as u64;
        let hash = |byte: u8| home | (u64::from(byte % 2) << 32);
        for byte in 0u8..10 {
            let key = [byte];
            let slot = table
                .find_or_slot(&slab, &props, &key, hash(byte))
                .unwrap_err();
            let (off, len) = slab.push(&key);
            props.push(CompactProp { off, len, child: 0 });
            table.insert_at(&slab, &props, slot, hash(byte), byte.into());
        }
        for byte in 0u8..10 {
            assert_eq!(
                table.find_or_slot(&slab, &props, &[byte], hash(byte)),
                Ok(byte.into())
            );
        }
        assert_eq!(table.find_or_slot(&slab, &props, &[10], hash(10)), Err(9));
    }

    #[test]
    fn numeric_dispatch_matches_number_kind_at_boundaries() {
        let mut cases = [
            "-0.0",
            "1.5",
            "1e-320",
            "1e308",
            "-1.0e308",
            "1e309",
            "1.2E+03",
            "0",
            "-9223372036854775808",
            "-9223372036854775809",
            "18446744073709551616",
        ]
        .map(str::to_string)
        .to_vec();
        for digits in [297, 298, 299, 307, 308, 309] {
            cases.push(format!("{}.0", "9".repeat(digits)));
            cases.push(format!("-0.{}1", "0".repeat(digits)));
        }
        for token in cases {
            let mut s = Summary::new();
            let ok = s.ingest_row_text(&token, s.root).is_ok();
            let expected = number_kind(&token);
            assert_eq!(ok, expected.is_ok(), "{token}");
            if let Ok(kind) = expected {
                let bit = if kind == INTEGER { BIT_INT } else { BIT_FLOAT };
                assert_eq!(s.nodes[s.root as usize].scalars, bit, "{token}");
            }
        }
        for bad in ["1.", "01.0", "-.0", "1.2e", "1.0e+", "0.1.1"] {
            let mut s = Summary::new();
            assert!(s.ingest_row_text(bad, s.root).is_err(), "{bad}");
        }
    }

    #[test]
    fn whitespace_between_members_uses_json_rules() {
        for byte in 0..=u8::MAX {
            let ch = char::from(byte);
            let text = format!(r#"{{"a"{ch}:{ch}1.25{ch},{ch}"b":2}}"#);
            let mut s = Summary::new();
            assert_eq!(
                s.ingest_row_text(&text, s.root).is_ok(),
                matches!(ch, ' ' | '\n' | '\r' | '\t'),
                "{text:?}"
            );
        }
    }
}
