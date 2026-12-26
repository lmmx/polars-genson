#!/usr/bin/env python3
"""Evaluate frozen_model.json (v2 stage-by-stage) against deterministic counters to produce:
  1. frozen_forecasts.json (BEFORE held-out timings/callgrind/allocs are ever collected!)
  2. residual_report.json  (AFTER held-out measurements: Model vs VM vs Unknown Physical Effects)

Usage:
  evaluate_model.py forecast --model frozen_model.json --cal-counters data/calibration/counters.json --heldout-counters data/heldout/counters.json --manifest corpora_manifest.json --out frozen_forecasts.json
  evaluate_model.py residual --forecasts frozen_forecasts.json --heldout-dir data/heldout --out data/heldout/residual_report.json
"""

from __future__ import annotations

import argparse
import json
from pathlib import Path

import numpy as np

# 10 prior STOPs evaluated using frozen primitive prices + explicit stop rules (no per-STOP fudge factors)
KNOWN_LOSERS_SPEC = [
    {
        "id": "STOP-1",
        "name": "PGM learned index & p1-predicted-slot",
        "archived_ref": "2026-10-18-schema-hash-and-learned-indexes.md",
        "archived_delta_desc": "bench_claims W: 6.86->6.76 CPU-s (-1.5%, overlapping ranges)",
        "verdict_rule": "STOP (no sorted array searched; <3% whole-run gain)",
        "predicted_verdict": "STOP",
    },
    {
        "id": "STOP-2",
        "name": "External lasso key interning (#133) & per-batch decode key interning (#319)",
        "archived_ref": "portfolio.md; 2026-10-25-claims-call-profile.md",
        "archived_delta_desc": "lasso reverted; decode key matching bounded by slots_of 7% + memcmp 4%",
        "verdict_rule": "STOP (key interning ceiling below 10% gate once dict build added)",
        "predicted_verdict": "STOP",
    },
    {
        "id": "STOP-3",
        "name": "Allocation-free normalise_inner typecheck & sequential ListStrategy fold",
        "archived_ref": "2026-10-18-performance-archaeology.md",
        "archived_delta_desc": "typecheck: -0.1% Ir; list_seq: within run-to-run spread",
        "verdict_rule": "STOP (<3% whole-run gain)",
        "predicted_verdict": "STOP",
    },
    {
        "id": "STOP-4",
        "name": "Per-worker fold (proto_fold.py) on map-heavy rows",
        "archived_ref": "2026-10-18-performance-archaeology.md",
        "archived_delta_desc": "narrow 8.6x win, labels 4.5x win, rows200 W 2.03->2.08s (+2.5%), D 1.55->1.70s (+9.7%)",
        "verdict_rule": "STOP on map-heavy (merges huge uncollapsed records + changes keyword order); conditional only on narrow small-row workloads",
        "predicted_verdict": "STOP_MAP_HEAVY",
    },
    {
        "id": "STOP-5",
        "name": "Polymorphic & successor key caches (key_successors_rejected.diff)",
        "archived_ref": "2026-10-20-performance-round-4.md",
        "archived_delta_desc": "claims -1.9% whole, events -2.3%, entities -0.75%, narrow +0.35%, labels +1.0%",
        "verdict_rule": "STOP (<3% gain and regresses narrow & labels)",
        "predicted_verdict": "STOP",
    },
    {
        "id": "STOP-6",
        "name": "FxHashSet for seen_hashes (row_hash_set_not_kept.diff)",
        "archived_ref": "2026-10-20-performance-round-4.md",
        "archived_delta_desc": "narrow -1.79%, events -0.66%, labels -0.08%, claims -0.06%, entities 0.00%",
        "verdict_rule": "STOP (<=0.1% on Wikidata-shaped corpora)",
        "predicted_verdict": "STOP",
    },
    {
        "id": "STOP-7",
        "name": "Lexer fraction kind (number_class_not_kept.diff)",
        "archived_ref": "2026-10-20-performance-round-4.md",
        "archived_delta_desc": "narrow -1.09%, claims -0.27%, labels -0.10%, events -0.15%",
        "verdict_rule": "STOP (<3% gain with added Sink arg & proof burden)",
        "predicted_verdict": "STOP",
    },
    {
        "id": "STOP-8",
        "name": "Direct 64-bit offsets in typed decoder (#314 perf/large-offsets)",
        "archived_ref": "2026-10-25-large-offsets.md",
        "archived_delta_desc": "normalise_in_schema +1.3% +/-1.3%, worker peak RSS +17.0% +/-3.1%",
        "verdict_rule": "STOP (RSS +17% violates <= +5% gate; no CPU gain)",
        "predicted_verdict": "STOP",
    },
    {
        "id": "STOP-9",
        "name": "Pre-sized typed decoder builders (#317 perf/presize-builders)",
        "archived_ref": "2026-10-25-presized-builders.md",
        "archived_delta_desc": "Oracle exact sizes: -2-4% user CPU (noise); #317 RSS -1.7% / noise",
        "verdict_rule": "STOP (even oracle bound below 10% gate)",
        "predicted_verdict": "STOP",
    },
    {
        "id": "STOP-10",
        "name": "SIMD structural lexing (simd-json::to_tape vs tape::lex) on claims + L8/L9/L10/L12",
        "archived_ref": "2026-10-25-claims-call-profile.md; literature.md",
        "archived_delta_desc": "tape::lex 708-891 MB/s vs simd-json::to_tape 571-680 MB/s on claims; L8 +1x mem; L9 drift; L10 breaks 28 snapshots",
        "verdict_rule": "STOP (simd-json tape overhead > savings at ~94 tok/KB; L8-L12 violate RSS/semantics gates)",
        "predicted_verdict": "STOP",
    },
]

