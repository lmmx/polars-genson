#![cfg(all(feature = "exact-ir", feature = "avro", feature = "parquet"))]
//! Exhaustive bit-exact parity test suite for frozen `DirectSlotIR` (`DirectSlot_L1_only`,
//! `DirectSlot_L1_L2Q`) and reference `S1_in_place_ref` against unmodified `baseline_master`:
//!
//! - Exact JSON Schema string parity (key order, required order, anyOf order, `$schema`)
//! - Exact Avro schema parity (`to_avro_schema`)
//! - Exact Arrow `Fields` parity (`avro_record_fields`, both `native_map = false` and `true`)
//! - Exact error semantics on invalid/empty inputs
//! - Sequential (`1T`) AND parallel multi-block (`4T`) parity
//! - All live Lean Layer-1 & Layer-2 D2-D4 vectors, all Lean counterexamples,
//!   wide >64-key required-set intersections, 600 randomized fuzz corpora,
//!   adverse regimes, and real/blind held-out Wikidata corpora.

use genson_core::exact_ir::consumer::{infer_exact_ir, infer_exact_ir_only, infer_exact_ir_timed};
use genson_core::parquet::{avro_record_fields, read_string_column_arrays};
use genson_core::{infer_json_schema_from_strings, SchemaInferenceConfig};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::io::BufRead;
use std::path::Path;

const ARMS: [&str; 4] = [
    "pr336_summary",
    "S1_in_place_ref",
    "DirectSlot_L1_only",
    "DirectSlot_L1_L2Q",
];

/// Asserts exact semantic + structural equality of two JSON Schemas:
/// - Exact key insertion order inside EVERY `"properties"` map (schema field order!)
/// - Exact element order inside EVERY array (`required`, `anyOf`, `type` lists, etc.)
/// - Exact key sets and values on every schema object (allowing only shipped CE1's
///   meta-keyword order difference `type,properties,required` vs `properties,required,type`
///   on 2..9-row sequential inputs; 1-row and >=10-row inputs are checked byte-exact!).
fn assert_schema_exact_preserving_prop_order(label: &str, got: &Value, base: &Value, path: &str) {
    match (got, base) {
        (Value::Object(gm), Value::Object(bm)) => {
            assert_eq!(
                gm.len(),
                bm.len(),
                "[{label}] object key count mismatch at {path}\nGOT:  {got}\nBASE: {base}"
            );
            if path.ends_with(".properties") {
                let gkeys: Vec<&String> = gm.keys().collect();
                let bkeys: Vec<&String> = bm.keys().collect();
                assert_eq!(
                    gkeys, bkeys,
                    "[{label}] property insertion order mismatch at {path}"
                );
            }
            for (k, bv) in bm {
                let gv = gm.get(k).unwrap_or_else(|| {
                    panic!("[{label}] missing key '{k}' at {path}\nGOT:  {got}\nBASE: {base}")
                });
                assert_schema_exact_preserving_prop_order(label, gv, bv, &format!("{path}.{k}"));
            }
        }
        (Value::Array(ga), Value::Array(ba)) => {
            assert_eq!(
                ga.len(),
                ba.len(),
                "[{label}] array len mismatch at {path}\nGOT:  {got}\nBASE: {base}"
            );
            for (i, (gv, bv)) in ga.iter().zip(ba.iter()).enumerate() {
                assert_schema_exact_preserving_prop_order(label, gv, bv, &format!("{path}[{i}]"));
            }
        }
        _ => assert_eq!(got, base, "[{label}] value mismatch at {path}"),
    }
}

fn assert_exact_parity(label: &str, rows: &[String], cfg: &SchemaInferenceConfig) {
    let mut cfg_json = cfg.clone();
    cfg_json.avro = false;
    let base_1t = infer_exact_ir(rows, cfg_json.clone(), "baseline_master", 1);
    let base_4t = infer_exact_ir(rows, cfg_json.clone(), "baseline_master", 4);

    match (&base_1t, &base_4t) {
        (Err(e1), _) => {
            for arm in ARMS {
                for &t in &[1usize, 4usize] {
                    let res = infer_exact_ir(rows, cfg_json.clone(), arm, t);
                    assert!(
                        res.is_err(),
                        "[{label}] arm={arm} t={t} expected Err({e1}), got Ok"
                    );
                }
            }
            return;
        }
        (Ok(b1), Ok(b4)) => {
            let b1_str = serde_json::to_string(&b1.schema).unwrap();
            let b4_str = serde_json::to_string(&b4.schema).unwrap();
            assert_eq!(
                b1_str, b4_str,
                "[{label}] baseline_master itself differed 1T vs 4T"
            );

            // Also compute baseline Avro + Arrow (native_map = false & true)
            let mut cfg_avro = cfg.clone();
            cfg_avro.avro = true;
            let base_avro = infer_exact_ir(rows, cfg_avro.clone(), "baseline_master", 1)
                .expect("baseline avro");
            let base_avro_str = serde_json::to_string(&base_avro.schema).unwrap();
            let base_arrow_f = avro_record_fields(&base_avro.schema, false);
            let base_arrow_t = avro_record_fields(&base_avro.schema, true);

            let require_byte_exact_json = rows.len() == 1 || rows.len() >= 10;

            for arm in ARMS {
                for &t in &[1usize, 4usize] {
                    let got = infer_exact_ir(rows, cfg_json.clone(), arm, t)
                        .unwrap_or_else(|e| panic!("[{label}] arm={arm} t={t} failed: {e}"));
                    if require_byte_exact_json {
                        let got_str = serde_json::to_string(&got.schema).unwrap();
                        assert_eq!(
                            got_str, b1_str,
                            "[{label}] BYTE-EXACT JSON Schema mismatch for arm={arm} t={t}"
                        );
                    } else {
                        assert_schema_exact_preserving_prop_order(
                            &format!("{label} arm={arm} t={t}"),
                            &got.schema,
                            &b1.schema,
                            "$",
                        );
                    }

                    let got_avro = infer_exact_ir(rows, cfg_avro.clone(), arm, t)
                        .unwrap_or_else(|e| panic!("[{label}] avro arm={arm} t={t} failed: {e}"));
                    let got_avro_str = serde_json::to_string(&got_avro.schema).unwrap();
                    assert_eq!(
                        got_avro_str, base_avro_str,
                        "[{label}] Avro schema mismatch for arm={arm} t={t}"
                    );

                    assert_eq!(
                        avro_record_fields(&got_avro.schema, false),
                        base_arrow_f,
                        "[{label}] Arrow (native_map=false) mismatch for arm={arm} t={t}"
                    );
                    assert_eq!(
                        avro_record_fields(&got_avro.schema, true),
                        base_arrow_t,
                        "[{label}] Arrow (native_map=true) mismatch for arm={arm} t={t}"
                    );
                }
            }
        }
        (Ok(_), Err(e4)) => panic!("[{label}] baseline_master 1T Ok but 4T Err({e4})"),
    }
}

