//! Direct `Dag -> AvroIr -> Value` (and JSON bytes) compiler (`compile-direct-avro` — C2).
//!
//! Eliminates `F3` (`Dag::to_value`), `F4` (`reorder_unions`), `F5a` (`avro_clone`),
//! `F5bc` (`type_empty_array_items_as_null` + `keep_empty_objects_as_records`),
//! `drop_json_val`, `drop_avro_clone`, and all 6 `avrotize 0.2.0` passes on admitted schemas.
//!
//! Exactness invariants (see `research/finalization_compile/PROOF-OBLIGATIONS.md`):
//! - O(1) admission via `Dag::meta(root).can_direct_avro()` and `!split_top_level`; anything
//!   else falls back cleanly to the shipped `Value` + `avrotize` path.
//! - Single-pass top-down `prepareForAvro` (`f2 ∘ f1`), preserving `core.rs:289`
//!   (`is_untyped_array` matches only string `"array"`) and `anyOf` scalar collection pre-`f2`.
//! - Hash-consed `AvroIr` arena provides exact `ShapeIds` equality in O(1).
//! - Fast path when `!has_collision` skips both disambiguation and dependency resolution;
//!   collision path mirrors `postprocess.rs:197-328` and `dependency_resolver.rs:8-75` verbatim.

use crate::dag::{kw, Dag, Id, Sym, UNSET};
use rustc_hash::{FxHashMap, FxHashSet};
use serde_json::{Map, Value};
#[cfg(feature = "finalise-bench")]
use std::fmt::Write as FmtWrite;

pub(crate) type StrId = u32;
pub(crate) type AvroTypeId = u32;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum AvroPrim {
    Null,
    Boolean,
    Int,
    Long,
    Float,
    Double,
    Bytes,
    String,
}

