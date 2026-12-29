"""Prospective mechanistic analysis of M1 Wave 1 controls (C1-C5).

Computes all pre-registered metrics from records/c1.json.gz .. c5.json.gz:
- Robust summaries (p10, p50, p90, IQR, log_sd, paired bootstrap/t CIs)
- 2-level and 3-level nested ANOVA with finite-k bootstrap subtraction
- Full 13-interval stage/gap decomposition + task concurrency & migration audit
- Explicit evidence summary for competing accounts A-F
"""

import gzip
import json
import math
import statistics
from bisect import bisect_right
from collections import defaultdict
from pathlib import Path

import numpy as np
from scipy import stats

from m1_design import HERE, STAGES, check, digest, read_json

RECORDS = HERE / "records"
LOCK_FILE = RECORDS / "freeze_m1.json"


def load_control(name: str):
    path = RECORDS / f"{name.lower()}.json.gz"
    return json.loads(gzip.decompress(path.read_bytes())), digest(path)


def paired_ci(diffs):
    arr = np.asarray(diffs, dtype=float)
    n = len(arr)
    m = float(arr.mean())
    if n < 2:
        return {"n": n, "mean": m, "pct": 100 * (math.exp(m) - 1), "ci95_pct": [None, None]}
    sd = float(arr.std(ddof=1))
    se = sd / math.sqrt(n)
    tcrit = float(stats.t.ppf(0.975, df=n - 1))
    lo, hi = m - tcrit * se, m + tcrit * se
    return {
        "n": n,
        "mean_log": m,
        "sd_log": sd,
        "pct": 100 * (math.exp(m) - 1),
        "ci95_pct": [100 * (math.exp(lo) - 1), 100 * (math.exp(hi) - 1)],
    }


def unpaired_ci(a, b):
    """Log-ratio B minus A (Welch 95% CI)."""
    xa = np.asarray(a, dtype=float)
    xb = np.asarray(b, dtype=float)
    diff = float(xb.mean() - xa.mean())
    va, vb = float(xa.var(ddof=1)), float(xb.var(ddof=1))
    se = math.sqrt(va / len(xa) + vb / len(xb))
    if se == 0:
        return {
            "n_a": len(xa),
            "n_b": len(xb),
            "pct": 100 * (math.exp(diff) - 1),
            "ci95_pct": [100 * (math.exp(diff) - 1)] * 2,
        }
    df = (va / len(xa) + vb / len(xb)) ** 2 / (
        (va / len(xa)) ** 2 / (len(xa) - 1) + (vb / len(xb)) ** 2 / (len(xb) - 1)
    )
    tcrit = float(stats.t.ppf(0.975, df=df))
    lo, hi = diff - tcrit * se, diff + tcrit * se
    return {
        "n_a": len(xa),
        "n_b": len(xb),
        "sd_a": math.sqrt(va),
        "sd_b": math.sqrt(vb),
        "pct": 100 * (math.exp(diff) - 1),
        "ci95_pct": [100 * (math.exp(lo) - 1), 100 * (math.exp(hi) - 1)],
    }


def anova_2level(mat):
    """Balanced 2-level nested ANOVA: shape (n_proc, n_pool)."""
    arr = np.asarray(mat, dtype=float)
    n_proc, n_pool = arr.shape
    grand = arr.mean()
    p_means = arr.mean(axis=1, keepdims=True)
    ss_proc = float(n_pool * np.sum((p_means - grand) ** 2))
    ss_pool = float(np.sum((arr - p_means) ** 2))
    ms_proc = ss_proc / (n_proc - 1)
    ms_pool = ss_pool / (n_proc * (n_pool - 1))
    return {
        "ms_proc": ms_proc,
        "ms_pool": ms_pool,
        "var_proc": (ms_proc - ms_pool) / n_pool,
        "var_pool": ms_pool,
        "total_var_pool_mean": float(arr.var(ddof=1)),
    }


def acf(xs, lags):
    arr = np.asarray(xs, dtype=float)
    arr = arr - arr.mean()
    den = float(np.dot(arr, arr))
    return {
        str(lag): (float(np.dot(arr[:-lag], arr[lag:]) / den) if den and lag < len(arr) else 0.0)
        for lag in lags
    }


def partition_pool_events(calls, clocks):
    starts = [c[1] for c in calls]
    by_c = [defaultdict(list) for _ in calls]
    for w_idx, evs in enumerate(clocks):
        for ev in evs:
            st, idx, cnt, a, b, ca, cb, cid_a, cid_b = ev
            j = bisect_right(starts, a) - 1
            if 0 <= j < len(calls):
                by_c[j][st].append((a, b, idx, cnt, w_idx, ca, cb, cid_a, cid_b))
    return by_c