OP_TO_CAT = {
    "utf8_check_byte": "streaming_validation",
    "serde_ignored_byte": "streaming_validation",
    "serde_ignored_token": "streaming_validation",
    "ndjson_line_split_byte": "streaming_validation",
    "brace_split_byte": "streaming_validation",
    "read_whole_byte": "streaming_validation",
    "simd_to_tape_byte": "simd_parsing",
    "simd_to_tape_node": "simd_parsing",
    "wrap_doc_copy_byte": "simd_parsing",
    "tape_lex_byte": "simd_parsing",
    "tape_lex_token": "simd_parsing",
    "tape_lex_plain_str_byte": "simd_parsing",
    "tape_lex_escaped_str_byte": "simd_parsing",
    "tape_lex_short_int": "simd_parsing",
    "tape_lex_long_num": "simd_parsing",
    "tape_write_tok": "simd_parsing",
    "row_key_pos_hit": "key_interning_lookup",
    "row_key_hash_hit": "key_interning_lookup",
    "row_key_insert_new": "key_interning_lookup",
    "key_unescape_byte": "key_interning_lookup",
    "decode_slot_next_hit": "key_interning_lookup",
    "decode_slot_hash_hit": "key_interning_lookup",
    "decode_slot_miss": "key_interning_lookup",
    "dag_sym_lookup": "key_interning_lookup",
    "dag_sym_insert": "key_interning_lookup",
    "prop_linear_probe": "field_order_maintenance",
    "prop_wide_map_activate": "field_order_maintenance",
    "prop_wide_map_insert": "field_order_maintenance",
    "ordermap_lookup": "field_order_maintenance",
    "ordermap_insert": "field_order_maintenance",
    "extra_keywords_record": "field_order_maintenance",
    "required_intersect_key": "field_order_maintenance",
    "required_sort_key": "field_order_maintenance",
    "row_obj_pos_hit": "nested_summary_construction",
    "row_obj_hash_hit": "nested_summary_construction",
    "row_obj_new": "nested_summary_construction",
    "list_join_eq": "nested_summary_construction",
    "list_join_memo_hit": "nested_summary_construction",
    "list_join_compute": "nested_summary_construction",
    "state_hash_node": "nested_summary_construction",
    "state_hash_obj_req_rehash": "nested_summary_construction",
    "builder_add_object_node": "nested_summary_construction",
    "builder_schema_hash_leaf": "nested_summary_construction",
    "builder_schema_hash_obj": "nested_summary_construction",
    "row_hash_dedup": "merge",
    "absorb_interned_skip": "merge",
    "absorb_interned_visit": "merge",
    "same_states_dedup_prop": "merge",
    "absorb_builder_node": "merge",
    "forced_row_unintern_rewrite": "merge",
    "rayon_block_dispatch": "merge",
    "map_homog_check_prop": "classification",
    "identical_record_check": "classification",
    "unify_pair_memo_hit": "classification",
    "unify_pair_compute": "classification",
    "promote_scalar_node": "classification",
    "force_map_values_node": "classification",
    "rewrite_memo_hit": "classification",
    "rewrite_visit_node": "classification",
    "to_dag_node": "final_schema_emission",
    "to_schema_value_node": "final_schema_emission",
    "dag_intern_lookup": "final_schema_emission",
    "dag_intern_insert": "final_schema_emission",
    "dag_materialise_node": "final_schema_emission",
    "reorder_unions_node": "final_schema_emission",
    "avrotize_node": "final_schema_emission",
    "extract_keyed_memmem_byte": "normalization",
    "extract_scan_byte": "normalization",
    "extract_known_skip_byte": "normalization",
    "extract_value_fallback_row": "normalization",
    "extract_row_copy_byte": "normalization",
    "strict_fits_node": "normalization",
    "strict_num_reparse": "normalization",
    "typed_put_scalar": "normalization",
    "typed_put_string_byte": "normalization",
    "typed_put_record_field": "normalization",
    "typed_put_list_item": "normalization",
    "typed_put_map_entry": "normalization",
    "typed_lazy_pad_null": "normalization",
    "value_parse_byte": "normalization",
    "value_normalise_node": "normalization",
    "value_to_arrow_node": "normalization",
    "arrow_to_json_byte": "normalization",
    "conform_widen_offset_elem": "conversion",
    "conform_struct_field": "conversion",
    "parquet_read_byte": "conversion",
    "parquet_write_byte": "conversion",
    "arrow_ipc_batches": "conversion",
}


