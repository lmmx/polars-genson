#!/usr/bin/env python3
"""Peer 3: Run quiet-CPU memory/TLB/MLP/fault/purge probes and derive pure physical constants.

ZERO genson-core code or workload data enters this script!
Outputs:
  - research/v2_2/probes/mem_alloc_probe.json
  - research/v2_2/probes/purge_sweep_off.json
  - research/v2_2/probes/purge_sweep_default.json
  - research/v2_2/probes/mem_alloc_summary.json
  - research/v2_2/probes/mem_alloc_summary.tsv
"""

from __future__ import annotations

import json
import math
import os
import statistics
import subprocess
from pathlib import Path
from typing import Any

REPO_ROOT = Path(__file__).resolve().parents[2]
PROBES_DIR = REPO_ROOT / "research" / "v2_2" / "probes"
BIN_DIST = Path("/tmp/genson-cfar-target-dist/release/distillate")


def mva(n: float, l0: float, s: float) -> float:
    """Exact closed-queue MVA matching research/projectors/src/calibrate.rs."""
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


def fit_l3_mva(points: list[tuple[float, float]]) -> tuple[float, float, float]:
    """Grid-search closed-queue MVA (l0_ns, s_ns) to measured (customers_n, latency_ns)."""
    # points: e.g. [(1.0, ns_1t), (2.0, ns_2t), (4.0, ns_4t)]
    l1_ns = points[0][1]
    best = (l1_ns, 0.2, 1e18)
    for s_i in range(1, 300):
        s = s_i * 0.05
        l0 = max(1.0, l1_ns - s)
        err = sum((mva(n, l0, s) - y) ** 2 for n, y in points)
        if err < best[2]:
            best = (l0, s, err)
    return (round(best[0], 3), round(best[1], 4), round(math.sqrt(best[2] / len(points)), 3))