impl AvroPrim {
    #[inline(always)]
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            AvroPrim::Null => "null",
            AvroPrim::Boolean => "boolean",
            AvroPrim::Int => "int",
            AvroPrim::Long => "long",
            AvroPrim::Float => "float",
            AvroPrim::Double => "double",
            AvroPrim::Bytes => "bytes",
            AvroPrim::String => "string",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum AvroNode {
    Prim(AvroPrim),
    /// Constant 10-element `avrotize::common::generic_type()` union.
    Generic,
    Array(AvroTypeId),
    Map {
        name: Option<StrId>,
        values: AvroTypeId,
        /// `false` for field maps (`name`, `type`, `values`), `true` for root maps (`type`, `values`, `name`).
        root_name_last: bool,
    },
    Union(Vec<AvroTypeId>),
    Record {
        ns: StrId,
        name: StrId,
        fields: Vec<(StrId, AvroTypeId)>,
    },
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum AvroRoot {
    EmptyArray,
    Node(AvroTypeId),
}

/// Hash-consed Avro intermediate representation with O(1) `ShapeIds` equality.
pub(crate) struct AvroIr {
    pub(crate) strings: Vec<String>,
    str_ids: FxHashMap<String, StrId>,
    pub(crate) nodes: Vec<AvroNode>,
    node_ids: FxHashMap<AvroNode, AvroTypeId>,
    pub(crate) prims: [AvroTypeId; 8],
    pub(crate) generic_id: AvroTypeId,
    /// Pre-interned 10-element `GENERIC_TYPE` member ids (used when merging `Generic` into a union).
    generic_members: [AvroTypeId; 10],
    /// Maps a `Dag` `Sym` to its raw `StrId` in `self.strings` (UNSET if not yet interned).
    dag_sym_to_str: Vec<StrId>,
    /// Tracks whether any `(ns, name)` record key occurred more than once (triggers disambiguation).
    seen_record_names: FxHashSet<(StrId, StrId)>,
    pub(crate) has_collision: bool,
    pub(crate) root: AvroRoot,
    /// Empty string id.
    empty_str: StrId,
}

impl AvroIr {
    pub(crate) fn new() -> Self {
        let mut ir = AvroIr {
            strings: Vec::with_capacity(64),
            str_ids: FxHashMap::default(),
            nodes: Vec::with_capacity(64),
            node_ids: FxHashMap::default(),
            prims: [0; 8],
            generic_id: 0,
            generic_members: [0; 10],
            dag_sym_to_str: Vec::new(),
            seen_record_names: FxHashSet::default(),
            has_collision: false,
            root: AvroRoot::EmptyArray,
            empty_str: 0,
        };
        ir.empty_str = ir.intern_str("");
        let prim_order = [
            AvroPrim::Null,
            AvroPrim::Boolean,
            AvroPrim::Int,
            AvroPrim::Long,
            AvroPrim::Float,
            AvroPrim::Double,
            AvroPrim::Bytes,
            AvroPrim::String,
        ];
        for (i, p) in prim_order.into_iter().enumerate() {
            ir.prims[i] = ir.intern_node(AvroNode::Prim(p));
        }
        ir.generic_id = ir.intern_node(AvroNode::Generic);
        let simple = [
            ir.prims[0],
            ir.prims[1],
            ir.prims[2],
            ir.prims[3],
            ir.prims[4],
            ir.prims[5],
            ir.prims[6],
            ir.prims[7],
        ];
        let s_union = ir.intern_node(AvroNode::Union(simple.to_vec()));
        let arr_s = ir.intern_node(AvroNode::Array(s_union));
        let map_s = ir.intern_node(AvroNode::Map {
            name: None,
            values: s_union,
            root_name_last: false,
        });
        let mut l2_vec = Vec::with_capacity(10);
        l2_vec.extend_from_slice(&simple);
        l2_vec.push(arr_s);
        l2_vec.push(map_s);
        let l2_union = ir.intern_node(AvroNode::Union(l2_vec));
        let arr_l2 = ir.intern_node(AvroNode::Array(l2_union));
        let map_l2 = ir.intern_node(AvroNode::Map {
            name: None,
            values: l2_union,
            root_name_last: false,
        });
        ir.generic_members = [
            simple[0], simple[1], simple[2], simple[3], simple[4], simple[5], simple[6], simple[7],
            arr_l2, map_l2,
        ];
        // A flattened generic union and Generic emit the same Avro value.
        // Give them one shape ID before disambiguating record names.
        ir.node_ids.insert(AvroNode::Union(ir.generic_members.to_vec()), ir.generic_id);
        ir
    }

    #[inline(always)]
    pub(crate) fn prim(&self, p: AvroPrim) -> AvroTypeId {
        self.prims[p as usize]
    }

    #[inline]
    pub(crate) fn intern_str(&mut self, s: &str) -> StrId {
        if let Some(&id) = self.str_ids.get(s) {
            return id;
        }
        let id = crate::dag::arena_id(self.strings.len());
        let owned = s.to_string();
        self.strings.push(owned.clone());
        self.str_ids.insert(owned, id);
        id
    }

    #[inline]
    pub(crate) fn dag_sym_str(&mut self, dag: &Dag, sym: Sym) -> StrId {
        let idx = sym as usize;
        if let Some(&id) = self.dag_sym_to_str.get(idx) {
            if id != UNSET {
                return id;
            }
        }
        let id = self.intern_str(dag.name(sym));
        if self.dag_sym_to_str.len() <= idx {
            self.dag_sym_to_str.resize(idx + 1, UNSET);
        }
        self.dag_sym_to_str[idx] = id;
        id
    }

    #[inline]
    pub(crate) fn str_of(&self, id: StrId) -> &str {
        &self.strings[id as usize]
    }

    #[inline]
    pub(crate) fn intern_node(&mut self, node: AvroNode) -> AvroTypeId {
        if let Some(&id) = self.node_ids.get(&node) {
            return id;
        }
        let id = crate::dag::arena_id(self.nodes.len());
        self.node_ids.insert(node.clone(), id);
        self.nodes.push(node);
        id
    }

    #[inline]
    fn intern_record(&mut self, ns: StrId, name: StrId, fields: Vec<(StrId, AvroTypeId)>) -> AvroTypeId {
        if !self.seen_record_names.insert((ns, name)) {
            self.has_collision = true;
        }
        self.intern_node(AvroNode::Record { ns, name, fields })
    }

    /// Exact mirror of `avrotize::converter::unions::union_members`.
    fn union_members(&mut self, members: &[AvroTypeId], out: &mut Vec<AvroTypeId>) {
        for &m in members {
            match self.nodes[m as usize].clone() {
                AvroNode::Union(inner) => self.union_members(&inner, out),
                AvroNode::Generic => {
                    let gm = self.generic_members;
                    for g in gm {
                        self.push_member(out, g);
                    }
                }
                _ => self.push_member(out, m),
            }
        }
    }

    fn push_member(&mut self, out: &mut Vec<AvroTypeId>, member: AvroTypeId) {
        if out.contains(&member) {
            return;
        }
        match self.nodes[member as usize].clone() {
            AvroNode::Array(new_items) => {
                for slot in out.iter_mut() {
                    if let AvroNode::Array(existing_items) = self.nodes[*slot as usize] {
                        let mut merged = Vec::new();
                        self.union_members(&[existing_items, new_items], &mut merged);
                        let merged_id = self.finish_union(merged);
                        *slot = self.intern_node(AvroNode::Array(merged_id));
                        return;
                    }
                }
            }
            AvroNode::Map {
                values: new_values, ..
            } => {
                for slot in out.iter_mut() {
                    if let AvroNode::Map {
                        name,
                        values: existing_values,
                        root_name_last,
                    } = self.nodes[*slot as usize]
                    {
                        let mut merged = Vec::new();
                        self.union_members(&[existing_values, new_values], &mut merged);
                        let merged_id = self.finish_union(merged);
                        *slot = self.intern_node(AvroNode::Map {
                            name,
                            values: merged_id,
                            root_name_last,
                        });
                        return;
                    }
                }
            }
            _ => {}
        }
        out.push(member);
    }

    #[inline]
    fn finish_union(&mut self, mut members: Vec<AvroTypeId>) -> AvroTypeId {
        if members.len() == 1 {
            members.pop().unwrap()
        } else {
            self.intern_node(AvroNode::Union(members))
        }
    }

    fn make_union(&mut self, raw: &[AvroTypeId]) -> AvroTypeId {
        let mut out = Vec::with_capacity(raw.len());
        self.union_members(raw, &mut out);
        self.intern_node(AvroNode::Union(out))
    }

    /// Resolve collisions and duplicate-record string references (matching `postprocess.rs:197-328`
    /// and `dependency_resolver.rs:8-75`). Returns `None` on the collision-free fast path.
    pub(crate) fn resolve(&self) -> Option<ResolvedPlan> {
        if !self.has_collision {
            return None;
        }
        let AvroRoot::Node(root_id) = self.root else {
            return None;
        };

        // Pass 1: collect `taken` set of all reachable (ns, name) pairs (pre-order).
        let mut taken: FxHashSet<(StrId, FinalName)> = FxHashSet::default();
        self.collect_taken(root_id, &mut taken);

        // Pass 2: assign final names in exact document pre-order (`postprocess.rs:256-306`).
        let mut given: FxHashMap<(StrId, StrId), Family> = FxHashMap::default();
        let mut next_names: FxHashMap<String, StrId> = FxHashMap::default();
        let mut extra_strings: Vec<String> = Vec::new();
        let mut occ_names: Vec<FinalName> = Vec::new();
        self.assign_names(
            root_id,
            &mut taken,
            &mut given,
            &mut next_names,
            &mut extra_strings,
            &mut occ_names,
        );

        Some(ResolvedPlan {
            occ_names,
            extra_strings,
        })
    }

    fn collect_taken(&self, id: AvroTypeId, taken: &mut FxHashSet<(StrId, FinalName)>) {
        match &self.nodes[id as usize] {
            AvroNode::Prim(_) | AvroNode::Generic => {}
            AvroNode::Array(items) => self.collect_taken(*items, taken),
            AvroNode::Map { values, .. } => self.collect_taken(*values, taken),
            AvroNode::Union(members) => {
                for &m in members {
                    self.collect_taken(m, taken);
                }
            }
            AvroNode::Record { ns, name, fields } => {
                taken.insert((*ns, FinalName::Base(*name)));
                for &(_, ft) in fields {
                    self.collect_taken(ft, taken);
                }
            }
        }
    }

    fn assign_names(
        &self,
        id: AvroTypeId,
        taken: &mut FxHashSet<(StrId, FinalName)>,
        given: &mut FxHashMap<(StrId, StrId), Family>,
        extra_map: &mut FxHashMap<String, StrId>,
        extra_strings: &mut Vec<String>,
        occ_names: &mut Vec<FinalName>,
    ) {
        match &self.nodes[id as usize] {
            AvroNode::Prim(_) | AvroNode::Generic => {}
            AvroNode::Array(items) => self.assign_names(
                *items,
                taken,
                given,
                extra_map,
                extra_strings,
                occ_names,
            ),
            AvroNode::Map { values, .. } => self.assign_names(
                *values,
                taken,
                given,
                extra_map,
                extra_strings,
                occ_names,
            ),
            AvroNode::Union(members) => {
                for &m in members {
                    self.assign_names(m, taken, given, extra_map, extra_strings, occ_names);
                }
            }
            AvroNode::Record { ns, name, fields } => {
                let family = given.entry((*ns, *name)).or_default();
                let chosen = match family.given.iter().find(|(shape, _)| *shape == id) {
                    Some(&(_, fname)) => fname,
                    None => {
                        let fname = if family.given.is_empty() {
                            FinalName::Base(*name)
                        } else {
                            let base_str = self.str_of(*name);
                            let mut i = family.next_suffix.max(1);
                            let cand = loop {
                                let s = format!("{base_str}_{i}");
                                let already_taken = match self.str_ids.get(&s) {
                                    Some(&sid) => taken.contains(&(*ns, FinalName::Base(sid))),
                                    None => extra_map
                                        .get(&s)
                                        .is_some_and(|&eid| {
                                            taken.contains(&(*ns, FinalName::Extra(eid)))
                                        }),
                                };
                                if !already_taken {
                                    break s;
                                }
                                i += 1;
                            };
                            family.next_suffix = i + 1;
                            if let Some(&sid) = self.str_ids.get(&cand) {
                                taken.insert((*ns, FinalName::Base(sid)));
                                FinalName::Base(sid)
                            } else {
                                let eid = if let Some(&eid) = extra_map.get(&cand) {
                                    eid
                                } else {
                                    let eid = crate::dag::arena_id(extra_strings.len());
                                    extra_strings.push(cand.clone());
                                    extra_map.insert(cand, eid);
                                    eid
                                };
                                taken.insert((*ns, FinalName::Extra(eid)));
                                FinalName::Extra(eid)
                            }
                        };
                        family.given.push((id, fname));
                        fname
                    }
                };
                occ_names.push(chosen);
                for &(_, ft) in fields {
                    self.assign_names(ft, taken, given, extra_map, extra_strings, occ_names);
                }
            }
        }
    }

    /// Emit final `serde_json::Value` matching `avrotize::converter::jsons_to_avro`.
    pub(crate) fn emit_value(&self) -> Value {
        let AvroRoot::Node(root_id) = self.root else {
            return Value::Array(Vec::new());
        };
        let generic_val = lazy_generic_value();
        if let Some(plan) = self.resolve() {
            let mut cursor = 0usize;
            let mut seen: FxHashSet<(StrId, FinalName)> = FxHashSet::default();
            self.emit_value_resolved(root_id, &generic_val, &plan, &mut cursor, &mut seen)
        } else {
            self.emit_value_fast(root_id, &generic_val)
        }
    }

    fn emit_value_fast(&self, id: AvroTypeId, generic_val: &Value) -> Value {
        match &self.nodes[id as usize] {
            AvroNode::Prim(p) => Value::String(p.as_str().to_string()),
            AvroNode::Generic => generic_val.clone(),
            AvroNode::Array(items) => {
                let mut m = Map::with_capacity(2);
                m.insert("type".to_string(), Value::String("array".to_string()));
                m.insert("items".to_string(), self.emit_value_fast(*items, generic_val));
                Value::Object(m)
            }
            AvroNode::Map {
                name,
                values,
                root_name_last,
            } => {
                let mut m = Map::with_capacity(if name.is_some() { 3 } else { 2 });
                if !root_name_last {
                    if let Some(nid) = name {
                        m.insert("name".to_string(), Value::String(self.str_of(*nid).to_string()));
                    }
                }
                m.insert("type".to_string(), Value::String("map".to_string()));
                m.insert(
                    "values".to_string(),
                    self.emit_value_fast(*values, generic_val),
                );
                if *root_name_last {
                    if let Some(nid) = name {
                        m.insert("name".to_string(), Value::String(self.str_of(*nid).to_string()));
                    }
                }
                Value::Object(m)
            }
            AvroNode::Union(members) => Value::Array(
                members
                    .iter()
                    .map(|&m| self.emit_value_fast(m, generic_val))
                    .collect(),
            ),
            AvroNode::Record { ns, name, fields } => {
                let mut m = Map::with_capacity(4);
                m.insert("type".to_string(), Value::String("record".to_string()));
                m.insert("name".to_string(), Value::String(self.str_of(*name).to_string()));
                m.insert(
                    "namespace".to_string(),
                    Value::String(self.str_of(*ns).to_string()),
                );
                let mut fvec = Vec::with_capacity(fields.len());
                for &(fn_id, ft_id) in fields {
                    let mut fm = Map::with_capacity(2);
                    fm.insert(
                        "name".to_string(),
                        Value::String(self.str_of(fn_id).to_string()),
                    );
                    fm.insert("type".to_string(), self.emit_value_fast(ft_id, generic_val));
                    fvec.push(Value::Object(fm));
                }
                m.insert("fields".to_string(), Value::Array(fvec));
                Value::Object(m)
            }
        }
    }

    fn emit_value_resolved(
        &self,
        id: AvroTypeId,
        generic_val: &Value,
        plan: &ResolvedPlan,
        cursor: &mut usize,
        seen: &mut FxHashSet<(StrId, FinalName)>,
    ) -> Value {
        match &self.nodes[id as usize] {
            AvroNode::Prim(p) => Value::String(p.as_str().to_string()),
            AvroNode::Generic => generic_val.clone(),
            AvroNode::Array(items) => {
                let mut m = Map::with_capacity(2);
                m.insert("type".to_string(), Value::String("array".to_string()));
                m.insert(
                    "items".to_string(),
                    self.emit_value_resolved(*items, generic_val, plan, cursor, seen),
                );
                Value::Object(m)
            }
            AvroNode::Map {
                name,
                values,
                root_name_last,
            } => {
                let mut m = Map::with_capacity(if name.is_some() { 3 } else { 2 });
                if !root_name_last {
                    if let Some(nid) = name {
                        m.insert("name".to_string(), Value::String(self.str_of(*nid).to_string()));
                    }
                }
                m.insert("type".to_string(), Value::String("map".to_string()));
                m.insert(
                    "values".to_string(),
                    self.emit_value_resolved(*values, generic_val, plan, cursor, seen),
                );
                if *root_name_last {
                    if let Some(nid) = name {
                        m.insert("name".to_string(), Value::String(self.str_of(*nid).to_string()));
                    }
                }
                Value::Object(m)
            }
            AvroNode::Union(members) => {
                let mut arr: Vec<Value> = members
                    .iter()
                    .map(|&m| self.emit_value_resolved(m, generic_val, plan, cursor, seen))
                    .collect();
                arr.dedup();
                Value::Array(arr)
            }
            AvroNode::Record { ns, fields, .. } => {
                let fname = plan.occ_names[*cursor];
                *cursor += 1;
                let final_name_str = plan.name_str(self, fname);
                if !seen.insert((*ns, fname)) {
                    // Advance cursor past skipped subtree so sibling occurrences stay aligned!
                    self.skip_record_cursors(fields, cursor);
                    return Value::String(format!("{}.{}", self.str_of(*ns), final_name_str));
                }
                let mut m = Map::with_capacity(4);
                m.insert("type".to_string(), Value::String("record".to_string()));
                m.insert("name".to_string(), Value::String(final_name_str.to_string()));
                m.insert(
                    "namespace".to_string(),
                    Value::String(self.str_of(*ns).to_string()),
                );
                let mut fvec = Vec::with_capacity(fields.len());
                for &(fn_id, ft_id) in fields {
                    let mut fm = Map::with_capacity(2);
                    fm.insert(
                        "name".to_string(),
                        Value::String(self.str_of(fn_id).to_string()),
                    );
                    fm.insert(
                        "type".to_string(),
                        self.emit_value_resolved(ft_id, generic_val, plan, cursor, seen),
                    );
                    fvec.push(Value::Object(fm));
                }
                m.insert("fields".to_string(), Value::Array(fvec));
                Value::Object(m)
            }
        }
    }

    pub(crate) fn skip_record_cursors(&self, fields: &[(StrId, AvroTypeId)], cursor: &mut usize) {
        for &(_, ft) in fields {
            self.skip_node_cursor(ft, cursor);
        }
    }

    pub(crate) fn skip_node_cursor(&self, id: AvroTypeId, cursor: &mut usize) {
        match &self.nodes[id as usize] {
            AvroNode::Prim(_) | AvroNode::Generic => {}
            AvroNode::Array(items) => self.skip_node_cursor(*items, cursor),
            AvroNode::Map { values, .. } => self.skip_node_cursor(*values, cursor),
            AvroNode::Union(members) => {
                for &m in members {
                    self.skip_node_cursor(m, cursor);
                }
            }
            AvroNode::Record { fields, .. } => {
                *cursor += 1;
                self.skip_record_cursors(fields, cursor);
            }
        }
    }

    /// Direct `AvroIr -> JSON` byte emission without building any `serde_json::Value` tree.
    #[cfg(feature = "finalise-bench")]
    pub(crate) fn emit_json_string(&self) -> String {
        let AvroRoot::Node(root_id) = self.root else {
            return "[]".to_string();
        };
        let mut out = String::with_capacity(self.nodes.len() * 64);
        let generic_json = lazy_generic_json();
        if let Some(plan) = self.resolve() {
            let mut cursor = 0usize;
            let mut seen = FxHashSet::default();
            self.emit_json_resolved(root_id, &generic_json, &plan, &mut cursor, &mut seen, &mut out);
        } else {
            self.emit_json_fast(root_id, &generic_json, &mut out);
        }
        out
    }

    #[cfg(feature = "finalise-bench")]
    fn emit_json_fast(&self, id: AvroTypeId, generic_json: &str, out: &mut String) {
        match &self.nodes[id as usize] {
            AvroNode::Prim(p) => write_json_str(p.as_str(), out),
            AvroNode::Generic => out.push_str(generic_json),
            AvroNode::Array(items) => {
                out.push_str("{\"type\":\"array\",\"items\":");
                self.emit_json_fast(*items, generic_json, out);
                out.push('}');
            }
            AvroNode::Map {
                name,
                values,
                root_name_last,
            } => {
                out.push('{');
                if !root_name_last {
                    if let Some(nid) = name {
                        out.push_str("\"name\":");
                        write_json_str(self.str_of(*nid), out);
                        out.push(',');
                    }
                }
                out.push_str("\"type\":\"map\",\"values\":");
                self.emit_json_fast(*values, generic_json, out);
                if *root_name_last {
                    if let Some(nid) = name {
                        out.push_str(",\"name\":");
                        write_json_str(self.str_of(*nid), out);
                    }
                }
                out.push('}');
            }
            AvroNode::Union(members) => {
                out.push('[');
                for (i, &m) in members.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    self.emit_json_fast(m, generic_json, out);
                }
                out.push(']');
            }
            AvroNode::Record { ns, name, fields } => {
                out.push_str("{\"type\":\"record\",\"name\":");
                write_json_str(self.str_of(*name), out);
                out.push_str(",\"namespace\":");
                write_json_str(self.str_of(*ns), out);
                out.push_str(",\"fields\":[");
                for (i, &(fn_id, ft_id)) in fields.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    out.push_str("{\"name\":");
                    write_json_str(self.str_of(fn_id), out);
                    out.push_str(",\"type\":");
                    self.emit_json_fast(ft_id, generic_json, out);
                    out.push('}');
                }
                out.push_str("]}");
            }
        }
    }

