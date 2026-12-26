#!/usr/bin/env python3
"""Independently verify all 10 prior STOPs against pinned historical records.

Replaces the flawed Checkpoint 4 receipt generator that copied `predicted_verdict`
into `actual_verdict` and unconditionally set `model_matches_outcome=True`.

Design guarantees:
1. Reads raw pinned historical measurements directly from the committed journal
   markdown files on disk using strict regex assertions (fails loudly on drift).
2. Evaluates `stop_rules.md` Section 2 gates inside `derive_actual_verdict(hist)`
   using ONLY the parsed historical record — never reading `frozen_forecasts.json`.
3. Reads `frozen_forecasts.json`, `frozen_model.json`, `counters.json`,
   `micros.json`, `ablations.json`, and `lean_pricing.json` strictly read-only.
4. Compares each independently derived verdict against the frozen prediction and
   stratifies every STOP by verification tier, live `7b97888` evidence, forecast
   provenance (explicitly flagging historical-prior leakage in `bf2a0b0`), and
   discrepancies/caveats.
"""

from __future__ import annotations

import json
import re
import statistics
import sys
from pathlib import Path
from typing import Any

REPO_ROOT = Path(__file__).resolve().parents[4]
JOURNAL_DIR = REPO_ROOT / "docs" / "journal"
COST_MODEL_DIR = JOURNAL_DIR / "2026-12-26-cost-model"
OUT_PATH = COST_MODEL_DIR / "data" / "losers" / "known_losers.json"

FROZEN_COMMIT = "bf2a0b00e5e59e002824cbf7bb9fb4029a796480"
BASELINE_COMMIT = "7b97888a734f96d6ccd568a9b6c2d59821e59be3"
ARCHAEOLOGY_COMMIT = "5d32c9ab970462992be551eefe953068c4bda643"


def _read(rel_path: str) -> str:
    p = REPO_ROOT / rel_path
    if not p.is_file():
        raise FileNotFoundError(f"Missing pinned source file: {rel_path}")
    return p.read_text(encoding="utf-8")


def _must_match(pattern: str, text: str, label: str, flags: int = 0) -> re.Match[str]:
    m = re.search(pattern, text, flags)
    if not m:
        raise ValueError(f"Failed to parse pinned record '{label}' with pattern: {pattern}")
    return m


def _pct_delta(base: float, new: float) -> float:
    return (new - base) / base * 100.0


def _ranges_overlap(a_lo: float, a_hi: float, b_lo: float, b_hi: float) -> bool:
    return max(a_lo, b_lo) <= min(a_hi, b_hi)


def _median_user_s(micro_entry: dict[str, Any]) -> float:
    return statistics.median(r["user"] for r in micro_entry["runs"])


def _recompute_stop_model_metrics(
    model: dict[str, Any], cal_counters: dict[str, Any]
) -> dict[str, Any]:
    """Recompute the clean model quantities from `frozen_model.json` and `counters.json`.

    Matches `evaluate_model.py:predict_from_counters` exactly without importing numpy.
    """
    prices = model["primitive_prices"]
    stage_models = model["stage_models"]

    def is_fallback(counters: dict[str, Any]) -> bool:
        return counters.get("serde_ignored_byte", 0) > 0 or counters.get("builder_add_object_node", 0) > 0

    def predict_ir(counters: dict[str, Any], cmd: str) -> tuple[float, dict[str, float]]:
        stage_keys = (
            ["stage_parquet_read", "stage_extract", "stage_decode", "stage_conform"]
            if cmd == "pipe"
            else [
                "rows_fallback" if is_fallback(counters) else "rows_interned",
                "merge", "write_schema", "rewrite", "materialise", "reorder", "avro",
            ]
        )
        total = 0.0
        by_stage: dict[str, float] = {}
        for sk in stage_keys:
            spec = stage_models[sk]
            s_ir = 0.0
            for op in spec["anchored"] + spec["basis"]:
                cnt = float(counters.get(op, 0))
                if cnt == 0 or op not in prices:
                    continue
                op_ir = cnt * float(prices[op]["ir"])
                s_ir += op_ir
                total += op_ir
            cg_st = spec["cg_stage"]
            by_stage[cg_st] = by_stage.get(cg_st, 0.0) + s_ir
        return total, by_stage

    c0_inf = cal_counters["cal_wd_c0_claims_infer"]["counters"]
    c0_pipe = cal_counters["cal_wd_c0_claims_strict"]["counters"]
    nar = cal_counters["cal_syn_narrow_ndjson"]["counters"]

    inf_ir, inf_stages = predict_ir(c0_inf, "infer")
    pipe_ir, _ = predict_ir(c0_pipe, "pipe")
    nar_ir, _ = predict_ir(nar, "infer")

    def op_ir(op: str, c: dict[str, Any]) -> float:
        return float(c.get(op, 0)) * float(prices.get(op, {}).get("ir", 0.0))

    stop2_slot_pct = -(
        op_ir("decode_slot_next_hit", c0_pipe) + op_ir("decode_slot_hash_hit", c0_pipe)
    ) / pipe_ir * 100.0
    stop4_merge_share_pct = inf_stages.get("merge", 0.0) / inf_ir * 100.0
    stop6_claims_pct = -op_ir("row_hash_dedup", c0_inf) / inf_ir * 100.0
    stop6_narrow_pct = -op_ir("row_hash_dedup", nar) / nar_ir * 100.0
    stop8_cpu_pct = -op_ir("conform_widen_offset_elem", c0_pipe) / pipe_ir * 100.0

    return {
        "stop2_trace_prior_slot_pct": round(stop2_slot_pct, 4),
        "stop2_next_hit_ir": prices["decode_slot_next_hit"]["ir"],
        "stop2_hash_hit_ir": prices["decode_slot_hash_hit"]["ir"],
        "stop2_next_hit_source": prices["decode_slot_next_hit"]["source"],
        "stop2_hash_hit_source": prices["decode_slot_hash_hit"]["source"],
        "stop4_merge_share_pct": round(stop4_merge_share_pct, 4),
        "stop6_claims_ir_pct": round(stop6_claims_pct, 6),
        "stop6_narrow_ir_pct": round(stop6_narrow_pct, 6),
        "stop6_row_hash_dedup_ir": prices["row_hash_dedup"]["ir"],
        "stop8_conform_widen_ir_pct": round(stop8_cpu_pct, 4),
        "stop8_conform_widen_elem_count": int(c0_pipe.get("conform_widen_offset_elem", 0)),
        "stop8_conform_widen_ir_per_elem": prices["conform_widen_offset_elem"]["ir"],
        "tape_lex_ir_per_byte": prices["tape_lex_byte"]["ir"],
        "tape_write_tok_ir": prices["tape_write_tok"]["ir"],
    }


