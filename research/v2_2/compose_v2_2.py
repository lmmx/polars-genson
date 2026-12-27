#!/usr/bin/env python3
"""Peer 4: CFAR v2.2 Whole-Call 1T/2T/4T Composition Engine.

Decision B hybrid distillate apparatus (keeps research/distillate + research/projectors
as primary apparatus on EVERY workload while bounding per-workload runtime to ~1-2 min):
  1. Stratified (S_lo, S_hi) slices (|B/row skew| <= 5%) + exact corpus chunk byte weights.
  2. Callgrind (L1=32K/L2=256K 8-way, branch-sim) on S_lo & S_hi for differential
     fixed-vs-linear scaling of Ir, L1m, L2m (and schema-fixed stages).
  3. Budgeted real Lackey (--vex-guest-chase=no --trace-mem=yes) -> distillate lackey-stdin
     --binary -> dstl 1 -> projectors cache --machine genson-vm-v2-2 on S_dist (<= 25M Ir)
     for per-stage HaswellCbp/TAGE/ITTAGE/RSB, macro-fusion, taken branches, and 10 MiB L3m/L2m.
  4. Full-coverage llvm-mca-18 core audit (core_audit_v2_2.py) on S_hi.
  5. Tiny-slice sched/alloc on (S_lo, S_hi) at 1T & 4T ONLY for stage parallelism,
     peak_live_MB(full), and cross_thread_freed_MB(full).

ZERO wall-time regression fits or corpus-dependent knobs.
"""

from __future__ import annotations

import hashlib
import json
import math
import os
import re
import statistics
import subprocess
import sys
from pathlib import Path
from typing import Any

REPO_ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPO_ROOT / "research" / "v2_2"))

from cache_mem_model import combine_overlap, load_physics, purge_tax_ms, stage_core_branch_ms, stage_mem_ms  # noqa: E402
from core_audit_v2_2 import audit_binary_profile  # noqa: E402
from stratified_sample import (  # noqa: E402
    _load_all_rows,
    differential_scale_counter,
    materialize_stratified_pair,
    stratified_indices,
)

import polars as pl  # noqa: E402

BIN_BASE = Path("/tmp/perf-swarm-5-target-base/release/examples/cost_bench")
BIN_DRV = Path("/tmp/genson-cfar-target-wt/release/examples/distill_driver")
BIN_DRV_ALLOC = Path("/tmp/genson-cfar-target-wt-alloc/release/examples/distill_driver")
BIN_DIST = Path("/tmp/genson-cfar-target-dist/release/distillate")
BIN_PROJ = Path("/tmp/genson-cfar-target-proj/release/projectors")

SCHEMA_FIXED_STAGES = ("write_schema", "rewrite", "materialise", "reorder", "avro")
S_DIST_IR_BUDGET = 15_000_000

SLICE_DIR = Path("/tmp/genson-cfar-v2-2-slices/compose_r2")
LOG_DIR = Path("/tmp/genson-cfar-v2-2-logs/compose")


def lpt_imbalance(weights: list[int], p: int) -> float:
    if p <= 1 or not weights:
        return 1.0
    total = float(sum(weights))
    if total <= 0:
        return 1.0
    loads = [0.0] * p
    for w in sorted(weights, reverse=True):
        idx = min(range(p), key=loads.__getitem__)
        loads[idx] += float(w)
    makespan = max(loads)
    return makespan / (total / p)


