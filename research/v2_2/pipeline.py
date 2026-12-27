#!/usr/bin/env python3
"""CFAR v2.2 Reproducible One-Command Probe / Distill / Project / Validate / Audit Pipeline.

Usage:
  python3 research/v2_2/pipeline.py probe
  python3 research/v2_2/pipeline.py distill --workload <json>
  python3 research/v2_2/pipeline.py project --distillate <json>
  python3 research/v2_2/pipeline.py validate [--part all|workloads|mechanisms] [--stage all|measure|distill|eval] [--only id1,id2]
  python3 research/v2_2/pipeline.py audit
  python3 research/v2_2/pipeline.py all
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import statistics
import sys
from pathlib import Path
from typing import Any

REPO_ROOT = Path(__file__).resolve().parents[2]
V22_DIR = REPO_ROOT / "research" / "v2_2"
PROBES_DIR = V22_DIR / "probes"
RESULTS_DIR = V22_DIR / "results"
VAL_LOG_DIR = Path("/tmp/genson-cfar-v2-2-logs/val_v2_2")

sys.path.insert(0, str(V22_DIR))

from cache_mem_model import load_physics  # noqa: E402
from compose_v2_2 import (  # noqa: E402
    BIN_DRV,
    cmd_args,
    distill_workload,
    project_from_distillate,
    run_json,
    steady_wall_stats,
    wall_binary_for,
)
from mechanism_pricing_v2_2 import (  # noqa: E402
    BIN_M1_BASE,
    BIN_M1_DAG,
    BIN_M1_EARLY,
    BIN_M5,
    BIN_MC1,
    price_mechanism_pair,
)


def sha256(p: Path) -> str:
    return hashlib.sha256(p.read_bytes()).hexdigest()


def verify_freeze_or_abort() -> dict[str, Any]:
    fp = V22_DIR / "freeze_receipt_v2_2.json"
    if not fp.exists():
        raise SystemExit("ABORT: research/v2_2/freeze_receipt_v2_2.json is missing!")
    fr = json.loads(fp.read_text(encoding="utf-8"))
    bad = []
    for rel, expected in fr.get("hashes", {}).items():
        p = REPO_ROOT / rel
        actual = sha256(p) if p.exists() else "MISSING"
        if actual != expected:
            bad.append((rel, expected[:16], actual[:16]))
    if bad:
        print("ABORT: Freeze hash mismatch(es) detected:", file=sys.stderr)
        for rel, exp, act in bad:
            print(f"  {rel}: expected={exp} actual={act}", file=sys.stderr)
        raise SystemExit(2)
    print(f"[freeze] verified {len(fr.get('hashes', {}))}/{len(fr.get('hashes', {}))} SHA-256 hashes OK.", flush=True)
    return fr


def percentile(vals: list[float], q: float) -> float:
    if not vals:
        return 0.0
    s = sorted(vals)
    pos = (len(s) - 1) * q
    lo = int(pos)
    hi = min(lo + 1, len(s) - 1)
    frac = pos - lo
    return s[lo] + (s[hi] - s[lo]) * frac


def err_summary(signed_errs: list[float], cov_flags: list[bool] | None = None) -> dict[str, Any]:
    abs_e = [abs(x) for x in signed_errs]
    out = {
        "n": len(signed_errs),
        "median": round(statistics.median(abs_e), 2) if abs_e else 0.0,
        "p75": round(percentile(abs_e, 0.75), 2),
        "p90": round(percentile(abs_e, 0.90), 2),
        "max": round(max(abs_e), 2) if abs_e else 0.0,
        "signed_median": round(statistics.median(signed_errs), 2) if signed_errs else 0.0,
    }
    if cov_flags is not None:
        out["ci95_coverage_pct"] = round(sum(1 for c in cov_flags if c) / max(len(cov_flags), 1) * 100.0, 1)
    return out


def cmd_probe() -> None:
    checks = {
        "gate_1_fidelity": PROBES_DIR / "fidelity_v2_2.json",
        "gate_2_core_branch": PROBES_DIR / "core_branch_projector_validation_v2.json",
        "gate_2_mem_alloc": PROBES_DIR / "mem_alloc_gate2_validation.json",
        "gate_2_size_ladders": PROBES_DIR / "size_ladders.json",
    }
    ok_all = True
    for name, p in checks.items():
        if not p.exists():
            print(f"[probe] MISSING {name}: {p}")
            ok_all = False
            continue
        j = json.loads(p.read_text(encoding="utf-8"))
        if name == "gate_1_fidelity":
            ok = bool(j.get("gate_1_pass"))
            print(f"[probe] {name}: pass={ok} n={len(j['anchors'])}")
        elif name == "gate_2_core_branch":
            ok = bool(j.get("gate2_hsw_pass_le_10pct"))
            print(f"[probe] {name}: pass={ok} hsw_all18={j['haswell_cbp_plus_ittage']['all_18']['median_abs_err_pct']}% hsw_ho16={j['haswell_cbp_plus_ittage']['held_out_16']['median_abs_err_pct']}%")
        elif name == "gate_2_mem_alloc":
            ok = bool(j.get("gate_2_pass_le_15pct"))
            print(f"[probe] {name}: pass={ok} all={j['gate_2_all_median_abs_pct']}% cache={j['gate_2_cache_median_abs_pct']}%")
        else:
            val = j.get("gate_2_sampling_ir_scale_median_abs_pct", 999.0)
            ok = val <= 10.0
            print(f"[probe] {name}: pass={ok} ir_scale_med={val}%")
        if not ok:
            ok_all = False
    if not ok_all:
        raise SystemExit(1)


def build_val_mechanism_specs(split: dict[str, Any]) -> list[dict[str, Any]]:
    def fb_batch(lim: int) -> int:
        return max(1, (lim + 15) // 16)

    w_by_id = {w["id"]: w for w in split["workloads"]}
    p_s70 = {**w_by_id["v22_s70_claims_pipe"], "wall_bin": str(wall_binary_for(w_by_id["v22_s70_claims_pipe"]))}
    p_s90 = {**w_by_id["v22_s90_claims_infer"], "wall_bin": str(wall_binary_for(w_by_id["v22_s90_claims_infer"]))}

    return [
        {
            "id": "pair_01_m1_early_map_s90_labels_infer",
            "family": "m1", "category": "winner_large",
            "path": "/tmp/perf-swarm-5-data/bench-data/s90.parquet", "col": "labels", "full_limit": 8919,
            "base_bin": BIN_M1_BASE, "cand_bin": BIN_M1_EARLY,
            "args_fn": lambda p, lim, r, th: ["infer", p, "labels", "labels_forced", "--limit", str(lim), "--runs", str(r), "--policy", "allow_empty"],
            "toggle": "*on_the_pool*", "merge_is_parallel": True, "n_par": 2, "threads": [1, 4],
            "expected": "win",
        },
        {
            "id": "pair_02_m1_early_map_s90_labels_cold_pipe",
            "family": "m1", "category": "winner_diluted",
            "path": "/tmp/perf-swarm-5-data/bench-data/s90.parquet", "col": "labels", "full_limit": 8919,
            "base_bin": BIN_M1_BASE, "cand_bin": BIN_M1_EARLY,
            "args_fn": lambda p, lim, r, th: ["cold_pipe", p, "labels", "labels_forced", "--limit", str(lim), "--runs", str(r), "--policy", "allow_empty"],
            "toggle": "*on_the_pool*", "merge_is_parallel": True, "n_par": 4, "threads": [1, 4],
            "is_cold_pipe": True, "expected": "win",
        },
        {
            "id": "pair_03_m1_forced_dag_v22_sitelinks_large_infer",
            "family": "m1", "category": "winner_serial_merge",
            "path": "/tmp/perf-swarm-5-v2-2-data/val_synth/v22_syn_sitelinks_large.parquet", "col": "sitelinks", "full_limit": 4000,
            "base_bin": BIN_M1_BASE, "cand_bin": BIN_M1_DAG,
            "args_fn": lambda p, lim, r, th: ["infer", p, "sitelinks", "sitelinks_forced", "--limit", str(lim), "--runs", str(r)],
            "toggle": "*on_the_pool*", "base_merge_is_parallel": True, "cand_merge_is_parallel": False, "n_par": 2, "threads": [1, 4],
            "expected": "win",
        },
        {
            "id": "pair_04_m1_early_strict_fallback_r10_desc_infer",
            "family": "m1", "category": "known_loser_fallback",
            "path": "/tmp/perf-swarm-5-data/bench-data/r10.parquet", "col": "descriptions", "full_limit": 6541,
            "base_bin": BIN_M1_BASE, "cand_bin": BIN_M1_EARLY,
            "args_fn": lambda p, lim, r, th: ["infer", p, "descriptions", "descriptions_forced", "--limit", str(lim), "--runs", str(r), "--policy", "strict"],
            "toggle": "*on_the_pool*", "merge_is_parallel": True, "n_par": 2, "threads": [1, 4],
            "expected": "loss",
        },
        {
            "id": "pair_05_m1_early_late_incompat_fallback_infer",
            "family": "m1", "category": "known_loser_late_fallback",
            "path": "/tmp/perf-swarm-5-v2-2-data/val_synth/v22_syn_late_incompat_forced.parquet", "col": "labels", "full_limit": 5000,
            "base_bin": BIN_M1_BASE, "cand_bin": BIN_M1_EARLY,
            "args_fn": lambda p, lim, r, th: ["infer", p, "labels", "labels_forced", "--limit", str(lim), "--runs", str(r), "--policy", "allow_empty"],
            "toggle": "*on_the_pool*", "merge_is_parallel": True, "n_par": 2, "threads": [1, 4],
            "expected": "loss",
        },
        {
            "id": "pair_06_m5_stream_decode_s70_claims_pipe",
            "family": "m5", "category": "winner_decode",
            "path": "/tmp/perf-swarm-5-data/bench-data/s70.parquet", "col": "claims", "full_limit": 6236,
            "base_bin": BIN_M5, "cand_bin": BIN_M5,
            "base_args_fn": lambda p, lim, r, th: ["pipe", p, "claims", "stock_strict", "/tmp/perf-swarm-5-data/schemas/claims.avsc", "--limit", str(lim), "--runs", str(r), "--hash"],
            "cand_args_fn": lambda p, lim, r, th: ["pipe", p, "claims", "m5_stream_strict", "/tmp/perf-swarm-5-data/schemas/claims.avsc", "--limit", str(lim), "--runs", str(r), "--hash"],
            "toggle": "*on_the_pool*", "f_ser": 0.01, "f_par": 0.99, "n_par": 4, "threads": [1, 4],
            "expected": "win",
        },
        {
            "id": "pair_07_m5_stream_fallback_r10_claims_pipe",
            "family": "m5", "category": "fallback_degradation",
            "path": "/tmp/perf-swarm-5-data/bench-data/r10.parquet", "col": "claims", "full_limit": 6541,
            "base_bin": BIN_M5, "cand_bin": BIN_M5,
            "base_args_fn": lambda p, lim, r, th: ["fallback", p, "claims", "/tmp/perf-swarm-5-data/schemas/claims.avsc", "--kind", "pruned", "--rate", "0.0", "--batch-mode", "--batch-rows", str(fb_batch(lim)), "--only-m5", "--limit", str(lim), "--runs", str(r)],
            "cand_args_fn": lambda p, lim, r, th: ["fallback", p, "claims", "/tmp/perf-swarm-5-data/schemas/claims.avsc", "--kind", "pruned", "--rate", "0.125", "--batch-mode", "--batch-rows", str(fb_batch(lim)), "--only-m5", "--limit", str(lim), "--runs", str(r)],
            "toggle": "*on_the_pool*", "f_ser": 0.01, "f_par": 0.99, "n_par": 1, "threads": [1, 4],
            "check_lo_parity": True, "expected": "loss",
        },
        {
            "id": "pair_08_ctor_ladder_L2_vs_L4_v22_wide_infer",
            "family": "ctor_ladder", "category": "winner_constructor",
            "path": "/tmp/perf-swarm-5-v2-2-data/val_synth/v22_syn_wide_infer.ndjson", "col": "row", "full_limit": 3000,
            "base_bin": BIN_MC1, "cand_bin": BIN_MC1,
            "base_args_fn": lambda p, lim, r, th: ["ctor", "L4_ctor_shipped_rowstates", p, "row", "default_ndjson", "--limit", str(lim), "--threads", str(th), "--runs", str(r)],
            "cand_args_fn": lambda p, lim, r, th: ["ctor", "L2_ctor_in_place_summary", p, "row", "default_ndjson", "--limit", str(lim), "--threads", str(th), "--runs", str(r)],
            "toggle": "*ctor_window*", "f_ser": 0.0, "f_par": 1.0, "n_par": 1, "threads": [1, 4],
            "expected": "win",
        },
        {
            "id": "pair_09_near_tie_L2_vs_L3_v22_narrow_infer",
            "family": "ctor_ladder", "category": "near_tie_abstention",
            "path": "/tmp/perf-swarm-5-v2-2-data/val_synth/v22_syn_narrow_infer.ndjson", "col": "row", "full_limit": 150000,
            "base_bin": BIN_MC1, "cand_bin": BIN_MC1,
            "base_args_fn": lambda p, lim, r, th: ["ctor", "L3_ctor_flat_rowstates", p, "row", "default_ndjson", "--limit", str(lim), "--threads", str(th), "--runs", str(r)],
            "cand_args_fn": lambda p, lim, r, th: ["ctor", "L2_ctor_in_place_summary", p, "row", "default_ndjson", "--limit", str(lim), "--threads", str(th), "--runs", str(r)],
            "toggle": "*ctor_window*", "f_ser": 0.0, "f_par": 1.0, "n_par": 1, "threads": [1, 4],
            "expected": "tie_or_abstain",
        },
        {
            "id": "pair_10_purge_policy_s70_claims_pipe_vs_s90_claims_infer",
            "family": "purge_contrast", "category": "allocator_purge_contrast",
            "primary_workload": p_s70,
            "contrast_workload": p_s90,
            "expected": "win_pipe_smaller_infer",
        },
    ]


def validate_workloads(split: dict[str, Any], model: dict[str, Any], stage: str, only_set: set[str] | None) -> None:
    VAL_LOG_DIR.mkdir(parents=True, exist_ok=True)
    RESULTS_DIR.mkdir(parents=True, exist_ok=True)
    workloads = split["workloads"]
    phys = model["physics_constants"]
    laws = model["frozen_laws"]

    meas_p = VAL_LOG_DIR / "val_measured_v2_2.json"
    purge_p = VAL_LOG_DIR / "val_purge_v2_2.json"
    dist_p = VAL_LOG_DIR / "val_distillates_v2_2.json"
    meas_map: dict[str, Any] = json.loads(meas_p.read_text(encoding="utf-8")) if meas_p.exists() else {}
    purge_map: dict[str, Any] = json.loads(purge_p.read_text(encoding="utf-8")) if purge_p.exists() else {}
    dist_map: dict[str, Any] = json.loads(dist_p.read_text(encoding="utf-8")) if dist_p.exists() else {}
    purge_targets = {"v22_s70_claims_pipe", "v22_s90_claims_infer", "v22_r10_claims_cold_pipe"}

    if stage in ("all", "measure"):
        for w in workloads:
            wid = w["id"]
            if only_set and wid not in only_set:
                continue
            wbin = wall_binary_for(w)
            if wid not in meas_map:
                print(f"[val-measure] {wid} (bin={wbin.name}, --runs 9) ...", flush=True)
                ms: dict[str, Any] = {}
                for th in (1, 2, 4):
                    env = {**os.environ, "RAYON_NUM_THREADS": str(th), "MIMALLOC_PURGE_DELAY": "-1"}
                    res = run_json([str(wbin), *cmd_args(w, w["full_limit"], 9)], env)
                    ms[f"{th}t"] = steady_wall_stats(res["runs"])
                meas_map[wid] = ms
                meas_p.write_text(json.dumps(meas_map, indent=2) + "\n", encoding="utf-8")
            if wid in purge_targets and wid not in purge_map:
                print(f"[val-purge] {wid} 4T default purge (--runs 9) ...", flush=True)
                env_def = {k: v for k, v in os.environ.items() if k != "MIMALLOC_PURGE_DELAY"}
                env_def["RAYON_NUM_THREADS"] = "4"
                res_d = run_json([str(wbin), *cmd_args(w, w["full_limit"], 9)], env_def)
                st_d = steady_wall_stats(res_d["runs"])
                off_ms = meas_map[wid]["4t"]["steady_ms"]
                purge_map[wid] = {
                    "wall_4t_off_ms": off_ms,
                    "wall_4t_default_ms": st_d["steady_ms"],
                    "actual_purge_delta_ms": round(st_d["steady_ms"] - off_ms, 3),
                    "default_stats": st_d,
                }
                purge_p.write_text(json.dumps(purge_map, indent=2) + "\n", encoding="utf-8")

    if stage in ("all", "distill"):
        for w in workloads:
            wid = w["id"]
            if only_set and wid not in only_set:
                continue
            if wid not in dist_map:
                print(f"[val-distill] {wid} ...", flush=True)
                dist_map[wid] = distill_workload(w, tag_prefix="val22")
                dist_p.write_text(json.dumps(dist_map, indent=2) + "\n", encoding="utf-8")

    if stage not in ("all", "eval"):
        return

    missing_m = [w["id"] for w in workloads if w["id"] not in meas_map]
    missing_d = [w["id"] for w in workloads if w["id"] not in dist_map]
    if missing_m or missing_d:
        raise RuntimeError(f"Missing val_v2_2 caches: meas={missing_m}, distill={missing_d}")

    rows_out = []
    e1, e4, es2, es4 = [], [], [], []
    cov1, cov4 = [], []
    by_family: dict[str, dict[str, list[float]]] = {}
    by_size: dict[str, dict[str, list[float]]] = {}
    by_source: dict[str, dict[str, list[float]]] = {}

    for w in workloads:
        wid = w["id"]
        pr = project_from_distillate(
            dist_map[wid], phys,
            overlap_law=laws["overlap_law"],
            fe_law=laws["fe_law"],
            predictor=laws["predictor"],
            f_4k=laws["f_4k_default"],
            purge_mode="off",
            spill_mode=laws["spill_mode"],
            par_contention=laws["par_contention"],
        )
        m1 = meas_map[wid]["1t"]
        m2 = meas_map[wid]["2t"]
        m4 = meas_map[wid]["4t"]
        p1_d, p2_d, p4_d = pr["preds"]["1t"], pr["preds"]["2t"], pr["preds"]["4t"]
        p1, p2, p4 = p1_d["pred_ms"], p2_d["pred_ms"], p4_d["pred_ms"]
        p2_sc = m1["steady_ms"] * (p2 / max(p1, 1e-6))
        p4_sc = m1["steady_ms"] * (p4 / max(p1, 1e-6))

        err1 = (p1 - m1["steady_ms"]) / m1["steady_ms"] * 100.0
        err4 = (p4 - m4["steady_ms"]) / m4["steady_ms"] * 100.0
        err2s = (p2_sc - m2["steady_ms"]) / m2["steady_ms"] * 100.0
        err4s = (p4_sc - m4["steady_ms"]) / m4["steady_ms"] * 100.0
        c1 = p1_d["ci95_lo_ms"] <= m1["steady_ms"] <= p1_d["ci95_hi_ms"]
        c4 = p4_d["ci95_lo_ms"] <= m4["steady_ms"] <= p4_d["ci95_hi_ms"]

        e1.append(err1); e4.append(err4); es2.append(err2s); es4.append(err4s)
        cov1.append(c1); cov4.append(c4)
        for grp, key in [(by_family, w["family"]), (by_size, w["size_class"]), (by_source, w["source_class"])]:
            bucket = grp.setdefault(key, {"e1": [], "e4": [], "es2": [], "es4": []})
            bucket["e1"].append(err1); bucket["e4"].append(err4); bucket["es2"].append(err2s); bucket["es4"].append(err4s)

        rows_out.append({
            "id": wid, "family": w["family"], "size_class": w["size_class"], "source_class": w["source_class"],
            "full_rows": pr["full_rows"], "full_bytes": pr["full_bytes"],
            "act_1t_ms": m1["steady_ms"], "pred_1t_ms": p1, "ci95_1t_ms": [p1_d["ci95_lo_ms"], p1_d["ci95_hi_ms"]],
            "ci95_1t_hit": c1, "err_1t_pct": round(err1, 2),
            "act_2t_ms": m2["steady_ms"], "pred_2t_sc_ms": round(p2_sc, 3), "err_2t_sc_pct": round(err2s, 2),
            "act_4t_ms": m4["steady_ms"], "pred_4t_ms": p4, "ci95_4t_ms": [p4_d["ci95_lo_ms"], p4_d["ci95_hi_ms"]],
            "ci95_4t_hit": c4, "err_4t_pct": round(err4, 2),
            "pred_4t_sc_ms": round(p4_sc, 3), "err_4t_sc_pct": round(err4s, 2),
            "cold_1t_ms": m1["cold_ms"], "iqr_1t_ms": m1["iqr_ms"], "sys_1t_ms": m1["steady_sys_ms"], "spikes_1t": m1["n_compaction_spikes"],
            "cold_4t_ms": m4["cold_ms"], "iqr_4t_ms": m4["iqr_ms"], "sys_4t_ms": m4["steady_sys_ms"], "spikes_4t": m4["n_compaction_spikes"],
            "f_ser": round(pr["f_ser"], 4), "ipc_comp": pr["ipc_composite"], "f_audit": pr["f_audit_total"],
            "peak_live_MB": pr["peak_live_MB"], "xthread_freed_MB": pr["xthread_freed_MB"],
            "f_dram_4t": p4_d["f_dram"],
        })

    s1, s4, s2s, s4s = err_summary(e1, cov1), err_summary(e4, cov4), err_summary(es2), err_summary(es4)
    g3_pass = s1["median"] <= 15.0 and s4["median"] <= 15.0 and s2s["median"] <= 10.0 and s4s["median"] <= 10.0

    def summarize_group(grp: dict[str, dict[str, list[float]]]) -> dict[str, Any]:
        return {
            k: {
                "n": len(v["e1"]),
                "med_abs_1t_pct": round(statistics.median(abs(x) for x in v["e1"]), 2),
                "med_abs_4t_pct": round(statistics.median(abs(x) for x in v["e4"]), 2),
                "med_abs_2t_scale_pct": round(statistics.median(abs(x) for x in v["es2"]), 2),
                "med_abs_4t_scale_pct": round(statistics.median(abs(x) for x in v["es4"]), 2),
            }
            for k, v in sorted(grp.items())
        }

    purge_report = {}
    for wid, pm in purge_map.items():
        pr_def = project_from_distillate(
            dist_map[wid], phys,
            overlap_law=laws["overlap_law"], fe_law=laws["fe_law"], predictor=laws["predictor"],
            f_4k=laws["f_4k_default"], purge_mode="default",
            spill_mode=laws["spill_mode"], par_contention=laws["par_contention"],
        )
        purge_report[wid] = {
            **pm,
            "xthread_freed_MB": pr_def["xthread_freed_MB"],
            "pred_purge_ms": pr_def["preds"]["4t"]["purge_ms"],
            "pred_4t_default_ms": pr_def["preds"]["4t"]["pred_ms"],
        }

    out = {
        "model_version": model["version"],
        "split_sha256": model["split_sha256"],
        "n_workloads": len(rows_out),
        "gate_3_scorecard": {
            "pass": g3_pass,
            "err_1t": s1,
            "err_4t": s4,
            "err_2t_scale": s2s,
            "err_4t_scale": s4s,
            "by_family": summarize_group(by_family),
            "by_size_class": summarize_group(by_size),
            "by_source_class": summarize_group(by_source),
        },
        "purge_contrast_4t": purge_report,
        "workloads": rows_out,
    }
    out_p = RESULTS_DIR / "val_v2_2_workloads.json"
    out_p.write_text(json.dumps(out, indent=2) + "\n", encoding="utf-8")

    tsv = ["id\tfamily\tsize\tact_1t\tpred_1t\terr_1t%\tcov1\tact_2t\terr_2t_sc%\tact_4t\tpred_4t\terr_4t%\tcov4\terr_4t_sc%\tf_ser\tipc\tspikes4t"]
    for r in rows_out:
        tsv.append(
            f"{r['id']}\t{r['family']}\t{r['size_class']}\t{r['act_1t_ms']:.1f}\t{r['pred_1t_ms']:.1f}\t{r['err_1t_pct']:+.2f}\t{r['ci95_1t_hit']}\t"
            f"{r['act_2t_ms']:.1f}\t{r['err_2t_sc_pct']:+.2f}\t{r['act_4t_ms']:.1f}\t{r['pred_4t_ms']:.1f}\t{r['err_4t_pct']:+.2f}\t{r['ci95_4t_hit']}\t"
            f"{r['err_4t_sc_pct']:+.2f}\t{r['f_ser']:.3f}\t{r['ipc_comp']:.2f}\t{r['spikes_4t']}"
        )
    out_p.with_suffix(".tsv").write_text("\n".join(tsv) + "\n", encoding="utf-8")
    print(f"\n=== Gate 3 Unseen val_v2_2 (pass={g3_pass}) ===")
    print(f"  1T: med={s1['median']}% P75={s1['p75']}% P90={s1['p90']}% max={s1['max']}% bias={s1['signed_median']:+}% cov={s1['ci95_coverage_pct']}%")
    print(f"  4T: med={s4['median']}% P75={s4['p75']}% P90={s4['p90']}% max={s4['max']}% bias={s4['signed_median']:+}% cov={s4['ci95_coverage_pct']}%")
    print(f"  2T_sc: med={s2s['median']}% | 4T_sc: med={s4s['median']}%")


def validate_mechanisms(split: dict[str, Any], model: dict[str, Any], stage: str, only_set: set[str] | None) -> None:
    VAL_LOG_DIR.mkdir(parents=True, exist_ok=True)
    RESULTS_DIR.mkdir(parents=True, exist_ok=True)
    phys = model["physics_constants"]
    laws = model["frozen_laws"]
    cfg = {
        "overlap_law": laws["overlap_law"],
        "fe_law": laws["fe_law"],
        "predictor": laws["predictor"],
        "spill_mode": laws["spill_mode"],
        "par_contention": laws["par_contention"],
        "f_4k": laws["f_4k_default"],
    }
    nb = float(model["uncertainty_and_abstention_policy"]["noise_band_pct"])
    specs = build_val_mechanism_specs(split)

    cache_p = VAL_LOG_DIR / "val_mechanisms_cache.json"
    existing: dict[str, Any] = json.loads(cache_p.read_text(encoding="utf-8")) if cache_p.exists() else {}

    if stage in ("all", "measure", "distill"):
        for sp in specs:
            sid = sp["id"]
            if only_set and sid not in only_set:
                continue
            print(f"\n[val-mech] {sid}", flush=True)
            existing[sid] = price_mechanism_pair(
                sp, phys, cfg, cache_prefix=f"val22_{sid}",
                measure_wall=True, log_root=VAL_LOG_DIR, noise_band_pct=nb,
            )
            cache_p.write_text(json.dumps(existing, indent=2) + "\n", encoding="utf-8")

    if stage not in ("all", "eval"):
        return

    missing = [sp["id"] for sp in specs if sp["id"] not in existing]
    if missing:
        raise RuntimeError(f"Missing val_v2_2 mechanism entries: {missing}")

    ordered = [existing[sp["id"]] for sp in specs]
    known_loser_ids = set(model["predeclared_gates"]["gate_4_paired_deltas"]["known_loser_ids"])

    n_outside = 0
    n_outside_sign_ok = 0
    n_non_abstain_outside = 0
    n_non_abstain_ok = 0
    n_abstain = 0
    all_hash_ok = True
    loser_rows = []
    loser_sign_ok = 0
    loser_stop_outside_ok = 0
    loser_stop_outside_total = 0

    for r in ordered:
        for th_k, v in r["by_threads"].items():
            if not v.get("exact_refinement_hash_eq", False):
                all_hash_ok = False
            dec = v["decision"]
            if dec == "INCONCLUSIVE: MEASURE":
                n_abstain += 1
            pred_d = float(v["pred_delta_pct"])
            act_d = float(v.get("act_delta_pct", 0.0))
            if abs(act_d) > nb:
                n_outside += 1
                sign_ok = (pred_d * act_d) > 0.0
                if sign_ok:
                    n_outside_sign_ok += 1
                if dec != "INCONCLUSIVE: MEASURE":
                    n_non_abstain_outside += 1
                    if sign_ok:
                        n_non_abstain_ok += 1
            if r["id"] in known_loser_ids:
                no_go = (dec != "GO (PREDICTED WIN)" and pred_d > 0.0)
                loser_rows.append({"id": r["id"], "threads": th_k, "pred_delta_pct": pred_d, "act_delta_pct": act_d, "decision": dec, "no_go_and_pos": no_go})
                if no_go:
                    loser_sign_ok += 1
                if abs(act_d) > nb and act_d > 0.0:
                    loser_stop_outside_total += 1
                    if dec == "STOP (PREDICTED LOSS)":
                        loser_stop_outside_ok += 1

    # Purge contrast check: primary pipe delta larger in magnitude than contrast infer delta
    p10 = existing["pair_10_purge_policy_s70_claims_pipe_vs_s90_claims_infer"]["by_threads"]
    p10_pipe = abs(float(p10["4t_primary_pipe"]["delta_alloc_purge_ms"]))
    p10_infer = abs(float(p10["4t_contrast_infer"]["delta_alloc_purge_ms"]))
    p10_ok = p10_pipe > p10_infer

    order_acc = (n_non_abstain_ok / max(n_non_abstain_outside, 1) * 100.0) if n_non_abstain_outside > 0 else 100.0
    all_sign_acc = (n_outside_sign_ok / max(n_outside, 1) * 100.0) if n_outside > 0 else 100.0
    losers_pct = (loser_sign_ok / max(len(loser_rows), 1) * 100.0) if loser_rows else 100.0
    losers_stop_pct = (loser_stop_outside_ok / max(loser_stop_outside_total, 1) * 100.0) if loser_stop_outside_total > 0 else 100.0
    g4_pass = (order_acc == 100.0) and (losers_pct == 100.0) and all_hash_ok and p10_ok

    scorecard = {
        "pass": g4_pass,
        "noise_band_pct": nb,
        "n_pairs": len(ordered),
        "outside_noise_band_ordering_acc_pct": round(order_acc, 2),
        "non_abstained_outside_noise_total": n_non_abstain_outside,
        "non_abstained_outside_noise_ok": n_non_abstain_ok,
        "all_outside_noise_sign_acc_pct": round(all_sign_acc, 2),
        "all_outside_noise_total": n_outside,
        "known_losers_sign_loss_pct": round(losers_pct, 2),
        "known_losers_outside_noise_stop_pct": round(losers_stop_pct, 2),
        "known_losers_detail": loser_rows,
        "pair_10_purge_contrast_pass": p10_ok,
        "abstention_count": n_abstain,
        "hash_parity_all_pass": all_hash_ok,
    }
    out_p = RESULTS_DIR / "val_v2_2_mechanisms.json"
    out_p.write_text(json.dumps({"model_version": model["version"], "gate_4_scorecard": scorecard, "mechanisms": ordered}, indent=2) + "\n", encoding="utf-8")

    tsv = ["id\tthreads\tpred_delta%\tci_lo%\tci_hi%\tact_delta%\td_ctor_ms\td_cons_ms\td_fb_ms\td_mem_purge_ms\tdecision\tpar_surv\thash_eq"]
    for r in ordered:
        for th_k, v in r["by_threads"].items():
            tsv.append(
                f"{r['id']}\t{th_k}\t{v['pred_delta_pct']:+.2f}\t{v['ci95_delta_pct'][0]:+.2f}\t{v['ci95_delta_pct'][1]:+.2f}\t"
                f"{v.get('act_delta_pct', 0.0):+.2f}\t{v['delta_constructor_ms']:+.2f}\t{v['delta_consumer_ms']:+.2f}\t"
                f"{v['delta_fallback_ms']:+.2f}\t{v['delta_alloc_purge_ms']:+.2f}\t{v['decision']}\t{r['parallel_survival_ratio']}\t{v['exact_refinement_hash_eq']}"
            )
    out_p.with_suffix(".tsv").write_text("\n".join(tsv) + "\n", encoding="utf-8")
    print(f"\n=== Gate 4 Unseen Mechanisms (pass={g4_pass}) ===")
    print(f"  ordering_acc(non-abstain, >{nb}%): {order_acc:.1f}% ({n_non_abstain_ok}/{n_non_abstain_outside})")
    print(f"  known_losers_no_go_pos: {losers_pct:.1f}% ({loser_sign_ok}/{len(loser_rows)}) | stop_outside: {losers_stop_pct:.1f}%")
    print(f"  pair_10_purge_contrast: {p10_ok} (pipe={p10_pipe:.1f}ms vs infer={p10_infer:.1f}ms) | abstain={n_abstain} | hash_eq_all={all_hash_ok}")


def main() -> None:
    ap = argparse.ArgumentParser(description="CFAR v2.2 one-command pipeline")
    ap.add_argument("action", choices=("probe", "distill", "project", "validate", "audit", "all"))
    ap.add_argument("--part", choices=("all", "workloads", "mechanisms"), default="all")
    ap.add_argument("--stage", choices=("all", "measure", "distill", "eval"), default="all")
    ap.add_argument("--only", default=None)
    ap.add_argument("--workload", default=None, help="JSON file describing a single workload for distill")
    ap.add_argument("--distillate", default=None, help="JSON distillate bundle for project")
    ap.add_argument("--out", default=None)
    args = ap.parse_args()
    only_set = set(args.only.split(",")) if args.only else None

    if args.action == "probe":
        cmd_probe()
    elif args.action == "distill":
        if not args.workload:
            raise SystemExit("--workload <json> required")
        w = json.loads(Path(args.workload).read_text(encoding="utf-8"))
        d = distill_workload(w, tag_prefix="cli")
        out_p = Path(args.out) if args.out else Path(f"/tmp/{w['id']}_distillate.json")
        out_p.write_text(json.dumps(d, indent=2) + "\n", encoding="utf-8")
        print(f"Wrote {out_p}")
    elif args.action == "project":
        if not args.distillate:
            raise SystemExit("--distillate <json> required")
        model = json.loads((V22_DIR / "model_v2_2.json").read_text(encoding="utf-8"))
        d = json.loads(Path(args.distillate).read_text(encoding="utf-8"))
        laws = model["frozen_laws"]
        pr = project_from_distillate(
            d, model["physics_constants"],
            overlap_law=laws["overlap_law"], fe_law=laws["fe_law"], predictor=laws["predictor"],
            f_4k=laws["f_4k_default"], purge_mode="off",
            spill_mode=laws["spill_mode"], par_contention=laws["par_contention"],
        )
        print(json.dumps(pr, indent=2))
    elif args.action == "validate":
        verify_freeze_or_abort()
        split = json.loads((V22_DIR / "split_v2_2.json").read_text(encoding="utf-8"))
        model = json.loads((V22_DIR / "model_v2_2.json").read_text(encoding="utf-8"))
        if args.part in ("all", "workloads"):
            validate_workloads(split, model, args.stage, only_set)
        if args.part in ("all", "mechanisms"):
            validate_mechanisms(split, model, args.stage, only_set)
    elif args.action == "audit":
        import audit_v2_2
        audit_v2_2.main()
    elif args.action == "all":
        cmd_probe()
        verify_freeze_or_abort()
        split = json.loads((V22_DIR / "split_v2_2.json").read_text(encoding="utf-8"))
        model = json.loads((V22_DIR / "model_v2_2.json").read_text(encoding="utf-8"))
        validate_workloads(split, model, "all", None)
        validate_mechanisms(split, model, "all", None)
        import audit_v2_2
        audit_v2_2.main()


if __name__ == "__main__":
    main()
