use crate::model::{
    default_map_kw_order, default_record_kw_order, reorder_unions, unified_values, Config,
    ForceKind, JSchema, TypeAtom,
};

/// Exact mirror of `is_object_type` (`map_inference.rs:225-233`).
pub fn is_object_type(ts: &[TypeAtom]) -> bool {
    matches!(
        ts,
        [TypeAtom::Object] | [TypeAtom::Null, TypeAtom::Object] | [TypeAtom::Object, TypeAtom::Null]
    )
}

/// Returns `Some(nullable)` iff `s` is a bare/empty object schema (fixes `model.rs:1681-1688`).
pub fn bare_object_nullable(s: &JSchema) -> Option<bool> {
    match s {
        JSchema::TypeOnly(ts) if ts == &[TypeAtom::Object] => Some(false),
        JSchema::TypeOnly(ts)
            if ts == &[TypeAtom::Null, TypeAtom::Object]
                || ts == &[TypeAtom::Object, TypeAtom::Null] =>
        {
            Some(true)
        }
        JSchema::Record {
            nullable,
            props: None,
            ..
        } => Some(*nullable),
        JSchema::Record {
            nullable,
            props: Some(ps),
            ..
        } if ps.is_empty() => Some(*nullable),
        _ => None,
    }
}

pub fn is_empty_record_schema_full(s: &JSchema) -> bool {
    bare_object_nullable(s).is_some()
}

pub fn convert_bare_object_to_map(s: &JSchema) -> Option<JSchema> {
    bare_object_nullable(s).map(|nb| JSchema::Map {
        nullable: nb,
        values: Box::new(JSchema::TypeOnly(vec![TypeAtom::Null])),
        kw_order: default_map_kw_order(),
    })
}

fn schema_types_local(s: &JSchema) -> Vec<TypeAtom> {
    match s {
        JSchema::Empty => vec![],
        JSchema::TypeOnly(ts) => ts.clone(),
        JSchema::Array { nullable, .. } => {
            if *nullable {
                vec![TypeAtom::Null, TypeAtom::Array]
            } else {
                vec![TypeAtom::Array]
            }
        }
        JSchema::Record { nullable, .. } | JSchema::Map { nullable, .. } => {
            if *nullable {
                vec![TypeAtom::Null, TypeAtom::Object]
            } else {
                vec![TypeAtom::Object]
            }
        }
        JSchema::MultiType { types, .. } => types.clone(),
        JSchema::AnyOf(_) => vec![],
    }
}

fn base_type_atom_local(s: &JSchema) -> Option<TypeAtom> {
    match schema_types_local(s).as_slice() {
        [t] => Some(*t),
        [TypeAtom::Null, t] | [t, TypeAtom::Null] => Some(*t),
        _ => None,
    }
}

fn identical_record_values_local(props: &[(String, JSchema)]) -> Option<JSchema> {
    let (_, first) = props.first()?;
    if props.len() > 1
        && matches!(first, JSchema::Record { props: Some(_), .. })
        && props[1..].iter().all(|(_, v)| v == first)
    {
        Some(first.clone())
    } else {
        None
    }
}