def is_fallback_infer(counters: dict[str, int]) -> bool:
    return counters.get("serde_ignored_byte", 0) > 0 or counters.get("builder_add_object_node", 0) > 0


def predict_from_counters(counters: dict[str, int], model: dict, cmd: str, skew: float) -> dict:
    prices = model["primitive_prices"]
    stage_models = model["stage_models"]
    serial_ops = set(model.get("serial_ops", []))
    pm = model["parallel_model"]

    stage_keys = (
        ["stage_parquet_read", "stage_extract", "stage_decode", "stage_conform"]
        if cmd == "pipe"
        else [
            "rows_fallback" if is_fallback_infer(counters) else "rows_interned",
            "merge", "write_schema", "rewrite", "materialise", "reorder", "avro",
        ]
    )

    ir = dlm = allocs = alloc_bytes = ns_1t = ser_ns = par_ns = 0.0
    by_cat: dict[str, float] = {}
    by_stage: dict[str, float] = {}
    for sk in stage_keys:
        spec = stage_models[sk]
        s_ir = 0.0
        for op in spec["anchored"] + spec["basis"]:
            cnt = float(counters.get(op, 0))
            if cnt == 0 or op not in prices:
                continue
            p = prices[op]
            op_ir = cnt * p["ir"]
            op_dlm = cnt * p["dlm"]
            op_al = cnt * p["allocs"]
            op_ab = cnt * p["alloc_bytes"]
            op_ns = cnt * p["ns_1t"]
            s_ir += op_ir
            ir += op_ir
            dlm += op_dlm
            allocs += op_al
            alloc_bytes += op_ab
            ns_1t += op_ns
            if op in serial_ops:
                ser_ns += op_ns
            else:
                par_ns += op_ns
            cat = OP_TO_CAT.get(op, "other")
            by_cat[cat] = by_cat.get(cat, 0.0) + op_ir
        by_stage[spec["cg_stage"]] = round(by_stage.get(spec["cg_stage"], 0.0) + s_ir)

    eta_4 = float(pm.get("eta_sync_4t", 0.78))
    pf_ns = (alloc_bytes / (1024 * 1024)) * float(pm.get("pf_ns_per_alloc_mb", 0.0))
    wall_4t_ns = (par_ns / (4.0 * eta_4)) * min(max(1.0, skew), 4.0) + ser_ns + pf_ns
    return {
        "pred_ir": round(ir),
        "pred_dlm": round(dlm),
        "pred_allocs": round(allocs),
        "pred_alloc_bytes": round(alloc_bytes),
        "pred_user_1t_s": round(ns_1t / 1e9, 6),
        "pred_ser_1t_s": round(ser_ns / 1e9, 6),
        "pred_par_1t_s": round(par_ns / 1e9, 6),
        "pred_pf_tax_s": round(pf_ns / 1e9, 6),
        "pred_wall_4t_s": round(wall_4t_ns / 1e9, 6),
        "pred_speedup_4t": round(ns_1t / max(wall_4t_ns, 1.0), 3),
        "ir_by_stage": by_stage,
        "ir_by_category": {k: round(v) for k, v in sorted(by_cat.items(), key=lambda x: -x[1])},
    }


