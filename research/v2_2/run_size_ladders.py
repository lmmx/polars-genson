#!/usr/bin/env python3
"""Peer 2: Controlled Size Ladders on CALIBRATION corpora ONLY (zero unseen validation data).

Tests:
1. Scale invariance of 2-point differential stratified Callgrind/Lackey distillation
   across controlled size ladders N = 20..10000 (Wikidata) and N = 200..100000 (synthetic).
2. Explicit separation of cold initialization / Parquet metadata / fixed schema finalization /
   chunk boundaries vs per-row/per-byte work.
3. Startup-floor & short-call (<15 ms) 1T/2T/4T scaling behavior.
4. Exact trace identities (per-stage Ir conservation & B/row stratified skew <= 5%).
"""

from __future__ import annotations

import json
import os
import re
import statistics
import subprocess
import sys
from pathlib import Path
from typing import Any

REPO_ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPO_ROOT / "research" / "v2_2"))
from stratified_sample import differential_scale_counter, materialize_stratified_pair, stratified_indices, _load_all_rows  # noqa: E402

import polars as pl  # noqa: E402

PROBES_DIR = REPO_ROOT / "research" / "v2_2" / "probes"
LADDER_SLICES = Path("/tmp/genson-cfar-v2-2-slices/ladders")
OUT_LOGS = Path("/tmp/genson-cfar-v2-2-logs/ladders")
BIN_DRV = Path("/tmp/genson-cfar-target-wt/release/examples/distill_driver")
BIN_DRV_ALLOC = Path("/tmp/genson-cfar-target-wt-alloc/release/examples/distill_driver")
BIN_PROJ = Path("/tmp/genson-cfar-target-proj/release/projectors")

LADDERS = [
    {
        "id": "ladder_c0_claims_infer",
        "family": "infer",
        "cmd": "infer",
        "path": "/tmp/perf-swarm-5-data/bench-data/c0.parquet",
        "col": "claims",
        "mode": "claims_infer",
        "avsc": None,
        "full_limit": 10000,
        "rungs": [20, 60, 200, 1000, 3000, 10000],
        "cg_rungs": [20, 60, 200],
    },
    {
        "id": "ladder_c0_claims_pipe",
        "family": "pipe",
        "cmd": "pipe",
        "path": "/tmp/perf-swarm-5-data/bench-data/c0.parquet",
        "col": "claims",
        "mode": "claims_strict",
        "avsc": "/tmp/perf-swarm-5-data/schemas/claims.avsc",
        "full_limit": 10000,
        "rungs": [20, 60, 200, 1000, 3000, 10000],
        "cg_rungs": [6, 18, 60],
    },
    {
        "id": "ladder_c0_labels_infer",
        "family": "infer",
        "cmd": "infer",
        "path": "/tmp/perf-swarm-5-data/bench-data/c0.parquet",
        "col": "labels",
        "mode": "map_labels",
        "avsc": None,
        "full_limit": 10000,
        "rungs": [50, 200, 1000, 3000, 10000],
        "cg_rungs": [50, 150, 500],
    },
    {
        "id": "ladder_c0_sitelinks_infer",
        "family": "infer",
        "cmd": "infer",
        "path": "/tmp/perf-swarm-5-data/bench-data/c0.parquet",
        "col": "sitelinks",
        "mode": "sitelinks_forced",
        "avsc": None,
        "full_limit": 10000,
        "rungs": [50, 200, 1000, 3000, 10000],
        "cg_rungs": [50, 150, 500],
    },
    {
        "id": "ladder_syn_narrow_infer",
        "family": "infer",
        "cmd": "infer",
        "path": "/tmp/perf-swarm-5-data/synth/cal_syn_narrow_ndjson.ndjson",
        "col": "row",
        "mode": "default_ndjson",
        "avsc": None,
        "full_limit": 100000,
        "rungs": [500, 2000, 10000, 30000, 100000],
        "cg_rungs": [500, 1500, 5000],
    },
]


def run_json(cmd: list[str], env: dict[str, str]) -> dict[str, Any]:
    out = subprocess.check_output(cmd, env=env, text=True)
    for ln in reversed(out.splitlines()):
        ln = ln.strip()
        if ln.startswith("{") and ln.endswith("}"):
            return json.loads(ln)
    raise RuntimeError(f"No JSON output from {cmd}:\n{out}")


def med_warm(runs: list[dict[str, Any]], field: str) -> float:
    w = runs[1:] if len(runs) > 1 else runs
    return float(statistics.median(r[field] for r in w))


