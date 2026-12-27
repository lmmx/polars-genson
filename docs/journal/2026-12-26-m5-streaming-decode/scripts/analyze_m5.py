#!/usr/bin/env python3
"""Analyze M5 experiment receipts against frozen v2.0.0 cost model and 39-op Lean CostVocab.

Inputs (read-only):
  - docs/journal/2026-12-26-m5-streaming-decode/data/{parity,callgrind,allocs,abba_timings,rss_isolated,ctor_and_fallback}.json
  - /tmp/m5-exp-data/refs/cost-model/{frozen_model.json,lean_pricing.json,data/calibration/counters.json,data/heldout/counters.json}
  - /tmp/m5-exp-data/refs/lean/{OP-VOCABULARY.json,heldout_census.json}

Outputs:
  - docs/journal/2026-12-26-m5-streaming-decode/data/residuals_and_revised_prices.json
  - docs/journal/2026-12-26-m5-streaming-decode/data/lean_costvocab_v39_map.json
  - docs/journal/2026-12-26-m5-streaming-decode/data/lean_v39_heldout_pricing.json
"""

from __future__ import annotations

import json
from pathlib import Path

CAMPAIGN_DIR = Path(__file__).resolve().parent.parent
DATA_DIR = CAMPAIGN_DIR / "data"
REFS_CM = Path("/tmp/m5-exp-data/refs/cost-model")
REFS_LEAN = Path("/tmp/m5-exp-data/refs/lean")

FROZEN_SHA = "bf2a0b00e5e59e002824cbf7bb9fb4029a796480"
CM_HEAD_SHA = "0468d61ef538aa02f0508814564f4e63ee026140"
LEAN_SHA = "69993b0e5fd0709099bc516da7bea94d6b5db0e0"
BASE_SHA = "7b97888a734f96d6ccd568a9b6c2d59821e59be3"


def load_json(p: Path) -> dict:
    return json.loads(p.read_text(encoding="utf-8"))


def pct(new: float, old: float) -> float:
    return round((new - old) / old * 100.0, 2) if old else 0.0


def alloc_stage_sum(entry: dict, stage: str | None = None) -> dict:
    stages = entry.get("alloc_stages", [])
    if stage is not None:
        stages = [s for s in stages if s["stage"] == stage]
    return {
        "allocations": sum(s["allocations"] for s in stages),
        "bytes": sum(s["bytes"] for s in stages),
        "peak_live": max((s["peak_live"] for s in stages), default=0),
    }


