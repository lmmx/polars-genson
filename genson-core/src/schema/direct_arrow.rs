//! Direct `Dag -> AvroIr -> (ArrowFields, NormalisePlan/ArrowPlan)` compiler
//! (`compile-direct-arrow` — C3).
//!
//! Eliminates `F3..F7b` JSON Schema and Avro `serde_json::Value` materialisation on
//! Arrow/Parquet consumers while preserving:
//! - exact `prune_schema` + `avro_record_fields` field names, types, nullability, and key order,
//! - exact `Err("Unsupported Avro type: {ns}.{final_name}")` parity on duplicate identical subrecords,
//! - exact `NormalisePlan::to_arrow` / `ArrowPlan` decode behavior.

use crate::dag::{Dag, Id};
use crate::normalise::{NormaliseConfig, NormalisePlan};
use crate::schema::direct_avro::{
    try_compile_dag_to_ir, AvroIr, AvroNode, AvroPrim, AvroRoot, AvroTypeId, FinalName,
    ResolvedPlan, StrId,
};
use arrow::datatypes::{DataType as ArrowDataType, Field as ArrowField, Fields as ArrowFields};
use rustc_hash::{FxHashMap, FxHashSet};
use std::collections::HashSet;
use std::sync::Arc;

/// Owned `AvroIr` + optional collision plan from which `NormalisePlan<'_>` can borrow
/// field names without allocating any `serde_json::Value`.
pub(crate) struct DirectAvroArtifact {
    pub(crate) ir: AvroIr,
    pub(crate) resolved: Option<ResolvedPlan>,
}

impl DirectAvroArtifact {
    pub(crate) fn compile_from_dag(
        dag: &Dag,
        root: Id,
        namespace: &str,
        utility_namespace: &str,
        split_top_level: bool,
    ) -> Option<Self> {
        let ir = try_compile_dag_to_ir(dag, root, namespace, utility_namespace, split_top_level)?;
        let resolved = ir.resolve();
        Some(DirectAvroArtifact { ir, resolved })
    }

    /// Build `arrow::datatypes::Fields` directly from `AvroIr` with `prune_schema` semantics
    /// and exact string-ref error parity (`parquet.rs:525-603`).
    pub(crate) fn compile_arrow_fields(
        &self,
        prune: &HashSet<String>,
        native_map: bool,
    ) -> Result<ArrowFields, String> {
        let AvroRoot::Node(root_id) = self.ir.root else {
            return Ok(ArrowFields::empty());
        };
        let mut cache: Vec<Option<ArrowDataType>> = if self.resolved.is_none() {
            vec![None; self.ir.nodes.len()]
        } else {
            Vec::new()
        };
        match &self.resolved {
            None => self.record_fields_fast(root_id, prune, native_map, &mut cache),
            Some(plan) => {
                let mut cursor = 0usize;
                let mut seen: FxHashSet<(StrId, FinalName)> = FxHashSet::default();
                let mut fields_out = Vec::new();
                if let AvroNode::Record { ns, fields, .. } = &self.ir.nodes[root_id as usize] {
                    let fname = plan.occ_names[cursor];
                    cursor += 1;
                    seen.insert((*ns, fname));
                    for &(fn_id, ft_id) in fields {
                        let name = self.ir.str_of(fn_id);
                        if prune.contains(name) {
                            self.visit_pruned_resolved(ft_id, plan, &mut cursor, &mut seen);
                            continue;
                        }
                        let dt = self.type_resolved(ft_id, prune, native_map, plan, &mut cursor, &mut seen)?;
                        fields_out.push(ArrowField::new(name, dt, true));
                    }
                }
                Ok(fields_out.into())
            }
        }
    }

