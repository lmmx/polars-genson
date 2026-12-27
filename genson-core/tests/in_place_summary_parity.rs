//! Exact parity and differential fuzz suite for `--features in-place-summary`.
//!
//! Compares the opt-in `in-place-summary` fast path (`infer_json_schema_from_strings`)
//! and research arms against the unmodified shipped baseline (`infer_baseline_bypass`
//! via `run_infer_arm("baseline", ...)`). Zero `unsafe`.
//!
//! Note on `processed_count`: `in-place-summary` reports `non_empty_rows` (matching
//! sequential `genson-core` semantics) rather than the hash-deduplicated count produced
//! by `process_json_strings_interned`. These tests assert exact JSON Schema and Avro
//! Schema string equality (key order included) and exact error parity (`is_err()`).

#![cfg(feature = "merge-research")]

use genson_core::genson_rs::merge_research::run_infer_arm;
use genson_core::{infer_json_schema_from_strings, SchemaInferenceConfig};

fn assert_parity_both(rows: &[String], cfg: SchemaInferenceConfig, label: &str) {
    let base = run_infer_arm("baseline", rows, cfg.clone(), 4);
    let cand = infer_json_schema_from_strings(rows, cfg.clone());
    match (base, cand) {
        (Ok(b), Ok(c)) => {
            assert_eq!(
                b.schema.to_string(),
                c.schema.to_string(),
                "JSON/Avro schema mismatch on {label}"
            );
        }
        (Err(_), Err(_)) => {}
        (Ok(b), Err(e)) => panic!("baseline succeeded but candidate failed on {label}: {e}; base={}", b.schema),
        (Err(e), Ok(c)) => panic!("baseline failed ({e}) but candidate succeeded on {label}: {}", c.schema),
    }
}

fn pad_to_parallel(mut rows: Vec<String>) -> Vec<String> {
    if rows.len() < 12 && !rows.is_empty() {
        let base_len = rows.len();
        let mut i = 0;
        while rows.len() < 12 {
            rows.push(rows[i % base_len].clone());
            i += 1;
        }
    }
    rows
}

fn cfg_ndjson() -> SchemaInferenceConfig {
    let mut cfg = SchemaInferenceConfig::default();
    cfg.delimiter = Some(b'\n');
    cfg
}

