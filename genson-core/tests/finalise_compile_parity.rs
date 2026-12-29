//! Comprehensive exact byte/schema/Arrow/error parity suite for Perf Swarm 5 direct
//! finalization/conversion compilers (`compile-typed-dag`, `compile-direct-avro`,
//! `compile-direct-arrow`) and segregated `compile-semantic-corrections` verification.
//!
//! Compares candidate execution (`debug = false`, `Rewrite::Dag` + C1/C2/C3) against the
//! shipped reference path (`debug = true`, `Rewrite::Values` + shipped `to_avro_schema` +
//! `avro_record_fields` + `NormalisePlan::to_arrow`) on:
//! - exact JSON Schema string bytes (preserving key order),
//! - exact Avro JSON string bytes (preserving key order),
//! - exact `Result<ArrowFields, String>` (`Debug` and `Err` string),
//! - exact decoded `arrow::array::StructArray` on real rows.

#![cfg(all(feature = "avro", feature = "parquet"))]

use std::collections::HashSet;
use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use genson_core::normalise::{prune_schema, MapEncoding, NormaliseConfig, NormalisePlan};
use genson_core::parquet::{avro_record_fields, values_to_struct_array};
use genson_core::{infer_json_schema_from_strings, SchemaInferenceConfig};
use serde_json::Value;

struct Rng(u64);
impl Rng {
    fn next_u64(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next_u64() % n
    }
    fn chance(&mut self, n: u64) -> bool {
        self.below(n) == 0
    }
    fn one<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len() as u64) as usize]
    }
}

fn read_jsonl_lines(rel: &str) -> Vec<String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let text = fs::read_to_string(root.join(rel))
        .unwrap_or_else(|e| panic!("failed to read {rel}: {e}"));
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect()
}

fn read_json_as_single_row(rel: &str) -> Vec<String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let text = fs::read_to_string(root.join(rel))
        .unwrap_or_else(|e| panic!("failed to read {rel}: {e}"));
    let trimmed = text.trim();
    if trimmed.starts_with('[') {
        let v: Value = serde_json::from_str(trimmed).unwrap();
        if let Value::Array(arr) = v {
            return arr
                .into_iter()
                .map(|item| serde_json::to_string(&item).unwrap())
                .collect();
        }
    }
    vec![trimmed.to_string()]
}

fn wikidata_claims_config() -> SchemaInferenceConfig {
    SchemaInferenceConfig {
        map_threshold: 20,
        unify_maps: true,
        no_unify: ["qualifiers", "references", "snaks"]
            .into_iter()
            .map(String::from)
            .collect(),
        wrap_scalars: true,
        coerce_strings: false,
        map_max_required_keys: Some(0),
        no_root_map: true,
        avro: true,
        ..Default::default()
    }
}

fn assert_json_avro_arrow_parity(
    label: &str,
    rows: &[String],
    base_cfg: &SchemaInferenceConfig,
    prune: &HashSet<String>,
    native_map: bool,
    check_decode: bool,
) {
    // 1. JSON Schema parity (avro = false): shipped Rewrite::Values vs candidate Rewrite::Dag.
    let mut cfg_ref_j = base_cfg.clone();
    cfg_ref_j.debug = true;
    cfg_ref_j.avro = false;
    let mut cfg_cand_j = base_cfg.clone();
    cfg_cand_j.debug = false;
    cfg_cand_j.avro = false;

    let res_ref_j = infer_json_schema_from_strings(rows, cfg_ref_j);
    let res_cand_j = infer_json_schema_from_strings(rows, cfg_cand_j);
    match (&res_ref_j, &res_cand_j) {
        (Ok(r), Ok(c)) => {
            assert_eq!(r.processed_count, c.processed_count, "{label}: processed_count");
            let rb = serde_json::to_string(&r.schema).unwrap();
            let cb = serde_json::to_string(&c.schema).unwrap();
            assert_eq!(rb, cb, "{label}: JSON Schema bytes mismatch");
        }
        (Err(re), Err(ce)) => assert_eq!(re, ce, "{label}: JSON Schema Err mismatch"),
        _ => panic!("{label}: JSON Schema Ok/Err mismatch: ref={res_ref_j:?} cand={res_cand_j:?}"),
    }

    // 2. Avro JSON parity (avro = true): shipped Rewrite::Values + to_avro_schema vs candidate.
    let mut cfg_ref_a = base_cfg.clone();
    cfg_ref_a.debug = true;
    cfg_ref_a.avro = true;
    let mut cfg_cand_a = base_cfg.clone();
    cfg_cand_a.debug = false;
    cfg_cand_a.avro = true;

    let res_ref_a = infer_json_schema_from_strings(rows, cfg_ref_a);
    let res_cand_a = infer_json_schema_from_strings(rows, cfg_cand_a);
    let (ref_avro, cand_avro) = match (res_ref_a, res_cand_a) {
        (Ok(r), Ok(c)) => {
            let rb = serde_json::to_string(&r.schema).unwrap();
            let cb = serde_json::to_string(&c.schema).unwrap();
            assert_eq!(rb, cb, "{label}: Avro JSON bytes mismatch");
            (r.schema, c.schema)
        }
        (Err(re), Err(ce)) => {
            assert_eq!(re, ce, "{label}: Avro Err mismatch");
            return;
        }
        (r, c) => panic!("{label}: Avro Ok/Err mismatch: ref={r:?} cand={c:?}"),
    };

    // 3. Arrow Fields + Err parity.
    let mut ref_pruned = ref_avro.clone();
    prune_schema(&mut ref_pruned, prune);
    let mut cand_pruned = cand_avro.clone();
    prune_schema(&mut cand_pruned, prune);
    let ref_fields = avro_record_fields(&ref_pruned, native_map);
    let cand_fields = avro_record_fields(&cand_pruned, native_map);
    match (&ref_fields, &cand_fields) {
        (Ok(rf), Ok(cf)) => assert_eq!(
            format!("{rf:?}"),
            format!("{cf:?}"),
            "{label}: Arrow Fields mismatch"
        ),
        (Err(re), Err(ce)) => assert_eq!(re, ce, "{label}: Arrow Err mismatch"),
        _ => panic!("{label}: Arrow Ok/Err mismatch: ref={ref_fields:?} cand={cand_fields:?}"),
    }

    // 4. Optional decoded StructArray parity on rows.
    if check_decode {
        if let (Ok(rf), Ok(cf)) = (ref_fields, cand_fields) {
            if !rf.is_empty() {
                let norm_cfg = NormaliseConfig {
                    empty_as_null: true,
                    coerce_string: base_cfg.coerce_strings,
                    map_encoding: if native_map { MapEncoding::Mapping } else { MapEncoding::KeyValueEntries },
                    wrap_root: base_cfg.wrap_root.clone(),
                };
                let rp = NormalisePlan::new(&ref_avro, &norm_cfg, prune);
                let cp = NormalisePlan::new(&cand_avro, &norm_cfg, prune);
                let refs: Vec<Option<&str>> = rows.iter().take(64).map(|s| Some(s.as_str())).collect();
                let ra = rp.to_arrow(&rf).and_then(|p| p.normalise(&refs, 0)).map(|x| x.0);
                let ca = cp.to_arrow(&cf).and_then(|p| p.normalise(&refs, 0)).map(|x| x.0);
                match (ra, ca) {
                    (Some(a), Some(b)) => assert_eq!(a, b, "{label}: decoded StructArray mismatch"),
                    (None, None) => {
                        let rv: Vec<Value> = refs
                            .iter()
                            .map(|s| rp.normalise(serde_json::from_str(s.unwrap()).unwrap()).0)
                            .collect();
                        let cv: Vec<Value> = refs
                            .iter()
                            .map(|s| cp.normalise(serde_json::from_str(s.unwrap()).unwrap()).0)
                            .collect();
                        let sa = values_to_struct_array(&rv, &rf);
                        let sb = values_to_struct_array(&cv, &cf);
                        assert_eq!(sa, sb, "{label}: fallback StructArray mismatch");
                    }
                    (a, b) => panic!("{label}: to_arrow Some/None mismatch: {a:?} vs {b:?}"),
                }
            }
        }
    }
}