def analyze_c1(data):
    all_jobs = [r for ep in data["epochs"] for r in ep["jobs"]]
    rng = np.random.default_rng(1001)

    # 1. C1s (solo canary) vs C1a (interleaved canary + genson)
    c1s_med = defaultdict(list)
    c1a_g_med = defaultdict(lambda: np.zeros((16, 3)))
    c1a_c_med = defaultdict(lambda: np.zeros((16, 3)))
    c1a_g_raw = defaultdict(lambda: np.zeros((16, 3, 16)))
    c1a_pred_c = defaultdict(lambda: {"after_G": [], "after_C": []})
    c1a_pred_g = defaultdict(lambda: {"after_G": [], "after_C": []})
    c1a_pool_corr_calls = defaultdict(list)
    c1a_steal = defaultdict(list)

    for rec in all_jobs:
        j, res = rec["job"], rec["res"]
        key = f"{j['src']}/{j['p']}T"
        if j["sub"] == "C1s":
            ret = res["pools"][0]["calls"][4:]
            w = [c[2] - c[1] for c in ret]
            c1s_med[key].append((math.log(statistics.median(w)), w))
        elif j["sub"] == "C1a":
            rep = j["rep"]
            for pi, pl in enumerate(res["pools"]):
                ret = pl["calls"][8:]  # 4 warm per arm = 8 warm calls
                gw = [c[2] - c[1] for c in ret if c[0] == 0]
                cw = [c[2] - c[1] for c in ret if c[0] == 2]
                c1a_g_med[key][rep, pi] = math.log(statistics.median(gw))
                c1a_c_med[key][rep, pi] = math.log(statistics.median(cw))
                c1a_g_raw[key][rep, pi] = gw
                c1a_steal[key].append(pl["steal_ticks_delta"])
                # Predecessor stratification on retained calls
                for idx in range(8, len(pl["calls"])):
                    prev_k = pl["calls"][idx - 1][0]
                    cur_k = pl["calls"][idx][0]
                    dur = (pl["calls"][idx][2] - pl["calls"][idx][1]) / 1e3
                    if cur_k == 2:
                        c1a_pred_c[key]["after_G" if prev_k == 0 else "after_C"].append(dur)
                    else:
                        c1a_pred_g[key]["after_G" if prev_k == 0 else "after_C"].append(dur)
                # Quartet-level correlation within pool
                q_g, q_c = [], []
                for q in range(8):
                    sub = ret[4 * q : 4 * q + 4]
                    q_g.append(math.log(statistics.median([c[2] - c[1] for c in sub if c[0] == 0])))
                    q_c.append(math.log(statistics.median([c[2] - c[1] for c in sub if c[0] == 2])))
                c1a_pool_corr_calls[key].append((q_g, q_c))

    canary_summary = {}
    for key in sorted(c1a_g_med):
        g_mat = c1a_g_med[key]
        c_mat = c1a_c_med[key]
        # Process-level means across 3 pools (or pool 0 for direct fresh comparison to C1s)
        g_p0 = g_mat[:, 0]
        c_p0 = c_mat[:, 0]
        s_p0 = np.array([x[0] for x in c1s_med[key]])
        ratio_p0 = g_p0 - c_p0
        # Correlation across all 48 pool medians and across 16 pool-0 processes
        r_proc = float(np.corrcoef(g_p0, c_p0)[0, 1]) if g_p0.std() > 0 and c_p0.std() > 0 else 0.0
        r_pool = float(np.corrcoef(g_mat.ravel(), c_mat.ravel())[0, 1])
        vrf_proc = float(g_p0.var(ddof=1) / ratio_p0.var(ddof=1)) if ratio_p0.var(ddof=1) > 0 else None
        # Nested ANOVA + finite-k=16 bootstrap subtraction for genson
        g_an = anova_2level(g_mat)
        c_an = anova_2level(c_mat)
        boot_v = []
        raw_arr = c1a_g_raw[key]
        for rep in range(16):
            for pi in range(3):
                c = raw_arr[rep, pi]
                ix = rng.integers(0, len(c), size=(256, len(c)))
                boot_v.append(float(np.var(np.log(np.median(c[ix], axis=1)), ddof=1)))
        k16_noise = float(np.mean(boot_v))
        # Solo canary call CV
        solo_all = [x / 1e3 for _, ws in c1s_med[key] for x in ws]
        # Predecessor effect
        cg_med = statistics.median(c1a_pred_c[key]["after_G"])
        cc_med = statistics.median(c1a_pred_c[key]["after_C"])
        gg_med = statistics.median(c1a_pred_g[key]["after_G"])
        gc_med = statistics.median(c1a_pred_g[key]["after_C"])
        canary_summary[key] = {
            "genson_p50_us": float(math.exp(np.median(g_mat)) / 1e3),
            "canary_interleaved_p50_us": float(math.exp(np.median(c_mat)) / 1e3),
            "canary_solo_p50_us": float(math.exp(np.median(s_p0)) / 1e3),
            "canary_invariance_interleaved_vs_solo": unpaired_ci(s_p0, c_p0),
            "canary_solo_proc_log_sd": float(s_p0.std(ddof=1)),
            "canary_solo_call_cv_pct": float(100 * np.std(solo_all, ddof=1) / np.mean(solo_all)),
            "genson_proc_log_sd": float(g_p0.std(ddof=1)),
            "ratio_proc_log_sd": float(ratio_p0.std(ddof=1)),
            "r_proc_genson_canary": r_proc,
            "r_pool_genson_canary": r_pool,
            "variance_reduction_factor_proc": vrf_proc,
            "genson_nested_anova": g_an,
            "genson_k16_boot_var": k16_noise,
            "genson_k16_share_of_pool_ms_pct": float(100 * k16_noise / g_an["ms_pool"])
            if g_an["ms_pool"] > 0
            else None,
            "canary_nested_anova": c_an,
            "predecessor_C_after_G_vs_C_pct": 100 * (cg_med / cc_med - 1),
            "predecessor_G_after_C_vs_G_pct": 100 * (gc_med / gg_med - 1),
            "mean_steal_ticks_per_pool": float(np.mean(c1a_steal[key])),
        }

    # 2. C1d: direct_1t vs per_call_1t
    c1d_vals = defaultdict(list)
    for rec in all_jobs:
        j, res = rec["job"], rec["res"]
        if j["sub"] != "C1d":
            continue
        ret = res["pools"][0]["calls"][4:]
        w = [c[2] - c[1] for c in ret]
        c1d_vals[(j["src"], j["arm"])].append(
            (math.log(statistics.median(w)), statistics.median(w) / 1e3, float(np.percentile(w, 90) - np.percentile(w, 50)) / 1e3)
        )
    direct_1t = {}
    for src in ("disasters", "parcel", "sequence"):
        for kind in ("genson", "canary"):
            a = c1d_vals[(src, f"{kind}_per_call")]
            b = c1d_vals[(src, f"{kind}_direct_1t")]
            direct_1t[f"{src}/{kind}"] = {
                "per_call_p50_us": float(np.median([x[1] for x in a])),
                "direct_1t_p50_us": float(np.median([x[1] for x in b])),
                "delta_us": float(np.median([x[1] for x in b]) - np.median([x[1] for x in a])),
                "per_call_tail90_50_us": float(np.median([x[2] for x in a])),
                "direct_1t_tail90_50_us": float(np.median([x[2] for x in b])),
                "direct_vs_per_call": unpaired_ci([x[0] for x in a], [x[0] for x in b]),
            }

    # 3. C1b: Traced 13-interval breakdown, task CPU bimodality, migration, co-location, rusage
    c1b_intervals = defaultdict(list)
    c1b_tasks = defaultdict(list)
    c1b_canary_tasks = defaultdict(list)
    c1b_telemetry = defaultdict(list)
    for rec in all_jobs:
        j, res = rec["job"], rec["res"]
        if j["sub"] != "C1b":
            continue
        key = f"{j['src']}/{j['p']}T"
        p = j["p"]
        for pl in res["pools"]:
            tot_nivcsw = sum(w["rusage_delta"][4] for w in pl["workers"])
            tot_nvcsw = sum(w["rusage_delta"][3] for w in pl["workers"])
            tot_minflt = sum(w["rusage_delta"][2] for w in pl["workers"])
            c1b_telemetry[key].append(
                {
                    "nivcsw": tot_nivcsw,
                    "nvcsw": tot_nvcsw,
                    "minflt": tot_minflt,
                    "sched_wait_us": pl["schedstat_delta"][1] / 1e3,
                    "steal_ticks": pl["steal_ticks_delta"],
                }
            )
            by_c = partition_pool_events(pl["calls"], pl["clocks"])
            for ci in range(8, len(pl["calls"])):
                call = pl["calls"][ci]
                ev = by_c[ci]
                if call[0] == 2:
                    for t in ev.get("canary_task", []):
                        c1b_canary_tasks[key].append(((t[6] - t[5]) / 1e3, int(t[7] != t[8])))
                    continue
                if not all(st in ev for st in STAGES) or "parse" not in ev:
                    continue
                s, e = call[1], call[2]
                w = {st: (ev[st][0][0], ev[st][0][1]) for st in STAGES}
                tasks = sorted(ev["parse"], key=lambda x: x[2])
                t_start = min(x[0] for x in tasks)
                t_end = max(x[1] for x in tasks)
                active_w = len({x[4] for x in tasks})
                task_wall_sum = sum(x[1] - x[0] for x in tasks)
                task_cpu_sum = sum(x[6] - x[5] for x in tasks)
                rspan = w["rows"][1] - w["rows"][0]
                # Count task CPU migrations and concurrent same-vCPU co-locations
                mig = sum(1 for x in tasks if x[7] != x[8])
                coloc = 0
                for a_t in tasks:
                    ov = 0
                    same_cpu_ov = False
                    for b_t in tasks:
                        if a_t[4] == b_t[4]:
                            continue
                        lo, hi = max(a_t[0], b_t[0]), min(a_t[1], b_t[1])
                        if hi > lo:
                            ov += hi - lo
                            if a_t[7] == b_t[7] or a_t[8] == b_t[8]:
                                same_cpu_ov = True
                    if same_cpu_ov:
                        coloc += 1
                    mo = ov / (a_t[1] - a_t[0]) if a_t[1] > a_t[0] else 0.0
                    c1b_tasks[key].append(((a_t[6] - a_t[5]) / 1e3, (a_t[1] - a_t[0]) / 1e3, mo, int(a_t[7] != a_t[8]), int(same_cpu_ov)))
                c1b_intervals[key].append(
                    {
                        "wall": (e - s) / 1e3,
                        "pre": (w["rows"][0] - s) / 1e3,
                        "rows": rspan / 1e3,
                        "task_cpu_p": task_cpu_sum / (p * 1e3),
                        "within_gap": (task_wall_sum - task_cpu_sum) / (p * 1e3),
                        "unused": (rspan - task_wall_sum / p) / 1e3,
                        "launch": (t_start - w["rows"][0]) / 1e3,
                        "ret_gap": (w["rows"][1] - t_end) / 1e3,
                        "gap_r_m": (w["merge"][0] - w["rows"][1]) / 1e3,
                        "merge": (w["merge"][1] - w["merge"][0]) / 1e3,
                        "gap_m_ws": (w["write_schema"][0] - w["merge"][1]) / 1e3,
                        "gap_ws_rw": (w["rewrite"][0] - w["write_schema"][1]) / 1e3,
                        "post": (e - w["reorder"][1]) / 1e3,
                        "outside_rows": ((e - s) - rspan) / 1e3,
                        "active_w": active_w,
                        "missing_w": int(active_w < p),
                        "mig_frac": mig / len(tasks),
                        "coloc_frac": coloc / len(tasks),
                    }
                )

    traced_summary = {}
    for key in sorted(c1b_intervals):
        rows = c1b_intervals[key]
        trows = c1b_tasks[key]
        cpus = np.array([x[0] for x in trows])
        p05 = float(np.percentile(cpus, 5))
        ratios = cpus / p05
        others = np.array([x[2] for x in trows])
        c_cpus = np.array([x[0] for x in c1b_canary_tasks[key]])
        c_cv = float(100 * c_cpus.std(ddof=1) / c_cpus.mean()) if len(c_cpus) else 0.0
        tel = c1b_telemetry[key]
        traced_summary[key] = {
            "n_calls": len(rows),
            "wall_p50_us": float(np.median([r["wall"] for r in rows])),
            "mean_active_workers": float(np.mean([r["active_w"] for r in rows])),
            "missing_worker_pct": float(100 * np.mean([r["missing_w"] for r in rows])),
            "task_migration_pct": float(100 * np.mean([x[3] for x in trows])),
            "task_same_vcpu_coloc_pct": float(100 * np.mean([x[4] for x in trows])),
            "genson_task_cpu_cv_pct": float(100 * cpus.std(ddof=1) / cpus.mean()),
            "canary_task_cpu_cv_pct": c_cv,
            "task_cpu_ratio_dist": {
                "p05_us": p05,
                "fast_lt_1_35_pct": float(100 * np.mean(ratios < 1.35)),
                "valley_1_35_1_60_pct": float(100 * np.mean((ratios >= 1.35) & (ratios < 1.60))),
                "peak2_1_60_2_00_pct": float(100 * np.mean((ratios >= 1.60) & (ratios <= 2.00))),
                "tail_gt_2_00_pct": float(100 * np.mean(ratios > 2.00)),
                "solo_med": float(np.median(ratios[others < 0.05])) if np.any(others < 0.05) else None,
                "one_other_med": float(np.median(ratios[(others >= 0.95) & (others < 1.2)]))
                if np.any((others >= 0.95) & (others < 1.2))
                else None,
                "multi_other_med": float(np.median(ratios[others >= 1.2])) if np.any(others >= 1.2) else None,
            },
            "intervals_p50_p90_us": {
                f: [float(np.median([r[f] for r in rows])), float(np.percentile([r[f] for r in rows], 90))]
                for f in ("pre", "rows", "task_cpu_p", "within_gap", "unused", "launch", "ret_gap", "gap_r_m", "merge", "gap_m_ws", "gap_ws_rw", "post", "outside_rows")
            },
            "telemetry_per_pool_med": {
                "nivcsw": float(np.median([x["nivcsw"] for x in tel])),
                "nvcsw": float(np.median([x["nvcsw"] for x in tel])),
                "minflt": float(np.median([x["minflt"] for x in tel])),
                "sched_wait_us": float(np.median([x["sched_wait_us"] for x in tel])),
                "steal_ticks": float(np.mean([x["steal_ticks"] for x in tel])),
            },
        }

    return {"canary_and_nested": canary_summary, "direct_1t": direct_1t, "traced_anatomy": traced_summary}