#[test]
fn edge_empty_objects_and_blank_rows() {
    let mut rows = vec!["   ".to_string(); 12];
    rows.push("{}".to_string());
    rows.push("  \n  ".to_string());
    assert_parity_both(&rows, cfg_ndjson(), "leading_blank_then_empty_obj");

    // Leading all-blank chunk followed by non-empty wrapped rows
    let mut wrapped_rows = vec![" ".to_string(); 16];
    for i in 0..8 {
        wrapped_rows.push(format!(r#"{{"k": {i}, "v": "s"}}"#));
    }
    let mut cfg = cfg_ndjson();
    cfg.wrap_root = Some("payload".to_string());
    assert_parity_both(&wrapped_rows, cfg, "leading_blank_chunk_wrap_root");

    // All-blank rows
    let all_blank = vec!["   ".to_string(); 16];
    assert_parity_both(&all_blank, cfg_ndjson(), "all_blank_rows");
}

#[test]
fn edge_wrap_root_variants_and_braces() {
    let scalars = pad_to_parallel(vec![
        "1".into(),
        "2.5".into(),
        "\"hi\"".into(),
        "true".into(),
        "null".into(),
        "[1, 2]".into(),
        r#"{"a": 1}"#.into(),
    ]);
    for &delim in &[None, Some(b'\n')] {
        for wrap in ["claims", "a{b}", "x}y"] {
            let mut cfg = SchemaInferenceConfig::default();
            cfg.delimiter = delim;
            cfg.wrap_root = Some(wrap.to_string());
            assert_parity_both(&scalars, cfg, &format!("wrap_{wrap}_delim_{delim:?}"));
        }
    }
}

#[test]
fn edge_escaped_keys_and_unicode() {
    let rows = pad_to_parallel(vec![
        r#"{"a\nb": 1, "c\"d": "x", "e\\f": true, "\u00e9": 2.5, "\uD83D\uDE00": null}"#.into(),
        r#"{"\u00e9": 3, "a\nb": "str", "plain": [1, "\uD83D\uDE00"]}"#.into(),
        r#"{"c\"d": 4, "\u00e9": true}"#.into(),
    ]);
    assert_parity_both(&rows, cfg_ndjson(), "escaped_keys_json");
    #[cfg(feature = "avro")]
    {
        let mut cfg = cfg_ndjson();
        cfg.avro = true;
        assert_parity_both(&rows, cfg, "escaped_keys_avro");
    }
}

#[test]
fn edge_duplicate_keys_same_and_mixed() {
    let rows = pad_to_parallel(vec![
        r#"{"a": 1, "a": 2, "b": "x", "b": "y"}"#.into(),
        r#"{"a": 1, "a": "mix", "c": {"k": 1}, "c": {"k": true, "m": 2}}"#.into(),
        r#"{"a": null, "a": 3.5, "c": [1, 2], "c": {"k": "z"}}"#.into(),
    ]);
    assert_parity_both(&rows, cfg_ndjson(), "duplicate_keys_json");
    #[cfg(feature = "avro")]
    {
        let mut cfg = cfg_ndjson();
        cfg.avro = true;
        assert_parity_both(&rows, cfg, "duplicate_keys_avro");
    }
}

#[test]
fn edge_empty_obj_and_array_single_row_divergence() {
    let rows = pad_to_parallel(vec![
        r#"[{"x": {}}, {"x": [1]}]"#.into(),
        r#"[{"x": {"a": 1}}]"#.into(),
        r#"[{"x": [1, "a"]}, {"x": {}}]"#.into(),
    ]);
    let mut cfg = SchemaInferenceConfig::default();
    cfg.delimiter = None;
    cfg.ignore_outer_array = true;
    assert_parity_both(&rows, cfg, "empty_obj_array_same_row");
}

#[test]
fn edge_long_list_mixed_fallback() {
    let long_mixed = "[1, \"a\", true, null, 2.5, {}, [], 3, \"b\", false, 4, \"c\", 5]".to_string();
    let rows = pad_to_parallel(vec![
        format!(r#"{{"items": {long_mixed}}}"#),
        r#"{"items": [1, 2, 3]}"#.into(),
        r#"{"items": [{"k": 1}, {"k": "v"}]}"#.into(),
    ]);
    assert_parity_both(&rows, cfg_ndjson(), "long_list_mixed");
}

#[test]
fn edge_wide_objects_over_64_keys_and_req_eviction() {
    let mut r1 = String::from("{");
    let mut r2 = String::from("{");
    let mut r3 = String::from("{");
    let mut r4 = String::from("{");
    for i in 0..90 {
        if i > 0 {
            r1.push(',');
        }
        r1.push_str(&format!(r#""k{i:03}": {i}"#));
        if i != 5 && i != 70 && i != 89 {
            if r2.len() > 1 {
                r2.push(',');
            }
            r2.push_str(&format!(r#""k{i:03}": {i}"#));
        }
        if i % 2 == 0 || i == 71 {
            if r3.len() > 1 {
                r3.push(',');
            }
            r3.push_str(&format!(r#""k{i:03}": {i}.5"#));
        }
        if i >= 60 || i == 0 {
            if r4.len() > 1 {
                r4.push(',');
            }
            r4.push_str(&format!(r#""k{i:03}": "v""#));
        }
    }
    r1.push('}');
    r2.push('}');
    r3.push('}');
    r4.push('}');
    let rows = pad_to_parallel(vec![r1, r2, r3, r4]);
    let mut cfg = cfg_ndjson();
    cfg.map_threshold = 200; // keep as object, not map
    assert_parity_both(&rows, cfg, "wide_over_64_keys");
}

#[test]
fn edge_invalid_json_and_numbers() {
    let bad_json = pad_to_parallel(vec![
        r#"{"a": 1}"#.into(),
        r#"{"a": "#.into(),
    ]);
    assert_parity_both(&bad_json, cfg_ndjson(), "invalid_json");

    let bad_num = pad_to_parallel(vec![
        r#"{"a": 1}"#.into(),
        r#"{"a": 01}"#.into(),
    ]);
    assert_parity_both(&bad_num, cfg_ndjson(), "invalid_number_leading_zero");

    let bad_num2 = pad_to_parallel(vec![
        r#"{"a": 1}"#.into(),
        r#"{"a": 1e}"#.into(),
    ]);
    assert_parity_both(&bad_num2, cfg_ndjson(), "invalid_number_empty_exp");
}

#[test]
fn edge_schema_uri_debug_and_avro() {
    let rows = pad_to_parallel(vec![
        r#"{"a": 1, "b": "hi"}"#.into(),
        r#"{"a": 2.5, "c": null}"#.into(),
    ]);
    for uri in [None, Some("NULL"), Some("AUTO"), Some("https://example.com/s#")] {
        for debug in [false, true] {
            let mut cfg = cfg_ndjson();
            cfg.schema_uri = uri.map(str::to_string);
            cfg.debug = debug;
            assert_parity_both(&rows, cfg, &format!("uri_{uri:?}_debug_{debug}"));
            #[cfg(feature = "avro")]
            {
                let mut acfg = cfg_ndjson();
                acfg.schema_uri = uri.map(str::to_string);
                acfg.debug = debug;
                acfg.avro = true;
                assert_parity_both(&rows, acfg, &format!("uri_{uri:?}_debug_{debug}_avro"));
            }
        }
    }
}

#[test]
fn edge_thread_determinism_and_forced_map_fallback() {
    let rows: Vec<String> = (0..64)
        .map(|i| {
            format!(
                r#"{{"sitelinks": {{"enwiki": {{"title": "T{i}"}}, "l{i}": {{"title": "X"}}}}, "n": {i}}}"#
            )
        })
        .collect();
    let cfg = cfg_ndjson();
    let r1 = run_infer_arm("S1_in_place_summary", &rows, cfg.clone(), 1).unwrap();
    let r2 = run_infer_arm("S1_in_place_summary", &rows, cfg.clone(), 2).unwrap();
    let r4 = run_infer_arm("S1_in_place_summary", &rows, cfg.clone(), 4).unwrap();
    assert_eq!(r1.schema.to_string(), r2.schema.to_string());
    assert_eq!(r1.schema.to_string(), r4.schema.to_string());

    // M1 non-interference: force_field_types = "map" falls back identically to baseline
    let mut fcfg = cfg_ndjson();
    fcfg.wrap_root = Some("sitelinks".to_string());
    fcfg.force_field_types = [("sitelinks".into(), "map".into())].into();
    let sitelink_rows: Vec<String> = (0..32)
        .map(|i| format!(r#"{{"enwiki": {{"title": "T{i}"}}, "de{i}": {{"title": "D{i}"}}}}"#))
        .collect();
    let fb = run_infer_arm("baseline", &sitelink_rows, fcfg.clone(), 4).unwrap();
    let fc = infer_json_schema_from_strings(&sitelink_rows, fcfg).unwrap();
    assert_eq!(fb.schema.to_string(), fc.schema.to_string());
    assert_eq!(fb.processed_count, fc.processed_count);
}

#[derive(Clone)]
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

fn gen_val(rng: &mut Rng, depth: usize, keys: &[&str]) -> String {
    let max_kind = if depth >= 3 { 5 } else { 7 };
    match rng.below(max_kind) {
        0 => "null".into(),
        1 => if rng.below(2) == 0 { "true" } else { "false" }.into(),
        2 => (rng.below(100) as i64 - 50).to_string(),
        3 => format!("{}.{}", rng.below(50), rng.below(99)),
        4 => match rng.below(5) {
            0 => "\"abc\"".into(),
            1 => "\"\"".into(),
            2 => "\"a\\nb\"".into(),
            3 => "\"\\u00e9\"".into(),
            _ => "\"q\\\"r\"".into(),
        },
        5 => {
            let max_len = if rng.below(8) == 0 { 13 } else { 4 };
            let len = rng.below(max_len);
            let mut s = String::from("[");
            for i in 0..len {
                if i > 0 {
                    s.push(',');
                }
                s.push_str(&gen_val(rng, depth + 1, keys));
            }
            s.push(']');
            s
        }
        _ => {
            let len = rng.below(6);
            let mut s = String::from("{");
            for i in 0..len {
                if i > 0 {
                    s.push(',');
                }
                let k = keys[rng.below(keys.len() as u64) as usize];
                s.push_str(&format!("\"{k}\":{}", gen_val(rng, depth + 1, keys)));
            }
            s.push('}');
            s
        }
    }
}

#[test]
fn differential_fuzz_600_corpora() {
    let keys = [
        "a", "b", "c", "d", "e", "f", "g", "h", "a\\nb", "u\\u00e9", "k1", "k2", "k3", "k4",
    ];
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    for case in 0..600 {
        let nrows = 10 + rng.below(51) as usize;
        let mut rows = Vec::with_capacity(nrows);
        for _ in 0..nrows {
            if rng.below(15) == 0 {
                rows.push("   ".to_string());
            } else {
                rows.push(gen_val(&mut rng, 0, &keys));
            }
        }
        let mut cfg = SchemaInferenceConfig::default();
        cfg.delimiter = if rng.below(2) == 0 { Some(b'\n') } else { None };
        cfg.map_threshold = [0, 3, 20][rng.below(3) as usize];
        cfg.unify_maps = rng.below(2) == 0;
        if rng.below(3) == 0 {
            cfg.wrap_root = Some(["w", "data", "a{b}"][rng.below(3) as usize].to_string());
        }
        if rng.below(4) == 0 {
            cfg.schema_uri = None;
        }
        #[cfg(feature = "avro")]
        {
            cfg.avro = rng.below(4) == 0;
        }
        assert_parity_both(&rows, cfg, &format!("fuzz_case_{case}"));
    }
}
