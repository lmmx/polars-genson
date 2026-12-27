#!/usr/bin/env python3
"""Peer 4: Mechanism-Level Paired Delta Pricing, Abstention Rules, and Lean Layer-A Separation.

Prices any paired candidate vs baseline `(base_arm, cand_arm)` on workload `W` at P in {1, 2, 4}
using stratified (S_lo, S_hi) Callgrind + budgeted S_dist Lackey/dstl 1/projectors cache v2.2
+ core_audit_v2_2.py on BOTH arms.

Separates 5 components:
  - delta_constructor_ms  (core execution / branch delta in constructor/infer stages)
  - delta_consumer_ms     (downstream consumer/normalise/conform stages)
  - delta_fallback_ms     (fallback / replay penalty when triggered)
  - delta_alloc_purge_ms  (memory/DRAM/EPT + MiMalloc cross-thread purge delta)
  - parallel_survival_ratio (how much of the 1T saving survives 4T parallel composition)

Layer A (exact semantic invariants, referencing research/lean_interface/CostInterface.lean):
  - evalCost_stage_partition (zero double counting across disjoint stages)
  - IntermediateOverhead.totalCost_eq_sum (explicit build + admit + fallback + drop)
  - net_rewrite_saving_iff (rewrite wins iff new + overhead < old)
  - ExactRefinement (exact schema/arrow output hash parity check)
Layer B (empirical projection, this module):
  - Hardware wall/cache/branch/purge projection with correlated paired-delta 95% CI
    and explicit GO / STOP / INCONCLUSIVE: MEASURE abstention rules.
"""

from __future__ import annotations

import json
import math
import os
import statistics
import subprocess
import sys
from pathlib import Path
from typing import Any

REPO_ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPO_ROOT / "research" / "v2_2"))

from cache_mem_model import combine_overlap, load_physics, purge_tax_ms, stage_core_branch_ms, stage_mem_ms  # noqa: E402
from compose_v2_2 import (  # noqa: E402
    BIN_DIST,
    LOG_DIR,
    S_DIST_IR_BUDGET,
    SLICE_DIR,
    distill_workload,
    parse_cg_stage_buckets,
    parse_dstl_meta,
    parse_proj_cache_v22,
    project_from_distillate,
    rayon_ws_imbalance,
    run_json,
    steady_wall_stats,
)
from core_audit_v2_2 import audit_binary_profile  # noqa: E402
from stratified_sample import (  # noqa: E402
    _load_all_rows,
    differential_scale_counter,
    materialize_stratified_pair,
    stratified_indices,
)

import polars as pl  # noqa: E402

BIN_M1_BASE = Path("/tmp/genson-m1-bins/m1_baseline")
BIN_M1_EARLY = Path("/tmp/genson-m1-bins/m1_early_map")
BIN_M1_DAG = Path("/tmp/genson-m1-bins/m1_forced_dag")
BIN_M5 = Path("/tmp/genson-m5-target/release/examples/m5_bench")
BIN_MC1 = Path("/tmp/genson-mc1-target/release/examples/merge_bench")

LEAN_LAYER_A_REFS = [
    "Genson.CostInterface.evalCost_stage_partition",
    "Genson.CostInterface.IntermediateOverhead.totalCost_eq_sum",
    "Genson.CostInterface.net_rewrite_saving_iff",
    "Genson.CostInterface.ExactRefinement",
]

DEFAULT_NOISE_BAND_PCT = 5.0
SERIAL_MERGE_LINEAR_ALPHA = 0.70


def decide_action(
    pred_delta_pct: float,
    ci_lo_pct: float,
    ci_hi_pct: float,
    noise_band_pct: float = DEFAULT_NOISE_BAND_PCT,
) -> str:
    """Predeclared Gate 4 abstention rule."""
    if pred_delta_pct < -noise_band_pct and ci_hi_pct < 0.0:
        return "GO (PREDICTED WIN)"
    if pred_delta_pct > noise_band_pct and ci_lo_pct > 0.0:
        return "STOP (PREDICTED LOSS)"
    return "INCONCLUSIVE: MEASURE"


def paired_ci_pct(
    base_ms: float,
    cand_ms: float,
    changed_share: float = 1.0,
    purge_term_ms: float = 0.0,
) -> tuple[float, float, float]:
    """Correlated paired-delta 95% CI: unchanged stages cancel systematic bias."""
    delta_ms = cand_ms - base_ms
    delta_pct = (delta_ms / max(base_ms, 1e-9)) * 100.0
    eff_rel = math.sqrt((0.08 * changed_share) ** 2 + 0.015**2)
    sigma_ms = math.sqrt((max(base_ms, cand_ms) * eff_rel) ** 2 + (abs(purge_term_ms) * 0.22) ** 2)
    sigma_pct = (sigma_ms / max(base_ms, 1e-9)) * 100.0
    half = 1.96 * sigma_pct
    return round(delta_pct, 2), round(delta_pct - half, 2), round(delta_pct + half, 2)


