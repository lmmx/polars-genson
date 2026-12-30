#![cfg(feature = "storage-org")]
//! Comprehensive differential parity & separating-example test suite for all cross-stage
//! storage organisations (`Org 0a`, `Org 0b`, `Org 1`, `Org 2`, `Org 3`, `Org 4`).

use arrow::array::{Array, StructArray};
use genson_core::normalise::{MapEncoding, NormaliseConfig};
use genson_core::parquet::read_string_column_arrays;
use genson_core::SchemaInferenceConfig;
use genson_core::storage_org::{run_cold_pipe, ColdPipeOutput, StorageOrg};
use std::collections::HashSet;
use std::fmt::Write as _;

const ALL_ORGS: [StorageOrg; 6] = [
    StorageOrg::BaselineTape,
    StorageOrg::BaselineStream,
    StorageOrg::DirectPipeIr,
    StorageOrg::SpecInferDecode,
    StorageOrg::DynColOnePass,
    StorageOrg::SharedTape,
];

fn concat_struct(batches: &[StructArray], fields: &arrow::datatypes::Fields) -> StructArray {
    if batches.is_empty() {
        return StructArray::new_null(fields.clone(), 0);
    }
    let refs: Vec<&dyn Array> = batches.iter().map(|b| b as &dyn Array).collect();
    let arr = arrow::compute::concat(&refs).expect("concat struct batches");
    arr.as_any()
        .downcast_ref::<StructArray>()
        .expect("concat produces StructArray")
        .clone()
}

fn assert_exact_parity(
    label: &str,
    rows: &[Option<&str>],
    infer_cfg: &SchemaInferenceConfig,
    norm_cfg: &NormaliseConfig,
    prune: &HashSet<String>,
) -> Vec<ColdPipeOutput> {
    let mut outputs = Vec::with_capacity(ALL_ORGS.len());
    for org in ALL_ORGS {
        let out = run_cold_pipe(rows, infer_cfg, norm_cfg, prune, org)
            .unwrap_or_else(|e| panic!("[{label}] {} failed: {e}", org.name()));
        outputs.push(out);
    }
    let base = &outputs[0];
    let base_arr = concat_struct(&base.batches, &base.fields);
    for (idx, out) in outputs.iter().enumerate().skip(1) {
        let name = ALL_ORGS[idx].name();
        assert_eq!(
            out.avro_schema_json, base.avro_schema_json,
            "[{label}] {name} Avro schema JSON mismatch!"
        );
        assert_eq!(
            out.fields, base.fields,
            "[{label}] {name} Arrow Fields mismatch!"
        );
        let arr = concat_struct(&out.batches, &out.fields);
        assert_eq!(
            arr.to_data(),
            base_arr.to_data(),
            "[{label}] {name} Arrow StructArray buffer/data mismatch!"
        );
        assert_eq!(
            out.pruned, base.pruned,
            "[{label}] {name} PrunedValue list mismatch!"
        );
    }
    outputs
}

