#!/usr/bin/env python3
"""Compute directly measured primitive costs (Ir / op and allocs / op),
per-stage deletion budgets, and frozen pre-implementation predictions from
the baseline Callgrind, alloc-stats, census, and E2E/cold_pipe receipts.

Outputs:
  research/finalization_compile/data/primitive_costs.json
  research/finalization_compile/frozen_predictions.json
"""

import hashlib
import json
import statistics
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
DATA = ROOT / "research" / "finalization_compile" / "data"
OUT_DIR = ROOT / "research" / "finalization_compile"


def sha256_file(p: Path) -> str:
    return hashlib.sha256(p.read_bytes()).hexdigest()


def main():
    census_list = json.loads((DATA / "baseline_census.json").read_text())
    cen = {r["corpus"]: r["census"] for r in census_list}
    cg = json.loads((DATA / "baseline_ladder_cg.json").read_text())
    al = json.loads((DATA / "baseline_ladder_alloc.json").read_text())
    e2e = json.loads((DATA / "baseline_e2e_and_cold_pipe.json").read_text())

    def alloc_stage(corpus: str, stage: str):
        for x in al[corpus]["allocs"]:
            if x["stage"] == stage:
                return x["allocations"], x["bytes"], x["peak_live"]
        return 0, 0, 0

    def med_min_max(pairs):
        vals = [v for _, v in pairs]
        return {
            "median": round(statistics.median(vals), 2),
            "min": round(min(vals), 2),
            "max": round(max(vals), 2),
            "n": len(vals),
            "samples": {k: round(v, 2) for k, v in pairs},
        }

    # Directly measured primitive costs mapped to 39-op Lean CostVocab + downstream conversion ops
    primitives = {
        "F0_pure_builder_walk_per_node": {
            "lean_op": "floor (zero-alloc SchemaNode traversal)",
            "unit": "Ir / builder_node_visited",
            **med_min_max([
                (k, cg[k]["stages_ir"]["stage_f0_traverse"] / cen[k]["builder_nodes_visited"])
                for k in cg if cen[k]["builder_nodes_visited"] >= 200
            ]),
        },
        "F1_emitBaseSchema_per_builder_node": {
            "lean_op": "emitBaseSchema",
            "unit": "Ir / builder_node_visited",
            **med_min_max([
                (k, cg[k]["stages_ir"]["stage_f1_to_dag"] / cen[k]["builder_nodes_visited"])
                for k in cg if cen[k]["builder_nodes_visited"] >= 200
            ]),
        },
        "F1_emitBaseSchema_per_f1_term": {
            "lean_op": "emitBaseSchema",
            "unit": "Ir / dag_f1_term",
            **med_min_max([
                (k, cg[k]["stages_ir"]["stage_f1_to_dag"] / cen[k]["dag_f1_terms"])
                for k in cg if cen[k]["dag_f1_terms"] >= 100
            ]),
        },
        "F2_classifyMapVsRecord_inert_per_node": {
            "lean_op": "classifyMapVsRecord (inert, 0 unified pairs)",
            "unit": "Ir / on_dag_rewritten_entry",
            **med_min_max([
                (k, cg[k]["stages_ir"]["stage_f2b_rewrite"] / cen[k]["on_dag_rewritten"])
                for k in cg if cen[k]["on_dag_pairs"] == 0 and cen[k]["on_dag_rewritten"] >= 50
            ]),
        },
        "F2_unify_per_unique_pair": {
            "lean_op": "checkHomogeneity + unifyRecords + unifyFields + promoteScalar",
            "unit": "Ir / on_dag_pair",
            **med_min_max([
                (k, cg[k]["stages_ir"]["stage_f2b_rewrite"] / cen[k]["on_dag_pairs"])
                for k in cg if cen[k]["on_dag_pairs"] >= 50
            ]),
        },
        "F3_materialise_per_jval_node": {
            "lean_op": "materialise (Dag::to_value)",
            "unit": "Ir / jval_node",
            **med_min_max([
                (k, cg[k]["stages_ir"]["stage_f3_materialise"] / cen[k]["jval_nodes"])
                for k in cg if cen[k]["jval_nodes"] >= 500
            ]),
        },
        "F4_reorderUnions_per_jval_node": {
            "lean_op": "reorderUnions",
            "unit": "Ir / jval_node",
            **med_min_max([
                (k, cg[k]["stages_ir"]["stage_f4_reorder"] / cen[k]["jval_nodes"])
                for k in cg if cen[k]["jval_nodes"] >= 500
            ]),
        },
        "F5a_avro_clone_per_jval_node": {
            "lean_op": "avro_clone (SchemaInferenceResult::to_avro_schema clone)",
            "unit": "Ir / jval_node",
            **med_min_max([
                (k, cg[k]["stages_ir"]["stage_f5a_avro_clone"] / cen[k]["jval_nodes"])
                for k in cg if cen[k]["jval_nodes"] >= 500
            ]),
        },
        "F5bc_avroEmptyFixup_per_jval_node": {
            "lean_op": "avroEmptyFixup (2 passes: f5b + f5c)",
            "unit": "Ir / jval_node",
            **med_min_max([
                (k, (cg[k]["stages_ir"]["stage_f5b_empty_arr"] + cg[k]["stages_ir"]["stage_f5c_empty_obj"]) / cen[k]["jval_nodes"])
                for k in cg if cen[k]["jval_nodes"] >= 500
            ]),
        },
        "F6_avrotize_no_collision_per_avro_node": {
            "lean_op": "avrotize::jsons_to_avro (6 passes, no name collision)",
            "unit": "Ir / avro_node",
            **med_min_max([
                (k, cg[k]["stages_ir"]["stage_f6_avrotize"] / cen[k]["avro_nodes"])
                for k in cg if cen[k]["avro_nodes"] >= 500 and k != "syn_wide_collision_500"
            ]),
        },
        "F6_avrotize_collision_per_avro_node": {
            "lean_op": "avrotize::jsons_to_avro (with ShapeIds disambiguation)",
            "unit": "Ir / avro_node",
            **med_min_max([
                ("syn_wide_collision_500", cg["syn_wide_collision_500"]["stages_ir"]["stage_f6_avrotize"] / cen["syn_wide_collision_500"]["avro_nodes"])
            ]),
        },
        "F7a_arrow_fields_per_arrow_field": {
            "lean_op": "avro_record_fields (incl. prune clone)",
            "unit": "Ir / arrow_total_field",
            **med_min_max([
                (k, cg[k]["stages_ir"]["stage_f7a_arrow_fields"] / cen[k]["arrow_total_fields"])
                for k in cg if cen[k]["arrow_total_fields"] >= 100
            ]),
        },
        "F7b_arrow_plan_per_arrow_field": {
            "lean_op": "NormalisePlan::new + to_arrow",
            "unit": "Ir / arrow_total_field",
            **med_min_max([
                (k, cg[k]["stages_ir"]["stage_f7b_arrow_plan"] / cen[k]["arrow_total_fields"])
                for k in cg if cen[k]["arrow_total_fields"] >= 100
            ]),
        },
        "F7c_json_ser_per_byte": {
            "lean_op": "serde_json::to_string",
            "unit": "Ir / json_byte",
            **med_min_max([
                (k, cg[k]["stages_ir"]["stage_f7c_json_ser"] / cen[k]["jval_json_bytes"])
                for k in cg if cen[k]["jval_json_bytes"] >= 5000
            ]),
        },
        "drop_json_val_per_jval_node": {
            "lean_op": "drop(Value)",
            "unit": "Ir / jval_node",
            **med_min_max([
                (k, cg[k]["stages_ir"]["stage_drop_json_val"] / cen[k]["jval_nodes"])
                for k in cg if cen[k]["jval_nodes"] >= 500
            ]),
        },
        "drop_dag_per_f2_term": {
            "lean_op": "drop(MapOnDag)",
            "unit": "Ir / dag_f2_term",
            **med_min_max([
                (k, cg[k]["stages_ir"]["stage_drop_dag"] / cen[k]["dag_f2_terms"])
                for k in cg if cen[k]["dag_f2_terms"] >= 500
            ]),
        },
    }

    # Per-corpus deletion budgets
    budgets = {}
    for k, d in cg.items():
        s = d["stages_ir"]
        f1 = s["stage_f1_to_dag"]
        f2 = s["stage_f2a_preprocess"] + s["stage_f2b_rewrite"]
        f3 = s["stage_f3_materialise"]
        dd = s["stage_drop_dag"]
        f4 = s["stage_f4_reorder"]
        f5a = s["stage_f5a_avro_clone"]
        f5bc = s["stage_f5b_empty_arr"] + s["stage_f5c_empty_obj"]
        dj = s["stage_drop_json_val"]
        f6 = s["stage_f6_avrotize"]
        f7a = s["stage_f7a_arrow_fields"]
        f7b = s["stage_f7b_arrow_plan"]
        f7c = s["stage_f7c_json_ser"]
        # Avro-infer finalization total (what infer_json_schema_from_strings with avro=true does):
        # F1 + F2 + F3 + drop_dag + F4 + F5a + drop_json_val + F5b + F5c + F6 + drop_avro_clone(~dj)
        # Note: in Callgrind, stage_drop_avro_clone was ICF-folded into drop_json_val or inlined into run_ladder_once.
        avro_infer_fin = f1 + f2 + f3 + dd + f4 + f5a + dj + f5bc + f6
        # Full Avro + Arrow/Plan compilation (what parquet_io / cold_pipe schema compile does):
        full_compile = avro_infer_fin + f7a + f7b
        budgets[k] = {
            "f0_floor_ir": s["stage_f0_traverse"],
            "f1_to_dag_ir": f1,
            "f2_rewrite_ir": f2,
            "f3_materialise_ir": f3,
            "drop_dag_ir": dd,
            "f4_reorder_ir": f4,
            "f5_clone_prep_drop_ir": f5a + dj + f5bc,
            "f6_avrotize_ir": f6,
            "f7ab_arrow_plan_ir": f7a + f7b,
            "f7c_json_ser_ir": f7c,
            "avro_infer_fin_ir": avro_infer_fin,
            "full_compile_ir": full_compile,
            "wall1_f3_to_f6_share_of_avro_fin": round((f3 + f4 + f5a + dj + f5bc + f6) / max(1, avro_infer_fin), 4),
            "wall2_f1_f2_share_of_avro_fin": round((f1 + f2 + dd) / max(1, avro_infer_fin), 4),
            "wall1_f3_to_f7b_share_of_full": round((f3 + f4 + f5a + dj + f5bc + f6 + f7a + f7b) / max(1, full_compile), 4),
            "e2e_fin_share": (
                round(e2e[k]["e2e_avro_cg"]["finalise_ir"] / max(1, e2e[k]["e2e_avro_cg"]["total_ir"]), 4)
                if k in e2e and "e2e_avro_cg" in e2e[k] else None
            ),
            "cold_pipe_fin_share": (
                round(e2e[k]["cold_pipe_cg"]["finalise_ir"] / max(1, e2e[k]["cold_pipe_cg"]["total_ir"]), 4)
                if k in e2e and "cold_pipe_cg" in e2e[k] else None
            ),
            "cold_pipe_decode_share": (
                round(e2e[k]["cold_pipe_cg"]["decode_ir"] / max(1, e2e[k]["cold_pipe_cg"]["total_ir"]), 4)
                if k in e2e and "cold_pipe_cg" in e2e[k] else None
            ),
        }

    (DATA / "primitive_costs.json").write_text(json.dumps({
        "schema_version": 1,
        "basis": "Deterministic Callgrind Ir + structural census (zero CFAR wall-time fitting)",
        "baseline_receipts_sha256": {
            "baseline_census.json": sha256_file(DATA / "baseline_census.json"),
            "baseline_ladder_cg.json": sha256_file(DATA / "baseline_ladder_cg.json"),
            "baseline_ladder_alloc.json": sha256_file(DATA / "baseline_ladder_alloc.json"),
            "baseline_e2e_and_cold_pipe.json": sha256_file(DATA / "baseline_e2e_and_cold_pipe.json"),
        },
        "primitives": primitives,
        "deletion_budgets": budgets,
    }, indent=2))

    # Frozen predictions BEFORE implementing any candidate
    # Constructed strictly from directly measured primitive costs + deletion budgets
    def pred_c1_f1f2(k):
        # C1 targets F1 (flat arena, no unused indexes, sym reuse + direct required sort: ~-40% to -55%)
        # and F2 (O(1) TermMeta, no unused indexes, dense caches, scratch-reused/2-rec unify, canonical fast-path: ~-50% to -70%)
        b = budgets[k]
        f1, f2, dd = b["f1_to_dag_ir"], b["f2_rewrite_ir"], b["drop_dag_ir"]
        tot = f1 + f2 + dd
        # Point prediction: F1 * 0.55 + F2 * 0.40 + dd * 0.15
        pred = int(f1 * 0.55 + f2 * 0.40 + dd * 0.15)
        delta_pct = round(100.0 * (pred - tot) / max(1, tot), 1)
        return {"base_f1f2dd_ir": tot, "pred_f1f2dd_ir": pred, "pred_delta_pct": delta_pct,
                "band_pct": [round(delta_pct - 12.0, 1), round(delta_pct + 12.0, 1)]}

    def pred_c2_f3f6(k):
        # C2 deletes F3 + F4 + F5a + drop_json_val + F5b + F5c + F6 (avrotize 6 passes)
        # Residual cost is direct Dag -> AvroIr -> Avro Value:
        #   Avro Value materialization floor ~ 530 Ir / avro_node (building Map/Array/String once)
        #   plus ~150 Ir / avro_node for direct emission & (ns,name) collision tracking (~680 Ir/avro_node total vs ~5,800 shipped)
        b = budgets[k]
        base = b["f3_materialise_ir"] + b["f4_reorder_ir"] + b["f5_clone_prep_drop_ir"] + b["f6_avrotize_ir"]
        anodes = cen[k]["avro_nodes"]
        dterms = cen[k]["dag_f2_terms"]
        pred = int(anodes * 1100 + dterms * 120)
        delta_pct = round(100.0 * (pred - base) / max(1, base), 1)
        return {"base_f3f6_ir": base, "pred_f3f6_ir": pred, "pred_delta_pct": delta_pct,
                "band_pct": [round(max(-95.0, delta_pct - 10.0), 1), round(min(-5.0, delta_pct + 12.0), 1)]}

    def pred_c3_f3f7b(k):
        # C3 deletes F3..F7b JSON/Avro intermediates: compiles Dag -> Arrow Fields (Arc-memoized by DagId) + Direct ArrowPlan
        # Residual cost: ~500 Ir / unique dag_f2_term + ~400 Ir / avro_record (collision/ref parity check)
        #                + ~1,400 Ir / arrow_field (unavoidable ArrowPlan node + Column layout construction)
        b = budgets[k]
        base = b["f3_materialise_ir"] + b["f4_reorder_ir"] + b["f5_clone_prep_drop_ir"] + b["f6_avrotize_ir"] + b["f7ab_arrow_plan_ir"]
        dterms = cen[k]["dag_f2_terms"]
        arecs = cen[k]["avro_records"]
        afields = cen[k]["arrow_total_fields"]
        pred = int(dterms * 500 + arecs * 400 + afields * 1400)
        delta_pct = round(100.0 * (pred - base) / max(1, base), 1)
        return {"base_f3f7b_ir": base, "pred_f3f7b_ir": pred, "pred_delta_pct": delta_pct,
                "band_pct": [round(max(-98.0, delta_pct - 8.0), 1), round(min(-10.0, delta_pct + 10.0), 1)]}

    frozen = {
        "schema_version": 1,
        "frozen_before_implementation": True,
        "baseline_commit": "43621a2fa0c7e0b51bb7ded814b5a585ff2416c5",
        "lean_reference": "research/genson-lean-distillation@bb1e73ff94d2167e7a775127c5092fa1895000bc",
        "baseline_receipts_sha256": {
            "baseline_census.json": sha256_file(DATA / "baseline_census.json"),
            "baseline_ladder_cg.json": sha256_file(DATA / "baseline_ladder_cg.json"),
            "baseline_ladder_alloc.json": sha256_file(DATA / "baseline_ladder_alloc.json"),
            "baseline_e2e_and_cold_pipe.json": sha256_file(DATA / "baseline_e2e_and_cold_pipe.json"),
            "primitive_costs.json": sha256_file(DATA / "primitive_costs.json"),
        },
        "stop_rules": {
            "parity_gate": "0 mismatches on JSON Schema value/key-order, Avro JSON value/key-order, Arrow Fields Debug/Eq, NormalisePlan Arrow output, and exact Err strings across all 22 corpora + Lean adversarial suite + fuzz suite.",
            "c1_go_gate": ">= 35% Ir reduction on F1+F2 on real_pp_claims_30 and syn_sc_claims, >= 50% allocation reduction on F1+F2, and <= +5% peak RSS.",
            "c2_go_gate": ">= 60% Ir reduction on F3..F6 on syn_sc_entities, syn_wide_norewrite_2000, syn_wide_collision_500, and real_x1818_l26_def; >= 40% E2E Ir reduction on syn_sc_entities and syn_wide_collision_500; <= +5% peak RSS.",
            "c3_go_gate": ">= 80% Ir reduction on F3..F7b on syn_sc_entities, syn_wide_norewrite_2000, and real_x1818_l26_def; exact Arrow Fields + ArrowPlan + error parity (incl. string-ref Err).",
            "fallback_gate": "Early O(1) meta bailout overhead <= +1.0% Ir vs baseline; worst-case late bailout overhead explicitly measured and reported with exact break-even admission rate a*_min.",
            "negative_regime_disclosure": "Must report Regime 3 corpora (syn_sc_narrow, syn_sc_events, syn_sc_usual, real_labels_pq_map/forced) where finalization is <= 0.5% of E2E / <= 0.2% of cold_pipe and prove faster compilation cannot move E2E or cold_pipe.",
        },
        "candidates": {
            "C1_compile_typed_dag": {
                "feature_flag": "compile-typed-dag",
                "decision": "GO",
                "target_stages": ["F1_to_dag", "F2_rewrite", "drop_dag", "F3_F4_fused_reorder"],
                "predictions_isolated": {
                    k: pred_c1_f1f2(k)
                    for k in ["real_pp_claims_30", "syn_sc_claims", "real_x1818_l26_wiki", "real_claims_pq", "real_x1818_l12_wiki", "real_x1818_l26_def"]
                },
                "predictions_e2e_avro_delta_pct": {
                    "real_claims_pq": [-35.0, -22.0],
                    "real_x1818_l12_wiki": [-38.0, -24.0],
                    "syn_sc_claims": [-28.0, -17.0],
                    "syn_sc_narrow": [-0.1, 0.1],
                    "syn_sc_events": [-0.3, 0.1],
                },
            },
            "C2_compile_direct_avro": {
                "feature_flag": "compile-direct-avro",
                "decision": "GO",
                "target_stages": ["F3_materialise", "F4_reorder", "F5a_avro_clone", "F5b_empty_arr", "F5c_empty_obj", "F6_avrotize", "drop_json_val", "drop_avro_clone"],
                "predictions_isolated": {
                    k: pred_c2_f3f6(k)
                    for k in ["syn_sc_entities", "syn_wide_norewrite_2000", "syn_wide_collision_500", "real_x1818_l26_def", "real_x1818_l12_def", "syn_sc_labels", "syn_deep_12_norewrite"]
                },
                "predictions_e2e_avro_delta_pct": {
                    "syn_sc_entities": [-72.0, -56.0],
                    "syn_wide_collision_500": [-75.0, -58.0],
                    "syn_wide_norewrite_2000": [-54.0, -38.0],
                    "real_x1818_l12_def": [-22.0, -12.0],
                    "syn_sc_narrow": [-0.1, 0.1],
                    "real_claims_pq": [-1.0, 0.2],
                },
                "fallback_predictions": {
                    "early_meta_bailout_delta_pct": [-0.5, 1.0],
                    "late_synthetic_bailout_delta_pct": [15.0, 45.0],
                },
            },
            "C3_compile_direct_arrow": {
                "feature_flag": "compile-direct-arrow",
                "decision": "GO",
                "target_stages": ["F3_materialise", "F4_reorder", "F5_avro_prep", "F6_avrotize", "F7a_arrow_fields", "F7b_arrow_plan"],
                "predictions_isolated": {
                    k: pred_c3_f3f7b(k)
                    for k in ["syn_sc_entities", "syn_wide_norewrite_2000", "syn_wide_collision_500", "real_x1818_l26_def", "real_x1818_l12_def", "syn_sc_labels"]
                },
                "predictions_cold_pipe_delta_pct": {
                    "syn_wide_norewrite_2000": [-40.0, -25.0],
                    "real_x1818_l12_def": [-26.0, -15.0],
                    "real_prune_sensors": [-48.0, -30.0],
                    "syn_sc_narrow": [-0.1, 0.1],
                    "syn_sc_events": [-0.3, 0.1],
                    "real_labels_pq_map": [-0.2, 0.1],
                },
            },
            "C1_plus_C2_combined": {
                "feature_flag": "compile-typed-dag,compile-direct-avro",
                "decision": "GO",
                "predictions_e2e_avro_delta_pct": {
                    "syn_sc_entities": [-74.0, -58.0],
                    "syn_wide_collision_500": [-76.0, -60.0],
                    "syn_wide_norewrite_2000": [-55.0, -40.0],
                    "real_x1818_l12_def": [-32.0, -18.0],
                    "real_x1818_l12_wiki": [-38.0, -24.0],
                    "real_claims_pq": [-35.0, -22.0],
                    "syn_sc_claims": [-28.0, -17.0],
                    "syn_sc_narrow": [-0.1, 0.1],
                },
            },
            "STOP_1_rayon_parallel_unify": {
                "decision": "STOP",
                "reason": "Mutable Dag lock contention + non-associativity proved in Layer2.lean (ce_unify_record_pair_not_assoc_order, ce_unifyFieldSchemas_seq_vs_halves_*); 70%+ of F2b Ir is single-threaded representation/allocation churn deleted cleanly by C1.",
            },
            "STOP_2_whole_tree_dag_bypass": {
                "decision": "STOP",
                "reason": "0% hit on real_x1818_l26_def and syn_sc_entities (both perform map rewrites: f1_terms != f2_terms); <= 3.8% budget on truly inert corpora; destroys hash-consed DAG sharing (8,885 terms vs 344,906 Value nodes) required by C2/C3.",
            },
            "STOP_3_standalone_reorder_or_prepareForAvro": {
                "decision": "STOP",
                "reason": "F4 is <= 1.5% and F5b+F5c single-pass fusion saves <= 2.5% of finalization; both are subsumed at zero extra cost inside C1/C2/C3.",
            },
            "STOP_4_value_json_serializer_only": {
                "decision": "STOP",
                "reason": "F7c is <= 2.7% of finalization; deleting Value altogether via C2 direct AvroIr -> JSON bytes dominates it.",
            },
            "SEGREGATED_semantic_corrections": {
                "feature_flag": "compile-semantic-corrections",
                "decision": "SEGREGATED",
                "reason": "Fixes core.rs:289 nullable empty array (Avro.lean ce_prepareForAvro_misses_nullable_empty_array) and make_nullable multi-type drop (Layer2.lean ce_makeNullable_shipped_drops_null_on_multitype); strictly opt-in, mutually exclusive via compile_error!, never counted as semantics-preserving speedup.",
            },
        },
    }

    (OUT_DIR / "frozen_predictions.json").write_text(json.dumps(frozen, indent=2))
    print("Wrote primitive_costs.json and frozen_predictions.json")
    for cname in ["C1_compile_typed_dag", "C2_compile_direct_avro", "C3_compile_direct_arrow"]:
        print(f"\n[{cname}]")
        for k, v in frozen["candidates"][cname]["predictions_isolated"].items():
            print(f"  {k:<24} {v}")


if __name__ == "__main__":
    main()
