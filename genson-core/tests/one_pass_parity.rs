//! The rows read once (`one_pass::infer_and_decode`) against inference and normalisation one
//! after the other: the same schema, fields, values and nulls, on cases that tell the two
//! apart where reading once goes wrong, and on random rows.
#![cfg(all(feature = "avro", feature = "parquet"))]

use arrow::array::{Array, StructArray};
use arrow::datatypes::Fields;
use genson_core::normalise::{MapEncoding, NormaliseConfig, NormalisePlan};
use genson_core::one_pass::infer_and_decode;
use genson_core::parquet::{avro_record_fields, read_string_column_arrays, values_to_struct_array};
use genson_core::{infer_json_schema_from_strings, SchemaInferenceConfig};
use serde_json::Value;
use std::collections::HashSet;
use std::fmt::Write as _;

/// The usual route, as `normalise_from_parquet` takes it: infer, then decode.
fn infer_then_normalise(
    rows: &[Option<&str>],
    infer_cfg: &SchemaInferenceConfig,
    norm_cfg: &NormaliseConfig,
) -> Result<(String, Fields, StructArray), String> {
    let present: Vec<&str> = rows.iter().flatten().copied().collect();
    let schema = infer_json_schema_from_strings(&present, infer_cfg.clone())?.schema;
    let fields = avro_record_fields(&schema, norm_cfg.map_encoding == MapEncoding::Mapping)?;
    let none = HashSet::new();
    let plan = NormalisePlan::new(&schema, norm_cfg, &none);
    let typed = plan.to_typed(&fields, false, false);
    let batch_rows = rows.len().div_ceil(rayon::current_num_threads() * 4).max(1);
    let batches = rows
        .chunks(batch_rows)
        .map(|chunk| {
            if let Some((array, _)) = typed.as_ref().and_then(|t| t.normalise(chunk, 0)) {
                return Ok(array);
            }
            let values: Vec<Value> = chunk
                .iter()
                .map(|s| match s {
                    Some(s) => {
                        plan.normalise(serde_json::from_str(s).unwrap_or(Value::Null))
                            .0
                    }
                    None => Value::Null,
                })
                .collect();
            values_to_struct_array(&values, &fields)
        })
        .collect::<Result<Vec<_>, String>>()?;
    let array = concat_struct(&batches, &fields);
    Ok((schema.to_string(), fields, array))
}

fn concat_struct(batches: &[StructArray], fields: &Fields) -> StructArray {
    if batches.is_empty() {
        return StructArray::new_null(fields.clone(), 0);
    }
    let refs: Vec<&dyn Array> = batches.iter().map(|b| b as &dyn Array).collect();
    let array = arrow::compute::concat(&refs).expect("concat struct batches");
    array
        .as_any()
        .downcast_ref::<StructArray>()
        .expect("a struct array")
        .clone()
}

/// Whether the rows were read once, having checked that they then give the usual result.
fn assert_exact_parity(
    label: &str,
    rows: &[Option<&str>],
    infer_cfg: &SchemaInferenceConfig,
    norm_cfg: &NormaliseConfig,
) -> bool {
    let infer_cfg = SchemaInferenceConfig {
        avro: true,
        ..infer_cfg.clone()
    };
    let (schema, fields, array) = infer_then_normalise(rows, &infer_cfg, norm_cfg)
        .unwrap_or_else(|e| panic!("[{label}] the usual route failed: {e}"));
    let Some(once) = infer_and_decode(rows, &infer_cfg, norm_cfg) else {
        return false;
    };
    assert_eq!(once.avro_schema_json, schema, "[{label}] schema");
    assert_eq!(once.fields, fields, "[{label}] fields");
    let once_array = concat_struct(&once.batches, &once.fields);
    assert_eq!(once_array.to_data(), array.to_data(), "[{label}] values");
    true
}

