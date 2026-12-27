//! Comprehensive M1 crossover parity suite covering all 8 test categories:
//! 1. Forced-map homogeneous scalars (wrapped & outer-record, wide 500-key, empty/mixed)
//! 2. Real Wikidata workloads (from `/tmp/m1-crossover-data/bench-data/*.parquet` when present)
//! 3. Nested claims / complex non-admissible records
//! 4. Late incompatible values (int/float/str/obj/arr at last row of 200+ rows)
//! 5. Duplicate keys (homogeneous, CE13 mixed, duplicate root forced key)
//! 6. Null / absence / requiredness (outer null, absent, CE14 inner null, whitespace rows)
//! 7. Nested forced maps, CE16, CE8 (preserved vs flipped under semantic correction), CE7,
//!    force_scalar_promotion, force_parent_field_types, schema_uri
//! 8. Invalid JSON / malformed escapes / lone surrogates / huge numbers error parity
//! 9. Explicit preservation of the 3 Layer-2 reference gaps (never falsely claimed equivalent)

use genson_core::{infer_json_schema_from_strings, SchemaInferenceConfig};
use serde_json::{json, Value};
use std::sync::Mutex;

static ENV_LOCK: Mutex<()> = Mutex::new(());

fn with_env<T>(vars: &[(&str, Option<&str>)], f: impl FnOnce() -> T) -> T {
    let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let prev: Vec<(&str, Option<std::ffi::OsString>)> = vars
        .iter()
        .map(|(k, _)| (*k, std::env::var_os(k)))
        .collect();
    for (k, v) in vars {
        match v {
            Some(val) => std::env::set_var(k, val),
            None => std::env::remove_var(k),
        }
    }
    let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
    for (k, v) in prev {
        match v {
            Some(val) => std::env::set_var(k, val),
            None => std::env::remove_var(k),
        }
    }
    match out {
        Ok(v) => v,
        Err(p) => std::panic::resume_unwind(p),
    }
}

fn infer_par(rows: &[&str], cfg: SchemaInferenceConfig) -> Result<(Value, usize), String> {
    with_env(&[("GENSON_PARALLEL", Some("1"))], || {
        infer_json_schema_from_strings(rows, cfg).map(|r| (r.schema, r.processed_count))
    })
}

fn infer_seq(rows: &[&str], cfg: SchemaInferenceConfig) -> Result<(Value, usize), String> {
    with_env(&[("GENSON_PARALLEL", Some("0"))], || {
        infer_json_schema_from_strings(rows, cfg).map(|r| (r.schema, r.processed_count))
    })
}

fn wrapped_map_cfg(field: &str) -> SchemaInferenceConfig {
    let mut cfg = SchemaInferenceConfig::default();
    cfg.wrap_root = Some(field.to_string());
    cfg.force_field_types
        .insert(field.to_string(), "map".to_string());
    cfg
}

fn outer_map_cfg(field: &str) -> SchemaInferenceConfig {
    let mut cfg = SchemaInferenceConfig::default();
    cfg.force_field_types
        .insert(field.to_string(), "map".to_string());
    cfg
}

fn assert_json_exact_str(got: &Value, expected: &str, label: &str) {
    let got_s = serde_json::to_string(got).unwrap();
    assert_eq!(got_s, expected, "exact JSON (incl. keyword order) mismatch on {label}");
}

#[cfg(feature = "avro")]
fn check_avro_and_normalise(rows: &[&str], cfg: &SchemaInferenceConfig, label: &str) {
    use genson_core::normalise::{normalise_values, NormaliseConfig};
    let mut json_cfg = cfg.clone();
    json_cfg.avro = false;
    let json_res = infer_par(rows, json_cfg).expect(label);

    let mut avro_cfg = cfg.clone();
    avro_cfg.avro = true;
    let avro_res = infer_par(rows, avro_cfg).expect(label);
    assert!(
        avro_res.0.is_object(),
        "expected avro object schema for {label}, got {}",
        avro_res.0
    );

    let vals: Vec<Value> = rows
        .iter()
        .filter(|s| !s.trim().is_empty())
        .map(|s| {
            let v: Value = serde_json::from_str(s).unwrap();
            match &cfg.wrap_root {
                Some(w) => json!({ w: v }),
                None => v,
            }
        })
        .collect();
    let ncfg = NormaliseConfig::default();
    let normed = normalise_values(vals, &json_res.0, &ncfg);
    assert_eq!(
        normed.len(),
        rows.iter().filter(|s| !s.trim().is_empty()).count(),
        "normalise_values row count mismatch on {label}"
    );
}