    #[cfg(feature = "finalise-bench")]
    fn emit_json_resolved(
        &self,
        id: AvroTypeId,
        generic_json: &str,
        plan: &ResolvedPlan,
        cursor: &mut usize,
        seen: &mut FxHashSet<(StrId, FinalName)>,
        out: &mut String,
    ) {
        match &self.nodes[id as usize] {
            AvroNode::Prim(p) => write_json_str(p.as_str(), out),
            AvroNode::Generic => out.push_str(generic_json),
            AvroNode::Array(items) => {
                out.push_str("{\"type\":\"array\",\"items\":");
                self.emit_json_resolved(*items, generic_json, plan, cursor, seen, out);
                out.push('}');
            }
            AvroNode::Map {
                name,
                values,
                root_name_last,
            } => {
                out.push('{');
                if !root_name_last {
                    if let Some(nid) = name {
                        out.push_str("\"name\":");
                        write_json_str(self.str_of(*nid), out);
                        out.push(',');
                    }
                }
                out.push_str("\"type\":\"map\",\"values\":");
                self.emit_json_resolved(*values, generic_json, plan, cursor, seen, out);
                if *root_name_last {
                    if let Some(nid) = name {
                        out.push_str(",\"name\":");
                        write_json_str(self.str_of(*nid), out);
                    }
                }
                out.push('}');
            }
            AvroNode::Union(members) => {
                let mut prev: Option<String> = None;
                let mut tmp = String::new();
                out.push('[');
                let mut wrote = false;
                for &m in members {
                    tmp.clear();
                    self.emit_json_resolved(m, generic_json, plan, cursor, seen, &mut tmp);
                    if prev.as_deref() == Some(tmp.as_str()) {
                        continue;
                    }
                    if wrote {
                        out.push(',');
                    }
                    out.push_str(&tmp);
                    wrote = true;
                    prev = Some(tmp.clone());
                }
                out.push(']');
            }
            AvroNode::Record { ns, fields, .. } => {
                let fname = plan.occ_names[*cursor];
                *cursor += 1;
                let final_name_str = plan.name_str(self, fname);
                if !seen.insert((*ns, fname)) {
                    self.skip_record_cursors(fields, cursor);
                    let qname = format!("{}.{}", self.str_of(*ns), final_name_str);
                    write_json_str(&qname, out);
                    return;
                }
                out.push_str("{\"type\":\"record\",\"name\":");
                write_json_str(final_name_str, out);
                out.push_str(",\"namespace\":");
                write_json_str(self.str_of(*ns), out);
                out.push_str(",\"fields\":[");
                for (i, &(fn_id, ft_id)) in fields.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    out.push_str("{\"name\":");
                    write_json_str(self.str_of(fn_id), out);
                    out.push_str(",\"type\":");
                    self.emit_json_resolved(ft_id, generic_json, plan, cursor, seen, out);
                    out.push('}');
                }
                out.push_str("]}");
            }
        }
    }
}

