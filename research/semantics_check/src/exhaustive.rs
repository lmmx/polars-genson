use crate::model::{
    accepts_base, all_catalan_trees, dedup_first_by_summary, dedup_first_vals,
    infer_with_genson_core, normalize_schema_kw_order, parse_jval,
    shipped_seq_base_schema_from_strs, Config, ForceKind, JVal, Summary,
};
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct ExhaustiveReport {
    pub alphabet_docs: usize,
    pub law_pairs_checked: usize,
    pub law_triples_checked: usize,
    pub catalan_corpora_checked: usize,
    pub catalan_shapes_checked: usize,
    pub layer1_live_corpora_checked: usize,
    pub layer2_live_checks: usize,
    pub layer2_kw_only_diffs: usize,
    pub all_passed: bool,
}

fn small_doc_alphabet() -> Vec<&'static str> {
    vec![
        "null",
        "true",
        "1",
        "1.5",
        r#""s""#,
        "[]",
        "[1]",
        "[1,null]",
        "{}",
        r#"{"a":1}"#,
        r#"{"a":null}"#,
        r#"{"b":"x"}"#,
        r#"{"a":1,"b":2}"#,
        r#"{"a":1,"b":2.5,"a":3.5}"#,
        r#"{"a":{"c":1}}"#,
    ]
}

fn small_object_alphabet() -> Vec<&'static str> {
    vec![
        "{}",
        r#"{"a":1}"#,
        r#"{"a":1.5}"#,
        r#"{"a":null}"#,
        r#"{"a":"s"}"#,
        r#"{"b":"x"}"#,
        r#"{"a":1,"b":2}"#,
        r#"{"b":2,"a":1}"#,
        r#"{"a":1,"b":null}"#,
        r#"{"a":1,"a":2.5}"#,
        r#"{"m":{"a":1}}"#,
        r#"{"m":{"b":1.5}}"#,
    ]
}