def main() -> None:
    PROBES_DIR.mkdir(parents=True, exist_ok=True)
    mem_p = PROBES_DIR / "mem_alloc_probe.json"
    purge_off_p = PROBES_DIR / "purge_sweep_off.json"
    purge_def_p = PROBES_DIR / "purge_sweep_default.json"

    env_off = {**os.environ, "MIMALLOC_PURGE_DELAY": "-1"}
    # Match shipped cost_bench (mimalloc v2.2.4 default purge_delay=10 ms; distillate links v3 default=1000 ms)
    env_def = {**os.environ, "MIMALLOC_PURGE_DELAY": "10"}

    import sys
    purge_only = "--purge-only" in sys.argv
    # 1. Run quiet-CPU memory/TLB/MLP/fault/Rayon probe (unless --purge-only & file exists)
    if not (purge_only and mem_p.exists()):
        subprocess.check_call([str(BIN_DIST), "mem-alloc-probe", str(mem_p)], env=env_off)
    # 2. Run MiMalloc purge sweep under purge=off and purge=default
    subprocess.check_call([str(BIN_DIST), "purge-sweep-probe", str(purge_off_p)], env=env_off)
    subprocess.check_call([str(BIN_DIST), "purge-sweep-probe", str(purge_def_p)], env=env_def)

    mem = json.loads(mem_p.read_text(encoding="utf-8"))
    poff = json.loads(purge_off_p.read_text(encoding="utf-8"))
    pdef = json.loads(purge_def_p.read_text(encoding="utf-8"))
    ghz = float(mem["eff_ghz"])

    # Index chase by (mode, kb, cores)
    ch = {(r["mode"], r["kb"], r["cores"]): r for r in mem["chase"]}

    def med_cyc(mode: str, kbs: list[int], cores: int) -> float:
        vals = [ch[(mode, kb, cores)]["cycles"] for kb in kbs if (mode, kb, cores) in ch]
        return round(statistics.median(vals), 2) if vals else 0.0

    def med_ns(mode: str, kbs: list[int], cores: int) -> float:
        vals = [ch[(mode, kb, cores)]["ns"] for kb in kbs if (mode, kb, cores) in ch]
        return round(statistics.median(vals), 3) if vals else 0.0

    l1_cyc = med_cyc("thp_2m", [16, 32], 1)
    l2_cyc_1t = med_cyc("thp_2m", [64, 128, 256], 1)
    l2_cyc_2t = med_cyc("thp_2m", [64, 128, 256], 2)
    l2_cyc_4t = med_cyc("thp_2m", [64, 128, 256], 4)
    l2_smt_256k_ratio_4t = round(ch[("thp_2m", 256, 4)]["ns"] / max(ch[("thp_2m", 256, 1)]["ns"], 1e-6), 4)
    # True effective L3 plateau is 2-8 MiB (spills to DRAM between 8 MiB and 16 MiB on this VM!)
    l3_cyc_1t = med_cyc("thp_2m", [2048, 4096], 1)
    l3_cyc_2t = med_cyc("thp_2m", [2048, 4096], 2)
    l3_cyc_4t = med_cyc("thp_2m", [2048, 4096], 4)
    l3_8m_1t = ch[("thp_2m", 8192, 1)]["cycles"]
    l3_8m_2t = ch[("thp_2m", 8192, 2)]["cycles"]
    l3_8m_4t = ch[("thp_2m", 8192, 4)]["cycles"]
    dram_cyc_1t = med_cyc("thp_2m", [32768, 65536, 98304], 1)
    dram_cyc_2t = med_cyc("thp_2m", [32768, 65536, 98304], 2)
    dram_cyc_4t = med_cyc("thp_2m", [32768, 65536, 98304], 4)

    # STLB + KVM EPT page-walk overhead: page_4k minus thp_2m at 32-64 MiB (clean DRAM comparison!)
    ept_deltas = []
    for kb in (32768, 65536):
        if ("page_4k", kb, 1) in ch and ("thp_2m", kb, 1) in ch:
            ept_deltas.append(ch[("page_4k", kb, 1)]["cycles"] - ch[("thp_2m", kb, 1)]["cycles"])
    stlb_ept_cyc_1t = round(statistics.median(ept_deltas), 2) if ept_deltas else 0.0

    # Fit L3 MVA queue to THP 4 MiB multi-core curve
    l3_ns_pts = [(float(c), med_ns("thp_2m", [4096], c)) for c in (1, 2, 4)]
    mva_l0, mva_s, mva_rmse = fit_l3_mva(l3_ns_pts)

    # MLP effective concurrency & BW saturation from mlp_bw
    mlp_by = {(r["level"], r["cores"], r["chains"]): r for r in mem["mlp_bw"]}
    mlp_summary = {}
    for lvl in ("L2_128K", "L3_8M_THP", "DRAM_96M_THP"):
        lvl_out = {}
        for cores in (1, 2, 4):
            lat1 = mlp_by[(lvl, cores, 1)]["ns_per_hop"]
            lat10 = mlp_by[(lvl, cores, 10)]["ns_per_hop"]
            eff_mlp = round(lat1 / max(lat10, 1e-6), 3)
            bw_agg = mlp_by[(lvl, cores, 10)]["gb_s_agg"]
            lvl_out[f"{cores}t"] = {
                "lat_1chain_ns": round(lat1, 3),
                "lat_10chain_ns_per_hop": round(lat10, 3),
                "effective_mlp_at_10": eff_mlp,
                "agg_bw_gb_s": round(bw_agg, 3),
            }
        mlp_summary[lvl] = lvl_out

    # Faults summary
    flt_by = {(r["mode"], r["threads"]): r for r in mem["faults"]}
    fault_summary = {
        f"{m}_{t}t": {
            "wall_us_per_flt": flt_by[(m, t)]["wall_us_per_flt"],
            "wall_us_per_mb": flt_by[(m, t)]["wall_us_per_mb"],
            "minflt": flt_by[(m, t)]["minflt"],
        }
        for m in ("page_4k", "thp_2m")
        for t in (1, 2, 4)
    }

    # Purge delta by size_class x threads
    off_map = {(r["size_class"], r["threads"]): r for r in poff["cases"]}
    def_map = {(r["size_class"], r["threads"]): r for r in pdef["cases"]}
    size_classes = list(dict.fromkeys(r["size_class"] for r in poff["cases"]))
    purge_deltas = []
    for sz in size_classes:
        for th in (1, 2, 4):
            ro = off_map[(sz, th)]
            rd = def_map[(sz, th)]
            d_wall_ms = rd["wall_ms"] - ro["wall_ms"]
            d_sys_ms = rd["sys_ms"] - ro["sys_ms"]
            d_us_mb = d_wall_ms * 1e3 / max(ro["churn_mb"], 1.0)
            purge_deltas.append({
                "size_class": sz,
                "alloc_bytes": ro["alloc_bytes"],
                "cross_thread": ro.get("cross_thread", False),
                "threads": th,
                "churn_mb": ro["churn_mb"],
                "wall_off_ms": ro["wall_ms"],
                "wall_def_ms": rd["wall_ms"],
                "delta_wall_ms": round(d_wall_ms, 3),
                "delta_sys_ms": round(d_sys_ms, 3),
                "delta_minflt": round(rd["minflt"] - ro["minflt"], 1),
                "purge_delta_us_per_mb": round(d_us_mb, 2),
                "off_us_per_mb": ro["wall_us_per_mb"],
            })

    # Rayon barrier floor summary
    ray_by = {(r["threads"], r["chunks"]): r["barrier_us"] for r in mem["rayon_floor"]}
    rayon_summary = {
        f"{th}t": {
            "chunks_1_us": ray_by[(th, 1)],
            "chunks_4_us": ray_by[(th, 4)],
            "chunks_16_us": ray_by[(th, 16)],
            "chunks_32_us": ray_by[(th, 32)],
        }
        for th in (1, 2, 4)
    }

    summary: dict[str, Any] = {
        "eff_ghz": ghz,
        "cache_hierarchy_thp": {
            "l1_cyc": l1_cyc,
            "l2_cyc_1t": l2_cyc_1t,
            "l2_cyc_2t": l2_cyc_2t,
            "l2_cyc_4t": l2_cyc_4t,
            "l2_smt_256k_ratio_4t": l2_smt_256k_ratio_4t,
            "effective_l3_capacity_mb": 10.0,
            "l3_cyc_1t": l3_cyc_1t,
            "l3_cyc_2t": l3_cyc_2t,
            "l3_cyc_4t": l3_cyc_4t,
            "l3_8m_cyc_1t_2t_4t": [l3_8m_1t, l3_8m_2t, l3_8m_4t],
            "dram_cyc_1t": dram_cyc_1t,
            "dram_cyc_2t": dram_cyc_2t,
            "dram_cyc_4t": dram_cyc_4t,
            "stlb_ept_walk_cyc_1t": stlb_ept_cyc_1t,
            "l3_mva_l0_ns": mva_l0,
            "l3_mva_s_ns": mva_s,
            "l3_mva_rmse_ns": mva_rmse,
        },
        "mlp_bw": mlp_summary,
        "faults": fault_summary,
        "purge_deltas": purge_deltas,
        "rayon_floor": rayon_summary,
    }
    (PROBES_DIR / "mem_alloc_summary.json").write_text(json.dumps(summary, indent=2) + "\n", encoding="utf-8")

    # Readable TSV summary of key curves
    lines = ["section\tkey\t1T\t2T\t4T"]
    lines.append(f"thp_chase_cyc\tL1_16-32K\t{l1_cyc}\t{med_cyc('thp_2m',[16,32],2)}\t{med_cyc('thp_2m',[16,32],4)}")
    lines.append(f"thp_chase_cyc\tL2_64-256K\t{l2_cyc_1t}\t{l2_cyc_2t}\t{l2_cyc_4t}")
    lines.append(f"thp_chase_cyc\tL3_2-4M\t{l3_cyc_1t}\t{l3_cyc_2t}\t{l3_cyc_4t}")
    lines.append(f"thp_chase_cyc\tL3_8M_spill\t{l3_8m_1t}\t{l3_8m_2t}\t{l3_8m_4t}")
    lines.append(f"thp_chase_cyc\tDRAM_32-96M\t{dram_cyc_1t}\t{dram_cyc_2t}\t{dram_cyc_4t}")
    lines.append(f"ept_walk_cyc\t4K_minus_THP_32-64M\t{stlb_ept_cyc_1t}\t-\t-")
    for lvl in ("L2_128K", "L3_8M_THP", "DRAM_96M_THP"):
        lines.append(
            f"mlp_eff_10\t{lvl}\t{mlp_summary[lvl]['1t']['effective_mlp_at_10']}\t"
            f"{mlp_summary[lvl]['2t']['effective_mlp_at_10']}\t{mlp_summary[lvl]['4t']['effective_mlp_at_10']}"
        )
        lines.append(
            f"agg_bw_GBs\t{lvl}\t{mlp_summary[lvl]['1t']['agg_bw_gb_s']}\t"
            f"{mlp_summary[lvl]['2t']['agg_bw_gb_s']}\t{mlp_summary[lvl]['4t']['agg_bw_gb_s']}"
        )
    for m in ("page_4k", "thp_2m"):
        lines.append(
            f"fault_us_per_flt\t{m}\t{fault_summary[m+'_1t']['wall_us_per_flt']}\t"
            f"{fault_summary[m+'_2t']['wall_us_per_flt']}\t{fault_summary[m+'_4t']['wall_us_per_flt']}"
        )
        lines.append(
            f"fault_us_per_mb\t{m}\t{fault_summary[m+'_1t']['wall_us_per_mb']}\t"
            f"{fault_summary[m+'_2t']['wall_us_per_mb']}\t{fault_summary[m+'_4t']['wall_us_per_mb']}"
        )
    for sz in size_classes:
        ds = {r["threads"]: r["purge_delta_us_per_mb"] for r in purge_deltas if r["size_class"] == sz}
        lines.append(f"purge_delta_us_MB\t{sz}\t{ds[1]}\t{ds[2]}\t{ds[4]}")
    (PROBES_DIR / "mem_alloc_summary.tsv").write_text("\n".join(lines) + "\n", encoding="utf-8")
    print("\n".join(lines))


if __name__ == "__main__":
    main()