#[test]
fn separating_examples_exact_parity_all_orgs() {
    // SE-1: Per-row map key order erased by Struct columnar layout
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
        assert_exact_parity("SE-1_map_key_order_kv", &refs, &icfg, &ncfg, &HashSet::new());
        let ncfg_map = NormaliseConfig {
            map_encoding: MapEncoding::Mapping,
            ..ncfg
        };
        assert_exact_parity(
            "SE-1_map_key_order_mapping",
            &refs,
            &icfg,
            &ncfg_map,
            &HashSet::new(),
        );
    }

    // SE-2: Avro required vs Arrow nullable (omitted on very last row!)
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
        let outs = assert_exact_parity("SE-2_avro_required_last_row", &refs, &icfg, &ncfg, &HashSet::new());
        // Verify BOTH Org 2 (SpecInferDecode) and Org 3 (DynColOnePass) stayed 1-pass (0 fallbacks!)
        assert!(!outs[3].stats.spec_aborted, "Org 2 should track absent_mask without aborting");
        assert_eq!(outs[4].stats.blocks_fallback, 0, "Org 3 should stay 1-pass");
    }

    // SE-3: Non-nullable Record -> Nullable Record on last row (`r: null`)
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
        let outs = assert_exact_parity("SE-3_record_becomes_nullable", &refs, &icfg, &ncfg, &HashSet::new());
        assert!(!outs[3].stats.spec_aborted, "Org 2 should handle SE-3 without abort");
        assert_eq!(outs[4].stats.blocks_fallback, 0, "Org 3 should handle SE-3 without fallback");
    }

    // SE-4: map_max_required_keys threshold flip on last row!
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
        let outs = assert_exact_parity("SE-4_max_req_threshold_flip", &refs, &icfg, &ncfg, &HashSet::new());
        assert!(outs[3].stats.spec_aborted, "Org 2 MUST abort on SE-4 threshold flip");
    }

    // SE-5: Duplicate key in JSON object
    {
        let icfg = SchemaInferenceConfig {
            schema_uri: None,
            ..Default::default()
        };
        let ncfg = NormaliseConfig::default();
        let mut rows: Vec<String> = (0..63).map(|i| format!(r#"{{"a":{i}}}"#)).collect();
        rows.push(r#"{"a":1,"a":"x"}"#.to_string());
        let refs: Vec<Option<&str>> = rows.iter().map(|s| Some(s.as_str())).collect();
        assert_exact_parity("SE-5_dup_key_union", &refs, &icfg, &ncfg, &HashSet::new());
    }

    // SE-6: Late Int64 -> Float64 widening including 2^53 + 1 and i64::MAX + 1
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
        let outs = assert_exact_parity("SE-6_late_int_to_float", &refs, &icfg, &ncfg, &HashSet::new());
        assert!(outs[3].stats.spec_aborted, "Org 2 aborts on late Int->Float");
        assert_eq!(outs[4].stats.blocks_fallback, 0, "Org 3 widens Int->Float in 1 pass!");
    }

    // SE-7: Avro record name collision (`a-` vs `a_`)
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
        assert_exact_parity("SE-7_avro_name_collision", &refs, &icfg, &ncfg, &HashSet::new());
    }

    // SE-8: Cross-block field order permutation + late brand-new field on last row!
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
        let outs = assert_exact_parity("SE-8_cross_block_order_and_late_field", &refs, &icfg, &ncfg, &HashSet::new());
        assert!(outs[3].stats.spec_aborted, "Org 2 aborts on late new field");
        assert_eq!(outs[4].stats.blocks_fallback, 0, "Org 3 reconciles zero-copy in 1 pass!");
    }
}

#[test]
fn real_fixtures_and_pruning_parity() {
    // 1. prune_sensors.jsonl with active prune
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
    let prune: HashSet<String> = ["error".to_string()].into_iter().collect();
    assert_exact_parity("real_prune_sensors", &lines, &icfg, &ncfg, &prune);

    // 2. claims_prune.jsonl with active prune
    let txt2 = std::fs::read_to_string("../genson-cli/tests/data/claims_prune.jsonl").unwrap();
    let lines2: Vec<Option<&str>> = txt2.lines().map(Some).collect();
    let mut icfg2 = SchemaInferenceConfig {
        delimiter: Some(b'\n'),
        map_threshold: 0,
        unify_maps: true,
        force_field_types: [("mainsnak".into(), "record".into())].into_iter().collect(),
        force_scalar_promotion: ["mainsnak", "datavalue", "precision", "latitude", "longitude"]
            .into_iter()
            .map(String::from)
            .collect(),
        no_unify: ["qualifiers".into()].into_iter().collect(),
        ..Default::default()
    };
    icfg2.schema_uri = None;
    assert_exact_parity("real_claims_prune", &lines2, &icfg2, &ncfg, &prune);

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
    let outs = assert_exact_parity("real_labels_200", slice, &lcfg, &lncfg, &HashSet::new());
    assert!(!outs[3].stats.spec_aborted, "Org 2 should hit on real labels");
    assert_eq!(outs[4].stats.blocks_fallback, 0, "Org 3 should run 100% 1-pass on real labels");

    // 4. bench/data/claims.parquet (real Wikidata claims slice)
    let ccol = read_string_column_arrays("../bench/data/claims.parquet", "claims").unwrap();
    let crows = ccol.rows();
    let cslice = &crows[..crows.len().min(25)];
    assert_exact_parity("real_claims_25", cslice, &icfg2, &ncfg, &HashSet::new());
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
        let use_prune = rng.below(8) == 0;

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
                    s.push_str(if kinds[idx] == 0 { "999" } else { "\"str_clash\"" });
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
        let prune: HashSet<String> = if use_prune {
            ["b".to_string()].into_iter().collect()
        } else {
            HashSet::new()
        };

        assert_exact_parity(&format!("fuzz_seed_{seed}"), &refs, &icfg, &ncfg, &prune);
    }
}

