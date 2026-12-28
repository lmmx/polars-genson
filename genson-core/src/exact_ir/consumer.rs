//! Exact end-to-end consumer ONLY for the frozen winning `DirectSlotIR` (`C6c`)
//! plus a matched `S1_in_place_ref` reference arm (reproducing `9feb4328`) and
//! `baseline_master` (unmodified shipped `infer_json_schema_from_strings`).
//!
//! Strictly gated behind `--features exact-ir`. Zero `unsafe`. Zero default changes.

use crate::dag::{kw, Dag, Id, ObjBuf, Sym};
use crate::exact_ir::c6_ctor::{DirectSlotArena, FIRST_DYNAMIC_NODE, ORD_ARR_OBJ_BARE_SAME_ROW};
use crate::exact_ir::constructors::{
    prep_row_pub, CtorPrimitives, KeyId, NodeId, ObjId, S1Arena, BIT_BOOL, BIT_FLOAT, BIT_INT,
    BIT_NULL, BIT_STR, NONE, ORD_ARR, ORD_ARR_OBJ, ORD_OBJ, ORD_OBJ_ARR,
};
use crate::schema::{infer_json_schema_from_strings, reorder_unions, OnDag};
use crate::{SchemaInferenceConfig, SchemaInferenceResult};
use rayon::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet};
use serde_json::Value;

const DEFAULT_SCHEMA_URI: &str = "http://json-schema.org/schema#";

/// Build a 32-entry lookup table of DAG `Id`s for every 5-bit pure-scalar combination (`0..32`).
fn build_scalar_dag_cache(dag: &mut Dag) -> [Id; 32] {
    let mut cache = [0u32; 32];
    for mask in 0u8..32 {
        cache[mask as usize] = emit_scalars_to_dag(mask, false, dag);
    }
    cache
}

/// Emit collapsed scalar schema (plus optional bare empty object `{"type": "object"}`)
/// in exact alphabetical order matching `SchemaNode::to_dag` (`node.rs:610-637`).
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

fn wrap_root_schema_uri(dag: &mut Dag, root_id: Id, schema_uri: Option<&str>) -> Id {
    let emitted = match schema_uri {
        None | Some("NULL") => None,
        Some("AUTO") => Some(DEFAULT_SCHEMA_URI),
        Some(u) => Some(u),
    };
    let Some(uri) = emitted else {
        return root_id;
    };
    let uri_id = dag.str(uri);
    let mut out = ObjBuf::default();
    out.insert(kw::SCHEMA, uri_id);
    if let Some(obj) = dag.as_object(root_id) {
        let entries = obj.to_vec();
        for (k, v) in entries {
            out.insert(k, v);
        }
    }
    out.build(dag)
}

// ============================================================================
// DirectSlotArena (`C6c`) Exact Consumer: Block Ingest + Cross-Block Merge + to_dag
// ============================================================================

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
    let h = crate::exact_ir::constructors::fx_hash_bytes(kb);
    ((h ^ (h >> 21)) as usize) & DAG_KEY_CACHE_MASK
}

impl DirectSlotArena {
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