def parse_historical_records() -> dict[str, dict[str, Any]]:
    """Parse raw pinned historical measurements from committed journal markdown."""
    records: dict[str, dict[str, Any]] = {}

    # --- STOP-1 ---
    s1_path = "docs/journal/2026-10-18-schema-hash-and-learned-indexes.md"
    s1_text = _read(s1_path)
    p1_path = "docs/journal/2026-10-18-performance-archaeology/portfolio.md"
    p1_text = _read(p1_path)
    _must_match(r"No sorted array is searched on the inference path", s1_text, "STOP-1 no sorted array")
    m_stage = _must_match(
        r"stage_split\.rs` gives (\d+\.\d+) s of node\s+building per pass of rows200 with the patch against (\d+\.\d+) s at ac5129c",
        s1_text,
        "STOP-1 stage_split",
    )
    add_obj_new, add_obj_base = float(m_stage.group(1)), float(m_stage.group(2))
    m_bench = _must_match(
        r"(\d+\.\d+) s wall /\s+(\d+\.\d+) s CPU with `WIKIDATA=1` against (\d+\.\d+) s / (\d+\.\d+) s at ac5129c, and "
        r"(\d+\.\d+) s / (\d+\.\d+) s with\s+default options against (\d+\.\d+) s / (\d+\.\d+) s",
        s1_text,
        "STOP-1 bench_claims",
    )
    w_wall_new, w_cpu_new, w_wall_base, w_cpu_base = map(float, m_bench.groups()[:4])
    d_wall_new, d_cpu_new, d_wall_base, d_cpu_base = map(float, m_bench.groups()[4:])
    m_rng = _must_match(
        r"CPU ranges of the two binaries overlap \((\d+\.\d+)[–-](\d+\.\d+) s against (\d+\.\d+)[–-](\d+\.\d+) s, and "
        r"(\d+\.\d+)[–-](\d+\.\d+) s\s+against (\d+\.\d+)[–-](\d+\.\d+) s\)",
        s1_text,
        "STOP-1 ranges",
    )
    w_lo_n, w_hi_n, w_lo_b, w_hi_b, d_lo_n, d_hi_n, d_lo_b, d_hi_b = map(float, m_rng.groups())
    _must_match(r"PGM learned index and predicted-slot lookups: no sorted array is searched", p1_text, "STOP-1 portfolio")
    records["STOP-1"] = {
        "sources": [
            {"path": s1_path, "lines": "12-34, 60-68", "commit": ARCHAEOLOGY_COMMIT},
            {"path": p1_path, "lines": "60-61", "commit": ARCHAEOLOGY_COMMIT},
        ],
        "raw_metrics": {
            "pgm_applicable": False,
            "rows200_w_cpu_s": {"base": w_cpu_base, "patch": w_cpu_new, "delta_pct": round(_pct_delta(w_cpu_base, w_cpu_new), 2), "base_range": [w_lo_b, w_hi_b], "patch_range": [w_lo_n, w_hi_n], "ranges_overlap": _ranges_overlap(w_lo_b, w_hi_b, w_lo_n, w_hi_n)},
            "rows200_w_wall_s": {"base": w_wall_base, "patch": w_wall_new, "delta_pct": round(_pct_delta(w_wall_base, w_wall_new), 2)},
            "rows200_d_cpu_s": {"base": d_cpu_base, "patch": d_cpu_new, "delta_pct": round(_pct_delta(d_cpu_base, d_cpu_new), 2), "base_range": [d_lo_b, d_hi_b], "patch_range": [d_lo_n, d_hi_n], "ranges_overlap": _ranges_overlap(d_lo_b, d_hi_b, d_lo_n, d_hi_n)},
            "rows200_d_wall_s": {"base": d_wall_base, "patch": d_wall_new, "delta_pct": round(_pct_delta(d_wall_base, d_wall_new), 2)},
            "stage_split_add_object_s": {"base": add_obj_base, "patch": add_obj_new, "delta_pct": round(_pct_delta(add_obj_base, add_obj_new), 2)},
        },
        "gate_inputs": {
            "semantic_regressions": 0,
            "primary_gain_pct": round(_pct_delta(w_cpu_base, w_cpu_new), 2),
            "target_call_gain_pct": round(_pct_delta(add_obj_base, add_obj_new), 2),
            "best_whole_run_gain_pct": round(min(_pct_delta(w_cpu_base, w_cpu_new), _pct_delta(d_cpu_base, d_cpu_new)), 2),
            "deterministic_ir_gain_pct": None,
            "within_noise": _ranges_overlap(w_lo_b, w_hi_b, w_lo_n, w_hi_n) and _ranges_overlap(d_lo_b, d_hi_b, d_lo_n, d_hi_n),
            "max_other_workload_regression_pct": 0.0,
            "rss_delta_pct": None,
            "linear_extra_memory": False,
            "adds_complexity_burden": True,
            "narrow_large_win": False,
            "reverted_or_not_shipped": True,
        },
    }

    # --- STOP-2 ---
    pa_path = "docs/journal/2026-10-18-performance-archaeology.md"
    pa_text = _read(pa_path)
    ccp_path = "docs/journal/2026-10-25-claims-call-profile.md"
    ccp_text = _read(ccp_path)
    _must_match(r"Key interning: tried with lasso and reverted \(#133\)", p1_text, "STOP-2 portfolio #133")
    _must_match(r"Key interning: issue #133 records an interning attempt with lasso that was reverted", pa_text, "STOP-2 pa #133")
    m_s90_walk = _must_match(r"decode: the walk.*?\|\s*[\d.]+%\s*\|\s*[\d.]+%\s*\|\s*([\d.]+)%", ccp_text, "STOP-2 s90 walk")
    m_s90_lex = _must_match(r"decode: lexing.*?\|\s*[\d.]+%\s*\|\s*[\d.]+%\s*\|\s*([\d.]+)%", ccp_text, "STOP-2 s90 lex")
    m_s90_app = _must_match(r"decode: appends and allocation.*?\|\s*[\d.]+%\s*\|\s*[\d.]+%\s*\|\s*([\d.]+)%", ccp_text, "STOP-2 s90 appends")
    m_slots = _must_match(r"`slots_of`\s+(\d+)%", ccp_text, "STOP-2 slots_of")
    m_memcmp = _must_match(r"memcmp (\d+)% \(keys against field\s+names\)", ccp_text, "STOP-2 memcmp")
    m_319 = _must_match(r"Key matching\s+is within the (\d+)% of `slots_of` and the (\d+)% of memcmp", ccp_text, "STOP-2 #319 bound")
    m_step = _must_match(r"about (\d+)% of the process\s+step's CPU on wikidata-pq's bench", ccp_text, "STOP-2 step share")
    step_share_pct = float(m_step.group(1))
    slots_pct = float(m_slots.group(1))
    memcmp_pct = float(m_memcmp.group(1))
    assert slots_pct == float(m_319.group(1)) and memcmp_pct == float(m_319.group(2))
    decode_share_s90_pct = float(m_s90_walk.group(1)) + float(m_s90_lex.group(1)) + float(m_s90_app.group(1))
    # Leaf percentages in claims-call-profile.md:45-49 (23+14+10+7+7+5+4+4+4 = 78%) match
    # s90 decode total (41.0+20.4+15.3 = 76.7%), so slots_of (7%) + memcmp (4%) = 11.0% gross
    # of the s90 claims call (NOT 11% of decode), BEFORE subtracting any dict-build cost.
    gross_call_ceiling_pct = round(-(slots_pct + memcmp_pct), 2)
    gross_e2e_step_ceiling_pct = round(gross_call_ceiling_pct * (step_share_pct / 100.0), 2)
    records["STOP-2"] = {
        "sources": [
            {"path": p1_path, "lines": "62-63", "commit": ARCHAEOLOGY_COMMIT},
            {"path": pa_path, "lines": "1048", "commit": ARCHAEOLOGY_COMMIT},
            {"path": ccp_path, "lines": "3-4, 31-35, 45-49, 68-71", "commit": BASELINE_COMMIT},
        ],
        "raw_metrics": {
            "issue_133_lasso_status": "reverted (no numeric table in repo)",
            "s90_decode_share_of_call_pct": round(decode_share_s90_pct, 1),
            "s90_leaf_sum_pct_check": 78.0,
            "s90_slots_of_pct": slots_pct,
            "s90_memcmp_pct": memcmp_pct,
            "process_step_normalise_share_pct": step_share_pct,
            "gross_ceiling_s90_call_pct": gross_call_ceiling_pct,
            "gross_ceiling_e2e_step_pct": gross_e2e_step_ceiling_pct,
            "dict_build_cost_subtracted": False,
        },
        "gate_inputs": {
            "semantic_regressions": 0,
            "primary_gain_pct": gross_e2e_step_ceiling_pct,
            "target_call_gain_pct": gross_call_ceiling_pct,
            "best_whole_run_gain_pct": gross_e2e_step_ceiling_pct,
            "deterministic_ir_gain_pct": None,
            "within_noise": False,
            "max_other_workload_regression_pct": 0.0,
            "rss_delta_pct": None,
            "linear_extra_memory": False,
            "adds_complexity_burden": True,
            "narrow_large_win": False,
            "reverted_or_not_shipped": True,
        },
    }

    # --- STOP-3 ---
    m_tc = _must_match(
        r"`proto_norm_typecheck\.py` compares the schema's `type` with `as_str` instead of building\s+a `Value::String` per comparison: (\d+\.\d+)G against (\d+\.\d+)G instructions",
        pa_text,
        "STOP-3 typecheck",
    )
    tc_new, tc_base = float(m_tc.group(1)), float(m_tc.group(2))
    tc_ir_pct = _pct_delta(tc_base, tc_new)
    m_ls = _must_match(
        r"`proto_list_seq\.py` adds every array item by item: warm totals within the spread of\s+master's on rows200 W \((\d+\.\d+)[–-](\d+\.\d+) s against (\d+\.\d+)[–-](\d+\.\d+) s\), rows200 D \((\d+\.\d+)[–-](\d+\.\d+) s against\s+(\d+\.\d+)[–-](\d+\.\d+) s\)",
        pa_text,
        "STOP-3 list_seq",
    )
    lsw_lo_n, lsw_hi_n, lsw_lo_b, lsw_hi_b, lsd_lo_n, lsd_hi_n, lsd_lo_b, lsd_hi_b = map(float, m_ls.groups())
    _must_match(r"Allocation-free type checks in `normalise_inner`: −0\.1% instructions", p1_text, "STOP-3 portfolio typecheck")
    _must_match(r"Sequential `ListStrategy` folds", p1_text, "STOP-3 portfolio list_seq")
    records["STOP-3"] = {
        "sources": [
            {"path": pa_path, "lines": "416-421, 1041-1043, 1049", "commit": ARCHAEOLOGY_COMMIT},
            {"path": p1_path, "lines": "64, 69-70", "commit": ARCHAEOLOGY_COMMIT},
        ],
        "raw_metrics": {
            "proto_norm_typecheck_20rows_ir_G": {"base": tc_base, "patch": tc_new, "delta_pct": round(tc_ir_pct, 2)},
            "proto_list_seq_rows200_w_s": {"base_range": [lsw_lo_b, lsw_hi_b], "patch_range": [lsw_lo_n, lsw_hi_n], "ranges_overlap": _ranges_overlap(lsw_lo_b, lsw_hi_b, lsw_lo_n, lsw_hi_n)},
            "proto_list_seq_rows200_d_s": {"base_range": [lsd_lo_b, lsd_hi_b], "patch_range": [lsd_lo_n, lsd_hi_n], "ranges_overlap": _ranges_overlap(lsd_lo_b, lsd_hi_b, lsd_lo_n, lsd_hi_n)},
        },
        "gate_inputs": {
            "semantic_regressions": 0,
            "primary_gain_pct": round(tc_ir_pct, 2),
            "target_call_gain_pct": round(tc_ir_pct, 2),
            "best_whole_run_gain_pct": round(tc_ir_pct, 2),
            "deterministic_ir_gain_pct": round(tc_ir_pct, 2),
            "within_noise": _ranges_overlap(lsw_lo_b, lsw_hi_b, lsw_lo_n, lsw_hi_n) and _ranges_overlap(lsd_lo_b, lsd_hi_b, lsd_lo_n, lsd_hi_n),
            "max_other_workload_regression_pct": 0.0,
            "rss_delta_pct": None,
            "linear_extra_memory": False,
            "adds_complexity_burden": True,
            "narrow_large_win": False,
            "reverted_or_not_shipped": True,
        },
    }

    # --- STOP-4 ---
    m_fold_order = _must_match(
        r"on one thread\s+rows200 D and on 4 threads labels give equal JSON values with keywords in another order",
        pa_text,
        "STOP-4 keyword order",
    )
    m_fold = _must_match(
        r"logs/e4_fold_v2\.txt\): narrow200k (\d+\.\d+) s against (\d+\.\d+) s,\s+labels (\d+\.\d+) s against (\d+\.\d+) s, "
        r"rows200 W (\d+\.\d+) s against (\d+\.\d+) s \(CPU (\d+\.\d+) against (\d+\.\d+) s,\s+page faults 71K against 148K per run, cold (\d+\.\d+) against (\d+\.\d+) s\), "
        r"rows200 D (\d+\.\d+) against\s+(\d+\.\d+) s \(CPU (\d+\.\d+) against (\d+\.\d+) s\), collapsed corpus (\d+\.\d+) against (\d+\.\d+) s",
        pa_text,
        "STOP-4 e4_fold_v2",
    )
    (
        nar_n, nar_b,
        lab_n, lab_b,
        rw_wall_n, rw_wall_b, rw_cpu_n, rw_cpu_b, rw_cold_n, rw_cold_b,
        rd_wall_n, rd_wall_b, rd_cpu_n, rd_cpu_b,
        col_n, col_b,
    ) = map(float, m_fold.groups())
    m_snap = _must_match(r"2026-10-08 entry measured (\d+) genson-cli snapshots failing under a\s+canonical keyword order", pa_text, "STOP-4 snapshots")
    _must_match(r"The fold for the production shape: no faster on slim200", p1_text, "STOP-4 slim200")
    nar_wall_pct = _pct_delta(nar_b, nar_n)
    lab_wall_pct = _pct_delta(lab_b, lab_n)
    rw_wall_pct = _pct_delta(rw_wall_b, rw_wall_n)
    rw_cpu_pct = _pct_delta(rw_cpu_b, rw_cpu_n)
    rd_wall_pct = _pct_delta(rd_wall_b, rd_wall_n)
    rd_cpu_pct = _pct_delta(rd_cpu_b, rd_cpu_n)
    col_wall_pct = _pct_delta(col_b, col_n)
    assert m_fold_order is not None
    records["STOP-4"] = {
        "sources": [
            {"path": pa_path, "lines": "194-207", "commit": ARCHAEOLOGY_COMMIT},
            {"path": p1_path, "lines": "30, 68", "commit": ARCHAEOLOGY_COMMIT},
        ],
        "raw_metrics": {
            "narrow200k_4t_wall_s": {"base": nar_b, "fold": nar_n, "delta_pct": round(nar_wall_pct, 2), "speedup": round(nar_b / nar_n, 2)},
            "labels_4t_wall_s": {"base": lab_b, "fold": lab_n, "delta_pct": round(lab_wall_pct, 2), "speedup": round(lab_b / lab_n, 2)},
            "rows200_w_4t_wall_s": {"base": rw_wall_b, "fold": rw_wall_n, "delta_pct": round(rw_wall_pct, 2)},
            "rows200_w_4t_cpu_s": {"base": rw_cpu_b, "fold": rw_cpu_n, "delta_pct": round(rw_cpu_pct, 2)},
            "rows200_w_cold_wall_s": {"base": rw_cold_b, "fold": rw_cold_n, "delta_pct": round(_pct_delta(rw_cold_b, rw_cold_n), 2)},
            "rows200_d_4t_wall_s": {"base": rd_wall_b, "fold": rd_wall_n, "delta_pct": round(rd_wall_pct, 2)},
            "rows200_d_4t_cpu_s": {"base": rd_cpu_b, "fold": rd_cpu_n, "delta_pct": round(rd_cpu_pct, 2)},
            "collapsed_corpus_4t_wall_s": {"base": col_b, "fold": col_n, "delta_pct": round(col_wall_pct, 2)},
            "keyword_order_changed_corpora": ["labels (4T)", "rows200 D (1T)"],
            "canonical_order_snapshot_breaks_ref": int(m_snap.group(1)),
        },
        "gate_inputs": {
            "semantic_regressions": int(m_snap.group(1)),
            "primary_gain_pct": round(rw_wall_pct, 2),
            "target_call_gain_pct": round(rw_wall_pct, 2),
            "best_whole_run_gain_pct": round(min(nar_wall_pct, lab_wall_pct), 2),
            "deterministic_ir_gain_pct": None,
            "within_noise": False,
            "max_other_workload_regression_pct": round(max(rw_wall_pct, rd_wall_pct), 2),
            "rss_delta_pct": None,
            "linear_extra_memory": False,
            "adds_complexity_burden": True,
            "narrow_large_win": nar_wall_pct <= -50.0 and lab_wall_pct <= -50.0,
            "reverted_or_not_shipped": True,
        },
    }

    # --- STOP-5 ---
    r4_path = "docs/journal/2026-10-20-performance-round-4.md"
    r4_text = _read(r4_path)
    def _r4_row(name: str) -> tuple[float, float]:
        m = _must_match(rf"\|\s*{name}\s*\|\s*([−+-]?[\d.]+)%\s*\|\s*([−+-]?[\d.]+)%\s*\|", r4_text, f"STOP-5 row {name}")
        return float(m.group(1).replace("−", "-")), float(m.group(2).replace("−", "-"))
    s5_rows = {k: _r4_row(k) for k in ["claims", "events", "entities", "narrow", "labels"]}
    m_parent = _must_match(
        r"parent context saved more on claims \(([−+-][\d.]+)%\) but cost narrow and\s+labels ([\d.]+)% each",
        r4_text,
        "STOP-5 parent context",
    )
    s5_parent_claims = float(m_parent.group(1).replace("−", "-"))
    s5_parent_reg = float(m_parent.group(2))
    s5_whole = {k: v[1] for k, v in s5_rows.items()}
    records["STOP-5"] = {
        "sources": [{"path": r4_path, "lines": "113-155", "commit": BASELINE_COMMIT}],
        "raw_metrics": {
            "best_variant_row_phase_ir_pct": {k: v[0] for k, v in s5_rows.items()},
            "best_variant_whole_run_ir_pct": s5_whole,
            "parent_context_variant": {"claims_pct": s5_parent_claims, "narrow_pct": s5_parent_reg, "labels_pct": s5_parent_reg},
        },
        "gate_inputs": {
            "semantic_regressions": 0,
            "primary_gain_pct": s5_whole["claims"],
            "target_call_gain_pct": s5_rows["claims"][0],
            "best_whole_run_gain_pct": min(s5_whole.values()),
            "deterministic_ir_gain_pct": min(s5_whole.values()),
            "within_noise": False,
            "max_other_workload_regression_pct": max(s5_whole.values()),
            "rss_delta_pct": None,
            "linear_extra_memory": False,
            "adds_complexity_burden": True,
            "narrow_large_win": False,
            "reverted_or_not_shipped": True,
        },
    }

    # --- STOP-6 ---
    m_s6 = _must_match(
        r"narrow ([−+-][\d.]+)%, events ([−+-][\d.]+)%, usual ([−+-][\d.]+)%, labels\s+([−+-][\d.]+)%, claims ([−+-][\d.]+)% and entities ([\d.]+)%",
        r4_text,
        "STOP-6 Ir",
    )
    s6_ir = {
        k: float(v.replace("−", "-"))
        for k, v in zip(["narrow", "events", "usual", "labels", "claims", "entities"], m_s6.groups())
    }
    m_s6_t = _must_match(r"ABBA: ([−+-][\d.]+)% to ([−+-][\d.]+)%, with the same binary\s+drifting (\d+)%", r4_text, "STOP-6 times")
    _must_match(r"\*\*Memory\*\*: unchanged", r4_text, "STOP-6 memory")
    records["STOP-6"] = {
        "sources": [{"path": r4_path, "lines": "157-175", "commit": BASELINE_COMMIT}],
        "raw_metrics": {
            "whole_run_1t_ir_pct": s6_ir,
            "abba_time_range_pct": [float(m_s6_t.group(1).replace("−", "-")), float(m_s6_t.group(2).replace("−", "-"))],
            "machine_drift_pct": float(m_s6_t.group(3)),
            "rss_delta_pct": 0.0,
        },
        "gate_inputs": {
            "semantic_regressions": 0,
            "primary_gain_pct": s6_ir["claims"],
            "target_call_gain_pct": s6_ir["claims"],
            "best_whole_run_gain_pct": min(s6_ir.values()),
            "deterministic_ir_gain_pct": min(s6_ir.values()),
            "within_noise": True,
            "max_other_workload_regression_pct": max(s6_ir.values()),
            "rss_delta_pct": 0.0,
            "linear_extra_memory": False,
            "adds_complexity_burden": True,
            "narrow_large_win": False,
            "reverted_or_not_shipped": True,
        },
    }

    # --- STOP-7 ---
    m_s7 = _must_match(
        r"Whole run: narrow ([−+-][\d.]+)%,\s+events ([−+-][\d.]+)%, usual ([−+-][\d.]+)%, labels ([−+-][\d.]+)%, claims ([−+-][\d.]+)% and entities ([−+-][\d.]+)%",
        r4_text,
        "STOP-7 Ir",
    )
    s7_ir = {
        k: float(v.replace("−", "-"))
        for k, v in zip(["narrow", "events", "usual", "labels", "claims", "entities"], m_s7.groups())
    }
    _must_match(r"costs a new `Sink` argument and a numeric bound whose\s+soundness has to be argued", r4_text, "STOP-7 proof burden")
    records["STOP-7"] = {
        "sources": [{"path": r4_path, "lines": "176-195", "commit": BASELINE_COMMIT}],
        "raw_metrics": {
            "whole_run_1t_ir_pct": s7_ir,
            "times_within_noise": True,
            "complexity_cost": "new Sink argument + numeric soundness bound",
        },
        "gate_inputs": {
            "semantic_regressions": 0,
            "primary_gain_pct": s7_ir["claims"],
            "target_call_gain_pct": s7_ir["claims"],
            "best_whole_run_gain_pct": min(s7_ir.values()),
            "deterministic_ir_gain_pct": min(s7_ir.values()),
            "within_noise": True,
            "max_other_workload_regression_pct": max(s7_ir.values()),
            "rss_delta_pct": None,
            "linear_extra_memory": False,
            "adds_complexity_burden": True,
            "narrow_large_win": False,
            "reverted_or_not_shipped": True,
        },
    }

    # --- STOP-8 ---
    lo_path = "docs/journal/2026-10-25-large-offsets.md"
    lo_text = _read(lo_path)
    m_lo_cpu = _must_match(
        r"`process\.normalise_in_schema`\s*\|\s*(\d+\.\d+) s \(\d+%\)\s*\|\s*(\d+\.\d+) s \(\d+%\)\s*\|\s*\*\*([+-][\d.]+)% ±([\d.]+)%\*\*",
        lo_text,
        "STOP-8 normalise_in_schema",
    )
    m_lo_rss = _must_match(
        r"peak RSS, one worker \(GB\)\s*\|\s*(\d+\.\d+) ± [\d.]+\s*\|\s*(\d+\.\d+) ± [\d.]+\s*\|\s*\*\*[+-][\d.]+ \(([+-][\d.]+)% ±([\d.]+)%\)\*\*",
        lo_text,
        "STOP-8 worker RSS",
    )
    lo_cpu_pct = float(m_lo_cpu.group(3))
    lo_rss_pct = float(m_lo_rss.group(3))
    records["STOP-8"] = {
        "sources": [{"path": lo_path, "lines": "47-73", "commit": BASELINE_COMMIT}],
        "raw_metrics": {
            "normalise_in_schema_s": {"base_1_5_0": float(m_lo_cpu.group(1)), "pr_314": float(m_lo_cpu.group(2)), "delta_pct": lo_cpu_pct, "pm_pct": float(m_lo_cpu.group(4))},
            "worker_peak_rss_gb": {"base_1_5_0": float(m_lo_rss.group(1)), "pr_314": float(m_lo_rss.group(2)), "delta_pct": lo_rss_pct, "pm_pct": float(m_lo_rss.group(4))},
            "local_claims_rss_increase_note": "+150 MB on c0, +100 MB on s90 (5/5 interleaved runs)",
        },
        "gate_inputs": {
            "semantic_regressions": 0,
            "primary_gain_pct": lo_cpu_pct,
            "target_call_gain_pct": lo_cpu_pct,
            "best_whole_run_gain_pct": lo_cpu_pct,
            "deterministic_ir_gain_pct": None,
            "within_noise": abs(lo_cpu_pct) <= float(m_lo_cpu.group(4)),
            "max_other_workload_regression_pct": max(0.0, lo_cpu_pct),
            "rss_delta_pct": lo_rss_pct,
            "linear_extra_memory": False,
            "adds_complexity_burden": True,
            "narrow_large_win": False,
            "reverted_or_not_shipped": True,
        },
    }

    # --- STOP-9 ---
    pb_path = "docs/journal/2026-10-25-presized-builders.md"
    pb_text = _read(pb_path)
    m_pb_oracle = _must_match(
        r"\*\*User CPU:\*\* (\d+)[–-](\d+)% lower \(c0 (\d+\.\d+) → (\d+\.\d+) s, s30 (\d+\.\d+) → (\d+\.\d+) s, s90 (\d+\.\d+) → (\d+\.\d+) s on\s+average\), within noise",
        pb_text,
        "STOP-9 oracle",
    )
    c0_b, c0_n, s30_b, s30_n, s90_b, s90_n = map(float, m_pb_oracle.groups()[2:])
    m_pb_norm = _must_match(r"`process\.normalise_in_schema`\s*\|\s*[\d.]+ → [\d.]+ s, ([+-]?[\d.]+)% ±([\d.]+)%", pb_text, "STOP-9 bench norm")
    m_pb_cpu = _must_match(r"CPU, process\s*\|\s*[\d.]+ → [\d.]+ s, \*\*([+-]?[\d.]+)% ±([\d.]+)%\*\*", pb_text, "STOP-9 bench cpu")
    m_pb_rss = _must_match(r"peak RSS, one worker \(GB\)\s*\|\s*[\d.]+ → [\d.]+, \*\*([+-]?[\d.]+)% ±([\d.]+)%\*\*", pb_text, "STOP-9 bench rss")
    pb_norm_pct = float(m_pb_norm.group(1))
    pb_cpu_pct = float(m_pb_cpu.group(1))
    pb_rss_pct = float(m_pb_rss.group(1))
    oracle_deltas = {
        "c0_pct": round(_pct_delta(c0_b, c0_n), 2),
        "s30_pct": round(_pct_delta(s30_b, s30_n), 2),
        "s90_pct": round(_pct_delta(s90_b, s90_n), 2),
    }
    records["STOP-9"] = {
        "sources": [{"path": pb_path, "lines": "40-53, 89-116", "commit": BASELINE_COMMIT}],
        "raw_metrics": {
            "oracle_exact_sizes_user_cpu_s": {"c0": [c0_b, c0_n], "s30": [s30_b, s30_n], "s90": [s90_b, s90_n], "deltas_pct": oracle_deltas, "within_noise": True},
            "pr_317_a0d0776_bench": {
                "normalise_in_schema_pct": pb_norm_pct,
                "normalise_pm_pct": float(m_pb_norm.group(2)),
                "process_cpu_pct": pb_cpu_pct,
                "process_cpu_pm_pct": float(m_pb_cpu.group(2)),
                "worker_peak_rss_pct": pb_rss_pct,
                "worker_peak_rss_pm_pct": float(m_pb_rss.group(2)),
            },
        },
        "gate_inputs": {
            "semantic_regressions": 0,
            "primary_gain_pct": pb_cpu_pct,
            "target_call_gain_pct": pb_norm_pct,
            "best_whole_run_gain_pct": min(oracle_deltas.values()),
            "deterministic_ir_gain_pct": None,
            "within_noise": True,
            "max_other_workload_regression_pct": 0.0,
            "rss_delta_pct": pb_rss_pct,
            "linear_extra_memory": False,
            "adds_complexity_burden": True,
            "narrow_large_win": False,
            "reverted_or_not_shipped": True,
        },
    }

    # --- STOP-10 ---
    lit_path = "docs/journal/2026-10-20-performance-round-3/literature.md"
    lit_text = _read(lit_path)
    m_lex = _must_match(
        r"our lexer read (\d+)[–-](\d+) MB/s on s90 and (\d+)[–-](\d+) MB/s on c0\.\s+simd-json's `to_tape`.*?read\s+(\d+)[–-](\d+) and (\d+)[–-](\d+) MB/s",
        ccp_text,
        "STOP-10 tape::lex vs simd-json",
        flags=re.S,
    )
    s90_lex_lo, s90_lex_hi, c0_lex_lo, c0_lex_hi, s90_simd_lo, s90_simd_hi, c0_simd_lo, c0_simd_hi = map(int, m_lex.groups())
    _must_match(r"L8\. Shredding during inference.*?about 1× the input in extra memory", lit_text, "STOP-10 L8", flags=re.S)
    _must_match(r"L9\. Speculative decode.*?speculation would usually fail and the work would be paid twice", lit_text, "STOP-10 L9", flags=re.S)
    _must_match(r"L10\. Field order as a left-regular band.*?Making it so changes output \(snapshots\)", lit_text, "STOP-10 L10", flags=re.S)
    _must_match(r"L12\. Perfect hashing or static dictionaries for keys.*?external interner was reverted \(#133\)", lit_text, "STOP-10 L12", flags=re.S)
    # Time delta = (1/simd - 1/lex) / (1/lex) = lex/simd - 1 (positive means slower!)
    c0_mid_time_pct = (0.5 * (c0_lex_lo + c0_lex_hi)) / (0.5 * (c0_simd_lo + c0_simd_hi)) * 100.0 - 100.0
    s90_mid_time_pct = (0.5 * (s90_lex_lo + s90_lex_hi)) / (0.5 * (s90_simd_lo + s90_simd_hi)) * 100.0 - 100.0
    records["STOP-10"] = {
        "sources": [
            {"path": ccp_path, "lines": "59-63", "commit": BASELINE_COMMIT},
            {"path": lit_path, "lines": "280-329", "commit": BASELINE_COMMIT},
        ],
        "raw_metrics": {
            "tape_lex_1t_mb_per_s": {"c0": [c0_lex_lo, c0_lex_hi], "s90": [s90_lex_lo, s90_lex_hi]},
            "simd_json_to_tape_1t_mb_per_s": {"c0": [c0_simd_lo, c0_simd_hi], "s90": [s90_simd_lo, s90_simd_hi]},
            "simd_vs_tape_time_delta_midpoint_pct": {"c0": round(c0_mid_time_pct, 1), "s90": round(s90_mid_time_pct, 1)},
            "bundle_subitems": {
                "L8_shredding": "rejected (+1x input extra memory)",
                "L9_speculative_decode": "rejected (schema drift across chunks => double work)",
                "L10_left_regular_band": "rejected on 5d32c9a as snapshot-breaking (later refined by OrderBand.lean)",
                "L12_static_perfect_hash": "rejected (online keys; #133 reverted)",
            },
        },
        "gate_inputs": {
            "semantic_regressions": 0,
            "primary_gain_pct": round(c0_mid_time_pct, 1),
            "target_call_gain_pct": round(s90_mid_time_pct, 1),
            "best_whole_run_gain_pct": round(min(c0_mid_time_pct, s90_mid_time_pct), 1),
            "deterministic_ir_gain_pct": None,
            "within_noise": False,
            "max_other_workload_regression_pct": round(max(c0_mid_time_pct, s90_mid_time_pct), 1),
            "rss_delta_pct": None,
            "linear_extra_memory": True,  # L8 shredding in the bundle adds +1x input
            "adds_complexity_burden": True,
            "narrow_large_win": False,
            "reverted_or_not_shipped": True,
        },
    }

    return records