    /// Walk a pruned subtree on the resolved path identically to `adjust_resolved_dependencies`:
    /// register first-seen `(ns, final_name)` in `seen` and recurse into its fields; only skip
    /// cursors without descending when `(ns, final_name)` was already seen.
    fn visit_pruned_resolved(
        &self,
        id: AvroTypeId,
        plan: &ResolvedPlan,
        cursor: &mut usize,
        seen: &mut FxHashSet<(StrId, FinalName)>,
    ) {
        match &self.ir.nodes[id as usize] {
            AvroNode::Prim(_) | AvroNode::Generic => {}
            AvroNode::Array(items) => self.visit_pruned_resolved(*items, plan, cursor, seen),
            AvroNode::Map { values, .. } => self.visit_pruned_resolved(*values, plan, cursor, seen),
            AvroNode::Union(members) => {
                for &m in members {
                    self.visit_pruned_resolved(m, plan, cursor, seen);
                }
            }
            AvroNode::Record { ns, fields, .. } => {
                let fname = plan.occ_names[*cursor];
                *cursor += 1;
                if !seen.insert((*ns, fname)) {
                    self.ir.skip_record_cursors(fields, cursor);
                    return;
                }
                for &(_, ft_id) in fields {
                    self.visit_pruned_resolved(ft_id, plan, cursor, seen);
                }
            }
        }
    }

    fn type_fast(
        &self,
        id: AvroTypeId,
        prune: &HashSet<String>,
        native_map: bool,
        cache: &mut [Option<ArrowDataType>],
    ) -> Result<ArrowDataType, String> {
        if let Some(ref dt) = cache[id as usize] {
            return Ok(dt.clone());
        }
        let null_id = self.ir.prim(AvroPrim::Null);
        let dt = match &self.ir.nodes[id as usize] {
            AvroNode::Prim(p) => prim_to_arrow(*p)?,
            AvroNode::Generic => ArrowDataType::Boolean,
            AvroNode::Array(items) => {
                let inner = self.type_fast(*items, prune, native_map, cache)?;
                ArrowDataType::new_list(inner, true)
            }
            AvroNode::Map { values, .. } => {
                let vdt = self.type_fast(*values, prune, native_map, cache)?;
                map_to_arrow(vdt, native_map)
            }
            AvroNode::Union(members) => {
                match members.iter().find(|&&m| m != null_id) {
                    Some(&first) => self.type_fast(first, prune, native_map, cache)?,
                    None => ArrowDataType::Null,
                }
            }
            AvroNode::Record { .. } => {
                ArrowDataType::Struct(self.record_fields_fast(id, prune, native_map, cache)?)
            }
        };
        cache[id as usize] = Some(dt.clone());
        Ok(dt)
    }

    fn record_fields_fast(
        &self,
        id: AvroTypeId,
        prune: &HashSet<String>,
        native_map: bool,
        cache: &mut [Option<ArrowDataType>],
    ) -> Result<ArrowFields, String> {
        let AvroNode::Record { fields, .. } = &self.ir.nodes[id as usize] else {
            return Ok(ArrowFields::empty());
        };
        let mut out = Vec::with_capacity(fields.len());
        for &(fn_id, ft_id) in fields {
            let name = self.ir.str_of(fn_id);
            if prune.contains(name) {
                continue;
            }
            let dt = self.type_fast(ft_id, prune, native_map, cache)?;
            out.push(ArrowField::new(name, dt, true));
        }
        Ok(out.into())
    }