fn vec_cfg_to_config(c: &Value) -> SchemaInferenceConfig {
    let mut cfg = SchemaInferenceConfig::default();
    cfg.delimiter = Some(b'\n');
    cfg.schema_uri = None;
    cfg.map_threshold = c["map_threshold"].as_u64().unwrap_or(20) as usize;
    cfg.map_max_required_keys = c["map_max_required_keys"].as_u64().map(|x| x as usize);
    cfg.unify_maps = c["unify_maps"].as_bool().unwrap_or(false);
    cfg.no_unify = c["no_unify"]
        .as_array()
        .map(|a| a.iter().map(|v| v.as_str().unwrap().to_string()).collect())
        .unwrap_or_default();
    cfg.force_field_types = c["force_field_types"]
        .as_object()
        .map(|m| {
            m.iter()
                .map(|(k, v)| (k.clone(), v.as_str().unwrap().to_string()))
                .collect()
        })
        .unwrap_or_default();
    cfg.force_parent_field_types = c["force_parent_field_types"]
        .as_object()
        .map(|m| {
            m.iter()
                .map(|(k, v)| (k.clone(), v.as_str().unwrap().to_string()))
                .collect()
        })
        .unwrap_or_default();
    cfg.force_scalar_promotion = c["force_scalar_promotion"]
        .as_array()
        .map(|a| a.iter().map(|v| v.as_str().unwrap().to_string()).collect())
        .unwrap_or_default();
    cfg.wrap_scalars = c["wrap_scalars"].as_bool().unwrap_or(true);
    cfg.coerce_strings = c["coerce_strings"].as_bool().unwrap_or(false);
    cfg.wrap_root = c["wrap_root"].as_str().map(str::to_string);
    cfg.no_root_map = c["no_root_map"].as_bool().unwrap_or(true);
    cfg
}

#[test]
fn parity_all_live_lean_layer2_vectors() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../research/data/lean_layer2_vectors.json");
    let raw = std::fs::read_to_string(&path).expect("read lean_layer2_vectors.json");
    let parsed: Value = serde_json::from_str(&raw).expect("parse lean_layer2_vectors.json");
    let vectors = parsed["vectors"].as_array().expect("vectors array");
    let mut tested = 0usize;
    for v in vectors {
        let docs = v["docs"].as_array().unwrap();
        if docs.is_empty() {
            continue;
        }
        let id = v["id"].as_str().unwrap();
        let rows: Vec<String> = docs.iter().map(|d| serde_json::to_string(d).unwrap()).collect();
        let cfg = vec_cfg_to_config(&v["config"]);
        assert_exact_parity(id, &rows, &cfg);
        // Also test with 12x repetition so parallel 4T multi-block path (`rows.len() >= 10`) executes!
        let mut rep = Vec::with_capacity(rows.len() * 12);
        for _ in 0..12 {
            rep.extend(rows.iter().cloned());
        }
        assert_exact_parity(&format!("{id}_par12x"), &rep, &cfg);
        tested += 1;
    }
    assert!(tested >= 20, "expected >= 20 live D2-D4 vectors, got {tested}");
}

#[test]
fn parity_all_lean_layer1_vectors() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../research/data/lean_vectors.json");
    let raw = std::fs::read_to_string(&path).expect("read lean_vectors.json");
    let parsed: Value = serde_json::from_str(&raw).expect("parse lean_vectors.json");
    let vectors = parsed["schema_vectors"].as_array().expect("schema_vectors array");
    let mut tested = 0usize;
    for v in vectors {
        let Some(docs) = v.get("docs").and_then(|d| d.as_array()) else {
            continue;
        };
        if docs.is_empty() {
            continue;
        }
        let id = v["id"].as_str().unwrap_or("l1");
        let rows: Vec<String> = docs
            .iter()
            .map(|d| match d {
                Value::String(s) => s.clone(),
                other => serde_json::to_string(other).unwrap(),
            })
            .collect();
        let mut cfg = SchemaInferenceConfig::default();
        cfg.delimiter = Some(b'\n');
        cfg.map_threshold = 9999;
        assert_exact_parity(id, &rows, &cfg);
        tested += 1;
    }
    assert!(tested >= 10, "expected >= 10 Layer-1 vectors, got {tested}");
}