def derive_actual_verdict(hist: dict[str, Any]) -> dict[str, Any]:
    """Evaluate frozen `stop_rules.md` Section 2 gates PURELY from historical data.

    Never reads or references `frozen_forecasts.json`.
    """
    g = hist["gate_inputs"]

    # Gate 1: Semantic (0 regressions)
    g1_pass = g["semantic_regressions"] == 0
    g1_reason = "0 regressions" if g1_pass else f"{g['semantic_regressions']} snapshot/keyword-order regressions"

    # Gate 2: Net Gain (>= 10% E2E or >= 15% target call, <= +2% regression, not noise unless Ir <= -5%)
    meets_gain = (g["primary_gain_pct"] <= -10.0) or (
        g["target_call_gain_pct"] is not None and g["target_call_gain_pct"] <= -15.0
    )
    ir_beats_noise = g["deterministic_ir_gain_pct"] is not None and g["deterministic_ir_gain_pct"] <= -5.0
    noise_ok = (not g["within_noise"]) or ir_beats_noise
    reg_ok = g["max_other_workload_regression_pct"] <= 2.0
    g2_pass = meets_gain and noise_ok and reg_ok
    g2_reasons = []
    if not meets_gain:
        g2_reasons.append(f"gain below threshold (primary {g['primary_gain_pct']:+.2f}%, target {g['target_call_gain_pct']:+.2f}%)")
    if not noise_ok:
        g2_reasons.append("within run-to-run noise/spread (no >=5% Ir drop)")
    if not reg_ok:
        g2_reasons.append(f"other-workload regression {g['max_other_workload_regression_pct']:+.2f}% > +2.0%")
    g2_reason = "PASS" if g2_pass else "; ".join(g2_reasons)

    # Gate 3: RSS (<= +5% peak RSS and no +1x retained linear intermediate)
    rss_ok = g["rss_delta_pct"] is None or g["rss_delta_pct"] <= 5.0
    mem_ok = not g["linear_extra_memory"]
    g3_pass = rss_ok and mem_ok
    g3_reasons = []
    if not rss_ok:
        g3_reasons.append(f"peak RSS {g['rss_delta_pct']:+.1f}% > +5.0%")
    if not mem_ok:
        g3_reasons.append("linear +1x retained intermediate (L8)")
    g3_reason = (
        "PASS (not reported)" if (g3_pass and g["rss_delta_pct"] is None)
        else f"PASS ({g['rss_delta_pct']:+.1f}%)" if g3_pass
        else "; ".join(g3_reasons)
    )

    # Gate 4: Complexity (<3% whole-run gain with added state/unsafe/proof burden)
    g4_fail = g["adds_complexity_burden"] and g["best_whole_run_gain_pct"] > -3.0
    g4_pass = not g4_fail
    g4_reason = (
        f"FAIL (best whole-run {g['best_whole_run_gain_pct']:+.2f}% < 3% magnitude with added burden)"
        if g4_fail
        else "PASS"
    )

    all_pass = g1_pass and g2_pass and g3_pass and g4_pass
    if all_pass:
        verdict = "GO"
    elif g["narrow_large_win"] and ((not g1_pass) or (not reg_ok)):
        verdict = "STOP_MAP_HEAVY"
    else:
        verdict = "STOP"

    return {
        "actual_verdict": verdict,
        "gates": {
            "gate1_semantic": {"pass": g1_pass, "reason": g1_reason},
            "gate2_net_gain": {"pass": g2_pass, "reason": g2_reason},
            "gate3_rss": {"pass": g3_pass, "reason": g3_reason},
            "gate4_complexity": {"pass": g4_pass, "reason": g4_reason},
        },
    }