#[derive(Default)]
struct Family {
    given: Vec<(AvroTypeId, FinalName)>,
    next_suffix: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum FinalName {
    Base(StrId),
    Extra(StrId),
}

pub(crate) struct ResolvedPlan {
    pub(crate) occ_names: Vec<FinalName>,
    pub(crate) extra_strings: Vec<String>,
}

impl ResolvedPlan {
    #[inline]
    pub(crate) fn name_str<'a>(&'a self, ir: &'a AvroIr, fname: FinalName) -> &'a str {
        match fname {
            FinalName::Base(id) => ir.str_of(id),
            FinalName::Extra(id) => &self.extra_strings[id as usize],
        }
    }
}

#[cfg(feature = "finalise-bench")]
#[inline]
fn write_json_str(s: &str, out: &mut String) {
    if s.bytes()
        .all(|b| b >= 0x20 && b != b'"' && b != b'\\' && b < 0x80)
    {
        out.push('"');
        out.push_str(s);
        out.push('"');
        return;
    }
    let escaped = serde_json::to_string(s).unwrap();
    out.push_str(&escaped);
}

/// Exact mirror of `avrotize::common::names::avro_name`.
fn avro_name_into(name: &str, out: &mut String) {
    out.clear();
    // Invalid leading characters already become '_'. Only digits and
    // the empty name still need a prefix after replacement.
    let needs_prefix = name.is_empty() || name.as_bytes()[0].is_ascii_digit();
    let all_ok = name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    if !needs_prefix && all_ok {
        out.push_str(name);
        return;
    }
    if needs_prefix {
        out.push('_');
    }
    for c in name.chars() {
        if c.is_ascii_alphanumeric() || c == '_' {
            out.push(c);
        } else {
            out.push('_');
        }
    }
}

/// Exact mirror of `avrotize::common::names::avro_namespace`.
fn avro_namespace_into(name: &str, out: &mut String) {
    out.clear();
    let leading_digit = name.as_bytes().first().is_some_and(|b| b.is_ascii_digit());
    let all_ok = name
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.');
    if !leading_digit && all_ok {
        out.push_str(name);
        return;
    }
    if leading_digit {
        out.push('_');
    }
    for c in name.chars() {
        if c.is_ascii_alphanumeric() || c == '_' || c == '.' {
            out.push(c);
        } else {
            out.push('_');
        }
    }
}

/// Exact mirror of `avrotize::converter::utils::compose_namespace(&[ns, &format!("{parent}_types")])`.
fn child_namespace(ns: &str, parent: &str, buf: &mut String, part_buf: &mut String) {
    buf.clear();
    if !ns.is_empty() {
        avro_namespace_into(ns, buf);
        buf.push('.');
    }
    part_buf.clear();
    avro_namespace_into(parent, part_buf);
    buf.push_str(part_buf);
    buf.push_str("_types");
}

struct Lowerer<'a> {
    dag: &'a Dag,
    ir: AvroIr,
    utility_ns: &'a str,
    record_stack: Vec<StrId>,
    name_buf: String,
    ns_buf: String,
    part_buf: String,
    ext_buf: String,
}

