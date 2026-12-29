//! Opt-in measurement probe for the finalization and schema-conversion boundary
//! (`SchemaBuilder` -> JSON Schema -> Avro -> Arrow / NormalisePlan / JSON serialization).
//!
//! Compiled only when `--features finalise-bench` is enabled. Never alters shipped defaults.

use std::collections::{HashMap, HashSet};
use std::hint::black_box;

use arrow::datatypes::{DataType as ArrowDataType, Fields as ArrowFields};
use serde::Serialize;
use serde_json::Value;

use crate::dag::{Dag, Id};
use crate::genson_rs::strategy::base::SchemaStrategy;
use crate::genson_rs::strategy::BasicSchemaStrategy;
use crate::genson_rs::{SchemaBuilder, SchemaNode};
use crate::normalise::{prune_schema, NormaliseConfig, NormalisePlan};
use crate::parquet::avro_record_fields;
use crate::phase::record;
use crate::schema::{
    build_merged_builder, keep_empty_objects_as_records, map_rewrite_objects,
    preprocess_force_field_types, reorder_unions, type_empty_array_items_as_null, type_rank,
    MapOnDag, SchemaInferenceConfig,
};

/// Build a merged `SchemaBuilder` using the exact shipped `rows + merge` pipeline.
pub fn build_merged<S: AsRef<str> + Sync>(
    json_strings: &[S],
    config: &SchemaInferenceConfig,
) -> Result<(SchemaBuilder, usize), String> {
    build_merged_builder(json_strings, config)
}

/// Output hashes and summaries from running one full `F0..F7` finalization ladder pass.
#[derive(Debug, Clone, Serialize)]
pub struct LadderReceipt {
    pub f0_checksum: u64,
    pub json_schema_hash: u64,
    pub json_schema_bytes: usize,
    pub avro_schema_hash: u64,
    pub avro_schema_bytes: usize,
    pub arrow_ok: bool,
    pub arrow_hash: u64,
    pub arrow_error: Option<String>,
    pub arrow_plan_ok: bool,
    pub stage_times_us: Vec<(&'static str, f64)>,
}

/// Detailed structural census across `SchemaBuilder`, `Dag`, JSON Schema `Value`, Avro `Value`,
/// and Arrow `Fields`, used to compute directly measured primitive costs (`Ir / op`).
#[derive(Debug, Clone, Default, Serialize)]
pub struct FinaliseCensus {
    // Builder (post-merge inferred summary)
    pub builder_nodes_visited: usize,
    pub builder_nodes_unique_reachable: usize,
    pub builder_objects: usize,
    pub builder_properties_total: usize,
    pub builder_properties_same_as: usize,
    pub builder_max_obj_width: usize,
    pub builder_lists: usize,
    pub builder_scalars: usize,
    pub builder_multi_strat_nodes: usize,
    pub builder_nonempty_extra_kw: usize,
    // Dag after write_schema (F1)
    pub dag_f1_terms: usize,
    pub dag_f1_syms: usize,
    pub dag_f1_indexes: usize,
    // Dag after rewrite (F2)
    pub dag_f2_terms: usize,
    pub dag_f2_syms: usize,
    pub dag_f2_indexes: usize,
    pub dag_f2_canonical: usize,
    pub on_dag_non_null: usize,
    pub on_dag_any_of: usize,
    pub on_dag_rewritten: usize,
    pub on_dag_pairs: usize,
    pub on_dag_paths: usize,
    // Rewritten JSON Schema Value (F3 / F4)
    pub jval_nodes: usize,
    pub jval_objects: usize,
    pub jval_arrays: usize,
    pub jval_strings: usize,
    pub jval_type_arrays: usize,
    pub jval_type_arrays_reordered: usize,
    pub jval_anyof_nodes: usize,
    pub jval_map_nodes: usize,
    pub jval_record_nodes: usize,
    pub jval_untyped_empty_arrays: usize,
    pub jval_nullable_untyped_empty_arrays: usize,
    pub jval_empty_objects: usize,
    pub jval_json_bytes: usize,
    // Avro Value (F6)
    pub avro_nodes: usize,
    pub avro_records: usize,
    pub avro_fields: usize,
    pub avro_maps: usize,
    pub avro_arrays: usize,
    pub avro_unions: usize,
    pub avro_distinct_named_types: usize,
    pub avro_total_named_types: usize,
    pub avro_string_refs: usize,
    pub avro_json_bytes: usize,
    // Arrow Fields (F7)
    pub arrow_ok: bool,
    pub arrow_top_fields: usize,
    pub arrow_total_fields: usize,
    pub arrow_leaf_fields: usize,
    pub arrow_plan_compiled: bool,
}

#[inline(always)]
fn hash_bytes(bytes: &[u8]) -> u64 {
    xxhash_rust::xxh64::xxh64(bytes, 0)
}

/// F0 lower bound: zero-allocation walk of the merged `SchemaNode` tree touching every
/// reachable node, strategy, property key, and `same_as` edge once.
fn walk_node_f0(node: &SchemaNode, acc: &mut u64) {
    let strats = node.active_strategies();
    *acc = acc.wrapping_mul(0x9e3779b97f4a7c15).wrapping_add(strats.len() as u64);
    for strat in strats {
        match strat {
            BasicSchemaStrategy::Object(obj) => {
                let props = obj.properties_map();
                let same_as = obj.same_as_slice();
                *acc = acc.wrapping_mul(31).wrapping_add(props.len() as u64);
                for (i, (k, child)) in props.iter().enumerate() {
                    *acc = acc.wrapping_mul(31).wrapping_add(k.len() as u64);
                    if let Some(&b) = k.as_bytes().first() {
                        *acc ^= b as u64;
                    }
                    if let Some(&earlier) = same_as.get(i) {
                        if earlier != u32::MAX {
                            *acc = acc.wrapping_add(earlier as u64);
                            continue;
                        }
                    }
                    walk_node_f0(child, acc);
                }
                for (k, child) in obj.pattern_properties_map() {
                    *acc = acc.wrapping_add(k.len() as u64);
                    walk_node_f0(child, acc);
                }
                if let Some(ap) = obj.additional_properties_node() {
                    walk_node_f0(ap, acc);
                }
                if let Some(req) = obj.required_properties_set() {
                    *acc = acc.wrapping_add(req.len() as u64);
                }
            }
            BasicSchemaStrategy::List(list) => {
                walk_node_f0(list.items_node(), acc);
            }
            BasicSchemaStrategy::Tuple(tuple) => {
                use crate::genson_rs::strategy::array::ListSchemaStrategy;
                for item in tuple.get_items() {
                    walk_node_f0(item, acc);
                }
            }
            BasicSchemaStrategy::Null(_) => *acc = acc.wrapping_add(1),
            BasicSchemaStrategy::Boolean(_) => *acc = acc.wrapping_add(2),
            BasicSchemaStrategy::Number(n) => {
                *acc = acc.wrapping_add(if n.number_type() == "integer" { 3 } else { 4 });
            }
            BasicSchemaStrategy::String(_) => *acc = acc.wrapping_add(5),
            BasicSchemaStrategy::Typeless(_) => *acc = acc.wrapping_add(6),
        }
    }
}

#[inline(never)]
pub fn stage_f0_traverse(builder: &SchemaBuilder) -> u64 {
    record("f0_traverse", || {
        let mut acc = 0x517cc1b727220a95u64;
        walk_node_f0(builder.root_node(), &mut acc);
        black_box(acc)
    })
}

#[inline(never)]
pub(crate) fn stage_f1_to_dag<'c>(builder: &SchemaBuilder, on: &mut MapOnDag<'c>) -> Id {
    record("f1_to_dag", || black_box(builder.to_dag(&mut on.dag)))
}

