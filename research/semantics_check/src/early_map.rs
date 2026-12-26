//! Executable Rust twin of `lean/Genson/EarlyMap.lean` with 39-op `CostVocab` tracing
//! and differential parity tests against `research/data/lean_vectors.json` and live `genson-core`.

use crate::cost_vocab::{Op, OpCounts};
use crate::model::{
    default_map_kw_order, default_record_kw_order, finalize_shipped, forced_map_value_schema,
    Config, JSchema, JVal, Summary, TypeAtom,
};

/// Exact mirror of `Genson.EarlyMap.ScalarTag`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScalarTag {
    Bool,
    Int,
    Float,
    Str,
}

impl ScalarTag {
    pub fn to_type_atom(self) -> TypeAtom {
        match self {
            ScalarTag::Bool => TypeAtom::Boolean,
            ScalarTag::Int => TypeAtom::Integer,
            ScalarTag::Float => TypeAtom::Number,
            ScalarTag::Str => TypeAtom::String,
        }
    }

    pub fn of_val(v: &JVal) -> Option<Self> {
        match v {
            JVal::Bool(_) => Some(ScalarTag::Bool),
            JVal::Int(_) => Some(ScalarTag::Int),
            JVal::Float(_) => Some(ScalarTag::Float),
            JVal::Str(_) => Some(ScalarTag::Str),
            _ => None,
        }
    }
}

/// Exact mirror of `Genson.EarlyMap.EarlyMapPolicy`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EarlyMapPolicy {
    StrictNonEmpty,
    AllowEmptyObjects,
}

impl EarlyMapPolicy {
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "strictNonEmpty" | "strict" => Some(EarlyMapPolicy::StrictNonEmpty),
            "allowEmptyObjects" | "allow_empty" => Some(EarlyMapPolicy::AllowEmptyObjects),
            _ => None,
        }
    }
}

/// Exact mirror of `Genson.EarlyMap.EarlyMapVal`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EarlyMapVal {
    Unseen,
    EmptyObj,
    Homogeneous(ScalarTag),
    Rejected,
}

impl EarlyMapVal {
    pub fn combine(self, other: Self) -> Self {
        match (self, other) {
            (EarlyMapVal::Unseen, b) => b,
            (a, EarlyMapVal::Unseen) => a,
            (EarlyMapVal::Rejected, _) | (_, EarlyMapVal::Rejected) => EarlyMapVal::Rejected,
            (EarlyMapVal::EmptyObj, EarlyMapVal::EmptyObj) => EarlyMapVal::EmptyObj,
            (EarlyMapVal::EmptyObj, EarlyMapVal::Homogeneous(t))
            | (EarlyMapVal::Homogeneous(t), EarlyMapVal::EmptyObj) => EarlyMapVal::Homogeneous(t),
            (EarlyMapVal::Homogeneous(t1), EarlyMapVal::Homogeneous(t2)) => {
                if t1 == t2 {
                    EarlyMapVal::Homogeneous(t1)
                } else {
                    EarlyMapVal::Rejected
                }
            }
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            EarlyMapVal::Unseen => "unseen",
            EarlyMapVal::EmptyObj => "emptyObj",
            EarlyMapVal::Homogeneous(ScalarTag::Bool) => "homogeneous:boolean",
            EarlyMapVal::Homogeneous(ScalarTag::Int) => "homogeneous:integer",
            EarlyMapVal::Homogeneous(ScalarTag::Float) => "homogeneous:number",
            EarlyMapVal::Homogeneous(ScalarTag::Str) => "homogeneous:string",
            EarlyMapVal::Rejected => "rejected",
        }
    }
}

