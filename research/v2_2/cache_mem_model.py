#!/usr/bin/env python3
"""Peer 3: Physical Cache, Memory, EPT/Page-Mode, Front-End, and MiMalloc Purge Model.

Reads ALL physical constants directly from controlled quiet-CPU probe artifacts:
  - research/v2_2/probes/mem_alloc_summary.json
  - research/v2_2/probes/fe_block_probe.json
  - research/v2_2/probes/core_branch_projector_validation_v2.json
  - research/interface/frozen_physics.json (ONLY for kernel-measured MLP=3.38 reference)

Implements:
  - Closed-queue MVA for shared L3 contention (1T/2T/4T)
  - 10 MiB effective L3 capacity spill curve into DRAM
  - Explicit 2 MiB THP (f_4k=0) vs 4 KiB + KVM EPT walk (f_4k=1, +39.51 cyc)
  - Haswell 4-wide front-end laws derived from fe_block_probe.json (NO 4.5 clamping):
      * dsb_plateau:  max(uops / 4.0, taken * c_taken_dsb)
      * dsb_additive: uops / 4.0 + taken * b_taken_4w
  - Three explicit execution/memory overlap laws (compared honestly on calibration):
      * roofline:    max(t_core + t_branch, t_mem)
      * additive:    t_core + t_branch + t_mem
      * rob_partial: max(t_core + t_branch, t_l2) + t_l3_dram
  - MiMalloc cross-thread purge tax using measured purge_sweep delta (1T/2T/4T)
    for mimalloc v2.2.4 default purge_delay=10 ms.
"""

from __future__ import annotations

import json
import math
import statistics
from pathlib import Path
from typing import Any

REPO_ROOT = Path(__file__).resolve().parents[2]
PROBES_DIR = REPO_ROOT / "research" / "v2_2" / "probes"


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


def load_physics(probes_dir: Path = PROBES_DIR) -> dict[str, Any]:
    mem = json.loads((probes_dir / "mem_alloc_summary.json").read_text(encoding="utf-8"))
    fe = json.loads((probes_dir / "fe_block_probe.json").read_text(encoding="utf-8"))
    cb = json.loads((probes_dir / "core_branch_projector_validation_v2.json").read_text(encoding="utf-8"))
    # Kernel-measured L1-miss MLP from distillate kernel latency trace (v2.1.0-cfar artifact, read-only)
    v21_fp = json.loads((REPO_ROOT / "research" / "interface" / "frozen_physics.json").read_text(encoding="utf-8"))
    mlp_kernel = float(v21_fp["constants"]["mlp_kernel"]["value"])
    smt_2t = float(v21_fp["constants"]["smt_eff_2t"]["value"])
    smt_4t = float(v21_fp["constants"]["smt_eff_4t"]["value"])
    alloc_ns_1t = float(v21_fp["constants"]["alloc_ns_1t"]["value"])
    alloc_ns_4t = float(v21_fp["constants"]["alloc_ns_4t"]["value"])

    ch = mem["cache_hierarchy_thp"]
    ghz = float(mem["eff_ghz"])

    # Derive Haswell 4-wide DSB front-end constants directly from fe_block_probe points (no 4.5 clamp!)
    dsb_pts = [p for p in fe["points"] if p["regime"] == "dsb"]
    c_taken_dsb = statistics.median(p["cyc_per_taken"] for p in dsb_pts if p["nops"] in (3, 4, 6))
    b_taken_4w = max(
        0.0,
        statistics.median(p["cyc_per_taken"] - p["uops_per_taken"] / 4.0 for p in dsb_pts if p["nops"] in (4, 6, 8, 12)),
    )

    # Cross-thread purge rates (us/MB) from measured purge_sweep_default - purge_sweep_off
    purge_us_mb: dict[str, float] = {}
    for th in (1, 2, 4):
        vals = [
            float(r["purge_delta_us_per_mb"])
            for r in mem["purge_deltas"]
            if r.get("cross_thread") and int(r["threads"]) == th and float(r["purge_delta_us_per_mb"]) > 0
        ]
        purge_us_mb[str(th)] = round(statistics.median(vals), 2) if vals else 0.0

    # Rayon barrier floor (us) at 4-16 chunks per thread count
    rayon_us = {}
    for th in (1, 2, 4):
        rf = mem["rayon_floor"][f"{th}t"]
        rayon_us[str(th)] = round(float(rf["chunks_4_us"]), 3)

    return {
        "eff_ghz": ghz,
        "core": {
            "arch_issue_width": 4.0,
            "c_taken_dsb_cyc": round(c_taken_dsb, 4),
            "b_taken_4w_cyc": round(b_taken_4w, 4),
            "hsw_cond_mispredict_cyc": float(cb["penalties"]["hsw_cond_mispredict_cyc"]),
            "tage_cond_mispredict_cyc": float(cb["penalties"]["tage_cond_mispredict_cyc"]),
            "ittage_ind_mispredict_cyc": float(cb["penalties"]["ittage_ind_mispredict_cyc"]),
        },
        "cache": {
            "l1_cyc": float(ch["l1_cyc"]),
            "l2_cyc_1t": float(ch["l2_cyc_1t"]),
            "l3_eff_capacity_mb": float(ch["effective_l3_capacity_mb"]),
            "l3_cyc_1t": float(ch["l3_cyc_1t"]),
            "l3_mva_l0_ns": float(ch["l3_mva_l0_ns"]),
            "l3_mva_s_ns": float(ch["l3_mva_s_ns"]),
            "dram_cyc_1t": float(ch["dram_cyc_1t"]),
            "dram_cyc_2t": float(ch["dram_cyc_2t"]),
            "dram_cyc_4t": float(ch["dram_cyc_4t"]),
            "stlb_ept_walk_cyc_1t": float(ch["stlb_ept_walk_cyc_1t"]),
            "mlp_kernel": mlp_kernel,
            "mlp_hw_dram_10": float(mem["mlp_bw"]["DRAM_96M_THP"]["1t"]["effective_mlp_at_10"]),
        },
        "faults": {
            "page_4k_us_per_flt_1t": float(mem["faults"]["page_4k_1t"]["wall_us_per_flt"]),
            "page_4k_us_per_flt_4t": float(mem["faults"]["page_4k_4t"]["wall_us_per_flt"]),
            "thp_2m_us_per_flt_1t": float(mem["faults"]["thp_2m_1t"]["wall_us_per_flt"]),
            "thp_2m_us_per_flt_4t": float(mem["faults"]["thp_2m_4t"]["wall_us_per_flt"]),
            "page_4k_us_per_mb_1t": float(mem["faults"]["page_4k_1t"]["wall_us_per_mb"]),
            "thp_2m_us_per_mb_1t": float(mem["faults"]["thp_2m_1t"]["wall_us_per_mb"]),
        },
        "alloc_purge": {
            "mimalloc_default_purge_delay_ms": 10.0,
            "purge_xthread_us_per_mb": purge_us_mb,
            "alloc_ns_1t": alloc_ns_1t,
            "alloc_ns_4t": alloc_ns_4t,
        },
        "parallel": {
            "smt_eff": {"1": 1.0, "2": smt_2t, "4": smt_4t},
            "rayon_barrier_us": rayon_us,
        },
    }