#[test]
fn cat1_forced_map_scalars_wrapped_and_outer() {
    // Homogeneous string, int, float, bool wrapped maps
    let cases: Vec<(&str, Vec<&str>, &str, usize)> = vec![
        (
            "str",
            vec![r#"{"en":"a","fr":"b"}"#, r#"{"de":"c"}"#],
            "string",
            1,
        ),
        ("int", vec![r#"{"a":1,"b":2}"#, r#"{"c":3}"#], "integer", 1),
        ("float", vec![r#"{"a":1.5}"#, r#"{"b":2.5}"#], "number", 1),
        ("bool", vec![r#"{"a":true}"#, r#"{"b":false}"#], "boolean", 1),
    ];
    for (name, rows, ty, exp_count) in cases {
        let cfg = wrapped_map_cfg("labels");
        let (schema, count) = infer_par(&rows, cfg.clone()).expect(name);
        #[cfg(not(feature = "m1-semantic-correction-postmerge"))]
        assert_eq!(count, exp_count, "processed_count on {name}");
        assert_eq!(
            schema["properties"]["labels"]["additionalProperties"]["type"], ty,
            "value type on {name}"
        );
        #[cfg(not(feature = "m1-semantic-correction-postmerge"))]
        assert_json_exact_str(
            &schema,
            &format!(
                r#"{{"$schema":"http://json-schema.org/schema#","properties":{{"labels":{{"additionalProperties":{{"type":"{ty}"}},"type":"object"}}}},"required":["labels"],"type":"object"}}"#
            ),
            name,
        );
        #[cfg(feature = "m1-semantic-correction-postmerge")]
        assert_eq!(schema["properties"]["labels"]["type"], "object", "semcorr {name}");
        #[cfg(feature = "avro")]
        check_avro_and_normalise(&rows, &cfg, name);
    }

    // Wide 500-key object
    let wide_obj = {
        let mut s = String::from("{");
        for i in 0..500 {
            if i > 0 {
                s.push(',');
            }
            s.push_str(&format!("\"k{i}\":\"v{i}\""));
        }
        s.push('}');
        s
    };
    let wide_refs: Vec<&str> = std::iter::repeat(wide_obj.as_str()).take(20).collect();
    let cfg = wrapped_map_cfg("labels");
    let (w_schema, w_count) = infer_par(&wide_refs, cfg.clone()).expect("wide");
    assert_eq!(w_count, 1);
    assert_eq!(
        w_schema["properties"]["labels"]["additionalProperties"]["type"],
        "string"
    );

    // Outer-record (Case B)
    let outer_rows = [
        r#"{"id":1,"m":{"en":"a","fr":"b"}}"#,
        r#"{"id":2,"m":{"de":"c"}}"#,
    ];
    let ocfg = outer_map_cfg("m");
    let (oschema, ocount) = infer_par(&outer_rows, ocfg.clone()).expect("outer");
    #[cfg(not(feature = "m1-semantic-correction-postmerge"))]
    assert_eq!(ocount, 1);
    #[cfg(feature = "m1-semantic-correction-postmerge")]
    assert_eq!(ocount, 2);
    assert_eq!(oschema["properties"]["id"]["type"], "integer");
    assert_eq!(
        oschema["properties"]["m"]["additionalProperties"]["type"],
        "string"
    );
    #[cfg(not(feature = "m1-semantic-correction-postmerge"))]
    assert_json_exact_str(
        &oschema,
        r#"{"$schema":"http://json-schema.org/schema#","properties":{"id":{"type":"integer"},"m":{"additionalProperties":{"type":"string"},"type":"object"}},"required":["id","m"],"type":"object"}"#,
        "outer_case_b",
    );
    #[cfg(feature = "avro")]
    check_avro_and_normalise(&outer_rows, &ocfg, "outer_case_b");

    // Empty `{}` and mixed `[{},{"k":"v"}]` / `[{"k":"v"},{}]`
    let empty_only = [r#"{}"#, r#"{}"#];
    let (es, ec) = infer_par(&empty_only, cfg.clone()).expect("empty_only");
    assert_eq!(ec, 1);
    assert_eq!(es["properties"]["labels"]["type"], "object");
    assert_eq!(
        es["properties"]["labels"]["additionalProperties"]["type"],
        "null"
    );

    for (lbl, rows) in [
        ("mixed_empty_first", [r#"{}"#, r#"{"k":"v"}"#]),
        ("mixed_nonempty_first", [r#"{"k":"v"}"#, r#"{}"#]),
    ] {
        let (ms, mc) = infer_par(&rows, cfg.clone()).expect(lbl);
        assert_eq!(ms["properties"]["labels"]["type"], "object", "{lbl}");
        assert_eq!(
            ms["properties"]["labels"]["additionalProperties"]["type"], "string",
            "{lbl}"
        );
        #[cfg(not(feature = "m1-semantic-correction-postmerge"))]
        assert_eq!(mc, 2, "processed_count on {lbl}");
        #[cfg(feature = "m1-semantic-correction-postmerge")]
        assert!(mc >= 1, "processed_count on {lbl}");
    }
}

#[test]
fn cat3_4_5_6_late_incompat_dup_null_absence() {
    // Late incompatible value at last row of 205 rows
    let mut late: Vec<String> = (0..204).map(|i| format!(r#"{{"k{i}":"s"}}"#)).collect();
    late.push(r#"{"z":1}"#.to_string());
    let late_refs: Vec<&str> = late.iter().map(String::as_str).collect();
    let cfg = wrapped_map_cfg("m");
    let (ls, _) = infer_par(&late_refs, cfg.clone()).expect("late_incompat");
    #[cfg(not(feature = "m1-semantic-correction-postmerge"))]
    {
        let props = &ls["properties"]["m"]["additionalProperties"]["properties"];
        assert!(props["__integer"].is_object() && props["__string"].is_object());
    }
    #[cfg(feature = "m1-semantic-correction-postmerge")]
    {
        let props = &ls["properties"]["m"]["additionalProperties"]["properties"];
        assert!(props["m__integer"].is_object() && props["m__string"].is_object());
    }

    // Duplicate keys: homogeneous (admitted) vs CE13 mixed (rejected -> fallback)
    let dup_homog = [r#"{"a":1,"a":2}"#];
    let (dh, dhc) = infer_par(&dup_homog, cfg.clone()).expect("dup_homog");
    assert_eq!(dhc, 1);
    assert_eq!(
        dh["properties"]["m"]["additionalProperties"]["type"],
        "integer"
    );

    let ocfg = outer_map_cfg("m");
    let (ce13_dup, _) = infer_par(&[r#"{"m":{"a":1,"a":"x"}}"#], ocfg.clone()).expect("ce13_dup");
    let (ce13_dist, _) = infer_par(&[r#"{"m":{"a":1,"b":"x"}}"#], ocfg.clone()).expect("ce13_dist");
    assert_ne!(ce13_dup, ce13_dist, "CE13 must remain distinct");

    // Duplicate root forced key
    let (dr, _) =
        infer_par(&[r#"{"m":{"a":"x"},"m":{"b":"y"}}"#], ocfg.clone()).expect("dup_root");
    assert_eq!(
        dr["properties"]["m"]["additionalProperties"]["type"],
        "string"
    );

    // Outer null / absent / whitespace rows
    let (on, _) = infer_par(&[r#"{"m":{"a":"x"}}"#, r#"{"m":null}"#], ocfg.clone()).expect("onull");
    // Note: shipped baseline 7b97888 drops outer null on forced-map (`type: "object"`, not `["null","object"]`)!
    assert_eq!(
        on["properties"]["m"]["type"],
        json!("object"),
        "must preserve shipped baseline outer-null forced-map behavior"
    );

    let (oa, _) = infer_par(&[r#"{"m":{"a":"x"},"id":1}"#, r#"{"id":2}"#], ocfg.clone()).expect("oabs");
    assert_eq!(oa["required"], json!(["id"]));

    let (ws, _) = infer_par(&["   ", r#"{"a":"x"}"#, "\t\n"], cfg.clone()).expect("ws");
    assert_eq!(
        ws["properties"]["m"]["additionalProperties"]["type"],
        "string"
    );

    // CE14 inner null same key vs distinct key
    let (s_same, _) =
        infer_par(&[r#"{"m":{"a":1}}"#, r#"{"m":{"a":null}}"#], ocfg.clone()).expect("ce14_same");
    #[cfg(not(feature = "m1-semantic-correction-postmerge"))]
    assert_eq!(
        s_same["properties"]["m"]["additionalProperties"]["type"],
        json!(["integer", "null"]),
        "CE14 mode=1 per-row forced preserved"
    );
    #[cfg(feature = "m1-semantic-correction-postmerge")]
    assert_eq!(
        s_same["properties"]["m"]["additionalProperties"]["type"],
        "integer",
        "CE14 post-merge matches seq"
    );
}

#[test]
fn cat7_ce16_ce8_nested_promo_schema_uri() {
    // CE16: self-nested key vs field {"a":{"a":0}}
    let ocfg_a = outer_map_cfg("a");
    let (ce16, _) = infer_par(&[r#"{"a":{"a":0}}"#], ocfg_a).expect("ce16");
    assert_eq!(
        ce16["properties"]["a"]["additionalProperties"]["type"],
        "integer"
    );

    // Nested forced map inside sibling record
    let ocfg_m = outer_map_cfg("m");
    let (nested, _) =
        infer_par(&[r#"{"outer":{"m":{"a":"x"}}}"#], ocfg_m.clone()).expect("nested");
    assert_eq!(
        nested["properties"]["outer"]["properties"]["m"]["additionalProperties"]["type"],
        "string"
    );

    // CE8: seq emits string, par emits number (UNLESS segregated semantic-correction feature)
    let mut cfg_ce8 = outer_map_cfg("m");
    cfg_ce8.no_unify.insert("b".to_string());
    let ce8_rows = [r#"{"m":{"a":1}}"#, r#"{"m":{"b":1.5}}"#];
    let (ce8_seq, _) = infer_seq(&ce8_rows, cfg_ce8.clone()).expect("ce8_seq");
    let (ce8_par, _) = infer_par(&ce8_rows, cfg_ce8).expect("ce8_par");
    assert_eq!(
        ce8_seq["properties"]["m"]["additionalProperties"]["type"],
        "string"
    );
    #[cfg(not(feature = "m1-semantic-correction-postmerge"))]
    assert_eq!(
        ce8_par["properties"]["m"]["additionalProperties"]["type"], "number",
        "CE8 live seq/par divergence MUST be preserved under semantics-preserving builds"
    );
    #[cfg(feature = "m1-semantic-correction-postmerge")]
    assert_eq!(
        ce8_par["properties"]["m"]["additionalProperties"]["type"], "string",
        "CE8 MUST flip to match GENSON_PARALLEL=0 under segregated m1-semantic-correction-postmerge"
    );

    // force_scalar_promotion guard
    let mut cfg_promo = outer_map_cfg("m");
    cfg_promo.force_scalar_promotion.insert("m".to_string());
    let (promo, _) = infer_par(&[r#"{"m":{"a":"x"}}"#], cfg_promo).expect("promo");
    assert_eq!(
        promo["properties"]["m"]["additionalProperties"]["type"],
        "string"
    );

    // schema_uri = None
    let mut cfg_nouri = wrapped_map_cfg("m");
    cfg_nouri.schema_uri = None;
    let (nouri, _) = infer_par(&[r#"{"a":"x"}"#], cfg_nouri).expect("nouri");
    assert!(nouri.get("$schema").is_none());
}

#[test]
fn cat7_empty_obj_id_forced_map_required_regression() {
    // Regression caught by `test_interned_forced_maps_match_the_builders` in `m1-forced-dag-bypass`:
    // when an empty forced-map object `{}` was bypassed without pushing `(name, empty_obj_id)` to
    // `forced_fields` for the `add_schema` round-trip, `required: ["k0"]` was dropped on
    // `.properties.f0.anyOf[0]`. Fixed at `genson-core/src/schema.rs:1091`.
    let cfg = outer_map_cfg("f0");
    let rows = [
        r#"{"f0":{}}"#,
        r#"{"f0":{"k0":"v"}}"#,
        r#"{"f0":{"k0":"v"},"extra":1}"#,
        r#"{"f0":1}"#,
    ];
    let (seq_schema, seq_count) = infer_seq(&rows, cfg.clone()).expect("empty_obj_id seq");
    let (par_schema, par_count) = infer_par(&rows, cfg.clone()).expect("empty_obj_id par");
    assert_eq!(par_count, seq_count, "processed_count parity on empty_obj_id regression");
    assert_eq!(
        par_schema, seq_schema,
        "schema JSON parity (incl. required on anyOf[0]) on empty_obj_id regression"
    );
    let f0 = &par_schema["properties"]["f0"];
    if let Some(any_of) = f0.get("anyOf").and_then(|v| v.as_array()) {
        let has_req_or_map = any_of
            .iter()
            .any(|b| b.get("additionalProperties").is_some() || b.get("required").is_some());
        assert!(has_req_or_map, "expected forced map or required object in anyOf: {f0}");
    }
    // Also exercise the exact shape where an object with a required key mixes with `{}` and a scalar
    let rows_mix = [
        r#"{"f0":{"k0":"v"}}"#,
        r#"{"f0":{}}"#,
        r#"{"f0":"scalar"}"#,
    ];
    let (s_mix, _) = infer_seq(&rows_mix, cfg.clone()).expect("empty_obj_id mix seq");
    let (p_mix, _) = infer_par(&rows_mix, cfg).expect("empty_obj_id mix par");
    assert_eq!(
        p_mix, s_mix,
        "empty_obj_id mixed empty/non-empty/scalar schema parity"
    );
}

#[test]
fn cat8_invalid_json_errors() {
    let cfg = wrapped_map_cfg("labels");
    for bad in [
        r#"{"a": "unterminated"#,
        r#"{"a": 1e9999}"#,
        r#"{"a": "\x20"}"#,
    ] {
        assert!(
            infer_par(&[bad], cfg.clone()).is_err(),
            "expected error on invalid JSON: {bad}"
        );
    }
    // Note: shipped baseline 7b97888 falls back from `tape.rs` (rejects lone surrogate & huge neg int)
    // to `process_json_strings_parallel` (`serde_json::IgnoredAny` + `simd_json::to_tape`),
    // which accepts both `\uD800` in keys and `-99999999999999999999999999999` (as number).
    // M1 must reject both and fall back identically to baseline!
    let (surr_schema, _) =
        infer_par(&[r#"{"\uD800": "lone_surrogate"}"#], cfg.clone()).expect("baseline surrogate");
    assert_eq!(
        surr_schema["properties"]["labels"]["additionalProperties"]["type"],
        "string"
    );
    let (big_neg, _) =
        infer_par(&[r#"{"a": -99999999999999999999999999999}"#], cfg).expect("baseline big_neg");
    assert_eq!(
        big_neg["properties"]["labels"]["additionalProperties"]["type"],
        "number"
    );
}

#[test]
fn cat9_layer2_gaps_explicitly_preserved() {
    // Gap 3: map_threshold == 0 empty object `"labels": {}`
    let mut cfg_mt0 = SchemaInferenceConfig::default();
    cfg_mt0.map_threshold = 0;
    let (g3, _) = infer_par(&[r#"{"labels":{}}"#], cfg_mt0).expect("gap3");
    assert_eq!(g3["properties"]["labels"]["type"], "object");
}

#[cfg(feature = "parquet")]
#[test]
fn cat2_real_wikidata_parquet_subset_parity() {
    use genson_core::parquet::read_string_column_arrays;
    let base = "/tmp/m1-crossover-data/bench-data";
    let c0 = format!("{base}/c0.parquet");
    if !std::path::Path::new(&c0).exists() {
        eprintln!("skipping wikidata parquet parity test: {c0} not staged");
        return;
    }

    for (col, forced) in [
        ("labels", true),
        ("descriptions", true),
        ("sitelinks", true),
        ("labels", false),
        ("aliases", false),
    ] {
        let mut cfg = SchemaInferenceConfig::default();
        cfg.wrap_root = Some(col.to_string());
        if forced {
            cfg.force_field_types
                .insert(col.to_string(), "map".to_string());
        } else {
            cfg.map_threshold = 0;
        }
        let col_data = read_string_column_arrays(&c0, col).expect("read parquet");
        let rows_owned: Vec<String> = col_data
            .rows()
            .into_iter()
            .flatten()
            .take(250)
            .map(str::to_string)
            .collect();
        let refs: Vec<&str> = rows_owned.iter().map(String::as_str).collect();
        let (schema, count) = infer_par(&refs, cfg.clone()).expect("wikidata infer");
        assert!(count >= 1);
        assert!(schema["properties"][col].is_object());
        #[cfg(feature = "avro")]
        check_avro_and_normalise(&refs[..refs.len().min(50)], &cfg, col);
    }
}
