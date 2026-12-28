//! Composed exact IR constructors (`C6a_DirectTemplateIR` and `C6b_DirectTemplateCowIR`)
//! synthesized strictly from the surviving constructor-first primitives (`C1`, `C4`, `C5`).
//!
//! Zero `unsafe`. Priced on the isolated constructor ladder BEFORE wiring any consumer.

use crate::exact_ir::classify_long_number;
use crate::exact_ir::constructors::{
    fx_hash_bytes, prep_row_pub, CtorPrimitives, NodeId, ObjId, BIT_BOOL, BIT_FLOAT, BIT_INT,
    BIT_NULL, BIT_STR, NONE, ORD_ARR, ORD_ARR_OBJ, ORD_NONE, ORD_OBJ, ORD_OBJ_ARR,
};
use crate::tape::{read, unescape, Invalid, Sink};

const WIDE: usize = 16;
const LONG_LIST: usize = 10;
const PROTO_PARENT_MIN_PROPS: usize = 8;

/// All 32 pure-scalar combinations (`0..32`, indexed directly by 5-bit `scalars` mask) are
/// canonical zero-allocation singletons. Dynamic container/mixed nodes start at `32`.
pub(crate) const FIRST_DYNAMIC_NODE: NodeId = 32;

/// Bit 7 of `SumNode.ord` marks a dynamic node as copy-on-write shared (`C6b` only).
const FLAG_SHARED: u8 = 0x80;
const ORD_MASK: u8 = 0x7F;

#[derive(Clone, Copy, Debug)]
pub(crate) struct C6Node {
    pub(crate) scalars: u8,
    pub(crate) ord: u8,
    pub(crate) obj: ObjId,
    pub(crate) arr: NodeId,
}

impl C6Node {
    #[inline]
    pub(crate) const fn empty() -> Self {
        Self {
            scalars: 0,
            ord: ORD_NONE,
            obj: NONE,
            arr: NONE,
        }
    }

    #[inline]
    pub(crate) const fn from_scalars(scalars: u8) -> Self {
        Self {
            scalars,
            ord: ORD_NONE,
            obj: NONE,
            arr: NONE,
        }
    }

    #[inline]
    pub(crate) fn is_shared(self) -> bool {
        (self.ord & FLAG_SHARED) != 0
    }

    #[inline]
    pub(crate) fn mark_shared(&mut self) {
        self.ord |= FLAG_SHARED;
    }

    #[inline]
    pub(crate) fn pure_ord(self) -> u8 {
        self.ord & ORD_MASK
    }

    #[inline]
    pub(crate) fn record_obj(&mut self) {
        let shared = self.ord & FLAG_SHARED;
        let o = self.ord & ORD_MASK;
        let next = match o {
            ORD_NONE => ORD_OBJ,
            ORD_ARR => ORD_ARR_OBJ,
            _ => o,
        };
        self.ord = shared | next;
    }

    #[inline]
    pub(crate) fn record_arr(&mut self) {
        let shared = self.ord & FLAG_SHARED;
        let o = self.ord & ORD_MASK;
        let next = match o {
            ORD_NONE => ORD_ARR,
            ORD_OBJ => ORD_OBJ_ARR,
            _ => o,
        };
        self.ord = shared | next;
    }
}

#[derive(Clone)]
pub(crate) struct KeySlab {
    pub(crate) bytes: Vec<u8>,
}

impl KeySlab {
    pub(crate) fn new() -> Self {
        Self {
            bytes: Vec::with_capacity(1024),
        }
    }

    #[inline]
    pub(crate) fn push(&mut self, kb: &[u8]) -> (u32, u32) {
        let off = self.bytes.len() as u32;
        self.bytes.extend_from_slice(kb);
        (off, kb.len() as u32)
    }

    #[inline]
    pub(crate) fn slice(&self, off: u32, len: u32) -> &[u8] {
        let s = off as usize;
        &self.bytes[s..s + len as usize]
    }

    #[inline]
    pub(crate) fn eq_at(&self, off: u32, len: u32, kb: &[u8]) -> bool {
        if len as usize != kb.len() {
            return false;
        }
        let s = off as usize;
        &self.bytes[s..s + kb.len()] == kb
    }
}

/// Compact 12-byte property slot (no 8-byte hash on narrow objects!).
#[derive(Clone, Copy)]
pub(crate) struct CompactProp {
    pub(crate) off: u32,
    pub(crate) len: u32,
    pub(crate) child: NodeId,
}

#[derive(Clone)]
pub(crate) struct CompactWideTable {
    /// Open-addressing power-of-two table storing `(hash, prop_idx)`; `NONE` = empty slot.
    slots: Vec<(u64, u32)>,
    used: usize,
}

impl CompactWideTable {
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
        let mut pos = (h as usize) & mask;
        while self.slots[pos].1 != NONE {
            pos = (pos + 1) & mask;
        }
        self.slots[pos] = (h, idx);
        self.used += 1;
    }

    #[inline]
    fn find_or_slot<const COUNT: bool>(
        &self,
        slab: &KeySlab,
        props: &[CompactProp],
        kb: &[u8],
        h: u64,
        p: &mut CtorPrimitives,
    ) -> Result<usize, usize> {
        let mask = self.slots.len() - 1;
        let mut pos = (h as usize) & mask;
        loop {
            if COUNT {
                p.wide_table_probes += 1;
            }
            let (sh, slot) = self.slots[pos];
            if slot == NONE {
                return Err(pos);
            }
            if sh == h {
                let pr = props[slot as usize];
                if slab.eq_at(pr.off, pr.len, kb) {
                    return Ok(slot as usize);
                }
            }
            pos = (pos + 1) & mask;
        }
    }

    #[inline]
    fn insert_at(&mut self, slot_pos: usize, h: u64, idx: u32) {
        self.slots[slot_pos] = (h, idx);
        self.used += 1;
        if self.used * 10 >= self.slots.len() * 7 {
            self.rehash();
        }
    }

    #[cold]
    fn rehash(&mut self) {
        let new_cap = self.slots.len() * 2;
        let mask = new_cap - 1;
        let mut next = vec![(0u64, NONE); new_cap];
        for &(h, idx) in &self.slots {
            if idx != NONE {
                let mut pos = (h as usize) & mask;
                while next[pos].1 != NONE {
                    pos = (pos + 1) & mask;
                }
                next[pos] = (h, idx);
            }
        }
        self.slots = next;
    }
}

#[derive(Clone)]
pub(crate) struct C6Obj {
    pub(crate) props: Vec<CompactProp>,
    pub(crate) req_mask: u64,
    pub(crate) req_wide: Vec<u32>,
    pub(crate) wide_table: Option<Box<CompactWideTable>>,
    pub(crate) initialized: bool,
    /// Adaptive hint-miss counter used ONLY when `wide_table.is_some()`.
    pub(crate) wide_miss_streak: u8,
    /// Last sibling child node for wide-parent CoW prototype sharing (`C6b` only).
    pub(crate) last_proto_child: NodeId,
    pub(crate) proto_miss_streak: u8,
}

impl C6Obj {
    #[inline]
    pub(crate) fn new() -> Self {
        Self {
            props: Vec::new(),
            req_mask: 0,
            req_wide: Vec::new(),
            wide_table: None,
            initialized: false,
            wide_miss_streak: 0,
            last_proto_child: NONE,
            proto_miss_streak: 0,
        }
    }

    #[inline]
    pub(crate) fn has_any_required(&self) -> bool {
        self.req_mask != 0 || !self.req_wide.is_empty()
    }

    #[inline]
    fn find_or_prepare<const COUNT: bool>(
        &mut self,
        slab: &KeySlab,
        kb: &[u8],
        hint: usize,
        p: &mut CtorPrimitives,
    ) -> Result<usize, (u64, Option<usize>)> {
        // Always check local slot on narrow objects; adaptively gate on wide objects with random order.
        let try_hint =
            hint < self.props.len() && (self.wide_table.is_none() || self.wide_miss_streak < 4);
        if try_hint {
            let pr = self.props[hint];
            if slab.eq_at(pr.off, pr.len, kb) {
                if COUNT {
                    p.local_slot_hits += 1;
                }
                if self.wide_miss_streak != 0 {
                    self.wide_miss_streak = 0;
                }
                return Ok(hint);
            }
        }
        if let Some(wt) = &self.wide_table {
            if self.wide_miss_streak < 4 {
                self.wide_miss_streak += 1;
            }
            if COUNT {
                p.key_hashes += 1;
            }
            let h = fx_hash_bytes(kb);
            return match wt.find_or_slot::<COUNT>(slab, &self.props, kb, h, p) {
                Ok(idx) => Ok(idx),
                Err(slot_pos) => Err((h, Some(slot_pos))),
            };
        }
        // Narrow linear scan (<= 16 props): zero hashing!
        for (i, pr) in self.props.iter().enumerate() {
            if i != hint && slab.eq_at(pr.off, pr.len, kb) {
                return Ok(i);
            }
        }
        Err((0, None))
    }