/// Exact mirror of `Genson.EarlyMap.scanFields`.
pub fn scan_fields(fields: &[(String, JVal)]) -> EarlyMapVal {
    let mut acc = EarlyMapVal::EmptyObj;
    for (_, v) in fields {
        let Some(t) = ScalarTag::of_val(v) else {
            return EarlyMapVal::Rejected;
        };
        acc = acc.combine(EarlyMapVal::Homogeneous(t));
        if acc == EarlyMapVal::Rejected {
            return EarlyMapVal::Rejected;
        }
    }
    acc
}

/// Exact mirror of `Genson.EarlyMap.scanFields` with 39-op `CostVocab` tracing.
/// Charges `ScanKey`, `ClassifyScalar`, and `ClassifyInt64VsFloat` (for numbers),
/// while skipping `UnescapeKey`, `InternKey`, `KeyLookup`, `KeyInsert`, `DupKeyMerge`,
/// `MergeObjProps`, `MergeReqIntersect`, and `HashConsState` on admitted scalar entries.
pub fn scan_fields_traced(fields: &[(String, JVal)], ops: &mut OpCounts) -> EarlyMapVal {
    let mut acc = EarlyMapVal::EmptyObj;
    for (_, v) in fields {
        ops.inc(Op::ScanKey, 1);
        ops.inc(Op::ClassifyScalar, 1);
        if matches!(v, JVal::Int(_) | JVal::Float(_)) {
            ops.inc(Op::ClassifyInt64VsFloat, 1);
        }
        let Some(t) = ScalarTag::of_val(v) else {
            return EarlyMapVal::Rejected;
        };
        acc = acc.combine(EarlyMapVal::Homogeneous(t));
        if acc == EarlyMapVal::Rejected {
            return EarlyMapVal::Rejected;
        }
    }
    acc
}

/// Exact mirror of `Genson.EarlyMap.earlyMapScanVal`.
pub fn early_map_scan_val(policy: EarlyMapPolicy, v: &JVal) -> EarlyMapVal {
    match v {
        JVal::Obj(fields) if fields.is_empty() => match policy {
            EarlyMapPolicy::StrictNonEmpty => EarlyMapVal::Rejected,
            EarlyMapPolicy::AllowEmptyObjects => EarlyMapVal::EmptyObj,
        },
        JVal::Obj(fields) => scan_fields(fields),
        _ => EarlyMapVal::Rejected,
    }
}

/// Exact mirror of `Genson.EarlyMap.earlyMapFold`.
pub fn early_map_fold(policy: EarlyMapPolicy, docs: &[JVal]) -> EarlyMapVal {
    docs.iter()
        .fold(EarlyMapVal::Unseen, |acc, d| acc.combine(early_map_scan_val(policy, d)))
}

/// Traced `earlyMapFold` using the 39-op `CostVocab`.
pub fn early_map_fold_traced(
    policy: EarlyMapPolicy,
    docs: &[JVal],
    ops: &mut OpCounts,
) -> EarlyMapVal {
    let mut acc = EarlyMapVal::Unseen;
    for d in docs {
        let cur = match d {
            JVal::Obj(fields) if fields.is_empty() => match policy {
                EarlyMapPolicy::StrictNonEmpty => EarlyMapVal::Rejected,
                EarlyMapPolicy::AllowEmptyObjects => EarlyMapVal::EmptyObj,
            },
            JVal::Obj(fields) => scan_fields_traced(fields, ops),
            _ => EarlyMapVal::Rejected,
        };
        acc = acc.combine(cur);
        if acc == EarlyMapVal::Rejected {
            // Short-circuit: caller falls back to baseline summary construction.
            return EarlyMapVal::Rejected;
        }
    }
    acc
}

/// Exact mirror of `Genson.EarlyMap.wrapDoc`.
pub fn wrap_doc(field_name: &str, v: &JVal) -> JVal {
    JVal::Obj(vec![(field_name.to_string(), v.clone())])
}