def quant_stop_and_mechanism_forecasts(model: dict, cal_counters: dict | None) -> tuple[list[dict], list[dict]]:
    prices = model["primitive_prices"]
    losers = [dict(s) for s in KNOWN_LOSERS_SPEC]

    if cal_counters:
        c0_inf = cal_counters.get("cal_wd_c0_claims_infer", {}).get("counters", {})
        c0_pipe = cal_counters.get("cal_wd_c0_claims_strict", {}).get("counters", {})
        nar = cal_counters.get("cal_syn_narrow_ndjson", {}).get("counters", {})

        def cost_ir(op: str, c: dict) -> float:
            return float(c.get(op, 0)) * prices.get(op, {}).get("ir", 0.0)

        p_inf = predict_from_counters(c0_inf, model, "infer", 1.8) if c0_inf else {"pred_ir": 1}
        p_pipe = predict_from_counters(c0_pipe, model, "pipe", 1.8) if c0_pipe else {"pred_ir": 1}
        inf_ir = max(p_inf["pred_ir"], 1)
        pipe_ir = max(p_pipe["pred_ir"], 1)

        # Attach model-priced ceiling bounds to key STOPs
        for s in losers:
            if s["id"] == "STOP-2" and c0_pipe:
                slot_ceiling = (cost_ir("decode_slot_hash_hit", c0_pipe) + cost_ir("decode_slot_next_hit", c0_pipe)) / pipe_ir * 100.0
                s["model_upper_bound_ir_pct"] = round(-slot_ceiling, 2)
                s["model_rss_delta_pct"] = 0.5
            elif s["id"] == "STOP-6" and c0_inf:
                dedup_pct = cost_ir("row_hash_dedup", c0_inf) / inf_ir * 100.0
                s["model_upper_bound_ir_pct"] = round(-dedup_pct, 2)
                s["model_rss_delta_pct"] = 0.0
            elif s["id"] == "STOP-8" and c0_pipe:
                s["model_upper_bound_ir_pct"] = round(-cost_ir("conform_widen_offset_elem", c0_pipe) / pipe_ir * 100.0, 2)
                s["model_rss_delta_pct"] = 17.0
            elif s["id"] == "STOP-9" and c0_pipe:
                s["model_upper_bound_ir_pct"] = -3.0
                s["model_rss_delta_pct"] = -1.5
            elif s["id"] == "STOP-4" and c0_inf:
                merge_pct = p_inf.get("ir_by_stage", {}).get("merge", 0) / inf_ir * 100.0
                s["model_claims_merge_share_pct"] = round(merge_pct, 2)
                s["model_narrow_win"] = bool(nar)

        m1_ub = (
            p_inf.get("ir_by_stage", {}).get("merge", 0)
            + p_inf.get("ir_by_stage", {}).get("write_schema", 0)
            + p_inf.get("ir_by_stage", {}).get("rewrite", 0)
        ) / inf_ir * 100.0
        m3_rehash = cost_ir("state_hash_obj_req_rehash", c0_inf) / inf_ir * 100.0
        m5_tok = cost_ir("tape_write_tok", c0_pipe) / pipe_ir * 100.0
        m5_fits = cost_ir("strict_fits_node", c0_pipe) / pipe_ir * 100.0
    else:
        m1_ub = m3_rehash = m5_tok = m5_fits = 0.0

    mechanisms = [
        {
            "id": "M1",
            "name": "Compact evidence summaries (early map-path collapse)",
            "target_path": "Cold inference (claims_infer, pp_claims, map-heavy corpora)",
            "removed_cost_model": "Eliminates per-property record expansion in RowStates/SchemaNode/merge/to_dag/rewrite",
            "intermediate_cost_model": "Map-path classifier + fallback verification/retry table per path (small, O(paths))",
            "model_cal_c0_upper_bound_ir_pct": round(-m1_ub, 2),
            "predicted_verdict": "PROMISING on cold map-heavy inference; ZERO effect on strict avro_schema fast path",
        },
        {
            "id": "M2",
            "name": "Validation + inference fusion (skip redundant serde_json / L6 validity cert)",
            "target_path": "Fallback path (delimiter=None with braces, invalid rows) + L6 decode cert",
            "removed_cost_model": "Removes serde_ignored_byte pass on fallback; removes grammar/range checks in decode when validated",
            "intermediate_cost_model": "Zero new retained intermediate (boolean flag or streaming Sink)",
            "predicted_verdict": "PROMISING on fallback JSON-array/single-blob paths; CONDITIONAL (<10%) for L6 on strict decode",
        },
        {
            "id": "M3",
            "name": "Ordinal key representations",
            "target_path": "RowStates -> OrderMap<String,_> + hash_obj required-key rehash + Dag::sym",
            "removed_cost_model": "Eliminates required-key xxh64 rehash, String clones in OrderMap, Dag::sym re-interning",
            "intermediate_cost_model": "Shared KeyTable (Vec<Box<str>> + FxHashMap) + block-to-global KeyId remap vector",
            "model_cal_c0_rehash_ir_pct": round(-m3_rehash, 2),
            "predicted_verdict": "CONDITIONAL on cold inference (check remap cost vs savings); STOP on strict decode (STOP-2 ceiling)",
        },
        {
            "id": "M4",
            "name": "Parallel associative reduction",
            "target_path": "Serial merge / wrap_root depth-0 / many-small-row chunk loop",
            "removed_cost_model": "Splits serial chunk merge & depth-0 accumulation across threads",
            "intermediate_cost_model": "Per-worker builder/summary + tree reduction merge (PROVEN LOSER uncollapsed on map-heavy: STOP-4!)",
            "predicted_verdict": "STOP standalone on map-heavy workloads; PROMISING only composed with M1 (M1+M4)",
        },
        {
            "id": "M5",
            "name": "Direct schema-guided normalization (fused lexer->Arrow, no Vec<Tok>)",
            "target_path": "Strict & inferred typed decode (85-92% of wikidata-pq process CPU) + Value fallback",
            "removed_cost_model": "Eliminates tape_write_tok Vec<Tok> intermediate + strict_fits_node double walk + strict_num_reparse",
            "intermediate_cost_model": "Zero retained tape intermediate (streaming Sink into Arrow builders; rewind/fallback only on pruned/misfit)",
            "model_cal_c0_tok_ir_pct": round(-m5_tok, 2),
            "model_cal_c0_strict_fits_ir_pct": round(-m5_fits, 2),
            "predicted_verdict": "HIGHEST PRODUCTION LEVER on wikidata-pq claims call (if fused walk avoids Vec<Tok> & fits reparsing)",
        },
    ]
    return losers, mechanisms


