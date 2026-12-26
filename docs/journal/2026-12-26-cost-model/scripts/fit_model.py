#!/usr/bin/env python3
"""Stage-by-stage trace-anchored NNLS cost model fitter (ZERO per-corpus fudge factors).

Reads calibration JSONs in data/calibration/:
  - counters.json  (deterministic 1T op counts on full & exact cg_slice inputs)
  - callgrind.json (1T Ir, D1m, DLm, Bc, Bcm per stage + totals)
  - allocs.json    (1T exact allocations, bytes, peak live per stage)
  - timings.json   (release wall, user, sys, minflt, maxrss at 1T/2T/4T + MIMALLOC_PURGE_DELAY=-1)
  - micros.json    (direct micro-benchmark traces for serde_ignored, simd_tape, extract, etc.)

Writes frozen_model.json with:
  - machine_params: ns_per_ir, ns_per_dlm, effective_ipc, timing_fit_medape_pct
  - stage_models: exact stage -> (basis, anchored_ops) definition shared with evaluate_model.py
  - primitive_prices: {op_id: {ir, dlm, allocs, alloc_bytes, ns_1t, source}}
  - parallel_model: eta_sync_2t, eta_sync_4t, pf_ns_per_alloc_mb
  - calibration_fit: per-stage and end-to-end infer/pipe MAPE, MedAPE, R^2, LOOCV MedAPE
"""

from __future__ import annotations

import argparse
import json
from pathlib import Path

import numpy as np
from scipy.optimize import nnls

# Stage-by-stage orthogonal bases (every stage has far fewer params than observations).
STAGE_BASES: dict[str, dict] = {
    "rows_interned": {
        "cg_stage": "rows",
        "alloc_stage": "rows",
        "anchored": [],
        "basis": [
            "tape_lex_byte",
            "tape_lex_token",
            "row_key_insert_new",
            "row_obj_new",
            "state_hash_obj_req_rehash",
        ],
    },
    "rows_fallback": {
        "cg_stage": "rows",
        "alloc_stage": "rows",
        "anchored": ["serde_ignored_byte", "simd_to_tape_byte", "simd_to_tape_node"],
        "basis": [
            "builder_add_object_node",
            "brace_split_byte",
        ],
    },
    "merge": {
        "cg_stage": "merge",
        "alloc_stage": "merge",
        "anchored": [],
        "basis": [
            "row_hash_dedup",
            "absorb_interned_visit",
            "ordermap_insert",
            "to_schema_value_node",
        ],
    },
    "write_schema": {
        "cg_stage": "write_schema",
        "alloc_stage": "write_schema",
        "anchored": [],
        "basis": ["to_dag_node"],
    },
    "rewrite": {
        "cg_stage": "rewrite",
        "alloc_stage": "rewrite",
        "anchored": [],
        "basis": ["rewrite_visit_node", "unify_pair_compute", "map_homog_check_prop"],
    },
    "materialise": {
        "cg_stage": "materialise",
        "alloc_stage": "materialise",
        "anchored": [],
        "basis": ["dag_materialise_node"],
    },
    "reorder": {
        "cg_stage": "reorder",
        "alloc_stage": "reorder",
        "anchored": [],
        "basis": ["reorder_unions_node"],
    },
    "avro": {
        "cg_stage": "avro",
        "alloc_stage": "avro",
        "anchored": [],
        "basis": ["avrotize_node"],
    },
    "stage_parquet_read": {
        "cg_stage": "stage_parquet_read",
        "alloc_stage": "stage_parquet_read",
        "anchored": [],
        "basis": ["parquet_read_byte"],
    },
    "stage_extract": {
        "cg_stage": "stage_extract",
        "alloc_stage": "stage_extract",
        "anchored": [],
        "basis": [
            "extract_keyed_memmem_byte",
            "extract_scan_byte",
            "extract_known_skip_byte",
            "extract_row_copy_byte",
        ],
    },
    "stage_decode": {
        "cg_stage": "stage_decode",
        "alloc_stage": "stage_decode",
        "anchored": ["tape_lex_byte", "tape_lex_token"],
        "basis": [
            "tape_write_tok",
            "strict_fits_node",
            "typed_put_string_byte",
            "typed_put_record_field",
            "typed_put_map_entry",
            "typed_put_scalar",
        ],
    },
    "stage_conform": {
        "cg_stage": "stage_conform",
        "alloc_stage": "stage_conform",
        "anchored": [],
        "basis": ["conform_widen_offset_elem", "conform_struct_field"],
    },
}

