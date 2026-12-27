//! Run exact structural census across Wikidata claims, sitelinks, labels, aliases,
//! descriptions, held-out, and adverse corpora.
//!
//! Usage:
//!   cargo run --release -p genson-core --features "exact-ir,parquet,avro" --example ir_census [out.json]

use genson_core::exact_ir::census::{run_census, CensusReport};
use genson_core::parquet::read_string_column_arrays;
use genson_core::SchemaInferenceConfig;
use std::collections::HashSet;
use std::io::BufRead;

fn load_rows(path: &str, col: &str, limit: Option<usize>) -> Vec<String> {
    if path.ends_with(".parquet") {
        let sc = read_string_column_arrays(path, col).expect("read parquet string col");
        let iter = sc.rows().into_iter().flatten().map(str::to_string);
        match limit {
            Some(lim) => iter.take(lim).collect(),
            None => iter.collect(),
        }
    } else {
        let f = std::fs::File::open(path).expect("open ndjson");
        let rdr = std::io::BufReader::new(f);
        let mut out = Vec::new();
        for line in rdr.lines() {
            if limit.is_some_and(|lim| out.len() >= lim) {
                break;
            }
            let l = line.expect("read line");
            if !l.trim().is_empty() {
                out.push(l);
            }
        }
        out
    }
}

fn config_for(mode: &str) -> (Option<&'static str>, SchemaInferenceConfig) {
    let set = |xs: &[&str]| -> HashSet<String> { xs.iter().map(|s| s.to_string()).collect() };
    let mut cfg = SchemaInferenceConfig::default();
    cfg.delimiter = Some(b'\n');
    let wrap = match mode {
        "claims_infer" => {
            cfg.map_threshold = 0;
            cfg.unify_maps = true;
            cfg.force_field_types = [("mainsnak".into(), "record".into())].into();
            cfg.force_scalar_promotion =
                set(&["mainsnak", "datavalue", "precision", "latitude", "longitude"]);
            cfg.no_unify = set(&["qualifiers"]);
            cfg.wrap_root = Some("claims".into());
            Some("claims")
        }
        "map_labels" => {
            cfg.map_threshold = 0;
            cfg.wrap_root = Some("labels".into());
            Some("labels")
        }
        "map_descriptions" => {
            cfg.map_threshold = 0;
            cfg.wrap_root = Some("descriptions".into());
            Some("descriptions")
        }
        "map_aliases" => {
            cfg.map_threshold = 0;
            cfg.wrap_root = Some("aliases".into());
            Some("aliases")
        }
        "sitelinks_forced" => {
            cfg.wrap_root = Some("sitelinks".into());
            cfg.force_field_types = [("sitelinks".into(), "map".into())].into();
            Some("sitelinks")
        }
        _ => None,
    };
    (wrap, cfg)
}

fn main() {
    let out_path = std::env::args().nth(1);
    let data = "/tmp/perf-swarm-5-data";
    let workloads: Vec<(&str, String, &str, &str)> = vec![
        // Real Wikidata primary (c0)
        ("wd_c0_claims", format!("{data}/bench-data/c0.parquet"), "claims", "claims_infer"),
        ("wd_c0_sitelinks", format!("{data}/bench-data/c0.parquet"), "sitelinks", "sitelinks_forced"),
        ("wd_c0_labels", format!("{data}/bench-data/c0.parquet"), "labels", "map_labels"),
        ("wd_c0_aliases", format!("{data}/bench-data/c0.parquet"), "aliases", "map_aliases"),
        ("wd_c0_descriptions", format!("{data}/bench-data/c0.parquet"), "descriptions", "map_descriptions"),
        // Real Wikidata held-out (s30, r50, r90, pp_claims)
        ("wd_s30_claims", format!("{data}/bench-data/s30.parquet"), "claims", "claims_infer"),
        ("wd_s30_labels", format!("{data}/bench-data/s30.parquet"), "labels", "map_labels"),
        ("wd_r50_claims", format!("{data}/bench-data/r50.parquet"), "claims", "claims_infer"),
        ("wd_r50_descriptions", format!("{data}/bench-data/r50.parquet"), "descriptions", "map_descriptions"),
        ("wd_r90_sitelinks", format!("{data}/bench-data/r90.parquet"), "sitelinks", "sitelinks_forced"),
        ("wd_r90_aliases", format!("{data}/bench-data/r90.parquet"), "aliases", "map_aliases"),
        ("wd_pp_claims_30", format!("{data}/synth/pp_claims_200.ndjson"), "claims", "claims_infer"),
        // Synthetic & held-out
        ("syn_narrow", format!("{data}/synth/cal_syn_narrow_ndjson.ndjson"), "row", "default"),
        ("syn_wide", format!("{data}/synth/cal_syn_wide_record.ndjson"), "row", "default"),
        ("syn_deep_escaped", format!("{data}/synth/cal_syn_deep_escaped.ndjson"), "row", "default"),
        ("syn_hetero_unions", format!("{data}/synth/cal_syn_hetero_unions.ndjson"), "row", "default"),
        ("ho_github_events", format!("{data}/synth/ho_github_events_and_usual.ndjson"), "row", "default"),
        ("ho_adversarial_map_churn", format!("{data}/synth/ho_adversarial_map_churn.ndjson"), "row", "default"),
        // Adverse uniqueness / order / dup-key / drift
        ("adv_unique_keys_per_row", format!("{data}/synth/adv_unique_keys_per_row.ndjson"), "row", "default"),
        ("adv_shuffled_key_order", format!("{data}/synth/adv_shuffled_key_order.ndjson"), "row", "default"),
        ("adv_dup_null_num", format!("{data}/synth/adv_dup_null_num.ndjson"), "row", "default"),
        ("adv_late_drift", format!("{data}/synth/adv_late_drift.ndjson"), "row", "default"),
    ];

    let mut reports: Vec<CensusReport> = Vec::new();
    println!(
        "{:<24} {:>7} {:>9} {:>7} {:>6} {:>6} {:>6} {:>6} {:>6} {:>6} {:>7} {:>6} {:>6} {:>7}",
        "workload", "rows", "keys", "distK", "rowU", "objU", "gKey%", "nSlt%", "sPrd%", "absO%", "shAbsK%", "ndFac", "sibDp", "unifS%"
    );
    for (name, path, col, mode) in workloads {
        let rows = load_rows(&path, col, None);
        let (wrap, cfg) = config_for(mode);
        let r = run_census(name, &rows, wrap, &cfg);
        println!(
            "{:<24} {:>7} {:>9} {:>7} {:>6.3} {:>6.3} {:>6.1} {:>6.1} {:>6.1} {:>6.1} {:>7.1} {:>6.1}x {:>5.1}x {:>6.1}",
            r.workload,
            r.rows_non_empty,
            r.total_keys,
            r.distinct_keys,
            r.skel_row_u_over_n,
            r.obj_skel_u_over_n,
            r.global_last_key_hit_pct,
            r.node_slot_key_hit_pct,
            r.shape_pred_key_hit_pct,
            r.absorbed_objs_any_order_pct,
            r.absorbed_objs_same_shape_key_share_pct,
            r.node_factoring_ratio,
            r.l2_wide_obj_sibling_dup_ratio,
            r.wide_objs_uniform_slot_pct,
        );
        reports.push(r);
    }

    if let Some(p) = out_path {
        if let Some(parent) = std::path::Path::new(&p).parent() {
            std::fs::create_dir_all(parent).ok();
        }
        std::fs::write(&p, serde_json::to_string_pretty(&reports).unwrap() + "\n")
            .expect("write census json");
        eprintln!("Wrote full census to {p}");
    }
}