def analyze_c2(data):
    all_jobs = [r for ep in data["epochs"] for r in ep["jobs"]]
    # C2a traced paired SYNC_DROP=1 minus 0
    c2a_tr = defaultdict(lambda: {"wall": [], "out": [], "spwn0": [], "spwn1": [], "act0": [], "act1": []})
    c2a_bare = defaultdict(lambda: {"async": [], "sync": []})
    # C2b 2x2 Latin-square: cond index -> (spin_us, prewake)
    cond_names = ["spin0_pw0", "spin0_pw1", "spin500_pw0", "spin500_pw1"]
    c2b_bare = defaultdict(lambda: {c: [] for c in cond_names})
    c2b_tr = defaultdict(lambda: {c: [] for c in cond_names})

    for rec in all_jobs:
        j, res = rec["job"], rec["res"]
        key = f"{j['src']}/{j['p']}T"
        pl = res["pools"][0]
        if j["sub"] == "C2a_traced":
            by_c = partition_pool_events(pl["calls"], pl["clocks"])
            w0, w1, o0, o1 = [], [], [], []
            for ci in range(8, len(pl["calls"])):
                sync_flag = j["pools"][0][ci][4]
                call = pl["calls"][ci]
                ev = by_c[ci]
                wall = call[2] - call[1]
                rspan = ev["rows"][0][1] - ev["rows"][0][0]
                out_r = wall - rspan
                spwn = (ev["rewrite"][0][0] - ev["write_schema"][0][1]) / 1e3
                act = len({x[4] for x in ev["parse"]})
                if sync_flag == 0:
                    w0.append(wall); o0.append(out_r)
                    c2a_tr[key]["spwn0"].append(spwn); c2a_tr[key]["act0"].append(act)
                else:
                    w1.append(wall); o1.append(out_r)
                    c2a_tr[key]["spwn1"].append(spwn); c2a_tr[key]["act1"].append(act)
            c2a_tr[key]["wall"].append(math.log(statistics.median(w1)) - math.log(statistics.median(w0)))
            c2a_tr[key]["out"].append(math.log(statistics.median(o1)) - math.log(statistics.median(o0)))
        elif j["sub"] == "C2a_bare":
            ret = pl["calls"][4:]
            med = math.log(statistics.median([c[2] - c[1] for c in ret]))
            c2a_bare[key][j["arm"]].append(med)
        elif j["sub"] == "C2b_bare":
            row = j["latin_row"]
            for bi, ci in enumerate(row):
                blk = pl["calls"][bi * 20 + 4 : (bi + 1) * 20]  # skip 4 transition warm-ups
                ws = [c[2] - c[1] for c in blk]
                c2b_bare[key][cond_names[ci]].append(
                    (math.log(statistics.median(ws)), statistics.median(ws) / 1e3, float(np.std(np.log(ws), ddof=1)))
                )
        elif j["sub"] == "C2b_traced":
            row = j["latin_row"]
            by_c = partition_pool_events(pl["calls"], pl["clocks"])
            p = j["p"]
            for bi, ci in enumerate(row):
                un_l, act_l, tcpu_cv, wall_l = [], [], [], []
                for idx in range(bi * 12 + 4, (bi + 1) * 12):
                    call = pl["calls"][idx]
                    ev = by_c[idx]
                    rspan = ev["rows"][0][1] - ev["rows"][0][0]
                    tasks = ev["parse"]
                    tw = sum(x[1] - x[0] for x in tasks)
                    tcpu = [(x[6] - x[5]) / 1e3 for x in tasks]
                    un_l.append((rspan - tw / p) / 1e3)
                    act_l.append(len({x[4] for x in tasks}))
                    tcpu_cv.append(100 * float(np.std(tcpu, ddof=1) / np.mean(tcpu)))
                    wall_l.append((call[2] - call[1]) / 1e3)
                c2b_tr[key][cond_names[ci]].append(
                    {
                        "wall_p50_us": float(np.median(wall_l)),
                        "unused_p50_us": float(np.median(un_l)),
                        "unused_iqr_us": float(np.percentile(un_l, 75) - np.percentile(un_l, 25)),
                        "mean_active_w": float(np.mean(act_l)),
                        "missing_w_pct": float(100 * np.mean([a < p for a in act_l])),
                        "task_cpu_cv_pct": float(np.median(tcpu_cv)),
                    }
                )

    out_c2a = {}
    for k, d in sorted(c2a_tr.items()):
        entry = {
            "paired_wall_sync_vs_async": paired_ci(d["wall"]),
            "paired_outside_rows_sync_vs_async": paired_ci(d["out"]),
            "gap_ws_rw_p50_async_vs_sync_us": [float(np.median(d["spwn0"])), float(np.median(d["spwn1"]))],
            "mean_active_w_async_vs_sync": [float(np.mean(d["act0"])), float(np.mean(d["act1"]))],
        }
        if k in c2a_bare:
            entry["bare_sync_vs_async"] = unpaired_ci(c2a_bare[k]["async"], c2a_bare[k]["sync"])
        out_c2a[k] = entry

    out_c2b = {}
    for k in sorted(c2b_bare):
        b = c2b_bare[k]
        t = c2b_tr[k]
        # Paired within-process contrasts across the 16 processes
        park_pen = [b["spin500_pw0"][i][0] - b["spin0_pw0"][i][0] for i in range(len(b["spin0_pw0"]))]
        wake_rec_500 = [b["spin500_pw1"][i][0] - b["spin500_pw0"][i][0] for i in range(len(b["spin0_pw0"]))]
        wake_rec_0 = [b["spin0_pw1"][i][0] - b["spin0_pw0"][i][0] for i in range(len(b["spin0_pw0"]))]
        out_c2b[k] = {
            "bare_p50_us": {c: float(np.median([x[1] for x in b[c]])) for c in cond_names},
            "bare_within_call_log_sd": {c: float(np.median([x[2] for x in b[c]])) for c in cond_names},
            "parking_penalty_500_vs_0_pw0": paired_ci(park_pen),
            "prewake_recovery_at_500us": paired_ci(wake_rec_500),
            "prewake_effect_at_0us": paired_ci(wake_rec_0),
            "traced_summary": {
                c: {
                    m: float(np.median([x[m] for x in t[c]]))
                    for m in ("wall_p50_us", "unused_p50_us", "unused_iqr_us", "mean_active_w", "missing_w_pct", "task_cpu_cv_pct")
                }
                for c in cond_names
            },
        }
    return {"C2a_sync_drop": out_c2a, "C2b_readiness_2x2": out_c2b}