#[inline(never)]
pub(crate) fn stage_f2a_preprocess(on: &mut MapOnDag<'_>, schema: Id, forced_maps: bool) -> Id {
    record("f2a_preprocess", || {
        if forced_maps {
            black_box(on.preprocess_force_field_types(schema))
        } else {
            black_box(schema)
        }
    })
}

#[inline(never)]
pub(crate) fn stage_f2b_rewrite(on: &mut MapOnDag<'_>, schema: Id) -> Id {
    record("f2b_rewrite", || black_box(on.rewrite_objects(schema, None, true)))
}

#[inline(never)]
pub(crate) fn stage_f3_materialise(on: &MapOnDag<'_>, schema: Id) -> Value {
    record("f3_materialise", || black_box(on.dag.to_value(schema)))
}

#[inline(never)]
pub(crate) fn stage_drop_dag(on: MapOnDag<'_>) {
    record("drop_dag", || {
        drop(on);
    })
}

#[inline(never)]
pub fn stage_f4_reorder(schema: &mut Value) {
    record("f4_reorder", || {
        reorder_unions(schema);
    })
}

#[inline(never)]
pub fn stage_f5a_avro_clone(schema: &Value) -> Value {
    record("f5a_avro_clone", || black_box(schema.clone()))
}

#[inline(never)]
pub fn stage_f5b_empty_arr(schema: &mut Value) {
    record("f5b_empty_arr", || {
        type_empty_array_items_as_null(schema);
    })
}

#[inline(never)]
pub fn stage_f5c_empty_obj(schema: &mut Value) {
    record("f5c_empty_obj", || {
        keep_empty_objects_as_records(schema);
    })
}

#[inline(never)]
pub fn stage_f6_avrotize(prepared: &Value) -> Value {
    record("f6_avrotize", || {
        black_box(avrotize::converter::jsons_to_avro(
            prepared, "genson", "", "", false,
        ))
    })
}

#[inline(never)]
pub fn stage_drop_avro_clone(prepared: Value) {
    record("drop_avro_clone", || {
        drop(prepared);
    })
}

#[inline(never)]
pub fn stage_f7a_arrow_fields(
    avro: &Value,
    prune: &HashSet<String>,
    native_map: bool,
) -> Result<(Value, ArrowFields), String> {
    record("f7a_arrow_fields", || {
        let mut out_schema = avro.clone();
        prune_schema(&mut out_schema, prune);
        let fields = avro_record_fields(&out_schema, native_map)?;
        Ok((out_schema, fields))
    })
}

#[inline(never)]
pub fn stage_f7b_arrow_plan(
    avro: &Value,
    fields: &ArrowFields,
    norm_cfg: &NormaliseConfig,
    prune: &HashSet<String>,
) -> bool {
    record("f7b_arrow_plan", || {
        let plan = NormalisePlan::new(avro, norm_cfg, prune);
        black_box(plan.to_arrow(fields)).is_some()
    })
}

#[inline(never)]
pub fn stage_f7c_json_ser(val: &Value) -> String {
    record("f7c_json_ser", || {
        black_box(serde_json::to_string(val).unwrap())
    })
}

#[inline(never)]
pub fn stage_drop_json_val(val: Value) {
    record("drop_json_val", || {
        drop(val);
    })
}

#[inline(never)]
pub fn stage_v_values_path(builder: &SchemaBuilder, config: &SchemaInferenceConfig) -> Value {
    let mut schema = record("v_to_schema", || builder.to_schema());
    let forced_maps = config.force_field_types.values().any(|t| t == "map");
    record("v_rewrite", || {
        if forced_maps {
            preprocess_force_field_types(&mut schema, config);
        }
        map_rewrite_objects(&mut schema, None, config, true);
    });
    schema
}