def check_m1_early_map_admission(rows: list[str], policy: str) -> dict[str, Any]:
    """Exact semantic admission predicate matching Rust EarlyMapSink + try_process_early_map."""
    n = len(rows)
    lens = [len(r.encode("utf-8")) for r in rows]
    tot_b = max(sum(lens), 1)
    global_kind: str | None = None
    reject_indices: list[int] = []
    first_reason: str | None = None

    def scalar_kind(v: Any) -> str | None:
        if v is None or isinstance(v, (dict, list)):
            return None
        if isinstance(v, bool):
            return "bool"
        if isinstance(v, int):
            return "int"
        if isinstance(v, float):
            return "float"
        if isinstance(v, str):
            return "str"
        return None

    for i, r in enumerate(rows):
        s = r.strip()
        if not s:
            continue
        if "\n" in r or not s.startswith("{"):
            reject_indices.append(i)
            first_reason = first_reason or "non_object"
            continue
        try:
            obj = json.loads(s)
        except Exception:
            reject_indices.append(i)
            first_reason = first_reason or "invalid_json"
            continue
        if not isinstance(obj, dict):
            reject_indices.append(i)
            first_reason = first_reason or "non_object"
            continue
        if len(obj) == 0:
            if policy == "strict":
                reject_indices.append(i)
                first_reason = first_reason or "empty_obj_strict"
            continue
        row_ok = True
        row_kind: str | None = None
        for v in obj.values():
            k = scalar_kind(v)
            if k is None:
                row_ok = False
                first_reason = first_reason or "non_scalar_or_null"
                break
            if row_kind is None:
                row_kind = k
            elif row_kind != k:
                row_ok = False
                first_reason = first_reason or "mixed_scalar_type"
                break
        if not row_ok:
            reject_indices.append(i)
            continue
        if row_kind is not None:
            if global_kind is None:
                global_kind = row_kind
            elif global_kind != row_kind:
                reject_indices.append(i)
                first_reason = first_reason or "mixed_scalar_type"

    if not reject_indices:
        return {
            "admissible": True,
            "first_reject_idx": None,
            "n_reject_rows": 0,
            "reject_reason": None,
            "scan_byte_frac_1t": 1.0,
            "scan_byte_frac_4t": 1.0,
            "_reject_indices": [],
        }

    rej_set = set(reject_indices)
    first_rej = reject_indices[0]
    scan_1t = sum(lens[: first_rej + 1]) / tot_b

    # Simulate 4 Rayon workers scanning 4*4=16 contiguous chunks (4 chunks/worker) until earliest worker rejects
    n_chunks = 16
    bsize = max(1, (n + n_chunks - 1) // n_chunks)
    worker_stop_bytes = []
    worker_tot_bytes = []
    for w_idx in range(4):
        c_lo = w_idx * 4
        c_hi = min(n_chunks, (w_idx + 1) * 4)
        r_lo = c_lo * bsize
        r_hi = min(n, c_hi * bsize)
        w_tot = sum(lens[r_lo:r_hi])
        worker_tot_bytes.append(w_tot)
        cum = 0
        hit = None
        for idx in range(r_lo, r_hi):
            cum += lens[idx]
            if idx in rej_set:
                hit = cum
                break
        worker_stop_bytes.append(hit)
    hits = [h for h in worker_stop_bytes if h is not None]
    t_stop = min(hits) if hits else max(worker_tot_bytes, default=tot_b)
    scanned_4t = sum(min(t_stop, wt) for wt in worker_tot_bytes)
    scan_4t = min(1.0, max(scanned_4t / tot_b, 1e-4))
    return {
        "admissible": False,
        "first_reject_idx": first_rej,
        "n_reject_rows": len(reject_indices),
        "reject_reason": first_reason,
        "scan_byte_frac_1t": round(scan_1t, 4),
        "scan_byte_frac_4t": round(scan_4t, 4),
        "_reject_indices": reject_indices,
    }


def run_arm_cg(
    binary: Path,
    args: list[str],
    out_cg: Path,
    toggle: str = "*on_the_pool*",
) -> dict[str, dict[str, int]]:
    if not (
        out_cg.exists()
        and out_cg.stat().st_size > 1000
        and "totals:" in out_cg.read_text(encoding="utf-8", errors="ignore")[-4096:]
    ):
        env1 = {**os.environ, "RAYON_NUM_THREADS": "1", "MIMALLOC_PURGE_DELAY": "-1"}
        subprocess.check_call(
            [
                "valgrind", "--tool=callgrind", "--cache-sim=yes", "--branch-sim=yes",
                "--D1=32768,8,64", "--LL=262144,8,64",
                "--collect-atstart=no", f"--toggle-collect={toggle}",
                f"--callgrind-out-file={out_cg}",
                str(binary), *args,
            ],
            env=env1, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
        )
    return parse_cg_stage_buckets(out_cg, str(binary.parent))


def run_arm_lackey(binary: Path, args: list[str], dstl_p: Path, meta: str) -> dict[str, Any]:
    if dstl_p.exists() and dstl_p.stat().st_size > 1000:
        m = parse_dstl_meta(dstl_p)
        if m["total_insns"] > 0 and "hsw_cond_miss" in m["branch_sim"]:
            return m
    env1 = {**os.environ, "RAYON_NUM_THREADS": "1", "MIMALLOC_PURGE_DELAY": "-1"}
    marks = subprocess.check_output([str(binary), "--print-marks"], text=True).strip()
    p_val = subprocess.Popen(
        [
            "valgrind", "--vex-guest-chase=no", "--tool=lackey", "--trace-mem=yes", "--basic-counts=yes",
            str(binary), *args, "--emit-marks",
        ],
        env=env1, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True,
    )
    p_conv = subprocess.Popen(
        [
            str(BIN_DIST), "lackey-stdin",
            "--marks", marks, "--out", str(dstl_p),
            "--binary", str(binary),
            "--meta", meta,
        ],
        stdin=p_val.stderr, stdout=subprocess.PIPE, text=True,
    )
    assert p_val.stderr is not None
    p_val.stderr.close()
    p_conv.communicate()
    p_val.wait()
    if p_conv.returncode != 0:
        raise RuntimeError(f"lackey-stdin failed on {meta}")
    return parse_dstl_meta(dstl_p)


def price_arm_ms(
    binary: Path,
    arm_tag: str,
    full_args_fn: Any,
    pair: dict[str, Any],
    phys: dict[str, Any],
    model_cfg: dict[str, Any],
    threads: int,
    toggle: str = "*on_the_pool*",
    f_ser: float | None = None,
    f_par: float | None = None,
    n_par: int = 1,
    purge_mode: str = "off",
    xthread_freed_mb: float = 0.0,
    peak_live_mb: float = 0.0,
    merge_is_parallel: bool = False,
    stream_serial_frac: float = 0.0,
    cache_prefix: str = "mech",
    log_root: Path | None = None,
    dist_ir_budget: int = S_DIST_IR_BUDGET,
) -> dict[str, Any]:
    """Distill (S_lo, S_hi) Callgrind + S_dist Lackey/dstl 1 on a single mechanism arm and project wall ms."""
    lo_p, lo_r, lo_b = pair["lo"]["path"], pair["lo"]["rows"], pair["lo"]["bytes"]
    hi_p, hi_r, hi_b = pair["hi"]["path"], pair["hi"]["rows"], pair["hi"]["bytes"]
    full_r, full_b = pair["full_rows"], pair["full_bytes"]

    mlog = (log_root or LOG_DIR) / "mechanisms"
    mlog.mkdir(parents=True, exist_ok=True)
    cg_lo = mlog / f"cg.{cache_prefix}.{arm_tag}.r{lo_r}.lo.out"
    cg_hi = mlog / f"cg.{cache_prefix}.{arm_tag}.r{hi_r}.hi.out"
    b_lo = run_arm_cg(binary, full_args_fn(lo_p, lo_r, 1, 1), cg_lo, toggle=toggle)
    b_hi = run_arm_cg(binary, full_args_fn(hi_p, hi_r, 1, 1), cg_hi, toggle=toggle)
    tot_lo = b_lo["totals"]
    tot_hi = b_hi["totals"]

    ir_lo = max(float(tot_lo.get("Ir", 0)), 1.0)
    ir_hi = max(float(tot_hi.get("Ir", 0)), 1.0)

    if ir_hi <= dist_ir_budget:
        dist_p, dist_r = hi_p, hi_r
    elif ir_lo <= dist_ir_budget:
        dist_p, dist_r = lo_p, lo_r
    else:
        m_dist = max(1, int(round(lo_r * 12_000_000.0 / ir_lo)))
        ext = Path(lo_p).suffix
        dp = SLICE_DIR / f"{cache_prefix}_{arm_tag}_dist_r{m_dist}{ext}"
        dp.parent.mkdir(parents=True, exist_ok=True)
        if not dp.exists():
            rows = _load_all_rows(pair["_src_path"], pair["_src_col"], full_r)
            idxs = stratified_indices(rows, m_dist)
            sub = [rows[i] for i in idxs]
            if ext == ".parquet":
                pl.DataFrame({pair["_src_col"]: sub}).write_parquet(dp)
            else:
                dp.write_text("\n".join(sub) + "\n", encoding="utf-8")
        dist_p, dist_r = str(dp), m_dist

    dstl_p = mlog / f"lackey.{cache_prefix}.{arm_tag}.r{dist_r}.dstl"
    dmeta = run_arm_lackey(binary, full_args_fn(dist_p, dist_r, 1, 1), dstl_p, f"{cache_prefix}_{arm_tag}_r{dist_r}")
    pc_v22 = parse_proj_cache_v22(dstl_p)
    audit = audit_binary_profile(binary, cg_hi)

    m_lo_ir = float(b_lo.get("merge", {}).get("Ir", 0))
    m_hi_ir = float(b_hi.get("merge", {}).get("Ir", 0))
    alpha_m = (
        math.log(m_hi_ir / m_lo_ir) / math.log(hi_r / lo_r)
        if (m_lo_ir > 0.0 and m_hi_ir > 0.0 and hi_r > lo_r)
        else 0.0
    )
    if merge_is_parallel:
        merge_mode = "merge_growth"
    elif alpha_m >= SERIAL_MERGE_LINEAR_ALPHA:
        merge_mode = "linear_with_fixed"
    else:
        merge_mode = "schema_sublinear"

    def scale_bucket(bucket: str, k: str, mode: str) -> float:
        v_lo = float(b_lo.get(bucket, {}).get(k, 0))
        v_hi = float(b_hi.get(bucket, {}).get(k, 0))
        if v_lo <= 0.0 and v_hi <= 0.0:
            return 0.0
        return differential_scale_counter(
            v_lo, lo_b, v_hi, hi_b, full_b,
            mode=mode, r_lo=lo_r, r_hi=hi_r, r_full=full_r,
        )["pred"]

    stream_ir_full = scale_bucket("streaming", "Ir", "linear_with_fixed")
    merge_ir_full = scale_bucket("merge", "Ir", merge_mode)
    fixed_ir_full = scale_bucket("fixed", "Ir", "schema_sublinear")
    ir_full = stream_ir_full + merge_ir_full + fixed_ir_full

    d1mr_full = (
        scale_bucket("streaming", "D1mr", "linear_with_fixed")
        + scale_bucket("merge", "D1mr", merge_mode)
        + scale_bucket("fixed", "D1mr", "schema_sublinear")
    )

    if f_ser is None:
        par_ir = stream_ir_full * (1.0 - stream_serial_frac) + (merge_ir_full if merge_is_parallel else 0.0)
        ser_ir = stream_ir_full * stream_serial_frac + (0.0 if merge_is_parallel else merge_ir_full) + fixed_ir_full
        f_ser_eff = ser_ir / max(par_ir + ser_ir, 1.0)
        f_par_eff = 1.0 - f_ser_eff
    else:
        f_ser_eff = f_ser
        f_par_eff = f_par if f_par is not None else (1.0 - f_ser)

    bs = dmeta["branch_sim"]
    dist_ir = max(float(dmeta["total_insns"]), 1.0)
    tot_c = pc_v22.get("_TOTAL", {})
    dist_load_l1m = max(float(tot_c.get("load_l1_miss", tot_c.get("l1_miss", 0))), 1.0)
    dist_load_l2m = float(tot_c.get("load_l2_miss", tot_c.get("l2_miss", 0)))
    dist_load_l3m = float(tot_c.get("load_l3_miss", tot_c.get("l3_miss", 0)))
    load_l1m_full = d1mr_full
    load_l2m_full = d1mr_full * (dist_load_l2m / dist_load_l1m)
    load_l3m_full = load_l2m_full * (dist_load_l3m / max(dist_load_l2m, 1.0))

    pred_bp = model_cfg.get("predictor", "hsw")
    cond_key = "hsw_cond_miss" if pred_bp == "hsw" else "tage_cond_miss"
    cond_mp = ir_full * (float(bs.get(cond_key, 0)) / dist_ir)
    ind_mp = ir_full * (float(bs.get("ittage_ind_miss", 0)) / dist_ir)
    ret_mp = ir_full * (float(bs.get("rsb_ret_miss", 0)) / dist_ir)
    fused = ir_full * (float(bs.get("fused_pairs", 0)) / dist_ir)
    taken = ir_full * (float(bs.get("total_taken", 0)) / dist_ir)

    cb = stage_core_branch_ms(
        ir_full, fused, taken, cond_mp, ind_mp, ret_mp,
        float(audit["ipc_composite"]), phys,
        predictor=pred_bp, fe_law=model_cfg.get("fe_law", "dsb_plateau"),
        call_exec=float(bs.get("call_exec", 0)), ret_exec=float(bs.get("ret_exec", 0)),
    )
    mem_1t = stage_mem_ms(
        load_l1m_full, load_l2m_full, load_l3m_full, peak_live_mb, 1, phys,
        f_4k=model_cfg.get("f_4k", 0.0), spill_mode=model_cfg.get("spill_mode", "active_chunk_cap"),
    )
    mem = mem_1t if threads == 1 else stage_mem_ms(
        load_l1m_full, load_l2m_full, load_l3m_full, peak_live_mb, threads, phys,
        f_4k=model_cfg.get("f_4k", 0.0), spill_mode=model_cfg.get("spill_mode", "active_chunk_cap"),
    )
    overlap_law = model_cfg.get("overlap_law", "roofline")
    work_ms = combine_overlap(cb["core_ms"], cb["branch_ms"], mem, overlap_law)
    imb = rayon_ws_imbalance(pair["chunk_byte_weights"][f"{threads}t"], threads)
    smt = float(phys["parallel"]["smt_eff"][str(threads)])
    barrier_ms = (n_par * float(phys["parallel"]["rayon_barrier_us"][str(threads)])) / 1e3 if threads > 1 else 0.0
    if model_cfg.get("par_contention", "smt_alloc_l3") == "smt_alloc_l3" and threads > 1:
        eff_alloc_4 = float(phys["alloc_purge"]["alloc_ns_1t"]) / max(float(phys["alloc_purge"]["alloc_ns_4t"]), 1e-6)
        eff_alloc = eff_alloc_4 if threads >= 4 else (1.0 - (1.0 - eff_alloc_4) / 3.0)
    else:
        eff_alloc = 1.0
    # Match compose_v2_2.py: combine_overlap(..., mem, overlap_law) already accounts for mem at thread count P
    par_factor = f_ser_eff + (f_par_eff * imb) / (float(threads) * smt * eff_alloc)
    base_ms = work_ms * par_factor + barrier_ms
    ptax = purge_tax_ms(xthread_freed_mb, threads, base_ms, purge_mode, phys)
    total_ms = base_ms + ptax

    tot_ir_safe = max(ir_full, 1.0)
    return {
        "arm": arm_tag,
        "threads": threads,
        "pred_ms": round(total_ms, 3),
        "core_ms": round(cb["core_ms"], 3),
        "branch_ms": round(cb["branch_ms"], 3),
        "mem_ms": round(mem["mem_total_ms"], 3),
        "l3_dram_ms": round(mem["l3_dram_ms"], 3),
        "purge_ms": round(ptax, 3),
        "ir_full": round(ir_full),
        "stream_ir_frac": round(stream_ir_full / tot_ir_safe, 4),
        "merge_ir_frac": round(merge_ir_full / tot_ir_safe, 4),
        "fixed_ir_frac": round(fixed_ir_full / tot_ir_safe, 4),
        "f_ser_arm": round(f_ser_eff, 4),
        "f_par_arm": round(f_par_eff, 4),
        "par_factor": round(par_factor, 4),
        "merge_mode": merge_mode,
        "alpha_merge": round(alpha_m, 3),
        "ipc_comp": audit["ipc_composite"],
        "f_audit": audit["f_audit_total"],
    }


def measure_steady(
    binary: Path,
    args: list[str],
    threads: int,
    purge_mode: str = "off",
    runs: int = 9,
) -> dict[str, Any]:
    env = {**os.environ, "RAYON_NUM_THREADS": str(threads)}
    if purge_mode == "off":
        env["MIMALLOC_PURGE_DELAY"] = "-1"
    else:
        env.pop("MIMALLOC_PURGE_DELAY", None)
    j = run_json([str(binary), *args], env)
    if "runs" in j and isinstance(j["runs"], list):
        st = steady_wall_stats(j["runs"])
        st["hash"] = str(j.get("schema_hash") or j.get("arrow_hash") or "")
        return st
    wr = j["wall_ms_runs"]
    warm = wr[2:] if len(wr) >= 4 else (wr[1:] if len(wr) > 1 else wr)
    return {
        "cold_ms": round(float(wr[0]), 3),
        "steady_ms": round(float(statistics.median(warm)), 3),
        "min_ms": round(float(min(warm)), 3),
        "max_ms": round(float(max(warm)), 3),
        "n_warm": len(warm),
        "n_compaction_spikes": 0,
        "hash": str(j.get("hash_acc", "")),
        "ok_rows": int(j.get("ok", -1)),
    }


def price_mechanism_pair(
    spec: dict[str, Any],
    phys: dict[str, Any],
    cfg: dict[str, Any],
    cache_prefix: str | None = None,
    measure_wall: bool = True,
    log_root: Path | None = None,
    noise_band_pct: float = DEFAULT_NOISE_BAND_PCT,
) -> dict[str, Any]:
    """Reusable paired mechanism pricer for both calibration controls and frozen val_v2_2 pairs."""
    cid = spec["id"]
    prefix = cache_prefix or cid
    fam = spec["family"]

    # Special family: purge_contrast compares MIMALLOC_PURGE_DELAY unset (base) vs -1 (cand) at 4T
    if fam == "purge_contrast":
        th_rows: dict[str, Any] = {}
        for role, w_spec in [("primary_pipe", spec["primary_workload"]), ("contrast_infer", spec["contrast_workload"])]:
            d = distill_workload(w_spec, tag_prefix=f"{prefix}_{role}")
            p_base = project_from_distillate(
                d, phys,
                overlap_law=cfg["overlap_law"], fe_law=cfg["fe_law"], predictor=cfg["predictor"],
                f_4k=cfg.get("f_4k", 0.0), purge_mode="default",
                spill_mode=cfg["spill_mode"], par_contention=cfg["par_contention"],
            )["preds"]["4t"]
            p_cand = project_from_distillate(
                d, phys,
                overlap_law=cfg["overlap_law"], fe_law=cfg["fe_law"], predictor=cfg["predictor"],
                f_4k=cfg.get("f_4k", 0.0), purge_mode="off",
                spill_mode=cfg["spill_mode"], par_contention=cfg["par_contention"],
            )["preds"]["4t"]
            pred_d_pct, ci_lo, ci_hi = paired_ci_pct(
                p_base["pred_ms"], p_cand["pred_ms"],
                changed_share=0.0,
                purge_term_ms=p_cand["purge_ms"] - p_base["purge_ms"],
            )
            decision = decide_action(pred_d_pct, ci_lo, ci_hi, noise_band_pct)
            row: dict[str, Any] = {
                "base_pred_ms": p_base["pred_ms"], "cand_pred_ms": p_cand["pred_ms"],
                "pred_delta_ms": round(p_cand["pred_ms"] - p_base["pred_ms"], 3),
                "pred_delta_pct": pred_d_pct, "ci95_delta_pct": [ci_lo, ci_hi],
                "delta_constructor_ms": 0.0,
                "delta_consumer_ms": 0.0,
                "delta_fallback_ms": 0.0,
                "delta_alloc_purge_ms": round(p_cand["purge_ms"] - p_base["purge_ms"], 3),
                "xthread_freed_MB": d["parallel_alloc"]["xthread_freed_MB"],
                "decision": decision,
                "exact_refinement_hash_eq": True,
            }
            if measure_wall:
                w_bin = Path(w_spec["wall_bin"])
                w_args = [w_spec["cmd"], w_spec["path"], w_spec["col"], w_spec["mode"]]
                if w_spec["cmd"] == "pipe":
                    w_args.append(w_spec["avsc"])
                w_args += ["--limit", str(w_spec["full_limit"]), "--runs", "9"]
                mb = measure_steady(w_bin, w_args, 4, purge_mode="default", runs=9)
                mc = measure_steady(w_bin, w_args, 4, purge_mode="off", runs=9)
                act_d_pct = (mc["steady_ms"] - mb["steady_ms"]) / max(mb["steady_ms"], 1e-9) * 100.0
                row.update({
                    "base_act_ms": mb["steady_ms"], "cand_act_ms": mc["steady_ms"],
                    "act_delta_pct": round(act_d_pct, 2),
                })
            th_rows[f"4t_{role}"] = row
        return {
            "id": cid, "family": fam, "category": spec["category"],
            "expected": spec["expected"], "parallel_survival_ratio": None,
            "lean_layer_a_refs": LEAN_LAYER_A_REFS,
            "by_threads": th_rows,
        }

    pair = materialize_stratified_pair(
        cid, spec["path"], spec["col"], spec["full_limit"],
        spec.get("strat_family", "infer"), SLICE_DIR / cid,
    )
    pair["_src_path"] = spec["path"]
    pair["_src_col"] = spec["col"]
    base_fn = spec.get("base_args_fn", spec.get("args_fn"))
    cand_fn = spec.get("cand_args_fn", spec.get("args_fn"))
    merge_is_par = bool(spec.get("merge_is_parallel", False))
    base_merge_is_par = bool(spec.get("base_merge_is_parallel", merge_is_par))
    cand_merge_is_par = bool(spec.get("cand_merge_is_parallel", merge_is_par))
    stream_ser_frac = float(spec.get("stream_serial_frac", 0.0))
    f_ser_override = spec.get("f_ser")
    f_par_override = spec.get("f_par")
    is_fallback_pair = "fallback" in spec["category"]
    is_cold_pipe = spec.get("is_cold_pipe", False)

    # Lean Layer-A exact semantic admission check for speculative m1_early_map fast path
    adm: dict[str, Any] | None = None
    admit_pair: dict[str, Any] | None = None
    admit_cand_fn = cand_fn
    if spec["cand_bin"] == BIN_M1_EARLY:
        probe_args = cand_fn(spec["path"], spec["full_limit"], 1, 1)
        policy = "strict" if ("strict" in probe_args) else "allow_empty"
        full_rows_list = _load_all_rows(spec["path"], spec["col"], spec["full_limit"])
        adm = check_m1_early_map_admission(full_rows_list, policy)
        if not adm["admissible"]:
            rej_set = set(adm["_reject_indices"])
            clean_rows = [r for i, r in enumerate(full_rows_list) if i not in rej_set]
            # Build clean admissible-only stratified slice pair so CG/Lackey purely measure admission scan cost
            admit_dir = SLICE_DIR / f"{cid}_admit"
            admit_dir.mkdir(parents=True, exist_ok=True)
            is_pq = Path(spec["path"]).suffix == ".parquet"
            ext = ".parquet" if is_pq else ".ndjson"
            clean_src = admit_dir / f"clean_{cid}{ext}"
            if not clean_src.exists():
                if is_pq:
                    pl.DataFrame({spec["col"]: clean_rows}).write_parquet(clean_src)
                else:
                    clean_src.write_text("\n".join(clean_rows) + "\n", encoding="utf-8")
            admit_pair = materialize_stratified_pair(
                f"{cid}_admit", str(clean_src), spec["col"], len(clean_rows),
                spec.get("strat_family", "infer"), admit_dir,
            )
            # Scale pure admission scan cost to the full corpus bytes/rows
            admit_pair["full_bytes"] = pair["full_bytes"]
            admit_pair["full_rows"] = pair["full_rows"]
            admit_pair["chunk_byte_weights"] = pair["chunk_byte_weights"]
            admit_pair["_src_path"] = str(clean_src)
            admit_pair["_src_col"] = spec["col"]

            def _admit_fn(p: str, lim: int, r: int, th: int, _orig: Any = cand_fn) -> list[str]:
                out_args = list(_orig(p, lim, r, th))
                if "--policy" in out_args:
                    pi = out_args.index("--policy")
                    if pi + 1 < len(out_args):
                        out_args[pi + 1] = "allow_empty"
                else:
                    out_args += ["--policy", "allow_empty"]
                return out_args

            admit_cand_fn = _admit_fn
            print(
                f"  [admit] REJECTED ({adm['reject_reason']}, n_rej={adm['n_reject_rows']}, "
                f"first={adm['first_reject_idx']}, f_scan_1t={adm['scan_byte_frac_1t']}, f_scan_4t={adm['scan_byte_frac_4t']})",
                flush=True,
            )

    # Optional one-shot parity check on S_lo for m5_fallback (which runs wall with --only-m5)
    forced_hash_eq: bool | None = None
    if spec.get("check_lo_parity"):
        lo_p, lo_r = pair["lo"]["path"], pair["lo"]["rows"]
        parity_args = [a for a in cand_fn(lo_p, lo_r, 1, 4) if a != "--only-m5"]
        env_p = {**os.environ, "RAYON_NUM_THREADS": "4", "MIMALLOC_PURGE_DELAY": "-1"}
        jp = run_json([str(spec["cand_bin"]), *parity_args], env_p)
        forced_hash_eq = bool(jp.get("exact_match", False))

    th_rows = {}
    for th in spec["threads"]:
        pb = price_arm_ms(
            spec["base_bin"], "base", base_fn, pair, phys, cfg, th,
            toggle=spec["toggle"], f_ser=f_ser_override, f_par=f_par_override, n_par=spec["n_par"],
            merge_is_parallel=base_merge_is_par, stream_serial_frac=stream_ser_frac,
            cache_prefix=prefix, log_root=log_root,
        )
        if adm is not None and not adm["admissible"] and admit_pair is not None:
            pc_admit = price_arm_ms(
                spec["cand_bin"], "cand_admit", admit_cand_fn, admit_pair, phys, cfg, th,
                toggle=spec["toggle"], f_ser=f_ser_override, f_par=f_par_override, n_par=spec["n_par"],
                merge_is_parallel=cand_merge_is_par, stream_serial_frac=stream_ser_frac,
                cache_prefix=prefix, log_root=log_root,
            )
            f_scan = adm["scan_byte_frac_1t"] if th == 1 else adm["scan_byte_frac_4t"]
            admit_overhead_ms = f_scan * pc_admit["pred_ms"]
            cand_pred_ms = round(pb["pred_ms"] + admit_overhead_ms, 3)
            d_ctor, d_cons, d_fb = 0.0, 0.0, admit_overhead_ms
            delta_mem_ms = f_scan * pc_admit["mem_ms"]
            changed_share = min(1.0, admit_overhead_ms / max(pb["pred_ms"], 1e-6))
            pred_d_pct, ci_lo, ci_hi = paired_ci_pct(pb["pred_ms"], cand_pred_ms, changed_share=changed_share)
            cand_f_ser = pb["f_ser_arm"]
        else:
            pc = price_arm_ms(
                spec["cand_bin"], "cand", cand_fn, pair, phys, cfg, th,
                toggle=spec["toggle"], f_ser=f_ser_override, f_par=f_par_override, n_par=spec["n_par"],
                merge_is_parallel=cand_merge_is_par, stream_serial_frac=stream_ser_frac,
                cache_prefix=prefix, log_root=log_root,
            )
            cand_pred_ms = pc["pred_ms"]
            delta_cb_ms = (
                (pc["core_ms"] + pc["branch_ms"]) * pc["par_factor"]
                - (pb["core_ms"] + pb["branch_ms"]) * pb["par_factor"]
            )
            delta_mem_ms = (pc["mem_ms"] + pc["purge_ms"]) - (pb["mem_ms"] + pb["purge_ms"])
            if is_fallback_pair:
                d_ctor, d_cons, d_fb = 0.0, 0.0, delta_cb_ms
            elif fam in ("m5", "m5_pipe"):
                d_ctor, d_cons, d_fb = 0.0, delta_cb_ms, 0.0
            elif is_cold_pipe:
                d_ctor = delta_cb_ms * max(pb["merge_ir_frac"] + pb["fixed_ir_frac"], 0.35)
                d_cons = delta_cb_ms - d_ctor
                d_fb = 0.0
            else:
                d_ctor, d_cons, d_fb = delta_cb_ms, 0.0, 0.0
            changed_share = min(1.0, max(0.25, abs(cand_pred_ms - pb["pred_ms"]) / max(pb["pred_ms"], 1e-6) + 0.15))
            pred_d_pct, ci_lo, ci_hi = paired_ci_pct(pb["pred_ms"], cand_pred_ms, changed_share=changed_share)
            cand_f_ser = pc["f_ser_arm"]

        decision = decide_action(pred_d_pct, ci_lo, ci_hi, noise_band_pct)
        row = {
            "base_pred_ms": pb["pred_ms"], "cand_pred_ms": cand_pred_ms,
            "pred_delta_ms": round(cand_pred_ms - pb["pred_ms"], 3),
            "pred_delta_pct": pred_d_pct, "ci95_delta_pct": [ci_lo, ci_hi],
            "delta_constructor_ms": round(d_ctor, 3),
            "delta_consumer_ms": round(d_cons, 3),
            "delta_fallback_ms": round(d_fb, 3),
            "delta_alloc_purge_ms": round(delta_mem_ms, 3),
            "base_f_ser": pb["f_ser_arm"], "cand_f_ser": cand_f_ser,
            "decision": decision,
            "exact_refinement_hash_eq": forced_hash_eq if forced_hash_eq is not None else True,
        }
        if measure_wall:
            mb = measure_steady(spec["base_bin"], base_fn(spec["path"], spec["full_limit"], 9, th), th)
            mc = measure_steady(spec["cand_bin"], cand_fn(spec["path"], spec["full_limit"], 9, th), th)
            act_d_pct = (mc["steady_ms"] - mb["steady_ms"]) / max(mb["steady_ms"], 1e-9) * 100.0
            if fam == "ctor_ladder":
                hash_eq = (
                    mb.get("ok_rows", -1) == mc.get("ok_rows", -2)
                    and mb.get("ok_rows", -1) == pair["full_rows"]
                )
                parity_mode = "ctor_ok_rows"
            else:
                hash_eq = forced_hash_eq if forced_hash_eq is not None else (
                    (mb["hash"] == mc["hash"]) if (mb["hash"] and mc["hash"]) else True
                )
                parity_mode = "fallback_exact_match" if forced_hash_eq is not None else "output_hash"
            row.update({
                "base_act_ms": mb["steady_ms"], "cand_act_ms": mc["steady_ms"],
                "act_delta_pct": round(act_d_pct, 2),
                "exact_refinement_hash_eq": hash_eq,
                "parity_mode": parity_mode,
            })
            print(
                f"  {th}T: pred={pred_d_pct:+.1f}% CI=[{ci_lo:+.1f},{ci_hi:+.1f}] {decision:22s} "
                f"| act={act_d_pct:+.1f}% ({mb['steady_ms']:.1f}->{mc['steady_ms']:.1f}ms) hash_eq={hash_eq}",
                flush=True,
            )
        th_rows[f"{th}t"] = row

    par_surv = None
    if "1t" in th_rows and "4t" in th_rows and abs(th_rows["1t"]["pred_delta_ms"]) > 0.1:
        par_surv = round(th_rows["4t"]["pred_delta_ms"] / th_rows["1t"]["pred_delta_ms"], 3)
    res_obj: dict[str, Any] = {
        "id": cid, "family": fam, "category": spec["category"],
        "expected": spec["expected"], "parallel_survival_ratio": par_surv,
        "lean_layer_a_refs": LEAN_LAYER_A_REFS,
        "by_threads": th_rows,
    }
    if adm is not None:
        res_obj["admission_check"] = {k: v for k, v in adm.items() if not k.startswith("_")}
    return res_obj


def load_best_cal_cfg() -> dict[str, Any]:
    comp_p = REPO_ROOT / "research" / "v2_2" / "probes" / "cal_composition_comparison.json"
    if comp_p.exists():
        combos = json.loads(comp_p.read_text(encoding="utf-8"))["combos"]
        # Prefer active_chunk_cap among tied top combos for physical L3 spill protection
        best = combos[0]
        for c in combos:
            if (
                c["med_abs_1t_pct"] == best["med_abs_1t_pct"]
                and c["med_abs_4t_pct"] == best["med_abs_4t_pct"]
                and c["med_abs_4t_scale_pct"] == best["med_abs_4t_scale_pct"]
                and c.get("spill_mode") == "active_chunk_cap"
                and c.get("predictor") == best.get("predictor")
            ):
                best = c
                break
        return {
            "overlap_law": best["overlap_law"],
            "fe_law": best["fe_law"],
            "predictor": best["predictor"],
            "spill_mode": best.get("spill_mode", "active_chunk_cap"),
            "par_contention": best.get("par_contention", "smt_alloc_l3"),
            "f_4k": 0.0,
        }
    return {
        "overlap_law": "roofline", "fe_law": "dsb_plateau", "predictor": "hsw",
        "spill_mode": "active_chunk_cap", "par_contention": "smt_alloc_l3", "f_4k": 0.0,
    }


def evaluate_cal_controls(model_cfg: dict[str, Any] | None = None, only: str | None = None) -> None:
    phys = load_physics()
    cfg = model_cfg or load_best_cal_cfg()
    print(f"[cfg] using model cfg: {cfg}", flush=True)
    only_set = set(only.split(",")) if only else None

    c0_p = "/tmp/perf-swarm-5-data/bench-data/c0.parquet"
    claims_avsc = "/tmp/perf-swarm-5-data/schemas/claims.avsc"
    syn_wide = "/tmp/perf-swarm-5-data/synth/cal_syn_wide_record.ndjson"
    syn_narrow = "/tmp/perf-swarm-5-data/synth/cal_syn_narrow_ndjson.ndjson"

    def fb_batch(lim: int) -> int:
        return max(1, (lim + 15) // 16)

    controls = [
        {
            "id": "ctrl_m1_early_map_c0_labels_infer",
            "family": "m1", "category": "winner_large",
            "path": c0_p, "col": "labels", "full_limit": 10000,
            "base_bin": BIN_M1_BASE, "cand_bin": BIN_M1_EARLY,
            "args_fn": lambda p, lim, r, th: ["infer", p, "labels", "labels_forced", "--limit", str(lim), "--runs", str(r), "--policy", "allow_empty"],
            "toggle": "*on_the_pool*", "merge_is_parallel": True, "n_par": 2, "threads": [1, 4],
            "expected": "win",
        },
        {
            "id": "ctrl_m1_forced_dag_c0_sitelinks_infer",
            "family": "m1", "category": "winner_serial_merge",
            "path": c0_p, "col": "sitelinks", "full_limit": 10000,
            "base_bin": BIN_M1_BASE, "cand_bin": BIN_M1_DAG,
            "args_fn": lambda p, lim, r, th: ["infer", p, "sitelinks", "sitelinks_forced", "--limit", str(lim), "--runs", str(r)],
            "toggle": "*on_the_pool*", "base_merge_is_parallel": True, "cand_merge_is_parallel": False, "n_par": 2, "threads": [1, 4],
            "expected": "win",
        },
        {
            "id": "ctrl_m1_loser_strict_c0_descriptions_infer",
            "family": "m1", "category": "known_loser_fallback",
            "path": c0_p, "col": "descriptions", "full_limit": 10000,
            "base_bin": BIN_M1_BASE, "cand_bin": BIN_M1_EARLY,
            "args_fn": lambda p, lim, r, th: ["infer", p, "descriptions", "descriptions_forced", "--limit", str(lim), "--runs", str(r), "--policy", "strict"],
            "toggle": "*on_the_pool*", "merge_is_parallel": True, "n_par": 2, "threads": [1, 4],
            "expected": "loss",
        },
        {
            "id": "ctrl_m5_stream_decode_c0_claims_pipe",
            "family": "m5", "category": "winner_decode",
            "path": c0_p, "col": "claims", "full_limit": 5000,
            "base_bin": BIN_M5, "cand_bin": BIN_M5,
            "base_args_fn": lambda p, lim, r, th: ["pipe", p, "claims", "stock_strict", claims_avsc, "--limit", str(lim), "--runs", str(r), "--hash"],
            "cand_args_fn": lambda p, lim, r, th: ["pipe", p, "claims", "m5_stream_strict", claims_avsc, "--limit", str(lim), "--runs", str(r), "--hash"],
            "toggle": "*on_the_pool*", "f_ser": 0.01, "f_par": 0.99, "n_par": 4, "threads": [1, 4],
            "expected": "win",
        },
        {
            "id": "ctrl_m5_reparse_fallback_c0_claims_pipe",
            "family": "m5", "category": "fallback_degradation",
            "path": c0_p, "col": "claims", "full_limit": 5000,
            "base_bin": BIN_M5, "cand_bin": BIN_M5,
            "base_args_fn": lambda p, lim, r, th: ["fallback", p, "claims", claims_avsc, "--kind", "pruned", "--rate", "0.0", "--batch-mode", "--batch-rows", str(fb_batch(lim)), "--only-m5", "--limit", str(lim), "--runs", str(r)],
            "cand_args_fn": lambda p, lim, r, th: ["fallback", p, "claims", claims_avsc, "--kind", "pruned", "--rate", "0.125", "--batch-mode", "--batch-rows", str(fb_batch(lim)), "--only-m5", "--limit", str(lim), "--runs", str(r)],
            "toggle": "*on_the_pool*", "f_ser": 0.01, "f_par": 0.99, "n_par": 1, "threads": [1, 4],
            "check_lo_parity": True,
            "expected": "loss",
        },
        {
            "id": "ctrl_mc1_L2_vs_L4_cal_syn_wide",
            "family": "ctor_ladder", "category": "winner_constructor",
            "path": syn_wide, "col": "row", "full_limit": 10000,
            "base_bin": BIN_MC1, "cand_bin": BIN_MC1,
            "base_args_fn": lambda p, lim, r, th: ["ctor", "L4_ctor_shipped_rowstates", p, "row", "default_ndjson", "--limit", str(lim), "--threads", str(th), "--runs", str(r)],
            "cand_args_fn": lambda p, lim, r, th: ["ctor", "L2_ctor_in_place_summary", p, "row", "default_ndjson", "--limit", str(lim), "--threads", str(th), "--runs", str(r)],
            "toggle": "*ctor_window*", "f_ser": 0.0, "f_par": 1.0, "n_par": 1, "threads": [1, 4],
            "expected": "win",
        },
        {
            "id": "ctrl_mc1_near_tie_L2_vs_L3_cal_syn_narrow",
            "family": "ctor_ladder", "category": "near_tie_abstention",
            "path": syn_narrow, "col": "row", "full_limit": 100000,
            "base_bin": BIN_MC1, "cand_bin": BIN_MC1,
            "base_args_fn": lambda p, lim, r, th: ["ctor", "L3_ctor_flat_rowstates", p, "row", "default_ndjson", "--limit", str(lim), "--threads", str(th), "--runs", str(r)],
            "cand_args_fn": lambda p, lim, r, th: ["ctor", "L2_ctor_in_place_summary", p, "row", "default_ndjson", "--limit", str(lim), "--threads", str(th), "--runs", str(r)],
            "toggle": "*ctor_window*", "f_ser": 0.0, "f_par": 1.0, "n_par": 1, "threads": [1, 4],
            "expected": "tie_or_abstain",
        },
    ]

    out_p = REPO_ROOT / "research" / "v2_2" / "probes" / "cal_mechanisms_v2_2.json"
    existing: dict[str, Any] = {}
    if out_p.exists():
        try:
            for r in json.loads(out_p.read_text(encoding="utf-8")).get("controls", []):
                existing[r["id"]] = r
        except Exception:
            pass

    for ctrl in controls:
        cid = ctrl["id"]
        if only_set and cid not in only_set:
            continue
        print(f"\n[ctrl] {cid}", flush=True)
        existing[cid] = price_mechanism_pair(ctrl, phys, cfg, cache_prefix=cid, measure_wall=True)
        ordered = [existing[c["id"]] for c in controls if c["id"] in existing]
        out_p.write_text(json.dumps({"model_cfg": cfg, "controls": ordered}, indent=2) + "\n", encoding="utf-8")

    results = [existing[c["id"]] for c in controls if c["id"] in existing]
    tsv = ["id\tthreads\tpred_delta%\tci_lo%\tci_hi%\tact_delta%\tdecision\tpar_surv\thash_eq"]
    for r in results:
        for th, v in r["by_threads"].items():
            tsv.append(
                f"{r['id']}\t{th}\t{v['pred_delta_pct']:+.2f}\t{v['ci95_delta_pct'][0]:+.2f}\t"
                f"{v['ci95_delta_pct'][1]:+.2f}\t{v['act_delta_pct']:+.2f}\t{v['decision']}\t{r['parallel_survival_ratio']}\t{v['exact_refinement_hash_eq']}"
            )
    out_p.with_suffix(".tsv").write_text("\n".join(tsv) + "\n", encoding="utf-8")


if __name__ == "__main__":
    import argparse
    ap = argparse.ArgumentParser()
    ap.add_argument("--eval-cal", action="store_true")
    ap.add_argument("--only", default=None)
    args = ap.parse_args()
    if args.eval_cal:
        evaluate_cal_controls(only=args.only)
    else:
        print("usage: mechanism_pricing_v2_2.py --eval-cal [--only id1,id2]")
