use semantics_check::cost_vocab::op_vocabulary_json;
use semantics_check::counterexamples::run_all_counterexamples;
use semantics_check::exhaustive::run_exhaustive_suite;
use semantics_check::heldout::run_heldout_suite;
use serde_json::json;

fn main() {
    println!("=== genson-core Mechanized Semantics Verification ===");
    println!("Baselines: master=7b97888a734f96d6ccd568a9b6c2d59821e59be3  perf-archaeology=5d32c9ab970462992be551eefe953068c4bda643");
    println!();

    // 1. Write OP-VOCABULARY.json
    let op_vocab = op_vocabulary_json();
    let op_vocab_path = "../../research/OP-VOCABULARY.json";
    std::fs::write(
        op_vocab_path,
        serde_json::to_string_pretty(&op_vocab).expect("serialize op_vocab"),
    )
    .expect("write OP-VOCABULARY.json");
    println!(
        "[OP-VOCAB] wrote {} ({} stages, {} ops)",
        op_vocab_path,
        op_vocab["stage_count"],
        op_vocab["op_count"]
    );

    // 2. Counterexamples
    let ces = run_all_counterexamples();
    let ce_ok = ces.iter().filter(|c| c.confirmed).count();
    println!("\n=== Counterexamples ({}/{} confirmed) ===", ce_ok, ces.len());
    for c in &ces {
        println!(
            "  [{}][{}] {} ({}) — {}",
            if c.confirmed { "CONFIRMED" } else { "FAIL" },
            if c.live_genson_core { "live" } else { "twin" },
            c.id,
            c.label,
            c.detail
        );
    }

    // 3. Exhaustive small-case + 22 Catalan shapes + differential parity
    let ex = run_exhaustive_suite().expect("exhaustive suite failed");
    println!("\n=== Exhaustive Small-Case & Catalan Suite ===");
    println!(
        "  alphabet_docs={}  law_pairs={}  law_triples={}",
        ex.alphabet_docs, ex.law_pairs_checked, ex.law_triples_checked
    );
    println!(
        "  catalan_corpora={}  catalan_shapes_checked={} (n=2..5: 1,2,5,14,14)",
        ex.catalan_corpora_checked, ex.catalan_shapes_checked
    );
    println!(
        "  layer1_live_corpora_exact={}  layer2_live_checks={} (kw_only_diffs={})",
        ex.layer1_live_corpora_checked, ex.layer2_live_checks, ex.layer2_kw_only_diffs
    );

    // 4. Held-out real datasets
    let heldout = run_heldout_suite();
    println!("\n=== Held-Out Real Datasets ({}) ===", heldout.len());
    let mut all_layer1_ok = true;
    for d in &heldout {
        if let Some(err) = &d.error {
            println!("  [ERROR] {}: {}", d.id, err);
            all_layer1_ok = false;
            continue;
        }
        let ok_flag = d.all_6_partitions_byte_identical
            && d.summary_eq_shipped_seq_builder_exact
            && d.all_rows_accepted_by_base_schema;
        if !ok_flag {
            all_layer1_ok = false;
        }
        let lf = &d.partitions[0].metrics;
        let dd = &d.partitions[5].metrics;
        println!(
            "  [{}] {:32} rows={:5} uniq={:5} ({:5.1}%) bytes={:7} schema_b={:6} nodes={:4} parts6={} seq_eq={} accept={}/{} merges_lf={} merges_dd={}",
            if ok_flag { "OK" } else { "MISMATCH" },
            d.id,
            d.rows,
            d.unique_row_summaries,
            d.dedup_ratio * 100.0,
            d.total_input_bytes,
            d.base_schema_bytes,
            d.base_schema_nodes,
            d.all_6_partitions_byte_identical,
            d.summary_eq_shipped_seq_builder_exact,
            d.rows - d.rejected_rows,
            d.rows,
            lf.tree_merges,
            dd.tree_merges
        );
        for l2 in &d.layer2_checks {
            println!(
                "       L2[{:15}] seq_ok={} par_ok={} par==seq(exact/kw)={}/{} twin==seq(exact/kw)={}/{} — {}",
                l2.config_name,
                l2.seq_ok,
                l2.par_ok,
                l2.par_eq_seq_exact,
                l2.par_eq_seq_kw_norm,
                l2.summary_fin_eq_seq_exact,
                l2.summary_fin_eq_seq_kw_norm,
                l2.note
            );
        }
    }

    // 5. EarlyMap crossover checks (36 vectors, CE13-CE16, CE8 preservation, 3 Layer-2 gaps)
    let em = semantics_check::early_map::run_early_map_checks()
        .expect("early_map checks failed");
    println!("\n=== EarlyMap Crossover Verification ===");
    println!(
        "  vectors={}  ce13={}  ce14={}  ce15={}  ce16={}  ce8_div_preserved={}  layer2_gaps={}",
        em.vectors_checked,
        em.ce13_confirmed,
        em.ce14_confirmed,
        em.ce15_confirmed,
        em.ce16_confirmed,
        em.ce8_live_divergence_preserved,
        em.layer2_gaps_preserved
    );

    // 6. Write heldout_census.json
    let census = json!({
        "schema_version": 1,
        "baselines": {
            "master": "7b97888a734f96d6ccd568a9b6c2d59821e59be3",
            "perf_archaeology": "5d32c9ab970462992be551eefe953068c4bda643"
        },
        "counterexamples": ces,
        "exhaustive": ex,
        "heldout_datasets": heldout,
    });
    let census_path = "../../research/data/heldout_census.json";
    std::fs::write(
        census_path,
        serde_json::to_string_pretty(&census).expect("serialize heldout_census"),
    )
    .expect("write heldout_census.json");
    println!("\n[CENSUS] wrote {}", census_path);

    if ce_ok != ces.len() || !ex.all_passed || !all_layer1_ok || !em.all_passed {
        eprintln!(
            "Verification failed: ce_ok={}/{}, ex={}, layer1={}, early_map={}",
            ce_ok, ces.len(), ex.all_passed, all_layer1_ok, em.all_passed
        );
        std::process::exit(1);
    }
    println!("\nALL LAYER-1, LEAN VECTOR, COUNTEREXAMPLE, EARLY-MAP, AND EXHAUSTIVE CHECKS PASSED.");
}