/// Run the full `F0..F7` finalization ladder once on a pre-merged `SchemaBuilder`.
/// Each stage runs in its own `#[inline(never)]` function for Callgrind & `alloc-stats`.
pub fn run_ladder_once(
    builder: &SchemaBuilder,
    config: &SchemaInferenceConfig,
    prune: &HashSet<String>,
    native_map: bool,
    norm_cfg: &NormaliseConfig,
) -> LadderReceipt {
    let mut stage_times_us = Vec::with_capacity(16);
    macro_rules! timed {
        ($label:expr, $expr:expr) => {{
            let t = std::time::Instant::now();
            let v = $expr;
            stage_times_us.push(($label, t.elapsed().as_secs_f64() * 1e6));
            v
        }};
    }

    let f0_checksum = timed!("f0_traverse", stage_f0_traverse(builder));

    let forced_maps = config.force_field_types.values().any(|t| t == "map");
    let mut on = MapOnDag::new(Dag::new(), config);
    let dag_raw = timed!("f1_to_dag", stage_f1_to_dag(builder, &mut on));
    let dag_pre = timed!(
        "f2a_preprocess",
        stage_f2a_preprocess(&mut on, dag_raw, forced_maps)
    );
    let dag_rew = timed!("f2b_rewrite", stage_f2b_rewrite(&mut on, dag_pre));
    let mut json_val = timed!("f3_materialise", stage_f3_materialise(&on, dag_rew));
    timed!("drop_dag", stage_drop_dag(on));
    timed!("f4_reorder", stage_f4_reorder(&mut json_val));

    let json_text = timed!("f7c_json_ser", stage_f7c_json_ser(&json_val));
    let json_schema_hash = hash_bytes(json_text.as_bytes());
    let json_schema_bytes = json_text.len();

    let mut avro_prep = timed!("f5a_avro_clone", stage_f5a_avro_clone(&json_val));
    timed!("drop_json_val", stage_drop_json_val(json_val));
    timed!("f5b_empty_arr", stage_f5b_empty_arr(&mut avro_prep));
    timed!("f5c_empty_obj", stage_f5c_empty_obj(&mut avro_prep));
    let avro_val = timed!("f6_avrotize", stage_f6_avrotize(&avro_prep));
    timed!("drop_avro_clone", stage_drop_avro_clone(avro_prep));

    let avro_text = serde_json::to_string(&avro_val).unwrap();
    let avro_schema_hash = hash_bytes(avro_text.as_bytes());
    let avro_schema_bytes = avro_text.len();

    let arrow_res = timed!(
        "f7a_arrow_fields",
        stage_f7a_arrow_fields(&avro_val, prune, native_map)
    );
    let (arrow_ok, arrow_hash, arrow_error, arrow_plan_ok) = match arrow_res {
        Ok((_out_schema, fields)) => {
            let fmt = format!("{:?}", fields);
            let h = hash_bytes(fmt.as_bytes());
            let plan_ok = timed!(
                "f7b_arrow_plan",
                stage_f7b_arrow_plan(&avro_val, &fields, norm_cfg, prune)
            );
            (true, h, None, plan_ok)
        }
        Err(e) => (false, 0, Some(e), false),
    };

    LadderReceipt {
        f0_checksum,
        json_schema_hash,
        json_schema_bytes,
        avro_schema_hash,
        avro_schema_bytes,
        arrow_ok,
        arrow_hash,
        arrow_error,
        arrow_plan_ok,
        stage_times_us,
    }
}

