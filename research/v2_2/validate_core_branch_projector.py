#!/usr/bin/env python3
"""Peer 1 Gate 2 validation: validate the streaming Haswell TAGE/Loop/ITTAGE/RSB
branch projector + front-end/llvm-mca core model across ALL 18 controlled
microbenchmark kernels against real quiet-CPU Haswell hardware cycles.

Also contrasts Callgrind's toy predictor (Bcm/Bim) against our Haswell TAGE/ITTAGE
projector on the exact same binaries and inputs.
"""

from __future__ import annotations

import json
import statistics
import subprocess
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
DIST = Path("/tmp/genson-cfar-target-dist/release/distillate")
PROJ = Path("/tmp/genson-cfar-target-proj/release/projectors")
PROBES_DIR = REPO / "research/v2_2/probes"
RECON_JSON = PROBES_DIR / "core_branch_reconciliation.json"
OUT_JSON = PROBES_DIR / "core_branch_projector_validation.json"
OUT_TSV = PROBES_DIR / "core_branch_projector_validation.tsv"

KERNELS = [
    ("ipc_alu4", "probe_ipc_alu4", 50_000),
    ("ipc_dep_chain", "probe_ipc_dep_chain", 50_000),
    ("ipc_l1_load_alu", "probe_ipc_l1_load_alu", 50_000),
    ("br_always_taken", "probe_cond_loop", 50_000),
    ("br_prng50", "probe_cond_loop", 50_000),
    ("br_prng25", "probe_cond_loop", 50_000),
    ("br_prng12", "probe_cond_loop", 50_000),
    ("br_periodic8", "probe_cond_loop", 50_000),
    ("br_periodic16", "probe_cond_loop", 50_000),
    ("br_periodic32", "probe_cond_loop", 50_000),
    ("br_correlated12", "probe_cond_loop", 50_000),
    ("ind_const", "probe_ind_loop", 50_000),
    ("ind_prng8", "probe_ind_loop", 50_000),
    ("ind_fsm8", "probe_ind_loop", 50_000),
    ("ind_fsm16", "probe_ind_loop", 50_000),
    ("loop_fixed6", "probe_short_loop_scan", 40_000),
    ("loop_periodic8", "probe_short_loop_scan", 40_000),
    ("loop_prng_2_10", "probe_short_loop_scan", 40_000),
]


def run_lackey_branch_sim(kernel: str, sym: str, iters: int) -> dict:
    # Pipe Valgrind Lackey stderr (including DSTL_PIE_REF) directly into distillate branch-sim
    p1 = subprocess.Popen(
        [
            "valgrind",
            "--tool=lackey",
            "--trace-mem=yes",
            str(DIST),
            "core-branch-probe",
            "--only",
            kernel,
            "--iters",
            str(iters),
        ],
        stdout=subprocess.DEVNULL,
        stderr=subprocess.PIPE,
    )
    p2 = subprocess.Popen(
        [
            str(DIST),
            "branch-sim",
            "--binary",
            str(DIST),
            "--sym",
            sym,
        ],
        stdin=p1.stdout if False else p1.stderr,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
    )
    assert p1.stderr is not None
    p1.stderr.close()
    out, err = p2.communicate(timeout=180)
    p1.wait(timeout=30)
    if p2.returncode != 0:
        raise RuntimeError(f"branch-sim failed for {kernel}: {err}")
    for line in out.strip().splitlines():
        if line.startswith("{"):
            return json.loads(line)
    raise RuntimeError(f"no json from branch-sim for {kernel}: {out} {err}")