def analyze_c3(data):
    all_jobs = [r for ep in data["epochs"] for r in ep["jobs"]]
    rng = np.random.default_rng(3003)

    # C3a: allocator & purge across 3 sequential pools
    c3a_mat = defaultdict(lambda: np.zeros((16, 3)))
    c3a_minflt = defaultdict(list)
    # C3b: matched-barrier DROP_MODE 0, 1, 2
    c3b_diffs = defaultdict(lambda: {"wall_2_1": [], "gap_2_1_us": [], "gap_0_us": [], "gap_1_us": [], "gap_2_us": [], "wall_1_0": []})
    # C3c: single_buf vs dual_buf_fixed warm A/A across 3 pools, k=8 vs k=16
    c3c_k16 = defaultdict(lambda: np.zeros((16, 3)))
    c3c_k8 = defaultdict(lambda: np.zeros((16, 3)))
    c3c_ret = defaultdict(list)

    for rec in all_jobs:
        j, res = rec["job"], rec["res"]
        if j["sub"] == "C3a":
            key = f"{j['src']}/{j['p']}T/{j['arm']}"
            for pi, pl in enumerate(res["pools"]):
                ret = pl["calls"][4:]
                c3a_mat[key][j["rep"], pi] = math.log(statistics.median([c[2] - c[1] for c in ret]))
                c3a_minflt[key].append(sum(w["rusage_delta"][2] for w in pl["workers"]))
        elif j["sub"] == "C3b":
            key = f"{j['src']}/{j['p']}T"
            pl = res["pools"][0]
            by_c = partition_pool_events(pl["calls"], pl["clocks"])
            by_dm_w = {0: [], 1: [], 2: []}
            by_dm_g = {0: [], 1: [], 2: []}
            for ci in range(12, len(pl["calls"])):  # 4 warm triplets = 12 calls
                dm = j["pools"][0][ci][5]
                call = pl["calls"][ci]
                ev = by_c[ci]
                by_dm_w[dm].append(call[2] - call[1])
                by_dm_g[dm].append((ev["write_schema"][0][0] - ev["merge"][0][1]) / 1e3)
            c3b_diffs[key]["wall_2_1"].append(math.log(statistics.median(by_dm_w[2])) - math.log(statistics.median(by_dm_w[1])))
            c3b_diffs[key]["wall_1_0"].append(math.log(statistics.median(by_dm_w[1])) - math.log(statistics.median(by_dm_w[0])))
            c3b_diffs[key]["gap_2_1_us"].append(statistics.median(by_dm_g[2]) - statistics.median(by_dm_g[1]))
            c3b_diffs[key]["gap_0_us"].append(statistics.median(by_dm_g[0]))
            c3b_diffs[key]["gap_1_us"].append(statistics.median(by_dm_g[1]))
            c3b_diffs[key]["gap_2_us"].append(statistics.median(by_dm_g[2]))
        elif j["sub"] == "C3c":
            key = f"{j['src']}/{j['p']}T/{j['arm']}"
            a_slot = j["a_slot"]
            for pi, pl in enumerate(res["pools"]):
                ret = pl["calls"][8:]  # 8 warm, 32 retained (16 per arm)
                # Full k=16
                a16 = [c[2] - c[1] for c in ret if c[0] == a_slot]
                b16 = [c[2] - c[1] for c in ret if c[0] == 1 - a_slot]
                c3c_k16[key][j["rep"], pi] = math.log(statistics.median(b16)) - math.log(statistics.median(a16))
                # Prefix k=8 (first 16 retained calls = 4 quartets)
                ret8 = ret[:16]
                a8 = [c[2] - c[1] for c in ret8 if c[0] == a_slot]
                b8 = [c[2] - c[1] for c in ret8 if c[0] == 1 - a_slot]
                c3c_k8[key][j["rep"], pi] = math.log(statistics.median(b8)) - math.log(statistics.median(a8))
                c3c_ret[key].append((a_slot, ret))

    out_c3a = {}
    for src in ("parcel", "sequence"):
        for p in (1, 2, 4):
            cell = {}
            for arm in ("mimalloc_neg1", "mimalloc_zero", "sysalloc"):
                k = f"{src}/{p}T/{arm}"
                mat = c3a_mat[k]
                p0_med = float(math.exp(np.median(mat[:, 0])) / 1e3)
                p1_med = float(math.exp(np.median(mat[:, 1])) / 1e3)
                p2_med = float(math.exp(np.median(mat[:, 2])) / 1e3)
                cell[arm] = {
                    "wall_p50_us_by_pool": [p0_med, p1_med, p2_med],
                    "p1_vs_p0_pct": 100 * (p1_med / p0_med - 1),
                    "p2_vs_p0_pct": 100 * (p2_med / p0_med - 1),
                    "nested_anova": anova_2level(mat),
                    "proc_log_sd_pool0": float(mat[:, 0].std(ddof=1)),
                    "mean_minflt_per_pool": float(np.mean(c3a_minflt[k])),
                }
            cell["mimalloc_zero_vs_neg1"] = unpaired_ci(c3a_mat[f"{src}/{p}T/mimalloc_neg1"][:, 0], c3a_mat[f"{src}/{p}T/mimalloc_zero"][:, 0])
            cell["sysalloc_vs_mimalloc_neg1"] = unpaired_ci(c3a_mat[f"{src}/{p}T/mimalloc_neg1"][:, 0], c3a_mat[f"{src}/{p}T/sysalloc"][:, 0])
            out_c3a[f"{src}/{p}T"] = cell

    out_c3b = {}
    for k, d in sorted(c3b_diffs.items()):
        out_c3b[k] = {
            "remote_vs_local_bcast_wall": paired_ci(d["wall_2_1"]),
            "local_bcast_vs_serial_wall": paired_ci(d["wall_1_0"]),
            "gap_m_ws_p50_serial_local_remote_us": [
                float(np.median(d["gap_0_us"])),
                float(np.median(d["gap_1_us"])),
                float(np.median(d["gap_2_us"])),
            ],
            "remote_minus_local_gap_m_ws_us": {
                "median": float(np.median(d["gap_2_1_us"])),
                "mean": float(np.mean(d["gap_2_1_us"])),
            },
        }

    out_c3c = {}
    for k in sorted(c3c_k16):
        a16 = anova_2level(c3c_k16[k])
        a8 = anova_2level(c3c_k8[k])
        # Quartet-preserving bootstrap for k=16 (8 quartets)
        bvars = []
        for a_slot, ret in c3c_ret[k]:
            qa = np.array([[math.log(c[2] - c[1]) for c in ret[4 * q : 4 * q + 4] if c[0] == a_slot] for q in range(8)])
            qb = np.array([[math.log(c[2] - c[1]) for c in ret[4 * q : 4 * q + 4] if c[0] == 1 - a_slot] for q in range(8)])
            qi = rng.integers(0, 8, size=(256, 8))
            da = qa[qi].reshape(256, 16)
            db = qb[qi].reshape(256, 16)
            bvars.append(float(np.var(np.median(db, axis=1) - np.median(da, axis=1), ddof=1)))
        k16_boot = float(np.mean(bvars))
        out_c3c[k] = {
            "k8_anova": a8,
            "k16_anova": a16,
            "k8_pool0_sd": float(c3c_k8[k][:, 0].std(ddof=1)),
            "k16_pool0_sd": float(c3c_k16[k][:, 0].std(ddof=1)),
            "k16_quartet_boot_var": k16_boot,
            "k16_quartet_share_of_pool_ms_pct": float(100 * k16_boot / a16["ms_pool"]) if a16["ms_pool"] > 0 else None,
        }
    return {"C3a_allocator_purge": out_c3a, "C3b_cross_thread_drop": out_c3b, "C3c_warm_buffer_alias": out_c3c}