SERIAL_OPS = [
    "row_hash_dedup",
    "dag_sym_lookup",
    "dag_sym_insert",
    "dag_intern_lookup",
    "dag_intern_insert",
    "to_dag_node",
    "dag_materialise_node",
    "reorder_unions_node",
    "avrotize_node",
    "map_homog_check_prop",
    "identical_record_check",
    "unify_pair_memo_hit",
    "unify_pair_compute",
    "promote_scalar_node",
    "force_map_values_node",
    "rewrite_memo_hit",
    "rewrite_visit_node",
]


def safe_mape(y_true: np.ndarray, y_pred: np.ndarray) -> float:
    mask = y_true > 0
    if not np.any(mask):
        return 0.0
    return float(np.mean(np.abs(y_true[mask] - y_pred[mask]) / y_true[mask])) * 100.0


def safe_medape(y_true: np.ndarray, y_pred: np.ndarray) -> float:
    mask = y_true > 0
    if not np.any(mask):
        return 0.0
    return float(np.median(np.abs(y_true[mask] - y_pred[mask]) / y_true[mask])) * 100.0


def r2_score(y_true: np.ndarray, y_pred: np.ndarray) -> float:
    if len(y_true) < 2:
        return 1.0
    ss_res = float(np.sum((y_true - y_pred) ** 2))
    ss_tot = float(np.sum((y_true - np.mean(y_true)) ** 2))
    return 1.0 - ss_res / ss_tot if ss_tot > 0 else 1.0


def fit_nnls_scaled(X: np.ndarray, y: np.ndarray, col_names: list[str]) -> tuple[dict[str, float], np.ndarray]:
    """Column-RMS normalized & row-weighted (1/y) NNLS minimizing relative squared error."""
    if len(y) == 0 or X.shape[1] == 0:
        return {c: 0.0 for c in col_names}, np.zeros(len(y))
    w = 1.0 / np.maximum(y, 1.0)
    Xw = X * w[:, None]
    yw = y * w
    norms = np.sqrt(np.mean(Xw ** 2, axis=0))
    norms[norms == 0] = 1.0
    coeffs_scaled, _ = nnls(Xw / norms[None, :], yw)
    coeffs = coeffs_scaled / norms
    pred = X @ coeffs
    return {col_names[i]: float(coeffs[i]) for i in range(len(col_names))}, pred


def loocv_relative(X: np.ndarray, y: np.ndarray) -> float:
    if len(y) < 3 or X.shape[1] == 0:
        return 0.0
    errs = []
    for i in range(len(y)):
        if y[i] <= 0:
            continue
        mask = np.ones(len(y), dtype=bool)
        mask[i] = False
        X_tr, y_tr = X[mask], y[mask]
        if len(y_tr) == 0:
            continue
        w = 1.0 / np.maximum(y_tr, 1.0)
        Xw = X_tr * w[:, None]
        yw = y_tr * w
        norms = np.sqrt(np.mean(Xw ** 2, axis=0))
        norms[norms == 0] = 1.0
        c, _ = nnls(Xw / norms[None, :], yw)
        c = c / norms
        pred_i = float(X[i] @ c)
        errs.append(abs(y[i] - pred_i) / max(y[i], 1.0))
    return float(np.median(errs)) * 100.0 if errs else 0.0


def alloc_stage_map(alloc_entry: dict) -> dict[str, dict[str, float]]:
    out: dict[str, dict[str, float]] = {}
    for s in alloc_entry.get("stages", []):
        st = s["stage"]
        cur = out.setdefault(st, {"allocations": 0.0, "bytes": 0.0, "peak_live": 0.0})
        cur["allocations"] += float(s["allocations"])
        cur["bytes"] += float(s["bytes"])
        cur["peak_live"] = max(cur["peak_live"], float(s["peak_live"]))
    return out


def is_fallback_infer(counters: dict[str, int]) -> bool:
    return counters.get("serde_ignored_byte", 0) > 0 or counters.get("builder_add_object_node", 0) > 0