/// Candidate ladder runner measuring the active opt-in compiler feature set:
/// - `compile-typed-dag` only (C1): `f1_to_dag`, `f2a_preprocess`, `f2b_rewrite`,
///   `f3_f4_materialise_reordered` (skips `f4_reorder`), `drop_dag`, `f5..f7b`.
/// - `compile-direct-avro` (C1+C2): deletes `f3`, `f4`, `f5a`, `f5bc`, `f6`, `drop_json_val`,
///   `drop_avro_clone` via `c2_dag_to_avro_ir` + `c2_ir_to_value` (+ `c2_ir_to_json`).
/// - `compile-direct-arrow` (C1+C2+C3): deletes `f3..f7b` JSON/Avro `Value` intermediates via
///   `c2_dag_to_avro_ir` + `c3_ir_to_arrow_fields` + `c3_ir_to_arrow_plan`.
pub fn run_candidate_ladder_once(
    builder: &SchemaBuilder,
    config: &SchemaInferenceConfig,
    prune: &HashSet<String>,
    native_map: bool,
    norm_cfg: &NormaliseConfig,
) -> LadderReceipt {
    #[cfg(not(feature = "compile-typed-dag"))]
    {
        return run_ladder_once(builder, config, prune, native_map, norm_cfg);
    }

    #[cfg(feature = "compile-typed-dag")]
    {
        let mut stage_times_us = Vec::with_capacity(16);
        macro_rules! timed {
            ($label:expr, $expr:expr) => {{
                let t = std::time::Instant::now();
                let v = $expr;
                stage_times_us.push(($label, t.elapsed().as_secs_f64() * 1e6));
                v
            }};
        }

        let f0_checksum = timed!("f0_traverse", stage_f0_traverse(builder));
        let forced_maps = config.force_field_types.values().any(|t| t == "map");
        let mut on = MapOnDag::new(Dag::new(), config);
        let dag_raw = timed!("f1_to_dag", stage_f1_to_dag(builder, &mut on));
        let dag_pre = timed!(
            "f2a_preprocess",
            stage_f2a_preprocess(&mut on, dag_raw, forced_maps)
        );
        let dag_rew = timed!("f2b_rewrite", stage_f2b_rewrite(&mut on, dag_pre));

        #[cfg(not(feature = "compile-direct-avro"))]
        {
            #[inline(never)]
            fn stage_f3_f4_reordered(on: &MapOnDag<'_>, schema: Id) -> Value {
                record("f3_f4_reordered", || black_box(on.dag.to_value_reordered(schema)))
            }
            let json_val = timed!(
                "f3_f4_reordered",
                stage_f3_f4_reordered(&on, dag_rew)
            );
            timed!("drop_dag", stage_drop_dag(on));

            let json_text = timed!("f7c_json_ser", stage_f7c_json_ser(&json_val));
            let json_schema_hash = hash_bytes(json_text.as_bytes());
            let json_schema_bytes = json_text.len();

            let mut avro_prep = timed!("f5a_avro_clone", stage_f5a_avro_clone(&json_val));
            timed!("drop_json_val", stage_drop_json_val(json_val));
            timed!("f5b_empty_arr", stage_f5b_empty_arr(&mut avro_prep));
            timed!("f5c_empty_obj", stage_f5c_empty_obj(&mut avro_prep));
            let avro_val = timed!("f6_avrotize", stage_f6_avrotize(&avro_prep));
            timed!("drop_avro_clone", stage_drop_avro_clone(avro_prep));

            let avro_text = serde_json::to_string(&avro_val).unwrap();
            let avro_schema_hash = hash_bytes(avro_text.as_bytes());
            let avro_schema_bytes = avro_text.len();

            let arrow_res = timed!(
                "f7a_arrow_fields",
                stage_f7a_arrow_fields(&avro_val, prune, native_map)
            );
            let (arrow_ok, arrow_hash, arrow_error, arrow_plan_ok) = match arrow_res {
                Ok((_out_schema, fields)) => {
                    let fmt = format!("{:?}", fields);
                    let h = hash_bytes(fmt.as_bytes());
                    let plan_ok = timed!(
                        "f7b_arrow_plan",
                        stage_f7b_arrow_plan(&avro_val, &fields, norm_cfg, prune)
                    );
                    (true, h, None, plan_ok)
                }
                Err(e) => (false, 0, Some(e), false),
            };
            LadderReceipt {
                f0_checksum,
                json_schema_hash,
                json_schema_bytes,
                avro_schema_hash,
                avro_schema_bytes,
                arrow_ok,
                arrow_hash,
                arrow_error,
                arrow_plan_ok,
                stage_times_us,
            }
        }

        #[cfg(all(feature = "compile-direct-avro", not(feature = "compile-direct-arrow")))]
        {
            #[inline(never)]
            fn stage_c2_dag_to_avro_ir(
                dag: &Dag,
                root: Id,
            ) -> Option<crate::schema::direct_avro::AvroIr> {
                record("c2_dag_to_avro_ir", || {
                    black_box(crate::schema::direct_avro::try_compile_dag_to_ir(
                        dag, root, "genson", "", false,
                    ))
                })
            }
            #[inline(never)]
            fn stage_c2_ir_to_value(ir: &crate::schema::direct_avro::AvroIr) -> Value {
                record("c2_ir_to_value", || black_box(ir.emit_value()))
            }
            #[inline(never)]
            fn stage_c2_ir_to_json(ir: &crate::schema::direct_avro::AvroIr) -> String {
                record("c2_ir_to_json", || black_box(ir.emit_json_string()))
            }

            let ir_opt = timed!("c2_dag_to_avro_ir", stage_c2_dag_to_avro_ir(&on.dag, dag_rew));
            let (avro_val, avro_text) = match ir_opt {
                Some(ir) => {
                    let av = timed!("c2_ir_to_value", stage_c2_ir_to_value(&ir));
                    let aj = timed!("c2_ir_to_json", stage_c2_ir_to_json(&ir));
                    timed!("drop_dag", stage_drop_dag(on));
                    (av, aj)
                }
                None => {
                    let mut json_val = on.dag.to_value_reordered(dag_rew);
                    drop(on);
                    type_empty_array_items_as_null(&mut json_val);
                    keep_empty_objects_as_records(&mut json_val);
                    let av = stage_f6_avrotize(&json_val);
                    let aj = serde_json::to_string(&av).unwrap();
                    (av, aj)
                }
            };
            let avro_schema_hash = hash_bytes(avro_text.as_bytes());
            let avro_schema_bytes = avro_text.len();

            let arrow_res = timed!(
                "f7a_arrow_fields",
                stage_f7a_arrow_fields(&avro_val, prune, native_map)
            );
            let (arrow_ok, arrow_hash, arrow_error, arrow_plan_ok) = match arrow_res {
                Ok((_out_schema, fields)) => {
                    let fmt = format!("{:?}", fields);
                    let h = hash_bytes(fmt.as_bytes());
                    let plan_ok = timed!(
                        "f7b_arrow_plan",
                        stage_f7b_arrow_plan(&avro_val, &fields, norm_cfg, prune)
                    );
                    (true, h, None, plan_ok)
                }
                Err(e) => (false, 0, Some(e), false),
            };
            LadderReceipt {
                f0_checksum,
                json_schema_hash: 0,
                json_schema_bytes: 0,
                avro_schema_hash,
                avro_schema_bytes,
                arrow_ok,
                arrow_hash,
                arrow_error,
                arrow_plan_ok,
                stage_times_us,
            }
        }

        #[cfg(feature = "compile-direct-arrow")]
        {
            use crate::schema::direct_arrow::DirectAvroArtifact;

            #[inline(never)]
            fn stage_c2_dag_to_artifact(dag: &Dag, root: Id) -> Option<DirectAvroArtifact> {
                record("c2_dag_to_avro_ir", || {
                    black_box(DirectAvroArtifact::compile_from_dag(
                        dag, root, "genson", "", false,
                    ))
                })
            }
            #[inline(never)]
            fn stage_c3_ir_to_arrow_fields(
                art: &DirectAvroArtifact,
                prune: &HashSet<String>,
                native_map: bool,
            ) -> Result<ArrowFields, String> {
                record("c3_ir_to_arrow_fields", || {
                    black_box(art.compile_arrow_fields(prune, native_map))
                })
            }
            #[inline(never)]
            fn stage_c3_ir_to_arrow_plan(
                art: &DirectAvroArtifact,
                fields: &ArrowFields,
                norm_cfg: &NormaliseConfig,
                prune: &HashSet<String>,
            ) -> bool {
                record("c3_ir_to_arrow_plan", || {
                    let plan = art.compile_normalise_plan(norm_cfg, prune);
                    black_box(plan.to_arrow(fields)).is_some()
                })
            }

            let art_opt = timed!("c2_dag_to_avro_ir", stage_c2_dag_to_artifact(&on.dag, dag_rew));
            match art_opt {
                Some(art) => {
                    timed!("drop_dag", stage_drop_dag(on));
                    let arrow_res = timed!(
                        "c3_ir_to_arrow_fields",
                        stage_c3_ir_to_arrow_fields(&art, prune, native_map)
                    );
                    let (arrow_ok, arrow_hash, arrow_error, arrow_plan_ok) = match arrow_res {
                        Ok(fields) => {
                            let fmt = format!("{:?}", fields);
                            let h = hash_bytes(fmt.as_bytes());
                            let plan_ok = timed!(
                                "c3_ir_to_arrow_plan",
                                stage_c3_ir_to_arrow_plan(&art, &fields, norm_cfg, prune)
                            );
                            (true, h, None, plan_ok)
                        }
                        Err(e) => (false, 0, Some(e), false),
                    };
                    // Emit avro hash for verification outside C3 measured stages.
                    let avro_text = art.ir.emit_json_string();
                    LadderReceipt {
                        f0_checksum,
                        json_schema_hash: 0,
                        json_schema_bytes: 0,
                        avro_schema_hash: hash_bytes(avro_text.as_bytes()),
                        avro_schema_bytes: avro_text.len(),
                        arrow_ok,
                        arrow_hash,
                        arrow_error,
                        arrow_plan_ok,
                        stage_times_us,
                    }
                }
                None => {
                    let mut json_val = on.dag.to_value_reordered(dag_rew);
                    drop(on);
                    type_empty_array_items_as_null(&mut json_val);
                    keep_empty_objects_as_records(&mut json_val);
                    let avro_val = stage_f6_avrotize(&json_val);
                    let avro_text = serde_json::to_string(&avro_val).unwrap();
                    let arrow_res = stage_f7a_arrow_fields(&avro_val, prune, native_map);
                    let (arrow_ok, arrow_hash, arrow_error, arrow_plan_ok) = match arrow_res {
                        Ok((_, fields)) => {
                            let h = hash_bytes(format!("{:?}", fields).as_bytes());
                            let plan_ok = stage_f7b_arrow_plan(&avro_val, &fields, norm_cfg, prune);
                            (true, h, None, plan_ok)
                        }
                        Err(e) => (false, 0, Some(e), false),
                    };
                    LadderReceipt {
                        f0_checksum,
                        json_schema_hash: 0,
                        json_schema_bytes: 0,
                        avro_schema_hash: hash_bytes(avro_text.as_bytes()),
                        avro_schema_bytes: avro_text.len(),
                        arrow_ok,
                        arrow_hash,
                        arrow_error,
                        arrow_plan_ok,
                        stage_times_us,
                    }
                }
            }
        }
    }
}