    fn type_resolved(
        &self,
        id: AvroTypeId,
        prune: &HashSet<String>,
        native_map: bool,
        plan: &ResolvedPlan,
        cursor: &mut usize,
        seen: &mut FxHashSet<(StrId, FinalName)>,
    ) -> Result<ArrowDataType, String> {
        let null_id = self.ir.prim(AvroPrim::Null);
        match &self.ir.nodes[id as usize] {
            AvroNode::Prim(p) => prim_to_arrow(*p),
            AvroNode::Generic => Ok(ArrowDataType::Boolean),
            AvroNode::Array(items) => {
                let inner = self.type_resolved(*items, prune, native_map, plan, cursor, seen)?;
                Ok(ArrowDataType::new_list(inner, true))
            }
            AvroNode::Map { values, .. } => {
                let vdt = self.type_resolved(*values, prune, native_map, plan, cursor, seen)?;
                Ok(map_to_arrow(vdt, native_map))
            }
            AvroNode::Union(members) => {
                // Adjacent dedup cannot change the first non-null member. Only
                // lower that member. On failure unwind the entire traversal:
                // a partially consumed occurrence cursor must never be reused.
                // Ignored branches still define names visible to later fields.
                let mut selected = None;
                for &m in members {
                    if selected.is_none() && m != null_id {
                        selected = Some(self.type_resolved(m, prune, native_map, plan, cursor, seen)?);
                    } else {
                        self.visit_pruned_resolved(m, plan, cursor, seen);
                    }
                }
                Ok(selected.unwrap_or(ArrowDataType::Null))
            }
            AvroNode::Record { ns, fields, .. } => {
                let fname = plan.occ_names[*cursor];
                *cursor += 1;
                let final_name = plan.name_str(&self.ir, fname);
                if !seen.insert((*ns, fname)) {
                    self.ir.skip_record_cursors(fields, cursor);
                    return Err(format!(
                        "Unsupported Avro type: {}.{}",
                        self.ir.str_of(*ns),
                        final_name
                    ));
                }
                let mut out = Vec::with_capacity(fields.len());
                for &(fn_id, ft_id) in fields {
                    let name = self.ir.str_of(fn_id);
                    if prune.contains(name) {
                        self.visit_pruned_resolved(ft_id, plan, cursor, seen);
                        continue;
                    }
                    let dt = self.type_resolved(ft_id, prune, native_map, plan, cursor, seen)?;
                    out.push(ArrowField::new(name, dt, true));
                }
                Ok(ArrowDataType::Struct(out.into()))
            }
        }
    }