#[test]
fn audit_counterexamples_and_se9_parity() {
    let empty_prune = HashSet::new();

    // B1a: Non-forced heuristic map with nested record heterogeneity under unify_maps = false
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
        assert_exact_parity("audit_B1a_unforced_nested_record_map", &rows, &icfg, &ncfg, &empty_prune);

        // Missing field in later entry
        let mut rows_miss: Vec<Option<&str>> = vec![Some(r#"{"a":{"x":1,"y":"ok"},"b":{"x":2,"y":"ok"}}"#); 24];
        rows_miss.push(Some(r#"{"a":{"x":1,"y":"ok"},"b":{"x":2}}"#));
        assert_exact_parity("audit_B1a_missing_field_in_record_map", &rows_miss, &icfg, &ncfg, &empty_prune);

        // Null scalar in later entry
        let mut rows_null: Vec<Option<&str>> = vec![Some(r#"{"a":{"x":1},"b":{"x":2}}"#); 24];
        rows_null.push(Some(r#"{"a":{"x":1},"b":{"x":null}}"#));
        assert_exact_parity("audit_B1a_null_field_in_record_map", &rows_null, &icfg, &ncfg, &empty_prune);

        // Cross-block fixed-record drift (Block 0 homogeneous {x}, Block 1 homogeneous {x,y})
        let mut rows_xb: Vec<Option<&str>> = vec![Some(r#"{"a":{"x":1},"b":{"x":2}}"#); 20];
        rows_xb.extend(std::iter::repeat_n(Some(r#"{"c":{"x":1,"y":"hi"},"d":{"x":2,"y":"yo"}}"#), 20));
        assert_exact_parity("audit_B1a_cross_block_record_drift", &rows_xb, &icfg, &ncfg, &empty_prune);
    }

    // B1b: Cross-block Int vs Float in unforced heuristic map under unify_maps = false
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
        assert_exact_parity("audit_B1b_cross_block_int_float_unforced_map", &rows, &icfg, &ncfg, &empty_prune);
    }

    // B1c: Hybrid fast+fallback block with heuristic map AND forced map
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
        assert_exact_parity("audit_B1c_hybrid_heuristic_map_fallback", &rows, &icfg, &ncfg, &empty_prune);

        let mut forced_icfg = SchemaInferenceConfig {
            map_threshold: 20,
            ..Default::default()
        };
        forced_icfg.force_field_types.insert("m".into(), "map".into());
        let mut frows: Vec<Option<&str>> = vec![Some(r#"{"m":{"a":1,"b":2}}"#); 20];
        frows.extend(std::iter::repeat_n(Some(r#"{"m":{"a":1,"a":2}}"#), 20));
        assert_exact_parity(
            "audit_B1c_hybrid_forced_map_fallback",
            &frows,
            &forced_icfg,
            &NormaliseConfig::default(),
            &empty_prune,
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
        assert_exact_parity("audit_B2a_spec_absent_equalizes_to_map", &rows, &icfg, &ncfg, &empty_prune);

        let mut null_rows: Vec<Option<&str>> = Vec::with_capacity(64);
        null_rows.push(Some(r#"{"a":{"x":1},"b":{"x":2}}"#));
        for _ in 1..16 {
            null_rows.push(Some(r#"{"a":{"x":null},"b":{"x":2}}"#));
        }
        null_rows.push(Some(r#"{"a":{"x":1},"b":{"x":null}}"#));
        for _ in 17..64 {
            null_rows.push(Some(r#"{"a":{"x":1},"b":{"x":2}}"#));
        }
        assert_exact_parity("audit_B2b_spec_null_equalizes_to_map", &null_rows, &icfg, &ncfg, &empty_prune);
    }

    // B3: All-None block followed by non-nullable Record child block (both 1T and 4T chunking)
    {
        let mut rows: Vec<Option<&str>> = vec![None; 16];
        rows.extend(std::iter::repeat_n(Some(r#"{"r":{"x":1}}"#), 16));
        assert_exact_parity(
            "audit_B3_all_none_block_non_nullable_record",
            &rows,
            &SchemaInferenceConfig::default(),
            &NormaliseConfig::default(),
            &empty_prune,
        );
    }

    // B4a: Literal `-0` numeric inference (Int64 and mixed Float64)
    {
        let rows_int: Vec<Option<&str>> = vec![Some(r#"{"v":-0}"#); 24];
        assert_exact_parity(
            "audit_B4a_neg_zero_int",
            &rows_int,
            &SchemaInferenceConfig::default(),
            &NormaliseConfig::default(),
            &empty_prune,
        );
        let mut rows_flt: Vec<Option<&str>> = vec![Some(r#"{"v":-0}"#); 20];
        rows_flt.push(Some(r#"{"v":1.5}"#));
        assert_exact_parity(
            "audit_B4a_neg_zero_float",
            &rows_flt,
            &SchemaInferenceConfig::default(),
            &NormaliseConfig::default(),
            &empty_prune,
        );
    }

    // B4b: All-None corpus must return Err across all 6 orgs identically
    {
        let all_none: Vec<Option<&str>> = vec![None, None, None];
        let icfg = SchemaInferenceConfig::default();
        let ncfg = NormaliseConfig::default();
        let base_err = run_cold_pipe(&all_none, &icfg, &ncfg, &empty_prune, StorageOrg::BaselineTape);
        assert!(base_err.is_err(), "baseline should error on all-None corpus");
        for org in ALL_ORGS {
            let res = run_cold_pipe(&all_none, &icfg, &ncfg, &empty_prune, org);
            assert!(
                res.is_err(),
                "[audit_B4b_all_none] {} returned Ok instead of Err",
                org.name()
            );
        }
    }

    // B4c: Mismatched infer_cfg.wrap_root vs norm_cfg.wrap_root (falls back safely without wrong schema)
    {
        let rows: Vec<Option<&str>> = vec![Some(r#"{"a":1}"#); 24];
        let icfg = SchemaInferenceConfig {
            wrap_root: Some("w".into()),
            ..Default::default()
        };
        let ncfg = NormaliseConfig::default();
        for org in ALL_ORGS {
            let _ = run_cold_pipe(&rows, &icfg, &ncfg, &empty_prune, org);
        }
        // Check exact parity with matching baseline
        assert_exact_parity("audit_B4c_mismatched_wrap_root", &rows, &icfg, &ncfg, &empty_prune);
    }

    // SE-9: unify_maps = true with N = 60 (> 50 threshold) heterogeneous record map values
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
        assert_exact_parity(
            "SE-9_unify_maps_n60",
            &refs,
            &icfg,
            &NormaliseConfig::default(),
            &empty_prune,
        );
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
        assert_exact_parity("audit_R2_B1a_float_then_int_scalar_map", &rows, &icfg, &ncfg, &empty_prune);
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
        assert_exact_parity("audit_R2_B1a_float_then_int_record_map", &rows, &icfg, &ncfg, &empty_prune);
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
        assert_exact_parity("audit_R2_B1a_unify_maps_int_float", &rows, &icfg, &ncfg, &empty_prune);

        let mut rows_xb: Vec<Option<&str>> = vec![Some(r#"{"a":1,"b":2}"#); 20];
        rows_xb.extend(std::iter::repeat_n(Some(r#"{"c":1.5,"d":2.5}"#), 20));
        assert_exact_parity("audit_R2_B1a_unify_maps_cross_block_int_float", &rows_xb, &icfg, &ncfg, &empty_prune);
    }

    // R2-B1b: Unforced heuristic map receiving late key matching force_field_types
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
        assert_exact_parity("audit_R2_B1b_unforced_map_force_field_key", &rows, &icfg, &ncfg, &empty_prune);
    }

    // R2-B1c: Forced map Int+Float, nullable Record/Array values, and optional-field Record ordering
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
        assert_exact_parity("audit_R2_B1c_forced_map_int_float", &r1, &icfg, &ncfg, &empty_prune);

        // (1b) Int + Float inside Record values of forced map
        let mut r1b: Vec<Option<&str>> = vec![Some(r#"{"m":{"a":{"x":1},"b":{"x":2}}}"#); 24];
        r1b.push(Some(r#"{"m":{"a":{"x":1},"b":{"x":1.5}}}"#));
        assert_exact_parity("audit_R2_B1c_forced_map_record_int_float", &r1b, &icfg, &ncfg, &empty_prune);

        // (2a) Nullable Record value in forced map (["null", Record] NullFirst)
        let mut r2a: Vec<Option<&str>> = vec![Some(r#"{"m":{"a":{"x":1},"b":{"x":2}}}"#); 24];
        r2a.push(Some(r#"{"m":{"a":{"x":1},"b":null}}"#));
        assert_exact_parity("audit_R2_B1c_forced_map_nullable_record", &r2a, &icfg, &ncfg, &empty_prune);

        // (2b) Nullable Array value in forced map (["null", Array] NullFirst)
        let r2b: Vec<Option<&str>> = vec![Some(r#"{"m":{"a":[1],"b":null}}"#); 24];
        assert_exact_parity("audit_R2_B1c_forced_map_nullable_array", &r2b, &icfg, &ncfg, &empty_prune);

        // (3) Optional field ordering inside Record values of forced map ([shared, only_a])
        let mut r3: Vec<Option<&str>> = vec![Some(r#"{"m":{"a":{"only_a":1,"shared":2},"b":{"only_a":3,"shared":4}}}"#); 24];
        r3.push(Some(r#"{"m":{"a":{"only_a":1,"shared":2},"b":{"shared":3}}}"#));
        assert_exact_parity("audit_R2_B1c_forced_map_record_field_order", &r3, &icfg, &ncfg, &empty_prune);
    }

    // R2-B2: Non-required scalar field seeing late explicit null equalizes parent Record -> Map in Org 2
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
        assert_exact_parity("audit_R2_B2_non_required_scalar_late_null_equalizes_map", &rows, &icfg, &ncfg, &empty_prune);
    }

    // R3-B1: Forced map ingested as DynNode::Struct (rows < 24, late field, array+null, unify_maps=true)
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
        assert_exact_parity("audit_R3_B1_forced_map_16rows_int_float", &r1a, &icfg, &ncfg, &empty_prune);

        // (1a-late) m first appears after 8-row probe -> Map<float>
        let mut r1a_late: Vec<Option<&str>> = vec![Some(r#"{"id":1}"#); 10];
        r1a_late.extend(std::iter::repeat_n(Some(r#"{"id":2,"m":{"a":1}}"#), 10));
        r1a_late.extend(std::iter::repeat_n(Some(r#"{"id":3,"m":{"b":1.5}}"#), 10));
        assert_exact_parity("audit_R3_B1_forced_map_late_field_int_float", &r1a_late, &icfg, &ncfg, &empty_prune);

        // (1b) Array + Null across rows -> Map<[Array<int>, "null"]> (NullSecond)
        let mut r1b: Vec<Option<&str>> = vec![Some(r#"{"m":{"a":[1]}}"#); 15];
        r1b.extend(std::iter::repeat_n(Some(r#"{"m":{"b":null}}"#), 15));
        assert_exact_parity("audit_R3_B1_forced_map_array_and_null", &r1b, &icfg, &ncfg, &empty_prune);

        // (1c) unify_maps = true with Record values -> field order ["x", "y"]
        let mut icfg_u = icfg.clone();
        icfg_u.unify_maps = true;
        let mut r1c: Vec<Option<&str>> = vec![Some(r#"{"m":{"a":{"x":1,"y":2}}}"#); 15];
        r1c.extend(std::iter::repeat_n(Some(r#"{"m":{"b":{"y":3}}}"#), 15));
        assert_exact_parity("audit_R3_B1_forced_map_unify_record_order", &r1c, &icfg_u, &ncfg, &empty_prune);
    }

    // R3-B2a: Forced map seeing late explicit null (49 rows >= 48 Org 2 threshold)
    {
        let mut icfg = SchemaInferenceConfig {
            map_threshold: 20,
            ..Default::default()
        };
        icfg.force_field_types.insert("m".into(), "map".into());
        let mut rows: Vec<Option<&str>> = vec![Some(r#"{"m":{"a":1,"b":2}}"#); 48];
        rows.push(Some(r#"{"m":null}"#));
        assert_exact_parity("audit_R3_B2a_forced_map_late_null", &rows, &icfg, &NormaliseConfig::default(), &empty_prune);
    }

    // R3-B2b: Unforced Map with non-strict prefix values receiving narrower/heterogeneous late key (49 rows)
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
        r3a.extend(std::iter::repeat_n(Some(r#"{"m":{"a":{"x":1},"b":{"x":3}}}"#), 47));
        r3a.push(Some(r#"{"m":{"a":{"x":1},"b":{"x":3},"c":{"x":5,"y":6}}}"#));
        assert_exact_parity("audit_R3_B2b_map_optional_record_late_key", &r3a, &icfg, &ncfg, &empty_prune);

        // (3b) Map<Record> with nullable scalar field x
        let mut r3b: Vec<Option<&str>> = Vec::with_capacity(49);
        r3b.push(Some(r#"{"m":{"a":{"x":1},"b":{"x":2}}}"#));
        r3b.extend(std::iter::repeat_n(Some(r#"{"m":{"a":{"x":null},"b":{"x":null}}}"#), 47));
        r3b.push(Some(r#"{"m":{"a":{"x":1},"b":{"x":2},"c":{"x":3}}}"#));
        assert_exact_parity("audit_R3_B2b_map_nullable_scalar_record_late_key", &r3b, &icfg, &ncfg, &empty_prune);

        // (3c) Map<Array<Int>> receiving [] on new key
        let mut r3c: Vec<Option<&str>> = vec![Some(r#"{"m":{"a":[1],"b":[2]}}"#); 48];
        r3c.push(Some(r#"{"m":{"a":[1],"b":[2],"c":[]}}"#));
        assert_exact_parity("audit_R3_B2b_map_array_empty_late_key", &r3c, &icfg, &ncfg, &empty_prune);

        // (3d) Map<nullable Record> receiving non-null Record on new key
        let mut r3d: Vec<Option<&str>> = Vec::with_capacity(49);
        r3d.push(Some(r#"{"m":{"a":{"x":1},"b":{"x":2}}}"#));
        r3d.extend(std::iter::repeat_n(Some(r#"{"m":{"a":null,"b":null}}"#), 47));
        r3d.push(Some(r#"{"m":{"a":{"x":1},"b":{"x":2},"c":{"x":3}}}"#));
        assert_exact_parity("audit_R3_B2b_map_nullable_container_late_key", &r3d, &icfg, &ncfg, &empty_prune);
    }

    // R3-B2c: Literal -0 inside Map<Float> (49 rows >= 48 Org 2 threshold)
    {
        let icfg = SchemaInferenceConfig {
            map_threshold: 2,
            unify_maps: false,
            ..Default::default()
        };
        let mut rows: Vec<Option<&str>> = vec![Some(r#"{"m":{"a":1.5,"b":2.5}}"#); 48];
        rows.push(Some(r#"{"m":{"a":1.5,"b":2.5,"c":-0}}"#));
        assert_exact_parity("audit_R3_B2c_neg_zero_in_float_map", &rows, &icfg, &NormaliseConfig::default(), &empty_prune);
    }

    // R4-B1: Forced map ingested as DynNode::Struct with every key widening Int+Float -> Float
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
        assert_exact_parity("audit_R4_B1_variant_a_16rows", &ra, &icfg, &ncfg, &empty_prune);

        // Variant B (len = 30 >= 24, late field after 8-row probe)
        let mut rb: Vec<Option<&str>> = vec![Some(r#"{"id":1}"#); 10];
        rb.extend(std::iter::repeat_n(Some(r#"{"id":2,"m":{"a":1,"b":1.5}}"#), 10));
        rb.extend(std::iter::repeat_n(Some(r#"{"id":3,"m":{"a":1.5,"b":1}}"#), 10));
        assert_exact_parity("audit_R4_B1_variant_b_late_field", &rb, &icfg, &ncfg, &empty_prune);

        // Variant C (len = 30 >= 24, empty-object probe -> NO_HINT)
        let mut rc: Vec<Option<&str>> = vec![Some(r#"{"m":{}}"#); 8];
        rc.extend(std::iter::repeat_n(Some(r#"{"m":{"a":1,"b":1.5}}"#), 11));
        rc.extend(std::iter::repeat_n(Some(r#"{"m":{"a":1.5,"b":1}}"#), 11));
        assert_exact_parity("audit_R4_B1_variant_c_empty_probe", &rc, &icfg, &ncfg, &empty_prune);

        // Asymmetric 2-row variant (Map<string> + Map<float> union)
        let rd: Vec<Option<&str>> = vec![
            Some(r#"{"m":{"a":1,"b":1.5}}"#),
            Some(r#"{"m":{"a":1.5}}"#),
        ];
        assert_exact_parity("audit_R4_B1_asymmetric_2rows", &rd, &icfg, &ncfg, &empty_prune);
    }
}

#[test]
fn phase2_target_a_giant_row_scout_parity() {
    use std::fmt::Write as _;
    let icfg = SchemaInferenceConfig {
        schema_uri: None,
        ..Default::default()
    };
    let ncfg = NormaliseConfig::default();
    let empty_prune = HashSet::new();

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
            let _ = write!(promoted_row, r#"{{"lbl":{{"en":"v{i:04}","fr":"f{i:04}"}}}}"#);
        }
    }
    promoted_row.push_str("]}");
    assert!(promoted_row.len() >= 32 * 1024);

    // 1. Giant homogeneous with leading None rows (tests scout_b > 0 & Block-0 retention!)
    let mut rows_homog: Vec<Option<&str>> = vec![None, None];
    rows_homog.extend(std::iter::repeat_n(Some(homog_row.as_str()), 10));
    let outs = assert_exact_parity(
        "p2_target_a_giant_homog_leading_none",
        &rows_homog,
        &icfg,
        &ncfg,
        &empty_prune,
    );
    assert_eq!(
        outs[4].stats.blocks_fallback, 0,
        "Org 3 should retain scout block with zero fallbacks on giant homogeneous rows"
    );

    // 2. Giant scalar-promoted `{object, string}` with leading None rows (tests scout bail!)
    let mut rows_prom: Vec<Option<&str>> = vec![None];
    rows_prom.extend(std::iter::repeat_n(Some(promoted_row.as_str()), 8));
    assert_exact_parity(
        "p2_target_a_giant_promoted_union",
        &rows_prom,
        &icfg,
        &ncfg,
        &empty_prune,
    );

    // 3. Giant homogeneous row followed by a LATE mixed-union row (scout succeeds, sibling bails!)
    let mut rows_late: Vec<Option<&str>> = vec![Some(homog_row.as_str()); 8];
    rows_late.push(Some(promoted_row.as_str()));
    assert_exact_parity(
        "p2_target_a_giant_late_union",
        &rows_late,
        &icfg,
        &ncfg,
        &empty_prune,
    );
}

#[test]
fn phase2_target_b_wide_and_probe_parity() {
    use std::fmt::Write as _;
    let icfg_wide = SchemaInferenceConfig {
        schema_uri: None,
        map_threshold: 500,
        ..Default::default()
    };
    let ncfg = NormaliseConfig::default();
    let empty_prune = HashSet::new();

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
        let outs = assert_exact_parity(
            "p2_target_b_wide_150_perm_and_late_drift",
            &refs,
            &icfg_wide,
            &ncfg,
            &empty_prune,
        );
        assert_eq!(outs[4].stats.blocks_fallback, 0, "Org 3 reconciles wide late drift in 1 pass");
    }

    // 2. Block-0 prefix kept (`probe_end <= batch_rows`), then Block-0 tail hits dup key (SE-5)
    {
        let mut owned: Vec<String> = (0..128).map(|i| format!(r#"{{"a":{i},"b":"v{i}"}}"#)).collect();
        owned[10] = r#"{"a":10,"b":"x","b":"y"}"#.to_string(); // inside Block 0 AFTER 8-row probe!
        let refs: Vec<Option<&str>> = owned.iter().map(|s| Some(s.as_str())).collect();
        let icfg = SchemaInferenceConfig {
            schema_uri: None,
            ..Default::default()
        };
        assert_exact_parity("p2_target_b_block0_tail_dup_key", &refs, &icfg, &ncfg, &empty_prune);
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
        let outs = assert_exact_parity("p2_target_b_utf8_and_empty_keys", &refs, &icfg, &ncfg, &empty_prune);
        assert_eq!(outs[4].stats.blocks_fallback, 0, "Org 3 handles UTF-8/empty/escaped keys in 1 pass");
    }

    // 4. Forced map with heterogeneous values inside first 8 probe rows (DynNode probe -> !admitted)
    {
        let mut icfg = SchemaInferenceConfig {
            schema_uri: None,
            ..Default::default()
        };
        icfg.force_field_types.insert("m".into(), "map".into());
        let rows: Vec<Option<&str>> = vec![Some(r#"{"id":1,"m":{"a":1,"b":"str"}}"#); 40];
        assert_exact_parity("p2_target_b_forced_map_probe_heterog", &rows, &icfg, &ncfg, &empty_prune);
    }
}

#[test]
fn phase2_audit_remediation_parity() {
    let empty_prune = HashSet::new();
    let ncfg = NormaliseConfig::default();

    // Audit P2-B1: empty object + scalar + null across blocks (default wrap_scalars = true AND false)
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
                "audit_P2_B1_empty_obj_str_null_wrap_true"
            } else {
                "audit_P2_B1_empty_obj_str_null_wrap_false"
            },
            &rows,
            &icfg,
            &ncfg,
            &empty_prune,
        );

        let rows2: Vec<Option<&str>> = vec![Some(r#"{"x":{}}"#), Some(r#"{"x":"hi"}"#)];
        assert_exact_parity(
            if wrap_scalars {
                "audit_P2_B1_empty_obj_str_wrap_true"
            } else {
                "audit_P2_B1_empty_obj_str_wrap_false"
            },
            &rows2,
            &icfg,
            &ncfg,
            &empty_prune,
        );

        // Audit P2-R2-B1: single stripped 1-key `{"type": "object"}` branch beside a non-scalar
        // `array` branch must move to the end of `anyOf` (matching SchemaNode::to_dag).
        let rows3: Vec<Option<&str>> = vec![Some(r#"{"x":{}}"#), Some(r#"{"x":[1]}"#)];
        assert_exact_parity(
            if wrap_scalars {
                "audit_P2_R2_B1_empty_obj_arr_wrap_true"
            } else {
                "audit_P2_R2_B1_empty_obj_arr_wrap_false"
            },
            &rows3,
            &icfg,
            &ncfg,
            &empty_prune,
        );

        let rows4: Vec<Option<&str>> = vec![Some(r#"{"x":{}}"#), Some(r#"{"x":[]}"#)];
        assert_exact_parity(
            if wrap_scalars {
                "audit_P2_R2_B1_empty_obj_empty_arr_wrap_true"
            } else {
                "audit_P2_R2_B1_empty_obj_empty_arr_wrap_false"
            },
            &rows4,
            &icfg,
            &ncfg,
            &empty_prune,
        );
    }

    // Audit P2-B2: all-None Fast block paired with scalar / blank / array / null Fallback block
    // MUST never fabricate a phantom `{"type": "object"}`!
    {
        let icfg = SchemaInferenceConfig {
            schema_uri: None,
            ..Default::default()
        };
        for (label, val) in [
            ("audit_P2_B2a_none_and_int", "42"),
            ("audit_P2_B2b_none_and_string", "\"hello\""),
            ("audit_P2_B2c_none_and_bool", "true"),
        ] {
            let mut rows: Vec<Option<&str>> = vec![None; 16];
            rows.extend(std::iter::repeat_n(Some(val), 16));
            let r0a = run_cold_pipe(&rows, &icfg, &ncfg, &empty_prune, StorageOrg::BaselineTape);
            let r3 = run_cold_pipe(&rows, &icfg, &ncfg, &empty_prune, StorageOrg::DynColOnePass);
            assert_eq!(
                r0a.is_ok(),
                r3.is_ok(),
                "[{label}] Ok/Err parity mismatch: 0a={:?}, 3={:?}",
                r0a.as_ref().err(),
                r3.as_ref().err()
            );
            assert!(r0a.is_err(), "[{label}] expected Err for non-record root");
        }

        // With wrap_root = Some("w"), all non-object root values (incl. null) are valid records across all 6 orgs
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
            ("audit_P2_B2d_wrap_none_and_int", "42"),
            ("audit_P2_B2e_wrap_none_and_string", "\"hello\""),
            ("audit_P2_B2f_wrap_none_and_bool", "true"),
            ("audit_P2_B2g_wrap_none_and_array", "[1, 2]"),
            ("audit_P2_B2h_wrap_none_and_null", "null"),
        ] {
            let mut rows: Vec<Option<&str>> = vec![None; 16];
            rows.extend(std::iter::repeat_n(Some(val), 16));
            assert_exact_parity(label, &rows, &icfg_wrap, &ncfg_wrap, &empty_prune);
        }

        // All-None Fast block + blank-string Fallback block + object Fast block
        let mut rows_mixed: Vec<Option<&str>> = vec![None; 16];
        rows_mixed.extend(std::iter::repeat_n(Some(""), 8));
        rows_mixed.extend(std::iter::repeat_n(Some(r#"{"x":1}"#), 8));
        assert_exact_parity(
            "audit_P2_B2i_none_blank_and_object",
            &rows_mixed,
            &icfg,
            &ncfg,
            &empty_prune,
        );

        // All-None Fast block followed by normal object Fast block (merges DynSchema::Empty cleanly)
        let mut rows_obj: Vec<Option<&str>> = vec![None; 16];
        rows_obj.extend(std::iter::repeat_n(Some(r#"{"x":1}"#), 16));
        assert_exact_parity("audit_P2_B2j_none_and_object", &rows_obj, &icfg, &ncfg, &empty_prune);
    }

    // Audit P2-B3: map_threshold == 0 MUST trigger MapHintArena derivation so Org 3 streams
    // dynamic-key maps in 1 pass with 0 fallbacks (never O(K*N) DynNode::Struct)!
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
        let outs = assert_exact_parity(
            "audit_P2_B3_map_threshold_zero",
            &refs,
            &icfg,
            &ncfg,
            &empty_prune,
        );
        assert_eq!(
            outs[4].stats.blocks_fallback, 0,
            "Org 3 MUST stream map_threshold=0 dynamic-key maps in 1 pass (0 fallbacks)"
        );
    }
}



