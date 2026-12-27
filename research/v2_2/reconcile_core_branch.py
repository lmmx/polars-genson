#!/usr/bin/env python3
"""Peer 1: Reconcile real Haswell quiet-CPU wall cycles vs llvm-mca-18 vs Callgrind
(--branch-sim=yes) on the EXACT SAME 18 standalone controlled probe kernels in `distillate`.

ZERO genson-core code or workload data enters this script!
Outputs:
  - research/v2_2/probes/core_branch_wall.json
  - research/v2_2/probes/core_branch_reconciliation.json
  - research/v2_2/probes/core_branch_reconciliation.tsv
"""

from __future__ import annotations

import json
import os
import re
import subprocess
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]
PROBES_DIR = REPO_ROOT / "research" / "v2_2" / "probes"
OUT_LOGS = Path("/tmp/genson-cfar-v2-2-logs/probes")
BIN_DIST = Path("/tmp/genson-cfar-target-dist/release/distillate")
BIN_PROJ = Path("/tmp/genson-cfar-target-proj/release/projectors")

KERNEL_TO_SYM = {
    "ipc_alu4": "probe_ipc_alu4",
    "ipc_dep_chain": "probe_ipc_dep_chain",
    "ipc_l1_load_alu": "probe_ipc_l1_load_alu",
    "br_always_taken": "probe_cond_loop",
    "br_prng50": "probe_cond_loop",
    "br_prng25": "probe_cond_loop",
    "br_prng12": "probe_cond_loop",
    "br_periodic8": "probe_cond_loop",
    "br_periodic16": "probe_cond_loop",
    "br_periodic32": "probe_cond_loop",
    "br_correlated12": "probe_cond_loop",
    "ind_const": "probe_ind_loop",
    "ind_prng8": "probe_ind_loop",
    "ind_fsm8": "probe_ind_loop",
    "ind_fsm16": "probe_ind_loop",
    "loop_fixed6": "probe_short_loop_scan",
    "loop_periodic8": "probe_short_loop_scan",
    "loop_prng_2_10": "probe_short_loop_scan",
}


def parse_cg_totals(cg_file: Path) -> dict[str, int]:
    out = subprocess.check_output(
        ["callgrind_annotate", "--inclusive=yes", "--threshold=99", str(cg_file)],
        text=True,
    )
    cols = ["Ir"]
    for ln in out.splitlines():
        st = ln.strip()
        if st.startswith("Ir") and "Bc" in st:
            cols = st.split()
            break
    for ln in out.splitlines():
        if "PROGRAM TOTALS" in ln:
            cleaned = re.sub(r"\([^)]*\)", "", ln).replace("PROGRAM TOTALS", "")
            vals = [int(x.replace(",", "")) for x in cleaned.split() if re.fullmatch(r"[\d,]+", x)]
            return {cols[i]: vals[i] for i in range(min(len(cols), len(vals)))}
    return {}


def parse_core_tsv(txt: str) -> dict[str, dict[str, float]]:
    header = None
    out: dict[str, dict[str, float]] = {}
    for ln in txt.splitlines():
        if not ln.strip() or ln.startswith("#"):
            continue
        parts = ln.split("\t")
        if header is None and parts[0] == "function":
            header = parts
            continue
        if header is not None and len(parts) >= len(header):
            row = {header[i]: parts[i] for i in range(len(header))}
            fn = row["function"]
            # Keep hottest/largest loop if multiple
            ipi = float(row["insns_per_iter"])
            mca = float(row["mca_cycles"])
            rec = float(row["recurrence"])
            est = float(row["estimate"])
            if fn not in out or ipi > out[fn]["insns_per_iter"]:
                out[fn] = {
                    "insns_per_iter": ipi,
                    "mca_cycles": mca,
                    "recurrence": rec,
                    "estimate": est,
                    "ipc_mca": round(ipi / max(mca, 1e-9), 3),
                }
    return out