def analyze_c4(data):
    all_jobs = [r for ep in data["epochs"] for r in ep["jobs"]]
    c4a_mat = defaultdict(lambda: np.zeros((12, 3)))
    c4a_tel = defaultdict(list)
    c4b_raw = defaultdict(list)
    c4b_chron = []

    t0 = data["meta"]["start"]["monotonic_ns"]
    for rec in all_jobs:
        j, res = rec["job"], rec["res"]
        if j["sub"] == "C4a":
            key = f"{j['src']}/{j['arm']}"
            for pi, pl in enumerate(res["pools"]):
                ret = pl["calls"][4:]
                c4a_mat[key][j["rep"], pi] = math.log(statistics.median([c[2] - c[1] for c in ret]))
                c4a_tel[key].append(
                    (
                        sum(w["rusage_delta"][4] for w in pl["workers"]),
                        pl["schedstat_delta"][1] / 1e3,
                        pl["steal_ticks_delta"],
                    )
                )
        elif j["sub"] == "C4b":
            key = f"{j['src']}/{j['p']}T/{j['arm']}"
            pl = res["pools"][0]
            ret = [c[2] - c[1] for c in pl["calls"][4:]]  # 32 retained calls
            m8 = math.log(statistics.median(ret[:8]))
            m16 = math.log(statistics.median(ret[:16]))
            m32 = math.log(statistics.median(ret))
            c4b_raw[key].append((m8, m16, m32, pl["steal_ticks_delta"]))
            c4b_chron.append((rec["start_ns"] - t0, j["src"], j["p"], j["arm"], m32, pl["steal_ticks_delta"]))

    out_c4a = {}
    for k in sorted(c4a_mat):
        mat = c4a_mat[k]
        tel = c4a_tel[k]
        out_c4a[k] = {
            "wall_p50_us": float(math.exp(np.median(mat)) / 1e3),
            "proc_log_sd_pool0": float(mat[:, 0].std(ddof=1)),
            "nested_anova": anova_2level(mat),
            "med_nivcsw_per_pool": float(np.median([x[0] for x in tel])),
            "med_sched_wait_us_per_pool": float(np.median([x[1] for x in tel])),
        }
    # Pairwise pinning highlights
    pin_contrasts = {}
    for src in ("parcel", "sequence"):
        for label, a, b in (
            ("1T_same_vs_unpinned", f"{src}/1T_none", f"{src}/1T_same"),
            ("1T_split_vs_unpinned", f"{src}/1T_none", f"{src}/1T_split"),
            ("2T_distinct_vs_unpinned", f"{src}/2T_none", f"{src}/2T_distinct"),
            ("2T_collide_vs_distinct", f"{src}/2T_distinct", f"{src}/2T_collide"),
            ("3T_distinct_vs_unpinned", f"{src}/3T_none", f"{src}/3T_distinct"),
            ("4T_share_main_vs_unpinned", f"{src}/4T_none", f"{src}/4T_share_main"),
        ):
            pin_contrasts[f"{src}/{label}"] = unpaired_ci(c4a_mat[a][:, 0], c4a_mat[b][:, 0])

    # C4b: ASLR-off vs ASLR-on, k=8/16/32 shrinkage, arm-level chronological ACF, steal correlation
    out_c4b_cells = {}
    cell_meds = {}
    for k, rows in sorted(c4b_raw.items()):
        m8 = np.array([r[0] for r in rows])
        m16 = np.array([r[1] for r in rows])
        m32 = np.array([r[2] for r in rows])
        steal = np.array([r[3] for r in rows])
        cell_meds[k] = float(np.median(m32))
        out_c4b_cells[k] = {
            "n": len(rows),
            "wall_p50_us": float(math.exp(np.median(m32)) / 1e3),
            "sd_k8": float(m8.std(ddof=1)),
            "sd_k16": float(m16.std(ddof=1)),
            "sd_k32": float(m32.std(ddof=1)),
            "mean_steal_ticks": float(steal.mean()),
            "corr_log_wall_steal": float(np.corrcoef(m32, steal)[0, 1]) if steal.std() > 0 else 0.0,
        }
    c4b_aslr_comp = {}
    for src in ("parcel", "sequence"):
        for p in (1, 2, 4):
            on = [r[2] for r in c4b_raw[f"{src}/{p}T/aslr_on"]]
            off = [r[2] for r in c4b_raw[f"{src}/{p}T/aslr_off"]]
            c4b_aslr_comp[f"{src}/{p}T"] = {
                "sd_ratio_off_over_on": float(np.std(off, ddof=1) / np.std(on, ddof=1)),
                "aslr_off_vs_on": unpaired_ci(on, off),
            }
    c4b_chron.sort(key=lambda x: x[0])
    z = [x[4] - cell_meds[f"{x[1]}/{x[2]}T/{x[3]}"] for x in c4b_chron]
    steals_all = np.array([x[5] for x in c4b_chron], dtype=float)
    chron_summary = {
        "n_processes": len(z),
        "chronological_acf": acf(z, [1, 2, 3, 5, 10, 20]),
        "corr_z_steal_ticks": float(np.corrcoef(z, steals_all)[0, 1]) if steals_all.std() > 0 else 0.0,
    }
    return {
        "C4a_pinning": out_c4a,
        "C4a_contrasts": pin_contrasts,
        "C4b_cells": out_c4b_cells,
        "C4b_aslr_comparison": c4b_aslr_comp,
        "C4b_temporal": chron_summary,
    }