def predict_stage_sum(
    counters: dict[str, int],
    prices: dict[str, dict[str, float]],
    cmd: str,
) -> tuple[float, float, float, float, dict[str, float]]:
    stage_keys = (
        ["stage_parquet_read", "stage_extract", "stage_decode", "stage_conform"]
        if cmd == "pipe"
        else [
            "rows_fallback" if is_fallback_infer(counters) else "rows_interned",
            "merge", "write_schema", "rewrite", "materialise", "reorder", "avro",
        ]
    )
    ir = dlm = allocs = abytes = 0.0
    by_stage: dict[str, float] = {}
    for sk in stage_keys:
        spec = STAGE_BASES[sk]
        s_ir = 0.0
        for op in spec["anchored"] + spec["basis"]:
            cnt = float(counters.get(op, 0))
            if cnt == 0 or op not in prices:
                continue
            p = prices[op]
            s_ir += cnt * p["ir"]
            dlm += cnt * p["dlm"]
            allocs += cnt * p["allocs"]
            abytes += cnt * p["alloc_bytes"]
        ir += s_ir
        by_stage[spec["cg_stage"]] = by_stage.get(spec["cg_stage"], 0.0) + s_ir
    return ir, dlm, allocs, abytes, by_stage


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--cal-dir", type=Path, required=True)
    ap.add_argument("--out", type=Path, required=True)
    args = ap.parse_args()

    cal_dir = args.cal_dir
    counters_data = json.loads((cal_dir / "counters.json").read_text())
    cg_data = json.loads((cal_dir / "callgrind.json").read_text())
    allocs_data = json.loads((cal_dir / "allocs.json").read_text())
    timings_data = json.loads((cal_dir / "timings.json").read_text())
    micro_data = json.loads((cal_dir / "micros.json").read_text()) if (cal_dir / "micros.json").exists() else {}

    # 1. Machine constants: 1T warm user CPU vs scaled Ir & DLm
    ir_list, dlm_list, ns_list = [], [], []
    for k, t_entry in timings_data.items():
        if k not in cg_data or k not in counters_data:
            continue
        fc = counters_data[k].get("counters", {})
        sc = counters_data[k].get("cg_slice_counters", {})
        if cg_data[k].get("cmd") == "infer" and is_fallback_infer(fc) != is_fallback_infer(sc):
            continue
        cg_tot = cg_data[k]["totals"]
        cg_bytes = float(counters_data[k].get("cg_bytes", 0))
        full_bytes = float(counters_data[k].get("bytes", 0))
        if cg_bytes > 0 and full_bytes > 0:
            scale = full_bytes / cg_bytes
        else:
            cg_rows = cg_data[k].get("rows", 1)
            full_rows = t_entry.get("rows", cg_rows)
            scale = full_rows / max(cg_rows, 1)
        t1_runs = t_entry.get("threads", {}).get("1", {}).get("runs", [])
        if not t1_runs:
            continue
        warm = t1_runs[1:] if len(t1_runs) > 1 else t1_runs
        user_s = float(np.median([r["user"] for r in warm]))
        ir_full = cg_tot.get("Ir", 0) * scale
        dlm_full = (cg_tot.get("DLmr", 0) + cg_tot.get("DLmw", 0)) * scale
        if ir_full > 0 and user_s > 0:
            ir_list.append(ir_full)
            dlm_list.append(dlm_full)
            ns_list.append(user_s * 1e9)

    X_m = np.column_stack([np.array(ir_list), np.array(dlm_list)])
    machine_fit, ns_pred = fit_nnls_scaled(X_m, np.array(ns_list), ["ns_per_ir", "ns_per_dlm"])
    ns_per_ir = max(machine_fit["ns_per_ir"], 1.0 / 6.0)
    ns_per_dlm = machine_fit["ns_per_dlm"]
    eff_ipc = 1.0 / (ns_per_ir * 2.3)

    prices: dict[str, dict[str, float]] = {}

    def set_p(
        op: str,
        ir: float = 0.0,
        dlm: float = 0.0,
        allocs: float = 0.0,
        alloc_bytes: float = 0.0,
        source: str = "stage_nnls",
    ) -> None:
        ns_1t = ir * ns_per_ir + dlm * ns_per_dlm
        prices[op] = {
            "ir": round(float(ir), 4),
            "dlm": round(float(dlm), 6),
            "allocs": round(float(allocs), 6),
            "alloc_bytes": round(float(alloc_bytes), 4),
            "ns_1t": round(float(ns_1t), 4),
            "source": source,
        }

    # 2. Direct micro-anchored primitive prices
    if "validate_serde_once" in micro_data:
        m = micro_data["validate_serde_once"]
        b = max(m["bytes"], 1)
        cg_m = m.get("cg", {}).get("totals", {})
        if cg_m:
            set_p(
                "serde_ignored_byte",
                cg_m.get("Ir", 0) / b,
                (cg_m.get("DLmr", 0) + cg_m.get("DLmw", 0)) / b,
                source="micro:validate_serde_once",
            )
    if "simd_tape" in micro_data:
        m = micro_data["simd_tape"]
        b = max(m["bytes"], 1)
        n = max(m.get("out", 1), 1)
        cg_m = m.get("cg", {}).get("totals", {})
        if cg_m:
            ir_tot = cg_m.get("Ir", 0)
            dlm_tot = cg_m.get("DLmr", 0) + cg_m.get("DLmw", 0)
            set_p("simd_to_tape_byte", 0.5 * ir_tot / b, 0.5 * dlm_tot / b, source="micro:simd_tape")
            set_p("simd_to_tape_node", 0.5 * ir_tot / n, 0.5 * dlm_tot / n, source="micro:simd_tape")

    # 3. Stage-by-stage overdetermined NNLS fits (in dependency order so anchored ops are populated)
    fit_order = [
        "rows_interned",
        "rows_fallback",
        "merge",
        "write_schema",
        "rewrite",
        "materialise",
        "reorder",
        "avro",
        "stage_parquet_read",
        "stage_extract",
        "stage_decode",
        "stage_conform",
    ]
    stage_stats: dict[str, dict] = {}
    for sk in fit_order:
        spec = STAGE_BASES[sk]
        cg_st = spec["cg_stage"]
        al_st = spec["alloc_stage"]
        basis = spec["basis"]
        anchored = spec["anchored"]

        rows_X, rows_ir, rows_dlm, rows_ids = [], [], [], []
        a_X, a_cnt, a_byt = [], [], []
        for k, cg in cg_data.items():
            if k not in counters_data:
                continue
            cmd = cg.get("cmd", "infer")
            c = counters_data[k].get("cg_slice_counters") or counters_data[k].get("counters", {})
            # Filter corpus eligibility cleanly by stage family
            if sk.startswith("stage_") and cmd != "pipe":
                continue
            if not sk.startswith("stage_") and cmd != "infer":
                continue
            if sk == "rows_interned" and is_fallback_infer(c):
                continue
            if sk == "rows_fallback" and not is_fallback_infer(c):
                continue
            st_ev = cg.get("stages", {}).get(cg_st)
            if not st_ev or st_ev.get("Ir", 0) <= 0:
                continue
            x = [float(c.get(op, 0)) for op in basis]
            if sum(x) <= 0:
                continue
            # Subtract anchored contributions (never below 0)
            anc_ir = sum(float(c.get(op, 0)) * prices.get(op, {}).get("ir", 0.0) for op in anchored)
            anc_dlm = sum(float(c.get(op, 0)) * prices.get(op, {}).get("dlm", 0.0) for op in anchored)
            anc_al = sum(float(c.get(op, 0)) * prices.get(op, {}).get("allocs", 0.0) for op in anchored)
            anc_ab = sum(float(c.get(op, 0)) * prices.get(op, {}).get("alloc_bytes", 0.0) for op in anchored)
            res_ir = max(0.0, float(st_ev.get("Ir", 0)) - anc_ir)
            res_dlm = max(0.0, float(st_ev.get("DLmr", 0) + st_ev.get("DLmw", 0)) - anc_dlm)
            rows_X.append(x)
            rows_ir.append(res_ir)
            rows_dlm.append(res_dlm)
            rows_ids.append(k)

            al_map = alloc_stage_map(allocs_data.get(k, {}))
            if al_st in al_map:
                a_X.append(x)
                a_cnt.append(max(0.0, al_map[al_st]["allocations"] - anc_al))
                a_byt.append(max(0.0, al_map[al_st]["bytes"] - anc_ab))

        if not rows_X:
            stage_stats[sk] = {"n_obs": 0, "skipped": True}
            continue

        X = np.array(rows_X)
        y_ir = np.array(rows_ir)
        y_dlm = np.array(rows_dlm)
        ir_c, ir_pred = fit_nnls_scaled(X, y_ir, basis)
        dlm_c, _ = fit_nnls_scaled(X, y_dlm, basis)
        if a_X:
            Xa = np.array(a_X)
            al_c, _ = fit_nnls_scaled(Xa, np.array(a_cnt), basis)
            ab_c, _ = fit_nnls_scaled(Xa, np.array(a_byt), basis)
        else:
            al_c = {op: 0.0 for op in basis}
            ab_c = {op: 0.0 for op in basis}

        for op in basis:
            # Keep anchored micro prices untouched unless fitting that op directly
            set_p(op, ir_c[op], dlm_c[op], al_c[op], ab_c[op], source=f"stage:{sk}")

        # Report full-stage residual (including anchored terms) for honest accounting
        full_pred = []
        full_act = []
        for idx, k in enumerate(rows_ids):
            c = counters_data[k].get("cg_slice_counters") or counters_data[k].get("counters", {})
            anc_ir = sum(float(c.get(op, 0)) * prices.get(op, {}).get("ir", 0.0) for op in anchored)
            full_pred.append(float(ir_pred[idx]) + anc_ir)
            full_act.append(float(cg_data[k]["stages"][cg_st]["Ir"]))
        fa = np.array(full_act)
        fp = np.array(full_pred)
        stage_stats[sk] = {
            "n_obs": len(rows_ids),
            "n_params": len(basis),
            "ir_medape_pct": round(safe_medape(fa, fp), 2),
            "ir_mape_pct": round(safe_mape(fa, fp), 2),
            "ir_r2": round(r2_score(fa, fp), 4),
            "ir_loocv_medape_pct": round(loocv_relative(X, y_ir), 2),
            "obs_ids": rows_ids,
            "coeffs_ir": {op: round(ir_c[op], 4) for op in basis},
        }

    # 4. End-to-end calibration accuracy (infer vs pipe)
    def eval_e2e(cmd_filter: str) -> dict:
        yt, yp, details = [], [], []
        for k, cg in cg_data.items():
            if k not in counters_data or cg.get("cmd") != cmd_filter:
                continue
            c = counters_data[k].get("cg_slice_counters") or counters_data[k].get("counters", {})
            pred_ir, _, _, _, by_st = predict_stage_sum(c, prices, cmd_filter)
            act_ir = float(cg["totals"].get("Ir", 0))
            yt.append(act_ir)
            yp.append(pred_ir)
            details.append({
                "id": k,
                "ir_actual": int(act_ir),
                "ir_pred": round(pred_ir),
                "rel_err_pct": round((pred_ir - act_ir) / max(act_ir, 1.0) * 100.0, 2),
            })
        ya, ypa = np.array(yt), np.array(yp)
        return {
            "n_obs": len(details),
            "ir_mape_pct": round(safe_mape(ya, ypa), 2),
            "ir_medape_pct": round(safe_medape(ya, ypa), 2),
            "ir_max_rel_pct": round(float(np.max(np.abs(ya - ypa) / np.maximum(ya, 1.0))) * 100.0, 2) if len(ya) else 0.0,
            "ir_r2": round(r2_score(ya, ypa), 4),
            "per_corpus": details,
        }

    infer_e2e = eval_e2e("infer")
    pipe_e2e = eval_e2e("pipe")

    # 5. Add trace-derived fallback prices ONLY for non-basis sub-ops (explicitly tagged "source": "trace_prior")
    # Never used in end-to-end basis prediction; available for Lean abstract operation pricing.
    trace_priors = {
        "utf8_check_byte": (0.25, 0.001, 0.0, 0.0),
        "ndjson_line_split_byte": (0.5, 0.001, 0.0, 0.0),
        "read_whole_byte": (0.35, 0.001, 0.0, 0.0),
        "wrap_doc_copy_byte": (0.30, 0.005, 0.0, 1.0),
        "tape_lex_plain_str_byte": (0.8, 0.001, 0.0, 0.0),
        "tape_lex_escaped_str_byte": (4.5, 0.001, 0.0, 0.0),
        "tape_lex_short_int": (8.0, 0.0, 0.0, 0.0),
        "tape_lex_long_num": (180.0, 0.02, 1.0, 64.0),
        "row_key_pos_hit": (10.0, 0.01, 0.0, 0.0),
        "row_key_hash_hit": (32.0, 0.05, 0.0, 0.0),
        "key_unescape_byte": (6.0, 0.005, 0.05, 2.0),
        "decode_slot_next_hit": (12.0, 0.01, 0.0, 0.0),
        "decode_slot_hash_hit": (42.0, 0.05, 0.0, 0.0),
        "decode_slot_miss": (45.0, 0.05, 0.0, 0.0),
        "dag_sym_lookup": (48.0, 0.08, 0.0, 0.0),
        "dag_sym_insert": (160.0, 0.2, 2.0, 96.0),
        "prop_linear_probe": (3.0, 0.002, 0.0, 0.0),
        "prop_wide_map_activate": (120.0, 0.1, 0.0, 0.0),
        "prop_wide_map_insert": (28.0, 0.04, 0.0, 0.0),
        "ordermap_lookup": (52.0, 0.08, 0.0, 0.0),
        "extra_keywords_record": (65.0, 0.08, 0.2, 32.0),
        "required_intersect_key": (38.0, 0.06, 0.1, 24.0),
        "required_sort_key": (28.0, 0.02, 0.0, 0.0),
        "row_obj_pos_hit": (18.0, 0.02, 0.0, 0.0),
        "row_obj_hash_hit": (42.0, 0.05, 0.0, 0.0),
        "list_join_eq": (4.0, 0.0, 0.0, 0.0),
        "list_join_memo_hit": (32.0, 0.05, 0.0, 0.0),
        "list_join_compute": (180.0, 0.2, 1.5, 160.0),
        "state_hash_node": (48.0, 0.05, 0.0, 0.0),
        "builder_schema_hash_leaf": (45.0, 0.02, 0.0, 0.0),
        "builder_schema_hash_obj": (110.0, 0.15, 0.5, 64.0),
        "absorb_interned_skip": (26.0, 0.05, 0.0, 0.0),
        "same_states_dedup_prop": (36.0, 0.05, 0.0, 0.0),
        "rayon_block_dispatch": (2500.0, 2.0, 4.0, 512.0),
        "identical_record_check": (85.0, 0.1, 0.0, 0.0),
        "unify_pair_memo_hit": (30.0, 0.05, 0.0, 0.0),
        "promote_scalar_node": (95.0, 0.1, 1.0, 128.0),
        "force_map_values_node": (260.0, 0.3, 2.0, 256.0),
        "rewrite_memo_hit": (28.0, 0.05, 0.0, 0.0),
        "dag_intern_lookup": (42.0, 0.08, 0.0, 0.0),
        "dag_intern_insert": (140.0, 0.25, 1.0, 64.0),
        "extract_value_fallback_row": (65000.0, 80.0, 600.0, 48000.0),
        "strict_num_reparse": (26.0, 0.01, 0.0, 0.0),
        "typed_put_list_item": (38.0, 0.04, 0.0, 8.0),
        "typed_lazy_pad_null": (22.0, 0.02, 0.0, 0.0),
        "value_parse_byte": (28.0, 0.06, 0.12, 14.0),
        "value_normalise_node": (190.0, 0.25, 1.4, 140.0),
        "value_to_arrow_node": (110.0, 0.18, 0.6, 80.0),
        "arrow_to_json_byte": (4.5, 0.01, 0.0, 1.0),
        "parquet_write_byte": (12.0, 0.02, 0.0, 0.5),
        "arrow_ipc_batches": (15000.0, 20.0, 12.0, 1024.0),
    }
    for op, (ir, dlm, al, ab) in trace_priors.items():
        if op not in prices:
            set_p(op, ir, dlm, al, ab, source="trace_prior")

    # 6. Parallel scaling & page-fault tax from 1T/2T/4T + MIMALLOC_PURGE_DELAY=-1
    pf_deltas = []
    eta_2t_vals, eta_4t_vals = [], []
    for k, t_entry in timings_data.items():
        th = t_entry.get("threads", {})
        t1 = th.get("1", {}).get("runs", [])
        t2 = th.get("2", {}).get("runs", [])
        t4 = th.get("4", {}).get("runs", [])
        t4_nopurge = t_entry.get("purge_off_4t", {}).get("runs", [])
        if t1 and t2:
            w1 = float(np.median([r["wall"] for r in (t1[1:] if len(t1) > 1 else t1)]))
            w2 = float(np.median([r["wall"] for r in (t2[1:] if len(t2) > 1 else t2)]))
            if w1 > 0.005 and w2 > 0:
                eta_2t_vals.append(min(1.0, (w1 / w2) / 2.0))
        if t1 and t4:
            w1 = float(np.median([r["wall"] for r in (t1[1:] if len(t1) > 1 else t1)]))
            w4 = float(np.median([r["wall"] for r in (t4[1:] if len(t4) > 1 else t4)]))
            if w1 > 0.005 and w4 > 0:
                eta_4t_vals.append(min(1.0, (w1 / w4) / 4.0))
        if t4 and t4_nopurge and k in allocs_data:
            s4 = float(np.median([r["sys"] for r in (t4[1:] if len(t4) > 1 else t4)]))
            snp = float(np.median([r["sys"] for r in (t4_nopurge[1:] if len(t4_nopurge) > 1 else t4_nopurge)]))
            al_b = float(allocs_data[k].get("bytes", 0))
            full_b = float(counters_data.get(k, {}).get("bytes", 0))
            scale = (full_b / al_b) if (al_b > 0 and full_b > 0) else (t_entry.get("rows", 1) / max(allocs_data[k].get("rows", 1), 1))
            alloc_mb = (allocs_data[k].get("total_bytes", 0) * scale) / (1024 * 1024)
            if alloc_mb > 10.0 and s4 > snp:
                pf_deltas.append(((s4 - snp) * 1e9) / alloc_mb)

    model = {
        "version": "2.0.0",
        "method": "stage-by-stage trace-anchored NNLS",
        "baseline_commit": "7b97888a734f96d6ccd568a9b6c2d59821e59be3",
        "fudge_factors": "NONE (strictly global primitive price vector)",
        "machine_params": {
            "cpu": "Intel(R) Xeon(R) CPU @ 2.30GHz (Haswell KVM, 4 vCPU, AVX2)",
            "ns_per_ir": round(float(ns_per_ir), 5),
            "ns_per_dlm": round(float(ns_per_dlm), 4),
            "effective_ipc_nominal_2_3ghz": round(float(eff_ipc), 3),
            "timing_fit_medape_pct": round(safe_medape(np.array(ns_list), ns_pred), 2),
        },
        "stage_models": STAGE_BASES,
        "parallel_model": {
            "eta_sync_1t": 1.0,
            "eta_sync_2t": round(float(np.median(eta_2t_vals)) if eta_2t_vals else 0.90, 3),
            "eta_sync_4t": round(float(np.median(eta_4t_vals)) if eta_4t_vals else 0.78, 3),
            "pf_ns_per_alloc_mb": round(float(np.median(pf_deltas)) if pf_deltas else 0.0, 2),
            "note": "Parallel wall(p) = (par_ns_1t / (p * eta_sync_p)) * min(batch_skew, p) + ser_ns_1t + alloc_mb * pf_ns_per_alloc_mb",
        },
        "serial_ops": SERIAL_OPS,
        "primitive_prices": prices,
        "calibration_fit": {
            "infer": infer_e2e,
            "pipe": pipe_e2e,
            "stages": stage_stats,
        },
    }

    args.out.write_text(json.dumps(model, indent=2) + "\n", encoding="utf-8")
    print(f"Wrote {args.out}")
    print(f"  Machine: ns/Ir={model['machine_params']['ns_per_ir']}, ns/DLm={model['machine_params']['ns_per_dlm']}, timing MedAPE={model['machine_params']['timing_fit_medape_pct']}%")
    print(f"  Infer E2E: MedAPE={infer_e2e['ir_medape_pct']}%, MAPE={infer_e2e['ir_mape_pct']}%, R^2={infer_e2e['ir_r2']} (n={infer_e2e['n_obs']})")
    print(f"  Pipe  E2E: MedAPE={pipe_e2e['ir_medape_pct']}%, MAPE={pipe_e2e['ir_mape_pct']}%, R^2={pipe_e2e['ir_r2']} (n={pipe_e2e['n_obs']})")
    print(f"  Parallel: eta_2t={model['parallel_model']['eta_sync_2t']}, eta_4t={model['parallel_model']['eta_sync_4t']}, pf_ns/MB={model['parallel_model']['pf_ns_per_alloc_mb']}")
    for sk, st in stage_stats.items():
        if st.get("skipped"):
            print(f"    stage {sk:20s}: SKIPPED (0 obs)")
        else:
            print(f"    stage {sk:20s}: n={st['n_obs']:2d} p={st['n_params']} MedAPE={st['ir_medape_pct']:5.1f}% LOOCV={st['ir_loocv_medape_pct']:5.1f}% R^2={st['ir_r2']:.3f}")


if __name__ == "__main__":
    main()