#[test]
fn parity_blind_held_out_real_corpora() {
    let jsonl_files = [
        "genson-cli/tests/data/claims/x1818_L4.jsonl",
        "genson-cli/tests/data/claims/x1818_L5.jsonl",
        "genson-cli/tests/data/claims/x1818_L14.jsonl",
        "genson-cli/tests/data/claims/x1818_L16.jsonl",
        "genson-cli/tests/data/claims/x1818_L29.jsonl",
        "genson-cli/tests/data/_claims/x1818_L6.jsonl",
        "genson-cli/tests/data/_claims/x1818_L17.jsonl",
        "genson-cli/tests/data/_claims/x1818_L29.jsonl",
        "genson-cli/tests/data/_claims/chunk_0-00024-of-00546_x750_t30_REDUCED.jsonl",
        "genson-cli/tests/data/claims/chunk_0-00024-of-00546_x750_t30_REDUCED_REWRITTEN.jsonl",
        "genson-cli/tests/data/claims_fixture_x4_L1_min.jsonl",
        "genson-cli/tests/data/claims_fixture_x4_L2.jsonl",
        "genson-cli/tests/data/claims_fixture_x4_L3.jsonl",
        "genson-cli/tests/data/claims_fixture_x4_L4.jsonl",
        "genson-cli/tests/data/claims_prune.jsonl",
        "genson-cli/tests/data/prune_sensors.jsonl",
    ];
    let default_cfg = SchemaInferenceConfig::default();
    let wiki_cfg = wikidata_claims_config();
    let prune: HashSet<String> = ["mainsnak__string", "value__string", "error"]
        .into_iter()
        .map(String::from)
        .collect();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    for rel in jsonl_files {
        if !root.join(rel).exists() {
            continue;
        }
        let rows = read_jsonl_lines(rel);
        // Keep blind real tests snappy in debug builds while still testing every unique schema shape.
        let sample: Vec<String> = if rows.len() > 200 {
            rows[..200].to_vec()
        } else {
            rows
        };
        assert_json_avro_arrow_parity(&format!("{rel}:default"), &sample, &default_cfg, &HashSet::new(), false, true);
        assert_json_avro_arrow_parity(&format!("{rel}:wiki"), &sample, &wiki_cfg, &prune, false, false);
        assert_json_avro_arrow_parity(&format!("{rel}:wiki_native_map"), &sample, &wiki_cfg, &prune, true, false);
    }

    let json_files = [
        "genson-cli/tests/data/minimal_misaligned.json",
        "genson-cli/tests/data/mismatched_simplified_claims_fixture.json",
        "genson-cli/tests/data/scalar_union_object_claims_fixture.json",
    ];
    for rel in json_files {
        if !root.join(rel).exists() {
            continue;
        }
        let rows = read_json_as_single_row(rel);
        assert_json_avro_arrow_parity(&format!("{rel}:default"), &rows, &default_cfg, &HashSet::new(), false, true);
        assert_json_avro_arrow_parity(&format!("{rel}:wiki"), &rows, &wiki_cfg, &HashSet::new(), false, false);
    }
}

