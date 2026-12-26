#!/usr/bin/env python3
"""Constructor-first pricing test for M1 candidates using frozen_model.json v2.0.0.

NEVER modifies frozen_model.json. Prices every candidate on IDENTICAL original input bytes,
explicitly charging:
  - unchanged lexer work (tape_lex_byte, tape_lex_token)
  - admission predicate checks per object / per entry (m1_predicate_check, m1_admit_entry)
  - intermediate construction, drop, and peak live bytes
  - fallback replay cost (0% / 1% / 100%)
  - merge, finalization, and normalization (cold_pipe)

Uses research/m1_crossover/cost_model_ref/scripts/price_lean_ops.py directly.
"""

from __future__ import annotations

import hashlib
import json
import sys
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[3]
REF_DIR = REPO_ROOT / "research" / "m1_crossover" / "cost_model_ref"
sys.path.insert(0, str(REF_DIR / "scripts"))
from price_lean_ops import price_pipeline  # noqa: E402

FROZEN_MODEL_PATH = REF_DIR / "frozen_model.json"
EXPECTED_FROZEN_SHA256 = "023c6a64dbff80ad9a926de892c11ac4665b6fb78fdff1f4390ab8aa8c5c4924"
CENSUS_PATH = REPO_ROOT / "research" / "m1_crossover" / "data" / "wikidata_prevalence_census.json"
OUT_JSON = REPO_ROOT / "research" / "m1_crossover" / "data" / "constructor_pricing.json"


def verify_frozen() -> dict:
    raw = FROZEN_MODEL_PATH.read_bytes()
    sha = hashlib.sha256(raw).hexdigest()
    assert sha == EXPECTED_FROZEN_SHA256, f"frozen_model.json SHA changed: {sha}"
    return json.loads(raw.decode("utf-8"))


def pct(new: float, base: float) -> float:
    return round((new - base) / max(base, 1.0) * 100.0, 2)