def main() -> int:
    frozen_forecasts = json.loads((COST_MODEL_DIR / "frozen_forecasts.json").read_text(encoding="utf-8"))
    frozen_model = json.loads((COST_MODEL_DIR / "frozen_model.json").read_text(encoding="utf-8"))
    cal_counters = json.loads((COST_MODEL_DIR / "data" / "calibration" / "counters.json").read_text(encoding="utf-8"))
    micros = json.loads((COST_MODEL_DIR / "data" / "calibration" / "micros.json").read_text(encoding="utf-8"))
    ablations = json.loads((COST_MODEL_DIR / "data" / "ablations" / "ablations.json").read_text(encoding="utf-8"))
    lean_pricing = json.loads((COST_MODEL_DIR / "lean_pricing.json").read_text(encoding="utf-8"))

    assert frozen_forecasts.get("model_version") == "2.0.0" and frozen_model.get("version") == "2.0.0"

    recomputed = _recompute_stop_model_metrics(frozen_model, cal_counters)
    historical = parse_historical_records()

    # Live artifact lookups (never hardcoded literals)
    c0_strict_full = cal_counters["cal_wd_c0_claims_strict"]["counters"]
    c0_strict_slice = cal_counters["cal_wd_c0_claims_strict"]["cg_slice_counters"]
    full_tot = c0_strict_full["decode_slot_next_hit"] + c0_strict_full["decode_slot_hash_hit"] + c0_strict_full["decode_slot_miss"]
    slice_tot = c0_strict_slice["decode_slot_next_hit"] + c0_strict_slice["decode_slot_hash_hit"] + c0_strict_slice["decode_slot_miss"]

    m1_c0 = ablations["m1_map_collapse"]["c0_200"]
    m1_pp = ablations["m1_map_collapse"]["pp_30"]
    c0_merge_share_pct = round(m1_c0["stages_orig"]["merge"] / m1_c0["cg_orig_ir"] * 100.0, 2)
    pp_merge_share_pct = round(m1_pp["stages_orig"]["merge"] / m1_pp["cg_orig_ir"] * 100.0, 2)
    c0_col_merge_share_pct = round(m1_c0["stages_collapsed"]["merge"] / m1_c0["cg_collapsed_ir"] * 100.0, 2)

    lp_by_id = {p["id"]: p for p in lean_pricing["pipelines"]}
    lp_ref = lp_by_id["ref_c0_claims_infer_7b97888"]["net_cost"]
    lp_m4 = lp_by_id["lean_orderband_m4_standalone_c0"]["net_cost"]
    lp_m4_deltas = {
        "ir_pct": round(_pct_delta(lp_ref["ir"], lp_m4["ir"]), 2),
        "ns_1t_pct": round(_pct_delta(lp_ref["ns_1t"], lp_m4["ns_1t"]), 2),
        "alloc_bytes_pct": round(_pct_delta(lp_ref["alloc_bytes"], lp_m4["alloc_bytes"]), 2),
    }

    def micro_mb_s(name: str) -> float:
        entry = micros[name]
        return round(entry["bytes"] / _median_user_s(entry) / 1e6, 1)

    # Verification metadata & provenance audit per STOP (based on evaluate_model.py:281-299)
    audit_meta: dict[str, dict[str, Any]] = {
        "STOP-1": {
            "verification_tier": "source_supported_historical",
            "independently_reproduced_on_7b97888": "none",
            "frozen_forecast_provenance": "qualitative_rule_only",
            "counts_toward_clean_model_prediction": False,
            "counts_toward_zero_leakage_model_prediction": False,
            "has_historical_prior_leakage": False,
            "discrepancies_and_caveats": [
                "No quantitative prediction from frozen_model.json at bf2a0b0; STOP label came from qualitative applicability rule (no sorted array searched) and archived -1.46% overlapping-range result.",
                "p1-predicted-slot.diff was not ported or re-run on 7b97888.",
            ],
        },
        "STOP-2": {
            "verification_tier": "model_trace_prior_bound_and_live_counter_check",
            "independently_reproduced_on_7b97888": "structural_premise_only",
            "frozen_forecast_provenance": "unfitted_trace_prior_cpu_plus_hardcoded_rss",
            "counts_toward_clean_model_prediction": False,
            "counts_toward_zero_leakage_model_prediction": False,
            "has_historical_prior_leakage": True,
            "discrepancies_and_caveats": [
                f"model_upper_bound_ir_pct (-1.05%) used unfitted trace_prior weights (decode_slot_next_hit={recomputed['stop2_next_hit_ir']} Ir, decode_slot_hash_hit={recomputed['stop2_hash_hit_ir']} Ir; source={recomputed['stop2_next_hit_source']}), underestimating the gross historical s90 perf ceiling (slots_of 7% + memcmp 4% = 11.0% of the s90 call since leaf functions sum to 78% ≈ 76.7% decode share; ~4.6% of process step CPU before dict-build cost) by ~10.5x.",
                "model_rss_delta_pct=0.5 in frozen_forecasts.json was hardcoded in evaluate_model.py:285, not computed from frozen_model.json.",
                "Live 7b97888 counters confirm the structural premise (next-field slot hits dominate, 0 misses), but neither #133 nor #319 was built or timed on 7b97888.",
            ],
            "live_7b97888_evidence": {
                "c0_claims_strict_cg_slice_200": {
                    "decode_slot_next_hit": c0_strict_slice["decode_slot_next_hit"],
                    "decode_slot_next_hit_pct": round(c0_strict_slice["decode_slot_next_hit"] / slice_tot * 100.0, 1),
                    "decode_slot_hash_hit": c0_strict_slice["decode_slot_hash_hit"],
                    "decode_slot_hash_hit_pct": round(c0_strict_slice["decode_slot_hash_hit"] / slice_tot * 100.0, 1),
                    "decode_slot_miss": c0_strict_slice["decode_slot_miss"],
                },
                "c0_claims_strict_full_10k": {
                    "decode_slot_next_hit": c0_strict_full["decode_slot_next_hit"],
                    "decode_slot_next_hit_pct": round(c0_strict_full["decode_slot_next_hit"] / full_tot * 100.0, 1),
                    "decode_slot_hash_hit": c0_strict_full["decode_slot_hash_hit"],
                    "decode_slot_hash_hit_pct": round(c0_strict_full["decode_slot_hash_hit"] / full_tot * 100.0, 1),
                    "decode_slot_miss": c0_strict_full["decode_slot_miss"],
                },
            },
        },
        "STOP-3": {
            "verification_tier": "source_supported_historical",
            "independently_reproduced_on_7b97888": "none",
            "frozen_forecast_provenance": "qualitative_rule_only",
            "counts_toward_clean_model_prediction": False,
            "counts_toward_zero_leakage_model_prediction": False,
            "has_historical_prior_leakage": False,
            "discrepancies_and_caveats": [
                "No quantitative prediction from frozen_model.json at bf2a0b0; qualitative STOP rule only.",
                "Neither proto_norm_typecheck.py nor proto_list_seq.py was re-run on 7b97888.",
            ],
        },
        "STOP-4": {
            "verification_tier": "model_derived_bound_and_source_supported_historical",
            "independently_reproduced_on_7b97888": "structural_premise_only",
            "frozen_forecast_provenance": "clean_stage_nnls",
            "counts_toward_clean_model_prediction": True,
            "counts_toward_zero_leakage_model_prediction": True,
            "has_historical_prior_leakage": False,
            "discrepancies_and_caveats": [
                f"Historical proto_fold.py ran on pre-interned 5d32c9a builders where 4T CPU actually fell (-18.7% W / -16.4% D) while 4T wall regressed (+2.46% W / +9.68% D) and keyword order changed on labels (4T) and rows200 D (1T).",
                f"Frozen model merge share on interned 7b97888 c0_claims_infer is {recomputed['stop4_merge_share_pct']:.2f}% vs live 7b97888 callgrind merge share {c0_merge_share_pct:.2f}% on c0_200 and {pp_merge_share_pct:.2f}% on pp_30 (dropping to {c0_col_merge_share_pct:.2f}% under M1 collapse).",
                f"Post-freeze Lean OrderBand model (lean_orderband_m4_standalone_c0) predicts {lp_m4_deltas['ir_pct']:+.2f}% Ir, {lp_m4_deltas['ns_1t_pct']:+.2f}% 1T, {lp_m4_deltas['alloc_bytes_pct']:+.2f}% alloc bytes; proto_fold.py itself was not re-executed on 7b97888.",
            ],
            "live_7b97888_evidence": {
                "c0_200_merge_share_pct": c0_merge_share_pct,
                "pp_30_merge_share_pct": pp_merge_share_pct,
                "c0_200_collapsed_merge_share_pct": c0_col_merge_share_pct,
                "post_freeze_lean_orderband_m4_standalone_c0_delta": lp_m4_deltas,
            },
        },
        "STOP-5": {
            "verification_tier": "source_supported_historical",
            "independently_reproduced_on_7b97888": "none",
            "frozen_forecast_provenance": "qualitative_rule_only",
            "counts_toward_clean_model_prediction": False,
            "counts_toward_zero_leakage_model_prediction": False,
            "has_historical_prior_leakage": False,
            "discrepancies_and_caveats": [
                "No quantitative prediction from frozen_model.json at bf2a0b0; qualitative STOP rule only.",
                "key_successors_rejected.diff was not re-run on 7b97888.",
            ],
        },
        "STOP-6": {
            "verification_tier": "model_derived_bound_and_source_supported_historical",
            "independently_reproduced_on_7b97888": "none",
            "frozen_forecast_provenance": "clean_stage_nnls",
            "counts_toward_clean_model_prediction": True,
            "counts_toward_zero_leakage_model_prediction": True,
            "has_historical_prior_leakage": False,
            "discrepancies_and_caveats": [
                f"Cleanly computed from frozen_model.json (row_hash_dedup={recomputed['stop6_row_hash_dedup_ir']} Ir/row => {recomputed['stop6_claims_ir_pct']:.6f}% on c0_claims_infer, {recomputed['stop6_narrow_ir_pct']:.4f}% on cal_syn_narrow_ndjson) without leakage.",
                "Model under-estimates historical narrow -1.79% Ir (because NNLS stage:merge assigns 2.45 Ir/row vs SipHash-1-3 vs FxHashSet delta on small corpora), though both are well below the 3%/10% gate; row_hash_set_not_kept.diff was not re-run on 7b97888.",
            ],
        },
        "STOP-7": {
            "verification_tier": "source_supported_historical",
            "independently_reproduced_on_7b97888": "none",
            "frozen_forecast_provenance": "qualitative_rule_only",
            "counts_toward_clean_model_prediction": False,
            "counts_toward_zero_leakage_model_prediction": False,
            "has_historical_prior_leakage": False,
            "discrepancies_and_caveats": [
                "No quantitative prediction from frozen_model.json at bf2a0b0; qualitative STOP rule only.",
                "number_class_not_kept.diff was not re-run on 7b97888.",
            ],
        },
        "STOP-8": {
            "verification_tier": "model_derived_bound_and_source_supported_historical",
            "independently_reproduced_on_7b97888": "none",
            "frozen_forecast_provenance": "clean_stage_nnls_cpu_plus_leaked_historical_rss",
            "counts_toward_clean_model_prediction": True,
            "counts_toward_zero_leakage_model_prediction": False,
            "has_historical_prior_leakage": True,
            "discrepancies_and_caveats": [
                f"CPU bound ({recomputed['stop8_conform_widen_ir_pct']:.2f}% Ir, from {recomputed['stop8_conform_widen_elem_count']:,} conform_widen_offset_elem * {recomputed['stop8_conform_widen_ir_per_elem']} Ir) IS cleanly derived from frozen_model.json and suffices on its own to reject under Gate 2/4.",
                "LEAKAGE: model_rss_delta_pct=17.0 in frozen_forecasts.json was copied verbatim from the historical #314 measurement (evaluate_model.py:292), NOT predicted by an RSS model.",
                "PR #314 branch (423e900) was not re-run on 7b97888.",
            ],
        },
        "STOP-9": {
            "verification_tier": "source_supported_historical",
            "independently_reproduced_on_7b97888": "none",
            "frozen_forecast_provenance": "hardcoded_historical_prior_leakage",
            "counts_toward_clean_model_prediction": False,
            "counts_toward_zero_leakage_model_prediction": False,
            "has_historical_prior_leakage": True,
            "discrepancies_and_caveats": [
                "LEAKAGE: BOTH model_upper_bound_ir_pct=-3.0 and model_rss_delta_pct=-1.5 in frozen_forecasts.json were hardcoded historical constants (evaluate_model.py:294-295), NOT computed from frozen_model.json.",
                "PR #317 branch was not re-run on 7b97888.",
            ],
        },
        "STOP-10": {
            "verification_tier": "partially_reproduced_live_control_and_source_supported_historical",
            "independently_reproduced_on_7b97888": "partial_micro_control",
            "frozen_forecast_provenance": "qualitative_rule_only",
            "counts_toward_clean_model_prediction": False,
            "counts_toward_zero_leakage_model_prediction": False,
            "has_historical_prior_leakage": False,
            "discrepancies_and_caveats": [
                "No quantitative delta attached at freeze time (bf2a0b0); qualitative STOP rule only.",
                "Live 7b97888 micro-control independently measured simd-json::to_tape (428.8 MB/s c0, 447.1 MB/s s30), slower than live validate_serde_once and archived tape::lex (708-891 MB/s), but standalone tape::lex without a Sink was NOT benchmarked on unmodified 7b97888 (bench_lex is not on master).",
                "Bundle sub-items L8/L9/L10/L12 are source_supported_historical only; note research/genson-lean-foundation@d7e3fc1 OrderBand.lean proves first-seen key order IS a left-regular band (mergeKeys), refining literature.md's L10 note about unification non-idempotence/snapshot order.",
            ],
            "live_7b97888_evidence": {
                "live_7b97888_simd_to_tape": ablations["stop10_simd_vs_tape"],
                "live_7b97888_micro_median_mb_per_s": {
                    "validate_serde_once": micro_mb_s("validate_serde_once"),
                    "simd_tape": micro_mb_s("simd_tape"),
                    "arrow_string_floor": micro_mb_s("arrow_string_floor"),
                    "extract_keyed": micro_mb_s("extract_keyed"),
                    "extract_all": micro_mb_s("extract_all"),
                    "extract_value": micro_mb_s("extract_value"),
                },
                "model_tape_lex_ir_per_byte": recomputed["tape_lex_ir_per_byte"],
                "model_tape_write_tok_ir": recomputed["tape_write_tok_ir"],
            },
        },
    }

    stops_out: list[dict[str, Any]] = []
    for f in frozen_forecasts["known_losers_forecasts"]:
        sid = f["id"]
        hist = historical[sid]
        derived = derive_actual_verdict(hist)
        meta = audit_meta[sid]

        label_matches = derived["actual_verdict"] == f["predicted_verdict"]

        frozen_pred_fields = {
            k: f[k]
            for k in (
                "predicted_verdict",
                "verdict_rule",
                "model_upper_bound_ir_pct",
                "model_rss_delta_pct",
                "model_claims_merge_share_pct",
                "model_narrow_win",
            )
            if k in f
        }

        rec: dict[str, Any] = {
            "id": sid,
            "name": f["name"],
            "archived_ref": f["archived_ref"],
            "archived_sources": hist["sources"],
            "historical_raw_metrics": hist["raw_metrics"],
            "independent_gate_evaluation": derived["gates"],
            "derived_actual_verdict": derived["actual_verdict"],
            "frozen_forecast": frozen_pred_fields,
            "label_matches_independent_historical_verdict": label_matches,
            "verification_tier": meta["verification_tier"],
            "independently_reproduced_on_7b97888": meta["independently_reproduced_on_7b97888"],
            "frozen_forecast_provenance": meta["frozen_forecast_provenance"],
            "counts_toward_clean_model_prediction": meta["counts_toward_clean_model_prediction"],
            "counts_toward_zero_leakage_model_prediction": meta["counts_toward_zero_leakage_model_prediction"],
            "has_historical_prior_leakage": meta["has_historical_prior_leakage"],
            "discrepancies_and_caveats": meta["discrepancies_and_caveats"],
        }
        if "live_7b97888_evidence" in meta:
            rec["live_7b97888_evidence"] = meta["live_7b97888_evidence"]
        stops_out.append(rec)

    # Compute every summary count strictly from `stops_out`
    total = len(stops_out)
    label_match_count = sum(1 for s in stops_out if s["label_matches_independent_historical_verdict"])
    full_repro_count = sum(1 for s in stops_out if s["independently_reproduced_on_7b97888"] == "full_patch")
    partial_micro_count = sum(1 for s in stops_out if s["independently_reproduced_on_7b97888"] == "partial_micro_control")
    structural_check_count = sum(1 for s in stops_out if s["independently_reproduced_on_7b97888"] == "structural_premise_only")
    clean_zero_leakage_count = sum(1 for s in stops_out if s["counts_toward_zero_leakage_model_prediction"])
    clean_quant_count = sum(1 for s in stops_out if s["counts_toward_clean_model_prediction"])
    trace_prior_count = sum(1 for s in stops_out if s["frozen_forecast_provenance"] == "unfitted_trace_prior_cpu_plus_hardcoded_rss")
    source_only_freeze_count = sum(
        1 for s in stops_out
        if not s["counts_toward_clean_model_prediction"]
        and s["frozen_forecast_provenance"] != "unfitted_trace_prior_cpu_plus_hardcoded_rss"
    )
    leakage_count = sum(1 for s in stops_out if s["has_historical_prior_leakage"])
    gate_pass = clean_quant_count >= 8

    tier_counts: dict[str, int] = {}
    for s in stops_out:
        t = s["verification_tier"]
        tier_counts[t] = tier_counts.get(t, 0) + 1

    output = {
        "version": "2.1.0",
        "correction_note": (
            "Replaces Checkpoint 4 (7be8f34) circular receipt where actual_verdict copied "
            "predicted_verdict and model_matches_outcome was hardcoded True. Derived verdicts "
            "are now evaluated independently from raw pinned historical records against "
            "stop_rules.md Section 2 gates. Frozen Checkpoint 3 artifacts (bf2a0b0) are "
            "preserved unchanged."
        ),
        "frozen_model_ref": FROZEN_COMMIT,
        "baseline_commit": BASELINE_COMMIT,
        "archaeology_commit": ARCHAEOLOGY_COMMIT,
        "verification_script": "docs/journal/2026-12-26-cost-model/scripts/verify_known_losers.py",
        "summary": {
            "total_stops": total,
            "label_matches_independent_historical_verdict": label_match_count,
            "label_discrepancies": total - label_match_count,
            "independently_reproduced_full_patch_controls": full_repro_count,
            "partially_reproduced_live_micro_controls": partial_micro_count,
            "live_structural_premise_or_ablation_checks": structural_check_count,
            "clean_frozen_model_zero_leakage_predictions": clean_zero_leakage_count,
            "clean_frozen_model_quantitative_predictions": clean_quant_count,
            "trace_prior_unfitted_quantitative_bounds": trace_prior_count,
            "source_supported_historical_only_at_freeze": source_only_freeze_count,
            "frozen_predictions_with_historical_prior_leakage": leakage_count,
            "verification_tier_counts": tier_counts,
            "gate_8_of_10_independent_model_predictive_pass": gate_pass,
            "gate_8_of_10_status": "PASS" if gate_pass else "NOT_ESTABLISHED_BY_FROZEN_MODEL",
            "gate_8_of_10_explanation": (
                f"Label agreement between frozen verdicts and independently derived historical-source "
                f"verdicts is {label_match_count}/{total}, but clean frozen-model quantitative "
                f"predictions cover only {clean_quant_count}/{total} STOPs "
                f"({clean_zero_leakage_count}/{total} zero-leakage: STOP-4, STOP-6; "
                f"+ STOP-8 CPU bound whose RSS field leaked historical +17.0%), "
                f"plus {trace_prior_count}/{total} unfitted trace_prior bound (STOP-2). "
                f"Live full-patch reproductions on 7b97888: {full_repro_count}/{total} "
                f"(+{partial_micro_count}/{total} partial micro-control: STOP-10 simd_tape; "
                f"+{structural_check_count}/{total} structural premise checks: STOP-2, STOP-4). "
                f"Therefore the stop_rules.md >=8/10 independent model-predictive gate is NOT "
                f"established by frozen_model.json alone."
            ),
        },
        "recomputed_frozen_model_metrics": recomputed,
        "stops": stops_out,
    }

    OUT_PATH.write_text(json.dumps(output, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")

    # Print concise audit table
    print(f"Wrote {OUT_PATH.relative_to(REPO_ROOT)}")
    print(f"Label matches independent historical verdict: {label_match_count}/{total}")
    print(f"Clean frozen-model quantitative predictions: {clean_quant_count}/{total} (zero-leakage: {clean_zero_leakage_count}/{total})")
    print(f"Unfitted trace_prior bounds: {trace_prior_count}/{total} | Historical-only at freeze: {source_only_freeze_count}/{total} | Leakage flagged: {leakage_count}/{total}")
    print(f"Live 7b97888 full-patch reproductions: {full_repro_count}/{total} | Partial micro-controls: {partial_micro_count}/{total} | Structural checks: {structural_check_count}/{total}")
    print(f">=8/10 independent model-predictive gate: {output['summary']['gate_8_of_10_status']}")
    print()
    for s in stops_out:
        g_flags = "".join(
            f"G{i}:{'P' if s['independent_gate_evaluation'][k]['pass'] else 'F'} "
            for i, k in enumerate(("gate1_semantic", "gate2_net_gain", "gate3_rss", "gate4_complexity"), 1)
        ).strip()
        leak = " [LEAK]" if s["has_historical_prior_leakage"] else ""
        print(
            f"{s['id']:7s} | derived={s['derived_actual_verdict']:14s} | "
            f"frozen={s['frozen_forecast']['predicted_verdict']:14s} | "
            f"match={str(s['label_matches_independent_historical_verdict']):5s} | "
            f"{g_flags} | prov={s['frozen_forecast_provenance']}{leak}"
        )
    return 0


if __name__ == "__main__":
    sys.exit(main())