/// Measure matched fallback cost for a synthetic JSON Schema `Value`:
/// compares shipped `F3..F6` path vs candidate admission + fallback path.
#[inline(never)]
pub fn run_fallback_schema_probe(schema: &Value) -> (bool, u64) {
    let mut dag = Dag::new();
    let root = dag.intern_value(schema);

    #[cfg(feature = "compile-direct-avro")]
    {
        let admitted = record("fallback_admit_and_try", || {
            black_box(crate::schema::direct_avro::try_compile_dag_to_avro(
                &dag, root, "genson", "", false,
            ))
        });
        if let Some(av) = admitted {
            let txt = serde_json::to_string(&av).unwrap();
            return (true, hash_bytes(txt.as_bytes()));
        }
        let av = record("fallback_shipped_after_bail", || {
            let mut jv = dag.to_value_reordered(root);
            type_empty_array_items_as_null(&mut jv);
            keep_empty_objects_as_records(&mut jv);
            black_box(avrotize::converter::jsons_to_avro(&jv, "genson", "", "", false))
        });
        let txt = serde_json::to_string(&av).unwrap();
        (false, hash_bytes(txt.as_bytes()))
    }
    #[cfg(not(feature = "compile-direct-avro"))]
    {
        let av = record("fallback_baseline_f3f6", || {
            let mut jv = dag.to_value(root);
            reorder_unions(&mut jv);
            let mut prep = jv.clone();
            drop(jv);
            type_empty_array_items_as_null(&mut prep);
            keep_empty_objects_as_records(&mut prep);
            black_box(avrotize::converter::jsons_to_avro(&prep, "genson", "", "", false))
        });
        let txt = serde_json::to_string(&av).unwrap();
        (false, hash_bytes(txt.as_bytes()))
    }
}