    /// Build a `NormalisePlan<'_>` borrowing field names directly from `self.ir.strings`.
    pub(crate) fn compile_normalise_plan<'s>(
        &'s self,
        cfg: &'s NormaliseConfig,
        prune: &HashSet<String>,
    ) -> NormalisePlan<'s> {
        NormalisePlan::from_avro_ir(&self.ir, self.resolved.as_ref(), cfg, prune)
    }

    /// Check `has_union` on the unpruned resolved `AvroIr` (`plan.rs:142-156`).
    #[allow(dead_code)]
    pub(crate) fn check_has_union(&self) -> bool {
        let AvroRoot::Node(root_id) = self.ir.root else {
            return false;
        };
        match &self.resolved {
            None => {
                let mut memo: FxHashMap<AvroTypeId, bool> = FxHashMap::default();
                self.has_union_fast(root_id, &mut memo)
            }
            Some(plan) => {
                let mut cursor = 0usize;
                let mut seen = FxHashSet::default();
                self.has_union_resolved(root_id, plan, &mut cursor, &mut seen)
            }
        }
    }

    #[allow(dead_code)]
    fn has_union_fast(&self, id: AvroTypeId, memo: &mut FxHashMap<AvroTypeId, bool>) -> bool {
        if let Some(&b) = memo.get(&id) {
            return b;
        }
        let null_id = self.ir.prim(AvroPrim::Null);
        let res = match &self.ir.nodes[id as usize] {
            AvroNode::Prim(_) => false,
            AvroNode::Generic => true,
            AvroNode::Array(items) => self.has_union_fast(*items, memo),
            AvroNode::Map { values, .. } => self.has_union_fast(*values, memo),
            AvroNode::Union(members) => {
                members.iter().filter(|&&m| m != null_id).count() > 1
                    || members.iter().any(|&m| self.has_union_fast(m, memo))
            }
            AvroNode::Record { fields, .. } => {
                fields.iter().any(|&(_, ft)| self.has_union_fast(ft, memo))
            }
        };
        memo.insert(id, res);
        res
    }

    #[allow(dead_code)]
    fn has_union_resolved(
        &self,
        id: AvroTypeId,
        plan: &ResolvedPlan,
        cursor: &mut usize,
        seen: &mut FxHashSet<(StrId, FinalName)>,
    ) -> bool {
        let null_id = self.ir.prim(AvroPrim::Null);
        match &self.ir.nodes[id as usize] {
            AvroNode::Prim(_) => false,
            AvroNode::Generic => true,
            AvroNode::Array(items) => self.has_union_resolved(*items, plan, cursor, seen),
            AvroNode::Map { values, .. } => self.has_union_resolved(*values, plan, cursor, seen),
            AvroNode::Union(members) => {
                let mut non_null = 0usize;
                let mut any_nested = false;
                let mut prev_key: Option<RefOrPrimKey> = None;
                for &m in members {
                    let key = match &self.ir.nodes[m as usize] {
                        AvroNode::Prim(p) => Some(RefOrPrimKey::Prim(*p)),
                        AvroNode::Record { ns, fields, .. } => {
                            let fname = plan.occ_names[*cursor];
                            *cursor += 1;
                            if !seen.insert((*ns, fname)) {
                                self.ir.skip_record_cursors(fields, cursor);
                                Some(RefOrPrimKey::Ref(*ns, fname))
                            } else {
                                for &(_, ft) in fields {
                                    any_nested |= self.has_union_resolved(ft, plan, cursor, seen);
                                }
                                None
                            }
                        }
                        _ => {
                            any_nested |= self.has_union_resolved(m, plan, cursor, seen);
                            None
                        }
                    };
                    if prev_key.is_some() && prev_key == key {
                        continue;
                    }
                    prev_key = key;
                    if m != null_id {
                        non_null += 1;
                    }
                }
                non_null > 1 || any_nested
            }
            AvroNode::Record { ns, fields, .. } => {
                let fname = plan.occ_names[*cursor];
                *cursor += 1;
                if !seen.insert((*ns, fname)) {
                    self.ir.skip_record_cursors(fields, cursor);
                    return false;
                }
                let mut any = false;
                for &(_, ft) in fields {
                    any |= self.has_union_resolved(ft, plan, cursor, seen);
                }
                any
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RefOrPrimKey {
    Prim(AvroPrim),
    Ref(StrId, FinalName),
}

#[inline(always)]
fn prim_to_arrow(p: AvroPrim) -> Result<ArrowDataType, String> {
    match p {
        AvroPrim::String => Ok(ArrowDataType::Utf8),
        AvroPrim::Bytes => Err("Unsupported Avro type: bytes".to_string()),
        AvroPrim::Int | AvroPrim::Long => Ok(ArrowDataType::Int64),
        AvroPrim::Float | AvroPrim::Double => Ok(ArrowDataType::Float64),
        AvroPrim::Boolean => Ok(ArrowDataType::Boolean),
        AvroPrim::Null => Ok(ArrowDataType::Null),
    }
}

#[inline]
fn map_to_arrow(values: ArrowDataType, native_map: bool) -> ArrowDataType {
    if native_map {
        let entries = ArrowDataType::Struct(
            vec![
                ArrowField::new("key", ArrowDataType::Utf8, false),
                ArrowField::new("value", values, true),
            ]
            .into(),
        );
        ArrowDataType::Map(Arc::new(ArrowField::new("entries", entries, false)), false)
    } else {
        let entry = ArrowDataType::Struct(
            vec![
                ArrowField::new("key", ArrowDataType::Utf8, true),
                ArrowField::new("value", values, true),
            ]
            .into(),
        );
        ArrowDataType::new_list(entry, true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dag::Dag;
    use crate::normalise::{prune_schema, MapEncoding, NormaliseConfig, NormalisePlan};
    use crate::parquet::{avro_record_fields, values_to_struct_array};
    use crate::schema::core::SchemaInferenceResult;
    use crate::schema::direct_avro::try_compile_dag_to_avro;
    use crate::schema::reorder_unions;
    use serde_json::{json, Value};

    fn assert_direct_schema_parity(
        label: &str,
        schema: &Value,
        prune: &HashSet<String>,
        native_map: bool,
        rows: &[Value],
    ) {
        let mut dag = Dag::new();
        let root = dag.intern_value(schema);

        // Shipped reference
        let mut reord = schema.clone();
        reorder_unions(&mut reord);
        let ref_avro = SchemaInferenceResult {
            schema: reord,
            processed_count: 1,
        }
        .to_avro_schema("genson", Some(""), Some(""), false);
        let ref_avro_bytes = serde_json::to_string(&ref_avro).unwrap();

        let mut ref_pruned = ref_avro.clone();
        prune_schema(&mut ref_pruned, prune);
        let ref_fields = avro_record_fields(&ref_pruned, native_map);

        // Direct C2 + C3
        let Some(cand_avro) = try_compile_dag_to_avro(&dag, root, "genson", "", false) else {
            // Must be exotic/depth fallback
            return;
        };
        let cand_avro_bytes = serde_json::to_string(&cand_avro).unwrap();
        assert_eq!(ref_avro_bytes, cand_avro_bytes, "{label}: C2 Avro bytes mismatch");

        let art = DirectAvroArtifact::compile_from_dag(&dag, root, "genson", "", false)
            .expect("admitted by C2 must be admitted by C3");
        let cand_fields = art.compile_arrow_fields(prune, native_map);
        match (&ref_fields, &cand_fields) {
            (Ok(rf), Ok(cf)) => assert_eq!(
                format!("{rf:?}"),
                format!("{cf:?}"),
                "{label}: C3 ArrowFields mismatch"
            ),
            (Err(re), Err(ce)) => assert_eq!(re, ce, "{label}: C3 Arrow Err mismatch"),
            _ => panic!("{label}: C3 Arrow Ok/Err mismatch: {ref_fields:?} vs {cand_fields:?}"),
        }

        if let (Ok(rf), Ok(cf)) = (ref_fields, cand_fields) {
            if !rf.is_empty() && !rows.is_empty() {
                let norm_cfg = NormaliseConfig {
                    empty_as_null: true,
                    coerce_string: false,
                    map_encoding: if native_map { MapEncoding::Mapping } else { MapEncoding::KeyValueEntries },
                    wrap_root: None,
                };
                let rp = NormalisePlan::new(&ref_avro, &norm_cfg, prune);
                let cp = art.compile_normalise_plan(&norm_cfg, prune);
                let text_rows: Vec<String> = rows
                    .iter()
                    .map(|v| serde_json::to_string(v).unwrap())
                    .collect();
                let refs: Vec<Option<&str>> = text_rows.iter().map(|s| Some(s.as_str())).collect();
                let ra = rp.to_arrow(&rf).and_then(|p| p.normalise(&refs, 0)).map(|x| x.0);
                let ca = cp.to_arrow(&cf).and_then(|p| p.normalise(&refs, 0)).map(|x| x.0);
                match (ra, ca) {
                    (Some(a), Some(b)) => assert_eq!(a, b, "{label}: C3 StructArray mismatch"),
                    (None, None) => {
                        let rv: Vec<Value> = rows.iter().map(|v| rp.normalise(v.clone()).0).collect();
                        let cv: Vec<Value> = rows.iter().map(|v| cp.normalise(v.clone()).0).collect();
                        assert_eq!(
                            values_to_struct_array(&rv, &rf),
                            values_to_struct_array(&cv, &cf),
                            "{label}: C3 fallback StructArray mismatch"
                        );
                    }
                    _ => panic!("{label}: C3 to_arrow Some/None mismatch"),
                }
            }
        }
    }

    #[test]
    fn resolved_union_nested_error_and_ignored_definitions() {
        use crate::schema::direct_avro::AvroIr;
        for selected in [true, false] {
            let mut ir = AvroIr::new();
            let ns = ir.intern_str("genson");
            let name = ir.intern_str("leaf");
            let leaf = ir.intern_node(AvroNode::Record {
                ns,
                name,
                fields: vec![],
            });
            let key = ir.intern_str("k");
            let bytes = ir.prim(AvroPrim::Bytes);
            let inner = ir.intern_str("inner");
            let nested = ir.intern_node(AvroNode::Record {
                ns,
                name: inner,
                fields: vec![(key, bytes), (inner, leaf)],
            });
            let outer = ir.intern_str("outer");
            let branch = ir.intern_node(AvroNode::Record {
                ns,
                name: outer,
                fields: vec![(key, nested), (inner, leaf)],
            });
            let mut members = vec![ir.prim(AvroPrim::Null)];
            if !selected {
                members.push(ir.prim(AvroPrim::String));
            }
            members.extend([branch, leaf]);
            let union = ir.intern_node(AvroNode::Union(members));
            let name = ir.intern_str("root");
            ir.root = AvroRoot::Node(ir.intern_node(AvroNode::Record {
                ns,
                name,
                fields: vec![(key, union), (inner, leaf)],
            }));
            ir.has_collision = true;
            let art = DirectAvroArtifact {
                resolved: ir.resolve(),
                ir,
            };
            for native in [false, true] {
                for prune in [HashSet::new(), HashSet::from(["k".into()])] {
                    let mut avro = art.ir.emit_value();
                    prune_schema(&mut avro, &prune);
                    let expected = avro_record_fields(&avro, native);
                    let ty = if selected && prune.is_empty() {
                        "bytes"
                    } else {
                        "genson.leaf"
                    };
                    assert_eq!(expected, Err(format!("Unsupported Avro type: {ty}")));
                    assert_eq!(art.compile_arrow_fields(&prune, native), expected);
                }
            }
        }
    }

    #[test]
    fn test_direct_c2_c3_adversarial_and_fallbacks() {
        let empty_prune = HashSet::new();
        let prune_first: HashSet<String> = ["first"].into_iter().map(String::from).collect();

        // 1. Pruned first occurrence of duplicate record (`first` pruned, `second` unpruned -> Err!)
        let dup_pruned = json!({
            "type": "object",
            "properties": {
                "first": {"type": "object", "properties": {"a": {"type": "string"}}},
                "second": {"type": "object", "properties": {"a": {"type": "string"}}}
            }
        });
        assert_direct_schema_parity("dup_distinct_names", &dup_pruned, &prune_first, false, &[]);

        // Same sanitized name inside array + pruned field holding first occurrence
        let dup_same_name = json!({
            "type": "object",
            "properties": {
                "first": {
                    "type": "object",
                    "properties": {"sub": {"type": "object", "properties": {"k": {"type": "integer"}}}}
                },
                "arr": {
                    "type": "array",
                    "items": {"type": "object", "properties": {"k": {"type": "integer"}}}
                }
            }
        });
        assert_direct_schema_parity("dup_same_name_pruned_first", &dup_same_name, &prune_first, false, &[]);

        // 2. Non-commutative prepareForAvro (`f2 ∘ f1`): anyOf([array({}), ["object", "string"]])
        let f2_f1 = json!({
            "type": "object",
            "properties": {
                "x": {
                    "anyOf": [
                        {"type": "array", "items": {}},
                        {"type": ["object", "string"]}
                    ]
                }
            },
            "required": ["x"]
        });
        assert_direct_schema_parity("f2_f1_noncomm", &f2_f1, &empty_prune, false, &[json!({"x": ["a"]})]);

        // 3. Nullable empty array bug (`core.rs:289`) preserved
        let core289 = json!({
            "type": "object",
            "properties": {
                "a": {"type": ["null", "array"], "items": {}}
            }
        });
        assert_direct_schema_parity("core289", &core289, &empty_prune, false, &[json!({"a": null})]);

        // 4. Optional null-only field -> `["null"]`
        let opt_null = json!({
            "type": "object",
            "properties": {"n": {"type": "null"}}
        });
        assert_direct_schema_parity("opt_null", &opt_null, &empty_prune, false, &[json!({"n": null})]);

        // 5. Empty root record -> wrapped with inner `document_1`
        let empty_root = json!({"type": "object", "properties": {}});
        assert_direct_schema_parity("empty_root", &empty_root, &empty_prune, false, &[]);

        // 6. Root map with nested record
        let root_map = json!({
            "type": "object",
            "additionalProperties": {
                "type": "object",
                "properties": {"v": {"type": "number"}}
            }
        });
        assert_direct_schema_parity("root_map", &root_map, &empty_prune, false, &[json!({"k": {"v": 1.5}})]);
        assert_direct_schema_parity("root_map_native", &root_map, &empty_prune, true, &[]);

        // 7. Root array, scalar, type list
        assert_direct_schema_parity("root_array", &json!({"type": "array", "items": {"type": "integer"}}), &empty_prune, false, &[]);
        assert_direct_schema_parity("root_scalar", &json!({"type": "string"}), &empty_prune, false, &[]);
        assert_direct_schema_parity("root_typelist", &json!({"type": ["string", "integer"]}), &empty_prune, false, &[]);

        // 8. Exact exotic keyword bailouts must return None
        let mixed = json!({"type":"object","properties":{"f":{"anyOf":[
            {"type":"array","items":{}},{"type":["string","integer"]}
        ]}}});
        let mut dag = Dag::new();
        let root = dag.intern_value(&mixed);
        assert!(try_compile_dag_to_avro(&dag, root, "genson", "", false).is_some());
        assert_direct_schema_parity("scalar_order", &mixed, &empty_prune, false, &[json!({"f":[]})]);

        let duplicate = json!({"type":"object","properties":{
            "a-b":{"type":"object","properties":{"v":{}},"required":["v"]},
            "a_b":{"type":"object","properties":{"v":{"anyOf":[{}]}},"required":["v"]}
        }});
        let mut dag = Dag::new();
        let root = dag.intern_value(&duplicate);
        let art = DirectAvroArtifact::compile_from_dag(&dag, root, "genson", "", false).unwrap();
        assert!(art.compile_arrow_fields(&empty_prune, false).is_err());
        assert_direct_schema_parity("generic_alias", &duplicate, &empty_prune, false, &[]);

        let mut misleading = json!({"type":"integer"});
        for _ in 0..41 {
            misleading = json!({"type":"array", "items":misleading, "properties":{}});
        }
        let exotics = [
            json!({"type":"object","properties":{"a":misleading}}),
            json!({"type":"object","properties":{"#/$defs/x":{"type":"integer"}}}),
            json!({"type":"object","properties":{"a":{"type":"object","properties":{
                "#/definitions/y":{"type":"integer"}
            }}}}),
            json!({"type":"object","properties":{"f":true}}),
            json!({"type":"object","properties":{"f":[{"type":"integer"}]}}),
            json!({"type":"object","properties":{"f":{"anyOf":[false]}}}),
            json!({"type": "object", "properties": {"a": {"type": "string", "description": "hi"}}}),
            json!({"type": "object", "properties": {"a": {"type": "string", "format": "uuid"}}}),
            json!({"type": "object", "properties": {"a": {"enum": ["x", "y"]}}}),
            json!({"type": "object", "properties": {"a": {"const": "x"}}}),
            json!({"type": "object", "patternProperties": {"^a": {"type": "string"}}}),
            json!({"type": "object", "$defs": {"d": {"type": "string"}}, "properties": {"a": {"$ref": "#/$defs/d"}}}),
            json!({"type": "object", "anyOf": [{"type": "string"}], "properties": {}}),
            json!({"type": "object", "properties": {"a": {"type": ["null", "null"]}}}),
        ];
        for (i, ex) in exotics.iter().enumerate() {
            let mut dag = Dag::new();
            let root = dag.intern_value(ex);
            assert!(
                try_compile_dag_to_avro(&dag, root, "genson", "", false).is_none(),
                "exotic case {i} must fall back"
            );
        }

        // 9. Depth >= 35 non-record chain must fall back
        let mut deep = json!({"type": "integer"});
        for _ in 0..36 {
            deep = json!({"type": "array", "items": deep});
        }
        let deep_root = json!({"type": "object", "properties": {"d": deep}});
        let mut dag = Dag::new();
        let root = dag.intern_value(&deep_root);
        assert!(
            try_compile_dag_to_avro(&dag, root, "genson", "", false).is_none(),
            "depth 36 array chain must fall back"
        );
    }
}