def stage_core_branch_ms(
    insns: float,
    fused_pairs: float,
    taken: float,
    cond_mp: float,
    ind_mp: float,
    ret_mp: float,
    ipc_mca_eff: float,
    phys: dict[str, Any],
    predictor: str = "hsw",
    fe_law: str = "dsb_plateau",
    call_exec: float | None = None,
    ret_exec: float | None = None,
) -> dict[str, float]:
    """Compute core execution and branch mispredict time (ms) for a single stage."""
    ghz = phys["eff_ghz"]
    cyc_to_ms = 1.0 / (ghz * 1e6)
    uops = max(0.0, insns - fused_pairs)
    w = phys["core"]["arch_issue_width"]

    # Backend/dependency-limited execution cycles from full-coverage llvm-mca audit
    ipc_cap = max(0.5, min(ipc_mca_eff, w))
    t_mca_cyc = insns / ipc_cap

    # Front-end bound derived from independent fe_block_probe.json
    if fe_law == "dsb_additive":
        t_fe_cyc = uops / w + taken * phys["core"]["b_taken_4w_cyc"]
    else:
        t_fe_cyc = max(uops / w, taken * phys["core"]["c_taken_dsb_cyc"])

    t_core_cyc = max(t_mca_cyc, t_fe_cyc)
    cond_pen = (
        phys["core"]["hsw_cond_mispredict_cyc"]
        if predictor == "hsw"
        else phys["core"]["tage_cond_mispredict_cyc"]
    )
    ind_pen = phys["core"]["ittage_ind_mispredict_cyc"]
    # Sanity guard: ignore .text-only RSB misses if external calls desynchronize call/ret balance > 10%
    rsb_trusted = True
    if call_exec is not None and ret_exec is not None:
        rsb_trusted = ret_exec > 0 and abs(call_exec - ret_exec) / max(ret_exec, 1.0) <= 0.10
    ret_mp_eff = ret_mp if rsb_trusted else 0.0
    t_branch_cyc = cond_mp * cond_pen + ind_mp * ind_pen + ret_mp_eff * cond_pen

    return {
        "core_ms": t_core_cyc * cyc_to_ms,
        "branch_ms": t_branch_cyc * cyc_to_ms,
        "mca_ms": t_mca_cyc * cyc_to_ms,
        "fe_ms": t_fe_cyc * cyc_to_ms,
        "rsb_trusted": rsb_trusted,
    }