#[test]
fn separating_examples() {
    // Per-row map key order erased by Struct columnar layout
    {
        let mut icfg = SchemaInferenceConfig {
            map_threshold: 2,
            no_root_map: false,
            wrap_root: Some("m".into()),
            ..Default::default()
        };
        icfg.schema_uri = None;
        let ncfg = NormaliseConfig {
            wrap_root: Some("m".into()),
            map_encoding: MapEncoding::KeyValueEntries,
            ..Default::default()
        };
        let mut rows: Vec<String> = Vec::new();
        for i in 0..64 {
            if i % 2 == 0 {
                rows.push(format!(r#"{{"b":{i},"a":{}}}"#, i + 1));
            } else {
                rows.push(format!(r#"{{"a":{i},"b":{}}}"#, i + 1));
            }
        }
        let refs: Vec<Option<&str>> = rows.iter().map(|s| Some(s.as_str())).collect();
        assert_exact_parity("map_key_order_kv", &refs, &icfg, &ncfg);
        let ncfg_map = NormaliseConfig {
            map_encoding: MapEncoding::Mapping,
            ..ncfg
        };
        assert_exact_parity("map_key_order_mapping", &refs, &icfg, &ncfg_map);
    }

    // Avro required vs Arrow nullable (omitted on very last row!)
    {
        let icfg = SchemaInferenceConfig {
            schema_uri: None,
            ..Default::default()
        };
        let ncfg = NormaliseConfig::default();
        let mut rows: Vec<String> = (0..63)
            .map(|i| format!(r#"{{"a":{i},"b":"v{i}"}}"#))
            .collect();
        rows.push(r#"{"a":63}"#.to_string());
        let refs: Vec<Option<&str>> = rows.iter().map(|s| Some(s.as_str())).collect();
        let once = assert_exact_parity("avro_required_last_row", &refs, &icfg, &ncfg);
        assert!(once);
    }

    // Non-nullable Record -> Nullable Record on last row (`r: null`)
    {
        let icfg = SchemaInferenceConfig {
            schema_uri: None,
            ..Default::default()
        };
        let ncfg = NormaliseConfig::default();
        let mut rows: Vec<String> = (0..63)
            .map(|i| format!(r#"{{"id":{i},"r":{{"x":{i}}}}}"#))
            .collect();
        rows.push(r#"{"id":63,"r":null}"#.to_string());
        let refs: Vec<Option<&str>> = rows.iter().map(|s| Some(s.as_str())).collect();
        let once = assert_exact_parity("record_becomes_nullable", &refs, &icfg, &ncfg);
        assert!(once);
    }

    // map_max_required_keys threshold flip on last row!
    {
        let mut icfg = SchemaInferenceConfig {
            map_threshold: 2,
            map_max_required_keys: Some(1),
            wrap_root: Some("w".into()),
            ..Default::default()
        };
        icfg.schema_uri = None;
        let ncfg = NormaliseConfig {
            wrap_root: Some("w".into()),
            map_encoding: MapEncoding::KeyValueEntries,
            ..Default::default()
        };
        let mut rows: Vec<String> = (0..63).map(|i| format!(r#"{{"a":{i},"b":{i}}}"#)).collect();
        rows.push(r#"{"a":63}"#.to_string());
        let refs: Vec<Option<&str>> = rows.iter().map(|s| Some(s.as_str())).collect();
        assert_exact_parity("max_req_threshold_flip", &refs, &icfg, &ncfg);
    }

    // Duplicate key in JSON object
    {
        let icfg = SchemaInferenceConfig {
            schema_uri: None,
            ..Default::default()
        };
        let ncfg = NormaliseConfig::default();
        let mut rows: Vec<String> = (0..63).map(|i| format!(r#"{{"a":{i}}}"#)).collect();
        rows.push(r#"{"a":1,"a":"x"}"#.to_string());
        let refs: Vec<Option<&str>> = rows.iter().map(|s| Some(s.as_str())).collect();
        assert_exact_parity("dup_key_union", &refs, &icfg, &ncfg);
    }

    // Late Int64 -> Float64 widening including 2^53 + 1 and i64::MAX + 1
    {
        let icfg = SchemaInferenceConfig {
            schema_uri: None,
            ..Default::default()
        };
        let ncfg = NormaliseConfig::default();
        let mut rows: Vec<String> = (0..62)
            .map(|i| format!(r#"{{"v":{}}}"#, (1i64 << 53) + 1 + i))
            .collect();
        rows.push(r#"{"v":1.5}"#.to_string());
        rows.push(r#"{"v":9223372036854775808}"#.to_string());
        let refs: Vec<Option<&str>> = rows.iter().map(|s| Some(s.as_str())).collect();
        let once = assert_exact_parity("late_int_to_float", &refs, &icfg, &ncfg);
        assert!(once);
    }

    // Avro record name collision (`a-` vs `a_`)
    {
        let icfg = SchemaInferenceConfig {
            schema_uri: None,
            ..Default::default()
        };
        let ncfg = NormaliseConfig::default();
        let rows: Vec<String> = (0..64)
            .map(|i| format!(r#"{{"a-":{{"x":{i}}},"a_":{{"y":"s{i}"}}}}"#))
            .collect();
        let refs: Vec<Option<&str>> = rows.iter().map(|s| Some(s.as_str())).collect();
        assert_exact_parity("avro_name_collision", &refs, &icfg, &ncfg);
    }

    // Cross-block field order permutation + late brand-new field on last row!
    {
        let icfg = SchemaInferenceConfig {
            schema_uri: None,
            ..Default::default()
        };
        let ncfg = NormaliseConfig::default();
        let mut rows: Vec<String> = Vec::new();
        for i in 0..32 {
            rows.push(format!(r#"{{"a":{i},"b":"x"}}"#));
        }
        for i in 32..63 {
            rows.push(format!(r#"{{"b":"y","a":{i}}}"#));
        }
        rows.push(r#"{"b":"z","a":63,"late_extra":true}"#.to_string());
        let refs: Vec<Option<&str>> = rows.iter().map(|s| Some(s.as_str())).collect();
        let once = assert_exact_parity("cross_block_order_and_late_field", &refs, &icfg, &ncfg);
        assert!(once);
    }
}

#[test]
fn real_fixtures_parity() {
    // 1. prune_sensors.jsonl
    let txt = std::fs::read_to_string("../genson-cli/tests/data/prune_sensors.jsonl").unwrap();
    let lines: Vec<Option<&str>> = txt.lines().map(Some).collect();
    let mut icfg = SchemaInferenceConfig {
        delimiter: Some(b'\n'),
        ..Default::default()
    };
    icfg.schema_uri = None;
    let ncfg = NormaliseConfig {
        map_encoding: MapEncoding::KeyValueEntries,
        ..Default::default()
    };
    assert_exact_parity("real_prune_sensors", &lines, &icfg, &ncfg);

    // 2. claims_prune.jsonl, its scalar promotions left out, as they are not covered
    let txt2 = std::fs::read_to_string("../genson-cli/tests/data/claims_prune.jsonl").unwrap();
    let lines2: Vec<Option<&str>> = txt2.lines().map(Some).collect();
    let mut icfg2 = SchemaInferenceConfig {
        delimiter: Some(b'\n'),
        map_threshold: 0,
        unify_maps: true,
        force_field_types: [("mainsnak".into(), "record".into())].into_iter().collect(),
        no_unify: ["qualifiers".into()].into_iter().collect(),
        ..Default::default()
    };
    icfg2.schema_uri = None;
    assert_exact_parity("real_claims_prune", &lines2, &icfg2, &ncfg);

    // 3. bench/data/labels.parquet (real Wikidata labels!)
    let col = read_string_column_arrays("../bench/data/labels.parquet", "labels").unwrap();
    let rows = col.rows();
    let slice = &rows[..rows.len().min(200)];
    let mut lcfg = SchemaInferenceConfig {
        wrap_root: Some("labels".into()),
        ..Default::default()
    };
    lcfg.schema_uri = None;
    let lncfg = NormaliseConfig {
        wrap_root: Some("labels".into()),
        map_encoding: MapEncoding::KeyValueEntries,
        ..Default::default()
    };
    let once = assert_exact_parity("real_labels_200", slice, &lcfg, &lncfg);
    assert!(!once, "labels are maps, which are left to inference");

    // 4. bench/data/claims.parquet (real Wikidata claims slice)
    let ccol = read_string_column_arrays("../bench/data/claims.parquet", "claims").unwrap();
    let crows = ccol.rows();
    let cslice = &crows[..crows.len().min(25)];
    assert_exact_parity("real_claims_25", cslice, &icfg2, &ncfg);
}

/// That reading once gives the usual result or `None`, and `None` where the usual route
/// fails. Whether it gave a result.
fn assert_agrees(
    label: &str,
    rows: &[Option<&str>],
    infer_cfg: &SchemaInferenceConfig,
    norm_cfg: &NormaliseConfig,
) -> bool {
    let infer_cfg = SchemaInferenceConfig {
        avro: true,
        ..infer_cfg.clone()
    };
    let once = infer_and_decode(rows, &infer_cfg, norm_cfg);
    // (it panics on some rows whose root is not a record)
    let usual = std::panic::catch_unwind(|| infer_then_normalise(rows, &infer_cfg, norm_cfg))
        .unwrap_or_else(|_| Err("panicked".to_string()));
    match usual {
        Ok(_) if once.is_some() => {
            assert_exact_parity(label, rows, &infer_cfg, norm_cfg);
        }
        Ok(_) => {}
        Err(e) => assert!(
            once.is_none(),
            "[{label}] read once, but usually fails: {e}"
        ),
    }
    once.is_some()
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

fn gen_val(rng: &mut Rng, kind: u8, depth: u8, out: &mut String) {
    if rng.below(10) == 0 {
        out.push_str("null");
        return;
    }
    match kind {
        0 => {
            if rng.below(12) == 0 {
                let _ = write!(out, "\"esc\\n\\u0041{}\"", rng.below(50));
            } else {
                let _ = write!(out, "\"s{}\"", rng.below(100));
            }
        }
        1 => {
            let v = (rng.below(10_000) as i64) - 5000;
            let _ = write!(out, "{v}");
        }
        2 => {
            if rng.below(3) == 0 {
                let _ = write!(out, "{}.25", rng.below(1000));
            } else {
                let _ = write!(out, "{}", rng.below(1000));
            }
        }
        3 => out.push_str(if rng.below(2) == 0 { "true" } else { "false" }),
        4 if depth < 2 => {
            out.push('[');
            let n = rng.below(4);
            let inner = (rng.below(4)) as u8;
            // Use deterministic inner kind per call? caller passes fixed inner via kind=4..7
            let _ = inner;
            for i in 0..n {
                if i > 0 {
                    out.push(',');
                }
                let _ = write!(out, "{}", rng.below(50));
            }
            out.push(']');
        }
        5 if depth < 2 => {
            out.push('{');
            let mut first = true;
            if rng.below(5) != 0 {
                let _ = write!(out, "\"k1\":{}", rng.below(20));
                first = false;
            }
            if rng.below(4) != 0 {
                if !first {
                    out.push(',');
                }
                let _ = write!(out, "\"k2\":\"v{}\"", rng.below(20));
            }
            out.push('}');
        }
        _ => {
            let _ = write!(out, "\"f{}\"", rng.below(20));
        }
    }
}

#[test]
fn differential_fuzz_1200_corpora() {
    let mut rng = Rng(0x5eed_cafe_1234_5678);
    let field_names = ["a", "b", "c", "d", "e", "f", "g-", "g_", "h"];
    for seed in 0..1200usize {
        let nrows = 12 + (rng.below(60) as usize);
        let nfields = 2 + (rng.below(6) as usize);
        let kinds: Vec<u8> = (0..nfields).map(|_| rng.below(6) as u8).collect();
        let late_widen = rng.below(4) == 0;
        let late_new_field = rng.below(4) == 0;
        let inject_dup = rng.below(10) == 0;
        let inject_union = rng.below(10) == 0;
        let inject_null_row = rng.below(5) == 0;
        let wrap_root = if rng.below(6) == 0 {
            Some("root".to_string())
        } else {
            None
        };
        let empty_as_null = rng.below(2) == 0;
        let map_encoding = if rng.below(2) == 0 {
            MapEncoding::KeyValueEntries
        } else {
            MapEncoding::Mapping
        };
        let map_threshold = match rng.below(4) {
            0 => 3,
            1 => 5,
            _ => 20,
        };
        let map_max_req = if rng.below(4) == 0 { Some(1) } else { None };

        let mut raw_rows: Vec<Option<String>> = Vec::with_capacity(nrows);
        for r in 0..nrows {
            if inject_null_row && r == nrows / 2 {
                raw_rows.push(None);
                continue;
            }
            let mut s = String::from("{");
            let mut first = true;
            // Random field order shuffle on some rows
            let rev = rng.below(5) == 0;
            let iter_indices: Vec<usize> = if rev {
                (0..nfields).rev().collect()
            } else {
                (0..nfields).collect()
            };
            for idx in iter_indices {
                if rng.below(6) == 0 {
                    continue; // optional omission
                }
                if !first {
                    s.push(',');
                }
                first = false;
                let _ = write!(s, "\"{}\":", field_names[idx]);
                if late_widen && r == nrows - 1 && kinds[idx] == 1 {
                    s.push_str("12.75");
                } else if inject_union && r == nrows - 1 && idx == 0 {
                    s.push_str(if kinds[idx] == 0 {
                        "999"
                    } else {
                        "\"str_clash\""
                    });
                } else {
                    gen_val(&mut rng, kinds[idx], 0, &mut s);
                }
            }
            if late_new_field && r == nrows - 1 {
                if !first {
                    s.push(',');
                }
                first = false;
                s.push_str("\"late_col\":\"yes\"");
            }
            if inject_dup && r == nrows - 1 {
                if !first {
                    s.push(',');
                }
                s.push_str("\"a\":1,\"a\":2");
            }
            s.push('}');
            raw_rows.push(Some(s));
        }

        let refs: Vec<Option<&str>> = raw_rows.iter().map(|o| o.as_deref()).collect();
        let mut icfg = SchemaInferenceConfig {
            map_threshold,
            map_max_required_keys: map_max_req,
            wrap_root: wrap_root.clone(),
            ..Default::default()
        };
        icfg.schema_uri = None;
        let ncfg = NormaliseConfig {
            empty_as_null,
            map_encoding,
            wrap_root,
            ..Default::default()
        };
        assert_exact_parity(&format!("fuzz_seed_{seed}"), &refs, &icfg, &ncfg);
    }
}

#[test]
fn counterexamples_parity() {
    // Non-forced heuristic map with nested record heterogeneity under unify_maps = false
    {
        let icfg = SchemaInferenceConfig {
            map_threshold: 2,
            unify_maps: false,
            wrap_root: Some("w".into()),
            ..Default::default()
        };
        let ncfg = NormaliseConfig {
            wrap_root: Some("w".into()),
            ..Default::default()
        };
        // Extra field in later entry
        let mut rows: Vec<Option<&str>> = vec![Some(r#"{"a":{"x":1},"b":{"x":2}}"#); 24];
        rows.push(Some(r#"{"a":{"x":1},"b":{"x":2,"y":"hi"}}"#));
        assert_exact_parity("B1a_unforced_nested_record_map", &rows, &icfg, &ncfg);

        // Missing field in later entry
        let mut rows_miss: Vec<Option<&str>> =
            vec![Some(r#"{"a":{"x":1,"y":"ok"},"b":{"x":2,"y":"ok"}}"#); 24];
        rows_miss.push(Some(r#"{"a":{"x":1,"y":"ok"},"b":{"x":2}}"#));
        assert_exact_parity("B1a_missing_field_in_record_map", &rows_miss, &icfg, &ncfg);

        // Null scalar in later entry
        let mut rows_null: Vec<Option<&str>> = vec![Some(r#"{"a":{"x":1},"b":{"x":2}}"#); 24];
        rows_null.push(Some(r#"{"a":{"x":1},"b":{"x":null}}"#));
        assert_exact_parity("B1a_null_field_in_record_map", &rows_null, &icfg, &ncfg);

        // Cross-block fixed-record drift (Block 0 homogeneous {x}, Block 1 homogeneous {x,y})
        let mut rows_xb: Vec<Option<&str>> = vec![Some(r#"{"a":{"x":1},"b":{"x":2}}"#); 20];
        rows_xb.extend(std::iter::repeat_n(
            Some(r#"{"c":{"x":1,"y":"hi"},"d":{"x":2,"y":"yo"}}"#),
            20,
        ));
        assert_exact_parity("B1a_cross_block_record_drift", &rows_xb, &icfg, &ncfg);
    }

    // Cross-block Int vs Float in unforced heuristic map under unify_maps = false
    {
        let mut rows: Vec<Option<&str>> = vec![Some(r#"{"a":1,"b":2}"#); 20];
        rows.extend(std::iter::repeat_n(Some(r#"{"c":1.5,"d":2.5}"#), 20));
        let icfg = SchemaInferenceConfig {
            map_threshold: 2,
            unify_maps: false,
            wrap_root: Some("w".into()),
            ..Default::default()
        };
        let ncfg = NormaliseConfig {
            wrap_root: Some("w".into()),
            ..Default::default()
        };
        assert_exact_parity(
            "B1b_cross_block_int_float_unforced_map",
            &rows,
            &icfg,
            &ncfg,
        );
    }

    // Hybrid fast+fallback block with heuristic map AND forced map
    {
        let mut rows: Vec<Option<&str>> = vec![Some(r#"{"a":1,"b":2}"#); 20];
        rows.extend(std::iter::repeat_n(Some(r#"{"a":1,"b":2,"c":"str"}"#), 20));
        let icfg = SchemaInferenceConfig {
            map_threshold: 2,
            unify_maps: false,
            wrap_root: Some("w".into()),
            ..Default::default()
        };
        let ncfg = NormaliseConfig {
            wrap_root: Some("w".into()),
            ..Default::default()
        };
        assert_exact_parity("B1c_hybrid_heuristic_map_fallback", &rows, &icfg, &ncfg);

        let mut forced_icfg = SchemaInferenceConfig {
            map_threshold: 20,
            ..Default::default()
        };
        forced_icfg
            .force_field_types
            .insert("m".into(), "map".into());
        let mut frows: Vec<Option<&str>> = vec![Some(r#"{"m":{"a":1,"b":2}}"#); 20];
        frows.extend(std::iter::repeat_n(Some(r#"{"m":{"a":1,"a":2}}"#), 20));
        assert_exact_parity(
            "B1c_hybrid_forced_map_fallback",
            &frows,
            &forced_icfg,
            &NormaliseConfig::default(),
        );
    }

    // B2a & B2b: SpecInferDecode Record -> Map schema equalization via late absent / late null
    {
        let mut rows: Vec<Option<&str>> = Vec::with_capacity(64);
        rows.push(Some(r#"{"a":{"x":1},"b":{"x":2}}"#));
        for _ in 1..16 {
            rows.push(Some(r#"{"a":{},"b":{"x":2}}"#));
        }
        rows.push(Some(r#"{"a":{"x":1},"b":{}}"#));
        for _ in 17..64 {
            rows.push(Some(r#"{"a":{"x":1},"b":{"x":2}}"#));
        }
        let icfg = SchemaInferenceConfig {
            map_threshold: 2,
            unify_maps: false,
            wrap_root: Some("w".into()),
            ..Default::default()
        };
        let ncfg = NormaliseConfig {
            wrap_root: Some("w".into()),
            ..Default::default()
        };
        assert_exact_parity("B2a_spec_absent_equalizes_to_map", &rows, &icfg, &ncfg);

        let mut null_rows: Vec<Option<&str>> = Vec::with_capacity(64);
        null_rows.push(Some(r#"{"a":{"x":1},"b":{"x":2}}"#));
        for _ in 1..16 {
            null_rows.push(Some(r#"{"a":{"x":null},"b":{"x":2}}"#));
        }
        null_rows.push(Some(r#"{"a":{"x":1},"b":{"x":null}}"#));
        for _ in 17..64 {
            null_rows.push(Some(r#"{"a":{"x":1},"b":{"x":2}}"#));
        }
        assert_exact_parity("B2b_spec_null_equalizes_to_map", &null_rows, &icfg, &ncfg);
    }

    // All-None block followed by non-nullable Record child block (both 1T and 4T chunking)
    {
        let mut rows: Vec<Option<&str>> = vec![None; 16];
        rows.extend(std::iter::repeat_n(Some(r#"{"r":{"x":1}}"#), 16));
        assert_exact_parity(
            "B3_all_none_block_non_nullable_record",
            &rows,
            &SchemaInferenceConfig::default(),
            &NormaliseConfig::default(),
        );
    }

    // Literal `-0` numeric inference (Int64 and mixed Float64)
    {
        let rows_int: Vec<Option<&str>> = vec![Some(r#"{"v":-0}"#); 24];
        assert_exact_parity(
            "B4a_neg_zero_int",
            &rows_int,
            &SchemaInferenceConfig::default(),
            &NormaliseConfig::default(),
        );
        let mut rows_flt: Vec<Option<&str>> = vec![Some(r#"{"v":-0}"#); 20];
        rows_flt.push(Some(r#"{"v":1.5}"#));
        assert_exact_parity(
            "B4a_neg_zero_float",
            &rows_flt,
            &SchemaInferenceConfig::default(),
            &NormaliseConfig::default(),
        );
    }

    // a column of nulls has no schema, whichever way it is read
    {
        let all_none: Vec<Option<&str>> = vec![None, None, None];
        let icfg = SchemaInferenceConfig::default();
        assert_agrees("all_none", &all_none, &icfg, &NormaliseConfig::default());
    }

    // options that disagree about the wrapper are left to the usual route
    {
        let rows: Vec<Option<&str>> = vec![Some(r#"{"a":1}"#); 24];
        let icfg = SchemaInferenceConfig {
            avro: true,
            wrap_root: Some("w".into()),
            ..Default::default()
        };
        assert!(infer_and_decode(&rows, &icfg, &NormaliseConfig::default()).is_none());
    }

    // unify_maps = true with N = 60 (> 50 threshold) heterogeneous record map values
    {
        let mut owned = Vec::with_capacity(30);
        for r in 0..30 {
            let mut s = String::from("{\"m\":{");
            for k in 0..60 {
                if k > 0 {
                    s.push(',');
                }
                if k % 3 == 0 {
                    let _ = write!(s, "\"k{k}\":{{\"a\":{},\"b\":\"x\"}}", r + k);
                } else if k % 3 == 1 {
                    let _ = write!(s, "\"k{k}\":{{\"a\":{},\"c\":true}}", r + k);
                } else {
                    let _ = write!(s, "\"k{k}\":{{\"b\":\"y\",\"d\":1.5}}");
                }
            }
            s.push_str("}}");
            owned.push(Some(s));
        }
        let refs: Vec<Option<&str>> = owned.iter().map(|o| o.as_deref()).collect();
        let icfg = SchemaInferenceConfig {
            map_threshold: 20,
            unify_maps: true,
            ..Default::default()
        };
        assert_exact_parity("unify_maps_n60", &refs, &icfg, &NormaliseConfig::default());
    }

    // R2-B1a (1): Unforced scalar map Float -> Int coercion under unify_maps = false
    {
        let mut rows: Vec<Option<&str>> = vec![Some(r#"{"a":1.5,"b":2.5}"#); 24];
        rows.push(Some(r#"{"a":1.5,"b":2.5,"c":1}"#));
        let icfg = SchemaInferenceConfig {
            map_threshold: 2,
            unify_maps: false,
            wrap_root: Some("w".into()),
            ..Default::default()
        };
        let ncfg = NormaliseConfig {
            wrap_root: Some("w".into()),
            ..Default::default()
        };
        assert_exact_parity("R2_B1a_float_then_int_scalar_map", &rows, &icfg, &ncfg);
    }

    // R2-B1a (2): Unforced fixed-record map Float -> Int coercion under unify_maps = false
    {
        let mut rows: Vec<Option<&str>> = vec![Some(r#"{"a":{"x":1.5},"b":{"x":2.5}}"#); 24];
        rows.push(Some(r#"{"a":{"x":1.5},"b":{"x":2.5},"c":{"x":1}}"#));
        let icfg = SchemaInferenceConfig {
            map_threshold: 2,
            unify_maps: false,
            wrap_root: Some("w".into()),
            ..Default::default()
        };
        let ncfg = NormaliseConfig {
            wrap_root: Some("w".into()),
            ..Default::default()
        };
        assert_exact_parity("R2_B1a_float_then_int_record_map", &rows, &icfg, &ncfg);
    }

    // R2-B1a (3): Unforced Int + Float under unify_maps = true (both same-block and cross-block)
    {
        let icfg = SchemaInferenceConfig {
            map_threshold: 2,
            unify_maps: true,
            wrap_root: Some("w".into()),
            ..Default::default()
        };
        let ncfg = NormaliseConfig {
            wrap_root: Some("w".into()),
            ..Default::default()
        };
        let mut rows: Vec<Option<&str>> = vec![Some(r#"{"a":1,"b":2}"#); 24];
        rows.push(Some(r#"{"a":1,"b":2,"c":1.5}"#));
        assert_exact_parity("R2_B1a_unify_maps_int_float", &rows, &icfg, &ncfg);

        let mut rows_xb: Vec<Option<&str>> = vec![Some(r#"{"a":1,"b":2}"#); 20];
        rows_xb.extend(std::iter::repeat_n(Some(r#"{"c":1.5,"d":2.5}"#), 20));
        assert_exact_parity(
            "R2_B1a_unify_maps_cross_block_int_float",
            &rows_xb,
            &icfg,
            &ncfg,
        );
    }

    // Unforced heuristic map receiving late key matching force_field_types
    {
        let mut icfg = SchemaInferenceConfig {
            map_threshold: 2,
            unify_maps: false,
            wrap_root: Some("w".into()),
            ..Default::default()
        };
        icfg.force_field_types.insert("c".into(), "map".into());
        let ncfg = NormaliseConfig {
            wrap_root: Some("w".into()),
            ..Default::default()
        };
        let mut rows: Vec<Option<&str>> = vec![Some(r#"{"a":1,"b":2}"#); 24];
        rows.push(Some(r#"{"a":1,"b":2,"c":3}"#));
        assert_exact_parity("R2_B1b_unforced_map_force_field_key", &rows, &icfg, &ncfg);
    }

    // Forced map Int+Float, nullable Record/Array values, and optional-field Record ordering
    {
        let mut icfg = SchemaInferenceConfig {
            map_threshold: 20,
            ..Default::default()
        };
        icfg.force_field_types.insert("m".into(), "map".into());
        let ncfg = NormaliseConfig::default();

        // (1a) Int + Float scalar values in forced map (falls back to Map<string>)
        let mut r1: Vec<Option<&str>> = vec![Some(r#"{"m":{"a":1,"b":2}}"#); 24];
        r1.push(Some(r#"{"m":{"a":1,"b":1.5}}"#));
        assert_exact_parity("R2_B1c_forced_map_int_float", &r1, &icfg, &ncfg);

        // (1b) Int + Float inside Record values of forced map
        let mut r1b: Vec<Option<&str>> = vec![Some(r#"{"m":{"a":{"x":1},"b":{"x":2}}}"#); 24];
        r1b.push(Some(r#"{"m":{"a":{"x":1},"b":{"x":1.5}}}"#));
        assert_exact_parity("R2_B1c_forced_map_record_int_float", &r1b, &icfg, &ncfg);

        // (2a) Nullable Record value in forced map (["null", Record] NullFirst)
        let mut r2a: Vec<Option<&str>> = vec![Some(r#"{"m":{"a":{"x":1},"b":{"x":2}}}"#); 24];
        r2a.push(Some(r#"{"m":{"a":{"x":1},"b":null}}"#));
        assert_exact_parity("R2_B1c_forced_map_nullable_record", &r2a, &icfg, &ncfg);

        // (2b) Nullable Array value in forced map (["null", Array] NullFirst)
        let r2b: Vec<Option<&str>> = vec![Some(r#"{"m":{"a":[1],"b":null}}"#); 24];
        assert_exact_parity("R2_B1c_forced_map_nullable_array", &r2b, &icfg, &ncfg);

        // (3) Optional field ordering inside Record values of forced map ([shared, only_a])
        let mut r3: Vec<Option<&str>> =
            vec![Some(r#"{"m":{"a":{"only_a":1,"shared":2},"b":{"only_a":3,"shared":4}}}"#); 24];
        r3.push(Some(
            r#"{"m":{"a":{"only_a":1,"shared":2},"b":{"shared":3}}}"#,
        ));
        assert_exact_parity("R2_B1c_forced_map_record_field_order", &r3, &icfg, &ncfg);
    }

    // Non-required scalar field seeing late explicit null turns the parent Record into a Map
    {
        let mut rows: Vec<Option<&str>> = Vec::with_capacity(64);
        rows.push(Some(r#"{"a":{"x":1},"b":{"x":2}}"#));
        rows.push(Some(r#"{"a":{"x":null},"b":{}}"#));
        for _ in 2..16 {
            rows.push(Some(r#"{"a":{},"b":{"x":2}}"#));
        }
        rows.push(Some(r#"{"a":{"x":1},"b":{"x":null}}"#));
        for _ in 17..64 {
            rows.push(Some(r#"{"a":{"x":1},"b":{"x":2}}"#));
        }
        let icfg = SchemaInferenceConfig {
            map_threshold: 2,
            unify_maps: false,
            wrap_root: Some("w".into()),
            ..Default::default()
        };
        let ncfg = NormaliseConfig {
            wrap_root: Some("w".into()),
            ..Default::default()
        };
        assert_exact_parity(
            "R2_B2_non_required_scalar_late_null_equalizes_map",
            &rows,
            &icfg,
            &ncfg,
        );
    }

    // Forced map ingested as DynNode::Struct (rows < 24, late field, array+null, unify_maps=true)
    {
        let mut icfg = SchemaInferenceConfig {
            map_threshold: 20,
            ..Default::default()
        };
        icfg.force_field_types.insert("m".into(), "map".into());
        let ncfg = NormaliseConfig::default();

        // (1a) rows.len() = 16 (< 24 probe threshold): Int + Float in separate rows -> Map<float>
        let mut r1a: Vec<Option<&str>> = vec![Some(r#"{"m":{"a":1}}"#); 8];
        r1a.extend(std::iter::repeat_n(Some(r#"{"m":{"b":1.5}}"#), 8));
        assert_exact_parity("R3_B1_forced_map_16rows_int_float", &r1a, &icfg, &ncfg);

        // (1a-late) m first appears after 8-row probe -> Map<float>
        let mut r1a_late: Vec<Option<&str>> = vec![Some(r#"{"id":1}"#); 10];
        r1a_late.extend(std::iter::repeat_n(Some(r#"{"id":2,"m":{"a":1}}"#), 10));
        r1a_late.extend(std::iter::repeat_n(Some(r#"{"id":3,"m":{"b":1.5}}"#), 10));
        assert_exact_parity(
            "R3_B1_forced_map_late_field_int_float",
            &r1a_late,
            &icfg,
            &ncfg,
        );

        // (1b) Array + Null across rows -> Map<[Array<int>, "null"]> (NullSecond)
        let mut r1b: Vec<Option<&str>> = vec![Some(r#"{"m":{"a":[1]}}"#); 15];
        r1b.extend(std::iter::repeat_n(Some(r#"{"m":{"b":null}}"#), 15));
        assert_exact_parity("R3_B1_forced_map_array_and_null", &r1b, &icfg, &ncfg);

        // (1c) unify_maps = true with Record values -> field order ["x", "y"]
        let mut icfg_u = icfg.clone();
        icfg_u.unify_maps = true;
        let mut r1c: Vec<Option<&str>> = vec![Some(r#"{"m":{"a":{"x":1,"y":2}}}"#); 15];
        r1c.extend(std::iter::repeat_n(Some(r#"{"m":{"b":{"y":3}}}"#), 15));
        assert_exact_parity("R3_B1_forced_map_unify_record_order", &r1c, &icfg_u, &ncfg);
    }

    // Forced map seeing late explicit null (49 rows)
    {
        let mut icfg = SchemaInferenceConfig {
            map_threshold: 20,
            ..Default::default()
        };
        icfg.force_field_types.insert("m".into(), "map".into());
        let mut rows: Vec<Option<&str>> = vec![Some(r#"{"m":{"a":1,"b":2}}"#); 48];
        rows.push(Some(r#"{"m":null}"#));
        assert_exact_parity(
            "R3_B2a_forced_map_late_null",
            &rows,
            &icfg,
            &NormaliseConfig::default(),
        );
    }

    // Unforced Map with non-strict prefix values receiving narrower/heterogeneous late key (49 rows)
    {
        let icfg = SchemaInferenceConfig {
            map_threshold: 2,
            unify_maps: false,
            ..Default::default()
        };
        let ncfg = NormaliseConfig::default();

        // (3a) Map<Record> with optional field y
        let mut r3a: Vec<Option<&str>> = Vec::with_capacity(49);
        r3a.push(Some(r#"{"m":{"a":{"x":1,"y":2},"b":{"x":3,"y":4}}}"#));
        r3a.extend(std::iter::repeat_n(
            Some(r#"{"m":{"a":{"x":1},"b":{"x":3}}}"#),
            47,
        ));
        r3a.push(Some(r#"{"m":{"a":{"x":1},"b":{"x":3},"c":{"x":5,"y":6}}}"#));
        assert_exact_parity("R3_B2b_map_optional_record_late_key", &r3a, &icfg, &ncfg);

        // (3b) Map<Record> with nullable scalar field x
        let mut r3b: Vec<Option<&str>> = Vec::with_capacity(49);
        r3b.push(Some(r#"{"m":{"a":{"x":1},"b":{"x":2}}}"#));
        r3b.extend(std::iter::repeat_n(
            Some(r#"{"m":{"a":{"x":null},"b":{"x":null}}}"#),
            47,
        ));
        r3b.push(Some(r#"{"m":{"a":{"x":1},"b":{"x":2},"c":{"x":3}}}"#));
        assert_exact_parity(
            "R3_B2b_map_nullable_scalar_record_late_key",
            &r3b,
            &icfg,
            &ncfg,
        );

        // (3c) Map<Array<Int>> receiving [] on new key
        let mut r3c: Vec<Option<&str>> = vec![Some(r#"{"m":{"a":[1],"b":[2]}}"#); 48];
        r3c.push(Some(r#"{"m":{"a":[1],"b":[2],"c":[]}}"#));
        assert_exact_parity("R3_B2b_map_array_empty_late_key", &r3c, &icfg, &ncfg);

        // (3d) Map<nullable Record> receiving non-null Record on new key
        let mut r3d: Vec<Option<&str>> = Vec::with_capacity(49);
        r3d.push(Some(r#"{"m":{"a":{"x":1},"b":{"x":2}}}"#));
        r3d.extend(std::iter::repeat_n(
            Some(r#"{"m":{"a":null,"b":null}}"#),
            47,
        ));
        r3d.push(Some(r#"{"m":{"a":{"x":1},"b":{"x":2},"c":{"x":3}}}"#));
        assert_exact_parity("R3_B2b_map_nullable_container_late_key", &r3d, &icfg, &ncfg);
    }

    // Literal -0 inside Map<Float> (49 rows)
    {
        let icfg = SchemaInferenceConfig {
            map_threshold: 2,
            unify_maps: false,
            ..Default::default()
        };
        let mut rows: Vec<Option<&str>> = vec![Some(r#"{"m":{"a":1.5,"b":2.5}}"#); 48];
        rows.push(Some(r#"{"m":{"a":1.5,"b":2.5,"c":-0}}"#));
        assert_exact_parity(
            "R3_B2c_neg_zero_in_float_map",
            &rows,
            &icfg,
            &NormaliseConfig::default(),
        );
    }

    // Forced map ingested as DynNode::Struct with every key widening Int+Float -> Float
    {
        let mut icfg = SchemaInferenceConfig {
            map_threshold: 20,
            ..Default::default()
        };
        icfg.force_field_types.insert("m".into(), "map".into());
        let ncfg = NormaliseConfig::default();

        // Variant A (len = 16 < 24 probe threshold): symmetric Int+Float across rows
        let mut ra: Vec<Option<&str>> = vec![Some(r#"{"m":{"a":1,"b":1.5}}"#); 8];
        ra.extend(std::iter::repeat_n(Some(r#"{"m":{"a":1.5,"b":1}}"#), 8));
        assert_exact_parity("R4_B1_variant_a_16rows", &ra, &icfg, &ncfg);

        // Variant B (len = 30 >= 24, late field after 8-row probe)
        let mut rb: Vec<Option<&str>> = vec![Some(r#"{"id":1}"#); 10];
        rb.extend(std::iter::repeat_n(
            Some(r#"{"id":2,"m":{"a":1,"b":1.5}}"#),
            10,
        ));
        rb.extend(std::iter::repeat_n(
            Some(r#"{"id":3,"m":{"a":1.5,"b":1}}"#),
            10,
        ));
        assert_exact_parity("R4_B1_variant_b_late_field", &rb, &icfg, &ncfg);

        // Variant C (len = 30 >= 24, empty-object probe -> NO_HINT)
        let mut rc: Vec<Option<&str>> = vec![Some(r#"{"m":{}}"#); 8];
        rc.extend(std::iter::repeat_n(Some(r#"{"m":{"a":1,"b":1.5}}"#), 11));
        rc.extend(std::iter::repeat_n(Some(r#"{"m":{"a":1.5,"b":1}}"#), 11));
        assert_exact_parity("R4_B1_variant_c_empty_probe", &rc, &icfg, &ncfg);

        // Asymmetric 2-row variant (Map<string> + Map<float> union)
        let rd: Vec<Option<&str>> =
            vec![Some(r#"{"m":{"a":1,"b":1.5}}"#), Some(r#"{"m":{"a":1.5}}"#)];
        assert_exact_parity("R4_B1_asymmetric_2rows", &rd, &icfg, &ncfg);
    }
}

#[test]
fn giant_row_scout_parity() {
    use std::fmt::Write as _;
    let icfg = SchemaInferenceConfig {
        schema_uri: None,
        ..Default::default()
    };
    let ncfg = NormaliseConfig::default();

    // Build a > 32 KB homogeneous row and a > 32 KB scalar-promoted `{object, string}` row.
    let mut homog_row = String::with_capacity(50_000);
    homog_row.push_str(r#"{"id":1,"items":["#);
    for i in 0..1200 {
        if i > 0 {
            homog_row.push(',');
        }
        let _ = write!(homog_row, r#"{{"k":{i},"s":"val_{i:04}","ok":true}}"#);
    }
    homog_row.push_str("]}");
    assert!(homog_row.len() >= 32 * 1024);

    let mut promoted_row = String::with_capacity(50_000);
    promoted_row.push_str(r#"{"id":1,"items":["#);
    for i in 0..1100 {
        if i > 0 {
            promoted_row.push(',');
        }
        if i == 800 {
            promoted_row.push_str(r#"{"lbl":"plain_string"}"#);
        } else {
            let _ = write!(
                promoted_row,
                r#"{{"lbl":{{"en":"v{i:04}","fr":"f{i:04}"}}}}"#
            );
        }
    }
    promoted_row.push_str("]}");
    assert!(promoted_row.len() >= 32 * 1024);

    // 1. Giant homogeneous with leading None rows (tests scout_b > 0 & Block-0 retention!)
    let mut rows_homog: Vec<Option<&str>> = vec![None, None];
    rows_homog.extend(std::iter::repeat_n(Some(homog_row.as_str()), 10));
    let once = assert_exact_parity(
        "p2_target_a_giant_homog_leading_none",
        &rows_homog,
        &icfg,
        &ncfg,
    );
    assert!(once);

    // 2. Giant scalar-promoted `{object, string}` with leading None rows (tests scout bail!)
    let mut rows_prom: Vec<Option<&str>> = vec![None];
    rows_prom.extend(std::iter::repeat_n(Some(promoted_row.as_str()), 8));
    assert_exact_parity("p2_target_a_giant_promoted_union", &rows_prom, &icfg, &ncfg);

    // 3. Giant homogeneous row followed by a LATE mixed-union row (scout succeeds, sibling bails!)
    let mut rows_late: Vec<Option<&str>> = vec![Some(homog_row.as_str()); 8];
    rows_late.push(Some(promoted_row.as_str()));
    assert_exact_parity("p2_target_a_giant_late_union", &rows_late, &icfg, &ncfg);
}

#[test]
fn wide_and_probe_parity() {
    use std::fmt::Write as _;
    let icfg_wide = SchemaInferenceConfig {
        schema_uri: None,
        map_threshold: 500,
        ..Default::default()
    };
    let ncfg = NormaliseConfig::default();

    // 1. Wide 150-field schema with cross-block key reversal + 30 late post-probe drift fields
    {
        let mut owned: Vec<String> = Vec::with_capacity(120);
        for i in 0..120usize {
            let mut s = String::with_capacity(2048);
            s.push('{');
            if i < 60 {
                for f in 0..150 {
                    if f > 0 {
                        s.push(',');
                    }
                    let _ = write!(s, "\"k{f}\":{}", i + f);
                }
            } else {
                // Reversed key order in second half + 30 brand-new late fields after row 90
                for f in (0..150).rev() {
                    if f < 149 {
                        s.push(',');
                    }
                    let _ = write!(s, "\"k{f}\":{}", i + f);
                }
                if i >= 90 {
                    for d in 0..30 {
                        let _ = write!(s, ",\"late_{d}\":\"v{d}\"");
                    }
                }
            }
            s.push('}');
            owned.push(s);
        }
        let refs: Vec<Option<&str>> = owned.iter().map(|s| Some(s.as_str())).collect();
        let once = assert_exact_parity(
            "p2_target_b_wide_150_perm_and_late_drift",
            &refs,
            &icfg_wide,
            &ncfg,
        );
        assert!(once);
    }

    // 2. Block-0 prefix kept (`probe_end <= batch_rows`), then Block-0 tail hits dup key
    {
        let mut owned: Vec<String> = (0..128)
            .map(|i| format!(r#"{{"a":{i},"b":"v{i}"}}"#))
            .collect();
        owned[10] = r#"{"a":10,"b":"x","b":"y"}"#.to_string(); // inside Block 0 AFTER 8-row probe!
        let refs: Vec<Option<&str>> = owned.iter().map(|s| Some(s.as_str())).collect();
        let icfg = SchemaInferenceConfig {
            schema_uri: None,
            ..Default::default()
        };
        assert_exact_parity("p2_target_b_block0_tail_dup_key", &refs, &icfg, &ncfg);
    }

    // 3. Multi-byte UTF-8 keys, escaped keys, and empty key "" in KeyTable (> 8 keys to exercise hash index)
    {
        let mut owned: Vec<String> = Vec::with_capacity(48);
        for i in 0..48 {
            owned.push(format!(
                r#"{{"":{i},"日本語":"v{i}","αβγ":{},"é\nç":true,"k4":{i},"k5":{i},"k6":{i},"k7":{i},"k8":{i},"k9":{i},"🚀":"ok"}}"#,
                i as f64 + 0.5
            ));
        }
        let refs: Vec<Option<&str>> = owned.iter().map(|s| Some(s.as_str())).collect();
        let icfg = SchemaInferenceConfig {
            schema_uri: None,
            ..Default::default()
        };
        let once = assert_exact_parity("p2_target_b_utf8_and_empty_keys", &refs, &icfg, &ncfg);
        assert!(once);
    }

    // 4. Forced map with heterogeneous values inside first 8 probe rows (DynNode probe -> !admitted)
    {
        let mut icfg = SchemaInferenceConfig {
            schema_uri: None,
            ..Default::default()
        };
        icfg.force_field_types.insert("m".into(), "map".into());
        let rows: Vec<Option<&str>> = vec![Some(r#"{"id":1,"m":{"a":1,"b":"str"}}"#); 40];
        assert_exact_parity("p2_target_b_forced_map_probe_heterog", &rows, &icfg, &ncfg);
    }
}

#[test]
fn merges_and_thresholds_parity() {
    let ncfg = NormaliseConfig::default();

    // empty object + scalar + null across blocks (default wrap_scalars = true AND false)
    for wrap_scalars in [true, false] {
        let icfg = SchemaInferenceConfig {
            schema_uri: None,
            wrap_scalars,
            ..Default::default()
        };
        let rows: Vec<Option<&str>> = vec![
            Some(r#"{"x":{}}"#),
            Some(r#"{"x":"hi"}"#),
            Some(r#"{"x":null}"#),
        ];
        assert_exact_parity(
            if wrap_scalars {
                "P2_B1_empty_obj_str_null_wrap_true"
            } else {
                "P2_B1_empty_obj_str_null_wrap_false"
            },
            &rows,
            &icfg,
            &ncfg,
        );

        let rows2: Vec<Option<&str>> = vec![Some(r#"{"x":{}}"#), Some(r#"{"x":"hi"}"#)];
        assert_exact_parity(
            if wrap_scalars {
                "P2_B1_empty_obj_str_wrap_true"
            } else {
                "P2_B1_empty_obj_str_wrap_false"
            },
            &rows2,
            &icfg,
            &ncfg,
        );

        // P2-R2-B1: single stripped 1-key `{"type": "object"}` branch beside a non-scalar
        // `array` branch must move to the end of `anyOf` (matching SchemaNode::to_dag).
        let rows3: Vec<Option<&str>> = vec![Some(r#"{"x":{}}"#), Some(r#"{"x":[1]}"#)];
        assert_exact_parity(
            if wrap_scalars {
                "P2_R2_B1_empty_obj_arr_wrap_true"
            } else {
                "P2_R2_B1_empty_obj_arr_wrap_false"
            },
            &rows3,
            &icfg,
            &ncfg,
        );

        let rows4: Vec<Option<&str>> = vec![Some(r#"{"x":{}}"#), Some(r#"{"x":[]}"#)];
        assert_exact_parity(
            if wrap_scalars {
                "P2_R2_B1_empty_obj_empty_arr_wrap_true"
            } else {
                "P2_R2_B1_empty_obj_empty_arr_wrap_false"
            },
            &rows4,
            &icfg,
            &ncfg,
        );
    }

    // all-None Fast block paired with scalar / blank / array / null Fallback block
    // must never fabricate a phantom `{"type": "object"}`!
    {
        let icfg = SchemaInferenceConfig {
            schema_uri: None,
            ..Default::default()
        };
        for (label, val) in [
            ("P2_B2a_none_and_int", "42"),
            ("P2_B2b_none_and_string", "\"hello\""),
            ("P2_B2c_none_and_bool", "true"),
        ] {
            let mut rows: Vec<Option<&str>> = vec![None; 16];
            rows.extend(std::iter::repeat_n(Some(val), 16));
            assert!(
                infer_then_normalise(&rows, &icfg, &ncfg).is_err(),
                "[{label}] the root is not a record"
            );
            assert_agrees(label, &rows, &icfg, &ncfg);
        }

        // With wrap_root = Some("w"), all non-object root values (incl. null) are valid records
        let icfg_wrap = SchemaInferenceConfig {
            schema_uri: None,
            wrap_root: Some("w".into()),
            ..Default::default()
        };
        let ncfg_wrap = NormaliseConfig {
            wrap_root: Some("w".into()),
            ..Default::default()
        };
        for (label, val) in [
            ("P2_B2d_wrap_none_and_int", "42"),
            ("P2_B2e_wrap_none_and_string", "\"hello\""),
            ("P2_B2f_wrap_none_and_bool", "true"),
            ("P2_B2g_wrap_none_and_array", "[1, 2]"),
            ("P2_B2h_wrap_none_and_null", "null"),
        ] {
            let mut rows: Vec<Option<&str>> = vec![None; 16];
            rows.extend(std::iter::repeat_n(Some(val), 16));
            assert_exact_parity(label, &rows, &icfg_wrap, &ncfg_wrap);
        }

        // All-None Fast block + blank-string Fallback block + object Fast block
        let mut rows_mixed: Vec<Option<&str>> = vec![None; 16];
        rows_mixed.extend(std::iter::repeat_n(Some(""), 8));
        rows_mixed.extend(std::iter::repeat_n(Some(r#"{"x":1}"#), 8));
        assert_exact_parity("P2_B2i_none_blank_and_object", &rows_mixed, &icfg, &ncfg);

        // All-None Fast block followed by normal object Fast block (merges DynSchema::Empty cleanly)
        let mut rows_obj: Vec<Option<&str>> = vec![None; 16];
        rows_obj.extend(std::iter::repeat_n(Some(r#"{"x":1}"#), 16));
        assert_exact_parity("P2_B2j_none_and_object", &rows_obj, &icfg, &ncfg);
    }

    // With map_threshold == 0 every object may be a map, so none is read once
    {
        let icfg = SchemaInferenceConfig {
            schema_uri: None,
            map_threshold: 0,
            ..Default::default()
        };
        let owned: Vec<String> = (0..64)
            .map(|i| format!(r#"{{"id":{i},"m":{{"k{i}":{}}}}}"#, i % 10))
            .collect();
        let refs: Vec<Option<&str>> = owned.iter().map(|s| Some(s.as_str())).collect();
        assert!(!assert_exact_parity(
            "P2_B3_map_threshold_zero",
            &refs,
            &icfg,
            &ncfg
        ));
    }
}

/// Text at the edges of what is JSON, and of what each reader takes a number or string for.
const TOKENS: &[&str] = &[
    "0",
    "-0",
    "-0.0",
    "01",
    "1.",
    ".5",
    "1e5",
    "1E+2",
    "1e-400",
    "1e400",
    "-1e999",
    "+1",
    "NaN",
    "9223372036854775807",
    "9223372036854775808",
    "-9223372036854775808",
    "-9223372036854775809",
    "18446744073709551616",
    "123456789012345678901234567890",
    "9007199254740993",
    "9007199254740993.0",
    "0.1",
    "1.7976931348623157e308",
    "4.9e-324",
    "2.2250738585072011e-308",
    "tru",
    "null",
    "nul",
    "true",
    "false",
    "[]",
    "{}",
    "[1,]",
    "[,1]",
    "[1 2]",
    "{\"a\":1,}",
    "{\"a\"}",
    "{a:1}",
    "[null]",
    "[[],[1]]",
    "[1,2.5]",
    "[1,\"a\"]",
    "{\"x\":1,\"x\":2}",
    "{\"x\":1,\"\\u0078\":2}",
    "\"}\"",
    "\"{\"",
    "\"a\\\"}{\\\\\"",
    "\"\"",
    "\"\\u0000\"",
    "\"\\ud83d\\ude00\"",
    "\"\\ud83d\"",
    "\"\\ude00\"",
    "\"\\ud83dx\"",
    "\"\\x41\"",
    "\"\\u12\"",
    "\"\t\"",
    "\"\n\"",
    "\"\u{7f}\"",
    "\"\u{e9}\u{1f600}\"",
    "\"\u{2028}\"",
    "\"open",
    "'a'",
    "1 1",
    "// c",
    "\u{feff}1",
    "\u{a0}1",
    "\u{c}1",
    " 1 ",
    "\r\n1",
    "",
];

#[test]
fn edge_tokens_agree() {
    let configs = [
        (None, None),
        (Some(b'\n'), None),
        (None, Some("w".to_string())),
        (Some(b'\n'), Some("w".to_string())),
    ];
    let mut read_once = 0;
    for (delimiter, wrap_root) in configs {
        let icfg = SchemaInferenceConfig {
            delimiter,
            wrap_root: wrap_root.clone(),
            schema_uri: None,
            ..Default::default()
        };
        let ncfg = NormaliseConfig {
            wrap_root,
            ..Default::default()
        };
        for token in TOKENS {
            for row in [
                format!("{{\"a\":{token}}}"),
                format!("{{\"a\":[{token}],\"b\":{{\"c\":{token}}}}}"),
                format!("{{\"a\":1}}{token}"),
                format!("{token}{{\"a\":1}}"),
                format!("{{{token}:1}}"),
                token.to_string(),
            ] {
                // The odd row out first, in the middle and last, among few and many others
                for (before, after) in [(0, 0), (0, 40), (20, 20), (40, 0), (3, 3)] {
                    let same = r#"{"a":1,"b":{"c":2}}"#;
                    let mut rows = vec![Some(same); before];
                    rows.push(Some(row.as_str()));
                    rows.extend(vec![Some(same); after]);
                    let label = format!("{row:?} after {before} before {after} {delimiter:?}");
                    read_once += usize::from(assert_agrees(&label, &rows, &icfg, &ncfg));
                }
            }
        }
    }
    assert!(read_once > 800, "{read_once}");
}

fn gen_json(rng: &mut Rng, depth: u8, out: &mut String) {
    match rng.below(if depth > 3 { 7 } else { 11 }) {
        0..=5 => out.push_str(TOKENS[rng.below(TOKENS.len() as u64) as usize]),
        6 => {
            let _ = write!(out, "{}", rng.below(50));
        }
        7 | 8 => {
            out.push('[');
            for i in 0..rng.below(4) {
                if i > 0 {
                    out.push(',');
                }
                gen_json(rng, depth + 1, out);
            }
            out.push(']');
        }
        _ => gen_object(rng, depth + 1, out),
    }
}

fn gen_object(rng: &mut Rng, depth: u8, out: &mut String) {
    const KEYS: &[&str] = &[
        "a", "b", "c", "a-", "a_", "", "}", "\\u0061", "\u{e9}", "k\\n",
    ];
    out.push('{');
    for i in 0..rng.below(5) {
        if i > 0 {
            out.push(',');
        }
        let _ = write!(out, "\"{}\":", KEYS[rng.below(KEYS.len() as u64) as usize]);
        gen_json(rng, depth, out);
    }
    out.push('}');
}

/// Random nested rows, most columns keeping a type and some not, under random options and
/// numbers of threads.
#[test]
fn random_rows_agree() {
    let cases = if cfg!(debug_assertions) {
        3_000
    } else {
        60_000
    };
    let mut rng = Rng(0x0dd_ba11_dead_beef);
    let pools: Vec<rayon::ThreadPool> = [1, 2, 8]
        .iter()
        .map(|&n| {
            rayon::ThreadPoolBuilder::new()
                .num_threads(n)
                .build()
                .unwrap()
        })
        .collect();
    let mut read_once = 0;
    for case in 0..cases {
        // A few distinct rows, repeated, so that most columns settle on a schema
        let distinct: Vec<String> = (0..1 + rng.below(5))
            .map(|_| {
                let mut row = String::new();
                gen_object(&mut rng, 0, &mut row);
                row
            })
            .filter(|row| rng_keep(row))
            .collect();
        if distinct.is_empty() {
            continue;
        }
        let rows: Vec<Option<&str>> = (0..1 + rng.below(70))
            .map(|_| {
                (rng.below(12) > 0)
                    .then(|| distinct[rng.below(distinct.len() as u64) as usize].as_str())
            })
            .collect();
        let wrap_root = (rng.below(4) == 0).then(|| "w".to_string());
        let mut icfg = SchemaInferenceConfig {
            schema_uri: None,
            delimiter: (rng.below(2) == 0).then_some(b'\n'),
            map_threshold: [0, 1, 2, 3, 20][rng.below(5) as usize],
            map_max_required_keys: [None, Some(0), Some(1)][rng.below(3) as usize],
            unify_maps: rng.below(2) == 0,
            wrap_scalars: rng.below(2) == 0,
            no_root_map: rng.below(3) > 0,
            wrap_root: wrap_root.clone(),
            ..Default::default()
        };
        if rng.below(4) == 0 {
            let to = ["map", "record"][rng.below(2) as usize];
            icfg.force_field_types.insert("a".into(), to.into());
        }
        if rng.below(6) == 0 {
            icfg.no_unify.insert("b".into());
        }
        if rng.below(6) == 0 {
            let to = ["map", "record"][rng.below(2) as usize];
            icfg.force_parent_field_types.insert("c".into(), to.into());
        }
        let ncfg = NormaliseConfig {
            empty_as_null: rng.below(2) == 0,
            map_encoding: [MapEncoding::Mapping, MapEncoding::KeyValueEntries]
                [rng.below(2) as usize],
            wrap_root,
            ..Default::default()
        };
        let label = format!("case {case}: {rows:?} {icfg:?} {ncfg:?}");
        let pool = &pools[rng.below(3) as usize];
        read_once += usize::from(pool.install(|| assert_agrees(&label, &rows, &icfg, &ncfg)));
    }
    assert!(read_once > cases / 10, "{read_once} of {cases}");
}

/// Most rows that are not JSON are left out, or few cases would get past them.
fn rng_keep(row: &str) -> bool {
    serde_json::from_str::<Value>(row).is_ok() || row.len().is_multiple_of(16)
}

/// `n` rows, the i-th from `row(i)`.
fn rows_of(n: usize, row: impl Fn(usize) -> String) -> Vec<String> {
    (0..n).map(row).collect()
}

/// `assert_exact_parity` on 1, 4 and 8 threads: the batches, and so what each holds, differ.
fn assert_parity_on_threads(label: &str, rows: &[String], icfg: &SchemaInferenceConfig) {
    let refs: Vec<Option<&str>> = rows.iter().map(|s| Some(s.as_str())).collect();
    for threads in [1, 4, 8] {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        let label = format!("{label}, {threads} threads");
        pool.install(|| assert_exact_parity(&label, &refs, icfg, &Default::default()));
    }
}

/// Two fields alike that first appear in batches read apart from the rest, for a union, a
/// list both null and empty, or a repeated key there. Their values were lost: the columns of
/// the second were taken for the first's, which held none.
#[test]
fn like_fields_first_seen_beside_a_batch_given_up_keep_their_values() {
    let user = r#"{"id":1,"first":"a","last":"b"}"#;
    let late = |from: usize, i: usize| if i < from { r#"{"id":1}"# } else { user };
    let rows = rows_of(1000, |i| {
        let q = if i >= 900 && i % 2 == 1 { "\"x\"" } else { "1" };
        format!(r#"{{"id":{i},"user":{},"q":{q}}}"#, late(900, i))
    });
    assert_parity_on_threads("beside a union", &rows, &Default::default());
    let rows = rows_of(10_000, |i| {
        let q = match (i < 5000, i % 2) {
            (true, _) => "[1]",
            (_, 0) => "[]",
            _ => "null",
        };
        format!(r#"{{"id":{i},"user":{},"q":{q}}}"#, late(5000, i))
    });
    assert_parity_on_threads(
        "beside a null and an empty list",
        &rows,
        &Default::default(),
    );
    let rows = rows_of(1000, |i| {
        let again = if i == 950 { r#","id":2"# } else { "" };
        format!(r#"{{"id":{i},"user":{}{again}}}"#, late(900, i))
    });
    assert_parity_on_threads("beside a repeated key", &rows, &Default::default());
}

/// A field missing from an object that is empty in a batch given up was written as always
/// there.
#[test]
fn a_field_missing_from_an_empty_object_beside_a_union_is_optional() {
    let rows = [
        r#"{"q":1}"#,
        r#"{"q":"x"}"#,
        r#"{"p":{},"q":1}"#,
        r#"{"q":"x"}"#,
        r#"{"p":{"m":1},"q":1}"#,
    ]
    .map(String::from);
    assert_parity_on_threads("an empty object", &rows, &Default::default());
}

/// Maps within an object of as many keys are a record of maps. They were read as a map of
/// maps, each inner map being known for one before the outer object was judged.
#[test]
fn maps_within_an_object_of_as_many_keys_stay_a_record_of_maps() {
    let rows = rows_of(40, |i| {
        let inner = |a: usize| {
            let pairs: Vec<String> = (0..22).map(|b| format!(r#""w{a}_{b}":{b}"#)).collect();
            format!(r#""k{a}":{{{}}}"#, pairs.join(","))
        };
        let outer: Vec<String> = (0..22).map(inner).collect();
        format!(r#"{{"id":{i},"x":{{{}}}}}"#, outer.join(","))
    });
    assert_parity_on_threads("in every row", &rows, &Default::default());
    // Where the object is wide enough only over all the rows
    let rows = rows_of(400, |i| {
        let k = i / 16;
        let pairs: Vec<String> = (0..25).map(|b| format!(r#""w{k}_{b}":{b}"#)).collect();
        format!(r#"{{"id":{i},"x":{{"k{k}":{{{}}}}}}}"#, pairs.join(","))
    });
    assert_parity_on_threads("over all the rows", &rows, &Default::default());
}

/// Keys never seen twice, past the limit on padding (`one_pass_memory.rs` has the memory).
#[test]
fn ever_new_keys_agree() {
    let rows = rows_of(6000, |i| {
        format!(r#"{{"id":{i},"items":{{"a{i}":[{i}],"b{i}":[1,2]}}}}"#)
    });
    assert_parity_on_threads("ever new keys", &rows, &Default::default());
}

/// A field forced to be a map by the name of a schema keyword is not that keyword: every other
/// map became a map of maps, its values each in a record of one field.
#[test]
fn a_forced_field_named_as_a_schema_keyword_leaves_other_maps_alone() {
    let rows = rows_of(40, |i| {
        let pairs: Vec<String> = (0..3)
            .map(|j| format!(r#""k{}":{j}"#, (i * 7 + j) % 60))
            .collect();
        format!(r#"{{"id":{i},"m":{{{}}}}}"#, pairs.join(","))
    });
    for name in [
        "additionalProperties",
        "properties",
        "items",
        "type",
        "anyOf",
    ] {
        for forced in ["map", "record"] {
            let icfg = SchemaInferenceConfig {
                force_field_types: [(name.to_string(), forced.to_string())].into(),
                ..Default::default()
            };
            assert_parity_on_threads(&format!("{name} forced to {forced}"), &rows, &icfg);
        }
    }
}

/// Values of a map unified from records whose fields are null in some rows, for each type a
/// field may have: how inference writes a nullable type decides what unifies.
#[test]
fn nullable_fields_of_unified_maps_agree() {
    for (one, other) in [
        ("7", "8"),
        ("true", "false"),
        ("1.5", "2.5"),
        (r#""x""#, r#""y""#),
    ] {
        let rows = rows_of(200, |i| {
            let entries: Vec<String> = (0..25)
                .map(|j| {
                    let value = match (i, j) {
                        (150, 0) => r#"{"c":null}"#.to_string(),
                        (160, 1) => format!(r#"{{"c":[null],"b":{other}}}"#),
                        (5, 3) => r#"{"c":[]}"#.to_string(),
                        _ => format!(r#"{{"c":[{one},null]}}"#),
                    };
                    format!(r#""m{j}":{value}"#)
                })
                .collect();
            format!(r#"{{"id":{i},"a":{{{}}}}}"#, entries.join(","))
        });
        let icfg = SchemaInferenceConfig {
            unify_maps: true,
            ..Default::default()
        };
        assert_parity_on_threads(&format!("nullable {one}"), &rows, &icfg);
        // The map first seen after some rows without it
        let late: Vec<String> = (0..8)
            .map(|i| format!(r#"{{"id":{i}}}"#))
            .chain(rows)
            .collect();
        assert_parity_on_threads(&format!("late, nullable {one}"), &late, &icfg);
    }
}

/// What a column holds, for `drifting_rows_agree`.
#[derive(Clone, Debug)]
enum Shape {
    Int,
    Float,
    Text,
    Bool,
    Null,
    Either(Vec<Shape>),
    List(Box<Shape>),
    /// Each field's name, its shape, and in how many of ten objects it is
    Record(Vec<(String, Shape, u64)>),
    /// Values under keys drawn from the number given
    Map(Box<Shape>, u64),
    EmptyObject,
    EmptyList,
}

impl Shape {
    fn any(rng: &mut Rng, depth: u8) -> Self {
        match rng.below(if depth > 3 { 8 } else { 20 }) {
            0..=2 => Shape::Int,
            3 => Shape::Float,
            4..=6 => Shape::Text,
            7 => Shape::Bool,
            8..=10 => Shape::List(Box::new(Shape::any(rng, depth + 1))),
            11..=13 => Shape::record(rng, depth + 1),
            14..=17 => Shape::Map(Box::new(Shape::any(rng, depth + 1)), 1 + rng.below(30)),
            18 => Shape::EmptyObject,
            _ => Shape::EmptyList,
        }
    }

    fn record(rng: &mut Rng, depth: u8) -> Self {
        let mut fields: Vec<(String, Shape, u64)> = Vec::new();
        for _ in 0..rng.below(7) {
            fields.push(Shape::field(rng, depth));
        }
        fields.sort_by(|a, b| a.0.cmp(&b.0));
        fields.dedup_by(|a, b| a.0 == b.0);
        Shape::Record(fields)
    }

    fn field(rng: &mut Rng, depth: u8) -> (String, Shape, u64) {
        let name = format!("f{}", rng.below(12));
        let share = [10, 10, 5, 1][rng.below(4) as usize];
        (name, Shape::any(rng, depth), share)
    }

    /// The shape, changed somewhere.
    fn drifted(&self, rng: &mut Rng, depth: u8) -> Self {
        match self {
            Shape::Record(fields) => {
                let mut fields = fields.clone();
                let at = rng.below(fields.len().max(1) as u64) as usize;
                match rng.below(5) {
                    // Two at once, since what goes wrong with like fields takes two
                    0 | 1 => {
                        for _ in 0..2 {
                            let field = Shape::field(rng, depth);
                            if fields.iter().all(|f| f.0 != field.0) {
                                fields.push(field);
                            }
                        }
                    }
                    2 if !fields.is_empty() => {
                        fields.remove(at);
                    }
                    _ if !fields.is_empty() => fields[at].1 = fields[at].1.drifted(rng, depth + 1),
                    _ => {}
                }
                Shape::Record(fields)
            }
            Shape::List(items) => match rng.below(4) {
                0 => Shape::EmptyList,
                _ => Shape::List(Box::new(items.drifted(rng, depth + 1))),
            },
            Shape::Map(values, keys) => match rng.below(3) {
                0 => Shape::Map(values.clone(), keys + 1 + rng.below(40)),
                1 => Shape::EmptyObject,
                _ => Shape::Map(Box::new(values.drifted(rng, depth + 1)), *keys),
            },
            Shape::Int => match rng.below(4) {
                0 | 1 => Shape::Float,
                2 => Shape::Null,
                _ => Shape::Either(vec![Shape::Int, Shape::Text]),
            },
            Shape::Float => Shape::Int,
            Shape::Text => match rng.below(3) {
                0 => Shape::Either(vec![Shape::Text, Shape::Bool]),
                _ => Shape::Null,
            },
            _ => Shape::any(rng, depth + 1),
        }
    }

    /// Write one value. `nulls`: one in how many is null, or 0 for none.
    fn write(&self, rng: &mut Rng, nulls: u64, out: &mut String) {
        let comma = |out: &mut String, first: &mut bool| {
            if !std::mem::take(first) {
                out.push(',');
            }
        };
        match self {
            Shape::Int => {
                let _ = write!(out, "{}", rng.below(2000) as i64 - 1000);
            }
            Shape::Float => {
                let _ = write!(out, "{}.{}", rng.below(100), rng.below(100));
            }
            Shape::Text => {
                let text = ["", "x", "{}[],:", "\\\"", "\\u00e9", "1"];
                let _ = write!(out, "\"{}\"", text[rng.below(6) as usize]);
            }
            Shape::Bool => out.push_str(["true", "false"][rng.below(2) as usize]),
            Shape::Null => out.push_str("null"),
            Shape::EmptyObject => out.push_str("{}"),
            Shape::EmptyList => out.push_str("[]"),
            Shape::Either(shapes) => {
                shapes[rng.below(shapes.len() as u64) as usize].write_or_null(rng, nulls, out)
            }
            Shape::List(items) => {
                out.push('[');
                let mut first = true;
                for _ in 0..rng.below(4) {
                    comma(out, &mut first);
                    items.write_or_null(rng, nulls, out);
                }
                out.push(']');
            }
            Shape::Record(fields) => {
                out.push('{');
                let mut first = true;
                for (name, shape, share) in fields {
                    if rng.below(10) < *share {
                        comma(out, &mut first);
                        let _ = write!(out, "\"{name}\":");
                        shape.write_or_null(rng, nulls, out);
                    }
                }
                out.push('}');
            }
            Shape::Map(values, keys) => {
                out.push('{');
                let mut first = true;
                for key in 0..*keys {
                    if rng.below(1 + keys / 4) == 0 {
                        comma(out, &mut first);
                        let _ = write!(out, "\"m{key}\":");
                        values.write_or_null(rng, nulls, out);
                    }
                }
                out.push('}');
            }
        }
    }

    fn write_or_null(&self, rng: &mut Rng, nulls: u64, out: &mut String) {
        if nulls > 0 && rng.below(nulls) == 0 {
            out.push_str("null");
        } else {
            self.write(rng, nulls, out);
        }
    }
}

/// Rows of a random shape that changes a few times on the way, under random options.
#[test]
fn drifting_rows_agree() {
    let cases = if cfg!(debug_assertions) { 150 } else { 3_000 };
    let mut rng = Rng(0x05ee_d0fd_21f7);
    let pools: Vec<rayon::ThreadPool> = [1, 2, 8]
        .iter()
        .map(|&n| {
            rayon::ThreadPoolBuilder::new()
                .num_threads(n)
                .build()
                .unwrap()
        })
        .collect();
    let mut read_once = 0;
    for case in 0..cases {
        let n = [20, 60, 200, 600][rng.below(4) as usize] + rng.below(20);
        let nulls = [0, 0, 8, 100][rng.below(4) as usize];
        let changes: Vec<u64> = (0..rng.below(4)).map(|_| rng.below(n)).collect();
        let mut shape = Shape::record(&mut rng, 0);
        let rows: Vec<String> = (0..n)
            .map(|i| {
                if changes.contains(&i) {
                    shape = shape.drifted(&mut rng, 0);
                }
                let mut row = String::new();
                shape.write(&mut rng, nulls, &mut row);
                row
            })
            .collect();
        let refs: Vec<Option<&str>> = rows.iter().map(|s| Some(s.as_str())).collect();
        let icfg = SchemaInferenceConfig {
            schema_uri: None,
            map_threshold: [1, 2, 3, 5, 10, 20, 20][rng.below(7) as usize],
            map_max_required_keys: [None, None, Some(0), Some(3)][rng.below(4) as usize],
            unify_maps: rng.below(2) == 0,
            wrap_scalars: rng.below(2) == 0,
            no_root_map: rng.below(6) > 0,
            ..Default::default()
        };
        let ncfg = NormaliseConfig {
            empty_as_null: rng.below(2) == 0,
            ..Default::default()
        };
        let label = format!("drift case {case}, {n} rows, {icfg:?}, {shape:?}");
        let pool = &pools[rng.below(3) as usize];
        read_once += usize::from(pool.install(|| assert_agrees(&label, &refs, &icfg, &ncfg)));
    }
    assert!(read_once > cases / 5, "{read_once} of {cases}");
}