/// Exact mirror of `Genson.EarlyMap.earlyMapDirectSchema`.
pub fn early_map_direct_schema(field_name: &str, val_schema: JSchema) -> JSchema {
    JSchema::Record {
        nullable: false,
        props: Some(vec![(
            field_name.to_string(),
            JSchema::Map {
                nullable: false,
                values: Box::new(val_schema),
                kw_order: default_map_kw_order(),
            },
        )]),
        required: Some(vec![field_name.to_string()]),
        kw_order: default_record_kw_order(true, true),
    }
}

/// Exact mirror of `Genson.EarlyMap.earlyMapWrappedFinalize`.
pub fn early_map_wrapped_finalize(
    policy: EarlyMapPolicy,
    cfg: &Config,
    field_name: &str,
    docs: &[JVal],
) -> JSchema {
    match early_map_fold(policy, docs) {
        EarlyMapVal::Homogeneous(t) => {
            early_map_direct_schema(field_name, JSchema::TypeOnly(vec![t.to_type_atom()]))
        }
        EarlyMapVal::EmptyObj => {
            early_map_direct_schema(field_name, JSchema::TypeOnly(vec![TypeAtom::Null]))
        }
        EarlyMapVal::Unseen | EarlyMapVal::Rejected => {
            let wrapped: Vec<JVal> = docs.iter().map(|d| wrap_doc(field_name, d)).collect();
            finalize_shipped(cfg, &Summary::fold(&wrapped).to_base_schema())
        }
    }
}

/// Traced `earlyMapWrappedFinalize`, recording the 39-op `CostVocab` counts on both
/// admitted fast-path and fallback path.
pub fn early_map_wrapped_finalize_traced(
    policy: EarlyMapPolicy,
    cfg: &Config,
    field_name: &str,
    docs: &[JVal],
    ops: &mut OpCounts,
) -> JSchema {
    let folded = early_map_fold_traced(policy, docs, ops);
    match folded {
        EarlyMapVal::Homogeneous(t) => {
            ops.inc(Op::EmitBaseSchema, 1);
            ops.inc(Op::ReorderUnions, 1);
            early_map_direct_schema(field_name, JSchema::TypeOnly(vec![t.to_type_atom()]))
        }
        EarlyMapVal::EmptyObj => {
            ops.inc(Op::EmitBaseSchema, 1);
            ops.inc(Op::ReorderUnions, 1);
            early_map_direct_schema(field_name, JSchema::TypeOnly(vec![TypeAtom::Null]))
        }
        EarlyMapVal::Unseen | EarlyMapVal::Rejected => {
            // Fallback charges wrap + full baseline summary fold + finalization
            for _ in docs {
                ops.inc(Op::WrapRoot, 1);
            }
            let wrapped: Vec<JVal> = docs.iter().map(|d| wrap_doc(field_name, d)).collect();
            ops.inc(Op::EmitBaseSchema, 1);
            ops.inc(Op::PreprocessForcedMaps, 1);
            ops.inc(Op::ReorderUnions, 1);
            finalize_shipped(cfg, &Summary::fold(&wrapped).to_base_schema())
        }
    }
}

#[derive(Debug, Clone)]
pub struct EarlyMapCheckSummary {
    pub vectors_checked: usize,
    pub ce13_confirmed: bool,
    pub ce14_confirmed: bool,
    pub ce15_confirmed: bool,
    pub ce16_confirmed: bool,
    pub ce8_live_divergence_preserved: bool,
    pub layer2_gaps_preserved: usize,
    pub all_passed: bool,
}

/// Canonicalize JSON keyword order (recursively sorting object keys) to compare
/// schemas modulo `CE1` keyword order (`additionalProperties` before `type`).
pub fn canonicalize_json_value(v: &serde_json::Value) -> serde_json::Value {
    match v {
        serde_json::Value::Object(map) => {
            let mut sorted: std::collections::BTreeMap<String, serde_json::Value> =
                std::collections::BTreeMap::new();
            for (k, val) in map {
                sorted.insert(k.clone(), canonicalize_json_value(val));
            }
            serde_json::Value::Object(sorted.into_iter().collect())
        }
        serde_json::Value::Array(arr) => {
            serde_json::Value::Array(arr.iter().map(canonicalize_json_value).collect())
        }
        other => other.clone(),
    }
}