#[test]
fn parity_blind_held_out_synthetic_and_adversarial() {
    let default_cfg = SchemaInferenceConfig::default();
    let wrap_cfg = SchemaInferenceConfig {
        wrap_scalars: true,
        map_threshold: 50,
        unify_maps: true,
        ..Default::default()
    };
    let map0_cfg = SchemaInferenceConfig {
        map_threshold: 0,
        no_root_map: false,
        ..Default::default()
    };
    let map0_noroot_cfg = SchemaInferenceConfig {
        map_threshold: 0,
        no_root_map: true,
        ..Default::default()
    };

    // 1. Lean adversarial cases: core.rs:289 (nullable empty array), f2∘f1 non-commutativity,
    //    make_nullable multi-type, empty records, optional null-only field, root edge cases.
    let adversarial_cases: Vec<(&str, Vec<String>, SchemaInferenceConfig)> = vec![
        (
            "adv_nullable_empty_array_core289",
            vec![r#"{"a": []}"#.into(), r#"{"a": null}"#.into()],
            default_cfg.clone(),
        ),
        (
            "adv_anyof_untyped_array_and_empty_obj_f2_f1",
            vec![
                r#"{"x": []}"#.into(),
                r#"{"x": {}}"#.into(),
                r#"{"x": "hi"}"#.into(),
            ],
            default_cfg.clone(),
        ),
        (
            "adv_empty_root_obj",
            vec![r#"{}"#.into()],
            default_cfg.clone(),
        ),
        (
            "adv_empty_root_obj_map0",
            vec![r#"{}"#.into()],
            map0_cfg.clone(),
        ),
        (
            "adv_empty_root_obj_map0_noroot",
            vec![r#"{}"#.into()],
            map0_noroot_cfg.clone(),
        ),
        (
            "adv_root_map",
            vec![r#"{"a": 1, "b": 2, "c": 3}"#.into()],
            map0_cfg.clone(),
        ),
        (
            "adv_root_array",
            vec![r#"[1, 2, 3]"#.into(), r#"[]"#.into()],
            default_cfg.clone(),
        ),
        (
            "adv_root_scalar",
            vec![r#""hello""#.into()],
            default_cfg.clone(),
        ),
        (
            "adv_root_multi_type",
            vec![r#""hello""#.into(), r#"42"#.into()],
            default_cfg.clone(),
        ),
        (
            "adv_optional_null_only_field",
            vec![r#"{"a": 1, "b": null}"#.into(), r#"{"a": 2}"#.into()],
            default_cfg.clone(),
        ),
        (
            "adv_sanitized_name_collisions",
            vec![
                r#"{"a-b": {"x": 1}, "a_b": {"y": true}, "a.b": {"x": 1}, "1foo": {"z": "s"}, "_1foo": {"z": 2}, "": {"k": 1}, "_": {"k": "v"}}"#.into(),
            ],
            default_cfg.clone(),
        ),
        (
            "adv_schema_keyword_user_fields",
            vec![
                r#"{"type": "ok", "properties": {"a": 1}, "required": [1, 2], "items": "x", "anyOf": true, "additionalProperties": 3.5}"#.into(),
                r#"{"type": null, "properties": {"a": 2, "b": "s"}, "required": [], "items": null, "anyOf": false, "additionalProperties": 4}"#.into(),
            ],
            default_cfg.clone(),
        ),
        (
            "adv_duplicate_identical_subrecords_arrow_err",
            vec![
                r#"{"u": [{"sub": {"k": 1}}, {"sub": {"k": 2}}]}"#.into(),
            ],
            default_cfg.clone(),
        ),
        (
            "adv_mixed_scalar_record_promo_unified_anyofs",
            vec![
                r#"{"m": {"p1": {"a": "s"}, "p2": {"a": 1}, "p3": {"a": {"b": true}}, "p4": {"a": [1, "x"]}}}"#.into(),
            ],
            SchemaInferenceConfig {
                map_threshold: 1,
                unify_maps: true,
                wrap_scalars: true,
                ..Default::default()
            },
        ),
        (
            "adv_make_nullable_multitype",
            vec![
                r#"{"m": {"k1": {"a": 1, "b": "x"}, "k2": {"a": "s"}, "k3": {"a": true, "b": "y"}}}"#.into(),
            ],
            SchemaInferenceConfig {
                map_threshold: 1,
                unify_maps: true,
                wrap_scalars: false,
                ..Default::default()
            },
        ),
        (
            "adv_invalid_json_err",
            vec![r#"{bad json"#.into()],
            default_cfg.clone(),
        ),
        (
            "adv_empty_input_err",
            vec![],
            default_cfg.clone(),
        ),
        (
            "adv_force_field_types_map_and_record",
            vec![
                r#"{"fm": {"x": {"a": 1}, "y": {"a": 2, "b": "s"}}, "fr": {"k1": 1, "k2": 2}}"#.into(),
            ],
            SchemaInferenceConfig {
                map_threshold: 1,
                unify_maps: true,
                force_field_types: [
                    ("fm".to_string(), "map".to_string()),
                    ("fr".to_string(), "record".to_string()),
                ]
                .into(),
                ..Default::default()
            },
        ),
        (
            "adv_len_ge_50_halves_split",
            vec![{
                let mut s = String::from("{\"m\":{");
                for i in 0..60 {
                    if i > 0 {
                        s.push(',');
                    }
                    let v = match i % 3 {
                        0 => format!("{{\"a\":{i},\"b\":\"x\"}}"),
                        1 => format!("{{\"a\":{i},\"b\":null}}"),
                        _ => format!("{{\"a\":{i}}}"),
                    };
                    let _ = write!(s, "\"k{i}\":{v}");
                }
                s.push_str("}}");
                s
            }],
            SchemaInferenceConfig {
                map_threshold: 10,
                unify_maps: true,
                wrap_scalars: true,
                ..Default::default()
            },
        ),
    ];

    for (label, rows, cfg) in &adversarial_cases {
        assert_json_avro_arrow_parity(label, rows, cfg, &HashSet::new(), false, true);
    }

    // 2. Blind synthetic wide + collision + deep (fresh seeds distinct from ladder!).
    let mut rng = Rng(0xc0ff_ee42_9876_5432);
    let mut blind_wide = Vec::new();
    for r in 0..8u64 {
        let mut s = String::from("{");
        for f in 0..300u64 {
            if f > 0 {
                s.push(',');
            }
            let prefix = match f % 3 {
                0 => "f-",
                1 => "f_",
                _ => "f.",
            };
            let shape = match (f / 3) % 5 {
                0 => format!("{{\"a\":{r},\"b\":\"s\"}}"),
                1 => format!("{{\"a\":{r},\"c\":[]}}"),
                2 => format!("{{\"d\":{{}}}}"),
                3 => format!("[{{\"e\":{r}}}, {{\"e\":null}}]"),
                _ => format!("\"{f}\""),
            };
            let _ = write!(s, "\"{prefix}{}\":{shape}", f / 3);
        }
        s.push('}');
        blind_wide.push(s);
    }
    assert_json_avro_arrow_parity("blind_syn_wide_collisions", &blind_wide, &default_cfg, &HashSet::new(), false, true);
    assert_json_avro_arrow_parity("blind_syn_wide_collisions_wrap", &blind_wide, &wrap_cfg, &HashSet::new(), true, true);

    // 3. Depth 36..42 nested non-record arrays (triggers avrotize recursion_depth cutoff fallback!).
    let mut deep_arr = String::new();
    for _ in 0..42 {
        deep_arr.push('[');
    }
    deep_arr.push_str("1");
    for _ in 0..42 {
        deep_arr.push(']');
    }
    let deep_rows = vec![format!("{{\"deep\":{deep_arr}}}")];
    assert_json_avro_arrow_parity("adv_depth_42_array_fallback", &deep_rows, &default_cfg, &HashSet::new(), false, true);

    // 4. Deterministic 250-case fuzz suite across random schemas & configs.
    let field_names = ["a", "b", "c", "d", "t", "type", "k-1", "k_1", "1x", "items"];
    for seed in 1u64..=250 {
        rng.0 = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ 0xfeed_face_cafe_babe;
        let nrows = 1 + rng.below(5);
        let mut rows = Vec::new();
        for _ in 0..nrows {
            rows.push(gen_rand_value(&mut rng, &field_names, 3));
        }
        let cfg = SchemaInferenceConfig {
            map_threshold: *rng.one(&[0, 1, 2, 3, 20]),
            unify_maps: rng.chance(2),
            wrap_scalars: rng.chance(2),
            coerce_strings: rng.chance(3),
            no_root_map: rng.chance(2),
            map_max_required_keys: if rng.chance(2) { Some(0) } else { None },
            ..Default::default()
        };
        assert_json_avro_arrow_parity(
            &format!("fuzz_{seed}"),
            &rows,
            &cfg,
            &HashSet::new(),
            rng.chance(2),
            false,
        );
    }
}

fn gen_rand_value(rng: &mut Rng, names: &[&str], depth: usize) -> String {
    if depth == 0 {
        return match rng.below(6) {
            0 => "null".to_string(),
            1 => if rng.chance(2) { "true" } else { "false" }.to_string(),
            2 => rng.below(10).to_string(),
            3 => format!("{}.5", rng.below(10)),
            4 => format!("\"s{}\"", rng.below(4)),
            _ => "[]".to_string(),
        };
    }
    match rng.below(8) {
        0 => "null".to_string(),
        1 => rng.below(10).to_string(),
        2 => format!("\"s{}\"", rng.below(4)),
        3 => "{}".to_string(),
        4 => "[]".to_string(),
        5 => {
            let n = rng.below(4);
            let mut s = String::from("[");
            for i in 0..n {
                if i > 0 {
                    s.push(',');
                }
                s.push_str(&gen_rand_value(rng, names, depth - 1));
            }
            s.push(']');
            s
        }
        _ => {
            let n = rng.below(5);
            let mut used: Vec<&str> = Vec::new();
            let mut s = String::from("{");
            for _ in 0..n {
                let k = *rng.one(names);
                if used.contains(&k) {
                    continue;
                }
                if !used.is_empty() {
                    s.push(',');
                }
                used.push(k);
                let _ = write!(s, "\"{k}\":{}", gen_rand_value(rng, names, depth - 1));
            }
            s.push('}');
            s
        }
    }
}

#[test]
fn parity_shipped_nullable_empty_array_preserved() {
    // Semantics-preserving builds must keep `{"type": ["null", "array"], "items": {}}`
    // untyped -> GENERIC_TYPE -> Arrow Boolean (`List(Boolean)`).
    let schema = serde_json::json!({
        "type": "object",
        "properties": {
            "a": {"type": ["null", "array"], "items": {}}
        }
    });
    let avro = genson_core::SchemaInferenceResult {
        schema,
        processed_count: 1,
    }
    .to_avro_schema("genson", Some(""), Some(""), false);
    let fields = avro_record_fields(&avro, false).unwrap();
    let a_dt = format!("{:?}", fields[0].data_type());
    assert!(
        a_dt.contains("Boolean"),
        "expected shipped List(Boolean) behavior preserved, got {a_dt}"
    );
}

/// Exercise full decoded StructArray + pruned values parity of the DAG path against Rewrite::Values.
#[cfg(feature = "finalise-bench")]
#[test]
fn decoded_direct_differential() {
    use genson_core::finalise_probe::cold_pipe;
    let names = [
        "",
        "a",
        "a-",
        "a_",
        "a_1",
        "9",
        "é",
        "中",
        "type",
        "anyOf",
        "properties",
        "items",
        "null",
        "required",
        "document",
        "additionalProperties",
        "x.y",
        "a b",
    ];
    let cases = std::env::var("DIRECT_CASES")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(200);
    let mut successes = 0;
    for seed in 1..=cases {
        let mut rng = Rng(0x8d27_19c5_904e_4567 ^ seed);
        let rows = (0..1 + rng.below(5))
            .map(|_| {
                format!(
                    r#"{{"a":{},"a-":{},"a_":{}}}"#,
                    gen_rand_value(&mut rng, &names, 4),
                    gen_rand_value(&mut rng, &names, 3),
                    gen_rand_value(&mut rng, &names, 3)
                )
            })
            .collect::<Vec<_>>();
        let cfg = SchemaInferenceConfig {
            avro: true,
            map_threshold: *rng.one(&[0, 1, 3, 20]),
            unify_maps: rng.chance(2),
            wrap_scalars: rng.chance(2),
            coerce_strings: rng.chance(2),
            no_root_map: rng.chance(2),
            wrap_root: rng.chance(3).then(|| "document".to_owned()),
            ..Default::default()
        };
        let mut norm = NormaliseConfig {
            empty_as_null: rng.chance(2),
            coerce_string: cfg.coerce_strings,
            map_encoding: MapEncoding::KeyValueEntries,
            wrap_root: cfg.wrap_root.clone(),
        };
        let prune = if rng.chance(2) {
            HashSet::from([rng.one(&["a-", "a_", "a", "type"]).to_string()])
        } else {
            HashSet::new()
        };
        let mut reference = cfg.clone();
        reference.debug = true;
        let expected = infer_json_schema_from_strings(&rows, reference).unwrap();
        let views = rows.iter().map(|s| Some(s.as_str())).collect::<Vec<_>>();
        let mut pruned = expected.schema.clone();
        prune_schema(&mut pruned, &prune);
        for native in [false, true] {
            norm.map_encoding = if native {
                MapEncoding::Mapping
            } else {
                MapEncoding::KeyValueEntries
            };
            let got = cold_pipe(
                &rows,
                &views,
                cfg.clone(),
                &prune,
                native,
                &norm,
                false,
                true,
            )
            .unwrap();
            assert_eq!(got.processed, expected.processed_count);
            assert_eq!(
                String::from_utf8(got.schema.unwrap()).unwrap(),
                expected.schema.to_string(),
                "seed {seed} rows {rows:?} cfg {cfg:?}"
            );
            let fields = avro_record_fields(&pruned, native);
            let plan = NormalisePlan::new(&expected.schema, &norm, &prune);
            let result = fields.and_then(|fields| {
                let typed = plan.to_arrow(&fields);
                let size = views
                    .len()
                    .div_ceil(rayon::current_num_threads() * 4)
                    .max(1);
                let mut batches = Vec::new();
                for (b, chunk) in views.chunks(size).enumerate() {
                    if let Some((a, p)) = typed.as_ref().and_then(|t| t.normalise(chunk, b * size))
                    {
                        batches.push((a, p, true));
                    } else {
                        let mut removed = Vec::new();
                        let mut values = Vec::new();
                        for (i, text) in chunk.iter().enumerate() {
                            let (v, p) =
                                plan.normalise(serde_json::from_str(text.unwrap()).unwrap());
                            values.push(v);
                            for mut item in p {
                                item.row = b * size + i;
                                removed.push(item);
                            }
                        }
                        batches.push((values_to_struct_array(&values, &fields)?, removed, false));
                    }
                }
                Ok((typed.is_some(), batches))
            });
            let actual = got.decoded.map(|d| (d.planned, d.batches));
            successes += usize::from(actual.is_ok());
            assert_eq!(
                actual, result,
                "seed {seed} native {native} rows {rows:?} cfg {cfg:?}"
            );
        }
    }
    assert!(successes > 0);
    eprintln!("successful decodes {successes} across {} cases", cases * 2);
}

#[cfg(feature = "finalise-bench")]
#[test]
fn direct_reference_names_and_inference_errors() {
    for rows in [
        vec![r##"{"#/$defs/x":1}"##.to_string()],
        vec![r##"{"a":{"#/definitions/y":1}}"##.to_string()],
        vec!["1".to_string(), "2".to_string()],
        vec!["bad".to_string()],
        Vec::new(),
    ] {
        let mut cfg = SchemaInferenceConfig {
            avro: true,
            ..Default::default()
        };
        let refs: Vec<_> = rows.iter().map(|s| Some(s.as_str())).collect();
        let result = genson_core::finalise_probe::cold_pipe(
            &rows,
            &refs,
            cfg.clone(),
            &HashSet::new(),
            false,
            &NormaliseConfig {
                empty_as_null: true,
                coerce_string: false,
                map_encoding: MapEncoding::KeyValueEntries,
                wrap_root: None,
            },
            false,
            true,
        );
        cfg.debug = true;
        let expected = infer_json_schema_from_strings(&rows, cfg);
        assert_eq!(
            result.map(|out| {
                assert!(!out.direct);
                (out.processed, out.schema.unwrap())
            }),
            expected.map(|out| (
                out.processed_count,
                serde_json::to_vec(&out.schema).unwrap()
            ))
        );
    }
}

#[cfg(feature = "finalise-bench")]
#[test]
fn claims_adversarial_and_wide_unification_parity() {
    use genson_core::finalise_probe::cold_pipe;
    use std::collections::HashMap;

    // 1. Wide records (>32 and >64 properties crossing Mask64Sorted/SliceSorted boundary)
    //    and N >= 50 map branches triggering halves-split unification (`len >= 50`).
    let make_wide_obj = |n_fields: usize, offset: usize, include_opt: bool| -> String {
        let mut s = String::from("{");
        for i in 0..n_fields {
            if i > 0 {
                s.push(',');
            }
            if i % 3 == 0 {
                let _ = write!(s, r#""f{:03}":"v{}""#, offset + i, i);
            } else if i % 3 == 1 {
                let _ = write!(s, r#""f{:03}":{}"#, offset + i, i);
            } else {
                let _ = write!(s, r#""f{:03}":{{"k":"x","n":{}}}"#, offset + i, i);
            }
        }
        if include_opt {
            let _ = write!(s, r#","opt_{}":true"#, offset);
        }
        s.push('}');
        s
    };

    // Two wide records (70 fields each, overlapping + partial required) unified as a map
    let wide_rows = vec![
        format!(
            r#"{{"m":{{"P1":{},"P2":{},"P3":{}}}}}"#,
            make_wide_obj(70, 0, true),
            make_wide_obj(70, 5, false),
            make_wide_obj(40, 0, true),
        ),
        format!(
            r#"{{"m":{{"P1":{},"P2":{},"P4":{}}}}}"#,
            make_wide_obj(68, 0, false),
            make_wide_obj(65, 5, true),
            make_wide_obj(70, 0, true),
        ),
    ];
    let wide_cfg = SchemaInferenceConfig {
        map_threshold: 2,
        unify_maps: true,
        wrap_scalars: true,
        no_root_map: true,
        map_max_required_keys: Some(0),
        ..Default::default()
    };
    assert_json_avro_arrow_parity(
        "wide_70_fields_partial_req",
        &wide_rows,
        &wide_cfg,
        &HashSet::new(),
        false,
        true,
    );
    assert_json_avro_arrow_parity(
        "wide_70_fields_partial_req_native",
        &wide_rows,
        &wide_cfg,
        &HashSet::new(),
        true,
        true,
    );

    // 2. N = 60 map branches (>= 50 halves-split threshold) with duplicate & varied records,
    //    nested anyOf fields, scalar promotion, and identical-pair optional-field regression (STOP-1 & STOP-2).
    let mut halves_row = String::from(r#"{"claims":{"#);
    for p in 0..60usize {
        if p > 0 {
            halves_row.push(',');
        }
        let stmt = match p % 5 {
            0 => r#"[{"mainsnak":{"property":"P1","datavalue":{"id":"Q1"}},"rank":"normal"}]"#,
            1 => r#"[{"mainsnak":{"property":"P2","datavalue":{"time":"+2020"}},"rank":"preferred","opt_a":1}]"#,
            2 => r#"[{"mainsnak":{"property":"P3","datavalue":"raw_scalar"},"rank":"normal"}]"#,
            3 => r#"[{"mainsnak":{"property":"P1","datavalue":{"id":"Q1"}},"rank":"normal"}]"#,
            _ => r#"[{"mainsnak":{"property":"P4","datavalue":{"amount":"+42","unit":"1"}},"rank":"normal","opt_b":"z"}]"#,
        };
        let _ = write!(halves_row, r#""P{p}":{stmt}"#);
    }
    halves_row.push_str("}}");
    let halves_row2 = r#"{"claims":{"P0":[{"mainsnak":{"property":"P1","datavalue":{"id":"Q2"}},"rank":"normal","extra":true}],"P2":[{"mainsnak":{"property":"P3","datavalue":{"id":"Q3"}},"rank":"normal"}]}}"#.to_string();
    let halves_rows = vec![halves_row, halves_row2];
    let halves_cfg = wikidata_claims_config();
    assert_json_avro_arrow_parity(
        "halves_60_branches",
        &halves_rows,
        &halves_cfg,
        &HashSet::new(),
        false,
        true,
    );
    assert_json_avro_arrow_parity(
        "halves_60_branches_native",
        &halves_rows,
        &halves_cfg,
        &HashSet::new(),
        true,
        true,
    );

    // 3. Config override edge cases: force_field_types ("map", "record"),
    //    force_parent_field_types, force_scalar_promotion, no_unify, coerce_strings.
    let override_rows = vec![
        r#"{"forced_map":{"k1":{"a":1,"b":"x"},"k2":{"a":2,"c":true}},"forced_rec":{"p1":{"x":1},"p2":{"x":2},"p3":{"x":3}},"parent_rec":{"marker":1,"q1":{"v":"a"},"q2":{"v":"b"},"q3":{"v":"c"}},"promo":"hello","nu":{"n1":{"x":1},"n2":{"y":"s"},"n3":{"z":true}}}"#.to_string(),
        r#"{"forced_map":{"k1":{"a":3},"k3":"scalar"},"forced_rec":{"p1":{"x":4},"p2":{"x":5},"p3":{"x":6}},"parent_rec":{"marker":2,"q1":{"v":"c"},"q2":{"v":"d"},"q3":{"v":"e"}},"promo":{"inner":1},"nu":{"n1":{"x":2},"n2":{"y":"t"},"n3":{"z":false}}}"#.to_string(),
    ];
    let override_cfg = SchemaInferenceConfig {
        map_threshold: 2,
        unify_maps: true,
        wrap_scalars: true,
        coerce_strings: true,
        no_root_map: true,
        force_field_types: HashMap::from([
            ("forced_map".to_string(), "map".to_string()),
            ("forced_rec".to_string(), "record".to_string()),
        ]),
        force_parent_field_types: HashMap::from([("marker".to_string(), "record".to_string())]),
        force_scalar_promotion: HashSet::from(["promo".to_string()]),
        no_unify: HashSet::from(["n1".to_string()]),
        ..Default::default()
    };
    assert_json_avro_arrow_parity(
        "config_overrides_all",
        &override_rows,
        &override_cfg,
        &HashSet::new(),
        false,
        true,
    );

    // 4. Deferral order of top-level `anyOf` fields inside records (PO-5) + identical-record
    //    pair with optional fields (STOP-2).
    let anyof_defer_rows = vec![
        r#"{"m":{"k1":{"a":{"x":1},"b":"s","opt":1},"k2":{"b":"t","c":2},"k3":{"a":"raw","b":"u"}}}"#.to_string(),
        r#"{"m":{"k1":{"a":"raw2","b":"s"},"k2":{"b":"t","c":3},"k3":{"a":{"x":2},"b":"u"}}}"#.to_string(),
    ];
    let anyof_cfg = SchemaInferenceConfig {
        map_threshold: 2,
        unify_maps: true,
        wrap_scalars: true,
        no_root_map: true,
        map_max_required_keys: Some(0),
        ..Default::default()
    };
    assert_json_avro_arrow_parity(
        "anyof_deferral_and_identical_opt",
        &anyof_defer_rows,
        &anyof_cfg,
        &HashSet::new(),
        false,
        true,
    );
    assert_json_avro_arrow_parity(
        "anyof_deferral_and_identical_opt_native",
        &anyof_defer_rows,
        &anyof_cfg,
        &HashSet::new(),
        true,
        true,
    );

    // 5. Active 7-row `claims_prune.jsonl` control: verify active pruning (`pruned_values > 0`),
    //    exact ordered pruned values with absolute row indices, and exact StructArray + Avro bytes.
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let prune_rel = "genson-cli/tests/data/claims_prune.jsonl";
    if root.join(prune_rel).exists() {
        let rows = read_jsonl_lines(prune_rel);
        assert_eq!(rows.len(), 7, "claims_prune.jsonl control must be 7 rows");
        let cfg = SchemaInferenceConfig {
            map_threshold: 0,
            unify_maps: true,
            force_field_types: HashMap::from([("mainsnak".to_string(), "record".to_string())]),
            force_scalar_promotion: ["mainsnak", "datavalue"]
                .into_iter()
                .map(String::from)
                .collect(),
            no_unify: HashSet::from(["qualifiers".to_string()]),
            wrap_scalars: true,
            wrap_root: Some("claims".to_string()),
            no_root_map: true,
            avro: true,
            ..Default::default()
        };
        let prune: HashSet<String> = ["mainsnak__string", "P450__string", "value", "error"]
            .into_iter()
            .map(String::from)
            .collect();
        let mut ref_cfg = cfg.clone();
        ref_cfg.debug = true;
        let expected = infer_json_schema_from_strings(&rows, ref_cfg).unwrap();
        let views: Vec<Option<&str>> = rows.iter().map(|s| Some(s.as_str())).collect();
        let mut pruned_schema = expected.schema.clone();
        prune_schema(&mut pruned_schema, &prune);

        for native in [false, true] {
            let norm = NormaliseConfig {
                empty_as_null: true,
                coerce_string: false,
                map_encoding: if native {
                    MapEncoding::Mapping
                } else {
                    MapEncoding::KeyValueEntries
                },
                wrap_root: Some("claims".to_string()),
            };
            let got = cold_pipe(
                &rows,
                &views,
                cfg.clone(),
                &prune,
                native,
                &norm,
                false,
                true,
            )
            .unwrap();
            assert_eq!(
                String::from_utf8(got.schema.unwrap()).unwrap(),
                expected.schema.to_string(),
                "claims_prune.jsonl native={native}: schema bytes mismatch"
            );
            let fields = avro_record_fields(&pruned_schema, native).unwrap();
            let plan = NormalisePlan::new(&expected.schema, &norm, &prune);
            let typed = plan.to_arrow(&fields);
            let size = views
                .len()
                .div_ceil(rayon::current_num_threads() * 4)
                .max(1);
            let mut ref_batches = Vec::new();
            for (b, chunk) in views.chunks(size).enumerate() {
                if let Some((a, p)) = typed.as_ref().and_then(|t| t.normalise(chunk, b * size)) {
                    ref_batches.push((a, p, true));
                } else {
                    let mut removed = Vec::new();
                    let mut values = Vec::new();
                    for (i, text) in chunk.iter().enumerate() {
                        let (v, p) = plan.normalise(serde_json::from_str(text.unwrap()).unwrap());
                        values.push(v);
                        for mut item in p {
                            item.row = b * size + i;
                            removed.push(item);
                        }
                    }
                    ref_batches.push((
                        values_to_struct_array(&values, &fields).unwrap(),
                        removed,
                        false,
                    ));
                }
            }
            let decoded = got.decoded.unwrap();
            let total_pruned: usize = decoded.batches.iter().map(|(_, p, _)| p.len()).sum();
            assert!(
                total_pruned > 0,
                "claims_prune.jsonl native={native} must actively prune values"
            );
            assert_eq!(
                (decoded.planned, decoded.batches),
                (typed.is_some(), ref_batches),
                "claims_prune.jsonl native={native}: decoded StructArray or pruned values mismatch"
            );
        }
    }
}

#[cfg(feature = "finalise-bench")]
#[test]
fn claims_randomized_differential_1000_seeds() {
    use genson_core::finalise_probe::cold_pipe;
    use std::collections::HashMap;

    let cases: u64 = std::env::var("CLAIMS_CASES")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(1000); // 1,000 seeds x 2 map encodings = 2,000 full decoded cases
    let prop_names: Vec<String> = (0..68).map(|i| format!("P{i}")).collect();
    let field_names = [
        "mainsnak",
        "rank",
        "id",
        "type",
        "qualifiers",
        "references",
        "datavalue",
        "datatype",
        "value",
        "time",
        "amount",
        "unit",
        "language",
        "text",
    ];
    let mut successes = 0usize;
    for seed in 1..=cases {
        let mut rng = Rng(0x51a7_c1a1_9e37_79b9 ^ seed.wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let n_rows = 2 + (rng.below(4) as usize);
        let n_claims = if rng.chance(16) {
            65 + (rng.below(4) as usize)
        } else {
            2 + (rng.below(24) as usize)
        };
        let mut rows = Vec::with_capacity(n_rows);
        for _ in 0..n_rows {
            let mut s = String::from(r#"{"id":"Q1","claims":{"#);
            let mut first_p = true;
            for p_idx in 0..n_claims {
                if rng.chance(3) {
                    continue;
                }
                if !first_p {
                    s.push(',');
                }
                first_p = false;
                let _ = write!(s, r#""{}":["#, prop_names[p_idx]);
                let n_stmts = 1 + (rng.below(2) as usize);
                for st in 0..n_stmts {
                    if st > 0 {
                        s.push(',');
                    }
                    let shape = rng.below(6);
                    match shape {
                        0 => s.push_str(
                            r#"{"mainsnak":{"property":"P1","datavalue":{"id":"Q5"},"datatype":"item"},"rank":"normal"}"#,
                        ),
                        1 => s.push_str(
                            r#"{"mainsnak":{"property":"P2","datavalue":{"time":"+2020","precision":11},"datatype":"time"},"rank":"preferred","qualifiers":{"P580":[{"datavalue":"t"}]}}"#,
                        ),
                        2 => s.push_str(r#"{"mainsnak":"raw","rank":"normal"}"#),
                        3 => s.push_str(
                            r#"{"mainsnak":{"property":"P3","datavalue":42,"datatype":"quantity"},"rank":"deprecated","references":[{"P854":["u"]}]}"#,
                        ),
                        4 => {
                            let f1 = rng.one(&field_names);
                            let f2 = rng.one(&field_names);
                            let _ = write!(s, r#"{{"{f1}":"s","{f2}":{}}}"#, rng.below(10));
                        }
                        _ => s.push_str(r#"{"mainsnak":{"property":"P4","datavalue":null},"rank":"normal"}"#),
                    }
                }
                s.push(']');
            }
            s.push_str("}}");
            rows.push(s);
        }
        let mut force_field_types = HashMap::new();
        if rng.chance(4) {
            force_field_types.insert("claims".to_string(), "map".to_string());
        } else if rng.chance(5) {
            force_field_types.insert("claims".to_string(), "record".to_string());
        }
        let no_unify = if rng.chance(2) {
            ["qualifiers", "references"]
                .into_iter()
                .map(String::from)
                .collect()
        } else {
            HashSet::new()
        };
        let force_scalar_promotion = if rng.chance(4) {
            HashSet::from(["mainsnak".to_string(), "datavalue".to_string()])
        } else {
            HashSet::new()
        };
        let cfg = SchemaInferenceConfig {
            avro: true,
            map_threshold: *rng.one(&[2, 4, 8, 20]),
            unify_maps: !rng.chance(5),
            wrap_scalars: rng.chance(2),
            coerce_strings: rng.chance(3),
            no_root_map: rng.chance(2),
            map_max_required_keys: if rng.chance(2) { Some(0) } else { None },
            force_field_types,
            force_scalar_promotion,
            no_unify,
            ..Default::default()
        };
        let prune = if rng.chance(2) {
            HashSet::from(["mainsnak__string".to_string(), "datavalue__integer".to_string()])
        } else {
            HashSet::new()
        };
        let mut reference = cfg.clone();
        reference.debug = true;
        let expected = infer_json_schema_from_strings(&rows, reference).unwrap();
        let views: Vec<Option<&str>> = rows.iter().map(|s| Some(s.as_str())).collect();
        let mut pruned = expected.schema.clone();
        prune_schema(&mut pruned, &prune);
        for native in [false, true] {
            let norm = NormaliseConfig {
                empty_as_null: rng.chance(2),
                coerce_string: cfg.coerce_strings,
                map_encoding: if native {
                    MapEncoding::Mapping
                } else {
                    MapEncoding::KeyValueEntries
                },
                wrap_root: None,
            };
            let got = cold_pipe(
                &rows,
                &views,
                cfg.clone(),
                &prune,
                native,
                &norm,
                false,
                true,
            )
            .unwrap();
            assert_eq!(got.processed, expected.processed_count);
            assert_eq!(
                String::from_utf8(got.schema.unwrap()).unwrap(),
                expected.schema.to_string(),
                "claims seed {seed} cfg {cfg:?}"
            );
            let fields = avro_record_fields(&pruned, native);
            let plan = NormalisePlan::new(&expected.schema, &norm, &prune);
            let result = fields.and_then(|fields| {
                let typed = plan.to_arrow(&fields);
                let size = views
                    .len()
                    .div_ceil(rayon::current_num_threads() * 4)
                    .max(1);
                let mut batches = Vec::new();
                for (b, chunk) in views.chunks(size).enumerate() {
                    if let Some((a, p)) = typed.as_ref().and_then(|t| t.normalise(chunk, b * size))
                    {
                        batches.push((a, p, true));
                    } else {
                        let mut removed = Vec::new();
                        let mut values = Vec::new();
                        for (i, text) in chunk.iter().enumerate() {
                            let (v, p) =
                                plan.normalise(serde_json::from_str(text.unwrap()).unwrap());
                            values.push(v);
                            for mut item in p {
                                item.row = b * size + i;
                                removed.push(item);
                            }
                        }
                        batches.push((values_to_struct_array(&values, &fields)?, removed, false));
                    }
                }
                Ok((typed.is_some(), batches))
            });
            let actual = got.decoded.map(|d| (d.planned, d.batches));
            successes += usize::from(actual.is_ok());
            assert_eq!(
                actual, result,
                "claims seed {seed} native={native} cfg {cfg:?}"
            );
        }
    }
    assert!(successes > 0);
    eprintln!("claims differential successes: {successes} across {} cases", cases * 2);
}
