#!/usr/bin/env python3
"""Stage 2: Mechanistic CFAR performance interface evaluation (calibration vs unseen validation).

ZERO corpus-dependent coefficients and ZERO wall-time regression fits.
Refuses to run if `manifest.json` or `frozen_physics.json` SHA-256 differs from `freeze_receipt.json`.
"""

from __future__ import annotations

import hashlib
import json
import os
import re
import statistics
import subprocess
import sys
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]
IFACE_DIR = REPO_ROOT / "research" / "interface"
RESULTS_DIR = IFACE_DIR / "results"
OUT_LOGS = Path("/tmp/genson-cfar-logs")

BIN_BASE = Path("/tmp/perf-swarm-5-target-base/release/examples/cost_bench")
BIN_DRV = Path("/tmp/genson-cfar-target-wt/release/examples/distill_driver")
BIN_DRV_ALLOC = Path("/tmp/genson-cfar-target-wt-alloc/release/examples/distill_driver")
BIN_PROJ = Path("/tmp/genson-cfar-target-proj/release/projectors")


def sha256(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def verify_freeze() -> tuple[dict, dict]:
    rec = json.loads((IFACE_DIR / "freeze_receipt.json").read_text(encoding="utf-8"))
    man_p = IFACE_DIR / "manifest.json"
    fp_p = IFACE_DIR / "frozen_physics.json"
    assert sha256(man_p) == rec["manifest_sha256"], "manifest.json SHA mismatch vs freeze_receipt.json!"
    assert sha256(fp_p) == rec["frozen_physics_sha256"], "frozen_physics.json SHA mismatch vs freeze_receipt.json!"
    return json.loads(man_p.read_text(encoding="utf-8")), json.loads(fp_p.read_text(encoding="utf-8"))


def run_json(cmd: list[str], env: dict[str, str]) -> dict:
    out = subprocess.check_output(cmd, env=env, text=True)
    for line in reversed(out.splitlines()):
        line = line.strip()
        if line.startswith("{") and line.endswith("}"):
            return json.loads(line)
    raise RuntimeError(f"No JSON line in {cmd}:\n{out}")


def cmd_args(w: dict, limit: int, runs: int, path_override: str | None = None, sched: Path | None = None, alloc: Path | None = None) -> list[str]:
    args = [w["cmd"], path_override or w["path"], w["col"], w["mode"]]
    if w["cmd"] == "pipe":
        args.append(w["avsc"])
    args += ["--limit", str(limit), "--runs", str(runs)]
    if sched is not None:
        args += ["--sched", str(sched)]
    if alloc is not None:
        args += ["--alloc", str(alloc)]
    return args


def med_warm(runs: list[dict], field: str) -> float:
    w = runs[1:] if len(runs) > 1 else runs
    return float(statistics.median(r[field] for r in w))


SCHEMA_FIXED_STAGES = ("write_schema", "rewrite", "materialise", "reorder", "avro")


def parse_cg_totals_and_fixed(cg_file: Path) -> tuple[dict[str, int], dict[str, int]]:
    out = subprocess.check_output(
        ["callgrind_annotate", "--inclusive=yes", "--threshold=99.5", str(cg_file)],
        text=True,
    )
    cols = ["Ir"]
    for line in out.splitlines():
        if line.strip().startswith("Ir") and "Dr" in line:
            cols = line.strip().split()
            break
    totals: dict[str, int] = {}
    fixed: dict[str, int] = {c: 0 for c in cols}
    for line in out.splitlines():
        if "PROGRAM TOTALS" in line:
            cleaned = re.sub(r"\([^)]*\)", "", line).replace("PROGRAM TOTALS", "")
            vals = [int(x.replace(",", "")) for x in cleaned.split() if re.fullmatch(r"[\d,]+", x)]
            totals = {c: vals[i] for i, c in enumerate(cols) if i < len(vals)}
            continue
        # Match top-level inclusive stage lines ending with binary bracket tag
        if "[/tmp/perf-swarm-5-target-base" in line:
            for st in SCHEMA_FIXED_STAGES:
                if f"genson_core::phase::{st}::" in line:
                    before = line.split("/", 1)[0]
                    cleaned = re.sub(r"\([^)]*\)", "", before)
                    toks = cleaned.split()
                    for i, c in enumerate(cols):
                        if i < len(toks) and toks[i] != ".":
                            try:
                                fixed[c] += int(toks[i].replace(",", ""))
                            except ValueError:
                                pass
                    break
    return totals, fixed


def parse_parallel_alloc(sched_path: Path, alloc_path: Path | None = None) -> dict:
    cmd = [str(BIN_PROJ), "parallel-alloc", "--sched", str(sched_path)]
    if alloc_path and alloc_path.exists():
        cmd += ["--alloc", str(alloc_path)]
    txt = subprocess.check_output(cmd, text=True)
    stages = {}
    summary = {}
    in_summary = False
    for line in txt.splitlines():
        if line.startswith("#") or not line.strip():
            continue
        if line.startswith("--- critical path"):
            in_summary = True
            continue
        parts = line.split("\t")
        if in_summary and len(parts) >= 2:
            try:
                summary[parts[0]] = float(parts[1])
            except ValueError:
                pass
        elif not in_summary and parts[0] != "stage" and len(parts) >= 11:
            span = float(parts[1])
            if span > 0 or int(parts[8]) > 0:
                stages[parts[0]] = {
                    "span_us": span,
                    "task_sum_us": float(parts[2]),
                    "workers": int(parts[3]),
                    "tasks": int(parts[4]),
                    "imbalance": float(parts[5]),
                    "proj_us": float(parts[7]),
                    "allocs": int(parts[8]),
                    "alloc_MB": float(parts[9]),
                    "peak_MB": float(parts[10]),
                }
    return {"stages": stages, "summary": summary}


def pct_err(pred: float, actual: float) -> float:
    return (pred - actual) / max(actual, 1e-9) * 100.0


def cg_cache_valid(cg_file: Path, expected_path: str, expected_limit: int) -> bool:
    if not (cg_file.exists() and cg_file.stat().st_size > 1000):
        return False
    cmd_line = None
    has_nonzero_totals = False
    try:
        with cg_file.open("r", encoding="utf-8", errors="replace") as f:
            for line in f:
                if line.startswith("cmd:") and cmd_line is None:
                    cmd_line = line
                elif line.startswith("totals:"):
                    vals = [int(x) for x in line.split()[1:] if x.isdigit()]
                    if vals and vals[0] > 0:
                        has_nonzero_totals = True
    except OSError:
        return False
    if not cmd_line or not has_nonzero_totals:
        return False
    return (expected_path in cmd_line) and (f"--limit {expected_limit}" in cmd_line)


def eval_workload(w: dict, c: dict[str, float]) -> tuple[dict, list[dict], dict | None]:
    wid = w["id"]
    print(f"\n=== {wid} ({w['family']}, full_limit={w['full_limit']}) ===", flush=True)

    envs = {
        t: {**os.environ, "RAYON_NUM_THREADS": str(t), "MIMALLOC_PURGE_DELAY": "-1"}
        for t in (1, 2, 4)
    }

    # 1. Unmodified 7b97888 cost_bench wall at 1T, 2T, 4T (5 runs, warm median)
    b1 = run_json([str(BIN_BASE), *cmd_args(w, w["full_limit"], 5)], envs[1])
    b2 = run_json([str(BIN_BASE), *cmd_args(w, w["full_limit"], 5)], envs[2])
    b4 = run_json([str(BIN_BASE), *cmd_args(w, w["full_limit"], 5)], envs[4])

    full_rows = b1["rows"]
    full_bytes = b1["bytes"]
    actual_1t = med_warm(b1["runs"], "wall") * 1000.0
    actual_2t = med_warm(b2["runs"], "wall") * 1000.0
    actual_4t = med_warm(b4["runs"], "wall") * 1000.0
    minflt_1t = med_warm(b1["runs"], "minflt")
    minflt_4t = med_warm(b4["runs"], "minflt")

    # 2. Separate purge delta check (MIMALLOC_PURGE_DELAY unset/default vs -1) on large workloads
    purge_row = None
    if actual_4t >= 50.0:
        env4_def = {k: v for k, v in os.environ.items() if k != "MIMALLOC_PURGE_DELAY"}
        env4_def["RAYON_NUM_THREADS"] = "4"
        b4_def = run_json([str(BIN_BASE), *cmd_args(w, w["full_limit"], 5)], env4_def)
        def_ms = med_warm(b4_def["runs"], "wall") * 1000.0
        purge_row = {
            "id": wid,
            "wall_4t_purge_off_ms": round(actual_4t, 3),
            "wall_4t_purge_default_ms": round(def_ms, 3),
            "purge_delta_ms": round(def_ms - actual_4t, 3),
            "purge_delta_pct": round(pct_err(def_ms, actual_4t), 2),
        }

    # 3. sched 1 at 1T, 2T, 4T + alloc 1 (separate binary) at 1T & 4T
    sched1 = OUT_LOGS / f"iface.{wid}.1t.sched"
    sched2 = OUT_LOGS / f"iface.{wid}.2t.sched"
    sched4 = OUT_LOGS / f"iface.{wid}.4t.sched"
    alloc1 = OUT_LOGS / f"iface.{wid}.1t.alloc"
    alloc4 = OUT_LOGS / f"iface.{wid}.4t.alloc"

    run_json([str(BIN_DRV), *cmd_args(w, w["full_limit"], 2, sched=sched1)], envs[1])
    run_json([str(BIN_DRV), *cmd_args(w, w["full_limit"], 2, sched=sched2)], envs[2])
    run_json([str(BIN_DRV), *cmd_args(w, w["full_limit"], 2, sched=sched4)], envs[4])
    run_json([str(BIN_DRV_ALLOC), *cmd_args(w, w["full_limit"], 2, alloc=alloc1)], envs[1])
    run_json([str(BIN_DRV_ALLOC), *cmd_args(w, w["full_limit"], 2, alloc=alloc4)], envs[4])

    pa1 = parse_parallel_alloc(sched1, alloc1)
    pa2 = parse_parallel_alloc(sched2, None)
    pa4 = parse_parallel_alloc(sched4, alloc4)

    # 4. Callgrind on cg_path/cg_limit (reuse only complete, provenance-matched cache!)
    cg_file = Path(w["cg_cache"]) if w.get("cg_cache") else (OUT_LOGS / f"cg.iface.{wid}.out")
    if not cg_cache_valid(cg_file, w["cg_path"], w["cg_limit"]):
        if cg_file.exists():
            print(f"  [cache] invalid/stale Callgrind cache {cg_file.name}; regenerating for --limit {w['cg_limit']}", flush=True)
            cg_file.unlink()
        subprocess.check_call(
            [
                "valgrind", "--tool=callgrind", "--cache-sim=yes", "--branch-sim=yes",
                "--D1=32768,8,64", "--LL=262144,4,64",
                "--collect-atstart=no", "--toggle-collect=*on_the_pool*",
                f"--callgrind-out-file={cg_file}",
                str(BIN_BASE), *cmd_args(w, w["cg_limit"], 1, path_override=w["cg_path"]),
            ],
            env=envs[1], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
        )
    cg, cg_fixed = parse_cg_totals_and_fixed(cg_file)
    assert cg.get("Ir", 0) > 0, f"Zero Callgrind Ir for {wid}"
    cg_meta = run_json([str(BIN_BASE), *cmd_args(w, w["cg_limit"], 1, path_override=w["cg_path"])], envs[1])
    cg_bytes = max(cg_meta["bytes"], 1)
    scale = full_bytes / cg_bytes

    def scale_stage_aware(k: str) -> float:
        tot = float(cg.get(k, 0))
        fix = float(cg_fixed.get(k, 0)) if w["family"] == "infer" else 0.0
        row_part = max(0.0, tot - fix)
        return row_part * scale + fix

    ir = scale_stage_aware("Ir")
    d1m = (scale_stage_aware("D1mr") + scale_stage_aware("D1mw"))
    dlm = (scale_stage_aware("DLmr") + scale_stage_aware("DLmw"))
    bcm = scale_stage_aware("Bcm")
    bim = scale_stage_aware("Bim")

    # 5. Pure mechanistic predictions (ZERO wall-time fit!)
    ghz = c["ghz"]
    ipc_comp = c["ipc_comp_pipe"] if w["family"] == "pipe" else c["ipc_comp_infer"]
    cyc_to_ms = 1.0 / (ghz * 1e6)

    t_core_ms = (ir / ipc_comp) * cyc_to_ms
    t_branch_ms = ((bcm + bim) * c["branch_mispredict_cyc"]) * cyc_to_ms
    t_cache_ms = (max(0.0, d1m - dlm) * c["l2_cyc"] + dlm * c["l3_cyc"]) / c["mlp_kernel"] * cyc_to_ms
    t_fault_ms = (minflt_1t * c["minflt_us"]) / 1e3
    # Haswell OoO roofline overlap (matching `projectors compute`):
    pred_1t_ms = max(t_core_ms + t_branch_ms, t_cache_ms) + t_fault_ms

    # Sensitivity: what if peak_live_MB > 45 MiB forces DLm to pay DRAM/EPT latency?
    peak_live_4t_mb = pa4["summary"].get("peak_live_MB", 0.0)
    total_alloc_4t_mb = pa4["summary"].get("total_alloc_MB", 0.0)
    total_allocs_1t = sum(s["allocs"] for s in pa1["stages"].values())
    total_allocs_4t = sum(s["allocs"] for s in pa4["stages"].values())
    t_alloc_attr_1t_ms = (total_allocs_1t * c["alloc_ns_1t"]) / 1e6
    t_alloc_attr_4t_ms = (total_allocs_4t * c["alloc_ns_4t"]) / 1e6

    if peak_live_4t_mb > 45.0:
        t_cache_dram_ms = (max(0.0, d1m - dlm) * c["l2_cyc"] + dlm * c["dram_cyc"]) / c["mlp_kernel"] * cyc_to_ms
    else:
        t_cache_dram_ms = t_cache_ms
    pred_1t_dram_ms = max(t_core_ms + t_branch_ms, t_cache_dram_ms) + t_fault_ms

    # Serial vs parallel fraction from sched 1 (handles partially-parallel stages like merge_forced_rows!)
    par_stage_names = {name for name, st in pa4["stages"].items() if st["workers"] > 1 or st["tasks"] > 1}
    ser_1t_us = 0.0
    par_1t_us = 0.0
    for name, st1 in pa1["stages"].items():
        sp1 = st1["span_us"]
        if name in par_stage_names:
            ts1 = st1["task_sum_us"]
            p_part = min(sp1, ts1) if ts1 > 0 else sp1
            s_part = max(0.0, sp1 - p_part)
            par_1t_us += p_part
            ser_1t_us += s_part
        else:
            ser_1t_us += sp1
    tot_1t_us = max(ser_1t_us + par_1t_us, 1.0)
    f_ser = ser_1t_us / tot_1t_us
    f_par = par_1t_us / tot_1t_us

    # Weighted LPT imbalance over parallel stages at 2T & 4T
    def weighted_imb(pa: dict) -> float:
        num = sum(st["span_us"] * st["imbalance"] for name, st in pa["stages"].items() if name in par_stage_names)
        den = sum(st["span_us"] for name, st in pa["stages"].items() if name in par_stage_names)
        return (num / den) if den > 0 else 1.0

    imb_2t = weighted_imb(pa2)
    imb_4t = weighted_imb(pa4)
    barrier_ms = (len(par_stage_names) * c["rayon_barrier_us"]) / 1e3

    # Pure from-scratch 4T prediction (hardware 1T + sched 1 serial/par split + LPT + SMT + barrier)
    pred_4t_hw_ms = pred_1t_ms * (f_ser + f_par * imb_4t / (4.0 * c["smt_eff_4t"])) + barrier_ms
    # Parallel-scaling-only predictions (measured 1T wall -> 2T & 4T via LPT + SMT + barrier)
    pred_2t_scale_ms = actual_1t * (f_ser + f_par * imb_2t / (2.0 * c["smt_eff_2t"])) + barrier_ms
    pred_4t_scale_ms = actual_1t * (f_ser + f_par * imb_4t / (4.0 * c["smt_eff_4t"])) + barrier_ms

    # Collect per-stage attribution rows
    raw_mb = full_bytes / (1024.0 * 1024.0)
    stage_rows = []
    for sname, st in pa4["stages"].items():
        stage_rows.append({
            "workload": wid,
            "stage": sname,
            "mode": "parallel" if sname in par_stage_names else "serial",
            "workers": st["workers"],
            "span_4t_ms": round(st["span_us"] / 1e3, 3),
            "imbalance": round(st["imbalance"], 3),
            "allocs": st["allocs"],
            "alloc_MB": round(st["alloc_MB"], 2),
            "peak_MB": round(st["peak_MB"], 2),
            "alloc_ratio": round(st["alloc_MB"] / max(raw_mb, 1e-6), 2),
        })

    rec = {
        "id": wid,
        "family": w["family"],
        "cmd": w["cmd"],
        "mode": w["mode"],
        "cg_rows": cg_meta["rows"],
        "cg_bytes": cg_bytes,
        "full_rows": full_rows,
        "full_bytes": full_bytes,
        "scale_x": round(scale, 2),
        "raw_MB": round(raw_mb, 3),
        "actual_1t_ms": round(actual_1t, 3),
        "actual_2t_ms": round(actual_2t, 3),
        "actual_4t_ms": round(actual_4t, 3),
        "speedup_4t": round(actual_1t / max(actual_4t, 1e-6), 3),
        "pred_1t_ms": round(pred_1t_ms, 3),
        "err_1t_pct": round(pct_err(pred_1t_ms, actual_1t), 2),
        "pred_1t_dram_ms": round(pred_1t_dram_ms, 3),
        "err_1t_dram_pct": round(pct_err(pred_1t_dram_ms, actual_1t), 2),
        "pred_4t_hw_ms": round(pred_4t_hw_ms, 3),
        "err_4t_hw_pct": round(pct_err(pred_4t_hw_ms, actual_4t), 2),
        "pred_2t_scale_ms": round(pred_2t_scale_ms, 3),
        "err_2t_scale_pct": round(pct_err(pred_2t_scale_ms, actual_2t), 2),
        "pred_4t_scale_ms": round(pred_4t_scale_ms, 3),
        "err_4t_scale_pct": round(pct_err(pred_4t_scale_ms, actual_4t), 2),
        "components_1t_ms": {
            "core": round(t_core_ms, 3),
            "branch": round(t_branch_ms, 3),
            "cache_l2_l3": round(t_cache_ms, 3),
            "fault": round(t_fault_ms, 3),
            "alloc_churn_attr_only": round(t_alloc_attr_1t_ms, 3),
            "alloc_churn_4t_attr_only": round(t_alloc_attr_4t_ms, 3),
        },
        "parallel": {
            "f_ser": round(f_ser, 4),
            "f_par": round(f_par, 4),
            "imb_2t": round(imb_2t, 3),
            "imb_4t": round(imb_4t, 3),
            "par_stages": sorted(par_stage_names),
        },
        "alloc": {
            "allocs_1t": total_allocs_1t,
            "allocs_4t": total_allocs_4t,
            "total_alloc_MB": round(total_alloc_4t_mb, 2),
            "peak_live_MB": round(peak_live_4t_mb, 2),
            "alloc_ratio": round(total_alloc_4t_mb / max(raw_mb, 1e-6), 2),
        },
        "scaled_counters": {
            "Ir": round(ir),
            "D1m": round(d1m),
            "DLm": round(dlm),
            "Bcm": round(bcm),
            "Bim": round(bim),
            "minflt_1t": minflt_1t,
            "minflt_4t": minflt_4t,
        },
    }
    print(
        f"  1T: act={actual_1t:.1f}ms pred={pred_1t_ms:.1f}ms ({rec['err_1t_pct']:+.1f}%) "
        f"[core={t_core_ms:.1f} br={t_branch_ms:.1f} cache={t_cache_ms:.1f} flt={t_fault_ms:.1f}]",
        flush=True,
    )
    print(
        f"  4T: act={actual_4t:.1f}ms pred_hw={pred_4t_hw_ms:.1f}ms ({rec['err_4t_hw_pct']:+.1f}%) "
        f"pred_sc={pred_4t_scale_ms:.1f}ms ({rec['err_4t_scale_pct']:+.1f}%) "
        f"2T: act={actual_2t:.1f}ms sc={pred_2t_scale_ms:.1f}ms ({rec['err_2t_scale_pct']:+.1f}%) "
        f"alloc={total_alloc_4t_mb:.1f}MB (peak {peak_live_4t_mb:.1f}MB, {rec['alloc']['alloc_ratio']:.1f}x)",
        flush=True,
    )
    return rec, stage_rows, purge_row


def write_split(split: str, rows: list[dict], summary_stats: dict) -> None:
    tsv_lines = [
        "id\tfamily\tactual_1t_ms\tpred_1t_ms\terr_1t_pct\tactual_2t_ms\tpred_2t_scale_ms\terr_2t_scale_pct\t"
        "actual_4t_ms\tpred_4t_hw_ms\terr_4t_hw_pct\tpred_4t_scale_ms\terr_4t_scale_pct\t"
        "speedup_4t\tf_ser\tt_core_ms\tt_br_ms\tt_cache_ms\tt_flt_ms\tt_alloc_attr_ms\talloc_MB\tpeak_MB\talloc_ratio"
    ]
    for r in rows:
        cp = r["components_1t_ms"]
        tsv_lines.append(
            f"{r['id']}\t{r['family']}\t{r['actual_1t_ms']:.3f}\t{r['pred_1t_ms']:.3f}\t{r['err_1t_pct']:.2f}\t"
            f"{r['actual_2t_ms']:.3f}\t{r['pred_2t_scale_ms']:.3f}\t{r['err_2t_scale_pct']:.2f}\t"
            f"{r['actual_4t_ms']:.3f}\t{r['pred_4t_hw_ms']:.3f}\t{r['err_4t_hw_pct']:.2f}\t"
            f"{r['pred_4t_scale_ms']:.3f}\t{r['err_4t_scale_pct']:.2f}\t"
            f"{r['speedup_4t']:.3f}\t{r['parallel']['f_ser']:.4f}\t"
            f"{cp['core']:.3f}\t{cp['branch']:.3f}\t{cp['cache_l2_l3']:.3f}\t{cp['fault']:.3f}\t{cp['alloc_churn_attr_only']:.3f}\t"
            f"{r['alloc']['total_alloc_MB']:.2f}\t{r['alloc']['peak_live_MB']:.2f}\t{r['alloc']['alloc_ratio']:.2f}"
        )
    (RESULTS_DIR / f"{split}_results.tsv").write_text("\n".join(tsv_lines) + "\n", encoding="utf-8")
    (RESULTS_DIR / f"{split}_results.json").write_text(
        json.dumps({"split": split, "summary": summary_stats, "workloads": rows}, indent=2) + "\n",
        encoding="utf-8",
    )


def summarize(rows: list[dict]) -> dict:
    def stats_for(key: str) -> dict:
        errs = [abs(r[key]) for r in rows]
        signed = [r[key] for r in rows]
        return {
            "median_abs_pct": round(statistics.median(errs), 2),
            "max_abs_pct": round(max(errs), 2),
            "median_signed_pct": round(statistics.median(signed), 2),
        }
    return {
        "n": len(rows),
        "err_1t_hw": stats_for("err_1t_pct"),
        "err_1t_dram_sens": stats_for("err_1t_dram_pct"),
        "err_4t_hw": stats_for("err_4t_hw_pct"),
        "err_2t_scale": stats_for("err_2t_scale_pct"),
        "err_4t_scale": stats_for("err_4t_scale_pct"),
    }


def main() -> None:
    RESULTS_DIR.mkdir(parents=True, exist_ok=True)
    OUT_LOGS.mkdir(parents=True, exist_ok=True)
    manifest, fp = verify_freeze()
    c = {k: float(v["value"]) for k, v in fp["constants"].items()}

    split_arg = "cal"
    if "--split" in sys.argv:
        split_arg = sys.argv[sys.argv.index("--split") + 1]
    splits = ["cal", "val"] if split_arg == "all" else [split_arg]

    stage_path = RESULTS_DIR / "stage_attribution.tsv"
    purge_path = RESULTS_DIR / "purge_delta.tsv"
    all_stages = []
    all_purge = []

    for sp in splits:
        key = "calibration" if sp == "cal" else "validation"
        rows = []
        for w in manifest[key]:
            rec, st_rows, p_row = eval_workload(w, c)
            rows.append(rec)
            all_stages.extend(st_rows)
            if p_row:
                all_purge.append(p_row)
        sm = summarize(rows)
        write_split(sp, rows, sm)
        print(f"\n>>> SPLIT {sp} SUMMARY: {json.dumps(sm)}", flush=True)

    # Append or rewrite stage_attribution & purge_delta cleanly by loading existing rows from the other split
    def merge_tsv(path: Path, header: str, new_rows: list[dict], fields: list[str]) -> None:
        kept = []
        new_ids = {r.get("workload") or r.get("id") for r in new_rows}
        if path.exists():
            for ln in path.read_text(encoding="utf-8").splitlines()[1:]:
                if ln.strip() and ln.split("\t")[0] not in new_ids:
                    kept.append(ln)
        for r in new_rows:
            kept.append("\t".join(str(r[f]) for f in fields))
        path.write_text(header + "\n" + "\n".join(kept) + "\n", encoding="utf-8")

    merge_tsv(
        stage_path,
        "workload\tstage\tmode\tworkers\tspan_4t_ms\timbalance\tallocs\talloc_MB\tpeak_MB\talloc_ratio",
        all_stages,
        ["workload", "stage", "mode", "workers", "span_4t_ms", "imbalance", "allocs", "alloc_MB", "peak_MB", "alloc_ratio"],
    )
    if all_purge:
        merge_tsv(
            purge_path,
            "id\twall_4t_purge_off_ms\twall_4t_purge_default_ms\tpurge_delta_ms\tpurge_delta_pct",
            all_purge,
            ["id", "wall_4t_purge_off_ms", "wall_4t_purge_default_ms", "purge_delta_ms", "purge_delta_pct"],
        )


if __name__ == "__main__":
    main()