    #[inline]
    pub(crate) fn insert_new(
        &mut self,
        slab: &mut KeySlab,
        kb: &[u8],
        h: u64,
        slot_pos: Option<usize>,
        child: NodeId,
    ) -> usize {
        let idx = self.props.len();
        let (off, len) = slab.push(kb);
        self.props.push(CompactProp { off, len, child });
        if let Some(wt) = &mut self.wide_table {
            if let Some(sp) = slot_pos {
                wt.insert_at(sp, h, idx as u32);
            } else {
                let hh = if h != 0 { h } else { fx_hash_bytes(kb) };
                let mut dummy = CtorPrimitives::default();
                if let Err(sp) = wt.find_or_slot::<false>(slab, &self.props, kb, hh, &mut dummy) {
                    wt.insert_at(sp, hh, idx as u32);
                }
            }
        } else if self.props.len() > WIDE {
            self.wide_table = Some(Box::new(CompactWideTable::from_props(slab, &self.props)));
        }
        idx
    }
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

// ============================================================================
// C6a: DirectTemplateArena (Zero-CoW, 12B CompactProp, 0..32 Canonical Scalars,
//      In-Order Direct-Byte Slot Guard + Bitmask Elision)
// ============================================================================

struct C6aObjFrame {
    obj_id: ObjId,
    was_initialized: bool,
    track_req: bool,
    has_wide_req: bool,
    in_order: bool,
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
}

enum C6aFrame {
    Obj(C6aObjFrame),
    List { parent_node: NodeId, items_node: NodeId },
}

pub(crate) struct C6aArena {
    pub(crate) slab: KeySlab,
    pub(crate) nodes: Vec<C6Node>,
    pub(crate) objs: Vec<C6Obj>,
    pub(crate) root: NodeId,
    epoch: u32,
    epoch_stamps: Vec<u32>,
    wide_hits: Vec<u32>,
    esc_buf: String,
    stack: Vec<C6aFrame>,
}

impl C6aArena {
    pub(crate) fn new() -> Self {
        let mut nodes = Vec::with_capacity(64);
        for mask in 0..FIRST_DYNAMIC_NODE {
            nodes.push(C6Node::from_scalars(mask as u8));
        }
        let root = nodes.len() as NodeId;
        nodes.push(C6Node::empty());
        Self {
            slab: KeySlab::new(),
            nodes,
            objs: Vec::with_capacity(32),
            root,
            epoch: 0,
            epoch_stamps: Vec::new(),
            wide_hits: Vec::new(),
            esc_buf: String::new(),
            stack: Vec::with_capacity(16),
        }
    }

    #[inline]
    fn alloc_node_with_scalars(&mut self, scalars: u8) -> NodeId {
        let id = self.nodes.len() as NodeId;
        self.nodes.push(C6Node::from_scalars(scalars));
        id
    }

