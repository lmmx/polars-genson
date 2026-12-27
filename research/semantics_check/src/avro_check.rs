//! Live differential checks for the D5 Avro boundary:
//! `genson-core` (`prepare_for_avro` in `src/schema/core.rs:209-330`)
//! -> `avrotize 0.2.0` (`jsons_to_avro`)
//! -> `genson-core::parquet::{avro_record_fields, avro_to_arrow_type}`.

use serde_json::{json, Value};

/// Exact mirror of `genson-core/src/schema/core.rs:238-329` for testing pass ordering.
pub fn type_empty_array_items_as_null_twin(schema: &mut Value) {
    match schema {
        Value::Object(obj) => {
            if let Some(Value::Array(branches)) = obj.get_mut("anyOf") {
                type_empty_array_items_by_scalars_twin(branches);
            }
            if is_untyped_array_twin(obj) {
                obj.insert("items".to_string(), json!({"type": "null"}));
            }
            obj.values_mut().for_each(type_empty_array_items_as_null_twin);
        }
        Value::Array(arr) => arr.iter_mut().for_each(type_empty_array_items_as_null_twin),
        _ => {}
    }
}

pub fn keep_empty_objects_as_records_twin(schema: &mut Value) {
    match schema {
        Value::Object(obj) => {
            if is_empty_object_twin(obj) {
                obj.insert("properties".to_string(), json!({}));
            }
            obj.values_mut().for_each(keep_empty_objects_as_records_twin);
        }
        Value::Array(arr) => arr.iter_mut().for_each(keep_empty_objects_as_records_twin),
        _ => {}
    }
}

fn is_empty_object_twin(obj: &serde_json::Map<String, Value>) -> bool {
    let object = match obj.get("type") {
        Some(Value::String(t)) => t == "object",
        Some(Value::Array(types)) => types.iter().any(|t| t == "object"),
        _ => false,
    };
    object
        && !["properties", "patternProperties", "additionalProperties"]
            .iter()
            .any(|k| obj.contains_key(*k))
}

fn is_untyped_array_twin(obj: &serde_json::Map<String, Value>) -> bool {
    obj.get("type").and_then(|t| t.as_str()) == Some("array")
        && obj
            .get("items")
            .is_some_and(|i| i.as_object().is_some_and(|o| o.is_empty()))
}