/// D2-stage `rewrite_objects_full` matching `Genson.Layer2.rewriteObjectsFullAux`.
/// (Extended in D3 and D4; frozen `model::finalize_shipped` remains untouched.)
pub fn rewrite_objects_full_aux(
    fuel: usize,
    cfg: &Config,
    path: &[String],
    field_name: Option<&str>,
    is_root: bool,
    clean_null: bool,
    s: &JSchema,
) -> JSchema {
    if fuel == 0 {
        return s.clone();
    }
    let rw_props = |ps: &[(String, JSchema)]| -> Vec<(String, JSchema)> {
        ps.iter()
            .map(|(k, v)| {
                let mut child_path = path.to_vec();
                child_path.push(k.clone());
                (
                    k.clone(),
                    rewrite_objects_full_aux(fuel - 1, cfg, &child_path, Some(k), false, clean_null, v),
                )
            })
            .collect()
    };

    // `force_field_types` runs BEFORE bare-object rule (`map_inference.rs:285-327`)
    match field_name.and_then(|n| cfg.lookup_force(n)) {
        Some(ForceKind::Map) => {
            let mut child_path = path.to_vec();
            child_path.push("additionalProperties".to_string());
            let vals = match s {
                JSchema::Map { values, .. } => rewrite_objects_full_aux(
                    fuel - 1,
                    cfg,
                    &child_path,
                    None,
                    false,
                    clean_null,
                    values,
                ),
                _ => JSchema::TypeOnly(vec![TypeAtom::Null]),
            };
            let nullable = schema_types_local(s).contains(&TypeAtom::Null);
            return JSchema::Map {
                nullable,
                values: Box::new(vals),
                kw_order: default_map_kw_order(),
            };
        }
        Some(ForceKind::Record) => {
            return match s {
                JSchema::Record {
                    nullable,
                    props: Some(ps),
                    required,
                    kw_order,
                } => JSchema::Record {
                    nullable: *nullable,
                    props: Some(rw_props(ps)),
                    required: required.clone(),
                    kw_order: kw_order.clone(),
                },
                other => other.clone(),
            };
        }
        None => {}
    }

    // `force_scalar_promotion` for scalar values (`map_inference.rs:270-284`)
    if let Some(name) = field_name {
        if cfg.is_forced_scalar(name) {
            if let Some(t) = base_type_atom_local(s) {
                if t.is_scalar() {
                    let wk = Config::promoted_scalar_key(name, t.name());
                    return JSchema::Record {
                        nullable: false,
                        props: Some(vec![(wk, s.clone())]),
                        required: None,
                        kw_order: default_record_kw_order(true, false),
                    };
                }
            }
        }
    }

    if let JSchema::AnyOf(bl) = s {
        // Note: `anyOf` recurses with `is_root = false`, bypassing root `no_root_map`!
        return JSchema::AnyOf(
            bl.iter()
                .map(|b| rewrite_objects_full_aux(fuel - 1, cfg, path, field_name, false, clean_null, b))
                .collect(),
        );
    }

    // Bare-object rule (`map_inference.rs:377-398`):
    // AFTER `force_field_types` & `anyOf`, BEFORE `force_scalar_promotion` object guard (:417).
    if cfg.map_threshold == 0 && !(is_root && cfg.no_root_map) && is_empty_record_schema_full(s) {
        if let Some(m) = convert_bare_object_to_map(s) {
            return m;
        }
    }

    match s {
        JSchema::Record {
            nullable,
            props: Some(ps),
            required,
            kw_order,
        } if !ps.is_empty() => {
            let parent_forced_rec = ps
                .iter()
                .any(|(k, _)| cfg.lookup_force_parent(k) == Some(ForceKind::Record));
            let holds_promoted = ps.iter().any(|(k, _)| cfg.is_forced_scalar(k));
            let is_promoted = field_name.is_some_and(|n| cfg.is_forced_scalar(n));
            if parent_forced_rec || holds_promoted || is_promoted {
                return JSchema::Record {
                    nullable: *nullable,
                    props: Some(rw_props(ps)),
                    required: required.clone(),
                    kw_order: kw_order.clone(),
                };
            }
            let may_be_map = ps.len() >= cfg.map_threshold && !(is_root && cfg.no_root_map);
            let mut ap_path = path.to_vec();
            ap_path.push("additionalProperties".to_string());
            if may_be_map {
                if let Some(v) = identical_record_values_local(ps) {
                    return JSchema::Map {
                        nullable: *nullable,
                        values: Box::new(rewrite_objects_full_aux(
                            fuel - 1, cfg, &ap_path, None, false, clean_null, &v,
                        )),
                        kw_order: default_map_kw_order(),
                    };
                }
            }
            let req_count = required.as_ref().map_or(0, Vec::len);
            let few_req = cfg.map_max_required_keys.is_none_or(|m| req_count <= m);
            if may_be_map && few_req {
                if let Some(v) = unified_values(cfg, field_name, ps) {
                    return JSchema::Map {
                        nullable: false,
                        values: Box::new(rewrite_objects_full_aux(
                            fuel - 1, cfg, &ap_path, None, false, clean_null, &v,
                        )),
                        kw_order: default_map_kw_order(),
                    };
                }
            }
            JSchema::Record {
                nullable: *nullable,
                props: Some(rw_props(ps)),
                required: required.clone(),
                kw_order: kw_order.clone(),
            }
        }
        JSchema::Array {
            nullable,
            items: Some(it),
            kw_order,
        } => {
            let mut it_path = path.to_vec();
            it_path.push("items".to_string());
            JSchema::Array {
                nullable: *nullable,
                items: Some(Box::new(rewrite_objects_full_aux(
                    fuel - 1, cfg, &it_path, None, false, clean_null, it,
                ))),
                kw_order: kw_order.clone(),
            }
        }
        JSchema::Map {
            nullable,
            values,
            kw_order,
        } => {
            let mut ap_path = path.to_vec();
            ap_path.push("additionalProperties".to_string());
            JSchema::Map {
                nullable: *nullable,
                values: Box::new(rewrite_objects_full_aux(
                    fuel - 1, cfg, &ap_path, None, false, clean_null, values,
                )),
                kw_order: kw_order.clone(),
            }
        }
        other => other.clone(),
    }
}

pub fn rewrite_objects_full(
    cfg: &Config,
    field_name: Option<&str>,
    is_root: bool,
    s: &JSchema,
    clean_null: bool,
) -> JSchema {
    rewrite_objects_full_aux(32, cfg, &[], field_name, is_root, clean_null, s)
}