    #[inline]
    fn ensure_obj(&mut self, nid: NodeId) -> ObjId {
        let cur = self.nodes[nid as usize].obj;
        if cur != NONE {
            return cur;
        }
        let oid = self.objs.len() as ObjId;
        self.objs.push(C6Obj::new());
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
        // Start array items at canonical empty node 0 (ZERO dynamic allocation for scalar arrays!)
        self.nodes[nid as usize].arr = 0;
        self.nodes[nid as usize].record_arr();
        0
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
        if nid < FIRST_DYNAMIC_NODE {
            return false;
        }
        let n = self.nodes[nid as usize];
        if n.obj != NONE && n.arr != NONE {
            return true;
        }
        if n.obj != NONE {
            for pr in &self.objs[n.obj as usize].props {
                if self.node_is_mixed(pr.child) {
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

struct C6aSink<'a, 't, const COUNT: bool> {
    arena: &'a mut C6aArena,
    p: &'a mut CtorPrimitives,
    text: &'t str,
    stack: Vec<C6aFrame>,
    root_target: NodeId,
}

impl<const COUNT: bool> C6aSink<'_, '_, COUNT> {
    #[inline]
    fn record_scalar(&mut self, bit: u8) {
        match self.stack.last_mut() {
            None => {
                self.arena.nodes[self.root_target as usize].scalars |= bit;
            }
            Some(C6aFrame::List {
                parent_node,
                items_node,
            }) => {
                let it = *items_node;
                if it < FIRST_DYNAMIC_NODE {
                    let next = it | (bit as NodeId);
                    if next != it {
                        *items_node = next;
                        self.arena.nodes[*parent_node as usize].arr = next;
                    }
                } else {
                    self.arena.nodes[it as usize].scalars |= bit;
                }
            }
            Some(C6aFrame::Obj(o)) => {
                let fidx = o.found_idx;
                if fidx != usize::MAX {
                    let child = self.arena.objs[o.obj_id as usize].props[fidx].child;
                    if child < FIRST_DYNAMIC_NODE {
                        let next = child | (bit as NodeId);
                        if next != child {
                            self.arena.objs[o.obj_id as usize].props[fidx].child = next;
                        }
                    } else {
                        self.arena.nodes[child as usize].scalars |= bit;
                    }
                } else {
                    if COUNT {
                        self.p.proto_share_hits += 1;
                    }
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
                        bit as NodeId,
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
    fn target_dynamic_node(&mut self) -> NodeId {
        match self.stack.last_mut() {
            None => self.root_target,
            Some(C6aFrame::List {
                parent_node,
                items_node,
            }) => {
                let it = *items_node;
                if it < FIRST_DYNAMIC_NODE {
                    let dyn_id = self.arena.alloc_node_with_scalars(it as u8);
                    *items_node = dyn_id;
                    self.arena.nodes[*parent_node as usize].arr = dyn_id;
                    dyn_id
                } else {
                    it
                }
            }
            Some(C6aFrame::Obj(o)) => {
                let fidx = o.found_idx;
                if fidx != usize::MAX {
                    let child = self.arena.objs[o.obj_id as usize].props[fidx].child;
                    if child < FIRST_DYNAMIC_NODE {
                        let dyn_id = self.arena.alloc_node_with_scalars(child as u8);
                        self.arena.objs[o.obj_id as usize].props[fidx].child = dyn_id;
                        dyn_id
                    } else {
                        child
                    }
                } else {
                    let dyn_id = self.arena.alloc_node_with_scalars(0);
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
                        dyn_id,
                    );
                    if !o.was_initialized {
                        let obj = &mut self.arena.objs[o.obj_id as usize];
                        if idx < 64 {
                            obj.req_mask |= 1u64 << idx;
                        } else {
                            obj.req_wide.push(idx as u32);
                        }
                    }
                    dyn_id
                }
            }
        }
    }
}

impl<const COUNT: bool> Sink for C6aSink<'_, '_, COUNT> {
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
        let nid = self.target_dynamic_node();
        let items = self.arena.ensure_arr(nid);
        self.stack.push(C6aFrame::List {
            parent_node: nid,
            items_node: items,
        });
    }
    #[inline]
    fn item(&mut self, _: &mut (), _: ()) {}
    #[inline]
    fn close_list(&mut self, _: (), len: u32) -> Result<(), Invalid> {
        let Some(C6aFrame::List { items_node, .. }) = self.stack.pop() else {
            unreachable!()
        };
        if len as usize >= LONG_LIST && self.arena.node_is_mixed(items_node) {
            return Err(Invalid);
        }
        Ok(())
    }
    #[inline]
    fn open_object(&mut self) {
        let nid = self.target_dynamic_node();
        let oid = self.arena.ensure_obj(nid);
        let obj = &self.arena.objs[oid as usize];
        let was_initialized = obj.initialized;
        let track_req = was_initialized && obj.has_any_required();
        let has_wide_req = track_req && !obj.req_wide.is_empty();
        self.stack.push(C6aFrame::Obj(C6aObjFrame {
            obj_id: oid,
            was_initialized,
            track_req,
            has_wide_req,
            in_order: track_req && !has_wide_req,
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
        let Some(C6aFrame::Obj(o)) = self.stack.last_mut() else {
            unreachable!()
        };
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
        let obj = &mut self.arena.objs[o.obj_id as usize];
        match obj.find_or_prepare::<COUNT>(&self.arena.slab, kb, hint, self.p) {
            Ok(idx) => {
                o.found_idx = idx;
                if o.track_req {
                    if o.in_order {
                        if idx == hint && hint < 64 {
                            // Zero-write bitmask elision: prefix 0..=hint matched in order!
                            return;
                        }
                        // First out-of-order key: materialize verified prefix mask 0..hint once
                        o.in_order = false;
                        o.row_mask = full_mask_for_len(hint);
                    }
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
                if o.in_order {
                    o.in_order = false;
                    o.row_mask = full_mask_for_len(hint);
                }
            }
        }
    }
    #[inline]
    fn member(&mut self, _: &mut (), _: ()) {}
    #[inline]
    fn close_object(&mut self, _: (), _: u32, _: bool) {
        let Some(C6aFrame::Obj(o)) = self.stack.pop() else {
            unreachable!()
        };
        let obj = &mut self.arena.objs[o.obj_id as usize];
        if !o.was_initialized {
            obj.initialized = true;
            return;
        }
        if !o.track_req {
            return;
        }
        let mask = if o.in_order {
            if COUNT {
                self.p.template_obj_hits += 1;
            }
            full_mask_for_len(o.member_pos)
        } else {
            o.row_mask
        };
        if (obj.req_mask & !mask) != 0 {
            obj.req_mask &= mask;
        }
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

pub(crate) fn run_c6a_block<const COUNT: bool>(
    rows: &[String],
    ndjson: bool,
    wrap: Option<&str>,
) -> CtorPrimitives {
    let mut p = CtorPrimitives::default();
    let mut arena = C6aArena::new();
    let wrap_child = wrap.map(|field| {
        let oid = arena.ensure_obj(arena.root);
        let c = arena.alloc_node_with_scalars(0);
        arena.objs[oid as usize].insert_new(&mut arena.slab, field.as_bytes(), 0, None, c);
        arena.objs[oid as usize].req_mask = 1;
        arena.objs[oid as usize].initialized = true;
        c
    });
    for r in rows {
        if let Some(Some(text)) = prep_row_pub(r, ndjson, wrap) {
            let mut stack = std::mem::take(&mut arena.stack);
            stack.clear();
            let root_target = wrap_child.unwrap_or(arena.root);
            let mut sink = C6aSink::<COUNT> {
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
// C6b: DirectTemplateCowArena (`C6a` + Wide-Parent-Gated Recursive CoW Sharing)
// ============================================================================

struct C6bObjFrame {
    node_id: NodeId,
    obj_id: ObjId,
    was_initialized: bool,
    track_req: bool,
    has_wide_req: bool,
    in_order: bool,
    shared_ro: bool,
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
}

enum C6bFrame {
    Obj(C6bObjFrame),
    List {
        parent_node: NodeId,
        items_node: NodeId,
        shared_ro: bool,
    },
}

/// Separate lightweight stack used ONLY while speculatively matching a recursive prototype
/// subtree under a wide parent object (`self.match_stack.is_empty()` is 1-register check!).
enum MatchFrame {
    Obj {
        proto_node: NodeId,
        proto_oid: ObjId,
        pos: usize,
        cur_child_proto: NodeId,
    },
    List {
        proto_node: NodeId,
        proto_items: NodeId,
        /// True ONLY after at least one full item completed matching `proto_items`.
        completed_items: bool,
    },
}

struct MatchRootAnchor {
    parent_oid: ObjId,
    parent_was_init: bool,
    pending_hash: u64,
    pending_slot: Option<usize>,
    key_start: u32,
    key_end: u32,
}

pub(crate) struct C6bArena {
    pub(crate) slab: KeySlab,
    pub(crate) nodes: Vec<C6Node>,
    pub(crate) objs: Vec<C6Obj>,
    pub(crate) root: NodeId,
    epoch: u32,
    epoch_stamps: Vec<u32>,
    wide_hits: Vec<u32>,
    esc_buf: String,
    stack: Vec<C6bFrame>,
    match_stack: Vec<MatchFrame>,
}

impl C6bArena {
    pub(crate) fn new() -> Self {
        let mut nodes = Vec::with_capacity(64);
        for mask in 0..FIRST_DYNAMIC_NODE {
            nodes.push(C6Node::from_scalars(mask as u8));
        }
        let root = nodes.len() as NodeId;
        nodes.push(C6Node::empty());
        Self {
            slab: KeySlab::new(),
            nodes,
            objs: Vec::with_capacity(32),
            root,
            epoch: 0,
            epoch_stamps: Vec::new(),
            wide_hits: Vec::new(),
            esc_buf: String::new(),
            stack: Vec::with_capacity(16),
            match_stack: Vec::with_capacity(8),
        }
    }

    #[inline]
    fn alloc_node_with_scalars(&mut self, scalars: u8) -> NodeId {
        let id = self.nodes.len() as NodeId;
        self.nodes.push(C6Node::from_scalars(scalars));
        id
    }

    #[inline]
    fn ensure_obj(&mut self, nid: NodeId) -> ObjId {
        let cur = self.nodes[nid as usize].obj;
        if cur != NONE {
            return cur;
        }
        let oid = self.objs.len() as ObjId;
        self.objs.push(C6Obj::new());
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
        self.nodes[nid as usize].record_arr();
        0
    }

    #[inline]
    fn mark_shared_if_dyn(&mut self, nid: NodeId) {
        if nid >= FIRST_DYNAMIC_NODE {
            self.nodes[nid as usize].mark_shared();
        }
    }

    /// Shallow Copy-on-Write clone of a shared dynamic node (O(|direct children|)).
    fn cow_clone_node<const COUNT: bool>(
        &mut self,
        nid: NodeId,
        p: &mut CtorPrimitives,
    ) -> NodeId {
        if COUNT {
            p.cow_clones += 1;
        }
        let mut n = self.nodes[nid as usize];
        n.ord &= ORD_MASK; // fresh private owner
        if n.obj != NONE {
            let mut cloned_obj = self.objs[n.obj as usize].clone();
            cloned_obj.last_proto_child = NONE;
            for pr in &cloned_obj.props {
                self.mark_shared_if_dyn(pr.child);
            }
            let new_oid = self.objs.len() as ObjId;
            self.objs.push(cloned_obj);
            n.obj = new_oid;
        }
        if n.arr != NONE {
            self.mark_shared_if_dyn(n.arr);
        }
        let new_id = self.nodes.len() as NodeId;
        self.nodes.push(n);
        new_id
    }

    /// Pure single-object prototype eligible for exact recursive matching:
    /// no scalars, no array, initialized, `<= 64` props, ALL props required.
    #[inline]
    fn exact_proto_obj(&self, nid: NodeId) -> Option<ObjId> {
        if nid < FIRST_DYNAMIC_NODE {
            return None;
        }
        let n = self.nodes[nid as usize];
        if n.scalars != 0 || n.arr != NONE || n.obj == NONE {
            return None;
        }
        let obj = &self.objs[n.obj as usize];
        if !obj.initialized || obj.props.len() > 64 || !obj.req_wide.is_empty() {
            return None;
        }
        if obj.req_mask == full_mask_for_len(obj.props.len()) {
            Some(n.obj)
        } else {
            None
        }
    }

    /// Pure array prototype eligible for exact recursive matching:
    /// no scalars, no object, `arr != NONE` where items is either empty (`0`),
    /// a single pure scalar bit, or a pure dynamic object/array.
    #[inline]
    fn exact_proto_arr(&self, nid: NodeId) -> Option<NodeId> {
        if nid < FIRST_DYNAMIC_NODE {
            return None;
        }
        let n = self.nodes[nid as usize];
        if n.scalars != 0 || n.obj != NONE || n.arr == NONE {
            return None;
        }
        let it = n.arr;
        if it == 0 {
            return Some(0);
        }
        if it < FIRST_DYNAMIC_NODE {
            return ((it as u8).count_ones() == 1).then_some(it);
        }
        if self.exact_proto_obj(it).is_some() || self.exact_proto_arr(it).is_some() {
            Some(it)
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
        if nid < FIRST_DYNAMIC_NODE {
            return false;
        }
        let n = self.nodes[nid as usize];
        if n.obj != NONE && n.arr != NONE {
            return true;
        }
        if n.obj != NONE {
            for pr in &self.objs[n.obj as usize].props {
                if self.node_is_mixed(pr.child) {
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

struct C6bSink<'a, 't, const COUNT: bool> {
    arena: &'a mut C6bArena,
    p: &'a mut CtorPrimitives,
    text: &'t str,
    stack: Vec<C6bFrame>,
    match_stack: Vec<MatchFrame>,
    match_anchor: Option<MatchRootAnchor>,
    root_target: NodeId,
}

impl<const COUNT: bool> C6bSink<'_, '_, COUNT> {
    /// Materialize the entire speculative `match_stack` (root-to-leaf) into mutable normal frames
    /// when a nested key/value/shape deviates from the prototype. Zero JSON re-parsing!
    #[cold]
    fn bailout_match(&mut self, pop_last_key: bool) -> Option<(u32, u32)> {
        if COUNT {
            self.p.template_bailouts += 1;
        }
        let anchor = self.match_anchor.take().unwrap();
        let mut frames = std::mem::take(&mut self.match_stack);
        let total_depth = frames.len();
        let mut popped_key: Option<(u32, u32)> = None;
        if pop_last_key {
            if let Some(MatchFrame::Obj { proto_oid, pos, .. }) = frames.last_mut() {
                *pos -= 1;
                let pr = self.arena.objs[*proto_oid as usize].props[*pos];
                popped_key = Some((pr.off, pr.len));
            }
        }
        let parent_oid = anchor.parent_oid;
        self.arena.objs[parent_oid as usize].proto_miss_streak =
            self.arena.objs[parent_oid as usize]
                .proto_miss_streak
                .saturating_add(1);

        for (depth, mf) in frames.drain(..).enumerate() {
            let is_ancestor = depth + 1 < total_depth;
            let nid = self.arena.alloc_node_with_scalars(0);
            let mut reuse_existing_list_item: Option<NodeId> = None;
            if depth == 0 {
                let kb = &self.text.as_bytes()[anchor.key_start as usize..anchor.key_end as usize];
                let pidx = self.arena.objs[parent_oid as usize].insert_new(
                    &mut self.arena.slab,
                    kb,
                    anchor.pending_hash,
                    anchor.pending_slot,
                    nid,
                );
                self.arena.objs[parent_oid as usize].last_proto_child = nid;
                if !anchor.parent_was_init {
                    let pobj = &mut self.arena.objs[parent_oid as usize];
                    if pidx < 64 {
                        pobj.req_mask |= 1u64 << pidx;
                    } else {
                        pobj.req_wide.push(pidx as u32);
                    }
                }
                if let Some(C6bFrame::Obj(po)) = self.stack.last_mut() {
                    po.found_idx = pidx;
                }
            } else {
                match self.stack.last_mut().unwrap() {
                    C6bFrame::Obj(po) => {
                        if po.was_initialized {
                            // Parent was already an initialized CoW clone; child is at `po.found_idx`.
                            let existing =
                                self.arena.objs[po.obj_id as usize].props[po.found_idx].child;
                            reuse_existing_list_item = Some(existing);
                        } else {
                            let kb = self.arena.slab.slice(po.key_start, po.key_end).to_vec();
                            let idx = self.arena.objs[po.obj_id as usize].insert_new(
                                &mut self.arena.slab,
                                &kb,
                                0,
                                None,
                                nid,
                            );
                            let pobj = &mut self.arena.objs[po.obj_id as usize];
                            if idx < 64 {
                                pobj.req_mask |= 1u64 << idx;
                            } else {
                                pobj.req_wide.push(idx as u32);
                            }
                            po.found_idx = idx;
                        }
                    }
                    C6bFrame::List {
                        parent_node,
                        items_node,
                        ..
                    } => {
                        if *items_node == 0 {
                            *items_node = nid;
                            self.arena.nodes[*parent_node as usize].arr = nid;
                        } else {
                            reuse_existing_list_item = Some(*items_node);
                        }
                    }
                }
            }
            match mf {
                MatchFrame::Obj {
                    proto_oid, pos, ..
                } => {
                    let (actual_nid, actual_oid, already_init) =
                        if let Some(existing) = reuse_existing_list_item {
                            let cloned = if existing >= FIRST_DYNAMIC_NODE {
                                self.arena.cow_clone_node::<COUNT>(existing, self.p)
                            } else {
                                self.arena.alloc_node_with_scalars(existing as u8)
                            };
                            match self.stack.last_mut().unwrap() {
                                C6bFrame::Obj(po) => {
                                    self.arena.objs[po.obj_id as usize].props[po.found_idx].child =
                                        cloned;
                                }
                                C6bFrame::List {
                                    parent_node,
                                    items_node,
                                    ..
                                } => {
                                    *items_node = cloned;
                                    self.arena.nodes[*parent_node as usize].arr = cloned;
                                }
                            }
                            let coid = self.arena.ensure_obj(cloned);
                            (cloned, coid, existing >= FIRST_DYNAMIC_NODE)
                        } else {
                            let oid = self.arena.ensure_obj(nid);
                            (nid, oid, false)
                        };

                    let prefix_count = if is_ancestor { pos - 1 } else { pos };
                    let (child_key_off, child_key_len) = if is_ancestor {
                        let pr = self.arena.objs[proto_oid as usize].props[pos - 1];
                        (pr.off, pr.len)
                    } else {
                        (0, 0)
                    };

                    if already_init {
                        let obj = &self.arena.objs[actual_oid as usize];
                        let track_req = obj.has_any_required();
                        let has_wide_req = track_req && !obj.req_wide.is_empty();
                        self.stack.push(C6bFrame::Obj(C6bObjFrame {
                            node_id: actual_nid,
                            obj_id: actual_oid,
                            was_initialized: true,
                            track_req,
                            has_wide_req,
                            in_order: track_req && !has_wide_req,
                            shared_ro: false,
                            row_mask: full_mask_for_len(pos),
                            wide_start: self.arena.wide_hits.len(),
                            max_wide_idx: 0,
                            member_pos: pos,
                            found_idx: if is_ancestor { pos - 1 } else { usize::MAX },
                            pending_hash: 0,
                            pending_slot: None,
                            key_start: child_key_off,
                            key_end: child_key_len,
                            key_escaped: false,
                        }));
                    } else {
                        let prefix: Vec<CompactProp> =
                            self.arena.objs[proto_oid as usize].props[..prefix_count].to_vec();
                        for pr in &prefix {
                            self.arena.mark_shared_if_dyn(pr.child);
                        }
                        let wt = if prefix.len() > WIDE {
                            Some(Box::new(CompactWideTable::from_props(
                                &self.arena.slab,
                                &prefix,
                            )))
                        } else {
                            None
                        };
                        let obj = &mut self.arena.objs[actual_oid as usize];
                        obj.props = prefix;
                        obj.req_mask = full_mask_for_len(prefix_count);
                        obj.wide_table = wt;
                        self.stack.push(C6bFrame::Obj(C6bObjFrame {
                            node_id: actual_nid,
                            obj_id: actual_oid,
                            was_initialized: false,
                            track_req: false,
                            has_wide_req: false,
                            in_order: false,
                            shared_ro: false,
                            row_mask: 0,
                            wide_start: self.arena.wide_hits.len(),
                            max_wide_idx: 0,
                            member_pos: pos,
                            found_idx: usize::MAX,
                            pending_hash: 0,
                            pending_slot: None,
                            key_start: child_key_off,
                            key_end: child_key_len,
                            key_escaped: false,
                        }));
                    }
                }
                MatchFrame::List {
                    proto_items,
                    completed_items,
                    ..
                } => {
                    let actual_nid = if let Some(existing) = reuse_existing_list_item {
                        let cloned = if existing >= FIRST_DYNAMIC_NODE {
                            self.arena.cow_clone_node::<COUNT>(existing, self.p)
                        } else {
                            self.arena.alloc_node_with_scalars(existing as u8)
                        };
                        match self.stack.last_mut().unwrap() {
                            C6bFrame::Obj(po) => {
                                self.arena.objs[po.obj_id as usize].props[po.found_idx].child =
                                    cloned;
                            }
                            C6bFrame::List {
                                parent_node,
                                items_node,
                                ..
                            } => {
                                *items_node = cloned;
                                self.arena.nodes[*parent_node as usize].arr = cloned;
                            }
                        }
                        cloned
                    } else {
                        nid
                    };
                    self.arena.ensure_arr(actual_nid);
                    let items = if completed_items || reuse_existing_list_item.is_some() {
                        if completed_items {
                            self.arena.mark_shared_if_dyn(proto_items);
                            self.arena.nodes[actual_nid as usize].arr = proto_items;
                            proto_items
                        } else {
                            self.arena.nodes[actual_nid as usize].arr
                        }
                    } else {
                        0
                    };
                    self.stack.push(C6bFrame::List {
                        parent_node: actual_nid,
                        items_node: items,
                        shared_ro: false,
                    });
                }
            }
        }
        self.match_stack = frames;
        self.match_stack.clear();
        popped_key
    }

    /// Ensure the normal stack has mutable (unshared) owners from the highest shared frame down.
    #[cold]
    fn ensure_top_mutable(&mut self) {
        let mut first_shared = None;
        for (i, f) in self.stack.iter().enumerate() {
            let ro = match f {
                C6bFrame::Obj(o) => o.shared_ro,
                C6bFrame::List { shared_ro, .. } => *shared_ro,
            };
            if ro {
                first_shared = Some(i);
                break;
            }
        }
        let Some(start) = first_shared else { return };
        for i in start..self.stack.len() {
            let old_nid = match &self.stack[i] {
                C6bFrame::Obj(o) => o.node_id,
                C6bFrame::List { parent_node, .. } => *parent_node,
            };
            let cloned = self.arena.cow_clone_node::<COUNT>(old_nid, self.p);
            if i > 0 {
                match &mut self.stack[i - 1] {
                    C6bFrame::Obj(po) => {
                        self.arena.objs[po.obj_id as usize].props[po.found_idx].child = cloned;
                    }
                    C6bFrame::List {
                        parent_node,
                        items_node,
                        ..
                    } => {
                        self.arena.nodes[*parent_node as usize].arr = cloned;
                        *items_node = cloned;
                    }
                }
            }
            match &mut self.stack[i] {
                C6bFrame::Obj(o) => {
                    o.node_id = cloned;
                    o.obj_id = self.arena.nodes[cloned as usize].obj;
                    o.shared_ro = false;
                }
                C6bFrame::List {
                    parent_node,
                    items_node,
                    shared_ro,
                } => {
                    *parent_node = cloned;
                    *items_node = self.arena.nodes[cloned as usize].arr;
                    *shared_ro = false;
                }
            }
        }
    }

    #[inline]
    fn record_scalar(&mut self, bit: u8) {
        if !self.match_stack.is_empty() {
            match self.match_stack.last_mut().unwrap() {
                MatchFrame::Obj {
                    cur_child_proto, ..
                } => {
                    if *cur_child_proto == bit as NodeId {
                        return;
                    }
                    let popped = self.bailout_match(true);
                    if let (Some((off, len)), Some(C6bFrame::Obj(o))) =
                        (popped, self.stack.last_mut())
                    {
                        if o.was_initialized {
                            // Key already existed at `o.member_pos - 1` on CoW clone
                            let fidx = o.member_pos - 1;
                            let child = self.arena.objs[o.obj_id as usize].props[fidx].child;
                            if child < FIRST_DYNAMIC_NODE {
                                self.arena.objs[o.obj_id as usize].props[fidx].child =
                                    child | (bit as NodeId);
                            } else {
                                let target = if self.arena.nodes[child as usize].is_shared() {
                                    let c = self.arena.cow_clone_node::<COUNT>(child, self.p);
                                    self.arena.objs[o.obj_id as usize].props[fidx].child = c;
                                    c
                                } else {
                                    child
                                };
                                self.arena.nodes[target as usize].scalars |= bit;
                            }
                        } else {
                            let kb = self.arena.slab.slice(off, len).to_vec();
                            let idx = self.arena.objs[o.obj_id as usize].insert_new(
                                &mut self.arena.slab,
                                &kb,
                                0,
                                None,
                                bit as NodeId,
                            );
                            let obj = &mut self.arena.objs[o.obj_id as usize];
                            if idx < 64 {
                                obj.req_mask |= 1u64 << idx;
                            } else {
                                obj.req_wide.push(idx as u32);
                            }
                        }
                    }
                    return;
                }
                MatchFrame::List {
                    proto_items,
                    completed_items,
                    ..
                } => {
                    if *proto_items == bit as NodeId {
                        *completed_items = true;
                        return;
                    }
                    self.bailout_match(false);
                }
            }
        }

        // Fast normal path (identical to C6a on canonical scalars and unshared nodes!)
        match self.stack.last_mut() {
            None => {
                self.arena.nodes[self.root_target as usize].scalars |= bit;
            }
            Some(C6bFrame::List {
                parent_node: _,
                items_node,
                shared_ro,
            }) => {
                let it = *items_node;
                if it < FIRST_DYNAMIC_NODE {
                    let next = it | (bit as NodeId);
                    if next == it {
                        return;
                    }
                    if *shared_ro {
                        self.ensure_top_mutable();
                    }
                    if let Some(C6bFrame::List {
                        parent_node,
                        items_node,
                        ..
                    }) = self.stack.last_mut()
                    {
                        *items_node = next;
                        self.arena.nodes[*parent_node as usize].arr = next;
                    }
                } else if (self.arena.nodes[it as usize].scalars & bit) == 0 {
                    if *shared_ro {
                        self.ensure_top_mutable();
                    }
                    if let Some(C6bFrame::List {
                        parent_node,
                        items_node,
                        ..
                    }) = self.stack.last_mut()
                    {
                        let it2 = *items_node;
                        let target = if self.arena.nodes[it2 as usize].is_shared() {
                            let c = self.arena.cow_clone_node::<COUNT>(it2, self.p);
                            self.arena.nodes[*parent_node as usize].arr = c;
                            *items_node = c;
                            c
                        } else {
                            it2
                        };
                        self.arena.nodes[target as usize].scalars |= bit;
                    }
                }
            }
            Some(C6bFrame::Obj(o)) => {
                let fidx = o.found_idx;
                let ro = o.shared_ro;
                if fidx != usize::MAX {
                    let child = self.arena.objs[o.obj_id as usize].props[fidx].child;
                    if child < FIRST_DYNAMIC_NODE {
                        let next = child | (bit as NodeId);
                        if next == child {
                            return;
                        }
                        if ro {
                            self.ensure_top_mutable();
                        }
                        if let Some(C6bFrame::Obj(o2)) = self.stack.last() {
                            self.arena.objs[o2.obj_id as usize].props[fidx].child = next;
                        }
                    } else if (self.arena.nodes[child as usize].scalars & bit) == 0 {
                        if ro {
                            self.ensure_top_mutable();
                        }
                        if let Some(C6bFrame::Obj(o2)) = self.stack.last() {
                            let oid2 = o2.obj_id;
                            let ch2 = self.arena.objs[oid2 as usize].props[fidx].child;
                            let target = if self.arena.nodes[ch2 as usize].is_shared() {
                                let c = self.arena.cow_clone_node::<COUNT>(ch2, self.p);
                                self.arena.objs[oid2 as usize].props[fidx].child = c;
                                c
                            } else {
                                ch2
                            };
                            self.arena.nodes[target as usize].scalars |= bit;
                        }
                    }
                } else {
                    if ro {
                        self.ensure_top_mutable();
                    }
                    let Some(C6bFrame::Obj(o2)) = self.stack.last() else {
                        unreachable!()
                    };
                    let (oid2, wi, ph, ps, ks, ke, kesc) = (
                        o2.obj_id,
                        o2.was_initialized,
                        o2.pending_hash,
                        o2.pending_slot,
                        o2.key_start,
                        o2.key_end,
                        o2.key_escaped,
                    );
                    if COUNT {
                        self.p.proto_share_hits += 1;
                    }
                    let kb: &[u8] = if kesc {
                        self.arena.esc_buf.as_bytes()
                    } else {
                        &self.text.as_bytes()[ks as usize..ke as usize]
                    };
                    let idx = self.arena.objs[oid2 as usize].insert_new(
                        &mut self.arena.slab,
                        kb,
                        ph,
                        ps,
                        bit as NodeId,
                    );
                    if !wi {
                        let obj = &mut self.arena.objs[oid2 as usize];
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

    /// Resolve `(target_dynamic_node, shared_ro)` for opening an object/list,
    /// OR return `None` if a speculative recursive `MatchFrame` was pushed!
    fn open_container(&mut self, opening_obj: bool) -> Option<(NodeId, bool)> {
        if !self.match_stack.is_empty() {
            let child_proto = match self.match_stack.last().unwrap() {
                MatchFrame::Obj {
                    cur_child_proto, ..
                } => *cur_child_proto,
                MatchFrame::List { proto_items, .. } => *proto_items,
            };
            if opening_obj {
                if let Some(poid) = self.arena.exact_proto_obj(child_proto) {
                    self.match_stack.push(MatchFrame::Obj {
                        proto_node: child_proto,
                        proto_oid: poid,
                        pos: 0,
                        cur_child_proto: NONE,
                    });
                    return None;
                }
            } else if let Some(pitems) = self.arena.exact_proto_arr(child_proto) {
                self.match_stack.push(MatchFrame::List {
                    proto_node: child_proto,
                    proto_items: pitems,
                    completed_items: false,
                });
                return None;
            }
            // Mismatched nested container: bail out cleanly!
            let is_obj_top = matches!(self.match_stack.last(), Some(MatchFrame::Obj { .. }));
            let popped = self.bailout_match(is_obj_top);
            if let (Some((off, len)), Some(C6bFrame::Obj(o))) = (popped, self.stack.last_mut()) {
                if o.was_initialized {
                    o.found_idx = o.member_pos - 1;
                } else {
                    let dyn_id = self.arena.alloc_node_with_scalars(0);
                    let kb = self.arena.slab.slice(off, len).to_vec();
                    let idx = self.arena.objs[o.obj_id as usize].insert_new(
                        &mut self.arena.slab,
                        &kb,
                        0,
                        None,
                        dyn_id,
                    );
                    let obj = &mut self.arena.objs[o.obj_id as usize];
                    if idx < 64 {
                        obj.req_mask |= 1u64 << idx;
                    } else {
                        obj.req_wide.push(idx as u32);
                    }
                    o.found_idx = idx;
                    return Some((dyn_id, false));
                }
            }
        }

        match self.stack.last() {
            None => Some((self.root_target, false)),
            Some(C6bFrame::List {
                items_node,
                shared_ro,
                ..
            }) => {
                let (it, ro) = (*items_node, *shared_ro);
                if it < FIRST_DYNAMIC_NODE {
                    if ro {
                        self.ensure_top_mutable();
                    }
                    let dyn_id = self.arena.alloc_node_with_scalars(it as u8);
                    if let Some(C6bFrame::List {
                        parent_node,
                        items_node,
                        ..
                    }) = self.stack.last_mut()
                    {
                        *items_node = dyn_id;
                        self.arena.nodes[*parent_node as usize].arr = dyn_id;
                    }
                    Some((dyn_id, false))
                } else {
                    let child_ro = ro || self.arena.nodes[it as usize].is_shared();
                    Some((it, child_ro))
                }
            }
            Some(C6bFrame::Obj(o)) => {
                let (oid, fidx, wi, ph, ps, ks, ke, kesc, parent_ro) = (
                    o.obj_id,
                    o.found_idx,
                    o.was_initialized,
                    o.pending_hash,
                    o.pending_slot,
                    o.key_start,
                    o.key_end,
                    o.key_escaped,
                    o.shared_ro,
                );
                if fidx != usize::MAX {
                    let child = self.arena.objs[oid as usize].props[fidx].child;
                    if child < FIRST_DYNAMIC_NODE {
                        if parent_ro {
                            self.ensure_top_mutable();
                        }
                        let dyn_id = self.arena.alloc_node_with_scalars(child as u8);
                        if let Some(C6bFrame::Obj(o2)) = self.stack.last() {
                            self.arena.objs[o2.obj_id as usize].props[fidx].child = dyn_id;
                        }
                        Some((dyn_id, false))
                    } else {
                        let child_ro = parent_ro || self.arena.nodes[child as usize].is_shared();
                        Some((child, child_ro))
                    }
                } else {
                    if parent_ro {
                        self.ensure_top_mutable();
                    }
                    let oid2 = match self.stack.last() {
                        Some(C6bFrame::Obj(o2)) => o2.obj_id,
                        _ => unreachable!(),
                    };
                    // Wide-parent-gated recursive prototype sharing!
                    let pobj = &self.arena.objs[oid2 as usize];
                    let proto = pobj.last_proto_child;
                    if !kesc
                        && proto != NONE
                        && pobj.props.len() >= PROTO_PARENT_MIN_PROPS
                        && pobj.proto_miss_streak < 2
                    {
                        if opening_obj {
                            if let Some(poid) = self.arena.exact_proto_obj(proto) {
                                self.match_anchor = Some(MatchRootAnchor {
                                    parent_oid: oid2,
                                    parent_was_init: wi,
                                    pending_hash: ph,
                                    pending_slot: ps,
                                    key_start: ks,
                                    key_end: ke,
                                });
                                self.match_stack.push(MatchFrame::Obj {
                                    proto_node: proto,
                                    proto_oid: poid,
                                    pos: 0,
                                    cur_child_proto: NONE,
                                });
                                return None;
                            }
                        } else if let Some(pitems) = self.arena.exact_proto_arr(proto) {
                            self.match_anchor = Some(MatchRootAnchor {
                                parent_oid: oid2,
                                parent_was_init: wi,
                                pending_hash: ph,
                                pending_slot: ps,
                                key_start: ks,
                                key_end: ke,
                            });
                            self.match_stack.push(MatchFrame::List {
                                proto_node: proto,
                                proto_items: pitems,
                                completed_items: false,
                            });
                            return None;
                        }
                    }
                    let dyn_id = self.arena.alloc_node_with_scalars(0);
                    let kb: &[u8] = if kesc {
                        self.arena.esc_buf.as_bytes()
                    } else {
                        &self.text.as_bytes()[ks as usize..ke as usize]
                    };
                    let idx = self.arena.objs[oid2 as usize].insert_new(
                        &mut self.arena.slab,
                        kb,
                        ph,
                        ps,
                        dyn_id,
                    );
                    if self.arena.objs[oid2 as usize].props.len() >= PROTO_PARENT_MIN_PROPS {
                        self.arena.objs[oid2 as usize].last_proto_child = dyn_id;
                    }
                    if !wi {
                        let obj = &mut self.arena.objs[oid2 as usize];
                        if idx < 64 {
                            obj.req_mask |= 1u64 << idx;
                        } else {
                            obj.req_wide.push(idx as u32);
                        }
                    }
                    if let Some(C6bFrame::Obj(o2)) = self.stack.last_mut() {
                        o2.found_idx = idx;
                    }
                    Some((dyn_id, false))
                }
            }
        }
    }

    #[cold]
    fn commit_matched_root(&mut self, proto_node: NodeId) {
        if COUNT {
            self.p.proto_share_hits += 1;
        }
        let anchor = self.match_anchor.take().unwrap();
        self.arena.mark_shared_if_dyn(proto_node);
        let kb = &self.text.as_bytes()[anchor.key_start as usize..anchor.key_end as usize];
        let idx = self.arena.objs[anchor.parent_oid as usize].insert_new(
            &mut self.arena.slab,
            kb,
            anchor.pending_hash,
            anchor.pending_slot,
            proto_node,
        );
        self.arena.objs[anchor.parent_oid as usize].proto_miss_streak = 0;
        if !anchor.parent_was_init {
            let obj = &mut self.arena.objs[anchor.parent_oid as usize];
            if idx < 64 {
                obj.req_mask |= 1u64 << idx;
            } else {
                obj.req_wide.push(idx as u32);
            }
        }
    }
}

impl<const COUNT: bool> Sink for C6bSink<'_, '_, COUNT> {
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
        let Some((mut nid, mut ro)) = self.open_container(false) else {
            return;
        };
        if self.arena.nodes[nid as usize].arr == NONE {
            if ro {
                self.ensure_top_mutable();
                if self.arena.nodes[nid as usize].is_shared() {
                    nid = self.arena.cow_clone_node::<COUNT>(nid, self.p);
                    match self.stack.last_mut() {
                        Some(C6bFrame::Obj(po)) => {
                            self.arena.objs[po.obj_id as usize].props[po.found_idx].child = nid;
                        }
                        Some(C6bFrame::List {
                            parent_node,
                            items_node,
                            ..
                        }) => {
                            self.arena.nodes[*parent_node as usize].arr = nid;
                            *items_node = nid;
                        }
                        None => {}
                    }
                }
                ro = false;
            }
            self.arena.ensure_arr(nid);
        }
        let items = self.arena.nodes[nid as usize].arr;
        self.stack.push(C6bFrame::List {
            parent_node: nid,
            items_node: items,
            shared_ro: ro,
        });
    }
    #[inline]
    fn item(&mut self, _: &mut (), _: ()) {}
    #[inline]
    fn close_list(&mut self, _: (), len: u32) -> Result<(), Invalid> {
        if !self.match_stack.is_empty() {
            let Some(MatchFrame::List {
                proto_node,
                proto_items,
                completed_items,
            }) = self.match_stack.pop()
            else {
                unreachable!()
            };
            let ok = if proto_items == 0 {
                !completed_items
            } else {
                completed_items
            };
            if ok {
                if self.match_stack.is_empty() {
                    self.commit_matched_root(proto_node);
                } else if let Some(MatchFrame::List {
                    completed_items: parent_done,
                    ..
                }) = self.match_stack.last_mut()
                {
                    *parent_done = true;
                }
                return Ok(());
            }
            // Empty/non-empty mismatch: push back and bail out!
            self.match_stack.push(MatchFrame::List {
                proto_node,
                proto_items,
                completed_items,
            });
            self.bailout_match(false);
            let _ = self.stack.pop();
            return Ok(());
        }
        let Some(C6bFrame::List { items_node, .. }) = self.stack.pop() else {
            unreachable!()
        };
        if len as usize >= LONG_LIST && self.arena.node_is_mixed(items_node) {
            return Err(Invalid);
        }
        Ok(())
    }
    #[inline]
    fn open_object(&mut self) {
        let Some((mut nid, mut ro)) = self.open_container(true) else {
            return;
        };
        if self.arena.nodes[nid as usize].obj == NONE {
            if ro {
                self.ensure_top_mutable();
                if self.arena.nodes[nid as usize].is_shared() {
                    nid = self.arena.cow_clone_node::<COUNT>(nid, self.p);
                    match self.stack.last_mut() {
                        Some(C6bFrame::Obj(po)) => {
                            self.arena.objs[po.obj_id as usize].props[po.found_idx].child = nid;
                        }
                        Some(C6bFrame::List {
                            parent_node,
                            items_node,
                            ..
                        }) => {
                            self.arena.nodes[*parent_node as usize].arr = nid;
                            *items_node = nid;
                        }
                        None => {}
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
        self.stack.push(C6bFrame::Obj(C6bObjFrame {
            node_id: nid,
            obj_id: oid,
            was_initialized,
            track_req,
            has_wide_req,
            in_order: track_req && !has_wide_req,
            shared_ro: ro,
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
        if !self.match_stack.is_empty() {
            if let Some(MatchFrame::Obj {
                proto_oid,
                pos,
                cur_child_proto,
                ..
            }) = self.match_stack.last_mut()
            {
                if !escaped {
                    let raw = &self.text.as_bytes()[s as usize..e as usize];
                    let pobj = &self.arena.objs[*proto_oid as usize];
                    if *pos < pobj.props.len() {
                        let pr = pobj.props[*pos];
                        if self.arena.slab.eq_at(pr.off, pr.len, raw) {
                            if COUNT {
                                self.p.local_slot_hits += 1;
                            }
                            *cur_child_proto = pr.child;
                            *pos += 1;
                            return;
                        }
                    }
                }
                self.bailout_match(false);
            }
        }
        let Some(C6bFrame::Obj(o)) = self.stack.last_mut() else {
            unreachable!()
        };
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
        let obj = &mut self.arena.objs[o.obj_id as usize];
        match obj.find_or_prepare::<COUNT>(&self.arena.slab, kb, hint, self.p) {
            Ok(idx) => {
                o.found_idx = idx;
                if o.track_req {
                    if o.in_order {
                        if idx == hint && hint < 64 {
                            return;
                        }
                        o.in_order = false;
                        o.row_mask = full_mask_for_len(hint);
                    }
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
                if o.in_order {
                    o.in_order = false;
                    o.row_mask = full_mask_for_len(hint);
                }
            }
        }
    }
    #[inline]
    fn member(&mut self, _: &mut (), _: ()) {}
    #[inline]
    fn close_object(&mut self, _: (), _: u32, _: bool) {
        if !self.match_stack.is_empty() {
            let Some(MatchFrame::Obj {
                proto_node,
                proto_oid,
                pos,
                cur_child_proto,
            }) = self.match_stack.pop()
            else {
                unreachable!()
            };
            if pos == self.arena.objs[proto_oid as usize].props.len() {
                if self.match_stack.is_empty() {
                    self.commit_matched_root(proto_node);
                } else if let Some(MatchFrame::List {
                    completed_items: parent_done,
                    ..
                }) = self.match_stack.last_mut()
                {
                    *parent_done = true;
                }
                return;
            }
            // Strict prefix `pos < proto.props.len()` -> bail out and finalize!
            self.match_stack.push(MatchFrame::Obj {
                proto_node,
                proto_oid,
                pos,
                cur_child_proto,
            });
            self.bailout_match(false);
            // Fall through to close the materialized Obj frame right below!
        }
        let Some(C6bFrame::Obj(o)) = self.stack.pop() else {
            unreachable!()
        };
        if !o.was_initialized {
            self.arena.objs[o.obj_id as usize].initialized = true;
            return;
        }
        if !o.track_req {
            return;
        }
        let mask = if o.in_order {
            if COUNT {
                self.p.template_obj_hits += 1;
            }
            full_mask_for_len(o.member_pos)
        } else {
            o.row_mask
        };
        let mask_evicts = (self.arena.objs[o.obj_id as usize].req_mask & !mask) != 0;
        let wide_hit_count = if o.has_wide_req {
            self.arena.wide_hits.len() - o.wide_start
        } else {
            0
        };
        if !mask_evicts && !o.has_wide_req {
            return;
        }
        let oid = if o.shared_ro {
            let mut wide_evicts = false;
            if o.has_wide_req {
                if wide_hit_count == 0 {
                    wide_evicts = true;
                } else {
                    let epoch = self.arena.next_epoch(o.max_wide_idx);
                    for &idx in &self.arena.wide_hits[o.wide_start..] {
                        self.arena.epoch_stamps[(idx - 64) as usize] = epoch;
                    }
                    let stamps = &self.arena.epoch_stamps;
                    wide_evicts = self.arena.objs[o.obj_id as usize]
                        .req_wide
                        .iter()
                        .any(|&idx| stamps.get((idx - 64) as usize) != Some(&epoch));
                }
            }
            if !mask_evicts && !wide_evicts {
                if o.has_wide_req {
                    self.arena.wide_hits.truncate(o.wide_start);
                }
                return;
            }
            self.ensure_top_mutable();
            let cloned = self.arena.cow_clone_node::<COUNT>(o.node_id, self.p);
            match self.stack.last_mut() {
                Some(C6bFrame::Obj(po)) => {
                    self.arena.objs[po.obj_id as usize].props[po.found_idx].child = cloned;
                }
                Some(C6bFrame::List {
                    parent_node,
                    items_node,
                    ..
                }) => {
                    self.arena.nodes[*parent_node as usize].arr = cloned;
                    *items_node = cloned;
                }
                None => {}
            }
            self.arena.nodes[cloned as usize].obj
        } else {
            o.obj_id
        };
        self.arena.objs[oid as usize].req_mask &= mask;
        if o.has_wide_req {
            if wide_hit_count == 0 {
                self.arena.objs[oid as usize].req_wide.clear();
            } else {
                let epoch = self.arena.next_epoch(o.max_wide_idx);
                for &idx in &self.arena.wide_hits[o.wide_start..] {
                    self.arena.epoch_stamps[(idx - 64) as usize] = epoch;
                }
                let stamps = &self.arena.epoch_stamps;
                self.arena.objs[oid as usize]
                    .req_wide
                    .retain(|&idx| stamps.get((idx - 64) as usize) == Some(&epoch));
            }
            self.arena.wide_hits.truncate(o.wide_start);
        }
    }
}

pub(crate) fn run_c6b_block<const COUNT: bool>(
    rows: &[String],
    ndjson: bool,
    wrap: Option<&str>,
) -> CtorPrimitives {
    let mut p = CtorPrimitives::default();
    let mut arena = C6bArena::new();
    let wrap_child = wrap.map(|field| {
        let oid = arena.ensure_obj(arena.root);
        let c = arena.alloc_node_with_scalars(0);
        arena.objs[oid as usize].insert_new(&mut arena.slab, field.as_bytes(), 0, None, c);
        arena.objs[oid as usize].req_mask = 1;
        arena.objs[oid as usize].initialized = true;
        c
    });
    for r in rows {
        if let Some(Some(text)) = prep_row_pub(r, ndjson, wrap) {
            let mut stack = std::mem::take(&mut arena.stack);
            let mut match_stack = std::mem::take(&mut arena.match_stack);
            stack.clear();
            match_stack.clear();
            let root_target = wrap_child.unwrap_or(arena.root);
            let mut sink = C6bSink::<COUNT> {
                arena: &mut arena,
                p: &mut p,
                text,
                stack,
                match_stack,
                match_anchor: None,
                root_target,
            };
            let ok = read(text, &mut sink).is_ok();
            let C6bSink {
                stack, match_stack, ..
            } = sink;
            arena.stack = stack;
            arena.match_stack = match_stack;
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
// C6c: DirectSlotArena (Refined winning exact constructor:
//   - 12B CompactProp, 8B CompactTagWideTable (2x denser cache lines)
//   - 0..32 canonical scalar singletons + cached `resolved_child` on ObjFrame
//     (6-instruction zero-dereference scalar fast path!)
//   - Zero-store slot-hit path + `in_order` required-bitmask elision
//   - Per-visit adaptive `try_slot` with periodic re-probe (no permanent lockoff!))
// ============================================================================

#[derive(Clone)]
pub(crate) struct TagWideTable {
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
    pub(crate) fn find_or_slot<const COUNT: bool>(
        &self,
        slab: &KeySlab,
        props: &[CompactProp],
        kb: &[u8],
        h: u64,
        p: &mut CtorPrimitives,
    ) -> Result<usize, usize> {
        let mask = self.slots.len() - 1;
        let tag = (h >> 32) as u32;
        let mut pos = (h as usize) & mask;
        loop {
            if COUNT {
                p.wide_table_probes += 1;
            }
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
    pub(crate) fn insert_at(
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
        let new_cap = self.slots.len() * 2;
        let mask = new_cap - 1;
        let mut next = vec![(0u32, NONE); new_cap];
        for (i, pr) in props.iter().enumerate() {
            let h = fx_hash_bytes(slab.slice(pr.off, pr.len));
            let tag = (h >> 32) as u32;
            let mut pos = (h as usize) & mask;
            while next[pos].1 != NONE {
                pos = (pos + 1) & mask;
            }
            next[pos] = (tag, i as u32);
        }
        self.slots = next;
    }
}

/// Tentative `ORD_ARR_OBJ` when a bare `{}` and an array are both first seen on the same node
/// in the SAME row (`RowStates::schema_order` places non-bare `List` before bare `Object({})`,
/// unless the object gains a property later in that same row).
pub(crate) const ORD_ARR_OBJ_BARE_SAME_ROW: u8 = 5;

#[derive(Clone)]
pub(crate) struct C6cObj {
    pub(crate) props: Vec<CompactProp>,
    pub(crate) req_mask: u64,
    pub(crate) req_wide: Vec<u32>,
    pub(crate) wide_table: Option<Box<TagWideTable>>,
    pub(crate) initialized: bool,
    pub(crate) wide_miss_streak: u8,
    pub(crate) wide_probe_tick: u8,
    pub(crate) first_row: u32,
}

impl C6cObj {
    #[inline]
    pub(crate) fn new() -> Self {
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
    pub(crate) fn has_any_required(&self) -> bool {
        self.req_mask != 0 || !self.req_wide.is_empty()
    }

    #[inline]
    pub(crate) fn find_miss<const COUNT: bool>(
        &self,
        slab: &KeySlab,
        kb: &[u8],
        skip_hint: usize,
        p: &mut CtorPrimitives,
    ) -> Result<usize, (u64, Option<usize>)> {
        if let Some(wt) = &self.wide_table {
            if COUNT {
                p.key_hashes += 1;
            }
            let h = fx_hash_bytes(kb);
            return match wt.find_or_slot::<COUNT>(slab, &self.props, kb, h, p) {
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
    pub(crate) fn insert_new(
        &mut self,
        slab: &mut KeySlab,
        kb: &[u8],
        h: u64,
        slot_pos: Option<usize>,
        child: NodeId,
    ) -> usize {
        let idx = self.props.len();
        let (off, len) = slab.push(kb);
        self.props.push(CompactProp { off, len, child });
        if let Some(wt) = &mut self.wide_table {
            if let Some(sp) = slot_pos {
                wt.insert_at(slab, &self.props, sp, h, idx as u32);
            } else {
                let hh = if h != 0 { h } else { fx_hash_bytes(kb) };
                let mut dummy = CtorPrimitives::default();
                if let Err(sp) = wt.find_or_slot::<false>(slab, &self.props, kb, hh, &mut dummy) {
                    wt.insert_at(slab, &self.props, sp, hh, idx as u32);
                }
            }
        } else if self.props.len() > WIDE {
            self.wide_table = Some(Box::new(TagWideTable::from_props(slab, &self.props)));
        }
        idx
    }
}

/// Dynamic container/mixed node for `DirectSlotArena`, adding O(1) same-row object/list
/// stamps for exact `LONG_LIST` mixed detection without subtree walks.
/// Pure-scalar leaves (`0..FIRST_DYNAMIC_NODE`) remain zero-allocation canonical singletons.
#[derive(Clone, Copy, Debug)]
pub(crate) struct DirectNode {
    pub(crate) scalars: u8,
    pub(crate) ord: u8,
    pub(crate) obj: ObjId,
    pub(crate) arr: NodeId,
    pub(crate) object_row: u32,
    pub(crate) list_row: u32,
}

impl DirectNode {
    #[inline]
    pub(crate) const fn empty() -> Self {
        Self {
            scalars: 0,
            ord: ORD_NONE,
            obj: NONE,
            arr: NONE,
            object_row: 0,
            list_row: 0,
        }
    }

    #[inline]
    pub(crate) const fn from_scalars(scalars: u8) -> Self {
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
    pub(crate) fn pure_ord(self) -> u8 {
        self.ord & ORD_MASK
    }

    #[inline]
    pub(crate) fn record_obj(&mut self) {
        let base = self.ord & ORD_MASK;
        let next = match base {
            ORD_NONE => ORD_OBJ,
            ORD_ARR => ORD_ARR_OBJ,
            other => other,
        };
        self.ord = (self.ord & FLAG_SHARED) | next;
    }

    #[inline]
    pub(crate) fn record_arr(&mut self) {
        let base = self.ord & ORD_MASK;
        let next = match base {
            ORD_NONE => ORD_ARR,
            ORD_OBJ => ORD_OBJ_ARR,
            other => other,
        };
        self.ord = (self.ord & FLAG_SHARED) | next;
    }
}

/// Frozen cheap copy-explosion guard constants (see `PR336-QUALIFICATION-FREEZE.md`).
const GUARD_SMALL_EQUIV: usize = 4096;
const GUARD_COPIES: usize = 8;

/// Stack-resident open object frame for `DirectSlotSink` (zero heap `Vec` push/pop).
struct DirectOpenObj {
    node_id: NodeId,
    obj_id: ObjId,
    member_pos: u32,
    wide_start: u32,
    max_wide_idx: u32,
    req_need: u8,
    flags: u8, // bit0=was_init, bit1=track_req, bit2=has_wide_req, bit3=in_order, bit4=try_slot, bit5=had_slot_hit, bit6=close_fast_skip
    row_mask: u64,
}

const OF_WAS_INIT: u8 = 1 << 0;
const OF_TRACK_REQ: u8 = 1 << 1;
const OF_HAS_WIDE_REQ: u8 = 1 << 2;
const OF_IN_ORDER: u8 = 1 << 3;
const OF_TRY_SLOT: u8 = 1 << 4;
const OF_HAD_SLOT_HIT: u8 = 1 << 5;
const OF_CLOSE_FAST_SKIP: u8 = 1 << 6;

/// Stack-resident open list frame for `DirectSlotSink`.
struct DirectOpenList {
    parent_node: NodeId,
    mixed: u32,
}

const TARGET_PROP: u8 = 0;
const TARGET_LIST: u8 = 1;
const TARGET_ROOT: u8 = 2;

pub(crate) struct DirectSlotArena {
    pub(crate) slab: KeySlab,
    pub(crate) nodes: Vec<DirectNode>,
    pub(crate) objs: Vec<C6cObj>,
    pub(crate) root: NodeId,
    pub(crate) rows_seen: usize,
    pub(crate) equiv_nodes: usize,
    looked_at_equiv: usize,
    looked_at_node: usize,
    cur_row_id: u32,
    epoch: u32,
    epoch_stamps: Vec<u32>,
    wide_hits: Vec<u32>,
    esc_buf: String,
}

impl DirectSlotArena {
    pub(crate) fn new() -> Self {
        let mut nodes = Vec::with_capacity(64);
        for mask in 0..FIRST_DYNAMIC_NODE {
            nodes.push(DirectNode::from_scalars(mask as u8));
        }
        let root = nodes.len() as NodeId;
        nodes.push(DirectNode::empty());
        Self {
            slab: KeySlab::new(),
            nodes,
            objs: Vec::with_capacity(32),
            root,
            rows_seen: 0,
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
    pub(crate) fn alloc_node_with_scalars(&mut self, scalars: u8) -> NodeId {
        let id = self.nodes.len() as NodeId;
        self.nodes.push(DirectNode::from_scalars(scalars));
        self.equiv_nodes += 1;
        id
    }

    #[inline(always)]
    pub(crate) fn ensure_obj(&mut self, nid: NodeId) -> ObjId {
        let cur = self.nodes[nid as usize].obj;
        if cur != NONE {
            return cur;
        }
        self.alloc_obj_at(nid)
    }

    #[cold]
    fn alloc_obj_at(&mut self, nid: NodeId) -> ObjId {
        let oid = self.objs.len() as ObjId;
        let mut obj = C6cObj::new();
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
        self.nodes[nid as usize].arr = 0;
        let obj_id = self.nodes[nid as usize].obj;
        if self.cur_row_id != 0
            && obj_id != NONE
            && self.nodes[nid as usize].pure_ord() == ORD_OBJ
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
        if self.cur_row_id != 0
            && self.nodes[nid as usize].pure_ord() == ORD_ARR_OBJ_BARE_SAME_ROW
        {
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

    /// Frozen cheap copy-explosion guard (`PR336-QUALIFICATION-FREEZE.md` §2.4):
    /// fires only at doubling checkpoints (`equiv_nodes >= max(4096, looked_at_equiv * 2)`)
    /// and hashes ONLY newly added dynamic container nodes (3x-29x fewer iterations than
    /// full-node hashing because scalar leaves are canonical `0..32`).
    #[inline]
    pub(crate) fn has_copy_explosion(&mut self) -> bool {
        if self.equiv_nodes < GUARD_SMALL_EQUIV.max(self.looked_at_equiv * 2) {
            return false;
        }
        self.check_copy_explosion_cold()
    }

    #[cold]
    fn check_copy_explosion_cold(&mut self) -> bool {
        use rustc_hash::{FxHashSet, FxHasher};
        use std::hash::{Hash, Hasher};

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
            node.pure_ord().hash(&mut h);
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

    #[inline]
    pub(crate) fn enter_merge_mode(&mut self) {
        self.cur_row_id = 0;
    }

    /// Ingest a single pre-validated JSON row text into `target_node` (either `root` or `wrap_child`).
    pub(crate) fn ingest_row_text<const COUNT: bool>(
        &mut self,
        text: &str,
        target_node: NodeId,
        track_same_row_bare: bool,
        p: &mut CtorPrimitives,
    ) -> Result<(), Invalid> {
        if track_same_row_bare {
            self.cur_row_id = self.cur_row_id.wrapping_add(1);
            if self.cur_row_id == 0 {
                self.cur_row_id = 1;
            }
        } else {
            self.cur_row_id = 0;
        }
        self.wide_hits.clear();
        let mut sink = DirectSlotSink::<COUNT> {
            arena: self,
            p,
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
        if res.is_ok() {
            self.rows_seen += 1;
        }
        res
    }
}

struct DirectSlotSink<'a, 't, const COUNT: bool> {
    arena: &'a mut DirectSlotArena,
    p: &'a mut CtorPrimitives,
    text: &'t str,
    mixed: u32,
    bailed: bool,
    // Register-resident value target (zero heap stack indexing on hits)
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

impl<const COUNT: bool> DirectSlotSink<'_, '_, COUNT> {
    #[cold]
    fn write_back_scalar(&mut self, next: NodeId) {
        self.target_child = next;
        match self.target_kind {
            TARGET_PROP => {
                self.arena.objs[self.parent_id as usize].props[self.prop_idx as usize].child =
                    next;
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
    fn insert_new_scalar(&mut self, bit: u8) {
        if self.bailed {
            self.target_child = 31;
            return;
        }
        if COUNT {
            self.p.proto_share_hits += 1;
        }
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
            bit as NodeId,
        );
        self.arena.equiv_nodes += 1;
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
            self.target_child = 31;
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
        self.insert_new_scalar(bit);
    }

    #[cold]
    fn insert_new_container(&mut self) -> NodeId {
        if self.bailed {
            self.target_child = 31;
            return self.arena.root;
        }
        let dyn_id = self.arena.alloc_node_with_scalars(0);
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
            dyn_id,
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
            self.target_child = 31;
            return self.arena.root;
        }
        self.target_child = dyn_id;
        dyn_id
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
            self.target_child = 31;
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
        self.insert_new_container()
    }

    #[cold]
    fn key_miss(&mut self, o: &mut DirectOpenObj, hint: usize, s: u32, e: u32, escaped: bool) {
        if self.bailed {
            self.target_child = 31;
            return;
        }
        let kb: &[u8] = if escaped {
            self.arena.esc_buf = unescape(&self.text[s as usize..e as usize]);
            self.arena.esc_buf.as_bytes()
        } else {
            &self.text.as_bytes()[s as usize..e as usize]
        };
        let obj = &self.arena.objs[o.obj_id as usize];
        let skip_hint = if !escaped && (o.flags & OF_TRY_SLOT) != 0 {
            hint
        } else {
            usize::MAX
        };
        if obj.wide_table.is_some() {
            o.flags &= !OF_TRY_SLOT;
        }
        match obj.find_miss::<COUNT>(&self.arena.slab, kb, skip_hint, self.p) {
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
    fn close_object_cold(&mut self, o: DirectOpenObj) {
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
            if COUNT {
                self.p.template_obj_hits += 1;
            }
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

impl<const COUNT: bool> Sink for DirectSlotSink<'_, '_, COUNT> {
    type Value = ();
    type List = DirectOpenList;
    type Object = DirectOpenObj;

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
    fn open_list(&mut self) -> DirectOpenList {
        let nid = self.target_dynamic_node();
        let saved_mixed = self.mixed;
        let row = self.arena.cur_row_id;
        if row != 0 {
            let n = &mut self.arena.nodes[nid as usize];
            n.list_row = row;
            self.mixed += u32::from(n.object_row == row);
        }
        let items = self.arena.ensure_arr(nid);
        self.target_child = items;
        self.target_kind = TARGET_LIST;
        self.parent_id = nid;
        DirectOpenList {
            parent_node: nid,
            mixed: saved_mixed,
        }
    }
    #[inline]
    fn item(&mut self, list: &mut DirectOpenList, _: ()) {
        self.target_child = self.arena.nodes[list.parent_node as usize].arr;
        self.target_kind = TARGET_LIST;
        self.parent_id = list.parent_node;
    }
    #[inline]
    fn close_list(&mut self, list: DirectOpenList, len: u32) -> Result<(), Invalid> {
        if self.bailed || (len as usize >= LONG_LIST && self.mixed != list.mixed) {
            return Err(Invalid);
        }
        Ok(())
    }
    #[inline]
    fn open_object(&mut self) -> DirectOpenObj {
        let nid = self.target_dynamic_node();
        let oid = self.arena.ensure_obj(nid);
        let row = self.arena.cur_row_id;
        if row != 0 {
            let n = &mut self.arena.nodes[nid as usize];
            n.object_row = row;
            self.mixed += u32::from(n.list_row == row);
        }
        let obj = &mut self.arena.objs[oid as usize];
        let mut flags = 0u8;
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
                    flags |= OF_TRY_SLOT;
                }
            } else {
                flags |= OF_TRY_SLOT;
                if !has_wide_req {
                    flags |= OF_CLOSE_FAST_SKIP;
                }
            }
        }
        DirectOpenObj {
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
    fn key(&mut self, o: &mut DirectOpenObj, s: u32, e: u32, escaped: bool) {
        if COUNT {
            self.p.total_keys += 1;
        }
        let hint = o.member_pos as usize;
        o.member_pos = (hint + 1) as u32;
        if !escaped && (o.flags & OF_TRY_SLOT) != 0 {
            let obj = &self.arena.objs[o.obj_id as usize];
            if hint < obj.props.len() {
                let pr = obj.props[hint];
                let raw = &self.text.as_bytes()[s as usize..e as usize];
                if self.arena.slab.eq_at(pr.off, pr.len, raw) {
                    if COUNT {
                        self.p.local_slot_hits += 1;
                    }
                    self.target_child = pr.child;
                    self.target_kind = TARGET_PROP;
                    self.parent_id = o.obj_id;
                    self.prop_idx = hint as u32;
                    o.flags |= OF_HAD_SLOT_HIT;
                    if (o.flags & (OF_IN_ORDER | OF_TRACK_REQ)) == OF_TRACK_REQ {
                        if hint < 64 {
                            o.row_mask |= 1u64 << hint;
                        } else if (o.flags & OF_HAS_WIDE_REQ) != 0 {
                            let wi = (hint - 64) as u32;
                            if wi > o.max_wide_idx {
                                o.max_wide_idx = wi;
                            }
                            self.arena.wide_hits.push(hint as u32);
                        }
                    }
                    return;
                }
            }
        }
        self.key_miss(o, hint, s, e, escaped);
    }
    #[inline]
    fn member(&mut self, _: &mut DirectOpenObj, _: ()) {}
    #[inline(always)]
    fn close_object(&mut self, o: DirectOpenObj, _: u32, _: bool) {
        if !COUNT && (o.flags & OF_CLOSE_FAST_SKIP) != 0 && o.member_pos >= o.req_need as u32 {
            return;
        }
        self.close_object_cold(o);
    }
}

pub(crate) fn run_c6c_block<const COUNT: bool>(
    rows: &[String],
    ndjson: bool,
    wrap: Option<&str>,
) -> CtorPrimitives {
    let mut p = CtorPrimitives::default();
    let mut arena = DirectSlotArena::new();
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
        if let Some(Some(text)) = prep_row_pub(r, ndjson, wrap) {
            if arena
                .ingest_row_text::<COUNT>(text, target, true, &mut p)
                .is_ok()
            {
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