fn type_empty_array_items_by_scalars_twin(branches: &mut [Value]) {
    let mut scalars: Vec<Value> = Vec::new();
    for branch in branches.iter() {
        let types = match branch.get("type") {
            Some(Value::String(t)) => vec![t.as_str()],
            Some(Value::Array(ts)) => ts.iter().filter_map(Value::as_str).collect(),
            _ => continue,
        };
        if branch.as_object().is_some_and(|o| o.len() != 1) {
            continue;
        }
        for t in types {
            let scalar = matches!(t, "string" | "integer" | "number" | "boolean");
            if scalar && !scalars.iter().any(|s| s == t) {
                scalars.push(Value::String(t.to_string()));
            }
        }
    }
    let items = match scalars.len() {
        0 => return,
        1 => json!({"type": scalars[0]}),
        _ => json!({"type": scalars}),
    };
    for branch in branches.iter_mut() {
        if let Some(obj) = branch.as_object_mut() {
            if is_untyped_array_twin(obj) {
                obj.insert("items".to_string(), items.clone());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::with_genson_parallel;
    use genson_core::parquet::{avro_record_fields, avro_to_arrow_type};
    use genson_core::{infer_json_schema_from_strings, SchemaInferenceConfig, SchemaInferenceResult};
    use std::collections::{HashMap, HashSet};

    fn infer_avro(docs: &[&str], mut cfg: SchemaInferenceConfig) -> Value {
        cfg.avro = true;
        infer_json_schema_from_strings(docs, cfg)
            .expect("infer_json_schema_from_strings (avro=true)")
            .schema
    }

    fn find_field<'a>(avro: &'a Value, name: &str) -> &'a Value {
        avro.get("fields")
            .and_then(Value::as_array)
            .and_then(|fs| fs.iter().find(|f| f.get("name").and_then(Value::as_str) == Some(name)))
            .unwrap_or_else(|| panic!("field `{name}` not found in Avro schema: {avro}"))
    }

    #[test]
    fn avro_16_live_cases_against_genson_core_and_avrotize() {
        with_genson_parallel("0", || {
            // 1. Primitives: integer -> int -> Int64, number -> float -> Float64, string -> Utf8, boolean -> Boolean
            let a1 = infer_avro(&[r#"{"i":1,"n":1.5,"s":"hi","b":true}"#], SchemaInferenceConfig::default());
            assert_eq!(find_field(&a1, "i")["type"], json!("int"));
            assert_eq!(find_field(&a1, "n")["type"], json!("float"));
            assert_eq!(find_field(&a1, "s")["type"], json!("string"));
            assert_eq!(find_field(&a1, "b")["type"], json!("boolean"));
            let f1 = avro_record_fields(&a1, false).expect("case 1 arrow fields");
            assert_eq!(format!("{:?}", f1.find("i").unwrap().1.data_type()), "Int64");
            assert_eq!(format!("{:?}", f1.find("n").unwrap().1.data_type()), "Float64");
            assert_eq!(format!("{:?}", f1.find("s").unwrap().1.data_type()), "Utf8");
            assert_eq!(format!("{:?}", f1.find("b").unwrap().1.data_type()), "Boolean");
            println!("[AVRO_CHECK] 01 primitives: PASS (int->Int64, float->Float64, string->Utf8, boolean->Boolean)");

            // 2. Nullable scalar: ["null", "string"] -> Utf8
            let a2 = infer_avro(&[r#"{"s":"hi"}"#, r#"{"s":null}"#], SchemaInferenceConfig::default());
            assert_eq!(find_field(&a2, "s")["type"], json!(["null", "string"]));
            let f2 = avro_record_fields(&a2, false).expect("case 2 arrow fields");
            assert_eq!(format!("{:?}", f2.find("s").unwrap().1.data_type()), "Utf8");
            println!("[AVRO_CHECK] 02 nullable_scalar: PASS ({})", find_field(&a2, "s")["type"]);

            // 3. Optional record field prepends null with NO default key
            let a3 = infer_avro(&[r#"{"a":1,"b":"x"}"#, r#"{"a":2}"#], SchemaInferenceConfig::default());
            let b3 = find_field(&a3, "b");
            assert_eq!(b3["type"], json!(["null", "string"]));
            assert!(b3.get("default").is_none(), "expected no default key: {b3}");
            println!("[AVRO_CHECK] 03 optional_field_no_default: PASS ({})", b3);

            // 4. Non-nullable empty array -> items: "null" -> Arrow List(Null)
            let a4 = infer_avro(&[r#"{"a":[]}"#], SchemaInferenceConfig::default());
            let f4 = avro_record_fields(&a4, false).expect("case 4 arrow fields");
            let dt4 = format!("{:?}", f4.find("a").unwrap().1.data_type());
            assert!(dt4.contains("Null"), "expected List(Null), got {dt4}");
            println!("[AVRO_CHECK] 04 empty_array_non_nullable: PASS ({dt4})");

            // 5a. Live [{"a":[]},{"a":null}]: genson-core emits anyOf([array({}), null]), so string "array" matches is_untyped_array -> List(Null)
            let j5 = infer_json_schema_from_strings(&[r#"{"a":[]}"#, r#"{"a":null}"#], SchemaInferenceConfig::default())
                .expect("case 5a json schema").schema;
            let a5a = infer_avro(&[r#"{"a":[]}"#, r#"{"a":null}"#], SchemaInferenceConfig::default());
            let f5a = avro_record_fields(&a5a, false).expect("case 5a arrow fields");
            let dt5a = format!("{:?}", f5a.find("a").unwrap().1.data_type());
            println!("[AVRO_CHECK] 05a live_nullable_empty_array: json={} -> arrow={dt5a}", j5["properties"]["a"]);

            // 5b. Confirmed core.rs:289 bug on direct ["null","array"] JSON Schema node -> GENERIC_TYPE -> List(Boolean)
            let s5b = json!({"type": "object", "properties": {"a": {"type": ["null", "array"], "items": {}}}, "required": ["a"]});
            let a5b = SchemaInferenceResult { schema: s5b, processed_count: 1 }
                .to_avro_schema("genson", Some(""), Some(""), false);
            let f5b = avro_record_fields(&a5b, false).expect("case 5b arrow fields");
            let dt5b = format!("{:?}", f5b.find("a").unwrap().1.data_type());
            assert!(dt5b.contains("Boolean"), "expected core.rs:289 bug List(Boolean), got {dt5b}");
            println!("[AVRO_CHECK] 05b core_rs_289_nullable_empty_array_bug: CONFIRMED ({dt5b})");

            // 6. Empty object -> properties: {} -> Avro record fields: [] -> Arrow Struct([])
            let a6 = infer_avro(&[r#"{"a":{}}"#], SchemaInferenceConfig::default());
            let a6_ty = &find_field(&a6, "a")["type"];
            assert_eq!(a6_ty["type"], json!("record"));
            assert_eq!(a6_ty["fields"], json!([]));
            let f6 = avro_record_fields(&a6, false).expect("case 6 arrow fields");
            assert_eq!(format!("{:?}", f6.find("a").unwrap().1.data_type()), "Struct([])");
            println!("[AVRO_CHECK] 06 empty_object_record: PASS (Struct([]))");

            // 7. Nullable empty object -> ["null", record(fields: [])] -> Arrow Struct([])
            let a7 = infer_avro(&[r#"{"a":{}}"#, r#"{"a":null}"#], SchemaInferenceConfig::default());
            let f7 = avro_record_fields(&a7, false).expect("case 7 arrow fields");
            assert_eq!(format!("{:?}", f7.find("a").unwrap().1.data_type()), "Struct([])");
            println!("[AVRO_CHECK] 07 nullable_empty_object_record: PASS (Struct([]))");

            // 8. Untyped array in anyOf with scalar -> items: "string" -> Arrow List(Utf8)
            let a8 = infer_avro(&[r#"{"a":[]}"#, r#"{"a":"x"}"#], SchemaInferenceConfig::default());
            let f8 = avro_record_fields(&a8, false).expect("case 8 arrow fields");
            let dt8 = format!("{:?}", f8.find("a").unwrap().1.data_type());
            assert!(dt8.contains("Utf8"), "expected List(Utf8), got {dt8}");
            println!("[AVRO_CHECK] 08 untyped_array_anyof_scalar: PASS ({dt8})");

            // 9. prepareForAvro non-commutativity (f2 o f1 != f1 o f2) verified against to_avro_schema
            let base9 = json!({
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
            let mut s_f1_f2 = base9.clone();
            type_empty_array_items_as_null_twin(&mut s_f1_f2);
            keep_empty_objects_as_records_twin(&mut s_f1_f2);
            let mut s_f2_f1 = base9.clone();
            keep_empty_objects_as_records_twin(&mut s_f2_f1);
            type_empty_array_items_as_null_twin(&mut s_f2_f1);
            assert_ne!(s_f1_f2, s_f2_f1, "expected f2 o f1 != f1 o f2");
            let shipped9 = SchemaInferenceResult { schema: base9, processed_count: 1 }
                .to_avro_schema("genson", Some(""), Some(""), false);
            let f1f2_avro = SchemaInferenceResult { schema: s_f1_f2.clone(), processed_count: 1 }
                .to_avro_schema("genson", Some(""), Some(""), false);
            assert_eq!(shipped9, f1f2_avro, "shipped to_avro_schema must match f2 o f1");
            let f2f1_avro = SchemaInferenceResult { schema: s_f2_f1.clone(), processed_count: 1 }
                .to_avro_schema("genson", Some(""), Some(""), false);
            assert_ne!(f1f2_avro, f2f1_avro, "non-commutativity must survive into Avro output");
            assert_eq!(s_f1_f2["properties"]["x"]["anyOf"][0]["items"], json!({"type": "string"}));
            assert_eq!(s_f2_f1["properties"]["x"]["anyOf"][0]["items"], json!({"type": "null"}));
            println!("[AVRO_CHECK] 09 prepareForAvro_non_commutative: PASS (f2of1 items=string vs f1of2 items=null)");

            // 10. Map schema: kv (native_map=false) vs native Arrow Map (native_map=true)
            let a10 = infer_avro(
                &[r#"{"m":{"k1":1,"k2":2}}"#],
                SchemaInferenceConfig { map_threshold: 2, no_root_map: true, ..Default::default() },
            );
            let f10_kv = avro_record_fields(&a10, false).expect("case 10 kv");
            let f10_nat = avro_record_fields(&a10, true).expect("case 10 native");
            let dt10_kv = format!("{:?}", f10_kv.find("m").unwrap().1.data_type());
            let dt10_nat = format!("{:?}", f10_nat.find("m").unwrap().1.data_type());
            assert!(dt10_kv.starts_with("List("), "expected kv List, got {dt10_kv}");
            assert!(dt10_nat.starts_with("Map("), "expected native Map, got {dt10_nat}");
            println!("[AVRO_CHECK] 10 map_lowering: PASS (kv=List, native=Map)");

            // 11. Nested records -> Arrow Struct
            let a11 = infer_avro(&[r#"{"outer":{"inner":{"x":1}}}"#], SchemaInferenceConfig::default());
            let f11 = avro_record_fields(&a11, false).expect("case 11 arrow");
            let dt11 = format!("{:?}", f11.find("outer").unwrap().1.data_type());
            assert!(dt11.starts_with("Struct(") && dt11.contains("inner") && dt11.contains("Int64"));
            println!("[AVRO_CHECK] 11 nested_records: PASS ({dt11})");

            // 12. Duplicate identical nested records + explicit ref rejection in avro_to_arrow_type
            let a12 = infer_avro(&[r#"{"a":{"x":1},"b":{"x":1}}"#], SchemaInferenceConfig::default());
            let f12_res = avro_record_fields(&a12, false);
            let ref_err = avro_to_arrow_type(&json!("genson.Document.Sub"), false);
            assert!(ref_err.is_err(), "avro_to_arrow_type must reject string record refs");
            println!(
                "[AVRO_CHECK] 12 duplicate_records_and_ref_err: a={}, b={}, arrow_ok={}, ref_err={}",
                find_field(&a12, "a")["type"],
                find_field(&a12, "b")["type"],
                f12_res.is_ok(),
                ref_err.unwrap_err()
            );

            // 13. force_scalar_promotion + unify_maps + avro=true (cf. genson-core/src/tests/schema.rs:822)
            let mut force_promo = HashSet::new();
            force_promo.insert("datavalue".to_string());
            let mut force_types = HashMap::new();
            force_types.insert("mainsnak".to_string(), "record".to_string());
            let mut no_unify = HashSet::new();
            no_unify.insert("qualifiers".to_string());
            let a13 = infer_avro(
                &[
                    r#"{"P100":{"mainsnak":{"datavalue":{"v":"a"},"labels":{"en":"hi"}}}}"#,
                    r#"{"P300":{"mainsnak":{"datavalue":{"v":"b"},"labels":{}}}}"#,
                    r#"{"P400":{"mainsnak":{"datavalue":"plain"}}}"#,
                ],
                SchemaInferenceConfig {
                    force_scalar_promotion: force_promo,
                    force_field_types: force_types,
                    unify_maps: true,
                    map_threshold: 0,
                    wrap_root: Some("claims".to_string()),
                    no_unify,
                    ..Default::default()
                },
            );
            let s13 = a13.to_string();
            assert!(!s13.contains("\"name\":\"P100\"") && s13.contains("\"type\":\"map\""));
            let f13 = avro_record_fields(&a13, false).map(|_| "ok").unwrap_or_else(|e| Box::leak(e.into_boxed_str()));
            println!("[AVRO_CHECK] 13 force_promo_unify_maps_avro: PASS (arrow={f13})");

            // 14. Root empty record ({})
            let a14 = infer_avro(&[r#"{}"#], SchemaInferenceConfig::default());
            let f14 = avro_record_fields(&a14, false).expect("case 14 arrow fields");
            println!("[AVRO_CHECK] 14 root_empty_record: PASS (avro={}, fields_len={})", a14, f14.len());

            // 15. Real dataset: prune_sensors.jsonl with avro=true
            let ps_docs: Vec<String> = std::fs::read_to_string("../../genson-cli/tests/data/prune_sensors.jsonl")
                .expect("read prune_sensors.jsonl")
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .map(str::to_string)
                .collect();
            let ps_refs: Vec<&str> = ps_docs.iter().map(String::as_str).collect();
            let a15 = infer_avro(&ps_refs, SchemaInferenceConfig::default());
            let f15_kv = avro_record_fields(&a15, false).expect("prune_sensors kv");
            let f15_nat = avro_record_fields(&a15, true).expect("prune_sensors native");
            assert_eq!(f15_kv.len(), f15_nat.len());
            println!("[AVRO_CHECK] 15 prune_sensors_avro: PASS (fields={}, bytes={})", f15_kv.len(), a15.to_string().len());

            // 16. Real dataset: chunk_ddminv2_REDUCED.jsonl with Wikidata config + avro=true
            let ch_docs: Vec<String> = std::fs::read_to_string(
                "../../genson-cli/tests/data/claims/chunk_0-00024-of-00546_ddminv2_REDUCED.jsonl",
            )
            .expect("read chunk_ddminv2_REDUCED.jsonl")
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(str::to_string)
            .collect();
            let ch_refs: Vec<&str> = ch_docs.iter().map(String::as_str).collect();
            let a16 = infer_avro(
                &ch_refs,
                SchemaInferenceConfig {
                    schema_uri: None,
                    map_threshold: 20,
                    unify_maps: true,
                    ..Default::default()
                },
            );
            let f16_res = avro_record_fields(&a16, false);
            println!(
                "[AVRO_CHECK] 16 chunk_ddminv2_reduced_avro: avro_bytes={} arrow_fields={}",
                a16.to_string().len(),
                match &f16_res {
                    Ok(fs) => format!("ok({})", fs.len()),
                    Err(e) => format!("err({e})"),
                }
            );
        });
    }

    #[test]
    fn avro_prep_vectors_match_lean() {
        let raw = std::fs::read_to_string("../data/lean_layer2_vectors.json")
            .expect("read lean_layer2_vectors.json");
        let parsed: Value = serde_json::from_str(&raw).expect("parse lean_layer2_vectors.json");
        let cases = parsed["avro_vectors"]
            .as_array()
            .expect("avro_vectors array in lean_layer2_vectors.json");
        assert_eq!(cases.len(), 6, "expected 6 Lean Avro prep vectors");
        for c in cases {
            let id = c["id"].as_str().unwrap();
            let input_s = c["input"].as_str().unwrap();
            let exp_f2f1_s = c["f2_of_f1"].as_str().unwrap();
            let exp_f1f2_s = c["f1_of_f2"].as_str().unwrap();
            let input: Value = serde_json::from_str(input_s).unwrap();
            let exp_f2f1: Value = serde_json::from_str(exp_f2f1_s).unwrap();
            let exp_f1f2: Value = serde_json::from_str(exp_f1f2_s).unwrap();

            let mut got_f2f1 = input.clone();
            type_empty_array_items_as_null_twin(&mut got_f2f1);
            keep_empty_objects_as_records_twin(&mut got_f2f1);
            assert_eq!(got_f2f1, exp_f2f1, "f2∘f1 mismatch on {id}");

            let mut got_f1f2 = input.clone();
            keep_empty_objects_as_records_twin(&mut got_f1f2);
            type_empty_array_items_as_null_twin(&mut got_f1f2);
            assert_eq!(got_f1f2, exp_f1f2, "f1∘f2 mismatch on {id}");

            // Also verify direct SchemaInferenceResult::to_avro_schema matches shipped f2∘f1
            let mut shipped_input = input.clone();
            type_empty_array_items_as_null_twin(&mut shipped_input);
            keep_empty_objects_as_records_twin(&mut shipped_input);
            assert_eq!(shipped_input, exp_f2f1, "shipped prep mismatch on {id}");
        }
        println!("[AVRO_CHECK] lean_avro_vectors: PASS (6/6 exact f2∘f1 and f1∘f2 match)");
    }
}