impl<'a> Lowerer<'a> {
    fn new(dag: &'a Dag, utility_ns: &'a str) -> Self {
        let ir = AvroIr::new();
        Lowerer {
            dag,
            ir,
            utility_ns,
            record_stack: Vec::with_capacity(16),
            name_buf: String::with_capacity(64),
            ns_buf: String::with_capacity(128),
            part_buf: String::with_capacity(64),
            ext_buf: String::with_capacity(64),
        }
    }

    #[inline]
    fn intern_avro_name(&mut self, raw: &str) -> StrId {
        avro_name_into(raw, &mut self.name_buf);
        self.ir.intern_str(&self.name_buf)
    }

    #[inline]
    fn effective_ns(&mut self, ns: StrId) -> StrId {
        let Some(&parent) = self.record_stack.last() else {
            return ns;
        };
        child_namespace(
            self.ir.str_of(ns),
            self.ir.str_of(parent),
            &mut self.ns_buf,
            &mut self.part_buf,
        );
        self.ir.intern_str(&self.ns_buf)
    }

    // F4 runs before empty-array preparation. Both scalar collection and
    // ordinary lowering must see the same branch-local stable type order.
    fn ordered_types<'b>(&self, id: Id, types: &'b [Id]) -> std::borrow::Cow<'b, [Id]> {
        let mut ordered = std::borrow::Cow::Borrowed(types);
        if self.dag.meta(id).flags & crate::dag::F_ARR_NEEDS_REORDER != 0 {
            ordered.to_mut().sort_by_key(|&item| self.dag.dag_type_rank(item));
        }
        ordered
    }

    /// Collect scalar atoms from an `anyOf` array BEFORE `keepEmptyObjectsAsRecords` (`core.rs:298-316`).
    fn collect_anyof_scalars(&self, branches: &[Id]) -> Vec<Sym> {
        let mut scalars: Vec<Sym> = Vec::new();
        for &branch in branches {
            let Some(obj) = self.dag.as_object(branch) else {
                continue;
            };
            if obj.len() != 1 {
                continue;
            }
            let Some((k, t)) = obj.first() else {
                continue;
            };
            if k != kw::TYPE {
                continue;
            }
            if let Some(s) = self.dag.as_sym(t) {
                if matches!(s, kw::STRING | kw::INTEGER | kw::NUMBER | kw::BOOLEAN)
                    && !scalars.contains(&s)
                {
                    scalars.push(s);
                }
            } else if let Some(ts) = self.dag.as_array(t) {
                for &elem in self.ordered_types(t, ts).iter() {
                    if let Some(s) = self.dag.as_sym(elem) {
                        if matches!(s, kw::STRING | kw::INTEGER | kw::NUMBER | kw::BOOLEAN)
                            && !scalars.contains(&s)
                        {
                            scalars.push(s);
                        }
                    }
                }
            }
        }
        scalars
    }

    /// Exact `prepareForAvro` `is_untyped_array` (`core.rs:288-293`, preserving nullable bug!).
    #[inline]
    fn is_untyped_array(&self, id: Id) -> bool {
        let m = self.dag.meta(id);
        m.type_id != UNSET
            && self.dag.is_sym(m.type_id, kw::ARRAY)
            && m.items_id != UNSET
            && self.dag.meta(m.items_id).is_empty_obj()
    }

    /// Exact `prepareForAvro` `is_empty_object` (`core.rs:275-285`).
    #[inline]
    fn is_empty_object(&self, id: Id) -> bool {
        let m = self.dag.meta(id);
        if m.props_id != UNSET || m.add_props_id != UNSET {
            return false;
        }
        if m.type_id == UNSET {
            return false;
        }
        if self.dag.is_sym(m.type_id, kw::OBJECT) {
            return true;
        }
        if let Some(ts) = self.dag.as_array(m.type_id) {
            return ts.iter().any(|&t| self.dag.is_sym(t, kw::OBJECT));
        }
        false
    }

    fn lower_prim_sym(&mut self, sym: Sym) -> AvroTypeId {
        match sym {
            kw::NULL => self.ir.prim(AvroPrim::Null),
            kw::BOOLEAN => self.ir.prim(AvroPrim::Boolean),
            kw::INTEGER => self.ir.prim(AvroPrim::Int),
            kw::NUMBER => self.ir.prim(AvroPrim::Float),
            kw::STRING => self.ir.prim(AvroPrim::String),
            _ => {
                let s = self.ir.dag_sym_str(self.dag, sym);
                let _ = s;
                self.ir.generic_id
            }
        }
    }

    fn lower_root(&mut self, root: Id, namespace: &str) {
        let m = self.dag.meta(root);
        let ns_id = self.ir.intern_str(namespace);
        let doc_name = self.ir.intern_str("document");

        if m.is_empty_obj() || m.type_id == UNSET {
            self.ir.root = AvroRoot::EmptyArray;
            return;
        }
        let Some(ty_sym) = self.dag.as_sym(m.type_id) else {
            // Root `"type": [...]` -> `definitions.rs:83` gets `ty = None` -> `Value::Array([])`.
            self.ir.root = AvroRoot::EmptyArray;
            return;
        };

        match ty_sym {
            kw::OBJECT => {
                // `json_schema_object_to_avro_record` for root
                let eff_ns = self.effective_ns(ns_id);
                let mut fields: Vec<(StrId, AvroTypeId)> = Vec::new();
                if m.props_id != UNSET {
                    self.record_stack.push(doc_name);
                    fields = self.lower_fields(m.props_id, m.req_id, eff_ns);
                    self.record_stack.pop();
                } else if m.add_props_id != UNSET {
                    // Root map: `parent_stack` is empty!
                    let ext_name = self.ir.intern_str("document_extensions");
                    let val_type = self.lower_type(m.add_props_id, doc_name, ext_name, eff_ns, None);
                    let map_node = self.ir.intern_node(AvroNode::Map {
                        name: Some(doc_name),
                        values: val_type,
                        root_name_last: true,
                    });
                    let wrapper = self.ir.intern_record(eff_ns, doc_name, vec![(doc_name, map_node)]);
                    self.ir.root = AvroRoot::Node(wrapper);
                    return;
                }
                let rec = self.ir.intern_record(eff_ns, doc_name, fields);
                if matches!(&self.ir.nodes[rec as usize], AvroNode::Record { fields, .. } if fields.is_empty())
                {
                    // `definitions.rs:172`: empty root record is wrapped in `document`, inner becomes `document_1`!
                    let wrapper = self.ir.intern_record(eff_ns, doc_name, vec![(doc_name, rec)]);
                    self.ir.root = AvroRoot::Node(wrapper);
                } else {
                    self.ir.root = AvroRoot::Node(rec);
                }
            }
            kw::ARRAY => {
                let util_ns = self.ir.intern_str(self.utility_ns);
                let wrapper_name = self.ir.intern_str("document_wrapper");
                let items_field = self.ir.intern_str("items");
                let arr_type = self.lower_array_obj(root, doc_name, doc_name, ns_id, None);
                let wrapper =
                    self.ir
                        .intern_record(util_ns, wrapper_name, vec![(items_field, arr_type)]);
                self.ir.root = AvroRoot::Node(wrapper);
            }
            _ => {
                // Root scalar -> `definitions.rs:119` returns `None` -> `Value::Array([])`.
                self.ir.root = AvroRoot::EmptyArray;
            }
        }
    }

    fn lower_fields(
        &mut self,
        props_id: Id,
        req_id: Id,
        eff_ns: StrId,
    ) -> Vec<(StrId, AvroTypeId)> {
        let Some(props_obj) = self.dag.as_object(props_id) else {
            return Vec::new();
        };
        let req_slice: &[Id] = if req_id != UNSET {
            self.dag.as_array(req_id).unwrap_or(&[])
        } else {
            &[]
        };
        let req_set: Option<FxHashSet<Sym>> = if req_slice.len() > 8 {
            Some(
                req_slice
                    .iter()
                    .filter_map(|&id| self.dag.as_sym(id))
                    .collect(),
            )
        } else {
            None
        };
        let rec_name = *self.record_stack.last().unwrap();
        let mut fields = Vec::with_capacity(props_obj.len());
        let null_prim = self.ir.prim(AvroPrim::Null);

        for (field_sym, field_schema) in props_obj.iter() {
            let fname_str = self.ir.dag_sym_str(self.dag, field_sym);
            let mut ftype = self.lower_type(field_schema, rec_name, fname_str, eff_ns, None);
            let is_req = match &req_set {
                Some(set) => set.contains(&field_sym),
                None => req_slice.iter().any(|&r| self.dag.as_sym(r) == Some(field_sym)),
            };
            if !is_req {
                // Exact mirror of `conversion.rs:390-402`:
                // Note: single `"null"` string is NOT a Value::Array, so it becomes `["null"]`!
                let already_nullable_union = matches!(
                    &self.ir.nodes[ftype as usize],
                    AvroNode::Union(arr) if arr.contains(&null_prim)
                );
                if !already_nullable_union {
                    ftype = self.ir.make_union(&[null_prim, ftype]);
                }
            }
            fields.push((fname_str, ftype));
        }
        fields
    }

    fn lower_array_obj(
        &mut self,
        id: Id,
        rec_name: StrId,
        field_name: StrId,
        ns: StrId,
        anyof_scalars: Option<&[Sym]>,
    ) -> AvroTypeId {
        let m = self.dag.meta(id);
        let item_type = if self.is_untyped_array(id) {
            match anyof_scalars {
                Some(scalars) if scalars.len() == 1 => self.lower_prim_sym(scalars[0]),
                Some(scalars) if scalars.len() > 1 => {
                    let members: Vec<AvroTypeId> =
                        scalars.iter().map(|&s| self.lower_prim_sym(s)).collect();
                    let mut u = Vec::new();
                    self.ir.union_members(&members, &mut u);
                    self.ir.finish_union(u)
                }
                _ => self.ir.prim(AvroPrim::Null),
            }
        } else if m.items_id != UNSET {
            self.lower_type(m.items_id, rec_name, field_name, ns, None)
        } else {
            self.ir.generic_id
        };
        self.ir.intern_node(AvroNode::Array(item_type))
    }

    fn lower_record_obj(
        &mut self,
        props_id: Id,
        req_id: Id,
        parent_rec_name: StrId,
        field_name: StrId,
        ns: StrId,
    ) -> AvroTypeId {
        let base_id = if field_name != self.ir.empty_str {
            field_name
        } else {
            parent_rec_name
        };
        let raw_name = self.ir.str_of(base_id).to_string();
        let rec_name = self.intern_avro_name(&raw_name);
        let eff_ns = self.effective_ns(ns);
        self.record_stack.push(rec_name);
        let fields = if props_id != UNSET {
            self.lower_fields(props_id, req_id, eff_ns)
        } else {
            Vec::new()
        };
        self.record_stack.pop();
        self.ir.intern_record(eff_ns, rec_name, fields)
    }

    fn lower_map_obj(
        &mut self,
        add_props_id: Id,
        rec_name: StrId,
        field_name: StrId,
        ns: StrId,
    ) -> AvroTypeId {
        self.ext_buf.clear();
        self.ext_buf.push_str(self.ir.str_of(field_name));
        self.ext_buf.push_str("_values");
        let val_field_name = self.ir.intern_str(&self.ext_buf);
        let values = self.lower_type(add_props_id, rec_name, val_field_name, ns, None);
        self.ir.intern_node(AvroNode::Map {
            name: Some(field_name),
            values,
            root_name_last: false,
        })
    }

    fn lower_type(
        &mut self,
        id: Id,
        rec_name: StrId,
        field_name: StrId,
        ns: StrId,
        anyof_scalars: Option<&[Sym]>,
    ) -> AvroTypeId {
        let m = self.dag.meta(id);
        if m.tag != 6 /* OBJECT */ {
            if let Some(s) = self.dag.as_sym(id) {
                return self.lower_prim_sym(s);
            }
            return self.ir.generic_id;
        }
        if m.is_empty_obj() {
            return self.ir.generic_id;
        }

        // `anyOf` (note `type_id` is guaranteed UNSET when `any_of_id != UNSET` by admission).
        if m.any_of_id != UNSET {
            let branches = self.dag.as_array(m.any_of_id).unwrap();
            let scalars = self.collect_anyof_scalars(branches);
            let scalar_opt = (!scalars.is_empty()).then_some(scalars.as_slice());
            let mut members = Vec::with_capacity(branches.len());
            for &b in branches {
                members.push(self.lower_type(b, rec_name, field_name, ns, scalar_opt));
            }
            return self.ir.make_union(&members);
        }

        // `"type": [...]`
        if m.type_id != UNSET {
            if let Some(raw_types) = self.dag.as_array(m.type_id) {
                // Apply exact F4 `reorder_unions` ordering when !(len == 2 && contains("null")).
                let has_null = raw_types.iter().any(|&t| self.dag.is_sym(t, kw::NULL));
                let types = self.ordered_types(m.type_id, raw_types);

                if types.len() == 1 {
                    let only = self.dag.as_sym(types[0]).unwrap();
                    return self.lower_single_typed(
                        id,
                        only,
                        rec_name,
                        field_name,
                        ns,
                        anyof_scalars,
                    );
                }
                let others: Vec<Sym> = types
                    .iter()
                    .filter_map(|&t| self.dag.as_sym(t))
                    .filter(|&s| s != kw::NULL)
                    .collect();
                if has_null && !others.is_empty() {
                    let inner = if others.len() == 1 {
                        self.lower_single_typed(
                            id,
                            others[0],
                            rec_name,
                            field_name,
                            ns,
                            anyof_scalars,
                        )
                    } else {
                        let mut parts = Vec::with_capacity(others.len());
                        for sym in others {
                            parts.push(self.lower_single_typed(
                                id,
                                sym,
                                rec_name,
                                field_name,
                                ns,
                                None,
                            ));
                        }
                        self.ir.make_union(&parts)
                    };
                    let null_prim = self.ir.prim(AvroPrim::Null);
                    return self.ir.make_union(&[null_prim, inner]);
                }
                // Multi non-null types without null -> `oneOf` merging `composition_base`
                let mut parts = Vec::with_capacity(others.len());
                for sym in others {
                    parts.push(self.lower_single_typed(id, sym, rec_name, field_name, ns, None));
                }
                return self.ir.make_union(&parts);
            }

            if let Some(ty_sym) = self.dag.as_sym(m.type_id) {
                return self.lower_single_typed(
                    id,
                    ty_sym,
                    rec_name,
                    field_name,
                    ns,
                    anyof_scalars,
                );
            }
        }

        self.ir.generic_id
    }

    fn lower_single_typed(
        &mut self,
        id: Id,
        ty_sym: Sym,
        rec_name: StrId,
        field_name: StrId,
        ns: StrId,
        anyof_scalars: Option<&[Sym]>,
    ) -> AvroTypeId {
        let m = self.dag.meta(id);
        match ty_sym {
            kw::ARRAY => self.lower_array_obj(id, rec_name, field_name, ns, anyof_scalars),
            kw::OBJECT => {
                if self.is_empty_object(id) {
                    // Promoted by `keepEmptyObjectsAsRecords` to empty record (`properties: {}`).
                    return self.lower_record_obj(UNSET, UNSET, rec_name, field_name, ns);
                }
                if m.props_id == UNSET && m.add_props_id != UNSET {
                    return self.lower_map_obj(m.add_props_id, rec_name, field_name, ns);
                }
                self.lower_record_obj(m.props_id, m.req_id, rec_name, field_name, ns)
            }
            _ => self.lower_prim_sym(ty_sym),
        }
    }
}