def main() -> None:
    recon = json.loads(RECON_JSON.read_text())
    wall_by_k = {r["kernel"]: r for r in recon["kernels"]}
    cond_pen = float(recon["measured_cond_mispredict_cyc"])
    ind_pen = float(recon["measured_ind_mispredict_cyc"])
    ghz = float(recon["eff_ghz"])

    # Physical Haswell front-end ceilings derived strictly from the 0-mispredict baseline probes:
    # - eff_width: measured 4-wide ALU retirement ceiling from ipc_alu4 (I / hw_cyc)
    # - fe_cyc_per_taken: median cyc/taken-branch across taken-branch-limited zero-mp probes
    #   (br_always_taken, ind_const, loop_fixed6)
    eff_width = wall_by_k["ipc_alu4"]["cg_ir_per_iter"] / wall_by_k["ipc_alu4"]["hw_cyc_per_iter"]

    sim_rows = []
    for k, sym, iters in KERNELS:
        actual_iters = max(iters // 4, 10_000) if k.startswith("loop_") else iters
        sim = run_lackey_branch_sim(k, sym, iters)
        assert sim["slide_ready"], f"PIE slide failed for {k}"
        w = wall_by_k[k]
        sim_rows.append((k, sym, actual_iters, sim, w))
        print(
            f"[sim] {k:18s} insns/it={sim['insns']/actual_iters:5.2f} "
            f"taken/it={sim['total_taken']/actual_iters:4.2f} "
            f"tage_mp={sim['tage_cond_miss']/actual_iters:6.4f} "
            f"ittage_mp={sim['ittage_ind_miss']/actual_iters:6.4f} "
            f"toy_mp={(sim['toy_cond_miss']+sim['toy_ind_miss'])/actual_iters:6.4f}",
            flush=True,
        )

    # Derive fe_cyc_per_taken strictly from the zero-mispredict taken-branch-limited probes
    fe_samples = []
    for k, _, actual_iters, sim, w in sim_rows:
        if k in ("br_always_taken", "ind_const", "loop_fixed6"):
            taken_per_it = sim["total_taken"] / actual_iters
            fe_samples.append(w["hw_cyc_per_iter"] / taken_per_it)
    fe_cyc_per_taken = statistics.median(fe_samples)

    results = []
    tage_errs = []
    cg_errs = []

    for k, sym, actual_iters, sim, w in sim_rows:
        hw_cyc = float(w["hw_cyc_per_iter"])
        ir = sim["insns"] / actual_iters
        taken_it = sim["total_taken"] / actual_iters
        tage_cm = sim["tage_cond_miss"] / actual_iters
        ittage_im = sim["ittage_ind_miss"] / actual_iters
        rsb_rm = sim["rsb_ret_miss"] / actual_iters
        mca_cyc = float(w["mca_cyc_per_iter"])
        # For loop_* the static MCA reports 1 inner loop iter (~6x inner iters per outer iter)
        mca_eff = mca_cyc * 6.0 if k.startswith("loop_") else mca_cyc

        # Core front-end / backend execution ceiling (zero per-kernel knobs)
        base_cyc = max(mca_eff, ir / eff_width, taken_it * fe_cyc_per_taken)

        # Haswell TAGE + Loop + ITTAGE + RSB prediction
        pred_tage = base_cyc + tage_cm * cond_pen + ittage_im * ind_pen + rsb_rm * cond_pen
        err_tage = (pred_tage - hw_cyc) / hw_cyc * 100.0

        # Callgrind toy predictor comparison (same base_cyc, swapping in Callgrind Bcm/Bim)
        cg_bcm = float(w["cg_bcm_per_iter"])
        cg_bim = float(w["cg_bim_per_iter"])
        pred_cg = base_cyc + cg_bcm * cond_pen + cg_bim * ind_pen
        err_cg = (pred_cg - hw_cyc) / hw_cyc * 100.0

        tage_errs.append(abs(err_tage))
        cg_errs.append(abs(err_cg))
        results.append(
            {
                "kernel": k,
                "sym": sym,
                "hw_cyc": round(hw_cyc, 3),
                "ir_per_iter": round(ir, 3),
                "taken_per_iter": round(taken_it, 3),
                "base_cyc": round(base_cyc, 3),
                "tage_cond_mp": round(tage_cm, 5),
                "ittage_ind_mp": round(ittage_im, 5),
                "cg_bcm": round(cg_bcm, 5),
                "cg_bim": round(cg_bim, 5),
                "pred_tage_cyc": round(pred_tage, 3),
                "err_tage_pct": round(err_tage, 2),
                "pred_cg_cyc": round(pred_cg, 3),
                "err_cg_pct": round(err_cg, 2),
            }
        )

    med_tage = statistics.median(tage_errs)
    p90_tage = sorted(tage_errs)[int(0.9 * len(tage_errs))]
    max_tage = max(tage_errs)
    med_cg = statistics.median(cg_errs)
    max_cg = max(cg_errs)

    summary = {
        "ghz": ghz,
        "eff_width_ipc": round(eff_width, 4),
        "fe_cyc_per_taken": round(fe_cyc_per_taken, 4),
        "cond_mispredict_cyc": round(cond_pen, 3),
        "ind_mispredict_cyc": round(ind_pen, 3),
        "n_kernels": len(results),
        "tage_median_abs_err_pct": round(med_tage, 2),
        "tage_p90_abs_err_pct": round(p90_tage, 2),
        "tage_max_abs_err_pct": round(max_tage, 2),
        "callgrind_median_abs_err_pct": round(med_cg, 2),
        "callgrind_max_abs_err_pct": round(max_cg, 2),
        "gate2_pass_le_10pct": med_tage <= 10.0,
        "rows": results,
    }
    OUT_JSON.write_text(json.dumps(summary, indent=2) + "\n")

    hdr = [
        "kernel", "hw_cyc", "base_cyc", "tage_cm", "ittage_im",
        "pred_tage", "err_tage%", "cg_bcm", "cg_bim", "pred_cg", "err_cg%"
    ]
    lines = ["\t".join(hdr)]
    for r in results:
        lines.append("\t".join([
            r["kernel"],
            f"{r['hw_cyc']:.3f}",
            f"{r['base_cyc']:.3f}",
            f"{r['tage_cond_mp']:.4f}",
            f"{r['ittage_ind_mp']:.4f}",
            f"{r['pred_tage_cyc']:.3f}",
            f"{r['err_tage_pct']:+.2f}%",
            f"{r['cg_bcm']:.4f}",
            f"{r['cg_bim']:.4f}",
            f"{r['pred_cg_cyc']:.3f}",
            f"{r['err_cg_pct']:+.2f}%",
        ]))
    OUT_TSV.write_text("\n".join(lines) + "\n")
    print("\n=== Peer 1 Gate 2 Core+Branch Projector Validation ===")
    print(f"eff_width={eff_width:.4f} IPC, fe_cyc_per_taken={fe_cyc_per_taken:.4f}, cond_pen={cond_pen:.2f}, ind_pen={ind_pen:.2f}")
    print(f"Haswell TAGE+ITTAGE: median={med_tage:.2f}%  p90={p90_tage:.2f}%  max={max_tage:.2f}%  Gate2(<=10%): {summary['gate2_pass_le_10pct']}")
    print(f"Callgrind toy BTB:   median={med_cg:.2f}%  max={max_cg:.2f}%")
    print("\n".join(lines))


if __name__ == "__main__":
    main()