def stage_mem_ms(
    load_l1m: float,
    load_l2m: float,
    load_l3m: float,
    peak_live_mb: float,
    threads: int,
    phys: dict[str, Any],
    f_4k: float = 0.0,
    mlp: float | None = None,
    spill_mode: str = "sim_only",
) -> dict[str, float]:
    """Compute per-stage demand-load memory stall breakdown (ms) with 10 MiB eff L3 MVA + DRAM/EPT spill."""
    ghz = phys["eff_ghz"]
    cyc_to_ms = 1.0 / (ghz * 1e6)
    cc = phys["cache"]
    mlp_eff = cc["mlp_kernel"] if mlp is None else max(1.0, mlp)

    l1_to_l2 = max(0.0, load_l1m - load_l2m)
    l2_hit_cyc = l1_to_l2 * cc["l2_cyc_1t"]

    # L3 latency from closed-queue MVA (1T/2T/4T)
    l3_cyc = mva(float(threads), cc["l3_mva_l0_ns"], cc["l3_mva_s_ns"]) * ghz
    # DRAM latency + explicit 4K STLB/EPT walk overhead when pages are 4 KiB
    dram_key = "dram_cyc_1t" if threads <= 1 else ("dram_cyc_2t" if threads == 2 else "dram_cyc_4t")
    dram_cyc = cc[dram_key] + f_4k * cc["stlb_ept_walk_cyc_1t"]

    # Simulated 10 MiB L3 spill fraction from projectors cache --prefetch stream
    sim_spill = load_l3m / max(load_l2m, 1.0)
    if spill_mode == "active_chunk_cap":
        # P concurrent active chunks out of 4*4=16 chunks competing for the shared 10 MiB L3
        active_ws_mb = peak_live_mb * (float(threads) / 16.0)
        cap_spill = max(0.0, 1.0 - cc["l3_eff_capacity_mb"] / max(active_ws_mb, cc["l3_eff_capacity_mb"]))
        f_dram = min(1.0, max(sim_spill, cap_spill))
    elif spill_mode == "sim_only":
        f_dram = min(1.0, sim_spill)
    else:
        raise ValueError(f"unknown spill_mode: {spill_mode}")

    l3_part_cyc = load_l2m * (1.0 - f_dram) * l3_cyc
    dram_part_cyc = load_l2m * f_dram * dram_cyc

    t_l2_ms = (l2_hit_cyc / mlp_eff) * cyc_to_ms
    t_l3_dram_ms = ((l3_part_cyc + dram_part_cyc) / mlp_eff) * cyc_to_ms
    return {
        "l2_ms": t_l2_ms,
        "l3_ms": (l3_part_cyc / mlp_eff) * cyc_to_ms,
        "dram_ms": (dram_part_cyc / mlp_eff) * cyc_to_ms,
        "l3_dram_ms": t_l3_dram_ms,
        "mem_total_ms": t_l2_ms + t_l3_dram_ms,
        "f_dram": f_dram,
    }


def combine_overlap(core_ms: float, branch_ms: float, mem: dict[str, float], overlap_law: str) -> float:
    """Combine core, branch, and memory components using one of 3 explicit physical overlap laws."""
    cb = core_ms + branch_ms
    if overlap_law == "roofline":
        return max(cb, mem["mem_total_ms"])
    if overlap_law == "additive":
        return cb + mem["mem_total_ms"]
    if overlap_law == "rob_partial":
        # L1->L2 latency (~14 cyc) hides inside Haswell's 192-entry ROB;
        # L3/DRAM misses (68-345 cyc) expose beyond ROB capacity.
        return max(cb, mem["l2_ms"]) + mem["l3_dram_ms"]
    raise ValueError(f"unknown overlap_law: {overlap_law}")


def purge_tax_ms(
    cross_thread_freed_mb: float,
    threads: int,
    est_call_ms: float,
    purge_mode: str,
    phys: dict[str, Any],
) -> float:
    """Cross-thread MiMalloc purge delay tax (mimalloc v2.2.4 default=10 ms)."""
    if purge_mode == "off" or cross_thread_freed_mb <= 0.0:
        return 0.0
    if est_call_ms < phys["alloc_purge"]["mimalloc_default_purge_delay_ms"]:
        return 0.0
    key = "1" if threads <= 1 else ("2" if threads == 2 else "4")
    us_per_mb = float(phys["alloc_purge"]["purge_xthread_us_per_mb"].get(key, 0.0))
    return (cross_thread_freed_mb * us_per_mb) / 1e3


if __name__ == "__main__":
    p = load_physics()
    print(json.dumps(p, indent=2))