def main() -> None:
    cg = load_json(DATA_DIR / "callgrind.json")
    al = load_json(DATA_DIR / "allocs.json")
    abba = load_json(DATA_DIR / "abba_timings.json")
    rss = load_json(DATA_DIR / "rss_isolated.json")
    cf = load_json(DATA_DIR / "ctor_and_fallback.json")
    parity = load_json(DATA_DIR / "parity.json")

    frozen = load_json(REFS_CM / "frozen_model.json")
    lean_pricing_old = load_json(REFS_CM / "lean_pricing.json")
    cal_counters = load_json(REFS_CM / "data/calibration/counters.json")
    ho_counters = load_json(REFS_CM / "data/heldout/counters.json")
    op_vocab = load_json(REFS_LEAN / "OP-VOCABULARY.json")
    census = load_json(REFS_LEAN / "heldout_census.json")

    # 1. 8-way control decomposition (Ir, DLm, Bcm, Bim, allocs, alloc_bytes, 1T user)
    controls = [
        "lex_noop_sink",
        "lex_vec_tape",
        "stream_schema_noop_builder",
        "stock_nonstrict",
        "stock_strict",
        "m5_stream_strict_reparse",
        "m5_stream_strict",
        "m5_stream_nonstrict",
    ]
    decomp = {}
    for ds_cg, ds_full in [("c0_200", "c0_full"), ("s30_200", "s30_full")]:
        rows = {}
        c4_ir = cg["controls"][ds_cg]["stock_strict"]["stages"]["stage_decode"]["Ir"]
        for ctrl in controls:
            st = cg["controls"][ds_cg][ctrl]["stages"]["stage_decode"]
            al_sl = alloc_stage_sum(al["controls"][ds_cg][ctrl], "stage_decode")
            al_fl = alloc_stage_sum(al["controls"][ds_full][ctrl], "stage_decode")
            lad = abba["control_ladder_1t"][ds_full][ctrl]
            ir = st["Ir"]
            rows[ctrl] = {
                "cg_ir": ir,
                "cg_pct_of_stock_strict": round(ir / c4_ir * 100.0, 2),
                "cg_dr": st.get("Dr", 0),
                "cg_dw": st.get("Dw", 0),
                "cg_dlm": st.get("DLmr", 0) + st.get("DLmw", 0),
                "cg_bc": st.get("Bc", 0),
                "cg_bcm": st.get("Bcm", 0),
                "cg_bi": st.get("Bi", 0),
                "cg_bim": st.get("Bim", 0),
                "slice_allocs": al_sl["allocations"],
                "slice_alloc_bytes": al_sl["bytes"],
                "slice_peak_live": al_sl["peak_live"],
                "full_allocs": al_fl["allocations"],
                "full_alloc_bytes": al_fl["bytes"],
                "full_peak_live": al_fl["peak_live"],
                "full_user_1t_med_s": lad["user_med"],
                "full_user_1t_iqr_s": lad["user_iqr"],
                "full_sys_1t_med_s": lad["sys_med"],
            }
        # Exact subtractive component isolation
        g = lambda k: rows[k]["cg_ir"]
        u = lambda k: rows[k]["full_user_1t_med_s"]
        a = lambda k: rows[k]["full_alloc_bytes"]
        decomp[ds_cg] = {
            "controls": rows,
            "components": {
                "lex_pure_C0": {"ir": g("lex_noop_sink"), "ir_pct_of_C4": round(g("lex_noop_sink") / c4_ir * 100.0, 2), "user_1t_s": u("lex_noop_sink")},
                "vec_tok_tape_C1_minus_C0": {"ir": g("lex_vec_tape") - g("lex_noop_sink"), "ir_pct_of_C4": round((g("lex_vec_tape") - g("lex_noop_sink")) / c4_ir * 100.0, 2), "user_1t_s": round(u("lex_vec_tape") - u("lex_noop_sink"), 6), "alloc_bytes_full": a("lex_vec_tape") - a("lex_noop_sink")},
                "strict_total_C4_minus_C3": {"ir": g("stock_strict") - g("stock_nonstrict"), "ir_pct_of_C4": round((g("stock_strict") - g("stock_nonstrict")) / c4_ir * 100.0, 2), "user_1t_s": round(u("stock_strict") - u("stock_nonstrict"), 6)},
                "num_reparse_C5a_minus_C6": {"ir": g("m5_stream_strict_reparse") - g("m5_stream_strict"), "ir_pct_of_C4": round((g("m5_stream_strict_reparse") - g("m5_stream_strict")) / c4_ir * 100.0, 2), "user_1t_s": round(u("m5_stream_strict_reparse") - u("m5_stream_strict"), 6)},
                "strict_structural_fit_est": {"ir": (g("stock_strict") - g("stock_nonstrict")) - (g("m5_stream_strict_reparse") - g("m5_stream_strict")), "ir_pct_of_C4": round(((g("stock_strict") - g("stock_nonstrict")) - (g("m5_stream_strict_reparse") - g("m5_stream_strict"))) / c4_ir * 100.0, 2)},
                "stream_schema_guide_C2_minus_C0": {"ir": g("stream_schema_noop_builder") - g("lex_noop_sink"), "ir_pct_of_C4": round((g("stream_schema_noop_builder") - g("lex_noop_sink")) / c4_ir * 100.0, 2), "user_1t_s": round(u("stream_schema_noop_builder") - u("lex_noop_sink"), 6), "alloc_bytes_full": a("stream_schema_noop_builder") - a("lex_noop_sink")},
                "arrow_builder_write_C6_minus_C2": {"ir": g("m5_stream_strict") - g("stream_schema_noop_builder"), "ir_pct_of_C4": round((g("m5_stream_strict") - g("stream_schema_noop_builder")) / c4_ir * 100.0, 2), "user_1t_s": round(u("m5_stream_strict") - u("stream_schema_noop_builder"), 6), "alloc_bytes_full": a("m5_stream_strict") - a("stream_schema_noop_builder")},
                "net_m5_strict_C6_minus_C4": {"ir": g("m5_stream_strict") - g("stock_strict"), "ir_pct_of_C4": pct(g("m5_stream_strict"), g("stock_strict")), "user_1t_s": round(u("m5_stream_strict") - u("stock_strict"), 6), "user_1t_pct": pct(u("m5_stream_strict"), u("stock_strict")), "alloc_bytes_full": a("m5_stream_strict") - a("stock_strict"), "alloc_bytes_pct": pct(a("m5_stream_strict"), a("stock_strict"))},
                "net_m5_nonstrict_C7_minus_C3": {"ir": g("m5_stream_nonstrict") - g("stock_nonstrict"), "ir_pct_of_C3": pct(g("m5_stream_nonstrict"), g("stock_nonstrict")), "user_1t_s": round(u("m5_stream_nonstrict") - u("stock_nonstrict"), 6), "user_1t_pct": pct(u("m5_stream_nonstrict"), u("stock_nonstrict"))},
            },
        }

    # 2. De-collinearized revised primitive prices (v2.1.0-m5 addendum) using c0_200 counters
    c0_cnt = cal_counters["cal_wd_c0_claims_strict"]["cg_slice_counters"]
    c0_bytes = cal_counters["cal_wd_c0_claims_strict"]["cg_bytes"]
    c0_toks = c0_cnt["tape_lex_token"]
    c0_fits = c0_cnt["strict_fits_node"]
    c0_reparse = c0_cnt["strict_num_reparse"]
    c0_scalars = c0_cnt["typed_put_scalar"]
    c0_rec_fields = c0_cnt["typed_put_record_field"]
    c0_map_entries = c0_cnt["typed_put_map_entry"]
    c0_str_bytes = c0_cnt["typed_put_string_byte"]
    c0_comp = decomp["c0_200"]["components"]

    c0_m5_ir = cg["controls"]["c0_200"]["m5_stream_strict"]["stages"]["stage_decode"]["Ir"]
    c0_c2_ir = cg["controls"]["c0_200"]["stream_schema_noop_builder"]["stages"]["stage_decode"]["Ir"]
    c0_c0_ir = cg["controls"]["c0_200"]["lex_noop_sink"]["stages"]["stage_decode"]["Ir"]
    c0_c1_ir = cg["controls"]["c0_200"]["lex_vec_tape"]["stages"]["stage_decode"]["Ir"]

    ns_per_ir = frozen["machine_params"]["ns_per_ir"]
    # Constructor prices (per plan compilation)
    ctor_stock_ir = cg["ctor"]["stock"]["stages"]["stage_ctor"]["Ir"] / 100.0
    ctor_m5_ir = cg["ctor"]["m5"]["stages"]["stage_ctor"]["Ir"] / 100.0
    ctor_stock_al = alloc_stage_sum(cf["ctor"]["stock_alloc"], "stage_ctor")
    ctor_m5_al = alloc_stage_sum(cf["ctor"]["m5_alloc"], "stage_ctor")

    # Fallback summaries: worst-case late-row batch fallback + 100% double-work ceiling + row-rate amplification
    fb_c0 = cf["fallback"]["c0_full"]
    def fb_summary(key: str) -> dict:
        e = fb_c0[key]
        return {
            "fallback_batches": e["fallback_batches"],
            "total_batches": e["total_batches"],
            "ok_batches": e["stock"][0]["ok_batches"],
            "pruned_total": e.get("pruned_total", 0),
            "pos": e.get("pos", "unknown"),
            "stock_user_med_s": e["stock_user_med"],
            "m5_user_med_s": e["m5_user_med"],
            "delta_user_pct": e["delta_user_pct"],
        }

    revised_prices = {
        "tape_lex_pure_per_byte": {
            "ir": round(c0_c0_ir / c0_bytes, 4),
            "ns_1t_est": round(c0_c0_ir / c0_bytes * ns_per_ir, 4),
            "note": "C0 NoopSink lex+validate normalized by c0_200 input bytes",
        },
        "tape_lex_pure_per_tok": {
            "ir": round(c0_c0_ir / c0_toks, 4),
            "ns_1t_est": round(c0_c0_ir / c0_toks * ns_per_ir, 4),
            "note": "C0 NoopSink lex+validate normalized by c0_200 tokens",
        },
        "tape_write_tok": {
            "ir": round((c0_c1_ir - c0_c0_ir) / c0_toks, 4),
            "frozen_v2_ir": frozen["primitive_prices"]["tape_write_tok"]["ir"],
            "alloc_bytes_per_tok_full": round(c0_comp["vec_tok_tape_C1_minus_C0"]["alloc_bytes_full"] / cal_counters["cal_wd_c0_claims_strict"]["counters"]["tape_lex_token"], 4),
            "ns_1t_est": round((c0_c1_ir - c0_c0_ir) / c0_toks * ns_per_ir, 4),
            "note": "Un-collinearized C1 - C0 divided by c0_200 tape_lex_token",
        },
        "strict_num_reparse": {
            "ir": round(c0_comp["num_reparse_C5a_minus_C6"]["ir"] / max(c0_reparse, 1), 4),
            "ns_1t_est": round(c0_comp["num_reparse_C5a_minus_C6"]["ir"] / max(c0_reparse, 1) * ns_per_ir, 4),
            "note": "C5a - C6 divided by c0_200 strict_num_reparse count; slight upper bound vs typed.rs because REPARSE_NUM=true calls serde_json::Number::from_str twice whereas typed.rs uses a <=18-digit i64 fast path",
        },
        "strict_fits_node_structural": {
            "ir": round(c0_comp["strict_structural_fit_est"]["ir"] / max(c0_fits, 1), 4),
            "frozen_v2_combined_ir": frozen["primitive_prices"]["strict_fits_node"]["ir"],
            "ns_1t_est": round(c0_comp["strict_structural_fit_est"]["ir"] / max(c0_fits, 1) * ns_per_ir, 4),
            "note": "((C4 - C3) - (C5a - C6)) divided by c0_200 strict_fits_node count",
        },
        "stream_schema_guide_per_tok": {
            "ir": round((c0_c2_ir - c0_c0_ir) / c0_toks, 4),
            "ns_1t_est": round((c0_c2_ir - c0_c0_ir) / c0_toks * ns_per_ir, 4),
            "note": "C2 - C0: slot lookup + dup check + single-pass num parse + strict check",
        },
        "arrow_builder_write_per_tok": {
            "ir": round((c0_m5_ir - c0_c2_ir) / c0_toks, 4),
            "alloc_bytes_per_tok_full": round(c0_comp["arrow_builder_write_C6_minus_C2"]["alloc_bytes_full"] / cal_counters["cal_wd_c0_claims_strict"]["counters"]["tape_lex_token"], 4),
            "ns_1t_est": round((c0_m5_ir - c0_c2_ir) / c0_toks * ns_per_ir, 4),
            "note": "C6 - C2: Arrow Column builder writes + lazy null pad + finish",
        },
        "stream_plan_ctor": {
            "ir_stock": round(ctor_stock_ir, 1),
            "ir_m5_incl_fallback": round(ctor_m5_ir, 1),
            "ir_delta": round(ctor_m5_ir - ctor_stock_ir, 1),
            "allocs_stock": round(ctor_stock_al["allocations"] / 100.0, 2),
            "allocs_m5": round(ctor_m5_al["allocations"] / 100.0, 2),
            "bytes_stock": round(ctor_stock_al["bytes"] / 100.0, 1),
            "bytes_m5": round(ctor_m5_al["bytes"] / 100.0, 1),
        },
        "stream_fallback_pruned_1of16_last": fb_summary("pruned_1of16_last"),
        "stream_fallback_dup_key_1of16_last": fb_summary("dup_key_1of16_last"),
        "stream_fallback_dup_key_all16_last": fb_summary("dup_key_all16_last"),
        "stream_fallback_pruned_1pct_rows": fb_summary("pruned_1pct"),
    }

    # 3. Stop-rule evaluation across c0_full & s30_full (1T/4T, default/nopurge)
    stop_rule_rows = []
    for ds in ("c0_full", "s30_full"):
        for cfg in ("1t_default", "4t_default", "1t_nopurge", "4t_nopurge"):
            ad = abba["decode"][ds][cfg]
            ap = abba["pipe"][ds][cfg]
            rs_d = rss["decode"][ds][cfg]
            rs_p = rss["pipe"][ds][cfg]
            dec_iso_delta = pct(ad["m5"]["user_med"], ad["stock"]["user_med"])
            dec_in_pipe_delta = pct(ap["m5"]["decode_user_med"], ap["stock"]["decode_user_med"])
            pipe_user_delta = pct(ap["m5"]["user_med"], ap["stock"]["user_med"])
            pipe_wall_delta = pct(ap["m5"]["wall_med"], ap["stock"]["wall_med"])
            pass_cpu_iso = dec_iso_delta <= -15.0
            pass_cpu_pipe = dec_in_pipe_delta <= -15.0
            pass_rss_dec = rs_d["rss_delta_pct"] <= 5.0
            pass_rss_pipe = rs_p["rss_delta_pct"] <= 5.0
            stop_rule_rows.append({
                "dataset": ds,
                "config": cfg,
                "decode_iso_stock_user_s": ad["stock"]["user_med"],
                "decode_iso_m5_user_s": ad["m5"]["user_med"],
                "decode_iso_user_delta_pct": dec_iso_delta,
                "decode_iso_stock_sys_s": ad["stock"]["sys_med"],
                "decode_iso_m5_sys_s": ad["m5"]["sys_med"],
                "decode_in_pipe_stock_user_s": ap["stock"]["decode_user_med"],
                "decode_in_pipe_m5_user_s": ap["m5"]["decode_user_med"],
                "decode_in_pipe_user_delta_pct": dec_in_pipe_delta,
                "pipe_stock_user_s": ap["stock"]["user_med"],
                "pipe_m5_user_s": ap["m5"]["user_med"],
                "pipe_user_delta_pct": pipe_user_delta,
                "pipe_stock_wall_s": ap["stock"]["wall_med"],
                "pipe_m5_wall_s": ap["m5"]["wall_med"],
                "pipe_wall_delta_pct": pipe_wall_delta,
                "pipe_stock_sys_s": ap["stock"]["sys_med"],
                "pipe_m5_sys_s": ap["m5"]["sys_med"],
                "rss_decode_stock_mb": rs_d["stock_rss_mb_med"],
                "rss_decode_m5_mb": rs_d["m5_rss_mb_med"],
                "rss_decode_delta_pct": rs_d["rss_delta_pct"],
                "rss_pipe_stock_mb": rs_p["stock_rss_mb_med"],
                "rss_pipe_m5_mb": rs_p["m5_rss_mb_med"],
                "rss_pipe_delta_pct": rs_p["rss_delta_pct"],
                "pass_decode_iso_cpu_15pct": pass_cpu_iso,
                "pass_decode_pipe_cpu_15pct": pass_cpu_pipe,
                "pass_rss_decode_5pct": pass_rss_dec,
                "pass_rss_pipe_5pct": pass_rss_pipe,
                "row_pass": pass_cpu_iso and pass_cpu_pipe and pass_rss_dec and pass_rss_pipe,
            })

    all_pass = all(r["row_pass"] for r in stop_rule_rows)
    core_c0_1t = next(r for r in stop_rule_rows if r["dataset"] == "c0_full" and r["config"] == "1t_default")
    core_c0_4t = next(r for r in stop_rule_rows if r["dataset"] == "c0_full" and r["config"] == "4t_default")
    core_s30_1t = next(r for r in stop_rule_rows if r["dataset"] == "s30_full" and r["config"] == "1t_default")
    core_s30_4t = next(r for r in stop_rule_rows if r["dataset"] == "s30_full" and r["config"] == "4t_default")
    any_core_pass = any(r["pass_decode_iso_cpu_15pct"] and r["pass_rss_decode_5pct"] for r in (core_c0_1t, core_c0_4t, core_s30_1t, core_s30_4t))

    verdict = "GO" if all_pass else "STOP"
    verdict_note = (
        "All 8 dataset/thread/purge conditions meet >=15% decode-stage user CPU saving and <=+5% peak RSS."
        if all_pass
        else (
            "Meets >=15% on some conditions only; inspect stop_rule_rows."
            if any_core_pass
            else "STOP: M5 streaming decoder fails the >=15% decode-stage user CPU saving gate on core strict claims workloads."
        )
    )

    # 4. Frozen v2.0.0 residuals (preserving frozen_model.json untouched)
    pipelines_old = lean_pricing_old["pipelines"]
    old_ref = next(p for p in pipelines_old if p["id"] == "ref_c0_claims_strict_7b97888")
    old_m5 = next(p for p in pipelines_old if p["id"] == "lean_m5_streaming_typed_decode_c0")
    c0_full_bytes = cal_counters["cal_wd_c0_claims_strict"]["bytes"]
    c0_cg_bytes = cal_counters["cal_wd_c0_claims_strict"]["cg_bytes"]
    c0_byte_scale = c0_full_bytes / c0_cg_bytes
    c0_pipe_stock_ir_200 = cg["pipe"]["c0_200"]["stock_strict"]["totals"]["Ir"]
    c0_pipe_m5_ir_200 = cg["pipe"]["c0_200"]["m5_stream_strict"]["totals"]["Ir"]
    s30_pipe_stock_ir_200 = cg["pipe"]["s30_200"]["stock_strict"]["totals"]["Ir"]
    s30_pipe_m5_ir_200 = cg["pipe"]["s30_200"]["m5_stream_strict"]["totals"]["Ir"]
    c0_pipe_stock_ir_scaled = c0_pipe_stock_ir_200 * c0_byte_scale
    c0_pipe_m5_ir_scaled = c0_pipe_m5_ir_200 * c0_byte_scale

    residuals = {
        "frozen_model_ref": FROZEN_SHA,
        "cost_model_commit": CM_HEAD_SHA,
        "baseline_commit": BASE_SHA,
        "lean_foundation_commit": LEAN_SHA,
        "model_modified": False,
        "c0_byte_scale_factor": round(c0_byte_scale, 4),
        "A_frozen_model_prices_c0_full": {
            "ref_ir": round(old_ref["net_cost"]["ir"]),
            "ref_user_1t_s": round(old_ref["net_cost"]["ns_1t"] / 1e9, 4),
            "ref_wall_4t_s": round(old_ref["net_cost"]["predicted_wall_ms"] / 1000.0, 4),
            "m5_ir": round(old_m5["net_cost"]["ir"]),
            "m5_ir_delta_pct": pct(old_m5["net_cost"]["ir"], old_ref["net_cost"]["ir"]),
            "m5_user_1t_s": round(old_m5["net_cost"]["ns_1t"] / 1e9, 4),
            "m5_user_1t_delta_pct": pct(old_m5["net_cost"]["ns_1t"], old_ref["net_cost"]["ns_1t"]),
            "m5_note": "Frozen v2.0.0 had tape_write_tok = 0.0 (collinear with tape_lex_token).",
        },
        "B_actual_vm_measurements_exact_slices": {
            "c0_200_stock_pipe_ir": c0_pipe_stock_ir_200,
            "c0_200_m5_pipe_ir": c0_pipe_m5_ir_200,
            "c0_200_pipe_ir_delta_pct": pct(c0_pipe_m5_ir_200, c0_pipe_stock_ir_200),
            "s30_200_stock_pipe_ir": s30_pipe_stock_ir_200,
            "s30_200_m5_pipe_ir": s30_pipe_m5_ir_200,
            "s30_200_pipe_ir_delta_pct": pct(s30_pipe_m5_ir_200, s30_pipe_stock_ir_200),
        },
        "B_actual_vm_measurements_c0_full": {
            "ref_pipe_ir_byte_scaled_from_200": round(c0_pipe_stock_ir_scaled),
            "m5_pipe_ir_byte_scaled_from_200": round(c0_pipe_m5_ir_scaled),
            "pipe_ir_delta_pct": pct(c0_pipe_m5_ir_scaled, c0_pipe_stock_ir_scaled),
            "ref_pipe_user_1t_s": core_c0_1t["pipe_stock_user_s"],
            "m5_pipe_user_1t_s": core_c0_1t["pipe_m5_user_s"],
            "pipe_user_1t_delta_pct": core_c0_1t["pipe_user_delta_pct"],
            "decode_iso_user_1t_delta_pct": core_c0_1t["decode_iso_user_delta_pct"],
            "decode_iso_user_4t_delta_pct": core_c0_4t["decode_iso_user_delta_pct"],
            "ref_pipe_wall_4t_s": core_c0_4t["pipe_stock_wall_s"],
            "m5_pipe_wall_4t_s": core_c0_4t["pipe_m5_wall_s"],
        },
        "C_unknown_physical_effects_c0_full": {
            "purge_tax_4t_stock_sys_s": round(core_c0_4t["pipe_stock_sys_s"] - next(r for r in stop_rule_rows if r["dataset"] == "c0_full" and r["config"] == "4t_nopurge")["pipe_stock_sys_s"], 6),
            "purge_tax_4t_m5_sys_s": round(core_c0_4t["pipe_m5_sys_s"] - next(r for r in stop_rule_rows if r["dataset"] == "c0_full" and r["config"] == "4t_nopurge")["pipe_m5_sys_s"], 6),
            "c0_200_stock_decode_dlm": cg["controls"]["c0_200"]["stock_strict"]["stages"]["stage_decode"].get("DLmr", 0) + cg["controls"]["c0_200"]["stock_strict"]["stages"]["stage_decode"].get("DLmw", 0),
            "c0_200_m5_decode_dlm": cg["controls"]["c0_200"]["m5_stream_strict"]["stages"]["stage_decode"].get("DLmr", 0) + cg["controls"]["c0_200"]["m5_stream_strict"]["stages"]["stage_decode"].get("DLmw", 0),
            "c0_200_stock_decode_bcm": cg["controls"]["c0_200"]["stock_strict"]["stages"]["stage_decode"].get("Bcm", 0),
            "c0_200_m5_decode_bcm": cg["controls"]["c0_200"]["m5_stream_strict"]["stages"]["stage_decode"].get("Bcm", 0),
            "c0_200_stock_decode_bim": cg["controls"]["c0_200"]["stock_strict"]["stages"]["stage_decode"].get("Bim", 0),
            "c0_200_m5_decode_bim": cg["controls"]["c0_200"]["m5_stream_strict"]["stages"]["stage_decode"].get("Bim", 0),
            "note": "Cloud wall time is indicative only; release evidence requires deterministic Ir + controlled user CPU + RSS.",
        },
        "residuals_pct": {
            "ref_ir_pred_vs_byte_scaled_actual": pct(old_ref["net_cost"]["ir"], c0_pipe_stock_ir_scaled),
            "m5_ir_pred_vs_byte_scaled_actual": pct(old_m5["net_cost"]["ir"], c0_pipe_m5_ir_scaled),
            "ref_user_1t_pred_vs_actual": pct(old_ref["net_cost"]["ns_1t"] / 1e9, core_c0_1t["pipe_stock_user_s"]),
            "m5_user_1t_pred_vs_actual": pct(old_m5["net_cost"]["ns_1t"] / 1e9, core_c0_1t["pipe_m5_user_s"]),
        },
    }

    summary_out = {
        "schema_version": "2.1.0-m5",
        "frozen_model_ref": FROZEN_SHA,
        "verdict": verdict,
        "verdict_note": verdict_note,
        "all_parity_checks_exact": all(v["exact_match"] for v in parity["checks"].values()),
        "baseline_crosscheck": cg["baseline_crosscheck"],
        "stop_rule_rows": stop_rule_rows,
        "decomposition": decomp,
        "residuals_vs_frozen_v2": residuals,
        "revised_primitive_prices_v2_1_m5": revised_prices,
    }
    (DATA_DIR / "residuals_and_revised_prices.json").write_text(json.dumps(summary_out, indent=2) + "\n")

    # 5. Final 39-op Lean CostVocab reconciliation (69993b0)
    fp = frozen["primitive_prices"]
    v39_map: dict[str, dict] = {
        "utf8Check": {"ir": fp["utf8_check_byte"]["ir"], "source": "frozen_v2:utf8_check_byte", "unit": "per byte"},
        "jsonValidate": {"ir": fp["serde_ignored_byte"]["ir"], "source": "frozen_v2:serde_ignored_byte", "unit": "per byte"},
        "ndjsonSplit": {"ir": fp["ndjson_line_split_byte"]["ir"], "source": "frozen_v2:ndjson_line_split_byte", "unit": "per byte"},
        "wrapRoot": {"ir": fp["wrap_doc_copy_byte"]["ir"], "source": "frozen_v2:wrap_doc_copy_byte", "unit": "per byte"},
        "scanKey": {"ir": revised_prices["tape_lex_pure_per_tok"]["ir"], "source": "v2.1-m5:tape_lex_pure_per_tok (de-collinearized C0; shared upper bound across token kinds)", "unit": "per key token"},
        "unescapeKey": {"ir": fp["key_unescape_byte"]["ir"], "source": "frozen_v2:key_unescape_byte", "unit": "per byte"},
        "internKey": {"ir": fp["row_key_insert_new"]["ir"], "source": "frozen_v2:row_key_insert_new", "unit": "per distinct key"},
        "keyLookup": {"ir": fp["row_key_hash_hit"]["ir"], "source": "frozen_v2:row_key_hash_hit", "unit": "per lookup"},
        "keyInsert": {"ir": fp["ordermap_insert"]["ir"], "source": "frozen_v2:ordermap_insert", "unit": "per new prop"},
        "dupKeyMerge": {"ir": round(fp["row_key_hash_hit"]["ir"] + fp["absorb_interned_visit"]["ir"], 4), "source": "v2.1-m5:composite (key lookup + value merge; Lean 39-op addition)", "unit": "per duplicate key merge"},
        "classifyScalar": {"ir": revised_prices["tape_lex_pure_per_tok"]["ir"], "source": "v2.1-m5:tape_lex_pure_per_tok (de-collinearized C0; shared upper bound across token kinds)", "unit": "per scalar token"},
        "classifyInt64VsFloat": {"ir": fp["tape_lex_short_int"]["ir"], "source": "frozen_v2:tape_lex_short_int", "unit": "per number"},
        "initEmpty": {"ir": fp["row_obj_new"]["ir"], "source": "frozen_v2:row_obj_new (upper bound)", "unit": "per empty state"},
        "singletonObj": {"ir": fp["row_obj_new"]["ir"], "source": "frozen_v2:row_obj_new", "unit": "per distinct obj"},
        "singletonArr": {"ir": fp["list_join_compute"]["ir"], "source": "frozen_v2:list_join_compute", "unit": "per distinct arr"},
        "hashConsState": {"ir": fp["state_hash_obj_req_rehash"]["ir"], "source": "frozen_v2:state_hash_obj_req_rehash", "unit": "per state"},
        "dedupRowLookup": {"ir": fp["row_hash_dedup"]["ir"], "source": "frozen_v2:row_hash_dedup", "unit": "per row"},
        "mergeScalars": {"ir": fp["absorb_interned_visit"]["ir"], "source": "frozen_v2:absorb_interned_visit", "unit": "per merge"},
        "mergeCompoundOrder": {"ir": fp["extra_keywords_record"]["ir"], "source": "frozen_v2:extra_keywords_record", "unit": "per call"},
        "mergeReqIntersect": {"ir": fp["required_intersect_key"]["ir"], "source": "frozen_v2:required_intersect_key", "unit": "per call"},
        "mergeObjProps": {"ir": fp["absorb_interned_visit"]["ir"], "source": "frozen_v2:absorb_interned_visit", "unit": "per prop"},
        "mergeListItems": {"ir": fp["list_join_compute"]["ir"], "source": "frozen_v2:list_join_compute", "unit": "per list merge"},
        "skipAbsorbed": {"ir": fp["absorb_interned_skip"]["ir"], "source": "frozen_v2:absorb_interned_skip", "unit": "per skipped subtree"},
        "treeMergeStep": {"ir": fp["rayon_block_dispatch"]["ir"], "source": "frozen_v2:rayon_block_dispatch", "unit": "per binary merge"},
        "emitBaseSchema": {"ir": fp["to_dag_node"]["ir"], "source": "frozen_v2:to_dag_node", "unit": "per DAG node"},
        "preprocessForcedMaps": {"ir": round(fp["force_map_values_node"]["ir"] + fp["to_schema_value_node"]["ir"], 4), "source": "frozen_v2:force_map_values_node + to_schema_value_node", "unit": "per forced node"},
        "classifyMapVsRecord": {"ir": fp["rewrite_visit_node"]["ir"], "source": "frozen_v2:rewrite_visit_node", "unit": "per object visit"},
        "checkHomogeneity": {"ir": fp["map_homog_check_prop"]["ir"], "source": "frozen_v2:map_homog_check_prop", "unit": "per checked prop"},
        "unifyRecords": {"ir": fp["unify_pair_compute"]["ir"], "source": "frozen_v2:unify_pair_compute", "unit": "per pair"},
        "unifyFields": {"ir": fp["unify_pair_compute"]["ir"], "source": "frozen_v2:unify_pair_compute", "unit": "per field pair"},
        "promoteScalar": {"ir": fp["promote_scalar_node"]["ir"], "source": "frozen_v2:promote_scalar_node", "unit": "per promotion"},
        "reorderUnions": {"ir": fp["reorder_unions_node"]["ir"], "source": "frozen_v2:reorder_unions_node", "unit": "per node"},
        "avroEmptyFixup": {"ir": fp["avrotize_node"]["ir"], "source": "frozen_v2:avrotize_node", "unit": "per node"},
        "normParseRow": {"ir": revised_prices["tape_lex_pure_per_byte"]["ir"], "source": "v2.1-m5:tape_lex_pure_per_byte (de-collinearized C0)", "unit": "per byte"},
        "normRoutePromoted": {"ir": fp["typed_put_record_field"]["ir"], "source": "frozen_v2:typed_put_record_field", "unit": "per record field"},
        "normFillAbsentVsNull": {"ir": fp["typed_lazy_pad_null"]["ir"], "source": "frozen_v2:typed_lazy_pad_null", "unit": "per lazy pad"},
        "normCoerceScalar": {"ir": fp["typed_put_scalar"]["ir"], "source": "frozen_v2:typed_put_scalar", "unit": "per scalar"},
        "normEncodeMap": {"ir": fp["typed_put_map_entry"]["ir"], "source": "frozen_v2:typed_put_map_entry", "unit": "per map entry"},
        "normPruneField": {"ir": revised_prices["strict_fits_node_structural"]["ir"], "source": "v2.1-m5:strict_fits_node_structural (excludes num_reparse)", "unit": "per strict check node"},
    }
    expected_ops = {x["op"] for x in op_vocab["operations"]}
    assert set(v39_map.keys()) == expected_ops and len(v39_map) == 39, "39-op mapping mismatch!"

    v39_doc = {
        "schema_version": "2.0.0-v39",
        "lean_source": f"lmmx/polars-genson@{LEAN_SHA}:research/OP-VOCABULARY.json",
        "frozen_model_ref": FROZEN_SHA,
        "op_count": 39,
        "decollinearized_updates": [
            "scanKey",
            "classifyScalar",
            "normParseRow",
            "normPruneField",
            "dupKeyMerge",
        ],
        "explicit_layer2_reference_gaps": [
            "Anonymous scalar promotion on array items (observed on prune_sensors_jsonl default config)",
            "All-array map-value unification via check_unifiable_item_schemas (observed on wikidata_claims P813/P31/P500/P248)",
            "map_threshold == 0 empty-object map conversion on 'labels': {}",
        ],
        "live_divergences_preserved": [
            "CE8: force_field_types={'m':'map'} with no_unify={'b'} on [{'m':{'a':1}},{'m':{'b':1.5}}] emits additionalProperties:{type:string} under GENSON_PARALLEL=0 vs {type:number} under GENSON_PARALLEL=1",
            "CE1: infer_json_schema_from_strings keyword order reorders properties/required before type even at GENSON_PARALLEL=0 due to absorb",
        ],
        "mapping": v39_map,
    }
    (DATA_DIR / "lean_costvocab_v39_map.json").write_text(json.dumps(v39_doc, indent=2) + "\n")

    # 6. Price the final heldout census (all 8 real datasets across left_fold, balanced_tree, dedup_first)
    priced_datasets = []
    for ds in census["heldout_datasets"]:
        parts = {}
        for p in ds["partitions"]:
            if p["partition"] not in ("left_fold", "balanced_tree", "dedup_first"):
                continue
            total_ir = 0.0
            by_op = {}
            for op, cnt in p["op_counts"].items():
                unit = v39_map[op]["ir"]
                cost = cnt * unit
                by_op[op] = round(cost, 1)
                total_ir += cost
            parts[p["partition"]] = {
                "tree_merges": p["metrics"]["tree_merges"],
                "prop_lookups": p["metrics"]["prop_lookups"],
                "prop_inserts": p["metrics"]["prop_inserts"],
                "total_ir_est": round(total_ir),
                "total_ns_1t_est": round(total_ir * ns_per_ir),
                "top_ops_ir": dict(sorted(by_op.items(), key=lambda kv: -kv[1])[:6]),
            }
        priced_datasets.append({
            "id": ds["id"],
            "rows": ds["rows"],
            "unique_row_summaries": ds["unique_row_summaries"],
            "total_input_bytes": ds["total_input_bytes"],
            "base_schema_nodes": ds["base_schema_nodes"],
            "all_6_partitions_byte_identical": ds["all_6_partitions_byte_identical"],
            "summary_eq_shipped_seq_builder_exact": ds["summary_eq_shipped_seq_builder_exact"],
            "partitions": parts,
        })

    (DATA_DIR / "lean_v39_heldout_pricing.json").write_text(
        json.dumps(
            {
                "lean_source": f"lmmx/polars-genson@{LEAN_SHA}:research/data/heldout_census.json",
                "price_map": "lean_costvocab_v39_map.json",
                "note": "Sums are additive upper bounds over Layer-1 ReferenceTracedEngine op counts only (scanKey/classifyScalar share the C0 tape_lex_pure_per_tok upper bound); Layer-2 heuristics (3 documented gaps) and CE8 are outside ReferenceTracedEngine.",
                "datasets": priced_datasets,
            },
            indent=2,
        )
        + "\n"
    )
    print(f"VERDICT: {verdict} — {verdict_note}")
    print(f"Wrote {DATA_DIR / 'residuals_and_revised_prices.json'}")
    print(f"Wrote {DATA_DIR / 'lean_costvocab_v39_map.json'}")
    print(f"Wrote {DATA_DIR / 'lean_v39_heldout_pricing.json'}")


if __name__ == "__main__":
    main()