pub fn finalize_full(cfg: &Config, s: &JSchema, clean_null: bool) -> JSchema {
    reorder_unions(&rewrite_objects_full(cfg, None, true, s, clean_null))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{
        infer_with_raw_config, json_str_eq_val, normalize_schema_kw_order, parse_jval, JVal,
        Summary,
    };
    use genson_core::SchemaInferenceConfig;
    use serde::Deserialize;
    use serde_json::Value;
    use std::collections::{HashMap, HashSet};

    #[derive(Debug, Deserialize)]
    struct LeanL2File {
        vectors: Vec<LeanL2Vector>,
    }

#[derive(Debug, Deserialize)]
struct LeanL2Config {
    map_threshold: usize,
    map_max_required_keys: Option<usize>,
    unify_maps: bool,
    no_unify: Vec<String>,
    force_field_types: HashMap<String, String>,
    force_parent_field_types: HashMap<String, String>,
    force_scalar_promotion: Vec<String>,
    wrap_scalars: bool,
    coerce_strings: bool,
    wrap_root: Option<String>,
    no_root_map: bool,
}

impl LeanL2Config {
    fn to_model(&self) -> Config {
        let parse_fk = |s: &str| match s {
            "map" => ForceKind::Map,
            "record" => ForceKind::Record,
            other => panic!("unknown ForceKind: {other}"),
        };
        Config {
            map_threshold: self.map_threshold,
            map_max_required_keys: self.map_max_required_keys,
            unify_maps: self.unify_maps,
            no_unify: self.no_unify.clone(),
            force_field_types: self
                .force_field_types
                .iter()
                .map(|(k, v)| (k.clone(), parse_fk(v)))
                .collect(),
            force_parent_field_types: self
                .force_parent_field_types
                .iter()
                .map(|(k, v)| (k.clone(), parse_fk(v)))
                .collect(),
            force_scalar_promotion: self.force_scalar_promotion.clone(),
            wrap_scalars: self.wrap_scalars,
            coerce_strings: self.coerce_strings,
            wrap_root: self.wrap_root.clone(),
            no_root_map: self.no_root_map,
            schema_uri_auto: false,
        }
    }

    fn to_raw(&self) -> SchemaInferenceConfig {
        SchemaInferenceConfig {
            ignore_outer_array: false,
            delimiter: None,
            schema_uri: None,
            map_threshold: self.map_threshold,
            map_max_required_keys: self.map_max_required_keys,
            unify_maps: self.unify_maps,
            no_unify: self.no_unify.iter().cloned().collect::<HashSet<_>>(),
            force_field_types: self.force_field_types.clone(),
            force_parent_field_types: self.force_parent_field_types.clone(),
            force_scalar_promotion: self
                .force_scalar_promotion
                .iter()
                .cloned()
                .collect::<HashSet<_>>(),
            wrap_scalars: self.wrap_scalars,
            coerce_strings: self.coerce_strings,
            wrap_root: self.wrap_root.clone(),
            no_root_map: self.no_root_map,
            ..Default::default()
        }
    }
}

#[derive(Debug, Deserialize)]
struct LeanL2Vector {
    id: String,
    #[allow(dead_code)]
    stage: String,
    docs: Vec<Value>,
    config: LeanL2Config,
    clean_null: bool,
    live_expected: bool,
    base_schema: String,
    full_schema: String,
}

    #[test]
    fn layer2_vectors_match_rust_twin_and_live_genson_core() {
        let raw = std::fs::read_to_string("../../research/data/lean_layer2_vectors.json")
            .expect("read lean_layer2_vectors.json");
        let file: LeanL2File = serde_json::from_str(&raw).expect("parse lean_layer2_vectors.json");
        assert!(!file.vectors.is_empty());

        for v in &file.vectors {
            let doc_strs: Vec<String> = v
                .docs
                .iter()
                .map(|d| serde_json::to_string(d).unwrap())
                .collect();
            let jvals: Vec<JVal> = doc_strs
                .iter()
                .map(|s| parse_jval(s).expect("parse_jval"))
                .collect();
            let sum = Summary::fold(&jvals);
            let base = sum.to_base_schema();
            assert!(
                json_str_eq_val(
                    &v.base_schema,
                    &serde_json::from_str(&base.to_json_string()).unwrap()
                ),
                "{}: base_schema mismatch:\n  lean={}\n  rust={}",
                v.id,
                v.base_schema,
                base.to_json_string()
            );

            let cfg = v.config.to_model();
            let fin = finalize_full(&cfg, &base, v.clean_null);
            let fin_s = fin.to_json_string();
            assert_eq!(
                normalize_schema_kw_order(&fin_s),
                normalize_schema_kw_order(&v.full_schema),
                "{}: full_schema mismatch:\n  lean={}\n  rust={}",
                v.id,
                v.full_schema,
                fin_s
            );

            if v.live_expected {
                let doc_refs: Vec<&str> = doc_strs.iter().map(|s| s.as_str()).collect();
                for mode in ["0", "1"] {
                    let live = infer_with_raw_config(&doc_refs, v.config.to_raw(), mode)
                        .unwrap_or_else(|e| panic!("{}: live mode={} failed: {}", v.id, mode, e));
                    assert_eq!(
                        normalize_schema_kw_order(&live),
                        normalize_schema_kw_order(&v.full_schema),
                        "{}: live (GENSON_PARALLEL={}) mismatch:\n  lean={}\n  live={}",
                        v.id,
                        mode,
                        v.full_schema,
                        live
                    );
                }
            }
        }
    }
}