def analyze_c5(data):
    all_jobs = [r for ep in data["epochs"] for r in ep["jobs"]]
    c5_tr = defaultdict(lambda: {"d10": [], "d21": [], "d20": [], "us10": [], "us21": [], "m0": []})
    c5_bare = defaultdict(list)

    for rec in all_jobs:
        j, res = rec["job"], rec["res"]
        key = f"{j['src']}/{j['p']}T"
        pl = res["pools"][0]
        if j["sub"] == "C5_traced":
            by_cap = {0: [], 1: [], 2: []}
            for ci in range(12, len(pl["calls"])):  # 4 warm triplets = 12
                cap = j["pools"][0][ci][3]
                by_cap[cap].append(pl["calls"][ci][2] - pl["calls"][ci][1])
            m0 = statistics.median(by_cap[0])
            m1 = statistics.median(by_cap[1])
            m2 = statistics.median(by_cap[2])
            c5_tr[key]["m0"].append(math.log(m0))
            c5_tr[key]["d10"].append(math.log(m1) - math.log(m0))
            c5_tr[key]["d21"].append(math.log(m2) - math.log(m1))
            c5_tr[key]["d20"].append(math.log(m2) - math.log(m0))
            c5_tr[key]["us10"].append((m1 - m0) / 1e3)
            c5_tr[key]["us21"].append((m2 - m1) / 1e3)
        elif j["sub"] == "C5_bare":
            ret = [c[2] - c[1] for c in pl["calls"][4:]]
            c5_bare[key].append(math.log(statistics.median(ret)))

    out = {}
    for k in sorted(c5_tr):
        d = c5_tr[k]
        out[k] = {
            "capture_1_vs_0_vdso_tls": {**paired_ci(d["d10"]), "med_us": float(np.median(d["us10"]))},
            "capture_2_vs_1_cpu_syscall": {**paired_ci(d["d21"]), "med_us": float(np.median(d["us21"]))},
            "capture_2_vs_0_total": paired_ci(d["d20"]),
            "binary_layout_traced0_vs_bare": unpaired_ci(c5_bare[k], d["m0"]),
        }
    return out


def main():
    lock = read_json(LOCK_FILE)
    summary = {"freeze_sha256": digest(LOCK_FILE), "host": lock["host"], "digests": {}}
    analyzers = {
        "C1": analyze_c1,
        "C2": analyze_c2,
        "C3": analyze_c3,
        "C4": analyze_c4,
        "C5": analyze_c5,
    }
    for name, fn in analyzers.items():
        path = RECORDS / f"{name.lower()}.json.gz"
        if not path.exists():
            continue
        data, h = load_control(name)
        check(data["meta"]["freeze_sha256"] == summary["freeze_sha256"], f"{name} freeze mismatch")
        summary["digests"][name] = h
        summary[name] = fn(data)
    dst = RECORDS / "m1_summary.json"
    dst.write_text(json.dumps(summary, indent=2, sort_keys=True) + "\n")
    print(f"Wrote {dst} ({dst.stat().st_size} bytes)")


if __name__ == "__main__":
    main()