    pub(crate) fn ingest_block<S: AsRef<str>>(
        rows: &[S],
        ndjson: bool,
        wrap: Option<&str>,
        track_same_row_bare: bool,
    ) -> Option<Self> {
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
            let text = match prep_row_pub(r.as_ref(), ndjson, wrap)? {
                Some(t) => t,
                None => continue,
            };
            arena
                .ingest_row_text::<false>(text, target, track_same_row_bare, &mut p)
                .ok()?;
            if arena.has_copy_explosion() {
                return None;
            }
        }
        Some(arena)
    }

    /// Deep-clone a subtree from `src` into `self` when `self` did not yet have this branch.
    fn clone_from(&mut self, src: &DirectSlotArena, sid: NodeId) -> NodeId {
        if sid < FIRST_DYNAMIC_NODE {
            return sid;
        }
        let sn = src.nodes[sid as usize];
        let dst = self.alloc_node_with_scalars(sn.scalars);
        self.nodes[dst as usize].ord = sn.pure_ord();
        if sn.obj != NONE {
            let src_oid = sn.obj;
            let dst_oid = self.objs.len() as ObjId;
            self.objs.push(crate::exact_ir::c6_ctor::C6cObj::new());
            self.nodes[dst as usize].obj = dst_oid;
            let prop_len = src.objs[src_oid as usize].props.len();
            self.objs[dst_oid as usize].props.reserve(prop_len);
            for i in 0..prop_len {
                let pr = src.objs[src_oid as usize].props[i];
                let kb = src.slab.slice(pr.off, pr.len);
                let cloned_child = self.clone_from(src, pr.child);
                if cloned_child < FIRST_DYNAMIC_NODE {
                    self.equiv_nodes += 1;
                }
                self.objs[dst_oid as usize].insert_new(&mut self.slab, kb, 0, None, cloned_child);
            }
            let sobj = &src.objs[src_oid as usize];
            let dobj = &mut self.objs[dst_oid as usize];
            dobj.req_mask = sobj.req_mask;
            dobj.req_wide = sobj.req_wide.clone();
            dobj.initialized = sobj.initialized;
        }
        if sn.arr != NONE {
            let cloned_items = self.clone_from(src, sn.arr);
            if cloned_items < FIRST_DYNAMIC_NODE {
                self.equiv_nodes += 1;
            }
            self.nodes[dst as usize].arr = cloned_items;
        }
        dst
    }

    /// Exact associative left-regular-band merge of `src` subtree `sid` into `self` node `dst`.
    /// Preserves first-seen property order, required-key intersection, empty-object semantics,
    /// numeric widening, and container `anyOf` order (`ORD_OBJ_ARR` vs `ORD_ARR_OBJ`).
    pub(crate) fn merge_from(&mut self, src: &DirectSlotArena) {
        if src.rows_seen == 0 {
            return;
        }
        self.enter_merge_mode();
        self.root = self.merge_node(self.root, src, src.root);
        self.rows_seen += src.rows_seen;
    }

    fn merge_node(&mut self, dst: NodeId, src: &DirectSlotArena, sid: NodeId) -> NodeId {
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
        match sn.pure_ord() {
            ORD_OBJ => {
                if sn.obj != NONE {
                    self.merge_obj_into_node(dst, src, sn.obj);
                }
            }
            ORD_ARR => {
                if sn.arr != NONE {
                    self.merge_arr_into_node(dst, src, sn.arr);
                }
            }
            ORD_OBJ_ARR => {
                if sn.obj != NONE {
                    self.merge_obj_into_node(dst, src, sn.obj);
                }
                if sn.arr != NONE {
                    self.merge_arr_into_node(dst, src, sn.arr);
                }
            }
            ORD_ARR_OBJ | ORD_ARR_OBJ_BARE_SAME_ROW => {
                if sn.arr != NONE {
                    self.merge_arr_into_node(dst, src, sn.arr);
                }
                if sn.obj != NONE {
                    self.merge_obj_into_node(dst, src, sn.obj);
                }
            }
            _ => {}
        }
        dst
    }

    fn merge_arr_into_node(&mut self, dst: NodeId, src: &DirectSlotArena, src_items: NodeId) {
        let dst_items = self.ensure_arr(dst);
        let merged = self.merge_node(dst_items, src, src_items);
        self.nodes[dst as usize].arr = merged;
    }

    fn merge_obj_into_node(&mut self, dst: NodeId, src: &DirectSlotArena, src_oid: ObjId) {
        let dst_had_obj = self.nodes[dst as usize].obj != NONE;
        let dst_oid = self.ensure_obj(dst);
        let sobj = &src.objs[src_oid as usize];
        if !dst_had_obj || !self.objs[dst_oid as usize].initialized {
            // `dst` had no object yet: copy `src` object verbatim
            self.objs[dst_oid as usize].props.reserve(sobj.props.len());
            for i in 0..sobj.props.len() {
                let pr = sobj.props[i];
                let kb = src.slab.slice(pr.off, pr.len);
                let cloned = self.clone_from(src, pr.child);
                if cloned < FIRST_DYNAMIC_NODE {
                    self.equiv_nodes += 1;
                }
                self.objs[dst_oid as usize].insert_new(&mut self.slab, kb, 0, None, cloned);
            }
            let dobj = &mut self.objs[dst_oid as usize];
            dobj.req_mask = sobj.req_mask;
            dobj.req_wide = sobj.req_wide.clone();
            dobj.initialized = sobj.initialized;
            return;
        }
        if !sobj.initialized {
            return;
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
        let mut dummy = CtorPrimitives::default();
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
                    let skip = if next < dobj.props.len() {
                        next
                    } else {
                        usize::MAX
                    };
                    dobj.find_miss::<false>(&self.slab, kb, skip, &mut dummy)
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
                    let cloned = self.clone_from(src, pr.child);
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

    /// Emit the merged `DirectSlotArena` directly into `Dag` in exact CE1 keyword order,
    /// using a 2048-slot direct-mapped byte cache to eliminate repeated UTF-8 validation
    /// and `Dag::sym` hashing across objects.
    pub(crate) fn to_dag(
        &self,
        dag: &mut Dag,
        schema_uri: Option<&str>,
        ce1_props_first: bool,
    ) -> Id {
        let scalar_cache = build_scalar_dag_cache(dag);
        let mut key_cache = vec![
            DagKeySlot {
                off: 0,
                len: u32::MAX,
                sym: kw::EMPTY,
            };
            DAG_KEY_CACHE_LEN
        ];
        let root_id =
            self.node_to_dag(self.root, dag, &scalar_cache, &mut key_cache, ce1_props_first);
        wrap_root_schema_uri(dag, root_id, schema_uri)
    }

    fn obj_to_dag(
        &self,
        oid: ObjId,
        dag: &mut Dag,
        scalar_cache: &[Id; 32],
        key_cache: &mut [DagKeySlot],
        ce1_props_first: bool,
    ) -> Id {
        let obj = &self.objs[oid as usize];
        let start = dag.entries.len();
        let object_sym = dag.string(kw::OBJECT);
        if !ce1_props_first {
            dag.entries.push((kw::TYPE, object_sym));
        }
        if !obj.props.is_empty() {
            let pstart = dag.entries.len();
            for pr in &obj.props {
                let child_id =
                    self.node_to_dag(pr.child, dag, scalar_cache, key_cache, ce1_props_first);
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
        if ce1_props_first {
            dag.entries.push((kw::TYPE, object_sym));
        }
        dag.object_from(start)
    }

    fn arr_to_dag(
        &self,
        items_nid: NodeId,
        dag: &mut Dag,
        scalar_cache: &[Id; 32],
        key_cache: &mut [DagKeySlot],
        ce1_props_first: bool,
    ) -> Id {
        let items_id =
            self.node_to_dag(items_nid, dag, scalar_cache, key_cache, ce1_props_first);
        let arr_sym = dag.string(kw::ARRAY);
        dag.object(&[(kw::TYPE, arr_sym), (kw::ITEMS, items_id)])
    }

    fn node_to_dag(
        &self,
        nid: NodeId,
        dag: &mut Dag,
        scalar_cache: &[Id; 32],
        key_cache: &mut [DagKeySlot],
        ce1_props_first: bool,
    ) -> Id {
        if nid < FIRST_DYNAMIC_NODE {
            return scalar_cache[nid as usize];
        }
        let n = self.nodes[nid as usize];
        let bare_obj = n.obj != NONE && self.objs[n.obj as usize].props.is_empty();
        let non_empty_obj = n.obj != NONE && !bare_obj;
        let has_arr = n.arr != NONE;
        let has_scalars_or_bare = n.scalars != 0 || bare_obj;

        // Fast path: single strategy (99%+ of nodes)
        if non_empty_obj && !has_arr && !has_scalars_or_bare {
            return self.obj_to_dag(n.obj, dag, scalar_cache, key_cache, ce1_props_first);
        }
        if has_arr && !non_empty_obj && !has_scalars_or_bare {
            return self.arr_to_dag(n.arr, dag, scalar_cache, key_cache, ce1_props_first);
        }
        if !non_empty_obj && !has_arr {
            return emit_scalars_to_dag(n.scalars, bare_obj, dag);
        }

        // Mixed `anyOf`: emit non-scalar containers in exact `pure_ord()` order, collapsed scalars LAST!
        let mut items = [0 as Id; 3];
        let mut count = 0usize;
        match n.pure_ord() {
            ORD_OBJ => {
                if non_empty_obj {
                    items[count] =
                        self.obj_to_dag(n.obj, dag, scalar_cache, key_cache, ce1_props_first);
                    count += 1;
                }
            }
            ORD_ARR => {
                if has_arr {
                    items[count] =
                        self.arr_to_dag(n.arr, dag, scalar_cache, key_cache, ce1_props_first);
                    count += 1;
                }
            }
            ORD_OBJ_ARR => {
                if non_empty_obj {
                    items[count] =
                        self.obj_to_dag(n.obj, dag, scalar_cache, key_cache, ce1_props_first);
                    count += 1;
                }
                if has_arr {
                    items[count] =
                        self.arr_to_dag(n.arr, dag, scalar_cache, key_cache, ce1_props_first);
                    count += 1;
                }
            }
            ORD_ARR_OBJ | ORD_ARR_OBJ_BARE_SAME_ROW => {
                if has_arr {
                    items[count] =
                        self.arr_to_dag(n.arr, dag, scalar_cache, key_cache, ce1_props_first);
                    count += 1;
                }
                if non_empty_obj {
                    items[count] =
                        self.obj_to_dag(n.obj, dag, scalar_cache, key_cache, ce1_props_first);
                    count += 1;
                }
            }
            _ => {}
        }
        if has_scalars_or_bare {
            items[count] = emit_scalars_to_dag(n.scalars, bare_obj, dag);
            count += 1;
        }
        match count {
            0 => dag.object(&[]),
            1 => items[0],
            _ => {
                let any_of = dag.array(&items[..count]);
                dag.object(&[(kw::ANY_OF, any_of)])
            }
        }
    }
}

// ============================================================================
// Matched `S1_in_place_ref` Reference Arm (reproducing `9feb4328` on this VM)
// ============================================================================

impl S1Arena {
    fn remap_key(&mut self, src: &S1Arena, k: KeyId, map: &mut FxHashMap<KeyId, KeyId>) -> KeyId {
        if let Some(&dk) = map.get(&k) {
            return dk;
        }
        let mut dummy = CtorPrimitives::default();
        let dk = self.keys.intern_bytes::<false>(src.keys.key_bytes(k), &mut dummy);
        map.insert(k, dk);
        dk
    }

    pub(crate) fn merge_from(&mut self, src: &S1Arena) {
        self.enter_merge_mode();
        let mut key_map = FxHashMap::default();
        self.merge_node(self.root, src, src.root, &mut key_map);
    }

    fn merge_node(
        &mut self,
        dst: NodeId,
        src: &S1Arena,
        sid: NodeId,
        key_map: &mut FxHashMap<KeyId, KeyId>,
    ) {
        let sn = src.nodes[sid as usize];
        if (sn.scalars & BIT_FLOAT) != 0 {
            self.nodes[dst as usize].add_scalar(BIT_FLOAT);
        } else if (sn.scalars & BIT_INT) != 0 {
            self.nodes[dst as usize].add_scalar(BIT_INT);
        }
        self.nodes[dst as usize].scalars |= sn.scalars & !(BIT_INT | BIT_FLOAT);

        let ord = sn.compound_order & 0x7F;
        match ord {
            ORD_OBJ => {
                if sn.obj != NONE {
                    self.merge_obj(dst, src, sn.obj, key_map);
                }
            }
            ORD_ARR => {
                if sn.arr != NONE {
                    let da = self.ensure_arr(dst);
                    self.merge_node(da, src, sn.arr, key_map);
                }
            }
            ORD_OBJ_ARR => {
                if sn.obj != NONE {
                    self.merge_obj(dst, src, sn.obj, key_map);
                }
                if sn.arr != NONE {
                    let da = self.ensure_arr(dst);
                    self.merge_node(da, src, sn.arr, key_map);
                }
            }
            ORD_ARR_OBJ | ORD_ARR_OBJ_BARE_SAME_ROW => {
                if sn.arr != NONE {
                    let da = self.ensure_arr(dst);
                    self.merge_node(da, src, sn.arr, key_map);
                }
                if sn.obj != NONE {
                    self.merge_obj(dst, src, sn.obj, key_map);
                }
            }
            _ => {}
        }
    }

    fn merge_obj(
        &mut self,
        dst: NodeId,
        src: &S1Arena,
        src_oid: ObjId,
        key_map: &mut FxHashMap<KeyId, KeyId>,
    ) {
        let dst_had_obj = self.nodes[dst as usize].obj != NONE;
        let dst_oid = self.ensure_obj(dst);
        let sobj = &src.objs[src_oid as usize];
        if !dst_had_obj || !self.objs[dst_oid as usize].initialized {
            for &(sk, sc) in &sobj.props {
                let dk = self.remap_key(src, sk, key_map);
                let dc = self.alloc_node();
                self.objs[dst_oid as usize].insert_prop(dk, dc);
                self.merge_node(dc, src, sc, key_map);
            }
            let dobj = &mut self.objs[dst_oid as usize];
            dobj.req_mask = sobj.req_mask;
            dobj.req_wide = sobj.req_wide.clone();
            dobj.initialized = sobj.initialized;
            return;
        }
        if !sobj.initialized {
            return;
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
        let mut dummy = CtorPrimitives::default();

        for (src_idx, &(sk, sc)) in sobj.props.iter().enumerate() {
            let dk = self.remap_key(src, sk, key_map);
            let found = self.objs[dst_oid as usize].find_prop::<false>(dk, src_idx, &mut dummy);
            match found {
                Some(dst_idx) => {
                    let dc = self.objs[dst_oid as usize].props[dst_idx].1;
                    self.merge_node(dc, src, sc, key_map);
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
                None => {
                    let dc = self.alloc_node();
                    self.objs[dst_oid as usize].insert_prop(dk, dc);
                    self.merge_node(dc, src, sc, key_map);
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

    pub(crate) fn to_dag(
        &self,
        dag: &mut Dag,
        schema_uri: Option<&str>,
        ce1_props_first: bool,
    ) -> Id {
        let mut sym_cache: Vec<Sym> = vec![Sym::MAX; self.keys.len()];
        let root_id = self.node_to_dag(self.root, dag, &mut sym_cache, ce1_props_first);
        wrap_root_schema_uri(dag, root_id, schema_uri)
    }

    #[inline]
    fn key_sym(&self, k: KeyId, dag: &mut Dag, sym_cache: &mut [Sym]) -> Sym {
        let s = sym_cache[k as usize];
        if s != Sym::MAX {
            return s;
        }
        let name = std::str::from_utf8(self.keys.key_bytes(k)).expect("valid UTF-8 key");
        let sym = dag.sym(name);
        sym_cache[k as usize] = sym;
        sym
    }

    fn obj_to_dag(
        &self,
        oid: ObjId,
        dag: &mut Dag,
        sym_cache: &mut [Sym],
        ce1_props_first: bool,
    ) -> Id {
        let obj = &self.objs[oid as usize];
        let start = dag.entries.len();
        let object_sym = dag.string(kw::OBJECT);
        if !ce1_props_first {
            dag.entries.push((kw::TYPE, object_sym));
        }
        if !obj.props.is_empty() {
            let pstart = dag.entries.len();
            for &(k, c) in &obj.props {
                let child_id = self.node_to_dag(c, dag, sym_cache, ce1_props_first);
                let ksym = self.key_sym(k, dag, sym_cache);
                dag.entries.push((ksym, child_id));
            }
            let props_id = dag.object_from(pstart);
            dag.entries.push((kw::PROPERTIES, props_id));
        }
        if obj.has_any_required() {
            let rstart = dag.items.len();
            let mut m = obj.req_mask;
            while m != 0 {
                let idx = m.trailing_zeros() as usize;
                m &= m - 1;
                let ksym = self.key_sym(obj.props[idx].0, dag, sym_cache);
                let kid = dag.string(ksym);
                dag.items.push(kid);
            }
            for &idx in &obj.req_wide {
                let ksym = self.key_sym(obj.props[idx as usize].0, dag, sym_cache);
                let kid = dag.string(ksym);
                dag.items.push(kid);
            }
            dag.sort_string_items(rstart);
            let req_id = dag.array_from(rstart);
            dag.entries.push((kw::REQUIRED, req_id));
        }
        if ce1_props_first {
            dag.entries.push((kw::TYPE, object_sym));
        }
        dag.object_from(start)
    }

    fn arr_to_dag(
        &self,
        items_nid: NodeId,
        dag: &mut Dag,
        sym_cache: &mut [Sym],
        ce1_props_first: bool,
    ) -> Id {
        let items_id = self.node_to_dag(items_nid, dag, sym_cache, ce1_props_first);
        let arr_sym = dag.string(kw::ARRAY);
        dag.object(&[(kw::TYPE, arr_sym), (kw::ITEMS, items_id)])
    }

    fn node_to_dag(
        &self,
        nid: NodeId,
        dag: &mut Dag,
        sym_cache: &mut [Sym],
        ce1_props_first: bool,
    ) -> Id {
        let n = self.nodes[nid as usize];
        let bare_obj = n.obj != NONE && self.objs[n.obj as usize].props.is_empty();
        let non_empty_obj = n.obj != NONE && !bare_obj;
        let has_arr = n.arr != NONE;
        let has_scalars_or_bare = n.scalars != 0 || bare_obj;

        if non_empty_obj && !has_arr && !has_scalars_or_bare {
            return self.obj_to_dag(n.obj, dag, sym_cache, ce1_props_first);
        }
        if has_arr && !non_empty_obj && !has_scalars_or_bare {
            return self.arr_to_dag(n.arr, dag, sym_cache, ce1_props_first);
        }
        if !non_empty_obj && !has_arr {
            return emit_scalars_to_dag(n.scalars, bare_obj, dag);
        }

        let mut items = [0 as Id; 3];
        let mut count = 0usize;
        match n.compound_order & 0x7F {
            ORD_OBJ => {
                if non_empty_obj {
                    items[count] = self.obj_to_dag(n.obj, dag, sym_cache, ce1_props_first);
                    count += 1;
                }
            }
            ORD_ARR => {
                if has_arr {
                    items[count] = self.arr_to_dag(n.arr, dag, sym_cache, ce1_props_first);
                    count += 1;
                }
            }
            ORD_OBJ_ARR => {
                if non_empty_obj {
                    items[count] = self.obj_to_dag(n.obj, dag, sym_cache, ce1_props_first);
                    count += 1;
                }
                if has_arr {
                    items[count] = self.arr_to_dag(n.arr, dag, sym_cache, ce1_props_first);
                    count += 1;
                }
            }
            ORD_ARR_OBJ | ORD_ARR_OBJ_BARE_SAME_ROW => {
                if has_arr {
                    items[count] = self.arr_to_dag(n.arr, dag, sym_cache, ce1_props_first);
                    count += 1;
                }
                if non_empty_obj {
                    items[count] = self.obj_to_dag(n.obj, dag, sym_cache, ce1_props_first);
                    count += 1;
                }
            }
            _ => {}
        }
        if has_scalars_or_bare {
            items[count] = emit_scalars_to_dag(n.scalars, bare_obj, dag);
            count += 1;
        }
        match count {
            0 => dag.object(&[]),
            1 => items[0],
            _ => {
                let any_of = dag.array(&items[..count]);
                dag.object(&[(kw::ANY_OF, any_of)])
            }
        }
    }
}

// ============================================================================
// Unified End-to-End Inference Entry Point for Parity & Matched Costing
// ============================================================================

/// Per-stage wall-clock timing & arena geometry snapshot for qualification diagnostics.
#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct PhaseTimings {
    pub rows_ms: f64,
    pub merge_ms: f64,
    pub write_schema_ms: f64,
    pub rewrite_ms: f64,
    pub materialise_ms: f64,
    pub reorder_ms: f64,
    pub avro_ms: f64,
    pub total_ms: f64,
    pub drop_work_ms: f64,
    pub drop_drain_ms: f64,
    pub full_ms: f64,
    pub fell_back: bool,
    pub blocks: usize,
    pub arena_nodes: usize,
    pub arena_objs: usize,
    pub arena_props: usize,
    pub arena_keys_or_slab: usize,
}

#[derive(Default)]
struct DropTracker {
    state: std::sync::Mutex<(usize, f64)>,
}

impl DropTracker {
    fn spawn_drop<T: Send + 'static>(self: &std::sync::Arc<Self>, val: T) {
        {
            let mut st = self.state.lock().unwrap();
            st.0 += 1;
        }
        let me = std::sync::Arc::clone(self);
        rayon::spawn(move || {
            let t0 = std::time::Instant::now();
            drop(val);
            let dt = t0.elapsed().as_secs_f64() * 1000.0;
            let mut st = me.state.lock().unwrap();
            st.0 -= 1;
            st.1 += dt;
        });
    }

    fn drain(&self) -> (f64, f64) {
        let t0 = std::time::Instant::now();
        loop {
            {
                let st = self.state.lock().unwrap();
                if st.0 == 0 {
                    return (st.1, t0.elapsed().as_secs_f64() * 1000.0);
                }
            }
            // Cooperatively drive Rayon queue so 1T pools never deadlock.
            if rayon::yield_now() == Some(rayon::Yield::Idle) {
                std::thread::yield_now();
            }
        }
    }
}

fn finalize_dag_pipeline(
    config: &SchemaInferenceConfig,
    use_l2_quotient: bool,
    timings: &mut PhaseTimings,
    build_dag: impl FnOnce(&mut Dag, Option<&str>, &mut PhaseTimings) -> Option<(Id, usize)>,
) -> Option<SchemaInferenceResult> {
    let mut on = if use_l2_quotient {
        OnDag::new_with_quotient(Dag::new(), config)
    } else {
        OnDag::new(Dag::new(), config)
    };
    let (schema_id, processed_count) =
        build_dag(&mut on.dag, config.schema_uri.as_deref(), timings)?;
    let forced_maps = config.force_field_types.values().any(|t| t == "map");
    let t_rew = std::time::Instant::now();
    let rewritten = crate::phase::rewrite(|| {
        let s = if forced_maps {
            on.preprocess_force_field_types(schema_id)
        } else {
            schema_id
        };
        on.rewrite_objects(s, None, true)
    });
    timings.rewrite_ms = t_rew.elapsed().as_secs_f64() * 1000.0;

    let t_mat = std::time::Instant::now();
    let mut final_schema: Value = crate::phase::materialise(|| on.dag.to_value(rewritten));
    timings.materialise_ms = t_mat.elapsed().as_secs_f64() * 1000.0;

    let t_reo = std::time::Instant::now();
    crate::phase::reorder(|| reorder_unions(&mut final_schema));
    timings.reorder_ms = t_reo.elapsed().as_secs_f64() * 1000.0;

    #[cfg(feature = "avro")]
    if config.avro {
        let t_avro = std::time::Instant::now();
        let avro_schema = crate::phase::avro(|| {
            SchemaInferenceResult {
                schema: final_schema,
                processed_count,
            }
            .to_avro_schema("genson", Some(""), Some(""), false)
        });
        timings.avro_ms = t_avro.elapsed().as_secs_f64() * 1000.0;
        return Some(SchemaInferenceResult {
            schema: avro_schema,
            processed_count,
        });
    }

    Some(SchemaInferenceResult {
        schema: final_schema,
        processed_count,
    })
}

/// Whether `infer_json_schema_from_strings` takes the parallel/interned path (`>= 10` rows
/// or `GENSON_PARALLEL=1/true`), matching PR #336's `reads_in_parallel`.
#[inline]
pub(crate) fn reads_in_parallel(len: usize) -> bool {
    std::env::var("GENSON_PARALLEL")
        .map(|v| v == "1" || v.to_lowercase() == "true")
        .unwrap_or_else(|_| len >= 10)
}

/// Run end-to-end exact inference under one of the matched qualification arms, returning
/// both the schema result and detailed per-phase timings:
/// - `"baseline_master"`: unmodified shipped `infer_json_schema_from_strings`
/// - `"pr336_summary"`: verbatim PR #336 (`9a0a8cbad05e988830b93863c5721ac46cc26af3`) `Summary`
/// - `"S1_in_place_ref"`: reference `S1Arena` (`9feb4328`) + unmodified `OnDag`
/// - `"DirectSlot_L1_only"`: frozen `DirectSlotIR` (`C6c`) + unmodified `OnDag` (no L2Q)
/// - `"DirectSlot_L1_L2Q"`: frozen `DirectSlotIR` (`C6c`) + proved Layer-2 quotient (kept separate)
pub fn infer_exact_ir_timed<S: AsRef<str> + Sync>(
    rows: &[S],
    config: SchemaInferenceConfig,
    arm: &str,
    threads: usize,
) -> Result<(SchemaInferenceResult, PhaseTimings), String> {
    if rows.is_empty() {
        return Err("No JSON strings provided".to_string());
    }
    let exec = || -> Result<(SchemaInferenceResult, PhaseTimings), String> {
        let t_total = std::time::Instant::now();
        let mut timings = PhaseTimings::default();
        if arm == "baseline_master" || config.debug {
            timings.fell_back = arm != "baseline_master";
            let res = infer_json_schema_from_strings(rows, config)?;
            timings.total_ms = t_total.elapsed().as_secs_f64() * 1000.0;
            timings.full_ms = timings.total_ms;
            return Ok((res, timings));
        }
        let ndjson = match config.delimiter {
            Some(b'\n') => true,
            None => false,
            Some(_) => {
                timings.fell_back = true;
                let res = infer_json_schema_from_strings(rows, config)?;
                timings.total_ms = t_total.elapsed().as_secs_f64() * 1000.0;
                timings.full_ms = timings.total_ms;
                return Ok((res, timings));
            }
        };
        let wrap = config.wrap_root.as_deref();
        // Forced maps stay strictly on the shipped/M1-distinct path for 100% parity without duplicating M1.
        if config.force_field_types.values().any(|t| t == "map") {
            timings.fell_back = true;
            let res = infer_json_schema_from_strings(rows, config)?;
            timings.total_ms = t_total.elapsed().as_secs_f64() * 1000.0;
            timings.full_ms = timings.total_ms;
            return Ok((res, timings));
        }
        if !ndjson && wrap.is_some_and(|f| f.contains(['{', '}'])) {
            timings.fell_back = true;
            let res = infer_json_schema_from_strings(rows, config)?;
            timings.total_ms = t_total.elapsed().as_secs_f64() * 1000.0;
            timings.full_ms = timings.total_ms;
            return Ok((res, timings));
        }

        let ce1_props_first = reads_in_parallel(rows.len());

        let tracker = std::sync::Arc::new(DropTracker::default());

        // PR #336 (`9a0a8cb` frozen comparator; plus separate `43610e9` head check):
        // only runs in-place when `reads_in_parallel(rows.len())` holds.
        if arm == "pr336_summary" || arm == "pr336_head_43610e9" {
            let use_head_43610e9 = arm == "pr336_head_43610e9";
            if !ce1_props_first {
                timings.fell_back = true;
                let res = infer_json_schema_from_strings(rows, config)?;
                timings.total_ms = t_total.elapsed().as_secs_f64() * 1000.0;
                timings.full_ms = timings.total_ms;
                return Ok((res, timings));
            }
            let tr = std::sync::Arc::clone(&tracker);
            let res = finalize_dag_pipeline(&config, false, &mut timings, |dag, uri, tm| {
                let (summary, st) = if use_head_43610e9 {
                    crate::exact_ir::pr336_summary::Summary::of_rows_timed_head_43610e9(
                        rows, ndjson, wrap,
                    )?
                } else {
                    crate::exact_ir::pr336_summary::Summary::of_rows_timed(rows, ndjson, wrap)?
                };
                tm.blocks = st.blocks;
                tm.rows_ms = st.rows_ms;
                tm.merge_ms = st.merge_ms;
                tm.arena_nodes = st.nodes;
                tm.arena_objs = st.objects;
                tm.arena_props = st.props;
                tm.arena_keys_or_slab = st.keys;
                let t_ws = std::time::Instant::now();
                let id = crate::phase::write_schema(|| {
                    let root = summary.to_dag(dag);
                    wrap_root_schema_uri(dag, root, uri)
                });
                tm.write_schema_ms = t_ws.elapsed().as_secs_f64() * 1000.0;
                tr.spawn_drop(summary);
                Some((id, 0))
            });
            return match res {
                Some(r) => {
                    timings.total_ms = t_total.elapsed().as_secs_f64() * 1000.0;
                    let (dw, dd) = tracker.drain();
                    timings.drop_work_ms = dw;
                    timings.drop_drain_ms = dd;
                    timings.full_ms = t_total.elapsed().as_secs_f64() * 1000.0;
                    Ok((r, timings))
                }
                None => {
                    timings.fell_back = true;
                    let r = infer_json_schema_from_strings(rows, config)?;
                    timings.total_ms = t_total.elapsed().as_secs_f64() * 1000.0;
                    let (dw, dd) = tracker.drain();
                    timings.drop_work_ms = dw;
                    timings.drop_drain_ms = dd;
                    timings.full_ms = t_total.elapsed().as_secs_f64() * 1000.0;
                    Ok((r, timings))
                }
            };
        }

        let par_blocks = threads != 1 && rows.len() >= 10 && rayon::current_num_threads() > 1;
        let block_len = if par_blocks {
            rows.len()
                .div_ceil((rayon::current_num_threads() * 4).max(1))
                .max(1)
        } else {
            rows.len().max(1)
        };

        let tr = std::sync::Arc::clone(&tracker);
        let res = match arm {
            "S1_in_place_ref" => finalize_dag_pipeline(&config, false, &mut timings, |dag, uri, tm| {
                let t_rows = std::time::Instant::now();
                let mut blocks: Vec<(S1Arena, usize)> = crate::phase::rows(|| {
                    if par_blocks {
                        rows.par_chunks(block_len)
                            .map(|c| S1Arena::ingest_block(c, ndjson, wrap, ce1_props_first))
                            .collect::<Option<Vec<_>>>()
                    } else {
                        S1Arena::ingest_block(rows, ndjson, wrap, ce1_props_first).map(|b| vec![b])
                    }
                })?;
                tm.rows_ms = t_rows.elapsed().as_secs_f64() * 1000.0;
                tm.blocks = blocks.len();
                let t_merge = std::time::Instant::now();
                let mut iter = blocks.drain(..).filter(|(_, n)| *n > 0);
                let (mut acc, mut total) = iter.next()?;
                crate::phase::merge(|| {
                    for (other, n) in iter {
                        acc.merge_from(&other);
                        total += n;
                    }
                });
                drop(blocks);
                tm.merge_ms = t_merge.elapsed().as_secs_f64() * 1000.0;
                tm.arena_nodes = acc.nodes.len();
                tm.arena_objs = acc.objs.len();
                tm.arena_props = acc.objs.iter().map(|o| o.props.len()).sum();
                tm.arena_keys_or_slab = acc.keys.len();
                let t_ws = std::time::Instant::now();
                let id = crate::phase::write_schema(|| acc.to_dag(dag, uri, ce1_props_first));
                tm.write_schema_ms = t_ws.elapsed().as_secs_f64() * 1000.0;
                if par_blocks {
                    tr.spawn_drop(acc);
                }
                Some((id, total))
            }),
            "DirectSlot_L1_only" | "DirectSlot_L1_L2Q" => {
                let use_l2q = arm == "DirectSlot_L1_L2Q";
                finalize_dag_pipeline(&config, use_l2q, &mut timings, |dag, uri, tm| {
                    let t_rows = std::time::Instant::now();
                    let blocks: Vec<DirectSlotArena> = crate::phase::rows(|| {
                        if par_blocks {
                            rows.par_chunks(block_len)
                                .map(|c| {
                                    DirectSlotArena::ingest_block(c, ndjson, wrap, ce1_props_first)
                                })
                                .collect::<Option<Vec<_>>>()
                        } else {
                            DirectSlotArena::ingest_block(rows, ndjson, wrap, ce1_props_first)
                                .map(|b| vec![b])
                        }
                    })?;
                    tm.rows_ms = t_rows.elapsed().as_secs_f64() * 1000.0;
                    tm.blocks = blocks.len();
                    let t_merge = std::time::Instant::now();
                    let mut iter = blocks.into_iter().filter(|a| a.rows_seen > 0);
                    let mut acc = iter.next()?;
                    let merge_ok = crate::phase::merge(|| {
                        for other in iter {
                            acc.merge_from(&other);
                            // Consumed worker block drops immediately, bounding peak live memory.
                            if acc.has_copy_explosion() {
                                return false;
                            }
                        }
                        true
                    });
                    if !merge_ok {
                        drop(acc);
                        return None;
                    }
                    tm.merge_ms = t_merge.elapsed().as_secs_f64() * 1000.0;
                    tm.arena_nodes = acc.nodes.len();
                    tm.arena_objs = acc.objs.len();
                    tm.arena_props = acc.objs.iter().map(|o| o.props.len()).sum();
                    tm.arena_keys_or_slab = acc.slab.bytes.len();
                    let total = acc.rows_seen;
                    let t_ws = std::time::Instant::now();
                    let id = crate::phase::write_schema(|| acc.to_dag(dag, uri, ce1_props_first));
                    tm.write_schema_ms = t_ws.elapsed().as_secs_f64() * 1000.0;
                    if !par_blocks {
                        let td = std::time::Instant::now();
                        drop(acc);
                        tm.drop_work_ms = td.elapsed().as_secs_f64() * 1000.0;
                    } else {
                        tr.spawn_drop(acc);
                    }
                    Some((id, total))
                })
            }
            other => panic!("unknown exact_ir inference arm: {other}"),
        };

        match res {
            Some(r) => {
                timings.total_ms = t_total.elapsed().as_secs_f64() * 1000.0;
                let (dw, dd) = tracker.drain();
                timings.drop_work_ms += dw;
                timings.drop_drain_ms = dd;
                timings.full_ms = t_total.elapsed().as_secs_f64() * 1000.0;
                Ok((r, timings))
            }
            None => {
                timings.fell_back = true;
                let r = infer_json_schema_from_strings(rows, config)?;
                timings.total_ms = t_total.elapsed().as_secs_f64() * 1000.0;
                let (dw, dd) = tracker.drain();
                timings.drop_work_ms += dw;
                timings.drop_drain_ms = dd;
                timings.full_ms = t_total.elapsed().as_secs_f64() * 1000.0;
                Ok((r, timings))
            }
        }
    };

    if threads == 0 {
        exec()
    } else {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .expect("build rayon pool");
        pool.install(exec)
    }
}

/// Schema-only contract matching PR #336's `infer_json_schema_only`:
/// - Never alters `infer_json_schema_from_strings`'s documented `processed_count` (distinct schemas).
/// - Runs `arm` (`"pr336_summary"` or `"DirectSlot_L1_only"`) ONLY when `reads_in_parallel(rows.len())`
///   holds, `debug == false`, no forced `"map"` fields, and delimiter is `None` or `Some(b'\n')`.
/// - Wraps the fast path in `catch_unwind` and falls back cleanly to `infer_json_schema_from_strings`
///   on any refusal, panic, or error.
pub fn infer_exact_ir_only<S: AsRef<str> + Sync>(
    rows: &[S],
    config: SchemaInferenceConfig,
    arm: &str,
    threads: usize,
) -> Result<Value, String> {
    if arm != "baseline_master" && !reads_in_parallel(rows.len()) {
        return infer_json_schema_from_strings(rows, config).map(|r| r.schema);
    }
    if arm == "baseline_master" {
        return infer_exact_ir_timed(rows, config, arm, threads).map(|(r, _)| r.schema);
    }
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        infer_exact_ir_timed(rows, config.clone(), arm, threads)
    })) {
        Ok(res) => res.map(|(r, _)| r.schema),
        Err(_) => infer_json_schema_from_strings(rows, config).map(|r| r.schema),
    }
}

/// Existing parity & benchmark entry point (delegates to `infer_exact_ir_timed`).
pub fn infer_exact_ir<S: AsRef<str> + Sync>(
    rows: &[S],
    config: SchemaInferenceConfig,
    arm: &str,
    threads: usize,
) -> Result<SchemaInferenceResult, String> {
    infer_exact_ir_timed(rows, config, arm, threads).map(|(r, _)| r)
}