fn census_builder(node: &SchemaNode, out: &mut FinaliseCensus) {
    out.builder_nodes_visited += 1;
    out.builder_nodes_unique_reachable += 1;
    let strats = node.active_strategies();
    if strats.len() > 1 {
        out.builder_multi_strat_nodes += 1;
    }
    for strat in strats {
        match strat {
            BasicSchemaStrategy::Object(obj) => {
                out.builder_objects += 1;
                if obj
                    .get_extra_keywords()
                    .as_object()
                    .is_some_and(|m| !m.is_empty())
                {
                    out.builder_nonempty_extra_kw += 1;
                }
                let props = obj.properties_map();
                let same_as = obj.same_as_slice();
                out.builder_properties_total += props.len();
                out.builder_max_obj_width = out.builder_max_obj_width.max(props.len());
                for (i, (_, child)) in props.iter().enumerate() {
                    if same_as.get(i).is_some_and(|&e| e != u32::MAX) {
                        out.builder_properties_same_as += 1;
                    } else {
                        census_builder(child, out);
                    }
                }
                for (_, child) in obj.pattern_properties_map() {
                    census_builder(child, out);
                }
                if let Some(ap) = obj.additional_properties_node() {
                    census_builder(ap, out);
                }
            }
            BasicSchemaStrategy::List(list) => {
                out.builder_lists += 1;
                if list
                    .get_extra_keywords()
                    .as_object()
                    .is_some_and(|m| !m.is_empty())
                {
                    out.builder_nonempty_extra_kw += 1;
                }
                census_builder(list.items_node(), out);
            }
            BasicSchemaStrategy::Tuple(tuple) => {
                use crate::genson_rs::strategy::array::ListSchemaStrategy;
                out.builder_lists += 1;
                for item in tuple.get_items() {
                    census_builder(item, out);
                }
            }
            _ => {
                out.builder_scalars += 1;
            }
        }
    }
}

fn census_json_schema(v: &Value, out: &mut FinaliseCensus) {
    out.jval_nodes += 1;
    match v {
        Value::Object(obj) => {
            out.jval_objects += 1;
            if let Some(Value::Array(ts)) = obj.get("type") {
                out.jval_type_arrays += 1;
                if !(ts.len() == 2 && ts.iter().any(|t| t == "null")) {
                    let mut sorted = ts.clone();
                    sorted.sort_by_key(type_rank);
                    if sorted != *ts {
                        out.jval_type_arrays_reordered += 1;
                    }
                }
            }
            if obj.contains_key("anyOf") {
                out.jval_anyof_nodes += 1;
            }
            if obj.contains_key("additionalProperties") && !obj.contains_key("properties") {
                out.jval_map_nodes += 1;
            }
            if obj.contains_key("properties") {
                out.jval_record_nodes += 1;
            }
            // Exact `is_untyped_array` vs nullable empty array
            let items_empty = obj
                .get("items")
                .is_some_and(|i| i.as_object().is_some_and(|o| o.is_empty()));
            if items_empty {
                match obj.get("type") {
                    Some(Value::String(t)) if t == "array" => out.jval_untyped_empty_arrays += 1,
                    Some(Value::Array(ts)) if ts.iter().any(|t| t == "array") => {
                        out.jval_nullable_untyped_empty_arrays += 1
                    }
                    _ => {}
                }
            }
            // Exact `is_empty_object`
            let is_obj = match obj.get("type") {
                Some(Value::String(t)) => t == "object",
                Some(Value::Array(ts)) => ts.iter().any(|t| t == "object"),
                _ => false,
            };
            if is_obj
                && !["properties", "patternProperties", "additionalProperties"]
                    .iter()
                    .any(|k| obj.contains_key(*k))
            {
                out.jval_empty_objects += 1;
            }
            for child in obj.values() {
                census_json_schema(child, out);
            }
        }
        Value::Array(arr) => {
            out.jval_arrays += 1;
            for child in arr {
                census_json_schema(child, out);
            }
        }
        Value::String(_) => {
            out.jval_strings += 1;
        }
        _ => {}
    }
}

fn census_avro(v: &Value, out: &mut FinaliseCensus, named: &mut HashMap<(String, String), usize>) {
    out.avro_nodes += 1;
    match v {
        Value::Object(obj) => {
            match obj.get("type").and_then(Value::as_str) {
                Some("record") => {
                    out.avro_records += 1;
                    let ns = obj
                        .get("namespace")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let name = obj
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    *named.entry((ns, name)).or_default() += 1;
                    out.avro_total_named_types += 1;
                    if let Some(Value::Array(fs)) = obj.get("fields") {
                        out.avro_fields += fs.len();
                    }
                }
                Some("map") => out.avro_maps += 1,
                Some("array") => out.avro_arrays += 1,
                Some("enum" | "fixed") => {
                    let ns = obj
                        .get("namespace")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let name = obj
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    *named.entry((ns, name)).or_default() += 1;
                    out.avro_total_named_types += 1;
                }
                _ => {}
            }
            for (k, child) in obj {
                if k != "name" && k != "namespace" && k != "doc" {
                    census_avro(child, out, named);
                }
            }
        }
        Value::Array(arr) => {
            // Top-level or field type union (excluding fields arrays which hold objects with "name")
            let is_fields_arr = arr.first().is_some_and(|x| {
                x.as_object()
                    .is_some_and(|o| o.contains_key("name") && o.contains_key("type") && o.len() <= 5 && !matches!(o.get("type").and_then(Value::as_str), Some("record" | "map" | "array" | "enum" | "fixed")))
            });
            if !is_fields_arr {
                out.avro_unions += 1;
            }
            for child in arr {
                census_avro(child, out, named);
            }
        }
        Value::String(s) => {
            if !matches!(
                s.as_str(),
                "null" | "boolean" | "int" | "long" | "float" | "double" | "bytes" | "string" | "record" | "map" | "array" | "enum" | "fixed"
            ) {
                out.avro_string_refs += 1;
            }
        }
        _ => {}
    }
}