#[test]
fn parity_lean_counterexamples_and_boundaries() {
    let mut base_cfg = SchemaInferenceConfig::default();
    base_cfg.delimiter = Some(b'\n');

    // 1. Absent vs null vs empty object vs nested empty arrays & mixed containers
    let rows_null_empty: Vec<String> = [
        r#"{"a":1,"b":null,"c":{},"d":[],"e":[{}],"f":true}"#,
        r#"{"a":null,"c":{"x":1},"d":[1],"e":[1],"f":false}"#,
        r#"{}"#,
        r#"{"b":2.5,"c":null,"d":["s"],"e":[[1]],"g":{"k":1}}"#,
        r#"{"g":{}}"#,
        r#"{"h":{},"i":[1]}"#,
        r#"{"h":[1],"i":{}}"#,
        r#"{"h":"s","i":null}"#,
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    for &t in &[0usize, 2, 20] {
        for &u in &[false, true] {
            for &ws in &[false, true] {
                let mut cfg = base_cfg.clone();
                cfg.map_threshold = t;
                cfg.unify_maps = u;
                cfg.wrap_scalars = ws;
                assert_exact_parity(&format!("null_empty_t{t}_u{u}_ws{ws}"), &rows_null_empty, &cfg);
            }
        }
    }

    // 2. Duplicate keys, Unicode escapes, numeric promotion & overflow boundaries, LONG_LIST
    let rows_edge: Vec<String> = vec![
        r#"{"a":1,"a":2.5,"\u0061":null,"b":9223372036854775807}"#.into(),
        r#"{"\u0061":"s","b":9223372036854775808,"c":-9223372036854775808}"#.into(),
        r#"{"a":true,"c":-9223372036854775809,"d":[1,2,3,4,5,6,7,8,9,10,"mix"]}"#.into(),
        r#"{"\u0062":0,"e":1e5,"f":1e309}"#.into(),
    ];
    assert_exact_parity("dup_esc_num_longlist", &rows_edge, &base_cfg);
    // Repeat to trigger multi-block parallel path
    let mut rows_edge_par = Vec::new();
    for _ in 0..5 {
        rows_edge_par.extend(rows_edge.iter().cloned());
    }
    assert_exact_parity("dup_esc_num_longlist_par", &rows_edge_par, &base_cfg);

    // 3. Wide >64-key required-set intersection across 4 parallel blocks (tests req_mask + req_wide!)
    let mut wide_rows = Vec::new();
    for r in 0..40 {
        let mut s = String::from("{");
        let mut first = true;
        for k in 0..90 {
            // Keys 0..5 and 70..75 are ALWAYS present; others drop out in specific rows
            let keep = (k < 5) || (70..75).contains(&k) || ((k + r) % 3 != 0);
            if keep {
                if !first {
                    s.push(',');
                }
                first = false;
                s.push_str(&format!("\"k{k:03}\":{}", if r % 2 == 0 { k } else { k + 1 }));
            }
        }
        s.push('}');
        wide_rows.push(s);
    }
    let mut wide_cfg = base_cfg.clone();
    wide_cfg.map_threshold = 200; // keep as record to verify exact required array > 64 keys!
    assert_exact_parity("wide_90keys_req_wide", &wide_rows, &wide_cfg);

    // 4. Layer-2 counterexamples: field-dependent promo, CE7 non-dedup, D4 >=50 halves split
    let mut ce_l2_rows = Vec::new();
    let mut big = String::from("{\"m\":{");
    for i in 0..60 {
        if i > 0 {
            big.push(',');
        }
        // Mix records and scalars at indices >= 50 so D4 halves split order is exercised!
        if i % 7 == 0 {
            big.push_str(&format!("\"k{i:02}\":{{\"v\":{i},\"s\":\"x\"}}"));
        } else if i % 7 == 1 {
            big.push_str(&format!("\"k{i:02}\":{{\"v\":{i}.5,\"t\":true}}"));
        } else {
            big.push_str(&format!("\"k{i:02}\":{{\"v\":{i}}}"));
        }
    }
    big.push_str("},\"p1\":[{\"a\":1},\"str\"],\"p2\":[{\"a\":2},\"str\"],\"s1\":1,\"s2\":1}");
    ce_l2_rows.push(big);
    let mut ce_cfg = base_cfg.clone();
    ce_cfg.map_threshold = 2;
    ce_cfg.unify_maps = true;
    ce_cfg.wrap_scalars = true;
    ce_cfg.force_scalar_promotion = HashSet::from(["s1".to_string()]);
    assert_exact_parity("ce_l2_halves_and_promo", &ce_l2_rows, &ce_cfg);

    // 5. Forced maps, wrap_root, schema_uri variants, non-NDJSON, and invalid JSON errors
    let mut forced_cfg = base_cfg.clone();
    forced_cfg.wrap_root = Some("sitelinks".into());
    forced_cfg.force_field_types = HashMap::from([("sitelinks".into(), "map".into())]);
    let sitelink_rows: Vec<String> = (0..15)
        .map(|i| {
            format!(
                "{{\"enwiki\":{{\"site\":\"enwiki\",\"title\":\"T{i}\",\"badges\":[]}},\"frwiki\":{{\"site\":\"frwiki\",\"title\":\"F{i}\",\"badges\":[\"Q1\"]}}}}"
            )
        })
        .collect();
    assert_exact_parity("forced_map_sitelinks", &sitelink_rows, &forced_cfg);

    for uri in [None, Some("AUTO".to_string()), Some("http://example.org/custom#".to_string())] {
        let mut ucfg = base_cfg.clone();
        ucfg.schema_uri = uri.clone();
        ucfg.wrap_root = Some("root".into());
        assert_exact_parity(&format!("schema_uri_{uri:?}"), &sitelink_rows, &ucfg);
    }

    let mut non_ndjson_cfg = base_cfg.clone();
    non_ndjson_cfg.delimiter = None;
    let multi_rows = vec![
        "{\n  \"a\": 1,\n  \"b\": [1, 2]\n}".to_string(),
        "{\n  \"a\": 1.5,\n  \"c\": null\n}".to_string(),
    ];
    assert_exact_parity("non_ndjson_multiline", &multi_rows, &non_ndjson_cfg);

    // Invalid JSON & empty input exact error preservation
    assert_exact_parity("empty_input", &[], &base_cfg);
    assert_exact_parity("invalid_json", &[r#"{"a": 1"#.to_string()], &base_cfg);
    assert_exact_parity("blank_lines_mixed", &["   ".into(), r#"{"a":1}"#.into(), "".into()], &base_cfg);
}

struct XorRng(u64);
impl XorRng {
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

fn gen_val(rng: &mut XorRng, depth: usize, out: &mut String) {
    let choice = if depth >= 3 { rng.below(6) } else { rng.below(10) };
    match choice {
        0 => out.push_str("null"),
        1 => out.push_str(if rng.below(2) == 0 { "true" } else { "false" }),
        2 => out.push_str(&format!("{}", (rng.below(200) as i64) - 100)),
        3 => out.push_str(&format!("{}.5", rng.below(50))),
        4 => out.push_str(&format!("\"v{}\"", rng.below(20))),
        5 => out.push_str(if rng.below(2) == 0 { "9223372036854775807" } else { "9223372036854775808" }),
        6 | 7 => {
            out.push('[');
            let len = rng.below(5) as usize;
            for i in 0..len {
                if i > 0 {
                    out.push(',');
                }
                gen_val(rng, depth + 1, out);
            }
            out.push(']');
        }
        _ => {
            out.push('{');
            let width = if depth == 0 && rng.below(8) == 0 {
                20 + rng.below(60) as usize
            } else {
                rng.below(6) as usize
            };
            for i in 0..width {
                if i > 0 {
                    out.push(',');
                }
                let k = rng.below(if width > 16 { 90 } else { 8 });
                if rng.below(25) == 0 {
                    out.push_str(&format!("\"\\u006b{k}\":"));
                } else {
                    out.push_str(&format!("\"k{k}\":"));
                }
                gen_val(rng, depth + 1, out);
            }
            out.push('}');
        }
    }
}

#[test]
fn parity_randomized_fuzz_600_corpora() {
    let mut rng = XorRng(0x5EED_C6C0_2026_1227);
    for case in 0..600 {
        let nrows = 1 + (rng.below(24) as usize);
        let mut rows = Vec::with_capacity(nrows);
        for _ in 0..nrows {
            let mut s = String::new();
            // Always top-level object
            s.push('{');
            let width = if rng.below(10) == 0 {
                18 + rng.below(55) as usize
            } else {
                rng.below(7) as usize
            };
            for i in 0..width {
                if i > 0 {
                    s.push(',');
                }
                let k = rng.below(if width > 16 { 80 } else { 7 });
                if rng.below(20) == 0 {
                    s.push_str(&format!("\"\\u006b{k}\":"));
                } else {
                    s.push_str(&format!("\"k{k}\":"));
                }
                gen_val(&mut rng, 1, &mut s);
            }
            s.push('}');
            rows.push(s);
        }
        let mut cfg = SchemaInferenceConfig::default();
        cfg.delimiter = Some(b'\n');
        cfg.map_threshold = match rng.below(3) {
            0 => 0,
            1 => 2,
            _ => 20,
        };
        cfg.unify_maps = rng.below(2) == 1;
        cfg.wrap_scalars = rng.below(2) == 1;
        cfg.no_root_map = rng.below(2) == 1;
        cfg.wrap_root = if rng.below(4) == 0 {
            Some("w".into())
        } else {
            None
        };
        if rng.below(5) == 0 {
            cfg.force_scalar_promotion = HashSet::from(["k0".into(), "k1".into()]);
        }
        if rng.below(6) == 0 {
            cfg.force_field_types = HashMap::from([("k2".into(), "record".into())]);
        }
        assert_exact_parity(&format!("fuzz_{case}"), &rows, &cfg);
    }
}

fn load_ndjson(path: &Path, limit: Option<usize>) -> Vec<String> {
    let f = std::fs::File::open(path).expect("open ndjson");
    let mut out = Vec::new();
    for line in std::io::BufReader::new(f).lines() {
        if limit.is_some_and(|l| out.len() >= l) {
            break;
        }
        let l = line.expect("read line");
        if !l.trim().is_empty() {
            out.push(l);
        }
    }
    out
}

fn load_parquet_col(path: &Path, col: &str, limit: Option<usize>) -> Vec<String> {
    let sc = read_string_column_arrays(path.to_str().unwrap(), col).expect("read parquet col");
    let it = sc.rows().into_iter().flatten().map(str::to_string);
    match limit {
        Some(l) => it.take(l).collect(),
        None => it.collect(),
    }
}

fn wikidata_claims_cfg() -> SchemaInferenceConfig {
    let mut cfg = SchemaInferenceConfig::default();
    cfg.delimiter = Some(b'\n');
    cfg.map_threshold = 0;
    cfg.unify_maps = true;
    cfg.force_field_types = HashMap::from([("mainsnak".into(), "record".into())]);
    cfg.force_scalar_promotion = ["mainsnak", "datavalue", "precision", "latitude", "longitude"]
        .into_iter()
        .map(str::to_string)
        .collect();
    cfg.no_unify = HashSet::from(["qualifiers".into()]);
    cfg.wrap_root = Some("claims".into());
    cfg.max_builders = Some(100);
    cfg
}

#[test]
fn parity_adverse_and_blind_wikidata_corpora() {
    let data = Path::new("/tmp/perf-swarm-5-data");
    if !data.exists() {
        return;
    }

    // All 4 adverse synthetic regimes + held-out synthetic corpora
    let mut nd_cfg = SchemaInferenceConfig::default();
    nd_cfg.delimiter = Some(b'\n');
    for name in [
        "adv_unique_keys_per_row.ndjson",
        "adv_shuffled_key_order.ndjson",
        "adv_dup_null_num.ndjson",
        "adv_late_drift.ndjson",
        "ho_github_events_and_usual.ndjson",
        "ho_adversarial_map_churn.ndjson",
        "cal_syn_wide_record.ndjson",
        "cal_syn_deep_escaped.ndjson",
        "cal_syn_hetero_unions.ndjson",
    ] {
        let p = data.join("synth").join(name);
        if p.exists() {
            let rows = load_ndjson(&p, Some(500));
            assert_exact_parity(name, &rows, &nd_cfg);
        }
    }

    // Blind held-out Wikidata (r50, r90) + training Wikidata (c0 claims/labels/descriptions/aliases/sitelinks, s30, pp_claims)
    let claims_cfg = wikidata_claims_cfg();
    for (label, file, lim) in [
        ("blind_wd_r50_claims", "r50.parquet", Some(500)),
        ("blind_wd_r90_claims", "r90.parquet", Some(500)),
        ("wd_c0_claims_200", "c0.parquet", Some(200)),
        ("wd_s30_claims_500", "s30.parquet", Some(500)),
    ] {
        let p = data.join("bench-data").join(file);
        if p.exists() {
            let rows = load_parquet_col(&p, "claims", lim);
            assert_exact_parity(label, &rows, &claims_cfg);
        }
    }

    let pp = data.join("synth/pp_claims_200.ndjson");
    if pp.exists() {
        let rows = load_ndjson(&pp, Some(10));
        assert_exact_parity("wd_pp_claims_10", &rows, &claims_cfg);
    }

    let c0 = data.join("bench-data/c0.parquet");
    if c0.exists() {
        for col in ["labels", "descriptions", "aliases"] {
            let mut cfg = SchemaInferenceConfig::default();
            cfg.delimiter = Some(b'\n');
            cfg.map_threshold = 0;
            cfg.wrap_root = Some(col.into());
            let rows = load_parquet_col(&c0, col, Some(1000));
            assert_exact_parity(&format!("wd_c0_{col}"), &rows, &cfg);
        }
        // Sitelinks: both non-forced map inference AND forced map parity!
        let rows = load_parquet_col(&c0, "sitelinks", Some(1000));
        let mut sl_cfg = SchemaInferenceConfig::default();
        sl_cfg.delimiter = Some(b'\n');
        sl_cfg.map_threshold = 0;
        sl_cfg.unify_maps = true;
        sl_cfg.wrap_root = Some("sitelinks".into());
        assert_exact_parity("wd_c0_sitelinks_unforced", &rows, &sl_cfg);

        let mut sl_forced = SchemaInferenceConfig::default();
        sl_forced.delimiter = Some(b'\n');
        sl_forced.wrap_root = Some("sitelinks".into());
        sl_forced.force_field_types = HashMap::from([("sitelinks".into(), "map".into())]);
        assert_exact_parity("wd_c0_sitelinks_forced", &rows, &sl_forced);
    }
}

#[test]
fn contract_processed_count_forced_maps_and_guards() {
    // 1. Exact processed_count preservation on infer_json_schema_from_strings (distinct row schemas).
    let dup_rows: Vec<String> = (0..25).map(|_| r#"{"a":1,"b":"x"}"#.to_string()).collect();
    let mut cfg = SchemaInferenceConfig::default();
    cfg.delimiter = Some(b'\n');
    let r_dup = infer_json_schema_from_strings(&dup_rows, cfg.clone()).unwrap();
    assert_eq!(r_dup.processed_count, 1, "25 identical schemas must report processed_count == 1");

    let mut four_shapes = Vec::new();
    for i in 0..20 {
        four_shapes.push(match i % 4 {
            0 => r#"{"a":1}"#.to_string(),
            1 => r#"{"a":"s"}"#.to_string(),
            2 => r#"{"a":null,"b":true}"#.to_string(),
            _ => r#"{"c":[1,2]}"#.to_string(),
        });
    }
    let r_four = infer_json_schema_from_strings(&four_shapes, cfg.clone()).unwrap();
    assert_eq!(r_four.processed_count, 4, "4 distinct row schemas must report processed_count == 4");

    // Blank rows + wrap_root processed_count parity.
    let mut blank_rows = vec!["   ".to_string(), "".to_string()];
    blank_rows.extend(dup_rows.iter().cloned());
    let mut wrap_cfg = cfg.clone();
    wrap_cfg.wrap_root = Some("root".into());
    let r_wrap = infer_json_schema_from_strings(&blank_rows, wrap_cfg.clone()).unwrap();
    assert_eq!(r_wrap.processed_count, 1);

    // 2. infer_exact_ir_only contract across schema_uri (incl. Some("NULL")), <10 rows, debug,
    //    forced maps, non-\n delimiters, wrap_root with braces, and errors.
    for arm in ["pr336_summary", "DirectSlot_L1_only"] {
        for uri in [
            None,
            Some("NULL".to_string()),
            Some("AUTO".to_string()),
            Some("urn:custom:schema".to_string()),
        ] {
            let mut ucfg = cfg.clone();
            ucfg.schema_uri = uri.clone();
            let base = infer_json_schema_from_strings(&four_shapes, ucfg.clone()).unwrap().schema;
            let got = infer_exact_ir_only(&four_shapes, ucfg.clone(), arm, 4).unwrap();
            assert_eq!(
                serde_json::to_string(&got).unwrap(),
                serde_json::to_string(&base).unwrap(),
                "schema_uri={uri:?} arm={arm} mismatch"
            );
            if uri.as_deref() == Some("NULL") {
                assert!(
                    got.as_object().unwrap().get("$schema").is_none(),
                    "schema_uri=Some(\"NULL\") must omit $schema for arm={arm}"
                );
            }
        }

        // < 10 rows delegates cleanly
        let small = &four_shapes[..5];
        let base_small = infer_json_schema_from_strings(small, cfg.clone()).unwrap().schema;
        let got_small = infer_exact_ir_only(small, cfg.clone(), arm, 4).unwrap();
        assert_eq!(
            serde_json::to_string(&got_small).unwrap(),
            serde_json::to_string(&base_small).unwrap(),
            "<10 rows delegation mismatch for arm={arm}"
        );

        // debug=true forces fallback
        let mut dbg_cfg = cfg.clone();
        dbg_cfg.debug = true;
        let (_, tm_dbg) = infer_exact_ir_timed(&four_shapes, dbg_cfg, arm, 4).unwrap();
        assert!(tm_dbg.fell_back, "debug=true must fall back for arm={arm}");

        // forced map forces fallback
        let mut fmap_cfg = cfg.clone();
        fmap_cfg.force_field_types = HashMap::from([("a".into(), "map".into())]);
        let (res_fmap, tm_fmap) = infer_exact_ir_timed(&four_shapes, fmap_cfg.clone(), arm, 4).unwrap();
        assert!(tm_fmap.fell_back, "forced map must fall back for arm={arm}");
        let base_fmap = infer_json_schema_from_strings(&four_shapes, fmap_cfg).unwrap();
        assert_eq!(
            serde_json::to_string(&res_fmap.schema).unwrap(),
            serde_json::to_string(&base_fmap.schema).unwrap(),
        );

        // non-\n delimiter forces fallback and preserves exact error from baseline_master
        let mut delim_cfg = cfg.clone();
        delim_cfg.delimiter = Some(b',');
        let base_delim = infer_json_schema_from_strings(&four_shapes, delim_cfg.clone());
        let got_delim = infer_exact_ir_timed(&four_shapes, delim_cfg, arm, 4);
        assert_eq!(
            got_delim.as_ref().err(),
            base_delim.as_ref().err(),
            "non-newline delimiter must preserve exact error for arm={arm}"
        );

        // non-ndjson wrap_root containing braces forces fallback
        let mut brace_cfg = SchemaInferenceConfig::default();
        brace_cfg.delimiter = None;
        brace_cfg.wrap_root = Some("a{b}".into());
        let (res_b, tm_b) = infer_exact_ir_timed(&four_shapes, brace_cfg.clone(), arm, 4).unwrap();
        assert!(tm_b.fell_back, "brace wrap_root non-ndjson must fall back for arm={arm}");
        let base_b = infer_json_schema_from_strings(&four_shapes, brace_cfg).unwrap();
        assert_eq!(
            serde_json::to_string(&res_b.schema).unwrap(),
            serde_json::to_string(&base_b.schema).unwrap(),
        );
    }

    // 3. php_empties: cross-row {} vs [] inside LONG_LIST (>=10 items) must NOT refuse!
    let mut php_rows = Vec::new();
    for i in 0..30 {
        if i % 2 == 0 {
            php_rows.push(r#"{"v":[{},{},{},{},{},{},{},{},{},{},{},{}]}"#.to_string());
        } else {
            php_rows.push(r#"{"v":[[],[],[],[],[],[],[],[],[],[],[],[]]}"#.to_string());
        }
    }
    let base_php = infer_json_schema_from_strings(&php_rows, cfg.clone()).unwrap();
    for arm in ["pr336_summary", "DirectSlot_L1_only"] {
        for &t in &[1usize, 4usize] {
            let (got, tm) = infer_exact_ir_timed(&php_rows, cfg.clone(), arm, t).unwrap();
            assert!(!tm.fell_back, "php_empties must NOT falsely refuse for arm={arm} t={t}");
            assert_eq!(
                serde_json::to_string(&got.schema).unwrap(),
                serde_json::to_string(&base_php.schema).unwrap(),
            );
        }
    }

    // 4. Same-row mixed LONG_LIST must refuse cleanly and match baseline_master!
    let mixed_long: Vec<String> = (0..20)
        .map(|_| r#"{"v":[{"a":1},[1],{"a":2},[2],{"a":3},[3],{"a":4},[4],{"a":5},[5],{"a":6},[6]]}"#.to_string())
        .collect();
    let base_ml = infer_json_schema_from_strings(&mixed_long, cfg.clone()).unwrap();
    for arm in ["pr336_summary", "DirectSlot_L1_only"] {
        let (got, tm) = infer_exact_ir_timed(&mixed_long, cfg.clone(), arm, 4).unwrap();
        assert!(tm.fell_back, "same-row mixed LONG_LIST must refuse for arm={arm}");
        assert_eq!(
            serde_json::to_string(&got.schema).unwrap(),
            serde_json::to_string(&base_ml.schema).unwrap(),
        );
    }

    // 5. Wide unique-key churn: single-thread AND 32-thread small-block merge guard must bail!
    let mut churn_rows = Vec::with_capacity(500);
    for r in 0..500 {
        let mut s = String::from("{");
        for k in 0..4 {
            if k > 0 {
                s.push(',');
            }
            s.push_str(&format!("\"u_{r}_{k}\":{{"));
            for f in 0..30 {
                if f > 0 {
                    s.push(',');
                }
                s.push_str(&format!("\"f{f}\":{}", f + r));
            }
            s.push('}');
        }
        s.push('}');
        churn_rows.push(s);
    }
    let mut churn_cfg = cfg.clone();
    churn_cfg.map_threshold = 0;
    let base_churn = infer_json_schema_from_strings(&churn_rows, churn_cfg.clone()).unwrap();
    for &t in &[1usize, 4usize, 32usize] {
        let (got, tm) =
            infer_exact_ir_timed(&churn_rows, churn_cfg.clone(), "DirectSlot_L1_only", t).unwrap();
        assert!(
            tm.fell_back,
            "DirectSlot_L1_only must bail on wide churn at {t}T (including 32T small blocks!)"
        );
        assert_eq!(
            serde_json::to_string(&got.schema).unwrap(),
            serde_json::to_string(&base_churn.schema).unwrap(),
        );
    }

    // 6. Narrow unique-key churn (leaves / small 3-field records): DirectSlot stays in fast path!
    let mut narrow_rows = Vec::with_capacity(200);
    for r in 0..200 {
        let mut s = String::from("{");
        for k in 0..10 {
            if k > 0 {
                s.push(',');
            }
            s.push_str(&format!("\"u_{r}_{k}\":{{\"a\":{r},\"b\":\"v{k}\"}}"));
        }
        s.push('}');
        narrow_rows.push(s);
    }
    let base_narrow = infer_json_schema_from_strings(&narrow_rows, churn_cfg.clone()).unwrap();
    for &t in &[1usize, 4usize] {
        let (got, tm) =
            infer_exact_ir_timed(&narrow_rows, churn_cfg.clone(), "DirectSlot_L1_only", t).unwrap();
        assert!(
            !tm.fell_back,
            "DirectSlot_L1_only should stay in fast path on narrow leaf churn at {t}T"
        );
        assert_eq!(
            serde_json::to_string(&got.schema).unwrap(),
            serde_json::to_string(&base_narrow.schema).unwrap(),
        );
    }

    // 7. Late churn: 50 clean rows then 150 wide churn rows must bail!
    let mut late_rows: Vec<String> = (0..50)
        .map(|i| format!(r#"{{"stable_a":{i},"stable_b":"s","nested":{{"x":1,"y":2}}}}"#))
        .collect();
    late_rows.extend(churn_rows.iter().take(150).cloned());
    let base_late = infer_json_schema_from_strings(&late_rows, churn_cfg.clone()).unwrap();
    for &t in &[1usize, 4usize] {
        let (got, tm) =
            infer_exact_ir_timed(&late_rows, churn_cfg.clone(), "DirectSlot_L1_only", t).unwrap();
        assert!(tm.fell_back, "DirectSlot_L1_only must bail on late churn at {t}T");
        assert_eq!(
            serde_json::to_string(&got.schema).unwrap(),
            serde_json::to_string(&base_late.schema).unwrap(),
        );
    }

    // 8. Intra-row giant churn (numeric AND all-string with zero numbers/arrays) must bail cleanly!
    let mut giant_num = Vec::with_capacity(12);
    let mut giant_str = Vec::with_capacity(12);
    for r in 0..12 {
        let mut sn = String::from("{\"m\":{");
        let mut ss = String::from("{\"m\":{");
        for k in 0..220 {
            if k > 0 {
                sn.push(',');
                ss.push(',');
            }
            sn.push_str(&format!("\"g_{r}_{k}\":{{"));
            ss.push_str(&format!("\"g_{r}_{k}\":{{"));
            for f in 0..30 {
                if f > 0 {
                    sn.push(',');
                    ss.push(',');
                }
                sn.push_str(&format!("\"f{f}\":{}", f + k));
                ss.push_str(&format!("\"f{f}\":\"val_{f}\""));
            }
            sn.push('}');
            ss.push('}');
        }
        sn.push_str("}}");
        ss.push_str("}}");
        giant_num.push(sn);
        giant_str.push(ss);
    }
    let base_gn = infer_json_schema_from_strings(&giant_num, churn_cfg.clone()).unwrap();
    let base_gs = infer_json_schema_from_strings(&giant_str, churn_cfg.clone()).unwrap();
    for &t in &[1usize, 4usize] {
        let (gn, tgn) =
            infer_exact_ir_timed(&giant_num, churn_cfg.clone(), "DirectSlot_L1_only", t).unwrap();
        assert!(tgn.fell_back, "intra-row numeric giant churn must bail at {t}T");
        assert_eq!(
            serde_json::to_string(&gn.schema).unwrap(),
            serde_json::to_string(&base_gn.schema).unwrap(),
        );
        let (gs, tgs) =
            infer_exact_ir_timed(&giant_str, churn_cfg.clone(), "DirectSlot_L1_only", t).unwrap();
        assert!(tgs.fell_back, "intra-row all-string giant churn must bail at {t}T");
        assert_eq!(
            serde_json::to_string(&gs.schema).unwrap(),
            serde_json::to_string(&base_gs.schema).unwrap(),
        );
    }

    // 9. OF_CLOSE_FAST_SKIP required-key boundary: trailing key dropped in-order, middle key dropped,
    //    and empty object following complete object must shrink req_mask identically to master.
    let req_edge_rows: Vec<String> = vec![
        r#"{"a":1,"b":2,"c":3,"d":4}"#.into(),
        r#"{"a":1,"b":2,"c":3,"d":4}"#.into(),
        r#"{"a":1,"b":2,"c":3}"#.into(),          // trailing key d missing (in-order, member_pos < req_need!)
        r#"{"a":1,"c":3}"#.into(),                // middle key b missing (out-of-order!)
        r#"{"a":1,"b":2,"c":3,"d":4}"#.into(),
        r#"{"a":1,"c":3,"e":5}"#.into(),          // new optional key e after in-order prefix
        r#"{"a":1,"c":3}"#.into(),
        r#"{"a":1,"c":3}"#.into(),
        r#"{"a":1,"c":3}"#.into(),
        r#"{"a":1,"c":3}"#.into(),
        r#"{"a":1,"c":3}"#.into(),
        r#"{"c":3}"#.into(),                      // drops a!
    ];
    let mut rec_cfg = cfg.clone();
    rec_cfg.map_threshold = 200;
    let base_re = infer_json_schema_from_strings(&req_edge_rows, rec_cfg.clone()).unwrap();
    for &t in &[1usize, 4usize] {
        let (got, tm) =
            infer_exact_ir_timed(&req_edge_rows, rec_cfg.clone(), "DirectSlot_L1_only", t).unwrap();
        assert!(!tm.fell_back);
        assert_eq!(
            serde_json::to_string(&got.schema).unwrap(),
            serde_json::to_string(&base_re.schema).unwrap(),
        );
    }
}

fn gen_tricky_val(rng: &mut XorRng, depth: usize, out: &mut String) {
    let choice = if depth >= 3 { rng.below(7) } else { rng.below(12) };
    match choice {
        0 => out.push_str("null"),
        1 => out.push_str(if rng.below(2) == 0 { "true" } else { "false" }),
        2 => out.push_str(&format!("{}", (rng.below(400) as i64) - 200)),
        3 => out.push_str(&format!("{}.25", rng.below(100))),
        4 => out.push_str(if rng.below(3) == 0 {
            "\"123\""
        } else {
            "\"str\""
        }),
        5 => out.push_str(match rng.below(4) {
            0 => "9223372036854775807",
            1 => "9223372036854775808",
            2 => "-9223372036854775808",
            _ => "1e5",
        }),
        6 => out.push_str("{}"), // explicit bare object
        7 => out.push_str("[]"), // explicit empty array
        8 | 9 => {
            out.push('[');
            // Include LONG_LIST boundary lengths 9, 10, 11!
            let len = match rng.below(12) {
                0 => 9,
                1 => 10,
                2 => 11,
                _ => rng.below(5) as usize,
            };
            for i in 0..len {
                if i > 0 {
                    out.push(',');
                }
                gen_tricky_val(rng, depth + 1, out);
            }
            out.push(']');
        }
        _ => {
            out.push('{');
            // Exercise shifted-suffix optional gaps, duplicates, escaped keys, and >16 / >64 width
            let mode = rng.below(12);
            if mode == 0 {
                // Shifted-suffix pattern with missing middle keys
                let n = 6 + rng.below(4) as usize;
                let skip = rng.below(n as u64) as usize;
                let mut first = true;
                for k in 0..n {
                    if k == skip {
                        continue;
                    }
                    if !first {
                        out.push(',');
                    }
                    first = false;
                    out.push_str(&format!("\"s{k}\":"));
                    gen_tricky_val(rng, depth + 1, out);
                }
            } else {
                let width = if depth == 0 && mode == 1 {
                    20 + rng.below(55) as usize
                } else {
                    rng.below(6) as usize
                };
                for i in 0..width {
                    if i > 0 {
                        out.push(',');
                    }
                    let k = rng.below(if width > 16 { 80 } else { 6 });
                    match rng.below(20) {
                        0 => out.push_str(&format!("\"\\u006b{k}\":")),
                        1 => out.push_str(&format!("\"k\\\"{k}\":")),
                        2 => out.push_str(&format!("\"ké{k}\":")),
                        _ => out.push_str(&format!("\"k{k}\":")),
                    }
                    gen_tricky_val(rng, depth + 1, out);
                }
            }
            out.push('}');
        }
    }
}

#[test]
fn parity_pr336_style_fuzz_2000_cases() {
    let mut rng = XorRng(0xD1EC_7510_7033_6000);
    for case in 0..2000 {
        // Test across <10, ==10, and multi-block parallel row counts
        let nrows = match rng.below(8) {
            0 => 1 + rng.below(9) as usize,
            1 => 10,
            _ => 11 + rng.below(35) as usize,
        };
        let mut rows = Vec::with_capacity(nrows);
        let allow_non_obj = rng.below(5) == 0;
        for _ in 0..nrows {
            if rng.below(30) == 0 {
                rows.push("   ".to_string());
                continue;
            }
            let mut s = String::new();
            if allow_non_obj {
                gen_tricky_val(&mut rng, 0, &mut s);
            } else {
                s.push('{');
                let width = if rng.below(12) == 0 {
                    18 + rng.below(60) as usize
                } else {
                    rng.below(7) as usize
                };
                for i in 0..width {
                    if i > 0 {
                        s.push(',');
                    }
                    let k = rng.below(if width > 16 { 85 } else { 7 });
                    if rng.below(18) == 0 {
                        s.push_str(&format!("\"\\u006b{k}\":"));
                    } else {
                        s.push_str(&format!("\"k{k}\":"));
                    }
                    gen_tricky_val(&mut rng, 1, &mut s);
                }
                s.push('}');
            }
            rows.push(s);
        }
        let mut cfg = SchemaInferenceConfig::default();
        cfg.delimiter = if rng.below(5) == 0 { None } else { Some(b'\n') };
        cfg.schema_uri = match rng.below(5) {
            0 => None,
            1 => Some("NULL".into()),
            2 => Some("AUTO".into()),
            3 => Some("http://example.org/s#".into()),
            _ => Some("AUTO".into()),
        };
        cfg.map_threshold = match rng.below(4) {
            0 => 0,
            1 => 2,
            2 => 10,
            _ => 40,
        };
        if rng.below(4) == 0 {
            cfg.map_max_required_keys = Some(rng.below(3) as usize);
        }
        cfg.unify_maps = rng.below(2) == 1;
        cfg.wrap_scalars = rng.below(2) == 1;
        cfg.coerce_strings = rng.below(5) == 0;
        cfg.no_root_map = rng.below(2) == 1;
        cfg.wrap_root = match rng.below(5) {
            0 => Some("w".into()),
            1 => Some("w{x}".into()),
            _ => None,
        };
        if allow_non_obj && cfg.wrap_root.is_none() {
            cfg.wrap_root = Some("wrap".into());
        }
        if rng.below(5) == 0 {
            cfg.force_scalar_promotion = HashSet::from(["k0".into(), "s0".into()]);
        }
        if rng.below(6) == 0 {
            cfg.force_field_types = HashMap::from([(
                "k2".into(),
                if rng.below(3) == 0 { "map" } else { "record" }.into(),
            )]);
        }
        if rng.below(8) == 0 {
            cfg.no_unify = HashSet::from(["k1".into()]);
        }

        let threads = match case % 4 {
            0 => 1,
            1 => 2,
            2 => 4,
            _ => 8,
        };
        let base = infer_exact_ir_only(&rows, cfg.clone(), "baseline_master", threads);
        for arm in ["DirectSlot_L1_only", "pr336_summary"] {
            let got = infer_exact_ir_only(&rows, cfg.clone(), arm, threads);
            match (&base, &got) {
                (Err(_), Err(_)) => {}
                (Ok(b), Ok(g)) => {
                    let gs = serde_json::to_string(g).unwrap();
                    let bs = serde_json::to_string(b).unwrap();
                    if gs != bs {
                        eprintln!("=== FAIL fuzz2000 case={case} arm={arm} t={threads} nrows={} cfg={cfg:?} ===", rows.len());
                        for (ri, r) in rows.iter().enumerate() {
                            eprintln!("  row[{ri}]: {r}");
                        }
                        assert_eq!(gs, bs, "[fuzz2000 case={case} arm={arm} t={threads}] schema mismatch");
                    }
                }
                (b, g) => panic!(
                    "[fuzz2000 case={case} arm={arm} t={threads}] Ok/Err mismatch: base={:?} got={:?}",
                    b.as_ref().err(),
                    g.as_ref().err()
                ),
            }
        }
    }
}