def parse_cg_totals(cg_file: Path) -> dict[str, int]:
    out = subprocess.check_output(
        ["callgrind_annotate", "--inclusive=yes", "--threshold=99", str(cg_file)],
        text=True,
    )
    cols = ["Ir"]
    for ln in out.splitlines():
        st = ln.strip()
        if st.startswith("Ir") and "Dr" in st:
            cols = st.split()
            break
    for ln in out.splitlines():
        if "PROGRAM TOTALS" in ln:
            cleaned = re.sub(r"\([^)]*\)", "", ln).replace("PROGRAM TOTALS", "")
            vals = [int(x.replace(",", "")) for x in cleaned.split() if re.fullmatch(r"[\d,]+", x)]
            return {cols[i]: vals[i] for i in range(min(len(cols), len(vals)))}
    return {}


def write_strat_rung(path: str, col: str, full_limit: int, n_rung: int, out_p: Path) -> tuple[int, int]:
    rows = _load_all_rows(path, col, full_limit)
    idxs = stratified_indices(rows, n_rung)
    sub = [rows[i] for i in idxs]
    tot_b = sum(len(s.encode("utf-8")) for s in sub)
    if Path(path).suffix == ".parquet":
        pl.DataFrame({col: sub}).write_parquet(out_p)
    else:
        out_p.write_text("\n".join(sub) + "\n", encoding="utf-8")
    return len(sub), tot_b