fn count_arrow_dtype(dt: &ArrowDataType, total: &mut usize, leaves: &mut usize) {
    match dt {
        ArrowDataType::Struct(fields) => {
            for f in fields {
                *total += 1;
                count_arrow_dtype(f.data_type(), total, leaves);
            }
        }
        ArrowDataType::List(inner) | ArrowDataType::LargeList(inner) => {
            count_arrow_dtype(inner.data_type(), total, leaves);
        }
        ArrowDataType::Map(entries, _) => {
            count_arrow_dtype(entries.data_type(), total, leaves);
        }
        _ => {
            *leaves += 1;
        }
    }
}

/// Collect exact structural census for one corpus/config.
pub fn collect_census(
    builder: &SchemaBuilder,
    config: &SchemaInferenceConfig,
    prune: &HashSet<String>,
    native_map: bool,
    norm_cfg: &NormaliseConfig,
) -> (FinaliseCensus, LadderReceipt) {
    let mut c = FinaliseCensus::default();
    census_builder(builder.root_node(), &mut c);

    let forced_maps = config.force_field_types.values().any(|t| t == "map");
    let mut on = MapOnDag::new(Dag::new(), config);
    let raw = builder.to_dag(&mut on.dag);
    let (t1, s1, i1, _) = on.dag.stats();
    c.dag_f1_terms = t1;
    c.dag_f1_syms = s1;
    c.dag_f1_indexes = i1;

    let pre = if forced_maps {
        on.preprocess_force_field_types(raw)
    } else {
        raw
    };
    let rew = on.rewrite_objects(pre, None, true);
    let (t2, s2, i2, can2) = on.dag.stats();
    let (nn, ao, rw, pr, pa) = on.stats();
    c.dag_f2_terms = t2;
    c.dag_f2_syms = s2;
    c.dag_f2_indexes = i2;
    c.dag_f2_canonical = can2;
    c.on_dag_non_null = nn;
    c.on_dag_any_of = ao;
    c.on_dag_rewritten = rw;
    c.on_dag_pairs = pr;
    c.on_dag_paths = pa;

    let mut json_val = on.dag.to_value(rew);
    drop(on);
    census_json_schema(&json_val, &mut c);
    reorder_unions(&mut json_val);
    let json_text = serde_json::to_string(&json_val).unwrap();
    c.jval_json_bytes = json_text.len();

    let mut avro_prep = json_val.clone();
    type_empty_array_items_as_null(&mut avro_prep);
    keep_empty_objects_as_records(&mut avro_prep);
    let avro_val = avrotize::converter::jsons_to_avro(&avro_prep, "genson", "", "", false);
    let avro_text = serde_json::to_string(&avro_val).unwrap();
    c.avro_json_bytes = avro_text.len();

    let mut named_map = HashMap::new();
    census_avro(&avro_val, &mut c, &mut named_map);
    c.avro_distinct_named_types = named_map.len();

    let mut out_schema = avro_val.clone();
    prune_schema(&mut out_schema, prune);
    match avro_record_fields(&out_schema, native_map) {
        Ok(fields) => {
            c.arrow_ok = true;
            c.arrow_top_fields = fields.len();
            let mut tot = 0;
            let mut leaves = 0;
            for f in &fields {
                tot += 1;
                count_arrow_dtype(f.data_type(), &mut tot, &mut leaves);
            }
            c.arrow_total_fields = tot;
            c.arrow_leaf_fields = leaves;
            let plan = NormalisePlan::new(&avro_val, norm_cfg, prune);
            c.arrow_plan_compiled = plan.to_arrow(&fields).is_some();
        }
        Err(_) => {
            c.arrow_ok = false;
        }
    }

    let receipt = run_ladder_once(builder, config, prune, native_map, norm_cfg);
    (c, receipt)
}

use crate::normalise::PrunedValue;
use arrow::array::StructArray;
use std::sync::atomic::{AtomicUsize, Ordering};

// One isolated operation per process. Yield to the same pool so that even a
// single-worker run executes every deferred destructor before the timer stops.
static PENDING: AtomicUsize = AtomicUsize::new(0);

pub(crate) fn defer(builder: SchemaBuilder) {
    PENDING.fetch_add(1, Ordering::Relaxed);
    rayon::spawn(move || {
        drop(builder);
        PENDING.fetch_sub(1, Ordering::Release);
    });
}

pub fn drain() {
    while PENDING.load(Ordering::Acquire) != 0 {
        rayon::yield_now();
    }
}

pub struct Decoded {
    pub batches: Vec<(StructArray, Vec<PrunedValue>, bool)>,
    pub planned: bool,
}

impl Decoded {
    // Preserve the outer validity bitmap by writing the struct as a column.
    // Frame every batch and the ordered pruning side output separately.
    pub fn evidence(&self) -> Vec<u8> {
        use arrow::{array::RecordBatch, ipc::writer::StreamWriter};
        use std::sync::Arc;
        let mut bytes = vec![self.planned as u8];
        for (array, removed, typed) in &self.batches {
            let batch = RecordBatch::try_from_iter([(
                "root",
                Arc::new(array.clone()) as arrow::array::ArrayRef,
            )])
            .unwrap();
            let mut ipc = Vec::new();
            {
                let mut writer = StreamWriter::try_new(&mut ipc, &batch.schema()).unwrap();
                writer.write(&batch).unwrap();
                writer.finish().unwrap();
            }
            bytes.push(*typed as u8);
            for data in [ipc, serde_json::to_vec(removed).unwrap()] {
                bytes.extend((data.len() as u64).to_le_bytes());
                bytes.extend(data);
            }
        }
        bytes
    }
}