def rayon_ws_imbalance(weights: list[int], p: int) -> float:
    """Simulate Rayon par_chunks contiguous bisection + steal-from-rightmost on 4*P chunks."""
    if p <= 1 or not weights:
        return 1.0
    n = len(weights)
    tot = float(sum(weights))
    if tot <= 0:
        return 1.0
    deques = [[float(w) for w in weights[(i * n) // p : ((i + 1) * n) // p]] for i in range(p)]
    finish = [deques[i].pop(0) if deques[i] else 0.0 for i in range(p)]
    while any(deques):
        w_idx = min(range(p), key=finish.__getitem__)
        if deques[w_idx]:
            finish[w_idx] += deques[w_idx].pop(0)
        else:
            v = max((j for j in range(p) if deques[j]), key=lambda j: sum(deques[j]))
            finish[w_idx] += deques[v].pop()
    return max(finish) / (tot / p)


COST_BENCH_MODES = {
    "default_ndjson", "default_avro", "unify_maps",
    "claims_infer", "claims_strict", "claims_nonstrict",
    "map_labels", "map_descriptions", "sitelinks_forced",
}


def wall_binary_for(w: dict[str, Any]) -> Path:
    if w["cmd"] == "cold_pipe" or w["mode"] not in COST_BENCH_MODES:
        return BIN_DRV
    return BIN_BASE


def run_json(cmd: list[str], env: dict[str, str]) -> dict[str, Any]:
    out = subprocess.check_output(cmd, env=env, text=True)
    for ln in reversed(out.splitlines()):
        ln = ln.strip()
        if ln.startswith("{") and ln.endswith("}"):
            return json.loads(ln)
    raise RuntimeError(f"No JSON output from {cmd}:\n{out}")


def cmd_args(
    w: dict[str, Any],
    limit: int,
    runs: int,
    path_override: str | None = None,
    sched: Path | None = None,
    alloc: Path | None = None,
) -> list[str]:
    args = [w["cmd"], path_override or w["path"], w["col"], w["mode"]]
    if w["cmd"] == "pipe":
        args.append(w["avsc"])
    args += ["--limit", str(limit), "--runs", str(runs)]
    if sched is not None:
        args += ["--sched", str(sched)]
    if alloc is not None:
        args += ["--alloc", str(alloc)]
    return args


def steady_wall_stats(runs: list[dict[str, Any]]) -> dict[str, Any]:
    """Steady-state median of runs[2:] (when >= 4 runs) with cold & THP compaction spike diagnostics."""
    walls = [float(r["wall"]) * 1e3 for r in runs]
    syss = [float(r.get("sys", 0.0)) * 1e3 for r in runs]
    flts = [float(r.get("minflt", 0.0)) for r in runs]
    warm_idx = list(range(2, len(runs))) if len(runs) >= 4 else (list(range(1, len(runs))) if len(runs) > 1 else [0])
    warm_w = [walls[i] for i in warm_idx]
    warm_s = [syss[i] for i in warm_idx]
    warm_f = [flts[i] for i in warm_idx]
    sw = sorted(warm_w)
    q1 = sw[len(sw) // 4]
    q3 = sw[(3 * len(sw)) // 4]
    n_spikes = sum(1 for s in warm_s if s > 50.0)
    return {
        "cold_ms": round(walls[0], 3),
        "steady_ms": round(statistics.median(warm_w), 3),
        "min_ms": round(min(warm_w), 3),
        "iqr_ms": round(q3 - q1, 3),
        "max_ms": round(max(warm_w), 3),
        "steady_sys_ms": round(statistics.median(warm_s), 3),
        "steady_minflt": round(statistics.median(warm_f), 1),
        "n_warm": len(warm_w),
        "n_compaction_spikes": n_spikes,
    }


def parse_cg_stage_buckets(cg_file: Path, bin_tag: str) -> dict[str, dict[str, int]]:
    """Partition Callgrind inclusive totals into 3 disjoint buckets:
    `merge`, `schema_fixed`, and `streaming` (= max(0, total - merge - schema_fixed))."""
    out = subprocess.check_output(
        ["callgrind_annotate", "--inclusive=yes", "--threshold=99.9", str(cg_file)],
        text=True,
    )
    cols = ["Ir"]
    for ln in out.splitlines():
        st = ln.strip()
        if st.startswith("Ir") and "Dr" in st:
            cols = st.split()
            break
    totals: dict[str, int] = {c: 0 for c in cols}
    merge_b: dict[str, int] = {c: 0 for c in cols}
    fixed_b: dict[str, int] = {c: 0 for c in cols}

    def add_line_to(bucket: dict[str, int], ln: str) -> None:
        before = ln.split("???", 1)[0]
        if "  /" in before:
            before = before.split("  /", 1)[0]
        cleaned = re.sub(r"\([^)]*\)", "", before)
        toks = cleaned.split()
        for i, c in enumerate(cols):
            if i < len(toks) and toks[i] != ".":
                try:
                    bucket[c] += int(toks[i].replace(",", ""))
                except ValueError:
                    pass

    for ln in out.splitlines():
        if "PROGRAM TOTALS" in ln:
            cleaned = re.sub(r"\([^)]*\)", "", ln).replace("PROGRAM TOTALS", "")
            vals = [int(x.replace(",", "")) for x in cleaned.split() if re.fullmatch(r"[\d,]+", x)]
            totals = {cols[i]: vals[i] for i in range(min(len(cols), len(vals)))}
            continue
        if f"[{bin_tag}" not in ln:
            continue
        if "genson_core::phase::merge::" in ln:
            add_line_to(merge_b, ln)
        else:
            for st in SCHEMA_FIXED_STAGES:
                if f"genson_core::phase::{st}::" in ln:
                    add_line_to(fixed_b, ln)
                    break

    stream_b = {c: max(0, totals.get(c, 0) - merge_b.get(c, 0) - fixed_b.get(c, 0)) for c in cols}
    return {"totals": totals, "merge": merge_b, "fixed": fixed_b, "streaming": stream_b}


def parse_cg_totals_and_fixed(cg_file: Path, bin_tag: str) -> tuple[dict[str, int], dict[str, int]]:
    b = parse_cg_stage_buckets(cg_file, bin_tag)
    return b["totals"], b["fixed"]


def parse_dstl_meta(dstl_p: Path) -> dict[str, Any]:
    with dstl_p.open("rb") as f:
        hdr = f.read(65536).decode("utf-8", errors="ignore")
    stage_insns: dict[str, int] = {}
    branch_sim: dict[str, Any] = {}
    total_insns = 0
    for ln in hdr.splitlines():
        if ln.startswith("meta instructions "):
            toks = ln.split("meta instructions ", 1)[1].strip().split()
            for i in range(0, len(toks) - 1, 2):
                stage_insns[toks[i]] = int(toks[i + 1])
        elif ln.startswith("meta total_instructions "):
            total_insns = int(ln.split("meta total_instructions ", 1)[1].strip())
        elif ln.startswith("meta branch_sim "):
            branch_sim = json.loads(ln.split("meta branch_sim ", 1)[1].strip())
    return {"stage_insns": stage_insns, "total_insns": total_insns, "branch_sim": branch_sim}


def parse_proj_cache_v22(dstl_p: Path) -> dict[str, dict[str, int]]:
    txt = subprocess.check_output(
        [str(BIN_PROJ), "cache", "--machine", "genson-vm-v2-2", "--prefetch", "stream", str(dstl_p)],
        text=True,
    )
    by_stage: dict[str, dict[str, int]] = {}
    hdr: list[str] | None = None
    for ln in txt.splitlines():
        if not ln.strip() or ln.startswith("#"):
            continue
        parts = ln.split("\t")
        if hdr is None:
            hdr = parts
            continue
        if len(parts) < len(hdr):
            continue
        row = {hdr[i]: parts[i] for i in range(len(hdr))}
        st = row["stage"]
        load_l1m = int(row["load_L1miss"])
        load_l2m = int(row["load_L2miss"])
        load_l3m = int(row["load_L3miss"])
        by_stage[st] = {
            "l1_miss": load_l1m,
            "l2_miss": load_l2m,
            "l3_miss": load_l3m,
            "load_l1_miss": load_l1m,
            "load_l2_miss": load_l2m,
            "load_l3_miss": load_l3m,
            "l2_hits": int(row["L2"]),
            "l3_hits": int(row["L3"]),
            "dram_total": int(row["DRAM"]),
            "store_l2_miss": int(row["store_rec_L2miss"]),
        }
    if "ALL" in by_stage:
        by_stage["_TOTAL"] = by_stage["ALL"]
    return by_stage


def parse_parallel_alloc(sched_path: Path, alloc_path: Path | None = None) -> dict[str, Any]:
    cmd = [str(BIN_PROJ), "parallel-alloc", "--sched", str(sched_path)]
    if alloc_path and alloc_path.exists():
        cmd += ["--alloc", str(alloc_path)]
    txt = subprocess.check_output(cmd, text=True)
    stages: dict[str, dict[str, Any]] = {}
    summary: dict[str, float] = {}
    in_summary = False
    for ln in txt.splitlines():
        if ln.startswith("#") or not ln.strip():
            continue
        if ln.startswith("--- critical path"):
            in_summary = True
            continue
        parts = ln.split("\t")
        if in_summary and len(parts) >= 2:
            try:
                summary[parts[0]] = float(parts[1])
            except ValueError:
                pass
        elif not in_summary and parts[0] != "stage" and len(parts) >= 11:
            span = float(parts[1])
            allocs = int(parts[8])
            if span > 0 or allocs > 0:
                stages[parts[0]] = {
                    "span_us": span,
                    "task_sum_us": float(parts[2]),
                    "workers": int(parts[3]),
                    "tasks": int(parts[4]),
                    "imbalance": float(parts[5]),
                    "allocs": allocs,
                    "alloc_MB": float(parts[9]),
                    "peak_MB": float(parts[10]),
                }
    return {"stages": stages, "summary": summary}


def run_callgrind(binary: Path, w: dict[str, Any], path: str, limit: int, out_cg: Path, toggle: str = "*on_the_pool*") -> None:
    if out_cg.exists() and out_cg.stat().st_size > 1000:
        # Check cache provenance matches path & limit
        txt_head = out_cg.read_text(encoding="utf-8", errors="ignore")[:2048]
        if path in txt_head and f"--limit {limit}" in txt_head and "totals:" in out_cg.read_text(encoding="utf-8", errors="ignore")[-4096:]:
            return
    env1 = {**os.environ, "RAYON_NUM_THREADS": "1", "MIMALLOC_PURGE_DELAY": "-1"}
    subprocess.check_call(
        [
            "valgrind", "--tool=callgrind", "--cache-sim=yes", "--branch-sim=yes",
            "--D1=32768,8,64", "--LL=262144,8,64",
            "--collect-atstart=no", f"--toggle-collect={toggle}",
            f"--callgrind-out-file={out_cg}",
            str(binary), *cmd_args(w, limit, 1, path_override=path),
        ],
        env=env1, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
    )


def run_lackey_dist(binary: Path, w: dict[str, Any], path: str, limit: int, dstl_p: Path, meta: str) -> dict[str, Any]:
    if dstl_p.exists() and dstl_p.stat().st_size > 1000:
        m = parse_dstl_meta(dstl_p)
        if m["total_insns"] > 0 and "hsw_cond_miss" in m["branch_sim"]:
            return m
    env1 = {**os.environ, "RAYON_NUM_THREADS": "1", "MIMALLOC_PURGE_DELAY": "-1"}
    marks = subprocess.check_output([str(binary), "--print-marks"], text=True).strip()
    p_val = subprocess.Popen(
        [
            "valgrind", "--vex-guest-chase=no", "--tool=lackey", "--trace-mem=yes", "--basic-counts=yes",
            str(binary), *cmd_args(w, limit, 1, path_override=path), "--emit-marks",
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


def write_strat_dist_slice(w: dict[str, Any], n_dist: int, out_p: Path) -> tuple[int, int]:
    rows = _load_all_rows(w["path"], w["col"], w["full_limit"])
    idxs = stratified_indices(rows, n_dist)
    sub = [rows[i] for i in idxs]
    tot_b = sum(len(s.encode("utf-8")) for s in sub)
    if Path(w["path"]).suffix == ".parquet":
        pl.DataFrame({w["col"]: sub}).write_parquet(out_p)
    else:
        out_p.write_text("\n".join(sub) + "\n", encoding="utf-8")
    return len(sub), tot_b


def distill_workload(
    w: dict[str, Any],
    driver_bin: Path = BIN_DRV,
    alloc_bin: Path = BIN_DRV_ALLOC,
    tag_prefix: str = "v22",
    toggle: str = "*on_the_pool*",
    force_dist_limit: int | None = None,
) -> dict[str, Any]:
    """Run Decision-B stratified distillation for a single workload."""
    wid = f"{tag_prefix}_{w['id']}"
    SLICE_DIR.mkdir(parents=True, exist_ok=True)
    LOG_DIR.mkdir(parents=True, exist_ok=True)

    pair = materialize_stratified_pair(
        wid, w["path"], w["col"], w["full_limit"], w["family"], SLICE_DIR / wid
    )
    assert abs(pair["lo"]["b_per_row_skew_pct"]) <= 5.0 or pair["full_rows"] <= 20, f"lo skew > 5% on {wid}"
    assert abs(pair["hi"]["b_per_row_skew_pct"]) <= 5.0 or pair["full_rows"] <= 20, f"hi skew > 5% on {wid}"

    lo_p, lo_r, lo_b = pair["lo"]["path"], pair["lo"]["rows"], pair["lo"]["bytes"]
    hi_p, hi_r, hi_b = pair["hi"]["path"], pair["hi"]["rows"], pair["hi"]["bytes"]

    # 1. Callgrind on S_lo and S_hi
    cg_lo = LOG_DIR / f"cg.{wid}.lo.out"
    cg_hi = LOG_DIR / f"cg.{wid}.hi.out"
    run_callgrind(driver_bin, w, lo_p, lo_r, cg_lo, toggle=toggle)
    run_callgrind(driver_bin, w, hi_p, hi_r, cg_hi, toggle=toggle)
    b_lo = parse_cg_stage_buckets(cg_lo, str(driver_bin.parent))
    b_hi = parse_cg_stage_buckets(cg_hi, str(driver_bin.parent))
    tot_lo = b_lo["totals"]
    tot_hi = b_hi["totals"]

    # 2. Budgeted S_dist (<= 25M Ir) for real Lackey -> dstl 1 -> projectors cache + HaswellCbp
    ir_lo = max(tot_lo.get("Ir", 0), 1)
    ir_hi = max(tot_hi.get("Ir", 0), 1)
    if force_dist_limit is not None:
        ext = ".parquet" if Path(w["path"]).suffix == ".parquet" else ".ndjson"
        dist_p = SLICE_DIR / wid / f"strat_{wid}_dist{ext}"
        dist_r, dist_b = write_strat_dist_slice(w, force_dist_limit, dist_p)
        dist_path = str(dist_p)
    elif ir_hi <= S_DIST_IR_BUDGET:
        dist_path, dist_r, dist_b = hi_p, hi_r, hi_b
    elif ir_lo <= S_DIST_IR_BUDGET:
        dist_path, dist_r, dist_b = lo_p, lo_r, lo_b
    else:
        m_dist = max(1, int(round(lo_r * 12_000_000.0 / ir_lo)))
        ext = ".parquet" if Path(w["path"]).suffix == ".parquet" else ".ndjson"
        dist_p = SLICE_DIR / wid / f"strat_{wid}_dist_r{m_dist}{ext}"
        if not dist_p.exists():
            dist_r, dist_b = write_strat_dist_slice(w, m_dist, dist_p)
        else:
            dist_r = m_dist
            dist_b = sum(len(s.encode("utf-8")) for s in _load_all_rows(str(dist_p), w["col"], m_dist))
        dist_path = str(dist_p)

    dstl_p = LOG_DIR / f"lackey.{wid}.r{dist_r}.dstl"
    dmeta = run_lackey_dist(driver_bin, w, dist_path, dist_r, dstl_p, f"{wid} dist_r={dist_r}")
    pc_v22 = parse_proj_cache_v22(dstl_p)

    # 3. Full-coverage llvm-mca-18 core audit on S_hi
    audit = audit_binary_profile(driver_bin, cg_hi)

    # 4. Native-speed sched/alloc at 1T & 4T (saturate 4*P=16 batches when full_rows >= 64!)
    has_sched_alloc = (driver_bin == BIN_DRV)
    pa_info: dict[str, Any] = {"has_sched_alloc": False, "par_stages": [], "f_ser": 0.0, "f_par": 1.0, "peak_live_MB": 0.0, "xthread_freed_MB": 0.0, "stage_par_frac": {}, "untagged_serial_frac": 0.0}
    if has_sched_alloc:
        envs = {t: {**os.environ, "RAYON_NUM_THREADS": str(t), "MIMALLOC_PURGE_DELAY": "-1"} for t in (1, 4)}
        full_r = pair["full_rows"]
        if lo_r < 32 and full_r >= 64:
            a_lo_r = min(full_r, max(32, lo_r))
            a_hi_r = min(full_r, max(96, hi_r))
            ext = ".parquet" if Path(w["path"]).suffix == ".parquet" else ".ndjson"
            ap_lo = SLICE_DIR / wid / f"strat_{wid}_alloc_lo_r{a_lo_r}{ext}"
            ap_hi = SLICE_DIR / wid / f"strat_{wid}_alloc_hi_r{a_hi_r}{ext}"
            if not ap_lo.exists():
                a_lo_r, a_lo_b = write_strat_dist_slice(w, a_lo_r, ap_lo)
            else:
                a_lo_b = sum(len(s.encode("utf-8")) for s in _load_all_rows(str(ap_lo), w["col"], a_lo_r))
            if not ap_hi.exists():
                a_hi_r, a_hi_b = write_strat_dist_slice(w, a_hi_r, ap_hi)
            else:
                a_hi_b = sum(len(s.encode("utf-8")) for s in _load_all_rows(str(ap_hi), w["col"], a_hi_r))
            sa_lo_p, sa_lo_r, sa_lo_b = str(ap_lo), a_lo_r, a_lo_b
            sa_hi_p, sa_hi_r, sa_hi_b = str(ap_hi), a_hi_r, a_hi_b
        else:
            sa_lo_p, sa_lo_r, sa_lo_b = lo_p, lo_r, lo_b
            sa_hi_p, sa_hi_r, sa_hi_b = hi_p, hi_r, hi_b

        # Matched-file 1T (median of 3 warm captures) & 4T warm sched (--runs 5) on the EXACT hi_p file used by cg_hi
        pa1_reps = []
        for rep in range(3):
            s1_rep = LOG_DIR / f"sh_cghi.{wid}.r{hi_r}.1t.rep{rep}.sched"
            run_json([str(driver_bin), *cmd_args(w, hi_r, 5, path_override=hi_p, sched=s1_rep)], envs[1])
            pa1_reps.append(parse_parallel_alloc(s1_rep))
        all_1t_stages = sorted({sn for pr in pa1_reps for sn in pr["stages"]})
        pa1_cg = {
            "stages": {
                sn: {
                    "span_us": statistics.median(pr["stages"].get(sn, {}).get("span_us", 0.0) for pr in pa1_reps),
                    "task_sum_us": statistics.median(pr["stages"].get(sn, {}).get("task_sum_us", 0.0) for pr in pa1_reps),
                }
                for sn in all_1t_stages
            },
            "summary": {
                "win_span_us": statistics.median(pr["summary"].get("win_span_us", 0.0) for pr in pa1_reps),
            },
        }
        s4_cg = LOG_DIR / f"sh_cghi.{wid}.r{hi_r}.4t.sched"
        run_json([str(driver_bin), *cmd_args(w, hi_r, 5, path_override=hi_p, sched=s4_cg)], envs[4])
        pa4_cg = parse_parallel_alloc(s4_cg)

        par_stages_set = {name for name, st in pa4_cg["stages"].items() if st["workers"] > 1 or st["tasks"] > 1}
        # genson-core/src/parquet.rs:98 splits Parquet data pages across 4*P Rayon tasks via offset index;
        # tiny stratified slices have only 1 data page so slice s4 understates parquet_read parallelism.
        if (
            "parquet_read" in pa1_cg["stages"]
            and pair["full_bytes"] > 256_000
            and Path(w["path"]).suffix == ".parquet"
        ):
            par_stages_set.add("parquet_read")
        # genson-core/src/extract.rs:312 uses par_chunks(rows.len().div_ceil(4*P)).
        if "extract" in pa1_cg["stages"] and full_r > 16:
            par_stages_set.add("extract")
        par_stages = sorted(par_stages_set)

        stage_par_frac: dict[str, float] = {}
        ser_us = 0.0
        par_us = 0.0
        for sname, st1 in pa1_cg["stages"].items():
            sp1 = st1["span_us"]
            if sname in par_stages_set:
                ts1 = st1["task_sum_us"]
                p_part = min(sp1, ts1) if (ts1 > 0 and sname not in ("parquet_read", "extract")) else sp1
                s_part = max(0.0, sp1 - p_part)
                stage_par_frac[sname] = p_part / max(sp1, 1e-6)
                par_us += p_part
                ser_us += s_part
            else:
                stage_par_frac[sname] = 0.0
                ser_us += sp1
        win_us = pa1_cg["summary"].get("win_span_us", ser_us + par_us)
        untagged_us = max(0.0, win_us - (ser_us + par_us))
        ser_us += untagged_us
        tot_us = max(ser_us + par_us, 1.0)

        # Separate native alloc runs on (sa_lo >= 32, sa_hi >= 96) to saturate 4*P=16 batches
        s4_lo = LOG_DIR / f"sh.{wid}.r{sa_lo_r}.4t.sched"
        s4_hi = LOG_DIR / f"sh.{wid}.r{sa_hi_r}.4t.sched"
        a4_lo = LOG_DIR / f"al.{wid}.r{sa_lo_r}.4t.alloc"
        a4_hi = LOG_DIR / f"al.{wid}.r{sa_hi_r}.4t.alloc"
        run_json([str(driver_bin), *cmd_args(w, sa_lo_r, 2, path_override=sa_lo_p, sched=s4_lo)], envs[4])
        run_json([str(driver_bin), *cmd_args(w, sa_hi_r, 2, path_override=sa_hi_p, sched=s4_hi)], envs[4])
        run_json([str(alloc_bin), *cmd_args(w, sa_lo_r, 2, path_override=sa_lo_p, alloc=a4_lo)], envs[4])
        run_json([str(alloc_bin), *cmd_args(w, sa_hi_r, 2, path_override=sa_hi_p, alloc=a4_hi)], envs[4])
        pa4_lo = parse_parallel_alloc(s4_lo, a4_lo)
        pa4_hi = parse_parallel_alloc(s4_hi, a4_hi)

        peak_lo = pa4_lo["summary"].get("peak_live_MB", 0.0)
        peak_hi = pa4_hi["summary"].get("peak_live_MB", 0.0)
        peak_full = differential_scale_counter(
            peak_lo, sa_lo_b, peak_hi, sa_hi_b, pair["full_bytes"],
            mode="linear_with_fixed", r_lo=sa_lo_r, r_hi=sa_hi_r, r_full=pair["full_rows"],
        )["pred"]

        # Cross-thread freed MB:
        # - pipe/cold_pipe: Arrow buffers built in parallel decode/conform and dropped in serial `drop`.
        # - infer: worker RowStates arenas built in parallel `rows` and dropped on thread 0 after `merge`.
        drop_lo = pa4_lo["stages"].get("drop", {}).get("peak_MB", 0.0)
        drop_hi = pa4_hi["stages"].get("drop", {}).get("peak_MB", 0.0)
        rows_lo_mb = pa4_lo["stages"].get("rows", {}).get("peak_MB", 0.0)
        rows_hi_mb = pa4_hi["stages"].get("rows", {}).get("peak_MB", 0.0)
        if w["cmd"] in ("pipe", "cold_pipe") and drop_hi > 0.0:
            xt_full = differential_scale_counter(
                drop_lo, sa_lo_b, drop_hi, sa_hi_b, pair["full_bytes"],
                mode="linear_with_fixed", r_lo=sa_lo_r, r_hi=sa_hi_r, r_full=pair["full_rows"],
            )["pred"]
        elif w["cmd"] == "infer" and "rows" in par_stages_set and rows_hi_mb > 0.0:
            xt_full = differential_scale_counter(
                rows_lo_mb, sa_lo_b, rows_hi_mb, sa_hi_b, pair["full_bytes"],
                mode="schema_sublinear", r_lo=sa_lo_r, r_hi=sa_hi_r, r_full=pair["full_rows"],
            )["pred"]
        else:
            xt_full = 0.0

        pa_info = {
            "has_sched_alloc": True,
            "alloc_lo_rows": sa_lo_r,
            "alloc_hi_rows": sa_hi_r,
            "par_stages": par_stages,
            "stage_par_frac": {k: round(v, 4) for k, v in stage_par_frac.items()},
            "cg_hi_stage_spans_1t": {
                "stages": {
                    k: {"span_us": round(v["span_us"], 3), "task_sum_us": round(v["task_sum_us"], 3)}
                    for k, v in pa1_cg["stages"].items()
                },
                "win_span_us": round(win_us, 3),
            },
            "f_ser": round(ser_us / tot_us, 4),
            "f_par": round(par_us / tot_us, 4),
            "untagged_serial_frac": round(untagged_us / tot_us, 4),
            "peak_live_MB": round(peak_full, 2),
            "xthread_freed_MB": round(xt_full, 2),
        }

    return {
        "id": w["id"],
        "wid": wid,
        "family": w["family"],
        "cmd": w["cmd"],
        "mode": w["mode"],
        "pair": pair,
        "cg_lo": b_lo,
        "cg_hi": b_hi,
        "dist": {"path": dist_path, "rows": dist_r, "bytes": dist_b, "meta": dmeta, "cache_v22": pc_v22},
        "core_audit": {
            "f_audit_total": audit["f_audit_total"],
            "f_audit_binary": audit["f_audit_binary"],
            "ipc_audited": audit["ipc_audited"],
            "ipc_composite": audit["ipc_composite"],
            "n_funcs_audited": audit["n_funcs_audited"],
        },
        "parallel_alloc": pa_info,
    }


def project_from_distillate(
    d: dict[str, Any],
    phys: dict[str, Any],
    overlap_law: str = "rob_partial",
    fe_law: str = "dsb_plateau",
    predictor: str = "hsw",
    f_4k: float = 0.0,
    purge_mode: str = "off",
    spill_mode: str = "sim_only",
    par_contention: str = "smt_alloc_l3",
) -> dict[str, Any]:
    """Project 1T, 2T, 4T wall-time & analytical 95% CI from a distillate bundle."""
    pair = d["pair"]
    lo_r, lo_b = pair["lo"]["rows"], pair["lo"]["bytes"]
    hi_r, hi_b = pair["hi"]["rows"], pair["hi"]["bytes"]
    full_r, full_b = pair["full_rows"], pair["full_bytes"]

    pa = d["parallel_alloc"]
    stage_pf = pa.get("stage_par_frac", {})
    par_set = set(pa.get("par_stages", []))
    spans_cg_init = pa.get("cg_hi_stage_spans_1t")
    if spans_cg_init and "extract" in spans_cg_init.get("stages", {}) and full_r > 16:
        par_set.add("extract")
    p_frac_merge = float(stage_pf.get("merge", 0.0))

    b_lo, b_hi = d["cg_lo"], d["cg_hi"]
    m_lo_ir = float(b_lo.get("merge", {}).get("Ir", 0))
    m_hi_ir = float(b_hi.get("merge", {}).get("Ir", 0))
    alpha_m = (
        math.log(m_hi_ir / m_lo_ir) / math.log(hi_r / lo_r)
        if (m_lo_ir > 0.0 and m_hi_ir > 0.0 and hi_r > lo_r)
        else 0.0
    )
    if p_frac_merge > 0.1:
        merge_mode = "merge_growth"
    elif alpha_m >= 0.70:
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

    def scale_cg_key(k: str) -> tuple[float, float, float, float]:
        s_val = scale_bucket("streaming", k, "linear_with_fixed")
        m_val = scale_bucket("merge", k, merge_mode)
        f_val = scale_bucket("fixed", k, "schema_sublinear")
        return s_val + m_val + f_val, s_val, m_val, f_val

    ir_full, stream_ir_full, merge_ir_full, fixed_ir_full = scale_cg_key("Ir")
    d1mr_full, _, _, _ = scale_cg_key("D1mr")
    d1mw_full, _, _, _ = scale_cg_key("D1mw")
    dlmr_full, _, _, _ = scale_cg_key("DLmr")
    dlmw_full, _, _, _ = scale_cg_key("DLmw")

    # Intensive per-Ir / per-D1mr rates from budgeted real Lackey dstl 1 + HaswellCbp + projectors cache --prefetch stream
    dm = d["dist"]["meta"]
    bs = dm["branch_sim"]
    pc = d["dist"]["cache_v22"]
    dist_ir = max(float(dm["total_insns"]), 1.0)
    tot_c = pc.get("_TOTAL", {})
    dist_load_l1m = max(float(tot_c.get("load_l1_miss", tot_c.get("l1_miss", 0))), 1.0)
    dist_load_l2m = float(tot_c.get("load_l2_miss", tot_c.get("l2_miss", 0)))
    dist_load_l3m = float(tot_c.get("load_l3_miss", tot_c.get("l3_miss", 0)))

    # Full-scale demand-load misses under L2 stream prefetcher
    load_l1m_full = d1mr_full
    load_l2m_full = d1mr_full * (dist_load_l2m / dist_load_l1m)
    load_l3m_full = load_l2m_full * (dist_load_l3m / max(dist_load_l2m, 1.0))

    # Full-scale f_ser(full) & f_par(full): prefer matched-file cg_hi 1T stage spans scaled by exact
    # Callgrind bucket growth ratios (captures per-stage IPC difference without any fitted constants!).
    spans_cg = pa.get("cg_hi_stage_spans_1t")
    if spans_cg and spans_cg.get("stages"):
        hi_s_ir = max(float(b_hi.get("streaming", {}).get("Ir", 0)), 1.0)
        hi_m_ir = float(b_hi.get("merge", {}).get("Ir", 0))
        hi_f_ir = float(b_hi.get("fixed", {}).get("Ir", 0))
        g_s = stream_ir_full / hi_s_ir
        g_m = (merge_ir_full / hi_m_ir) if hi_m_ir > 0.0 else 0.0
        g_f = (fixed_ir_full / hi_f_ir) if hi_f_ir > 0.0 else 0.0

        par_s = ser_s = m_us = f_us = 0.0
        for sn, st in spans_cg["stages"].items():
            sp = float(st["span_us"])
            if sn == "merge":
                m_us += sp
            elif sn in SCHEMA_FIXED_STAGES:
                f_us += sp
            elif sn in par_set:
                ts = float(st["task_sum_us"])
                pp = min(sp, ts) if (ts > 0.0 and sn not in ("parquet_read", "extract")) else sp
                par_s += pp
                ser_s += max(0.0, sp - pp)
            else:
                ser_s += sp
        win_us = float(spans_cg.get("win_span_us", par_s + ser_s + m_us + f_us))
        ser_s += max(0.0, win_us - (par_s + ser_s + m_us + f_us))
        w_par = par_s * g_s + m_us * p_frac_merge * g_m
        w_ser = ser_s * g_s + m_us * (1.0 - p_frac_merge) * g_m + f_us * g_f
        tot_w = max(w_par + w_ser, 1e-6)
        f_ser = w_ser / tot_w
        f_par = w_par / tot_w
    else:
        st_insns = dm.get("stage_insns", {})
        non_merge_fixed = {
            k: v for k, v in st_insns.items()
            if k not in ("merge", *SCHEMA_FIXED_STAGES, "before", "after") and v > 0
        }
        nmf_tot = sum(non_merge_fixed.values())
        if nmf_tot > 0 and pa.get("has_sched_alloc"):
            par_stream_ir = sum(v * float(stage_pf.get(k, 0.0)) for k, v in non_merge_fixed.items())
            f_ser_stream = max(0.0, min(1.0, 1.0 - par_stream_ir / nmf_tot))
        else:
            f_ser_stream = float(pa.get("f_ser", 1.0))

        par_ir_full = stream_ir_full * (1.0 - f_ser_stream) + merge_ir_full * p_frac_merge
        ser_ir_full = stream_ir_full * f_ser_stream + merge_ir_full * (1.0 - p_frac_merge) + fixed_ir_full
        tot_scaled_ir = max(par_ir_full + ser_ir_full, 1.0)
        f_ser = ser_ir_full / tot_scaled_ir
        f_par = par_ir_full / tot_scaled_ir

    cond_mp_key = "hsw_cond_miss" if predictor == "hsw" else "tage_cond_miss"
    cond_mp_full = ir_full * (float(bs.get(cond_mp_key, 0)) / dist_ir)
    ind_mp_full = ir_full * (float(bs.get("ittage_ind_miss", 0)) / dist_ir)
    ret_mp_full = ir_full * (float(bs.get("rsb_ret_miss", 0)) / dist_ir)
    fused_full = ir_full * (float(bs.get("fused_pairs", 0)) / dist_ir)
    taken_full = ir_full * (float(bs.get("total_taken", 0)) / dist_ir)

    ipc_comp = float(d["core_audit"]["ipc_composite"])
    peak_live_mb = float(pa.get("peak_live_MB", 0.0))
    xt_freed_mb = float(pa.get("xthread_freed_MB", 0.0))
    n_par = len(par_set)

    eff_alloc_4 = float(phys["alloc_purge"]["alloc_ns_1t"]) / max(float(phys["alloc_purge"]["alloc_ns_4t"]), 1e-6)
    mem_1t = stage_mem_ms(
        load_l1m_full, load_l2m_full, load_l3m_full,
        peak_live_mb, 1, phys,
        f_4k=f_4k, spill_mode=spill_mode,
    )

    # Per-thread projections (MVA L3, DRAM, Rayon WS imbalance, SMT, alloc contention, Rayon floor, MiMalloc purge)
    preds: dict[str, dict[str, Any]] = {}
    for p_th in (1, 2, 4):
        cb = stage_core_branch_ms(
            ir_full, fused_full, taken_full,
            cond_mp_full, ind_mp_full, ret_mp_full,
            ipc_comp, phys,
            predictor=predictor, fe_law=fe_law,
            call_exec=float(bs.get("call_exec", 0)),
            ret_exec=float(bs.get("ret_exec", 0)),
        )
        mem = mem_1t if p_th == 1 else stage_mem_ms(
            load_l1m_full, load_l2m_full, load_l3m_full,
            peak_live_mb, p_th, phys,
            f_4k=f_4k, spill_mode=spill_mode,
        )
        work_ms = combine_overlap(cb["core_ms"], cb["branch_ms"], mem, overlap_law)
        imb = rayon_ws_imbalance(pair["chunk_byte_weights"][f"{p_th}t"], p_th)
        smt = float(phys["parallel"]["smt_eff"][str(p_th)])
        barrier_ms = (n_par * float(phys["parallel"]["rayon_barrier_us"][str(p_th)])) / 1e3 if p_th > 1 else 0.0
        if par_contention == "smt_alloc_l3" and p_th > 1:
            eff_alloc = eff_alloc_4 if p_th >= 4 else (1.0 - (1.0 - eff_alloc_4) / 3.0)
        else:
            eff_alloc = 1.0
        # combine_overlap(..., mem, overlap_law) already accounts for mem at thread count p_th
        mem_delta_ms = 0.0
        par_factor = f_ser + (f_par * imb) / (float(p_th) * smt * eff_alloc)
        base_ms = work_ms * par_factor + barrier_ms + mem_delta_ms
        ptax = purge_tax_ms(xt_freed_mb, p_th, base_ms, purge_mode, phys)
        total_ms = base_ms + ptax

        # Analytical 95% uncertainty interval from component Gate 1/2 bounds (no corpus fit!)
        rel_sigma = math.sqrt(0.084**2 + 0.06**2 + (0.10 * mem["mem_total_ms"] / max(work_ms, 1e-6)) ** 2)
        abs_sigma = math.sqrt((base_ms * rel_sigma) ** 2 + (ptax * 0.22) ** 2)
        preds[f"{p_th}t"] = {
            "pred_ms": round(total_ms, 3),
            "ci95_lo_ms": round(max(0.01, total_ms - 1.96 * abs_sigma), 3),
            "ci95_hi_ms": round(total_ms + 1.96 * abs_sigma, 3),
            "core_ms": round(cb["core_ms"], 3),
            "branch_ms": round(cb["branch_ms"], 3),
            "l2_ms": round(mem["l2_ms"], 3),
            "l3_ms": round(mem["l3_ms"], 3),
            "dram_ms": round(mem["dram_ms"], 3),
            "f_dram": round(mem["f_dram"], 4),
            "mem_delta_ms": round(mem_delta_ms, 3),
            "eff_alloc": round(eff_alloc, 4),
            "purge_ms": round(ptax, 3),
            "barrier_ms": round(barrier_ms, 3),
            "par_factor": round(par_factor, 4),
            "imb": round(imb, 4),
            "rsb_trusted": cb["rsb_trusted"],
        }

    return {
        "id": d["id"],
        "family": d["family"],
        "full_rows": full_r,
        "full_bytes": full_b,
        "scaled_counters": {
            "Ir": round(ir_full),
            "D1mr": round(d1mr_full),
            "D1mw": round(d1mw_full),
            "DLm": round(dlmr_full + dlmw_full),
            "load_L1m": round(load_l1m_full),
            "load_L2m": round(load_l2m_full),
            "load_L3m": round(load_l3m_full),
            "cond_mp": round(cond_mp_full),
            "ind_mp": round(ind_mp_full),
            "fused_pairs": round(fused_full),
            "taken": round(taken_full),
        },
        "ipc_composite": ipc_comp,
        "f_audit_total": d["core_audit"]["f_audit_total"],
        "f_ser": f_ser,
        "f_par": f_par,
        "peak_live_MB": peak_live_mb,
        "xthread_freed_MB": xt_freed_mb,
        "preds": preds,
    }


def evaluate_calibration(stage: str = "all", only: str | None = None) -> None:
    phys = load_physics()
    man = json.loads((REPO_ROOT / "research" / "interface" / "manifest.json").read_text(encoding="utf-8"))
    # Strictly calibration corpora ONLY (never v2.1 validation, never val_v2_2!)
    workloads = list(man["calibration"]) + [{
        "id": "cal_c0_labels_cold_pipe",
        "family": "cold_pipe",
        "cmd": "cold_pipe",
        "path": "/tmp/perf-swarm-5-data/bench-data/c0.parquet",
        "col": "labels",
        "mode": "map_labels",
        "avsc": None,
        "full_limit": 10000,
    }]
    only_set = set(only.split(",")) if only else None

    dist_cache = LOG_DIR / "cal_distillates_v2_2_r2.json"
    dist_map: dict[str, Any] = json.loads(dist_cache.read_text(encoding="utf-8")) if dist_cache.exists() else {}
    meas_cache = LOG_DIR / "cal_measured_v2_2.json"
    meas_map: dict[str, Any] = json.loads(meas_cache.read_text(encoding="utf-8")) if meas_cache.exists() else {}
    purge_cache = LOG_DIR / "cal_purge_v2_2.json"
    purge_map: dict[str, Any] = json.loads(purge_cache.read_text(encoding="utf-8")) if purge_cache.exists() else {}

    if stage in ("all", "measure"):
        for w in workloads:
            wid = w["id"]
            if only_set and wid not in only_set:
                continue
            if wid not in meas_map:
                print(f"[measure] {wid} (--runs 9 steady-state runs[2:]) ...", flush=True)
                wall_bin = wall_binary_for(w)
                ms: dict[str, Any] = {}
                for th in (1, 2, 4):
                    env = {**os.environ, "RAYON_NUM_THREADS": str(th), "MIMALLOC_PURGE_DELAY": "-1"}
                    res = run_json([str(wall_bin), *cmd_args(w, w["full_limit"], 9)], env)
                    ms[f"{th}t"] = steady_wall_stats(res["runs"])
                meas_map[wid] = ms
                meas_cache.write_text(json.dumps(meas_map, indent=2) + "\n", encoding="utf-8")
            if wid in ("cal_c0_claims_pipe", "cal_c0_claims_infer") and wid not in purge_map:
                print(f"[purge-cal] {wid} 4T MIMALLOC_PURGE_DELAY unset (--runs 9) ...", flush=True)
                env_def = {k: v for k, v in os.environ.items() if k != "MIMALLOC_PURGE_DELAY"}
                env_def["RAYON_NUM_THREADS"] = "4"
                res_d = run_json([str(BIN_BASE), *cmd_args(w, w["full_limit"], 9)], env_def)
                st_d = steady_wall_stats(res_d["runs"])
                off_ms = meas_map[wid]["4t"]["steady_ms"]
                purge_map[wid] = {
                    "wall_4t_off_ms": off_ms,
                    "wall_4t_default_ms": st_d["steady_ms"],
                    "actual_purge_delta_ms": round(st_d["steady_ms"] - off_ms, 3),
                    "default_stats": st_d,
                }
                purge_cache.write_text(json.dumps(purge_map, indent=2) + "\n", encoding="utf-8")

    if stage in ("all", "distill"):
        for w in workloads:
            wid = w["id"]
            if only_set and wid not in only_set:
                continue
            if wid not in dist_map:
                print(f"[distill] {wid} ...", flush=True)
                dist_map[wid] = distill_workload(w, tag_prefix="cal")
                dist_cache.write_text(json.dumps(dist_map, indent=2) + "\n", encoding="utf-8")

    if stage not in ("all", "eval"):
        return

    missing_d = [w["id"] for w in workloads if w["id"] not in dist_map]
    missing_m = [w["id"] for w in workloads if w["id"] not in meas_map]
    if missing_d or missing_m:
        raise RuntimeError(f"Missing calibration cache: distill={missing_d}, meas={missing_m}")

    # Compare 2 par_contention modes x 2 spill modes x 2 DSB FE laws x 3 overlap laws x 2 predictors
    combos = []
    for par_c in ("smt_alloc_l3", "smt_only"):
        for spill_mode in ("sim_only", "active_chunk_cap"):
            for fe_law in ("dsb_plateau", "dsb_additive"):
                for ov in ("roofline", "rob_partial", "additive"):
                    for pred_bp in ("hsw", "tage"):
                        e1, e4, es2, es4, rows_out = [], [], [], [], []
                        for w in workloads:
                            wid = w["id"]
                            pr = project_from_distillate(
                                dist_map[wid], phys, overlap_law=ov, fe_law=fe_law,
                                predictor=pred_bp, f_4k=0.0, purge_mode="off",
                                spill_mode=spill_mode, par_contention=par_c,
                            )
                            m1 = meas_map[wid]["1t"]["steady_ms"]
                            m2 = meas_map[wid]["2t"]["steady_ms"]
                            m4 = meas_map[wid]["4t"]["steady_ms"]
                            p1 = pr["preds"]["1t"]["pred_ms"]
                            p2 = pr["preds"]["2t"]["pred_ms"]
                            p4 = pr["preds"]["4t"]["pred_ms"]
                            # Scaling prediction: actual_1t * (pred_P / pred_1t)
                            p2_sc = m1 * (p2 / max(p1, 1e-6))
                            p4_sc = m1 * (p4 / max(p1, 1e-6))
                            err1 = (p1 - m1) / m1 * 100.0
                            err4 = (p4 - m4) / m4 * 100.0
                            err2s = (p2_sc - m2) / m2 * 100.0
                            err4s = (p4_sc - m4) / m4 * 100.0
                            e1.append(abs(err1))
                            e4.append(abs(err4))
                            es2.append(abs(err2s))
                            es4.append(abs(err4s))
                            rows_out.append({
                                "id": wid, "family": w["family"],
                                "act_1t": m1, "pred_1t": p1, "err_1t_pct": round(err1, 2),
                                "act_2t": m2, "pred_2t_sc": round(p2_sc, 3), "err_2t_sc_pct": round(err2s, 2),
                                "act_4t": m4, "pred_4t": p4, "err_4t_pct": round(err4, 2),
                                "pred_4t_sc": round(p4_sc, 3), "err_4t_sc_pct": round(err4s, 2),
                                "core_ms": pr["preds"]["1t"]["core_ms"], "branch_ms": pr["preds"]["1t"]["branch_ms"],
                                "l2_ms": pr["preds"]["1t"]["l2_ms"], "l3_dram_ms": round(pr["preds"]["1t"]["l3_ms"] + pr["preds"]["1t"]["dram_ms"], 3),
                                "f_dram": pr["preds"]["1t"]["f_dram"], "ipc_comp": pr["ipc_composite"],
                                "f_audit": pr["f_audit_total"], "f_ser": pr["f_ser"],
                                "peak_live_MB": pr["peak_live_MB"], "xthread_freed_MB": pr["xthread_freed_MB"],
                            })
                        m1_med = round(statistics.median(e1), 2)
                        m4_med = round(statistics.median(e4), 2)
                        s2_med = round(statistics.median(es2), 2)
                        s4_med = round(statistics.median(es4), 2)
                        qual = (m1_med <= 15.0 and m4_med <= 15.0 and s2_med <= 10.0 and s4_med <= 10.0)
                        combos.append({
                            "par_contention": par_c, "spill_mode": spill_mode,
                            "fe_law": fe_law, "overlap_law": ov, "predictor": pred_bp,
                            "med_abs_1t_pct": m1_med,
                            "med_abs_4t_pct": m4_med,
                            "med_abs_2t_scale_pct": s2_med,
                            "med_abs_4t_scale_pct": s4_med,
                            "max_abs_1t_pct": round(max(e1), 2),
                            "max_abs_4t_pct": round(max(e4), 2),
                            "cal_all_pass": qual,
                            "workloads": rows_out,
                        })

    combos.sort(key=lambda c: max(c["med_abs_1t_pct"], c["med_abs_4t_pct"], 1.5 * c["med_abs_2t_scale_pct"], 1.5 * c["med_abs_4t_scale_pct"]))

    # Purge contrast summary on calibration claims_pipe vs claims_infer
    best = combos[0]
    purge_contrast = {}
    for wid in ("cal_c0_claims_pipe", "cal_c0_claims_infer"):
        if wid in purge_map:
            pr_def = project_from_distillate(
                dist_map[wid], phys, overlap_law=best["overlap_law"], fe_law=best["fe_law"],
                predictor=best["predictor"], f_4k=0.0, purge_mode="default",
                spill_mode=best["spill_mode"], par_contention=best["par_contention"],
            )
            purge_contrast[wid] = {
                **purge_map[wid],
                "xthread_freed_MB": pr_def["xthread_freed_MB"],
                "pred_purge_ms": pr_def["preds"]["4t"]["purge_ms"],
                "pred_4t_default_ms": pr_def["preds"]["4t"]["pred_ms"],
            }

    out_p = REPO_ROOT / "research" / "v2_2" / "probes" / "cal_composition_comparison.json"
    out_p.write_text(json.dumps({"n_workloads": len(workloads), "purge_contrast": purge_contrast, "combos": combos}, indent=2) + "\n", encoding="utf-8")

    tsv_lines = ["par_contention\tspill_mode\tfe_law\toverlap_law\tpredictor\tmed_1t%\tmed_4t%\tmed_2t_sc%\tmed_4t_sc%\tmax_1t%\tmax_4t%\tpass"]
    for c in combos:
        tsv_lines.append(
            f"{c['par_contention']}\t{c['spill_mode']}\t{c['fe_law']}\t{c['overlap_law']}\t{c['predictor']}\t"
            f"{c['med_abs_1t_pct']:.2f}\t{c['med_abs_4t_pct']:.2f}\t"
            f"{c['med_abs_2t_scale_pct']:.2f}\t{c['med_abs_4t_scale_pct']:.2f}\t"
            f"{c['max_abs_1t_pct']:.2f}\t{c['max_abs_4t_pct']:.2f}\t{c['cal_all_pass']}"
        )
    out_p.with_suffix(".tsv").write_text("\n".join(tsv_lines) + "\n", encoding="utf-8")
    print("\n=== Calibration Overlap, Spill, Contention & Front-End Law Comparison ===")
    print("\n".join(tsv_lines[:16]))
    print(f"\nBest combo: {best['par_contention']} / {best['spill_mode']} / {best['fe_law']} / {best['overlap_law']} / {best['predictor']} (all_pass={best['cal_all_pass']})")
    for r in best["workloads"]:
        print(
            f"  {r['id']:26s} 1T: {r['act_1t']:7.1f} vs {r['pred_1t']:7.1f} ({r['err_1t_pct']:+6.1f}%) "
            f"| 4T: {r['act_4t']:7.1f} vs {r['pred_4t']:7.1f} ({r['err_4t_pct']:+6.1f}%) "
            f"| sc2={r['err_2t_sc_pct']:+5.1f}% sc4={r['err_4t_sc_pct']:+5.1f}% "
            f"ipc={r['ipc_comp']:.2f} aud={r['f_audit']*100:.0f}% f_ser={r['f_ser']:.3f} f_dram={r['f_dram']:.3f} pk={r['peak_live_MB']:.0f}MB"
        )
    if purge_contrast:
        print("\n=== Calibration Purge Contrast (4T default vs off) ===")
        for wid, pc in purge_contrast.items():
            print(f"  {wid:24s}: xt={pc['xthread_freed_MB']:6.1f}MB pred_purge={pc['pred_purge_ms']:6.1f}ms act_purge={pc['actual_purge_delta_ms']:+6.1f}ms (off={pc['wall_4t_off_ms']:.1f} -> def={pc['wall_4t_default_ms']:.1f}ms)")


if __name__ == "__main__":
    import argparse
    ap = argparse.ArgumentParser()
    ap.add_argument("--eval-cal", action="store_true")
    ap.add_argument("--stage", choices=("all", "measure", "distill", "eval"), default="all")
    ap.add_argument("--only", default=None)
    args = ap.parse_args()
    if args.eval_cal:
        evaluate_calibration(stage=args.stage, only=args.only)
    else:
        print("usage: compose_v2_2.py --eval-cal [--stage all|measure|distill|eval] [--only w1,w2]")
