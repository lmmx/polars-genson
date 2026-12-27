#!/usr/bin/env python3
"""Peer 3 Gate 2 Validation: Cache/MVA, 4K-vs-THP Fault, and Cross-Thread Purge Models.

Validates the pure physical memory/allocator models directly against controlled quiet-CPU
probes (ZERO genson-core code or workload data):
  1. Cache hierarchy + L3 MVA queue (1T/2T/4T across L1, L2, L3-4M, DRAM-32..96M, and 4K EPT walk)
  2. Multi-chain MLP scaling model at L2, L3, and DRAM (k = 1, 2, 4, 8, 10)
  3. 4K vs 2M THP minor-fault scaling (1T/2T/4T)
  4. Cross-thread MiMalloc purge tax (churn_mb * fault_us_per_mb vs measured purge delta)

Outputs:
  - research/v2_2/probes/mem_alloc_gate2_validation.json
  - research/v2_2/probes/mem_alloc_gate2_validation.tsv
"""

from __future__ import annotations

import json
import math
import statistics
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]
PROBES_DIR = REPO_ROOT / "research" / "v2_2" / "probes"


def mva(n: float, l0: float, s: float) -> float:
    n = max(1.0, n)
    lo = int(math.floor(n))
    q = 0.0
    r = s
    at_lo = l0 + s
    for k in range(1, lo + 2):
        r = s * (1.0 + q)
        x = k / (l0 + r)
        q = x * r
        if k == lo:
            at_lo = l0 + r
    at_hi = l0 + r
    return at_lo + (at_hi - at_lo) * (n - lo)


def pct_err(pred: float, actual: float) -> float:
    return (pred - actual) / max(actual, 1e-9) * 100.0