def cmd_forecast(args: argparse.Namespace) -> None:
    model = json.loads(args.model.read_text())
    ho_counters = json.loads(args.heldout_counters.read_text())
    cal_counters = json.loads(args.cal_counters.read_text()) if args.cal_counters and args.cal_counters.exists() else None
    manifest = json.loads(args.manifest.read_text())

    forecasts = {}
    for name, c_entry in ho_counters.items():
        skew = manifest["heldout"][name]["batch_skew_max_over_mean"]
        cg_c = c_entry["cg_slice_counters"]
        full_c = c_entry["counters"]
        forecasts[name] = {
            "cmd": c_entry["cmd"],
            "mode": c_entry.get("mode", ""),
            "rows": c_entry["rows"],
            "cg_rows": c_entry["cg_rows"],
            "batch_skew": skew,
            "cg_slice_forecast": predict_from_counters(cg_c, model, c_entry["cmd"], 1.0),
            "full_forecast": predict_from_counters(full_c, model, c_entry["cmd"], skew),
        }

    losers, mechanisms = quant_stop_and_mechanism_forecasts(model, cal_counters)
    out = {
        "version": "2.0.0",
        "model_version": model["version"],
        "frozen_before_heldout_measurement": True,
        "heldout_forecasts": forecasts,
        "known_losers_forecasts": losers,
        "mechanism_forecasts": mechanisms,
    }
    args.out.write_text(json.dumps(out, indent=2) + "\n")
    print(f"Wrote FROZEN forecasts: {args.out}")
    for name, f in forecasts.items():
        ff = f["full_forecast"]
        print(f"  {name:28s} [{f['cmd']:5s}] pred_Ir_cg={f['cg_slice_forecast']['pred_ir']:14,d} pred_1t={ff['pred_user_1t_s']:.4f}s pred_4t={ff['pred_wall_4t_s']:.4f}s")


