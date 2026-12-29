"""Reproducible forensic audit of archived 0da98b4 development diagnostics.

Reads only already-opened development/sizing/diagnostic archives from 0da98b4:
- repeatability/records/sizing.json.gz (3 sizing sources: disasters, parcel, sequence)
- repeatability/records/nested.json.gz (3 sizing sources x 3 sequential pools + clocks)
- dispersion/scans.json.gz (zero-allocation fixed-work numeric scanner)

Never reads confirmation.json.gz or refits coefficients to splits A/B/C/D.
"""

import gzip
import hashlib
import json
import math
import statistics
import subprocess
from bisect import bisect_right
from collections import defaultdict
from pathlib import Path

import numpy as np

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[3]
REPEAT = HERE.parent / "repeatability" / "records"
DISP = HERE.parent / "dispersion"
BASE_COMMIT = "0da98b4f304488a175dfcc5a2d28453b3403b692"
STAGES = ("rows", "merge", "write_schema", "rewrite", "materialise", "reorder")

SOURCES = {
    "sizing": REPEAT / "sizing.json.gz",
    "nested": REPEAT / "nested.json.gz",
    "scans": DISP / "scans.json.gz",
}


def sha256(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def load_gz(path: Path):
    return json.loads(gzip.decompress(path.read_bytes()))


def acf(xs, lags):
    arr = np.asarray(xs, dtype=float)
    arr = arr - arr.mean()
    denom = float(np.dot(arr, arr))
    out = {}
    for lag in lags:
        if lag >= len(arr) or denom == 0.0:
            out[str(lag)] = 0.0
        else:
            out[str(lag)] = float(np.dot(arr[:-lag], arr[lag:]) / denom)
    return out


def analyze_sizing_acf(sizing):
    t0 = sizing["meta"]["start"]["monotonic_ns"]
    cell_vals = defaultdict(list)
    jobs = []
    for ep_i, ep in enumerate(sizing["epochs"]):
        for job, start, end, res in ep["jobs"]:
            name, p, mode, arm, rep, traced, _ = job
            _, calls, _ = res["pools"][0]
            skip = 4 if mode == "fresh" else 8
            ret = calls[skip:]
            med_w = float(np.median([c[2] - c[1] for c in ret])) / 1e3
            med_c = float(np.median([c[3] for c in ret])) / 1e3
            cell_vals[(name, p, mode)].append(med_w)
            jobs.append((start - t0, ep_i, name, p, mode, arm, rep, med_w, med_c))
    cell_p10 = {k: float(np.percentile(v, 10)) for k, v in cell_vals.items()}
    jobs.sort(key=lambda x: x[0])
    z = [math.log(j[7] / cell_p10[(j[2], j[3], j[4])]) for j in jobs]
    # Also compute same-cell vs cross-cell lag-1 correlation
    cross_pairs = [
        (z[i], z[i + 1])
        for i in range(len(jobs) - 1)
        if jobs[i][2] != jobs[i + 1][2]
    ]
    cx = np.array([a for a, _ in cross_pairs])
    cy = np.array([b for _, b in cross_pairs])
    cross_r = float(np.corrcoef(cx, cy)[0, 1])
    # Per-cell log(W) vs log(C) correlation and CPU/wall ratio
    cell_summary = {}
    by_cell = defaultdict(list)
    for j in jobs:
        by_cell[f"{j[2]}/{j[3]}T/{j[4]}"].append((j[7], j[8]))
    for k, rows in sorted(by_cell.items()):
        w = np.array([a for a, _ in rows])
        c = np.array([b for _, b in rows])
        cell_summary[k] = {
            "n": len(rows),
            "wall_p10_us": float(np.percentile(w, 10)),
            "wall_p50_us": float(np.percentile(w, 50)),
            "wall_p90_us": float(np.percentile(w, 90)),
            "cpu_over_wall_p50": float(np.median(c / w)),
            "corr_log_wall_cpu": float(np.corrcoef(np.log(w), np.log(c))[0, 1]),
        }
    return {
        "n_processes": len(jobs),
        "chronological_acf": acf(z, [1, 2, 3, 5, 10, 20, 50, 108]),
        "cross_source_lag1_r": cross_r,
        "cross_source_pairs": len(cross_pairs),
        "cells": cell_summary,
    }


def analyze_nested(nested):
    # 1. Task CPU bimodality & concurrency stratification (traced)
    task_data = defaultdict(list)
    interval_data = defaultdict(list)
    # 2. Warm physical-buffer vs randomized-label ANOVA confounder (bare & traced)
    warm_buf = defaultdict(lambda: np.zeros((12, 3)))
    warm_lbl = defaultdict(lambda: np.zeros((12, 3)))
    warm_calls_buf = defaultdict(list)
    # 3. Fresh within-pool call resampling error vs observed pool MS (bare)
    fresh_calls = defaultdict(lambda: np.zeros((12, 3, 8)))

    for ep in nested["epochs"]:
        for job, start, end, res in ep["jobs"]:
            name, p, mode, arm, rep, traced, plan_pools = job
            skip = 4 if mode == "fresh" else 8
            if mode == "warm":
                for pi, ((a_slot, _), (_, calls, _)) in enumerate(
                    zip(plan_pools, res["pools"], strict=True)
                ):
                    ret = calls[skip:]
                    b0 = [c[2] - c[1] for c in ret if c[0] == 0]
                    b1 = [c[2] - c[1] for c in ret if c[0] == 1]
                    d_buf = math.log(statistics.median(b1)) - math.log(
                        statistics.median(b0)
                    )
                    # Label B minus Label A: if a_slot == 0 then B is buf 1 (d_buf); else B is buf 0 (-d_buf)
                    d_lbl = d_buf if a_slot == 0 else -d_buf
                    key = (traced, name, p)
                    warm_buf[key][rep, pi] = d_buf
                    warm_lbl[key][rep, pi] = d_lbl
                    if not traced:
                        warm_calls_buf[(name, p)].append((rep, pi, a_slot, ret))
            elif not traced:
                for pi, (_, calls, _) in enumerate(res["pools"]):
                    fresh_calls[(name, p)][rep, pi] = [
                        float(c[2] - c[1]) for c in calls[skip:]
                    ]

            if not traced:
                continue
            for pi, (workers, calls, clocks) in enumerate(res["pools"]):
                starts = [c[1] for c in calls]
                by_c = [defaultdict(list) for _ in calls]
                for w_idx, evs in enumerate(clocks):
                    for st, idx, cnt, a, b, ca, cb in evs:
                        j = bisect_right(starts, a) - 1
                        by_c[j][st].append((a, b, idx, cnt, w_idx, ca, cb))
                for j in range(skip, len(calls)):
                    ev = by_c[j]
                    s, e = calls[j][1], calls[j][2]
                    w = {st: (ev[st][0][0], ev[st][0][1]) for st in STAGES}
                    tasks = sorted(ev["parse"], key=lambda x: x[2])
                    t_start = min(x[0] for x in tasks)
                    t_end = max(x[1] for x in tasks)
                    active_w = len({x[4] for x in tasks})
                    if mode == "fresh":
                        interval_data[(name, p)].append(
                            {
                                "wall": (e - s) / 1e3,
                                "pre": (w["rows"][0] - s) / 1e3,
                                "rows": (w["rows"][1] - w["rows"][0]) / 1e3,
                                "launch": (t_start - w["rows"][0]) / 1e3,
                                "ret_gap": (w["rows"][1] - t_end) / 1e3,
                                "gap_r_m": (w["merge"][0] - w["rows"][1]) / 1e3,
                                "merge": (w["merge"][1] - w["merge"][0]) / 1e3,
                                "gap_m_ws": (w["write_schema"][0] - w["merge"][1])
                                / 1e3,
                                "ws": (w["write_schema"][1] - w["write_schema"][0])
                                / 1e3,
                                "gap_ws_rw": (w["rewrite"][0] - w["write_schema"][1])
                                / 1e3,
                                "rw": (w["rewrite"][1] - w["rewrite"][0]) / 1e3,
                                "mat": (w["materialise"][1] - w["materialise"][0])
                                / 1e3,
                                "reo": (w["reorder"][1] - w["reorder"][0]) / 1e3,
                                "post": (e - w["reorder"][1]) / 1e3,
                                "missing_w": int(active_w < p),
                            }
                        )
                    for t in tasks:
                        a, b, idx, cnt, w_id, ca, cb = t
                        dur = b - a
                        ov = 0
                        for o in tasks:
                            if o[4] == w_id:
                                continue
                            lo, hi = max(a, o[0]), min(b, o[1])
                            if hi > lo:
                                ov += hi - lo
                        mean_other = ov / dur if dur > 0 else 0.0
                        task_data[(name, p)].append(((cb - ca) / 1e3, mean_other))

    # Summarize task bimodality & concurrency
    bimodality = {}
    for (name, p), rows in sorted(task_data.items()):
        cpus = np.array([r[0] for r in rows])
        others = np.array([r[1] for r in rows])
        p05 = float(np.percentile(cpus, 5))
        ratios = cpus / p05
        entry = {
            "n_tasks": len(rows),
            "p05_us": p05,
            "fast_lt_1_35_pct": float(100 * np.mean(ratios < 1.35)),
            "valley_1_35_1_60_pct": float(
                100 * np.mean((ratios >= 1.35) & (ratios < 1.60))
            ),
            "peak2_1_60_2_00_pct": float(
                100 * np.mean((ratios >= 1.60) & (ratios <= 2.00))
            ),
            "tail_gt_2_00_pct": float(100 * np.mean(ratios > 2.00)),
        }
        if p > 1:
            solo = ratios[others < 0.05]
            conc1 = ratios[(others >= 0.95) & (others < 1.2)]
            conc2 = ratios[(others >= 1.2) & (others < 2.2)]
            conc3 = ratios[others >= 2.2]
            def bucket(arr):
                return {
                    "n": int(len(arr)),
                    "med_ratio": float(np.median(arr)) if len(arr) else None,
                    "peak2_pct": float(100 * np.mean((arr >= 1.6) & (arr <= 2.0)))
                    if len(arr)
                    else None,
                }
            entry["by_concurrency"] = {
                "solo": bucket(solo),
                "one_other": bucket(conc1),
                "two_other": bucket(conc2),
                "three_other": bucket(conc3),
            }
        bimodality[f"{name}/{p}T"] = entry

    # Summarize 13-interval breakdown
    intervals = {}
    fields = [
        "pre",
        "rows",
        "launch",
        "ret_gap",
        "gap_r_m",
        "merge",
        "gap_m_ws",
        "ws",
        "gap_ws_rw",
        "rw",
        "mat",
        "reo",
        "post",
    ]
    for (name, p), rows in sorted(interval_data.items()):
        wall = np.array([r["wall"] for r in rows])
        vw = float(np.var(wall, ddof=1))
        cell = {
            "n_calls": len(rows),
            "missing_worker_pct": float(100 * np.mean([r["missing_w"] for r in rows])),
            "wall_p50_us": float(np.median(wall)),
            "wall_p90_us": float(np.percentile(wall, 90)),
            "parts": {},
        }
        for f in fields:
            x = np.array([r[f] for r in rows])
            cov_share = float(100 * np.cov(x, wall, ddof=1)[0, 1] / vw) if vw else 0.0
            cell["parts"][f] = {
                "p50_us": float(np.median(x)),
                "p90_us": float(np.percentile(x, 90)),
                "iqr_us": float(np.percentile(x, 75) - np.percentile(x, 25)),
                "cov_share_pct": cov_share,
            }
        intervals[f"{name}/{p}T"] = cell

    # Summarize warm buffer-vs-label confounder + finite-k pool noise
    def anova_2level(mat):
        # shape (12, 3)
        grand = mat.mean()
        p_means = mat.mean(axis=1, keepdims=True)
        ss_proc = float(3 * np.sum((p_means - grand) ** 2))
        ss_pool = float(np.sum((mat - p_means) ** 2))
        ms_proc = ss_proc / (mat.shape[0] - 1)
        ms_pool = ss_pool / (mat.shape[0] * (mat.shape[1] - 1))
        return {
            "ms_proc": ms_proc,
            "ms_pool": ms_pool,
            "var_proc": (ms_proc - ms_pool) / 3.0,
            "var_pool": ms_pool,
        }

    slot_confounder = {}
    rng = np.random.default_rng(20261229)
    for (traced, name, p) in sorted(warm_buf):
        if traced:
            continue
        k = f"{name}/{p}T"
        lbl_a = anova_2level(warm_lbl[(False, name, p)])
        buf_a = anova_2level(warm_buf[(False, name, p)])
        # Bootstrap finite-k (k=8) median-contrast sampling variance inside each pool:
        # both quartet-preserving (4 ABBA/BAAB quartets) and naive i.i.d.
        boot_iid = []
        boot_q = []
        for rep, pi, a_slot, ret in warm_calls_buf[(name, p)]:
            b0 = np.log(np.asarray([c[2] - c[1] for c in ret if c[0] == 0], dtype=float))
            b1 = np.log(np.asarray([c[2] - c[1] for c in ret if c[0] == 1], dtype=float))
            i0 = rng.integers(0, len(b0), size=(512, len(b0)))
            i1 = rng.integers(0, len(b1), size=(512, len(b1)))
            boot_iid.append(
                float(np.var(np.median(b1[i1], axis=1) - np.median(b0[i0], axis=1), ddof=1))
            )
            # 4 intact ABBA/BAAB quartets (each has two slot-0 and two slot-1 calls)
            q0 = np.array(
                [
                    [math.log(c[2] - c[1]) for c in ret[4 * q : 4 * q + 4] if c[0] == 0]
                    for q in range(4)
                ]
            )  # (4, 2)
            q1 = np.array(
                [
                    [math.log(c[2] - c[1]) for c in ret[4 * q : 4 * q + 4] if c[0] == 1]
                    for q in range(4)
                ]
            )  # (4, 2)
            qi = rng.integers(0, 4, size=(512, 4))
            d0 = q0[qi].reshape(512, 8)
            d1 = q1[qi].reshape(512, 8)
            boot_q.append(
                float(np.var(np.median(d1, axis=1) - np.median(d0, axis=1), ddof=1))
            )
        est_iid = float(np.mean(boot_iid))
        est_q = float(np.mean(boot_q))
        slot_confounder[k] = {
            "randomized_label_anova": lbl_a,
            "physical_buffer_anova": buf_a,
            "finite_k8_iid_boot_var": est_iid,
            "finite_k8_quartet_boot_var": est_q,
            "finite_k8_quartet_share_of_pool_ms_pct": float(
                100 * est_q / buf_a["ms_pool"]
            )
            if buf_a["ms_pool"] > 0
            else None,
        }

    # Finite-k call-median noise in fresh bare nested (matches variance.py log(median(raw)))
    fresh_k_noise = {}
    for (name, p), arr in sorted(fresh_calls.items()):
        meds = np.log(np.median(arr, axis=2))  # (12, 3)
        a2 = anova_2level(meds)
        boot_vars = []
        for rep in range(12):
            for pi in range(3):
                c = arr[rep, pi]
                idx = rng.integers(0, len(c), size=(512, len(c)))
                boot_vars.append(float(np.var(np.log(np.median(c[idx], axis=1)), ddof=1)))
        est = float(np.mean(boot_vars))
        fresh_k_noise[f"{name}/{p}T"] = {
            "summary_anova": a2,
            "finite_k8_boot_var": est,
            "finite_k8_share_of_pool_ms_pct": float(100 * est / a2["ms_pool"])
            if a2["ms_pool"] > 0
            else None,
        }

    return {
        "task_bimodality": bimodality,
        "fresh_13_intervals": intervals,
        "warm_slot_and_k8_confounder": slot_confounder,
        "fresh_k8_pool_noise": fresh_k_noise,
    }


def analyze_scans(scans):
    # Quantify zero-alloc 4T lockstep pairing in dispersion/scans.json.gz
    by_p = defaultdict(list)
    pairs_4t = []
    for run in scans["runs"]:
        p = run["p"]
        for row in run["rows"]:
            count, quarter, rate, host, enter_d, span, finish_d, work = row
            if rate != 0 or quarter or count != 2048:
                continue
            by_w = defaultdict(list)
            for w, a, b, cost, done, tot in work:
                by_p[p].append(cost / 1e3)
                by_w[w].append(cost / 1e3)
            if p == 4:
                meds = {w: float(np.median(v)) for w, v in by_w.items()}
                slow_ws = sorted(w for w, m in meds.items() if m > 260.0)
                fast_ws = sorted(w for w, m in meds.items() if m <= 260.0)
                pair_diffs = []
                if len(slow_ws) in (2, 4):
                    # Match closest slow worker pairs
                    rem = list(slow_ws)
                    while len(rem) >= 2:
                        w0 = rem.pop(0)
                        w1 = min(rem, key=lambda w: abs(meds[w] - meds[w0]))
                        rem.remove(w1)
                        k = min(len(by_w[w0]), len(by_w[w1]))
                        diffs = [abs(by_w[w0][i] - by_w[w1][i]) for i in range(k)]
                        pair_diffs.append(
                            {
                                "workers": [w0, w1],
                                "meds_us": [round(meds[w0], 1), round(meds[w1], 1)],
                                "task_abs_diff_med_us": float(np.median(diffs)),
                            }
                        )
                pairs_4t.append(
                    {
                        "rep": run["rep"],
                        "span_us": span / 1e3,
                        "n_slow_workers": len(slow_ws),
                        "n_fast_workers": len(fast_ws),
                        "matched_slow_pairs": pair_diffs,
                    }
                )
    dist = {}
    for p, xs in sorted(by_p.items()):
        arr = np.asarray(xs, dtype=float)
        p05 = float(np.percentile(arr, 5))
        r = arr / p05
        dist[f"{p}T"] = {
            "n_tasks": len(xs),
            "p05_us": p05,
            "fast_lt_1_4_pct": float(100 * np.mean(r < 1.4)),
            "valley_1_4_2_0_pct": float(100 * np.mean((r >= 1.4) & (r < 2.0))),
            "peak2_2_0_2_5_pct": float(100 * np.mean((r >= 2.0) & (r <= 2.5))),
        }
    return {"n2048_distribution": dist, "four_thread_lockstep_states": pairs_4t}


def main():
    # Confirm archived base evidence is untouched
    base_tree = subprocess.check_output(
        ["git", "rev-parse", f"{BASE_COMMIT}:research/v2_4/results/repeatability"],
        cwd=ROOT,
        text=True,
    ).strip()
    head_tree = subprocess.check_output(
        ["git", "rev-parse", "HEAD:research/v2_4/results/repeatability"],
        cwd=ROOT,
        text=True,
    ).strip()
    assert base_tree == head_tree, "repeatability evidence altered"

    out = {
        "base_commit": BASE_COMMIT,
        "repeatability_tree": head_tree,
        "source_digests": {k: sha256(v) for k, v in SOURCES.items()},
        "sizing_temporal": analyze_sizing_acf(load_gz(SOURCES["sizing"])),
        "nested_anatomy": analyze_nested(load_gz(SOURCES["nested"])),
        "zero_alloc_scans": analyze_scans(load_gz(SOURCES["scans"])),
    }
    dst = HERE / "forensics.json"
    dst.write_text(json.dumps(out, indent=2, sort_keys=True) + "\n")
    print(f"Wrote {dst} ({dst.stat().st_size} bytes)")
    # Print concise key findings
    print(
        "Sizing cross-source lag-1 r:",
        round(out["sizing_temporal"]["cross_source_lag1_r"], 4),
    )
    print(
        "4T scan states (n_slow -> spans):",
        [
            (x["rep"], x["n_slow_workers"], round(x["span_us"], 1))
            for x in out["zero_alloc_scans"]["four_thread_lockstep_states"]
        ],
    )
    print("\nWarm slot-flip & finite-k=8 confounder (bare nested):")
    for k, v in out["nested_anatomy"]["warm_slot_and_k8_confounder"].items():
        rl = v["randomized_label_anova"]
        pb = v["physical_buffer_anova"]
        print(
            f"  {k:12s}: lbl_var(proc={rl['var_proc']:+.4f}, pool={rl['var_pool']:.4f}) | "
            f"buf_var(proc={pb['var_proc']:+.4f}, pool={pb['var_pool']:.4f}) | "
            f"k8_quartet_share={v['finite_k8_quartet_share_of_pool_ms_pct']:.1f}%"
        )
    print("\nFresh finite-k=8 share of pool MS (bare nested):")
    for k, v in out["nested_anatomy"]["fresh_k8_pool_noise"].items():
        print(
            f"  {k:12s}: proc={v['summary_anova']['var_proc']:+.4f}, pool={v['summary_anova']['var_pool']:.4f} | "
            f"k8_boot_share={v['finite_k8_share_of_pool_ms_pct']:.1f}%"
        )


if __name__ == "__main__":
    main()