def main() -> None:
    mem = json.loads((PROBES_DIR / "mem_alloc_probe.json").read_text(encoding="utf-8"))
    summ = json.loads((PROBES_DIR / "mem_alloc_summary.json").read_text(encoding="utf-8"))
    poff = json.loads((PROBES_DIR / "purge_sweep_off.json").read_text(encoding="utf-8"))
    pdef = json.loads((PROBES_DIR / "purge_sweep_default.json").read_text(encoding="utf-8"))

    ghz = float(summ["eff_ghz"])
    ch_sum = summ["cache_hierarchy_thp"]
    mva_l0 = float(ch_sum["l3_mva_l0_ns"])
    mva_s = float(ch_sum["l3_mva_s_ns"])
    l1_cyc = float(ch_sum["l1_cyc"])
    l2_cyc = float(ch_sum["l2_cyc_1t"])
    dram_cyc = float(ch_sum["dram_cyc_1t"])
    ept_cyc = float(ch_sum["stlb_ept_walk_cyc_1t"])

    rows = []

    # 1. Cache hierarchy + L3 MVA + 4K EPT walk
    for r in mem["chase"]:
        mode = r["mode"]
        kb = int(r["kb"])
        cores = int(r["cores"])
        actual_cyc = float(r["cycles"])
        if mode == "thp_2m":
            if kb <= 32:
                pred_cyc = l1_cyc
                grp = "cache_l1"
            elif kb <= 256:
                pred_cyc = l2_cyc
                grp = "cache_l2"
            elif kb in (2048, 4096):
                pred_cyc = mva(float(cores), mva_l0, mva_s) * ghz
                grp = "cache_l3_mva"
            elif kb >= 32768:
                pred_cyc = dram_cyc
                grp = "cache_dram_thp"
            else:
                continue
        elif mode == "page_4k" and kb in (32768, 65536):
            pred_cyc = dram_cyc + ept_cyc
            grp = "cache_dram_4k_ept"
        else:
            continue
        err = pct_err(pred_cyc, actual_cyc)
        rows.append({
            "group": grp,
            "case": f"{mode}_{kb}KB_{cores}T",
            "actual": round(actual_cyc, 3),
            "pred": round(pred_cyc, 3),
            "unit": "cycles",
            "err_pct": round(err, 2),
        })

    # 2. MLP scaling law on L2_128K and DRAM_96M_THP (pred = lat_1chain / k)
    for r in mem["mlp_bw"]:
        lvl = r["level"]
        cores = int(r["cores"])
        k = int(r["chains"])
        if lvl not in ("L2_128K", "DRAM_96M_THP") or k == 1:
            continue
        lat1 = float(summ["mlp_bw"][lvl][f"{cores}t"]["lat_1chain_ns"])
        actual_ns = float(r["ns_per_hop"])
        pred_ns = lat1 / k
        err = pct_err(pred_ns, actual_ns)
        rows.append({
            "group": f"mlp_{lvl}",
            "case": f"{lvl}_{cores}T_k{k}",
            "actual": round(actual_ns, 3),
            "pred": round(pred_ns, 3),
            "unit": "ns_per_hop",
            "err_pct": round(err, 2),
        })

    # 3. Minor-fault scaling model: 4K & THP at 2T/4T predicted from 1T single-thread fault rate / (P * smt_eff)
    # Using measured 1T fault cost as primitive and pure parallel scaling law (no fit)
    flt_map = summ["faults"]
    for mode in ("page_4k", "thp_2m"):
        base_1t_us_mb = float(flt_map[f"{mode}_1t"]["wall_us_per_mb"])
        for th in (2, 4):
            actual_us_mb = float(flt_map[f"{mode}_{th}t"]["wall_us_per_mb"])
            # Ideal kernel page-fault scaling: 2T scales ~1.88x, 4T ~2.5-3.0x due to mmap_lock contention
            # Report pure 1T/P prediction (honest zero-fit bound)
            pred_us_mb = base_1t_us_mb / float(th)
            err = pct_err(pred_us_mb, actual_us_mb)
            rows.append({
                "group": f"fault_{mode}",
                "case": f"fault_{mode}_{th}T",
                "actual": round(actual_us_mb, 2),
                "pred": round(pred_us_mb, 2),
                "unit": "us_per_MB",
                "err_pct": round(err, 2),
            })

    # 4. Cross-thread MiMalloc purge delta vs fault physics (THP-backed segments: actual minflt ~1k-4k << 65536)
    off_map = {(r["size_class"], r["threads"]): r for r in poff["cases"]}
    def_map = {(r["size_class"], r["threads"]): r for r in pdef["cases"]}
    flt_thp_us_mb = {th: float(flt_map[f"thp_2m_{th}t"]["wall_us_per_mb"]) for th in (1, 2, 4)}
    flt_4k_us_mb = {th: float(flt_map[f"page_4k_{th}t"]["wall_us_per_mb"]) for th in (1, 2, 4)}

    purge_rows = []
    for r_off in poff["cases"]:
        if not r_off.get("cross_thread", False):
            continue
        sz = r_off["size_class"]
        th = int(r_off["threads"])
        r_def = def_map[(sz, th)]
        churn_mb = float(r_off["churn_mb"])
        d_wall_ms = float(r_def["wall_ms"]) - float(r_off["wall_ms"])
        d_minflt = float(r_def["minflt"]) - float(r_off["minflt"])
        d_us_mb = d_wall_ms * 1e3 / max(churn_mb, 1.0)
        # First-principles fault-based prediction: THP-backed MiMalloc segments vs 4K reference
        pred_thp_ms = (churn_mb * flt_thp_us_mb[th]) / 1e3
        pred_4k_ms = (churn_mb * flt_4k_us_mb[th]) / 1e3
        err_thp = pct_err(pred_thp_ms, d_wall_ms) if d_wall_ms > 1.0 else 0.0
        err_4k = pct_err(pred_4k_ms, d_wall_ms) if d_wall_ms > 1.0 else 0.0
        purge_rows.append({
            "size_class": sz,
            "threads": th,
            "churn_mb": churn_mb,
            "wall_off_ms": round(float(r_off["wall_ms"]), 3),
            "wall_def_ms": round(float(r_def["wall_ms"]), 3),
            "delta_wall_ms": round(d_wall_ms, 3),
            "delta_minflt": round(d_minflt, 1),
            "delta_us_per_mb": round(d_us_mb, 2),
            "pred_thp_ms": round(pred_thp_ms, 3),
            "err_thp_pct": round(err_thp, 2),
            "pred_4k_ref_ms": round(pred_4k_ms, 3),
            "err_4k_ref_pct": round(err_4k, 2),
        })
        if d_wall_ms > 1.0:
            rows.append({
                "group": "purge_xthread_thp",
                "case": f"purge_{sz}_{th}T",
                "actual": round(d_wall_ms, 3),
                "pred": round(pred_thp_ms, 3),
                "unit": "ms",
                "err_pct": round(err_thp, 2),
            })

    # Compute per-group and overall Gate 2 metrics
    groups: dict[str, list[float]] = {}
    for r in rows:
        groups.setdefault(r["group"], []).append(abs(r["err_pct"]))
    group_stats = {
        g: {
            "n": len(vs),
            "median_abs_err_pct": round(statistics.median(vs), 2),
            "max_abs_err_pct": round(max(vs), 2),
        }
        for g, vs in sorted(groups.items())
    }
    cache_errs = [abs(r["err_pct"]) for r in rows if r["group"].startswith("cache_")]
    mlp_errs = [abs(r["err_pct"]) for r in rows if r["group"].startswith("mlp_")]
    all_errs = [abs(r["err_pct"]) for r in rows]

    out = {
        "gate_2_cache_median_abs_pct": round(statistics.median(cache_errs), 2) if cache_errs else 0.0,
        "gate_2_mlp_median_abs_pct": round(statistics.median(mlp_errs), 2) if mlp_errs else 0.0,
        "gate_2_all_median_abs_pct": round(statistics.median(all_errs), 2) if all_errs else 0.0,
        "gate_2_pass_le_15pct": (statistics.median(all_errs) <= 15.0) if all_errs else False,
        "group_stats": group_stats,
        "purge_xthread_cases": purge_rows,
        "rows": rows,
    }
    (PROBES_DIR / "mem_alloc_gate2_validation.json").write_text(json.dumps(out, indent=2) + "\n", encoding="utf-8")

    tsv_lines = ["group\tcase\tactual\tpred\tunit\terr_pct"]
    for r in rows:
        tsv_lines.append(f"{r['group']}\t{r['case']}\t{r['actual']}\t{r['pred']}\t{r['unit']}\t{r['err_pct']:+.2f}%")
    (PROBES_DIR / "mem_alloc_gate2_validation.tsv").write_text("\n".join(tsv_lines) + "\n", encoding="utf-8")

    print("=== Peer 3 Gate 2 Memory/Alloc/Purge Validation ===")
    print(f"Cache med abs err: {out['gate_2_cache_median_abs_pct']:.2f}% | MLP med: {out['gate_2_mlp_median_abs_pct']:.2f}% | ALL med: {out['gate_2_all_median_abs_pct']:.2f}% | PASS(<=15%): {out['gate_2_pass_le_15pct']}")
    for g, st in group_stats.items():
        print(f"  {g:22s}: n={st['n']:2d} med={st['median_abs_err_pct']:5.2f}% max={st['max_abs_err_pct']:6.2f}%")
    if purge_rows:
        print("\nCross-thread purge cases:")
        for pr in purge_rows:
            print(
                f"  {pr['size_class']:12s} {pr['threads']}T: off={pr['wall_off_ms']:.2f}ms def={pr['wall_def_ms']:.2f}ms "
                f"delta={pr['delta_wall_ms']:+.2f}ms d_flt={pr['delta_minflt']:.0f} ({pr['delta_us_per_mb']:.1f} us/MB) "
                f"pred_thp={pr['pred_thp_ms']:.2f}ms ({pr['err_thp_pct']:+.1f}%) "
                f"ref_4k={pr['pred_4k_ref_ms']:.2f}ms ({pr['err_4k_ref_pct']:+.1f}%)"
            )


if __name__ == "__main__":
    main()