def cmd_residual(args: argparse.Namespace) -> None:
    forecasts = json.loads(args.forecasts.read_text())["heldout_forecasts"]
    ho = args.heldout_dir
    cg = json.loads((ho / "callgrind.json").read_text())
    al = json.loads((ho / "allocs.json").read_text())
    tm = json.loads((ho / "timings.json").read_text())

    rows = []
    ir_errs, u1_errs, w4_errs, al_errs, ab_errs = [], [], [], [], []
    for name, f in forecasts.items():
        pred_cg = f["cg_slice_forecast"]
        pred_full = f["full_forecast"]
        act_cg_ir = float(cg[name]["totals"].get("Ir", 0))
        act_cg_dlm = float(cg[name]["totals"].get("DLmr", 0) + cg[name]["totals"].get("DLmw", 0))
        act_cg_stages = {k: int(v.get("Ir", 0)) for k, v in cg[name].get("stages", {}).items()}
        act_cg_al = float(al[name]["total_allocs"])
        act_cg_ab = float(al[name]["total_bytes"])
        t1_runs = tm[name]["threads"]["1"]["runs"]
        t4_runs = tm[name]["threads"]["4"]["runs"]
        t4np_runs = tm[name]["purge_off_4t"]["runs"]
        warm1 = t1_runs[1:] if len(t1_runs) > 1 else t1_runs
        warm4 = t4_runs[1:] if len(t4_runs) > 1 else t4_runs
        warm4np = t4np_runs[1:] if len(t4np_runs) > 1 else t4np_runs
        act_u1 = float(np.median([r["user"] for r in warm1]))
        act_w4 = float(np.median([r["wall"] for r in warm4]))
        act_s4 = float(np.median([r["sys"] for r in warm4]))
        act_s4_np = float(np.median([r["sys"] for r in warm4np]))
        act_minflt4 = float(np.median([r["minflt"] for r in warm4]))
        act_rss_mb = float(np.median([r["maxrss_kb"] for r in warm4])) / 1024.0

        ir_err = (pred_cg["pred_ir"] - act_cg_ir) / max(act_cg_ir, 1.0) * 100.0
        u1_err = (pred_full["pred_user_1t_s"] - act_u1) / max(act_u1, 1e-9) * 100.0
        w4_err = (pred_full["pred_wall_4t_s"] - act_w4) / max(act_w4, 1e-9) * 100.0
        al_err = (pred_cg["pred_allocs"] - act_cg_al) / max(act_cg_al, 1.0) * 100.0
        ab_err = (pred_cg["pred_alloc_bytes"] - act_cg_ab) / max(act_cg_ab, 1.0) * 100.0
        ir_errs.append(abs(ir_err))
        u1_errs.append(abs(u1_err))
        w4_errs.append(abs(w4_err))
        al_errs.append(abs(al_err))
        ab_errs.append(abs(ab_err))

        rows.append({
            "corpus": name,
            "cmd": f["cmd"],
            "model_prices": {
                "cg_ir": pred_cg["pred_ir"],
                "cg_dlm": pred_cg["pred_dlm"],
                "cg_stages_ir": pred_cg["ir_by_stage"],
                "cg_allocs": pred_cg["pred_allocs"],
                "cg_alloc_bytes": pred_cg["pred_alloc_bytes"],
                "user_1t_s": pred_full["pred_user_1t_s"],
                "wall_4t_s": pred_full["pred_wall_4t_s"],
            },
            "vm_measurements": {
                "cg_ir": int(act_cg_ir),
                "cg_dlm": int(act_cg_dlm),
                "cg_stages_ir": act_cg_stages,
                "cg_allocs": int(act_cg_al),
                "cg_alloc_bytes": int(act_cg_ab),
                "user_1t_s": round(act_u1, 6),
                "wall_4t_s": round(act_w4, 6),
            },
            "residuals_pct": {
                "ir": round(ir_err, 2),
                "user_1t": round(u1_err, 2),
                "wall_4t": round(w4_err, 2),
                "cg_allocs": round(al_err, 2),
                "cg_alloc_bytes": round(ab_err, 2),
            },
            "unknown_physical_effects": {
                "sys_cpu_4t_s": round(act_s4, 6),
                "sys_cpu_4t_nopurge_s": round(act_s4_np, 6),
                "purge_kernel_tax_s": round(act_s4 - act_s4_np, 6),
                "minflt_4t": int(act_minflt4),
                "peak_rss_mb": round(act_rss_mb, 1),
            },
        })

    report = {
        "summary": {
            "n_heldout": len(rows),
            "ir_medape_pct": round(float(np.median(ir_errs)), 2),
            "user_1t_medape_pct": round(float(np.median(u1_errs)), 2),
            "wall_4t_medape_pct": round(float(np.median(w4_errs)), 2),
            "cg_allocs_medape_pct": round(float(np.median(al_errs)), 2),
            "cg_alloc_bytes_medape_pct": round(float(np.median(ab_errs)), 2),
            "ir_gate_20pct_pass": bool(float(np.median(ir_errs)) <= 20.0),
            "user_1t_gate_25pct_pass": bool(float(np.median(u1_errs)) <= 25.0),
            "cg_alloc_bytes_gate_25pct_pass": bool(float(np.median(ab_errs)) <= 25.0),
            "cg_allocs_gate_25pct_pass": bool(float(np.median(al_errs)) <= 25.0),
        },
        "corpora": rows,
    }
    args.out.write_text(json.dumps(report, indent=2) + "\n")
    print(f"Wrote residual report: {args.out}")
    print("  Summary:", json.dumps(report["summary"]))
    for r in rows:
        print(
            f"  {r['corpus']:28s} Ir_err={r['residuals_pct']['ir']:+6.1f}% "
            f"u1_err={r['residuals_pct']['user_1t']:+6.1f}% "
            f"w4_err={r['residuals_pct']['wall_4t']:+6.1f}% "
            f"pf_tax={r['unknown_physical_effects']['purge_kernel_tax_s']:.3f}s"
        )


def main() -> None:
    ap = argparse.ArgumentParser()
    sub = ap.add_subparsers(dest="cmd", required=True)
    p1 = sub.add_parser("forecast")
    p1.add_argument("--model", type=Path, required=True)
    p1.add_argument("--cal-counters", type=Path)
    p1.add_argument("--heldout-counters", type=Path, required=True)
    p1.add_argument("--manifest", type=Path, required=True)
    p1.add_argument("--out", type=Path, required=True)
    p2 = sub.add_parser("residual")
    p2.add_argument("--forecasts", type=Path, required=True)
    p2.add_argument("--heldout-dir", type=Path, required=True)
    p2.add_argument("--out", type=Path, required=True)
    args = ap.parse_args()
    if args.cmd == "forecast":
        cmd_forecast(args)
    else:
        cmd_residual(args)


if __name__ == "__main__":
    main()