pub fn run_exhaustive_suite() -> Result<ExhaustiveReport, String> {
    let raw_docs = small_doc_alphabet();
    let docs: Vec<JVal> = raw_docs
        .iter()
        .map(|s| parse_jval(s))
        .collect::<Result<Vec<_>, _>>()?;
    let sums: Vec<Summary> = docs.iter().map(Summary::of_val).collect();
    let e = Summary::empty();

    let mut pairs = 0usize;
    let mut triples = 0usize;

    // 1. Algebraic laws across full alphabet
    for a in &sums {
        if Summary::combine(&e, a) != *a {
            return Err("left identity failed".to_string());
        }
        if Summary::combine(a, &e) != *a {
            return Err("right identity failed".to_string());
        }
        if Summary::combine(a, a) != *a {
            return Err("idempotence failed".to_string());
        }
        for b in &sums {
            pairs += 1;
            let ab = Summary::combine(a, b);
            let ba = Summary::combine(b, a);
            if Summary::combine(&ab, a) != ab {
                return Err("left-regularity failed".to_string());
            }
            if !ab.sem_eq(&ba) {
                return Err("SemEq commutativity failed".to_string());
            }
            if ab.canonicalize() != ba.canonicalize() {
                return Err("canonicalize commutativity failed".to_string());
            }
        }
    }

    // Triples over representative subset (8^3 = 512)
    let sub: &[Summary] = &sums[..10];
    for a in sub {
        for b in sub {
            let ab = Summary::combine(a, b);
            for c in sub {
                triples += 1;
                let lhs = Summary::combine(&ab, c);
                let rhs = Summary::combine(a, &Summary::combine(b, c));
                if lhs != rhs {
                    return Err("associativity failed".to_string());
                }
            }
        }
    }

    // 2. ALL 22 Catalan binary tree shapes for lengths 2..=5 (1, 2, 5, 14)
    let catalan_corpora: Vec<Vec<&str>> = vec![
        vec![r#"{"a":1}"#, r#"{"b":1.5}"#],                                         // n=2 (1)
        vec![r#"{"a":1}"#, r#"{"b":"s","a":2.5}"#, "[1]"],                          // n=3 (2)
        vec![r#"{"k1":1}"#, r#"{"k2":1.5,"k1":"s"}"#, "[1]", r#"{"k1":null,"k3":false}"#], // n=4 (5)
        vec![r#"{"a":1}"#, r#"{"b":1}"#, "null", "[1]", r#"{"a":2.5,"c":true}"#],   // n=5 (14)
        vec!["{}", r#"{"a":1}"#, r#"{"a":null}"#, r#"{"b":"x"}"#, r#"{"a":2}"#],    // n=5 (14)
    ];
    let mut catalan_shapes_checked = 0usize;
    let expected_counts = [1, 2, 5, 14];
    for corpus in &catalan_corpora {
        let parsed: Vec<JVal> = corpus
            .iter()
            .map(|s| parse_jval(s))
            .collect::<Result<Vec<_>, _>>()?;
        let n = parsed.len();
        let trees = all_catalan_trees(&parsed);
        let exp_shapes = expected_counts[n - 2];
        if trees.len() != exp_shapes {
            return Err(format!("expected {} Catalan shapes for n={}, got {}", exp_shapes, n, trees.len()));
        }
        let fold_base = Summary::fold(&parsed).to_base_schema().to_json_string();
        for (shape, tree) in &trees {
            catalan_shapes_checked += 1;
            let got = tree.reduce_summary().to_base_schema().to_json_string();
            if got != fold_base {
                return Err(format!("Catalan mismatch n={} shape={}: {} vs {}", n, shape, got, fold_base));
            }
            if tree.merge_count() + 1 != n {
                return Err(format!("merge_count mismatch n={} shape={}", n, shape));
            }
        }
        // Soundness + dedup invariance
        let base_ast = Summary::fold(&parsed).to_base_schema();
        for d in &parsed {
            if !accepts_base(&base_ast, d) {
                return Err("soundness failed on Catalan corpus".to_string());
            }
        }
        let mut with_dups = parsed.clone();
        with_dups.push(parsed[0].clone());
        with_dups.push(parsed[1].clone());
        if Summary::fold(&dedup_first_vals(&with_dups)) != Summary::fold(&with_dups) {
            return Err("dedup_first_vals invariance failed".to_string());
        }
        if Summary::fold(&dedup_first_by_summary(&with_dups)) != Summary::fold(&with_dups) {
            return Err("dedup_first_by_summary invariance failed".to_string());
        }
    }

    // 3. Layer-1 live differential parity vs shipped SchemaBuilder::new(None)
    let mut layer1_live = 0usize;
    for d in &raw_docs {
        let parsed = [parse_jval(d)?];
        let twin = Summary::fold(&parsed).to_base_schema().to_json_string();
        let live = shipped_seq_base_schema_from_strs(&[d]);
        if twin != live {
            return Err(format!("Layer-1 single mismatch on {}: twin={} live={}", d, twin, live));
        }
        layer1_live += 1;
    }
    let obj_alpha = small_object_alphabet();
    for i in 0..obj_alpha.len() {
        for j in 0..obj_alpha.len() {
            let pair_strs = [obj_alpha[i], obj_alpha[j]];
            let pair_vals = [parse_jval(pair_strs[0])?, parse_jval(pair_strs[1])?];
            let twin = Summary::fold(&pair_vals).to_base_schema().to_json_string();
            let live = shipped_seq_base_schema_from_strs(&pair_strs);
            if twin != live {
                return Err(format!(
                    "Layer-1 pair mismatch on {:?}: twin={} live={}",
                    pair_strs, twin, live
                ));
            }
            layer1_live += 1;
        }
    }

    // 4. Layer-2 live differential parity across config matrix under GENSON_PARALLEL=0
    let configs: Vec<(&str, Config)> = vec![
        ("default", Config::default()),
        (
            "thresh2",
            Config {
                map_threshold: 2,
                no_root_map: false,
                ..Default::default()
            },
        ),
        (
            "maxReq1",
            Config {
                map_threshold: 2,
                map_max_required_keys: Some(1),
                no_root_map: false,
                ..Default::default()
            },
        ),
        (
            "forceMap",
            Config {
                force_field_types: vec![("m".to_string(), ForceKind::Map)],
                ..Default::default()
            },
        ),
        (
            "forceMapNoUnify",
            Config {
                force_field_types: vec![("m".to_string(), ForceKind::Map)],
                no_unify: vec!["b".to_string()],
                ..Default::default()
            },
        ),
        (
            "unifyMaps",
            Config {
                map_threshold: 2,
                no_root_map: false,
                unify_maps: true,
                ..Default::default()
            },
        ),
    ];

    let layer2_corpora: Vec<Vec<&str>> = vec![
        vec![r#"{"a":"x"}"#, r#"{"b":"y"}"#],
        vec![r#"{"a":"x","b":"y"}"#],
        vec![r#"{"a":"x","b":"y"}"#, r#"{"a":"x"}"#],
        vec![r#"{"a":"x","b":"y"}"#, r#"{"a":"x","b":null}"#],
        vec![r#"{"m":{"a":1}}"#, r#"{"m":{"b":1.5}}"#],
        vec![r#"{"a":{"x":"1","y":"2"},"b":{"p":"3","q":"4"}}"#],
        vec![r#"{"a":{"x":1},"b":{"x":1}}"#, r#"{"a":{"x":1},"b":{}}"#],
        vec![r#"{"a":1,"b":2}"#, r#"{"a":1,"b":null}"#],
    ];
    let mut layer2_checks = 0usize;
    let mut layer2_kw_only_diffs = 0usize;
    for corpus in &layer2_corpora {
        let parsed: Vec<JVal> = corpus
            .iter()
            .map(|s| parse_jval(s))
            .collect::<Result<Vec<_>, _>>()?;
        let s = Summary::fold(&parsed);
        for (cname, cfg) in &configs {
            let twin = s.finalize(cfg).to_json_string();
            let live = infer_with_genson_core(corpus, cfg, "0")?;
            if twin != live {
                if normalize_schema_kw_order(&twin) == normalize_schema_kw_order(&live) {
                    layer2_kw_only_diffs += 1;
                } else {
                    return Err(format!(
                        "Layer-2 semantic/order mismatch [{}] on {:?}: twin={} live={}",
                        cname, corpus, twin, live
                    ));
                }
            }
            layer2_checks += 1;
        }
    }

    Ok(ExhaustiveReport {
        alphabet_docs: raw_docs.len(),
        law_pairs_checked: pairs,
        law_triples_checked: triples,
        catalan_corpora_checked: catalan_corpora.len(),
        catalan_shapes_checked,
        layer1_live_corpora_checked: layer1_live,
        layer2_live_checks: layer2_checks,
        layer2_kw_only_diffs,
        all_passed: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_exhaustive_laws_catalan_and_differential_parity() {
        let rep = run_exhaustive_suite().expect("exhaustive suite failed");
        assert!(rep.all_passed);
        assert_eq!(rep.catalan_shapes_checked, 1 + 2 + 5 + 14 + 14);
        assert!(rep.law_pairs_checked >= 225);
        assert!(rep.law_triples_checked >= 1000);
        assert!(rep.layer1_live_corpora_checked >= 159);
        assert_eq!(rep.layer2_live_checks, 48);
    }
}