fn decode(
    rows: &[Option<&str>],
    fields: ArrowFields,
    plan: NormalisePlan<'_>,
) -> Result<Decoded, String> {
    use rayon::prelude::*;
    let arrow_plan = plan.to_arrow(&fields);
    let batch_rows = rows.len().div_ceil(rayon::current_num_threads() * 4).max(1);
    let batches = rows
        .par_chunks(batch_rows)
        .enumerate()
        .map(|(b, chunk)| {
            let start = b * batch_rows;
            if let Some((array, removed)) =
                arrow_plan.as_ref().and_then(|p| p.normalise(chunk, start))
            {
                return Ok((array, removed, true));
            }
            let mut removed = Vec::new();
            let values: Vec<Value> = chunk
                .iter()
                .enumerate()
                .map(|(i, row)| {
                    let Some(text) = row else { return Value::Null };
                    let (value, mut pruned) =
                        plan.normalise(serde_json::from_str(text).unwrap_or(Value::Null));
                    for item in &mut pruned {
                        item.row = start + i;
                    }
                    removed.extend(pruned);
                    value
                })
                .collect();
            crate::parquet::values_to_struct_array(&values, &fields).map(|a| (a, removed, false))
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok(Decoded {
        batches,
        planned: arrow_plan.is_some(),
    })
}

pub struct PipeOutput {
    pub processed: usize,
    pub direct: bool,
    pub schema: Option<Vec<u8>>,
    pub decoded: Result<Decoded, String>,
}

pub fn cold_pipe(
    rows: &[String],
    opt_rows: &[Option<&str>],
    config: SchemaInferenceConfig,
    prune: &HashSet<String>,
    native_map: bool,
    norm_cfg: &NormaliseConfig,
    metadata: bool,
    verify: bool,
) -> Result<PipeOutput, String> {
    let reference = |avro: Value, processed| {
        let mut out_schema = avro.clone();
        prune_schema(&mut out_schema, prune);
        let schema = if metadata {
            Some(serde_json::to_vec(&out_schema).unwrap())
        } else {
            verify.then(|| serde_json::to_vec(&avro).unwrap())
        };
        let decoded = avro_record_fields(&out_schema, native_map).and_then(|fields| {
            decode(opt_rows, fields, NormalisePlan::new(&avro, norm_cfg, prune))
        });
        Ok(PipeOutput {
            processed,
            direct: false,
            decoded,
            schema,
        })
    };
    #[cfg(feature = "compile-direct-arrow")]
    {
        use crate::schema::direct_arrow::DirectAvroArtifact;
        if config.debug {
            let result = crate::infer_json_schema_from_strings(rows, config)?;
            return reference(result.schema, result.processed_count);
        }
        // Match the public panic boundary through inference only, leaving
        // the Arrow conversion and decoder outside it in every arm.
        let (processed, artifact) =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<_, String> {
                let (builder, processed) = build_merged_builder(rows, &config)?;
                let mut on = MapOnDag::new(Dag::new(), &config);
                let raw = crate::phase::write_schema(|| builder.to_dag(&mut on.dag));
                crate::schema::defer_builder(builder);
                let root = crate::phase::rewrite(|| {
                    let forced = config.force_field_types.values().any(|t| t == "map");
                    let pre = if forced {
                        on.preprocess_force_field_types(raw)
                    } else {
                        raw
                    };
                    on.rewrite_objects(pre, None, true)
                });
                let Some(art) =
                    DirectAvroArtifact::compile_from_dag(&on.dag, root, "genson", "", false)
                else {
                    let schema = on.dag.to_value_reordered(root);
                    drop(on);
                    let avro = crate::SchemaInferenceResult {
                        schema,
                        processed_count: processed,
                    }
                    .to_avro_schema("genson", Some(""), Some(""), false);
                    return Ok((processed, Err(avro)));
                };
                drop(on);
                Ok((processed, Ok(art)))
            }))
            .map_err(|_| "JSON schema inference failed due to invalid JSON input".to_string())??;
        let art = match artifact {
            Ok(art) => art,
            Err(value) => return reference(value, processed),
        };
        // A Parquet consumer needs the pruned Avro schema as metadata.
        // With pruning, pay for materialisation and pruning as well.
        let schema = if metadata && !prune.is_empty() {
            let mut out = art.ir.emit_value();
            prune_schema(&mut out, prune);
            Some(serde_json::to_vec(&out).unwrap())
        } else {
            (metadata || verify).then(|| art.ir.emit_json_string().into_bytes())
        };
        let decoded = art
            .compile_arrow_fields(prune, native_map)
            .and_then(|fields| {
                decode(
                    opt_rows,
                    fields,
                    art.compile_normalise_plan(norm_cfg, prune),
                )
            });
        Ok(PipeOutput {
            processed,
            direct: true,
            decoded,
            schema,
        })
    }
    #[cfg(not(feature = "compile-direct-arrow"))]
    {
        let result = crate::infer_json_schema_from_strings(rows, config)?;
        reference(result.schema, result.processed_count)
    }
}

#[test]
fn evidence_detects_same_shape_changes() {
    use arrow::array::{ArrayRef, Int64Array};
    use std::sync::Arc;
    let encode = |v| {
        let a = StructArray::from(vec![(
            Arc::new(arrow::datatypes::Field::new(
                "x",
                ArrowDataType::Int64,
                true,
            )),
            Arc::new(Int64Array::from(v)) as ArrayRef,
        )]);
        Decoded {
            batches: vec![(a, vec![], true)],
            planned: true,
        }
        .evidence()
    };
    let a = encode(vec![Some(1i64), None]);
    assert_ne!(a, encode(vec![Some(2i64), None]));
    assert_ne!(a, encode(vec![None, Some(1i64)]));
    assert_ne!(a, encode(vec![Some(1i64), Some(0i64)]));
}