def main() -> None:
    PROBES_DIR.mkdir(parents=True, exist_ok=True)
    OUT_LOGS.mkdir(parents=True, exist_ok=True)

    # 1. Quiet-CPU native hardware measurement of all 18 kernels
    wall_json = PROBES_DIR / "core_branch_wall.json"
    subprocess.check_call([str(BIN_DIST), "core-branch-probe", "--out", str(wall_json)])
    wall = json.loads(wall_json.read_text(encoding="utf-8"))
    ghz = float(wall["eff_ghz"])

    # 2. Run `projectors core --cpu haswell` (llvm-mca-18) on the 6 probe function symbols
    syms = sorted(set(KERNEL_TO_SYM.values()))
    core_tsv = subprocess.check_output(
        [str(BIN_PROJ), "core", "--cpu", "haswell", "--tsv", str(BIN_DIST), *syms],
        text=True,
    )
    (PROBES_DIR / "core_branch_mca.tsv").write_text(core_tsv, encoding="utf-8")
    mca_by_sym = parse_core_tsv(core_tsv)

    # 3. Run Callgrind --branch-sim=yes on the exact same 18 kernels (scaled iters = 200k for fast exact rates!)
    cg_iters = 200_000
    env1 = {**os.environ, "RAYON_NUM_THREADS": "1", "MIMALLOC_PURGE_DELAY": "-1"}
    rows = []
    for krow in wall["kernels"]:
        k = krow["kernel"]
        sym = KERNEL_TO_SYM[k]
        cg_file = OUT_LOGS / f"cg.probe.{k}.out"
        subprocess.check_call(
            [
                "valgrind", "--tool=callgrind", "--branch-sim=yes", "--cache-sim=no",
                "--collect-atstart=no", f"--toggle-collect={sym}",
                f"--callgrind-out-file={cg_file}",
                str(BIN_DIST), "core-branch-probe", "--only", k, "--iters", str(cg_iters),
            ],
            env=env1, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
        )
        cg = parse_cg_totals(cg_file)
        actual_cg_iters = (cg_iters // 4) if k.startswith("loop_") else cg_iters
        ir_iter = cg.get("Ir", 0) / actual_cg_iters
        bc_iter = cg.get("Bc", 0) / actual_cg_iters
        bcm_iter = cg.get("Bcm", 0) / actual_cg_iters
        bi_iter = cg.get("Bi", 0) / actual_cg_iters
        bim_iter = cg.get("Bim", 0) / actual_cg_iters

        hw_cyc = float(krow["cyc_per_iter"])
        hw_ipc = ir_iter / max(hw_cyc, 1e-9)
        mca_info = mca_by_sym.get(sym, {})
        mca_cyc = mca_info.get("mca_cycles", 0.0)
        mca_ipc = mca_info.get("ipc_mca", 0.0)

        rows.append({
            "kernel": k,
            "symbol": sym,
            "hw_cyc_per_iter": round(hw_cyc, 3),
            "hw_ns_per_iter": round(float(krow["ns_per_iter"]), 4),
            "cg_ir_per_iter": round(ir_iter, 3),
            "hw_actual_ipc": round(hw_ipc, 3),
            "mca_cyc_per_iter": round(mca_cyc, 3),
            "mca_ipc": round(mca_ipc, 3),
            "cg_bc_per_iter": round(bc_iter, 4),
            "cg_bcm_per_iter": round(bcm_iter, 4),
            "cg_bi_per_iter": round(bi_iter, 4),
            "cg_bim_per_iter": round(bim_iter, 4),
        })

    # Compute exact Haswell vs Callgrind branch mispredict comparison!
    by_k = {r["kernel"]: r for r in rows}
    base_cond = by_k["br_always_taken"]["hw_cyc_per_iter"]
    cond_pen_cyc = (by_k["br_prng50"]["hw_cyc_per_iter"] - base_cond) / max(by_k["br_prng50"]["cg_bcm_per_iter"], 1e-6)
    base_ind = by_k["ind_const"]["hw_cyc_per_iter"]
    ind_pen_cyc = (by_k["ind_prng8"]["hw_cyc_per_iter"] - base_ind) / max(by_k["ind_prng8"]["cg_bim_per_iter"], 1e-6)
    base_loop = by_k["loop_fixed6"]["hw_cyc_per_iter"]

    for r in rows:
        k = r["kernel"]
        if k.startswith("br_"):
            excess_hw = max(0.0, r["hw_cyc_per_iter"] - base_cond)
            implied_hw_mp = excess_hw / max(cond_pen_cyc, 1.0)
            cg_mp = r["cg_bcm_per_iter"]
            r["excess_hw_cyc"] = round(excess_hw, 3)
            r["implied_hw_mp_per_iter"] = round(implied_hw_mp, 4)
            r["hw_over_cg_mp_ratio"] = round(implied_hw_mp / cg_mp, 4) if cg_mp > 0.005 else None
        elif k.startswith("ind_"):
            excess_hw = max(0.0, r["hw_cyc_per_iter"] - base_ind)
            implied_hw_mp = excess_hw / max(ind_pen_cyc, 1.0)
            cg_mp = r["cg_bim_per_iter"]
            r["excess_hw_cyc"] = round(excess_hw, 3)
            r["implied_hw_mp_per_iter"] = round(implied_hw_mp, 4)
            r["hw_over_cg_mp_ratio"] = round(implied_hw_mp / cg_mp, 4) if cg_mp > 0.005 else None
        elif k.startswith("loop_"):
            excess_hw = max(0.0, r["hw_cyc_per_iter"] - base_loop)
            implied_hw_mp = excess_hw / max(cond_pen_cyc, 1.0)
            cg_mp = r["cg_bcm_per_iter"]
            r["excess_hw_cyc"] = round(excess_hw, 3)
            r["implied_hw_mp_per_iter"] = round(implied_hw_mp, 4)
            r["hw_over_cg_mp_ratio"] = round(implied_hw_mp / cg_mp, 4) if cg_mp > 0.005 else None
        else:
            r["excess_hw_cyc"] = 0.0
            r["implied_hw_mp_per_iter"] = 0.0
            r["hw_over_cg_mp_ratio"] = None

    summary = {
        "eff_ghz": ghz,
        "pmu_available": False,
        "pmu_note": "KVM guest returns ENOENT for perf_event_open hardware events; controlled identical-binary microbenchmarks isolate exact Haswell cycles and TAGE/ITTAGE vs Callgrind predictor gaps.",
        "measured_cond_mispredict_cyc": round(cond_pen_cyc, 3),
        "measured_ind_mispredict_cyc": round(ind_pen_cyc, 3),
        "baseline_cond_always_cyc": round(base_cond, 3),
        "baseline_ind_const_cyc": round(base_ind, 3),
        "baseline_loop_fixed6_cyc": round(base_loop, 3),
        "kernels": rows,
    }
    (PROBES_DIR / "core_branch_reconciliation.json").write_text(json.dumps(summary, indent=2) + "\n", encoding="utf-8")

    tsv_lines = [
        "kernel\tsym\thw_cyc\tcg_ir\thw_ipc\tmca_cyc\tmca_ipc\tcg_bcm\tcg_bim\texcess_hw_cyc\timplied_hw_mp\thw_over_cg_ratio"
    ]
    for r in rows:
        rat = f"{r['hw_over_cg_mp_ratio']:.4f}" if r["hw_over_cg_mp_ratio"] is not None else "-"
        tsv_lines.append(
            f"{r['kernel']}\t{r['symbol']}\t{r['hw_cyc_per_iter']:.3f}\t{r['cg_ir_per_iter']:.2f}\t"
            f"{r['hw_actual_ipc']:.3f}\t{r['mca_cyc_per_iter']:.3f}\t{r['mca_ipc']:.3f}\t"
            f"{r['cg_bcm_per_iter']:.4f}\t{r['cg_bim_per_iter']:.4f}\t{r['excess_hw_cyc']:.3f}\t"
            f"{r['implied_hw_mp_per_iter']:.4f}\t{rat}"
        )
    (PROBES_DIR / "core_branch_reconciliation.tsv").write_text("\n".join(tsv_lines) + "\n", encoding="utf-8")
    print("\n".join(tsv_lines))
    print(f"\nMeasured Haswell penalties @ {ghz:.4f} GHz: cond={cond_pen_cyc:.2f} cyc, ind={ind_pen_cyc:.2f} cyc")


if __name__ == "__main__":
    main()