/// Compile `dag[root]` directly into `AvroIr` when admitted; returns `None` for fallback.
pub(crate) fn try_compile_dag_to_ir(
    dag: &Dag,
    root: Id,
    namespace: &str,
    utility_namespace: &str,
    split_top_level: bool,
) -> Option<AvroIr> {
    if split_top_level || dag.has_definition_pointer || !dag.meta(root).can_direct_avro() {
        return None;
    }
    let mut lowerer = Lowerer::new(dag, utility_namespace);
    lowerer.lower_root(root, namespace);
    Some(lowerer.ir)
}

/// Compile `dag[root]` directly into an Avro `serde_json::Value` when admitted.
pub(crate) fn try_compile_dag_to_avro(
    dag: &Dag,
    root: Id,
    namespace: &str,
    utility_namespace: &str,
    split_top_level: bool,
) -> Option<Value> {
    let ir = try_compile_dag_to_ir(dag, root, namespace, utility_namespace, split_top_level)?;
    Some(ir.emit_value())
}

fn lazy_generic_value() -> Value {
    let simple = vec![
        Value::String("null".to_string()),
        Value::String("boolean".to_string()),
        Value::String("int".to_string()),
        Value::String("long".to_string()),
        Value::String("float".to_string()),
        Value::String("double".to_string()),
        Value::String("bytes".to_string()),
        Value::String("string".to_string()),
    ];
    let mut l2 = simple.clone();
    let mut arr_s = Map::with_capacity(2);
    arr_s.insert("type".to_string(), Value::String("array".to_string()));
    arr_s.insert("items".to_string(), Value::Array(simple.clone()));
    l2.push(Value::Object(arr_s));
    let mut map_s = Map::with_capacity(2);
    map_s.insert("type".to_string(), Value::String("map".to_string()));
    map_s.insert("values".to_string(), Value::Array(simple.clone()));
    l2.push(Value::Object(map_s));

    let mut l1 = simple;
    let mut arr_l2 = Map::with_capacity(2);
    arr_l2.insert("type".to_string(), Value::String("array".to_string()));
    arr_l2.insert("items".to_string(), Value::Array(l2.clone()));
    l1.push(Value::Object(arr_l2));
    let mut map_l2 = Map::with_capacity(2);
    map_l2.insert("type".to_string(), Value::String("map".to_string()));
    map_l2.insert("values".to_string(), Value::Array(l2));
    l1.push(Value::Object(map_l2));
    Value::Array(l1)
}

#[cfg(feature = "finalise-bench")]
fn lazy_generic_json() -> String {
    const SIMPLE: &str = "[\"null\",\"boolean\",\"int\",\"long\",\"float\",\"double\",\"bytes\",\"string\"]";
    let mut s = String::with_capacity(512);
    let _ = write!(
        s,
        "[\"null\",\"boolean\",\"int\",\"long\",\"float\",\"double\",\"bytes\",\"string\",{{\"type\":\"array\",\"items\":[\"null\",\"boolean\",\"int\",\"long\",\"float\",\"double\",\"bytes\",\"string\",{{\"type\":\"array\",\"items\":{SIMPLE}}},{{\"type\":\"map\",\"values\":{SIMPLE}}}]}},{{\"type\":\"map\",\"values\":[\"null\",\"boolean\",\"int\",\"long\",\"float\",\"double\",\"bytes\",\"string\",{{\"type\":\"array\",\"items\":{SIMPLE}}},{{\"type\":\"map\",\"values\":{SIMPLE}}}]}}]"
    );
    s
}
