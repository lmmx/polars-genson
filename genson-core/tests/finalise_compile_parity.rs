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
fn parity_direct_semantic_correction_segregation() {
    // Under semantics-preserving builds (default, C1, C2, C3), `{"type": ["null", "array"], "items": {}}`
    // MUST stay untyped -> GENERIC_TYPE -> Arrow Boolean (`List(Boolean)`).
    // Under `compile-semantic-corrections`, `core.rs:289` is fixed -> `{"type": "null"}` -> `List(Null)`.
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
    if cfg!(feature = "compile-semantic-corrections") {
        assert!(
            a_dt.contains("Null"),
            "expected List(Null) under compile-semantic-corrections, got {a_dt}"
        );
    } else {
        assert!(
            a_dt.contains("Boolean"),
            "expected shipped List(Boolean) bug preserved, got {a_dt}"
        );
    }
}

/// Exercise actual C3 lowering (not a second conversion of C2's emitted Value).
#[cfg(all(feature = "finalise-bench", feature = "compile-direct-arrow"))]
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
    let mut hits = 0;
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
            hits += usize::from(got.direct);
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
    assert!(hits > 0 && successes > 0);
    eprintln!(
        "direct {hits}, successful decodes {successes} across {} cases",
        cases * 2
    );
}

#[cfg(all(feature = "finalise-bench", feature = "compile-direct-arrow"))]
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