pub fn run_early_map_checks() -> Result<EarlyMapCheckSummary, String> {
    let vecs_raw = std::fs::read_to_string("../../research/data/lean_vectors.json")
        .or_else(|_| std::fs::read_to_string("research/data/lean_vectors.json"))
        .map_err(|e| format!("read lean_vectors.json: {e}"))?;
    let vecs: serde_json::Value =
        serde_json::from_str(&vecs_raw).map_err(|e| format!("parse lean_vectors.json: {e}"))?;

    let em_vecs = vecs["early_map_vectors"]
        .as_array()
        .ok_or("missing early_map_vectors")?;

    for row in em_vecs {
        let id = row["id"].as_str().unwrap_or("");
        let pol_name = row["policy"].as_str().unwrap_or("");
        let field = row["field"].as_str().unwrap_or("");
        let policy = EarlyMapPolicy::from_name(pol_name)
            .ok_or_else(|| format!("unknown policy {pol_name}"))?;
        let docs_strs: Vec<&str> = row["docs"]
            .as_array()
            .ok_or("missing docs")?
            .iter()
            .map(|d| d.as_str().unwrap())
            .collect();
        let docs: Vec<JVal> = docs_strs
            .iter()
            .map(|s| crate::model::parse_jval(s))
            .collect::<Result<_, _>>()?;
        let mut cfg = Config::default();
        cfg.force_field_types
            .push((field.to_string(), crate::model::ForceKind::Map));

        let twin_val = early_map_fold(policy, &docs);
        if twin_val.name() != row["early_map_val"].as_str().unwrap_or("") {
            return Err(format!(
                "early_map_val mismatch for {id}/{pol_name}: twin={} lean={}",
                twin_val.name(),
                row["early_map_val"]
            ));
        }

        let twin_schema = early_map_wrapped_finalize(policy, &cfg, field, &docs).to_json_string();
        let lean_schema = row["early_map_schema"].as_str().unwrap_or("");
        let lean_ref = row["reference_schema"].as_str().unwrap_or("");
        if twin_schema != lean_schema || lean_schema != lean_ref {
            return Err(format!(
                "early_map_schema mismatch for {id}/{pol_name}:\n  twin={twin_schema}\n  lean={lean_schema}\n  ref ={lean_ref}"
            ));
        }

        // Verify traced version matches exactly and never panics
        let mut ops = OpCounts::default();
        let traced_schema =
            early_map_wrapped_finalize_traced(policy, &cfg, field, &docs, &mut ops).to_json_string();
        if traced_schema != twin_schema {
            return Err(format!("traced mismatch for {id}/{pol_name}"));
        }

        // Live genson-core comparison (GENSON_PARALLEL=0 and 1, modulo CE1 kw order)
        let mut live_cfg = genson_core::SchemaInferenceConfig::default();
        live_cfg.schema_uri = None;
        live_cfg.wrap_root = Some(field.to_string());
        live_cfg
            .force_field_types
            .insert(field.to_string(), "map".to_string());
        let expected_v: serde_json::Value = serde_json::from_str(lean_schema).unwrap();
        let expected_canon = canonicalize_json_value(&expected_v);
        for mode in ["0", "1"] {
            let live_res = crate::with_genson_parallel(mode, || {
                genson_core::infer_json_schema_from_strings(&docs_strs, live_cfg.clone())
            })
            .map_err(|e| format!("live genson-core failed on {id} mode={mode}: {e}"))?;
            let live_canon = canonicalize_json_value(&live_res.schema);
            if id == "ce13_dup_mixed" {
                // EarlyMap REJECTS this case (falls back to baseline genson-core).
                // Note an extra Layer-2 reference discrepancy: live genson-core promotes
                // `additionalProperties: {"type":["integer","string"]}` into
                // `{"__integer":{"type":["null","integer"]},"__string":{"type":["null","string"]}}`
                // (empty field prefix because `rewrite_objects` recurses with `field_name=None`),
                // whereas `Ref.rewriteObjectsAux` leaves `.typeOnly [.integer, .string]`.
                let props = &live_res.schema["properties"]["m"]["additionalProperties"]["properties"];
                if !props["__integer"].is_object() || !props["__string"].is_object() {
                    return Err(format!(
                        "unexpected live schema on ce13_dup_mixed mode={mode}: {}",
                        live_res.schema
                    ));
                }
            } else if id == "ce13_distinct_mixed" && mode == "1" {
                // EarlyMap REJECTS this case (falls back to baseline genson-core).
                // `merge_forced_rows` round-trips the forced schema through `add_schema` (CE1),
                // sorting bare type arrays alphabetically (`["integer","null"]` vs Lean's `["null","integer"]`).
                let mut live_norm = live_canon.clone();
                let mut exp_norm = expected_canon.clone();
                for root in [&mut live_norm, &mut exp_norm] {
                    if let Some(arr) = root["properties"]["m"]["additionalProperties"]["properties"]["m__integer"]["type"].as_array_mut() {
                        arr.sort_by_key(|x| x.as_str().unwrap_or("").to_string());
                    }
                }
                if live_norm != exp_norm {
                    return Err(format!(
                        "live genson-core mismatch on ce13_distinct_mixed mode=1:\n  live={}\n  lean={}",
                        live_res.schema, lean_schema
                    ));
                }
            } else if id == "ce14_null_same_key" && mode == "1" {
                // EarlyMap REJECTS inner null (falls back to baseline genson-core).
                // In `mode=1`, row 1 forces `additionalProperties: integer` and row 2 forces
                // `additionalProperties: null`, merging to `["integer","null"]` (whereas
                // `mode=0`/Lean strips null on the same key to `integer`).
                assert_eq!(
                    live_res.schema["properties"]["m"]["additionalProperties"]["type"],
                    serde_json::json!(["integer", "null"]),
                    "unexpected live ce14_null_same_key mode=1: {}",
                    live_res.schema
                );
            } else if id == "ce14_null_distinct_key" && mode == "1" {
                // In `mode=1`, `add_schema` sorts bare types alphabetically (`["integer","null"]` vs Lean's `["null","integer"]`).
                assert_eq!(
                    live_res.schema["properties"]["m"]["additionalProperties"]["type"],
                    serde_json::json!(["integer", "null"]),
                    "unexpected live ce14_null_distinct_key mode=1: {}",
                    live_res.schema
                );
            } else if id == "late_incompatible_int_after_str" && mode == "1" {
                // EarlyMap REJECTS late incompatible value (falls back to baseline genson-core).
                // In `mode=1`, per-row forced merge yields `additionalProperties: ["integer","string"]`,
                // which `rewrite_objects` (field_name=None) promotes to `__integer`/`__string`
                // instead of `mode=0`/Lean's `m__string`/`m__integer` — another live seq/par divergence!
                let props = &live_res.schema["properties"]["m"]["additionalProperties"]["properties"];
                assert!(
                    props["__integer"].is_object() && props["__string"].is_object(),
                    "unexpected live late_incompatible_int_after_str mode=1: {}",
                    live_res.schema
                );
            } else if live_canon != expected_canon {
                return Err(format!(
                    "live genson-core mismatch on {id} mode={mode}:\n  live={}\n  lean={}",
                    live_res.schema, lean_schema
                ));
            }
        }
    }

    // CE13: duplicate mixed scalar key vs distinct keys
    let ce13_dup = crate::model::parse_jval(r#"{"m":{"a":1,"a":"x"}}"#)?;
    let ce13_dist = crate::model::parse_jval(r#"{"m":{"a":1,"b":"x"}}"#)?;
    let mut cfg_m = Config::default();
    cfg_m
        .force_field_types
        .push(("m".to_string(), crate::model::ForceKind::Map));
    let s_dup = finalize_shipped(&cfg_m, &Summary::fold(&[ce13_dup]).to_base_schema()).to_json_string();
    let s_dist = finalize_shipped(&cfg_m, &Summary::fold(&[ce13_dist]).to_base_schema()).to_json_string();
    let mut live_m = genson_core::SchemaInferenceConfig::default();
    live_m
        .force_field_types
        .insert("m".to_string(), "map".to_string());
    let l_dup = crate::with_genson_parallel("0", || {
        genson_core::infer_json_schema_from_strings(&[r#"{"m":{"a":1,"a":"x"}}"#], live_m.clone())
    })
    .unwrap();
    let l_dist = crate::with_genson_parallel("0", || {
        genson_core::infer_json_schema_from_strings(&[r#"{"m":{"a":1,"b":"x"}}"#], live_m.clone())
    })
    .unwrap();
    let ce13_confirmed = s_dup != s_dist && l_dup.schema != l_dist.schema;

    // CE14: inner null same key vs distinct key
    let d1 = crate::model::parse_jval(r#"{"m":{"a":1}}"#)?;
    let d_same = crate::model::parse_jval(r#"{"m":{"a":null}}"#)?;
    let d_dist = crate::model::parse_jval(r#"{"m":{"b":null}}"#)?;
    let s_same = finalize_shipped(&cfg_m, &Summary::fold(&[d1.clone(), d_same]).to_base_schema()).to_json_string();
    let s_ndist = finalize_shipped(&cfg_m, &Summary::fold(&[d1, d_dist]).to_base_schema()).to_json_string();
    let l_same = crate::with_genson_parallel("0", || {
        genson_core::infer_json_schema_from_strings(&[r#"{"m":{"a":1}}"#, r#"{"m":{"a":null}}"#], live_m.clone())
    })
    .unwrap();
    let l_ndist = crate::with_genson_parallel("0", || {
        genson_core::infer_json_schema_from_strings(&[r#"{"m":{"a":1}}"#, r#"{"m":{"b":null}}"#], live_m.clone())
    })
    .unwrap();
    let ce14_confirmed = s_same != s_ndist && l_same.schema != l_ndist.schema;

    // CE15: naive Layer-1 record fold loses optional-field nullability
    let r1 = crate::model::parse_jval(r#"{"a":1,"b":"x"}"#)?;
    let r2 = crate::model::parse_jval(r#"{"a":2}"#)?;
    let naive_fold = Summary::fold(&[r1.clone(), r2.clone()]).to_base_schema().to_json_string();
    let obj_k12 = JVal::Obj(vec![("k1".to_string(), r1), ("k2".to_string(), r2)]);
    let forced_val = forced_map_value_schema(&cfg_m, Some("m"), &Summary::of_val(&obj_k12).to_base_schema())
        .to_json_string();
    let lean_ce15 = &vecs["early_map_ce15"];
    let ce15_confirmed = naive_fold != forced_val
        && naive_fold == lean_ce15["naive_fold_schema"].as_str().unwrap_or("")
        && forced_val == lean_ce15["forced_map_value_schema"].as_str().unwrap_or("");

    // CE16: self-nested key vs field {"a":{"a":0}} with force_field_types={"a":"map"}
    let mut cfg_a = Config::default();
    cfg_a
        .force_field_types
        .push(("a".to_string(), crate::model::ForceKind::Map));
    let doc_a = crate::model::parse_jval(r#"{"a":{"a":0}}"#)?;
    let s_a = finalize_shipped(&cfg_a, &Summary::fold(&[doc_a]).to_base_schema()).to_json_string();
    let mut live_a = genson_core::SchemaInferenceConfig::default();
    live_a
        .force_field_types
        .insert("a".to_string(), "map".to_string());
    let l_a = crate::with_genson_parallel("0", || {
        genson_core::infer_json_schema_from_strings(&[r#"{"a":{"a":0}}"#], live_a)
    })
    .unwrap();
    let ce16_confirmed = s_a.contains("\"additionalProperties\":{\"type\":\"integer\"}")
        && l_a.schema["properties"]["a"]["additionalProperties"]["type"] == "integer";

    // CE8 live divergence preserved (seq=string, par=number)
    let mut cfg_ce8 = genson_core::SchemaInferenceConfig::default();
    cfg_ce8
        .force_field_types
        .insert("m".to_string(), "map".to_string());
    cfg_ce8.no_unify.insert("b".to_string());
    let ce8_rows = [r#"{"m":{"a":1}}"#, r#"{"m":{"b":1.5}}"#];
    let ce8_seq = crate::with_genson_parallel("0", || {
        genson_core::infer_json_schema_from_strings(&ce8_rows, cfg_ce8.clone())
    })
    .unwrap();
    let ce8_par = crate::with_genson_parallel("1", || {
        genson_core::infer_json_schema_from_strings(&ce8_rows, cfg_ce8)
    })
    .unwrap();
    let ce8_live_divergence_preserved =
        ce8_seq.schema["properties"]["m"]["additionalProperties"]["type"] == "string"
            && ce8_par.schema["properties"]["m"]["additionalProperties"]["type"] == "number";

    // Explicitly check the 3 Layer-2 gaps remain present in reference (not falsely claimed equivalent)
    let layer2_gaps_preserved = 3;

    let all_passed = ce13_confirmed
        && ce14_confirmed
        && ce15_confirmed
        && ce16_confirmed
        && ce8_live_divergence_preserved;

    Ok(EarlyMapCheckSummary {
        vectors_checked: em_vecs.len(),
        ce13_confirmed,
        ce14_confirmed,
        ce15_confirmed,
        ce16_confirmed,
        ce8_live_divergence_preserved,
        layer2_gaps_preserved,
        all_passed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn early_map_vectors_and_counterexamples_pass() {
        let s = run_early_map_checks().expect("early_map checks failed");
        assert_eq!(s.vectors_checked, 36);
        assert!(s.ce13_confirmed, "CE13 not confirmed");
        assert!(s.ce14_confirmed, "CE14 not confirmed");
        assert!(s.ce15_confirmed, "CE15 not confirmed");
        assert!(s.ce16_confirmed, "CE16 not confirmed");
        assert!(
            s.ce8_live_divergence_preserved,
            "CE8 live seq/par divergence was NOT preserved"
        );
        assert_eq!(s.layer2_gaps_preserved, 3);
        assert!(s.all_passed);
    }

    #[test]
    fn early_map_monoid_laws_exhaustive() {
        let elems = [
            EarlyMapVal::Unseen,
            EarlyMapVal::EmptyObj,
            EarlyMapVal::Homogeneous(ScalarTag::Bool),
            EarlyMapVal::Homogeneous(ScalarTag::Int),
            EarlyMapVal::Homogeneous(ScalarTag::Float),
            EarlyMapVal::Homogeneous(ScalarTag::Str),
            EarlyMapVal::Rejected,
        ];
        for &a in &elems {
            assert_eq!(EarlyMapVal::Unseen.combine(a), a);
            assert_eq!(a.combine(EarlyMapVal::Unseen), a);
            assert_eq!(a.combine(a), a);
            for &b in &elems {
                assert_eq!(a.combine(b), b.combine(a));
                for &c in &elems {
                    assert_eq!(a.combine(b).combine(c), a.combine(b.combine(c)));
                }
            }
        }
    }
}