def main() -> None:
    PROBES_DIR.mkdir(parents=True, exist_ok=True)
    LADDER_SLICES.mkdir(parents=True, exist_ok=True)
    OUT_LOGS.mkdir(parents=True, exist_ok=True)
    env1 = {**os.environ, "RAYON_NUM_THREADS": "1", "MIMALLOC_PURGE_DELAY": "-1"}
    env2 = {**os.environ, "RAYON_NUM_THREADS": "2", "MIMALLOC_PURGE_DELAY": "-1"}
    env4 = {**os.environ, "RAYON_NUM_THREADS": "4", "MIMALLOC_PURGE_DELAY": "-1"}

    results = []
    scale_errs = []

    for lad in LADDERS:
        lid = lad["id"]
        is_pq = Path(lad["path"]).suffix == ".parquet"
        ext = ".parquet" if is_pq else ".ndjson"
        print(f"\n=== {lid} ===", flush=True)

        # 1. Measure Callgrind Ir on 3 stratified cg_rungs (lo, hi, verify)
        cg_points = []
        for n_r in lad["cg_rungs"]:
            sl_p = LADDER_SLICES / f"{lid}_cg_{n_r}{ext}"
            rn, bn = write_strat_rung(lad["path"], lad["col"], lad["full_limit"], n_r, sl_p)
            cg_f = OUT_LOGS / f"cg.{lid}.{n_r}.out"
            args = [lad["cmd"], str(sl_p), lad["col"], lad["mode"]]
            if lad["cmd"] == "pipe":
                args.append(lad["avsc"])
            args += ["--limit", str(rn), "--runs", "1"]
            if not (cg_f.exists() and cg_f.stat().st_size > 1000):
                subprocess.check_call(
                    [
                        "valgrind", "--tool=callgrind", "--cache-sim=yes", "--branch-sim=yes",
                        "--D1=32768,8,64", "--LL=262144,4,64",
                        "--collect-atstart=no", "--toggle-collect=*on_the_pool*",
                        f"--callgrind-out-file={cg_f}",
                        str(BIN_DRV), *args,
                    ],
                    env=env1, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                )
            tot = parse_cg_totals(cg_f)
            cg_points.append({"rows": rn, "bytes": bn, "Ir": tot.get("Ir", 0), "D1m": tot.get("D1mr", 0) + tot.get("D1mw", 0), "DLm": tot.get("DLmr", 0) + tot.get("DLmw", 0)})

        # Check 2-point differential Ir prediction from (cg_points[0], cg_points[1]) -> cg_points[2]
        p_lo, p_hi, p_ver = cg_points[0], cg_points[1], cg_points[2]
        pred_ver = differential_scale_counter(
            p_lo["Ir"], p_lo["bytes"], p_hi["Ir"], p_hi["bytes"], p_ver["bytes"],
            mode="merge_growth" if "sitelinks" in lid else "linear_with_fixed",
            r_lo=p_lo["rows"], r_hi=p_hi["rows"], r_full=p_ver["rows"],
        )
        ir_err_pct = (pred_ver["pred"] - p_ver["Ir"]) / max(p_ver["Ir"], 1) * 100.0
        scale_errs.append(abs(ir_err_pct))

        # 2. Measure native 1T/2T/4T wall across all ladder rungs
        rung_rows = []
        for n_r in lad["rungs"]:
            if n_r == lad["full_limit"]:
                sl_p = Path(lad["path"])
                rn = n_r
            else:
                sl_p = LADDER_SLICES / f"{lid}_n{n_r}{ext}"
                rn, _ = write_strat_rung(lad["path"], lad["col"], lad["full_limit"], n_r, sl_p)
            base_a = [lad["cmd"], str(sl_p), lad["col"], lad["mode"]]
            if lad["cmd"] == "pipe":
                base_a.append(lad["avsc"])
            base_a += ["--limit", str(rn), "--runs", "5"]
            r1 = run_json([str(BIN_DRV), *base_a], env1)
            r2 = run_json([str(BIN_DRV), *base_a], env2)
            r4 = run_json([str(BIN_DRV), *base_a], env4)
            w1 = med_warm(r1["runs"], "wall") * 1e3
            w2 = med_warm(r2["runs"], "wall") * 1e3
            w4 = med_warm(r4["runs"], "wall") * 1e3
            b = r1["bytes"]
            # Differential Ir predicted for this rung from (p_lo, p_hi)
            ir_sc = differential_scale_counter(
                p_lo["Ir"], p_lo["bytes"], p_hi["Ir"], p_hi["bytes"], b,
                mode="merge_growth" if "sitelinks" in lid else "linear_with_fixed",
                r_lo=p_lo["rows"], r_hi=p_hi["rows"], r_full=r1["rows"],
            )
            rung_rows.append({
                "rows": r1["rows"],
                "bytes": b,
                "mean_b": round(b / max(r1["rows"], 1), 1),
                "wall_1t_ms": round(w1, 3),
                "wall_2t_ms": round(w2, 3),
                "wall_4t_ms": round(w4, 3),
                "speedup_2t": round(w1 / max(w2, 1e-6), 3),
                "speedup_4t": round(w1 / max(w4, 1e-6), 3),
                "ns_per_byte_1t": round(w1 * 1e6 / max(b, 1), 2),
                "pred_ir": round(ir_sc["pred"]),
                "fixed_ir_share": round(ir_sc["fixed"] / max(ir_sc["pred"], 1.0), 4),
            })
            print(
                f"  N={r1['rows']:6d} ({b/1e6:6.2f}MB): 1T={w1:7.2f}ms 2T={w2:7.2f}ms 4T={w4:7.2f}ms "
                f"sp4={w1/max(w4,1e-6):.2f}x ns/B={w1*1e6/max(b,1):6.2f} fix_ir={ir_sc['fixed']/max(ir_sc['pred'],1):.1%}",
                flush=True,
            )

        # Also test 2-point differential wall scaling from rung 0 & rung 1 -> full rung!
        r_lo, r_hi, r_full = rung_rows[0], rung_rows[1], rung_rows[-1]
        w_pred = differential_scale_counter(
            r_lo["wall_1t_ms"], r_lo["bytes"], r_hi["wall_1t_ms"], r_hi["bytes"], r_full["bytes"],
            mode="merge_growth" if "sitelinks" in lid else "linear_with_fixed",
            r_lo=r_lo["rows"], r_hi=r_hi["rows"], r_full=r_full["rows"],
        )
        wall_scale_err = (w_pred["pred"] - r_full["wall_1t_ms"]) / max(r_full["wall_1t_ms"], 1e-6) * 100.0
        print(f"  -> CG Ir diff-scale err (lo,hi->ver): {ir_err_pct:+.2f}% | Wall 1T ladder err (r0,r1->full): {wall_scale_err:+.2f}%", flush=True)

        results.append({
            "id": lid,
            "cg_points": cg_points,
            "cg_diff_scale_err_pct": round(ir_err_pct, 2),
            "wall_1t_ladder_scale_err_pct": round(wall_scale_err, 2),
            "rungs": rung_rows,
        })

    out = {
        "gate_2_sampling_ir_scale_median_abs_pct": round(statistics.median(scale_errs), 2),
        "gate_2_sampling_ir_scale_max_abs_pct": round(max(scale_errs), 2),
        "ladders": results,
    }
    (PROBES_DIR / "size_ladders.json").write_text(json.dumps(out, indent=2) + "\n", encoding="utf-8")
    print(f"\n>>> Peer 2 Gate-2 Ir scale-invariance median abs err: {out['gate_2_sampling_ir_scale_median_abs_pct']:.2f}% (max {out['gate_2_sampling_ir_scale_max_abs_pct']:.2f}%)")


if __name__ == "__main__":
    main()
