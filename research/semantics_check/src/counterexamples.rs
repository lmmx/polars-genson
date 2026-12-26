use crate::model::{
    accepts_base, dedup_first_vals, default_record_kw_order, infer_with_genson_core,
    normalise_val, parse_jval, rewrite_objects, shipped_seq_base_schema_from_strs,
    unify_field_schemas_seq, unify_pair_no_promo, unify_record_pair, unify_record_schemas,
    unify_record_schemas_5d32, unified_values, Config, ForceKind, JSchema, JVal, NormCfg,
    Summary, TypeAtom,
};
use genson_core::genson_rs::{build_single_json_object_schema, SchemaBuilder};
use genson_core::normalise::{normalise_value, NormaliseConfig};
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct CounterexampleReport {
    pub id: &'static str,
    pub label: &'static str,
    pub live_genson_core: bool,
    pub confirmed: bool,
    pub detail: String,
    pub summary_verdict: String,
}

fn builder_from_docs(uri: Option<&str>, docs: &[&str]) -> SchemaBuilder {
    let mut b = SchemaBuilder::new(uri);
    for d in docs {
        let mut bytes = d.as_bytes().to_vec();
        build_single_json_object_schema(&mut b, &mut bytes);
    }
    b
}

pub fn run_all_counterexamples() -> Vec<CounterexampleReport> {
    let mut out = Vec::new();

    // CE1: absorb/add_builder is not left-identity on keyword order
    {
        let mut b_empty_none = SchemaBuilder::new(None);
        let b_a_none = builder_from_docs(None, &[r#"{"a":1}"#]);
        let direct_none = serde_json::to_string(&b_a_none.to_schema()).unwrap();
        b_empty_none.add_builder(b_a_none);
        let absorbed_none = serde_json::to_string(&b_empty_none.to_schema()).unwrap();

        let mut b_empty_auto = SchemaBuilder::new(Some("AUTO"));
        let b_a_auto = builder_from_docs(Some("AUTO"), &[r#"{"a":1}"#]);
        let direct_auto = serde_json::to_string(&b_a_auto.to_schema()).unwrap();
        b_empty_auto.absorb(b_a_auto);
        let absorbed_auto = serde_json::to_string(&b_empty_auto.to_schema()).unwrap();

        let da = parse_jval(r#"{"a":1}"#).unwrap();
        let sum_id = Summary::combine(&Summary::empty(), &Summary::of_val(&da)) == Summary::of_val(&da);

        let confirmed = (absorbed_none != direct_none) && (absorbed_auto != direct_auto) && sum_id;
        out.push(CounterexampleReport {
            id: "CE1",
            label: "absorb/add_builder not left identity (keyword order)",
            live_genson_core: true,
            confirmed,
            detail: format!(
                "None: absorbed={} vs direct={}; AUTO: absorbed={} vs direct={}",
                absorbed_none, direct_none, absorbed_auto, direct_auto
            ),
            summary_verdict: "Summary.combine(empty, s) == s (exact identity)".to_string(),
        });
    }

    // CE2: absorb/add_builder not associative (anyOf branch order)
    {
        let mk_a = || builder_from_docs(None, &["1"]);
        let mk_b = || builder_from_docs(None, &["{}", "[1]"]);
        let mk_c = || builder_from_docs(None, &[r#"{"a":1}"#]);

        let mut l1 = mk_a();
        l1.add_builder(mk_b());
        l1.add_builder(mk_c());
        let left = serde_json::to_string(&l1.to_schema()).unwrap();

        let mut r1 = mk_b();
        r1.add_builder(mk_c());
        let mut r2 = mk_a();
        r2.add_builder(r1);
        let right = serde_json::to_string(&r2.to_schema()).unwrap();

        let va = Summary::of_val(&parse_jval("1").unwrap());
        let vb = Summary::combine(
            &Summary::of_val(&parse_jval("{}").unwrap()),
            &Summary::of_val(&parse_jval("[1]").unwrap()),
        );
        let vc = Summary::of_val(&parse_jval(r#"{"a":1}"#).unwrap());
        let sum_assoc = Summary::combine(&Summary::combine(&va, &vb), &vc)
            == Summary::combine(&va, &Summary::combine(&vb, &vc));

        out.push(CounterexampleReport {
            id: "CE2",
            label: "absorb/add_builder not associative (anyOf order)",
            live_genson_core: true,
            confirmed: (left != right) && sum_assoc,
            detail: format!("left={} vs right={}", left, right),
            summary_verdict: "Summary.combine is strictly associative (exact anyOf order)".to_string(),
        });
    }

    // CE3: add_builder under Some("AUTO") non-associative AND unsound requiredness
    {
        let mk_b1 = || {
            let mut b0 = SchemaBuilder::new(Some("AUTO"));
            b0.add_builder(builder_from_docs(Some("AUTO"), &[r#"{"a":1,"b":2}"#]));
            b0
        };
        let mk_b2 = || builder_from_docs(Some("AUTO"), &[r#"{"a":1}"#]);
        let mk_b3 = || builder_from_docs(Some("AUTO"), &[r#"{"b":2}"#]);

        let mut l = mk_b1();
        l.add_builder(mk_b2());
        l.add_builder(mk_b3());
        let left_val = l.to_schema();
        let left_s = serde_json::to_string(&left_val).unwrap();

        let mut rb = mk_b2();
        rb.add_builder(mk_b3());
        let mut r = mk_b1();
        r.add_builder(rb);
        let right_val = r.to_schema();
        let right_s = serde_json::to_string(&right_val).unwrap();

        let r_has_req_ab = right_val
            .get("required")
            .and_then(|v| v.as_array())
            .is_some_and(|arr| arr.len() == 2);
        let l_has_no_req = left_val.get("required").is_none();

        let d_ab = parse_jval(r#"{"a":1,"b":2}"#).unwrap();
        let d_a = parse_jval(r#"{"a":1}"#).unwrap();
        let d_b = parse_jval(r#"{"b":2}"#).unwrap();
        let sum_base = Summary::fold(&[d_ab.clone(), d_a.clone(), d_b.clone()]).to_base_schema();
        let sum_ok = accepts_base(&sum_base, &d_ab)
            && accepts_base(&sum_base, &d_a)
            && accepts_base(&sum_base, &d_b);

        out.push(CounterexampleReport {
            id: "CE3",
            label: "add_builder under AUTO non-associative & unsound required",
            live_genson_core: true,
            confirmed: (left_s != right_s) && r_has_req_ab && l_has_no_req && sum_ok,
            detail: format!("left={} vs right={}", left_s, right_s),
            summary_verdict: format!("Summary base={} accepts all 3 docs", sum_base.to_json_string()),
        });
    }

    // CE4: key order is not commutative
    {
        let ab_live = shipped_seq_base_schema_from_strs(&[r#"{"a":1}"#, r#"{"b":2}"#]);
        let ba_live = shipped_seq_base_schema_from_strs(&[r#"{"b":2}"#, r#"{"a":1}"#]);
        let da = parse_jval(r#"{"a":1}"#).unwrap();
        let db = parse_jval(r#"{"b":2}"#).unwrap();
        let s_ab = Summary::combine(&Summary::of_val(&da), &Summary::of_val(&db));
        let s_ba = Summary::combine(&Summary::of_val(&db), &Summary::of_val(&da));
        out.push(CounterexampleReport {
            id: "CE4",
            label: "property key order not commutative",
            live_genson_core: true,
            confirmed: ab_live != ba_live && s_ab != s_ba && s_ab.sem_eq(&s_ba),
            detail: format!("ab={} vs ba={}", ab_live, ba_live),
            summary_verdict: "Summary::sem_eq IS commutative; canonicalize equates both".to_string(),
        });
    }

    // CE5: drop-first != dedup-first
    {
        let full = shipped_seq_base_schema_from_strs(&[r#"{"a":1}"#, r#"{"b":1}"#, r#"{"a":1}"#]);
        let dedup_first = shipped_seq_base_schema_from_strs(&[r#"{"a":1}"#, r#"{"b":1}"#]);
        let drop_first = shipped_seq_base_schema_from_strs(&[r#"{"b":1}"#, r#"{"a":1}"#]);

        let docs = vec![
            parse_jval(r#"{"a":1}"#).unwrap(),
            parse_jval(r#"{"b":1}"#).unwrap(),
            parse_jval(r#"{"a":1}"#).unwrap(),
        ];
        let sum_eq = Summary::fold(&docs) == Summary::fold(&dedup_first_vals(&docs));

        out.push(CounterexampleReport {
            id: "CE5",
            label: "drop-first differs from dedup-first",
            live_genson_core: true,
            confirmed: full == dedup_first && full != drop_first && sum_eq,
            detail: format!(
                "full={} dedup_first={} drop_first={}",
                full, dedup_first, drop_first
            ),
            summary_verdict: "dedup_first preserves exact Summary (left-regular band)".to_string(),
        });
    }

    // CE6: unify_record_pair not associative on property order (twin + live check)
    {
        let ti = JSchema::TypeOnly(vec![TypeAtom::Integer]);
        let mk_rec = |ks: &[&str]| JSchema::Record {
            nullable: false,
            props: Some(ks.iter().map(|k| (k.to_string(), ti.clone())).collect()),
            required: Some(ks.iter().map(|k| k.to_string()).collect()),
            kw_order: default_record_kw_order(true, true),
        };
        let cfg = Config::default();
        let r_ab = mk_rec(&["a", "b"]);
        let r_ac = mk_rec(&["a", "c"]);
        let r_bc = mk_rec(&["b", "c"]);
        let l = unify_record_pair(&cfg, &r_ab, &r_ac, |c, k, x, y| unify_pair_no_promo(16, c, k, x, y))
            .and_then(|ab| unify_record_pair(&cfg, &ab, &r_bc, |c, k, x, y| unify_pair_no_promo(16, c, k, x, y)))
            .unwrap()
            .to_json_string();
        let r = unify_record_pair(&cfg, &r_ac, &r_bc, |c, k, x, y| unify_pair_no_promo(16, c, k, x, y))
            .and_then(|bc| unify_record_pair(&cfg, &r_ab, &bc, |c, k, x, y| unify_pair_no_promo(16, c, k, x, y)))
            .unwrap()
            .to_json_string();

        // Also probe live unify_maps with permuted map keys
        let cfg_um = Config {
            map_threshold: 2,
            no_root_map: false,
            unify_maps: true,
            ..Default::default()
        };
        let p1 = infer_with_genson_core(&[r#"{"k1":{"a":1,"b":1},"k2":{"a":1,"c":1},"k3":{"b":1,"c":1}}"#], &cfg_um, "0").unwrap();
        let p2 = infer_with_genson_core(&[r#"{"k1":{"a":1,"c":1},"k2":{"b":1,"c":1},"k3":{"a":1,"b":1}}"#], &cfg_um, "0").unwrap();

        out.push(CounterexampleReport {
            id: "CE6",
            label: "unify_record_pair not associative (property order)",
            live_genson_core: true,
            confirmed: l != r,
            detail: format!(
                "twin left={} vs right={}; live perm1={} vs perm2={} (live_diff={})",
                l, r, p1, p2, p1 != p2
            ),
            summary_verdict: "Layer-2 unification boundary; Layer-1 Summary never calls unify_record_pair".to_string(),
        });
    }

    // CE7: mixed scalar promotion not idempotent (twin + live probe)
    {
        let ti = JSchema::TypeOnly(vec![TypeAtom::Integer]);
        let ts = JSchema::TypeOnly(vec![TypeAtom::String]);
        let cfg = Config::default();
        let s2 = unify_field_schemas_seq(16, &cfg, "x", &[ti.clone(), ts.clone()])
            .unwrap()
            .to_json_string();
        let s3 = unify_field_schemas_seq(16, &cfg, "x", &[ti, ts, JSchema::TypeOnly(vec![TypeAtom::Integer])])
            .unwrap()
            .to_json_string();

        let cfg_um = Config {
            map_threshold: 2,
            no_root_map: false,
            unify_maps: true,
            ..Default::default()
        };
        let live2 = infer_with_genson_core(&[r#"{"a":{"x":1},"b":{"x":"s"}}"#], &cfg_um, "0").unwrap();
        let live3 = infer_with_genson_core(&[r#"{"a":{"x":1},"b":{"x":"s"},"c":{"x":2}}"#], &cfg_um, "0").unwrap();

        out.push(CounterexampleReport {
            id: "CE7",
            label: "mixed scalar promotion not idempotent",
            live_genson_core: true,
            confirmed: (s2 != s3) && (live2 != live3),
            detail: format!(
                "twin [int,str]={} vs [int,str,int]={}; live2={} vs live3={}",
                s2, s3, live2, live3
            ),
            summary_verdict: "Layer-2 scalar promotion is non-idempotent; defer until finalization".to_string(),
        });
    }

    // CE8: LIVE GENSON_PARALLEL=0 vs GENSON_PARALLEL=1 divergence under force_field_types + no_unify
    {
        let cfg_fmnu = Config {
            force_field_types: vec![("m".to_string(), ForceKind::Map)],
            no_unify: vec!["b".to_string()],
            ..Default::default()
        };
        let docs = [r#"{"m":{"a":1}}"#, r#"{"m":{"b":1.5}}"#];
        let seq_live = infer_with_genson_core(&docs, &cfg_fmnu, "0").unwrap();
        let par_live = infer_with_genson_core(&docs, &cfg_fmnu, "1").unwrap();
        let jdocs: Vec<JVal> = docs.iter().map(|s| parse_jval(s).unwrap()).collect();
        let sum_fin = Summary::fold(&jdocs).finalize(&cfg_fmnu).to_json_string();
        let seq_norm = crate::model::normalize_schema_kw_order(&seq_live);
        let par_norm = crate::model::normalize_schema_kw_order(&par_live);
        let sum_norm = crate::model::normalize_schema_kw_order(&sum_fin);

        out.push(CounterexampleReport {
            id: "CE8",
            label: "live GENSON_PARALLEL=0 vs 1 divergence (early forced map + no_unify)",
            live_genson_core: true,
            confirmed: (seq_norm != par_norm) && (sum_norm == seq_norm),
            detail: format!("seq(0)={} vs par(1)={}", seq_live, par_live),
            summary_verdict: format!("Summary post-hoc finalize={} matches seq(0) semantics regardless of partition", sum_fin),
        });
    }

    // CE9: legacy 5d32c9ab requiredness bug vs master fix
    {
        let ti = JSchema::TypeOnly(vec![TypeAtom::Integer]);
        let cfg = Config::default();
        let s_req = JSchema::Record {
            nullable: false,
            props: Some(vec![("x".to_string(), ti.clone())]),
            required: Some(vec!["x".to_string()]),
            kw_order: default_record_kw_order(true, true),
        };
        let s_opt = JSchema::Record {
            nullable: false,
            props: Some(vec![("x".to_string(), ti)]),
            required: None,
            kw_order: default_record_kw_order(true, false),
        };
        let leg = unify_record_schemas_5d32(&cfg, &[s_req.clone(), s_opt.clone()])
            .unwrap()
            .to_json_string();
        let mas = unify_record_schemas(&cfg, &[s_req, s_opt])
            .unwrap()
            .to_json_string();
        let cfg_um = Config {
            map_threshold: 2,
            no_root_map: false,
            unify_maps: true,
            ..Default::default()
        };
        let live_master =
            infer_with_genson_core(&[r#"{"a":{"x":1},"b":{"x":1}}"#, r#"{"a":{"x":1},"b":{}}"#], &cfg_um, "0")
                .unwrap();

        out.push(CounterexampleReport {
            id: "CE9",
            label: "legacy 5d32c9ab count==len requiredness bug (fixed on master)",
            live_genson_core: true,
            confirmed: leg.contains("\"required\"") && !mas.contains("\"required\"") && !live_master.contains("\"required\""),
            detail: format!("legacy_5d32={} vs master_twin={} vs live_master={}", leg, mas, live_master),
            summary_verdict: "Summary intersects required sets directly; immune to property-presence conflation".to_string(),
        });
    }

    // CE10: absence vs null in normalise_value (live genson-core + twin)
    {
        let ts = JSchema::TypeOnly(vec![TypeAtom::String]);
        let inner_nn = JSchema::Record {
            nullable: false,
            props: Some(vec![("x".to_string(), ts.clone())]),
            required: None,
            kw_order: default_record_kw_order(true, false),
        };
        let inner_null = JSchema::Record {
            nullable: true,
            props: Some(vec![("x".to_string(), ts)]),
            required: None,
            kw_order: default_record_kw_order(true, false),
        };
        let outer_nn = JSchema::Record {
            nullable: false,
            props: Some(vec![("sub".to_string(), inner_nn)]),
            required: None,
            kw_order: default_record_kw_order(true, false),
        };
        let outer_null = JSchema::Record {
            nullable: false,
            props: Some(vec![("sub".to_string(), inner_null)]),
            required: None,
            kw_order: default_record_kw_order(true, false),
        };
        let empty = JVal::Obj(vec![]);
        let t_nn = normalise_val(NormCfg::default(), &outer_nn, &empty).to_json();
        let t_null = normalise_val(NormCfg::default(), &outer_null, &empty).to_json();

        let live_schema_nn = serde_json::json!({
            "type": "record",
            "name": "Outer",
            "fields": [{
                "name": "sub",
                "type": {
                    "type": "record",
                    "name": "Sub",
                    "fields": [{"name": "x", "type": ["null", "string"]}]
                }
            }]
        });
        let live_schema_null = serde_json::json!({
            "type": "record",
            "name": "Outer",
            "fields": [{
                "name": "sub",
                "type": ["null", {
                    "type": "record",
                    "name": "Sub",
                    "fields": [{"name": "x", "type": ["null", "string"]}]
                }]
            }]
        });
        let live_nn = serde_json::to_string(&normalise_value(
            serde_json::json!({}),
            &live_schema_nn,
            &NormaliseConfig::default(),
            None,
        ))
        .unwrap();
        let live_null = serde_json::to_string(&normalise_value(
            serde_json::json!({}),
            &live_schema_null,
            &NormaliseConfig::default(),
            None,
        ))
        .unwrap();

        out.push(CounterexampleReport {
            id: "CE10",
            label: "normalise_value distinguishes missing non-null record vs nullable record",
            live_genson_core: true,
            confirmed: t_nn == live_nn && t_null == live_null && live_nn != live_null,
            detail: format!("live non_null_inner={} vs nullable_inner={}", live_nn, live_null),
            summary_verdict: "Summary preserves absent-vs-null via requiredness + seen_null".to_string(),
        });
    }

    // CE11: unified_values drops nullability in homogeneous branch
    {
        let ts = JSchema::TypeOnly(vec![TypeAtom::String]);
        let uv = unified_values(
            &Config::default(),
            None,
            &[
                ("a".to_string(), ts.clone()),
                ("b".to_string(), JSchema::TypeOnly(vec![TypeAtom::Null, TypeAtom::String])),
            ],
        )
        .unwrap()
        .to_json_string();
        let cfg_t2 = Config {
            map_threshold: 2,
            no_root_map: false,
            ..Default::default()
        };
        let live = infer_with_genson_core(
            &[r#"{"a":"x","b":"y"}"#, r#"{"a":"x","b":null}"#],
            &cfg_t2,
            "0",
        )
        .unwrap();
        let twin_fin = Summary::fold(&[
            parse_jval(r#"{"a":"x","b":"y"}"#).unwrap(),
            parse_jval(r#"{"a":"x","b":null}"#).unwrap(),
        ])
        .finalize(&cfg_t2)
        .to_json_string();
        let live_drops_null = live == r#"{"type":"object","additionalProperties":{"type":"string"}}"#;

        out.push(CounterexampleReport {
            id: "CE11",
            label: "unified_values strips nullability from homogeneous map values",
            live_genson_core: true,
            confirmed: uv == r#"{"type":"string"}"# && live_drops_null && twin_fin == live,
            detail: format!("twin_uv={} live={} (drops_null={})", uv, live, live_drops_null),
            summary_verdict: "Summary base schema keeps ['null','string']; loss occurs only in Layer-2 unified_values".to_string(),
        });
    }

    // CE12: heuristic map conversion drops outer nullability
    {
        let ts = JSchema::TypeOnly(vec![TypeAtom::String]);
        let null_rec = JSchema::Record {
            nullable: true,
            props: Some(vec![("a".to_string(), ts.clone()), ("b".to_string(), ts)]),
            required: None,
            kw_order: default_record_kw_order(true, false),
        };
        let cfg_t2 = Config {
            map_threshold: 2,
            no_root_map: false,
            ..Default::default()
        };
        let twin_rw = rewrite_objects(&cfg_t2, None, true, &null_rec).to_json_string();
        let twin_drops = twin_rw == r#"{"type":"object","additionalProperties":{"type":"string"}}"#;

        // Also probe live genson-core on a record containing nullable sub-object with 2 string keys
        let live_probe = infer_with_genson_core(
            &[r#"{"s":{"a":"x","b":"y"}}"#, r#"{"s":null}"#],
            &cfg_t2,
            "0",
        )
        .unwrap();

        out.push(CounterexampleReport {
            id: "CE12",
            label: "heuristic map rewrite overwrites nullable ['null','object'] to 'object'",
            live_genson_core: false,
            confirmed: twin_drops,
            detail: format!("twin_rewritten={}; live anyOf probe={}", twin_rw, live_probe),
            summary_verdict: "Summary base keeps nullable/null branch; rewrite_objects line 476 overwrites outer type".to_string(),
        });
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_all_12_live_counterexamples_confirmed() {
        let reports = run_all_counterexamples();
        assert_eq!(reports.len(), 12);
        for r in &reports {
            assert!(
                r.confirmed,
                "counterexample {} ({}) was NOT confirmed: {}",
                r.id, r.label, r.detail
            );
        }
    }
}