def main() -> None:
    model = verify_frozen()
    census = json.loads(CENSUS_PATH.read_text(encoding="utf-8"))
    c0 = census["datasets"]["c0"]["columns"]

    # Reference operation counts from 0468d61 cal_wd_c0_* and lean_pricing_spec.json
    # Identical original input bytes for every arm!

    # 1. c0 labels (10k rows, 13.24 MB, 557,521 entries, 564 distinct keys, 0 empty, 100% string)
    labels_bytes = c0["labels"]["total_bytes"]       # 13,236,753
    labels_entries = c0["labels"]["total_entries"]   # 557,521
    labels_dkeys = c0["labels"]["distinct_keys"]     # 564
    labels_tokens = 1_125_042                        # exact 0468d61 cal_wd_c0_labels

    # Baseline c0 labels under explicit force_field_types={"labels":"map"}
    # (note: merge_forced_rows uninterns + to_schema() on every distinct row ~9,916 rows * ~57 nodes = ~566k to_schema_value_node!)
    # We also compare against production map_threshold=0 (NOT forced!)
    spec_pipelines = [
        # --- GROUP A: c0 labels (forced-map) — 0 empty rows, 100% v1 & v2 admissible ---
        {
            "id": "base_c0_labels_prod_map_thresh0",
            "description": "Shipped 7b97888 production call on c0 labels (map_threshold=0, NOT forced-map)",
            "ops": {
                "tape_lex_byte": labels_bytes,
                "tape_lex_token": labels_tokens,
                "row_key_insert_new": 2013,
                "row_obj_new": 9916,
                "state_hash_obj_req_rehash": 566554,
                "row_hash_dedup": 10000,
                "absorb_interned_visit": 19821,
                "ordermap_insert": 565,
                "to_dag_node": 3,
                "rewrite_visit_node": 3,
                "map_homog_check_prop": 564,
                "dag_materialise_node": 10,
                "reorder_unions_node": 10,
                "avrotize_node": 10,
            },
            "intermediates": [
                {"name": "RowStates_per_block", "build_ops": {"rayon_block_dispatch": 32}, "drop_allocs": 12000, "peak_live_bytes": 2_000_000},
            ],
            "parallel_threads": 4,
            "batch_skew": 1.933,
        },
        {
            "id": "base_c0_labels_forced_7b97888",
            "description": "Shipped 7b97888 explicit force_field_types={labels:map} on c0 labels (10k rows, 0 empty, merge_forced_rows)",
            "ops": {
                "tape_lex_byte": labels_bytes,
                "tape_lex_token": labels_tokens,
                "row_key_insert_new": 2013,
                "row_obj_new": 9916,
                "state_hash_obj_req_rehash": 566554,
                "absorb_interned_visit": 566554,
                "ordermap_insert": 9916,
                "to_schema_value_node": 566554,
                "force_map_values_node": 9916,
                "to_dag_node": 3,
                "rewrite_visit_node": 3,
                "dag_materialise_node": 10,
                "reorder_unions_node": 10,
                "avrotize_node": 10,
            },
            "intermediates": [
                {"name": "merge_forced_rows_unintern_buffers", "build_ops": {"rayon_block_dispatch": 100}, "drop_allocs": 566554, "peak_live_bytes": 4_000_000},
            ],
            "parallel_threads": 4,
            "batch_skew": 1.933,
        },
        {
            "id": "m1_s1_c0_labels_forced",
            "description": "M1-S1 (strict non-empty scalar forced-map) on c0 labels (100% admitted, 0% fallback)",
            "ops": {
                "tape_lex_byte": labels_bytes,
                "tape_lex_token": labels_tokens,
                "row_key_insert_new": 1,
                "row_obj_new": 1,
                "state_hash_obj_req_rehash": 0,
                "absorb_interned_visit": 1,
                "ordermap_insert": 1,
                "to_dag_node": 3,
                "rewrite_visit_node": 3,
                "dag_materialise_node": 10,
                "reorder_unions_node": 10,
                "avrotize_node": 10,
            },
            "intermediates": [
                # Charge admission predicate per entry (proxied by prop_linear_probe 3.0 Ir) + per object (row_obj_pos_hit 18.0 Ir)
                {"name": "EarlyMap_Predicate_And_Admission", "build_ops": {"prop_linear_probe": labels_entries, "row_obj_pos_hit": 10000, "rayon_block_dispatch": 32}, "drop_allocs": 32, "peak_live_bytes": 4096},
            ],
            "parallel_threads": 4,
            "batch_skew": 1.933,
        },
        {
            "id": "m1_s1_c0_labels_forced_late_fallback",
            "description": "M1-S1 worst-case late incompatible value (row 9999 fails -> full 2-pass replay of 7b97888)",
            "ops": {
                "tape_lex_byte": labels_bytes * 2,
                "tape_lex_token": labels_tokens * 2,
                "row_key_insert_new": 2013,
                "row_obj_new": 9916,
                "state_hash_obj_req_rehash": 566554,
                "absorb_interned_visit": 566554,
                "ordermap_insert": 9916,
                "to_schema_value_node": 566554,
                "force_map_values_node": 9916,
                "to_dag_node": 3,
                "rewrite_visit_node": 3,
                "dag_materialise_node": 10,
                "reorder_unions_node": 10,
                "avrotize_node": 10,
            },
            "intermediates": [
                {"name": "EarlyMap_Failed_Pass1_And_Drop", "build_ops": {"prop_linear_probe": labels_entries, "row_obj_pos_hit": 10000, "rayon_block_dispatch": 32}, "drop_allocs": 32, "peak_live_bytes": 4096},
                {"name": "merge_forced_rows_unintern_buffers", "build_ops": {"rayon_block_dispatch": 100}, "drop_allocs": 566554, "peak_live_bytes": 4_000_000},
            ],
            "parallel_threads": 4,
            "batch_skew": 1.933,
        },
        # --- GROUP B: c0 sitelinks (forced-map, 10k rows, 28.7 MB, RECORD-valued, NOT scalar!) ---
        {
            "id": "base_c0_sitelinks_forced_7b97888",
            "description": "Shipped 7b97888 cold forced-map on c0 sitelinks (matches 0468d61 ref_c0_sitelinks_forced_7b97888)",
            "ops": {
                "tape_lex_byte": 28719827,
                "tape_lex_token": 3374383,
                "row_key_insert_new": 2490,
                "row_obj_new": 9779,
                "state_hash_obj_req_rehash": 427222,
                "absorb_interned_visit": 2105366,
                "ordermap_insert": 9718,
                "to_schema_value_node": 2095648,
                "to_dag_node": 7,
                "rewrite_visit_node": 7,
                "dag_materialise_node": 29,
                "reorder_unions_node": 29,
                "avrotize_node": 29,
            },
            "intermediates": [
                {"name": "merge_forced_rows_unintern_to_schema_buffers", "build_ops": {"rayon_block_dispatch": 100}, "drop_allocs": 3989167, "peak_live_bytes": 10_320_000},
            ],
            "parallel_threads": 4,
            "batch_skew": 2.3968,
        },
        {
            "id": "m1_s2_c0_sitelinks_forced_fallback",
            "description": "M1-S1/S2 (scalar-only) on c0 sitelinks: REJECTED at row 0 -> falls back to 7b97888",
            "ops": {
                "tape_lex_byte": 28719827,
                "tape_lex_token": 3374383,
                "row_key_insert_new": 2490,
                "row_obj_new": 9779,
                "state_hash_obj_req_rehash": 427222,
                "absorb_interned_visit": 2105366,
                "ordermap_insert": 9718,
                "to_schema_value_node": 2095648,
                "to_dag_node": 7,
                "rewrite_visit_node": 7,
                "dag_materialise_node": 29,
                "reorder_unions_node": 29,
                "avrotize_node": 29,
            },
            "intermediates": [
                # Row 0 rejected immediately upon seeing record value -> tiny overhead if short-circuit per chunk/row!
                {"name": "EarlyMap_FastReject_Row0", "build_ops": {"prop_linear_probe": 100, "row_obj_pos_hit": 100, "rayon_block_dispatch": 32}, "drop_allocs": 32, "peak_live_bytes": 4096},
                {"name": "merge_forced_rows_unintern_to_schema_buffers", "build_ops": {"rayon_block_dispatch": 100}, "drop_allocs": 3989167, "peak_live_bytes": 10_320_000},
            ],
            "parallel_threads": 4,
            "batch_skew": 2.3968,
        },
        {
            "id": "m1_r2_c0_sitelinks_direct_dag_bypass",
            "description": "M1-R2: Direct RowStates -> OnDag per-row forced-map bypass in merge_forced_rows (preserves CE8 parity; NO unintern()/to_schema())",
            "ops": {
                "tape_lex_byte": 28719827,
                "tape_lex_token": 3374383,
                "row_key_insert_new": 2490,
                "row_obj_new": 9779,
                "state_hash_obj_req_rehash": 427222,
                "absorb_interned_visit": 9718,
                "ordermap_insert": 9718,
                "to_dag_node": 419991,  # direct RowStates -> Dag on distinct rows' record values (1x per sitelink entry? Wait: memoized by state_id!)
                "dag_intern_lookup": 419991,
                "dag_intern_insert": 9718,
                "force_map_values_node": 9718,
                "unify_pair_compute": 2112,  # 2,112 rows mix empty-badges and nonempty-badges!
                "rewrite_visit_node": 7,
                "dag_materialise_node": 29,
                "reorder_unions_node": 29,
                "avrotize_node": 29,
            },
            "intermediates": [
                {"name": "Direct_RowStates_To_Dag_PerRow_Force", "build_ops": {"rayon_block_dispatch": 100}, "drop_allocs": 9718, "peak_live_bytes": 2_000_000},
            ],
            "parallel_threads": 4,
            "batch_skew": 2.3968,
        },
        {
            "id": "m1_r2_memoized_c0_sitelinks_direct_dag_bypass",
            "description": "M1-R2 (state-memoized): Direct RowStates->forced value schema using memoized StateId (4 unique value states: empty-badges, non-empty-badges, etc.) — preserves CE8 parity!",
            "ops": {
                "tape_lex_byte": 28719827,
                "tape_lex_token": 3374383,
                "row_key_insert_new": 2490,
                "row_obj_new": 9779,
                "state_hash_obj_req_rehash": 427222,
                "absorb_interned_visit": 19436,  # 9,718 rows * 2 nodes (outer + forced map value)
                "ordermap_insert": 9718,
                "force_map_values_node": 9718,
                "unify_pair_compute": 2,  # only 2 distinct badge-shape pairs across all sitelinks (memoized by StateId!)
                "to_dag_node": 7,
                "rewrite_visit_node": 7,
                "dag_materialise_node": 29,
                "reorder_unions_node": 29,
                "avrotize_node": 29,
            },
            "intermediates": [
                {"name": "Direct_ForcedMap_RowStates_SideCache", "build_ops": {"rayon_block_dispatch": 100, "row_obj_hash_hit": 419991}, "drop_allocs": 9718, "peak_live_bytes": 524_288},
            ],
            "parallel_threads": 4,
            "batch_skew": 2.3968,
        },
        {
            "id": "m1_r3_segregated_semcorr_postmerge_sitelinks",
            "description": "M1-R3 (SEGREGATED SEMANTIC-CORRECTION TRACK — fixes CE8 by deferring force_field_types post-merge; NOT semantics-preserving vs 7b97888 par!)",
            "ops": {
                "tape_lex_byte": 28719827,
                "tape_lex_token": 3374383,
                "row_key_insert_new": 2490,
                "row_obj_new": 9779,
                "state_hash_obj_req_rehash": 427222,
                "row_hash_dedup": 10000,
                "absorb_interned_visit": 2481,
                "ordermap_insert": 827,
                "to_dag_node": 830,
                "force_map_values_node": 1,
                "unify_pair_compute": 2,
                "rewrite_visit_node": 7,
                "dag_materialise_node": 29,
                "reorder_unions_node": 29,
                "avrotize_node": 29,
            },
            "intermediates": [
                {"name": "PostMerge_Defer_Flag_Only", "build_ops": {"rayon_block_dispatch": 32}, "drop_allocs": 16, "peak_live_bytes": 4096},
            ],
            "parallel_threads": 4,
            "batch_skew": 2.3968,
        },
        # --- GROUP C: c0 claims (10k rows, 374.8 MB) — Challenge to -14.9% Ir forecast! ---
        {
            "id": "ref_c0_claims_infer_7b97888",
            "description": "Shipped 7b97888 cold claims inference (identical original input: 374.8 MB, 35.86M tokens)",
            "ops": {
                "tape_lex_byte": 374833386,
                "tape_lex_token": 35864521,
                "row_key_insert_new": 18176,
                "row_obj_new": 49364,
                "state_hash_obj_req_rehash": 653469,
                "row_hash_dedup": 10000,
                "absorb_interned_visit": 250374,
                "ordermap_insert": 51646,
                "to_dag_node": 124062,
                "rewrite_visit_node": 54,
                "unify_pair_compute": 9191,
                "map_homog_check_prop": 8181,
                "dag_materialise_node": 391,
                "reorder_unions_node": 391,
                "avrotize_node": 391,
            },
            "intermediates": [
                {"name": "RowStates_per_block", "build_ops": {"rayon_block_dispatch": 32}, "drop_allocs": 280000, "peak_live_bytes": 35_000_000},
                {"name": "Dag_intern_scratch", "build_ops": {"dag_intern_lookup": 211319}, "drop_allocs": 27000, "peak_live_bytes": 56_000_000},
            ],
            "parallel_threads": 4,
            "batch_skew": 1.8043,
        },
        {
            "id": "orig_0468d61_m1_c_claims_biased",
            "description": "ORIGINAL 0468d61 lean_m1_compact_summary_c0 (BIASED: drops 1,434,581 tape_lex_token from offline pre-collapse!)",
            "ops": {
                "tape_lex_byte": 374833386,
                "tape_lex_token": 34429940,  # <-- BIASED: -1.435M free tokens!
                "row_key_insert_new": 297,
                "row_obj_new": 7791,
                "state_hash_obj_req_rehash": 10926,
                "row_hash_dedup": 10000,
                "absorb_interned_visit": 3621,
                "ordermap_insert": 229,
                "to_dag_node": 105,
                "rewrite_visit_node": 48,
                "unify_pair_compute": 0,
                "dag_materialise_node": 391,
                "reorder_unions_node": 391,
                "avrotize_node": 391,
            },
            "intermediates": [
                {"name": "MapPath_Classifier_And_RetryTable", "build_ops": {"row_key_hash_hit": 2316470, "dag_sym_lookup": 5000}, "drop_allocs": 256, "peak_live_bytes": 262_144},
            ],
            "parallel_threads": 4,
            "batch_skew": 1.8043,
        },
        {
            "id": "m1_c_claims_constructor_first_identical_input",
            "description": "M1-C corrected: IDENTICAL 35,864,521 tokens + charged path-stack/predicate/no_unify/force_record checks on all 3.88M objects & 16.59M keys (NOT even counting fallback!)",
            "ops": {
                "tape_lex_byte": 374833386,
                "tape_lex_token": 35864521,  # <-- RESTORED identical input tokens!
                "row_key_insert_new": 297,
                "row_obj_new": 7791,
                "state_hash_obj_req_rehash": 10926,
                "row_hash_dedup": 10000,
                "absorb_interned_visit": 3621,
                "ordermap_insert": 229,
                "to_dag_node": 105,
                "rewrite_visit_node": 48,
                "unify_pair_compute": 0,
                "dag_materialise_node": 391,
                "reorder_unions_node": 391,
                "avrotize_node": 391,
            },
            "intermediates": [
                # Real constructor overhead: 3,876,519 objects path-stack push/pop (row_obj_pos_hit 18 Ir),
                # 16,586,333 keys predicate check (row_key_hash_hit 32 Ir for no_unify/force_field_types/force_scalar_promotion),
                # plus retry table for non-admissible paths
                {
                    "name": "Constructor_PathStack_And_Predicate_Checks",
                    "build_ops": {
                        "row_obj_pos_hit": 3876519,
                        "row_key_hash_hit": 16586333,
                        "dag_sym_lookup": 452906,
                    },
                    "drop_allocs": 256,
                    "peak_live_bytes": 262_144,
                },
            ],
            "parallel_threads": 4,
            "batch_skew": 1.8043,
        },
        {
            "id": "m1_c_claims_with_100pct_fallback_if_unguarded",
            "description": "M1-C if late heterogeneous/Layer-2 gap triggers full fallback replay (lb_cannot_merge_keys_before_commit_general!)",
            "ops": {
                "tape_lex_byte": 374833386,
                "tape_lex_token": 35864521,
                "row_key_insert_new": 18176,
                "row_obj_new": 49364,
                "state_hash_obj_req_rehash": 653469,
                "row_hash_dedup": 10000,
                "absorb_interned_visit": 250374,
                "ordermap_insert": 51646,
                "to_dag_node": 124062,
                "rewrite_visit_node": 54,
                "unify_pair_compute": 9191,
                "map_homog_check_prop": 8181,
                "dag_materialise_node": 391,
                "reorder_unions_node": 391,
                "avrotize_node": 391,
            },
            "intermediates": [
                {"name": "RowStates_per_block", "build_ops": {"rayon_block_dispatch": 32}, "drop_allocs": 280000, "peak_live_bytes": 35_000_000},
                {"name": "Dag_intern_scratch", "build_ops": {"dag_intern_lookup": 211319}, "drop_allocs": 27000, "peak_live_bytes": 56_000_000},
                {
                    "name": "Failed_EarlyMap_Constructor_Overhead",
                    "build_ops": {
                        "row_obj_pos_hit": 3876519,
                        "row_key_hash_hit": 16586333,
                        "dag_sym_lookup": 452906,
                    },
                    "drop_allocs": 256,
                    "peak_live_bytes": 262_144,
                },
            ],
            "parallel_threads": 4,
            "batch_skew": 1.8043,
        },
        # --- GROUP D: Cold End-to-End (infer + normalise) dilution on c0 labels ---
        {
            "id": "cold_pipe_base_c0_labels_forced",
            "description": "End-to-end infer+normalise on c0 labels (forced-map, 7b97888)",
            "ops": {
                "tape_lex_byte": labels_bytes * 2,
                "tape_lex_token": labels_tokens * 2,
                "row_key_insert_new": 2013,
                "row_obj_new": 9916,
                "state_hash_obj_req_rehash": 566554,
                "absorb_interned_visit": 566554,
                "ordermap_insert": 9916,
                "to_schema_value_node": 566554,
                "force_map_values_node": 9916,
                "to_dag_node": 3,
                "rewrite_visit_node": 3,
                "dag_materialise_node": 10,
                "reorder_unions_node": 10,
                "avrotize_node": 10,
                "strict_fits_node": labels_tokens,
                "typed_put_map_entry": labels_entries,
                "typed_put_scalar": labels_entries,
            },
            "intermediates": [
                {"name": "merge_forced_rows_unintern_buffers", "build_ops": {"rayon_block_dispatch": 100}, "drop_allocs": 566554, "peak_live_bytes": 4_000_000},
            ],
            "parallel_threads": 4,
            "batch_skew": 1.933,
        },
        {
            "id": "cold_pipe_m1_s1_c0_labels_forced",
            "description": "End-to-end infer+normalise on c0 labels (forced-map, M1-S1)",
            "ops": {
                "tape_lex_byte": labels_bytes * 2,
                "tape_lex_token": labels_tokens * 2,
                "row_key_insert_new": 1,
                "row_obj_new": 1,
                "state_hash_obj_req_rehash": 0,
                "absorb_interned_visit": 1,
                "ordermap_insert": 1,
                "to_dag_node": 3,
                "rewrite_visit_node": 3,
                "dag_materialise_node": 10,
                "reorder_unions_node": 10,
                "avrotize_node": 10,
                "strict_fits_node": labels_tokens,
                "typed_put_map_entry": labels_entries,
                "typed_put_scalar": labels_entries,
            },
            "intermediates": [
                {"name": "EarlyMap_Predicate_And_Admission", "build_ops": {"prop_linear_probe": labels_entries, "row_obj_pos_hit": 10000, "rayon_block_dispatch": 32}, "drop_allocs": 32, "peak_live_bytes": 4096},
            ],
            "parallel_threads": 4,
            "batch_skew": 1.933,
        },
    ]

    priced = {p["id"]: price_pipeline(p, model) for p in spec_pipelines}

    def compare(cand_id: str, base_id: str) -> dict:
        c = priced[cand_id]["net_cost"]
        b = priced[base_id]["net_cost"]
        return {
            "candidate": cand_id,
            "baseline": base_id,
            "base_ir": round(b["ir"]),
            "cand_ir": round(c["ir"]),
            "ir_delta_pct": pct(c["ir"], b["ir"]),
            "base_alloc_mb": round(b["alloc_bytes"] / 1048576, 2),
            "cand_alloc_mb": round(c["alloc_bytes"] / 1048576, 2),
            "alloc_mb_delta_pct": pct(c["alloc_bytes"], b["alloc_bytes"]),
            "base_ns_1t_ms": round(b["ns_1t"] / 1e6, 2),
            "cand_ns_1t_ms": round(c["ns_1t"] / 1e6, 2),
            "ns_1t_delta_pct": pct(c["ns_1t"], b["ns_1t"]),
            "base_wall_4t_ms": round(b["predicted_wall_ms"], 2),
            "cand_wall_4t_ms": round(c["predicted_wall_ms"], 2),
            "wall_4t_delta_pct": pct(c["predicted_wall_ms"], b["predicted_wall_ms"]),
        }

    comparisons = [
        compare("m1_s1_c0_labels_forced", "base_c0_labels_forced_7b97888"),
        compare("m1_s1_c0_labels_forced_late_fallback", "base_c0_labels_forced_7b97888"),
        compare("cold_pipe_m1_s1_c0_labels_forced", "cold_pipe_base_c0_labels_forced"),
        compare("m1_s2_c0_sitelinks_forced_fallback", "base_c0_sitelinks_forced_7b97888"),
        compare("m1_r2_c0_sitelinks_direct_dag_bypass", "base_c0_sitelinks_forced_7b97888"),
        compare("m1_r2_memoized_c0_sitelinks_direct_dag_bypass", "base_c0_sitelinks_forced_7b97888"),
        compare("m1_r3_segregated_semcorr_postmerge_sitelinks", "base_c0_sitelinks_forced_7b97888"),
        compare("orig_0468d61_m1_c_claims_biased", "ref_c0_claims_infer_7b97888"),
        compare("m1_c_claims_constructor_first_identical_input", "ref_c0_claims_infer_7b97888"),
        compare("m1_c_claims_with_100pct_fallback_if_unguarded", "ref_c0_claims_infer_7b97888"),
    ]

    verdicts = {
        "M1-S1_strict_nonempty_scalar": {
            "verdict": "GO (proved domain only; opt-in feature m1-early-map)",
            "reason": "Saves -88% Ir on 100% admissible forced-map labels (infer) and -77% on cold infer+normalise, but rejects empty {} on c0 descriptions (4 empty), r50 labels (4 empty), r50 descriptions (741 empty) and incurs 2-pass cost on late failure. Keep behind opt-in feature to measure exact real-world crossover & fallback.",
        },
        "M1-S2_allow_empty_scalar": {
            "verdict": "GO (proved domain extension; opt-in feature m1-early-map)",
            "reason": "Handles empty {} without fallback, turning c0 descriptions (4 empty), r50 labels (4 empty), and r50 descriptions (741 empty) from 100%-fallback losses into real wins (6.0% of c0 total JSON bytes when explicitly forced). Requires Lean proof extension in EarlyMap.lean.",
        },
        "M1-R1_naive_layer1_record_fold": {
            "verdict": "STOP (REFUTED semantically)",
            "reason": "Loses optional-field nullability (required vs ['null', T]), breaks badges [] vs ['Q...'], and violates CE6/CE7/CE8.",
        },
        "M1-R2_direct_dag_or_memoized_sitelinks_bypass": {
            "verdict": "GO (opt-in feature m1-forced-dag-bypass, preserves CE8!)",
            "reason": "Eliminates unintern()/to_schema() round-trip on sitelinks_forced (2.10M to_schema_value_node calls) while keeping per-row semantics & CE8 intact. State-memoized variant clears the -15% target-call bar by a huge margin (~-61% Ir forecast).",
        },
        "M1-R3_postmerge_defer_ce8_fix": {
            "verdict": "SEGREGATED SEMANTIC-CORRECTION TRACK (NOT a semantics-preserving opt)",
            "reason": "Eliminates CE8 divergence by matching GENSON_PARALLEL=0 post-merge semantics, AND saves >60% Ir on sitelinks_forced, but MUST be kept strictly behind its own feature (m1-semantic-correction-postmerge) and reported separately from semantics-preserving comparisons.",
        },
        "M1-C_compact_claims_summary": {
            "verdict": "STOP (REFUTED on BOTH constructor-first pricing AND semantics!)",
            "reason": "Original 0468d61 -14.9% Ir forecast leaked 1,434,581 free tape_lex_token (212.4M Ir) from pre-collapsed input! Restoring identical input tokens AND charging constructor path-stack/predicate overhead turns -14.9% Ir into ~-8% Ir (before fallback!) and fails LowerBounds.lean (lb_cannot_merge_keys_before_commit_general) + Layer-2 gaps (2) & (3).",
        },
    }

    out = {
        "schema_version": "1.0.0",
        "frozen_model_sha256": EXPECTED_FROZEN_SHA256,
        "frozen_model_version": model["version"],
        "op_vocab_source": "69993b0:research/OP-VOCABULARY.json (39 ops)",
        "pipelines": priced,
        "comparisons": comparisons,
        "verdicts": verdicts,
    }
    OUT_JSON.write_text(json.dumps(out, indent=2) + "\n", encoding="utf-8")
    print(f"Wrote {OUT_JSON}\n")
    for c in comparisons:
        print(f"{c['candidate']:48s} vs {c['baseline']:32s} | Ir: {c['ir_delta_pct']:+7.2f}% ({c['base_ir']:>14,} -> {c['cand_ir']:>14,}) | AllocMB: {c['alloc_mb_delta_pct']:+7.2f}% | 1T: {c['ns_1t_delta_pct']:+7.2f}%")


if __name__ == "__main__":
    main()
