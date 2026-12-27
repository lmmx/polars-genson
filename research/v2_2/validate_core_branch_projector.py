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
FE_PROBE_JSON = PROBES_DIR / "fe_block_probe.json"
OUT_JSON = PROBES_DIR / "core_branch_projector_validation_v2.json"
OUT_TSV = PROBES_DIR / "core_branch_projector_validation_v2.tsv"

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

PENALTY_CAL_KERNELS = {"br_prng50", "ind_prng8"}


def run_lackey_branch_sim(kernel: str, sym: str, iters: int) -> dict:
    # --vex-guest-chase=no prevents VEX superblock double-emission on tight loops
    p1 = subprocess.Popen(
        [
            "valgrind",
            "--vex-guest-chase=no",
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
        stdin=p1.stderr,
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


def summarize_errs(errs: list[float]) -> dict:
    s = sorted(abs(e) for e in errs)
    n = len(s)
    return {
        "n": n,
        "median_abs_err_pct": round(statistics.median(s), 2),
        "p90_abs_err_pct": round(s[min(n - 1, int(0.9 * n))], 2),
        "max_abs_err_pct": round(max(s), 2),
        "median_signed_err_pct": round(statistics.median(errs), 2),
    }


def main() -> None:
    recon = json.loads(RECON_JSON.read_text())
    fe_probe = json.loads(FE_PROBE_JSON.read_text())
    wall_by_k = {r["kernel"]: r for r in recon["kernels"]}
    ghz = float(recon["eff_ghz"])
    lsd_fit = fe_probe["regimes"]["lsd"]
    dsb_fit = fe_probe["regimes"]["dsb"]

    sim_rows = []
    for k, sym, iters in KERNELS:
        actual_iters = max(iters // 4, 10_000) if k.startswith("loop_") else iters
        sim = run_lackey_branch_sim(k, sym, iters)
        assert sim["slide_ready"], f"PIE slide failed for {k}"
        w = wall_by_k[k]
        ir = sim["insns"] / actual_iters
        fused = sim.get("fused_pairs", 0) / actual_iters
        uops = max(0.0, ir - fused)
        taken_it = sim["total_taken"] / actual_iters
        regime = "lsd" if (uops <= 56.0 and taken_it <= 8.0) else "dsb"
        fit = lsd_fit if regime == "lsd" else dsb_fit
        fe_cyc = uops / fit["uop_width"] + taken_it * fit["b_taken_cyc"]
        mca_cyc = float(w["mca_cyc_per_iter"])
        mca_eff = mca_cyc * 6.0 if k.startswith("loop_") else mca_cyc
        base_cyc = max(fe_cyc, mca_eff)
        sim_rows.append((k, sym, actual_iters, sim, w, ir, fused, uops, taken_it, regime, fe_cyc, mca_eff, base_cyc))
        print(
            f"[sim] {k:18s} reg={regime} ir={ir:5.2f} fus={fused:4.2f} uop={uops:5.2f} tk={taken_it:4.2f} "
            f"base={base_cyc:5.2f} hsw_cm={sim.get('hsw_cond_miss',0)/actual_iters:6.4f} "
            f"tage_cm={sim['tage_cond_miss']/actual_iters:6.4f} "
            f"itt_im={sim['ittage_ind_miss']/actual_iters:6.4f} "
            f"toy={(sim['toy_cond_miss']+sim['toy_ind_miss'])/actual_iters:6.4f}",
            flush=True,
        )

    # Calibrate mispredict penalties ONLY on br_prng50 (cond) and ind_prng8 (ind)
    by_k = {r[0]: r for r in sim_rows}
    _, _, ai_c, sim_c, wc, *_, base_c = by_k["br_prng50"]
    _, _, ai_i, sim_i, wi, *_, base_i = by_k["ind_prng8"]
    excess_c = float(wc["hw_cyc_per_iter"]) - base_c
    excess_i = float(wi["hw_cyc_per_iter"]) - base_i

    hsw_cond_pen = excess_c / max(sim_c["hsw_cond_miss"] / ai_c, 1e-6)
    tage_cond_pen = excess_c / max(sim_c["tage_cond_miss"] / ai_c, 1e-6)
    cg_cond_pen = excess_c / max(float(wc["cg_bcm_per_iter"]), 1e-6)

    itt_ind_pen = excess_i / max(sim_i["ittage_ind_miss"] / ai_i, 1e-6)
    cg_ind_pen = excess_i / max(float(wi["cg_bim_per_iter"]), 1e-6)

    results = []
    hsw_all, hsw_ho = [], []
    tage_all, tage_ho = [], []
    cg_all, cg_ho = [], []

    for k, sym, actual_iters, sim, w, ir, fused, uops, taken_it, regime, fe_cyc, mca_eff, base_cyc in sim_rows:
        hw_cyc = float(w["hw_cyc_per_iter"])
        hsw_cm = sim["hsw_cond_miss"] / actual_iters
        tage_cm = sim["tage_cond_miss"] / actual_iters
        itt_im = sim["ittage_ind_miss"] / actual_iters
        rsb_rm = sim["rsb_ret_miss"] / actual_iters
        cg_bcm = float(w["cg_bcm_per_iter"])
        cg_bim = float(w["cg_bim_per_iter"])

        pred_hsw = base_cyc + hsw_cm * hsw_cond_pen + itt_im * itt_ind_pen + rsb_rm * hsw_cond_pen
        pred_tage = base_cyc + tage_cm * tage_cond_pen + itt_im * itt_ind_pen + rsb_rm * tage_cond_pen
        pred_cg = base_cyc + cg_bcm * cg_cond_pen + cg_bim * cg_ind_pen

        err_hsw = (pred_hsw - hw_cyc) / hw_cyc * 100.0
        err_tage = (pred_tage - hw_cyc) / hw_cyc * 100.0
        err_cg = (pred_cg - hw_cyc) / hw_cyc * 100.0

        hsw_all.append(err_hsw)
        tage_all.append(err_tage)
        cg_all.append(err_cg)
        if k not in PENALTY_CAL_KERNELS:
            hsw_ho.append(err_hsw)
            tage_ho.append(err_tage)
            cg_ho.append(err_cg)

        results.append({
            "kernel": k,
            "sym": sym,
            "held_out": k not in PENALTY_CAL_KERNELS,
            "regime": regime,
            "hw_cyc": round(hw_cyc, 3),
            "ir_per_iter": round(ir, 3),
            "fused_per_iter": round(fused, 3),
            "uops_per_iter": round(uops, 3),
            "taken_per_iter": round(taken_it, 3),
            "fe_cyc": round(fe_cyc, 3),
            "mca_eff_cyc": round(mca_eff, 3),
            "base_cyc": round(base_cyc, 3),
            "hsw_cond_mp": round(hsw_cm, 5),
            "tage_cond_mp": round(tage_cm, 5),
            "ittage_ind_mp": round(itt_im, 5),
            "cg_bcm": round(cg_bcm, 5),
            "cg_bim": round(cg_bim, 5),
            "pred_hsw_cyc": round(pred_hsw, 3),
            "err_hsw_pct": round(err_hsw, 2),
            "pred_tage_cyc": round(pred_tage, 3),
            "err_tage_pct": round(err_tage, 2),
            "pred_cg_cyc": round(pred_cg, 3),
            "err_cg_pct": round(err_cg, 2),
        })

    hsw_all_s = summarize_errs(hsw_all)
    hsw_ho_s = summarize_errs(hsw_ho)
    tage_all_s = summarize_errs(tage_all)
    tage_ho_s = summarize_errs(tage_ho)
    cg_all_s = summarize_errs(cg_all)
    cg_ho_s = summarize_errs(cg_ho)

    summary = {
        "ghz": ghz,
        "fe_probe_source": str(FE_PROBE_JSON.relative_to(REPO)),
        "fe_regimes": fe_probe["regimes"],
        "penalty_calibration_kernels": sorted(PENALTY_CAL_KERNELS),
        "penalties": {
            "hsw_cond_mispredict_cyc": round(hsw_cond_pen, 3),
            "tage_cond_mispredict_cyc": round(tage_cond_pen, 3),
            "cg_cond_mispredict_cyc": round(cg_cond_pen, 3),
            "ittage_ind_mispredict_cyc": round(itt_ind_pen, 3),
            "cg_ind_mispredict_cyc": round(cg_ind_pen, 3),
        },
        "haswell_cbp_plus_ittage": {"all_18": hsw_all_s, "held_out_16": hsw_ho_s},
        "tage_plus_ittage": {"all_18": tage_all_s, "held_out_16": tage_ho_s},
        "callgrind_toy": {"all_18": cg_all_s, "held_out_16": cg_ho_s},
        "gate2_hsw_pass_le_10pct": hsw_all_s["median_abs_err_pct"] <= 10.0 and hsw_ho_s["median_abs_err_pct"] <= 10.0,
        "gate2_tage_pass_le_10pct": tage_all_s["median_abs_err_pct"] <= 10.0 and tage_ho_s["median_abs_err_pct"] <= 10.0,
        "rows": results,
    }
    OUT_JSON.write_text(json.dumps(summary, indent=2) + "\n")

    hdr = [
        "kernel", "ho", "reg", "hw_cyc", "fe_cyc", "mca_cyc", "base_cyc",
        "hsw_cm", "tage_cm", "itt_im", "pred_hsw", "err_hsw%", "pred_tage", "err_tage%", "pred_cg", "err_cg%"
    ]
    lines = ["\t".join(hdr)]
    for r in results:
        lines.append("\t".join([
            r["kernel"], "Y" if r["held_out"] else "C", r["regime"],
            f"{r['hw_cyc']:.3f}", f"{r['fe_cyc']:.3f}", f"{r['mca_eff_cyc']:.3f}", f"{r['base_cyc']:.3f}",
            f"{r['hsw_cond_mp']:.4f}", f"{r['tage_cond_mp']:.4f}", f"{r['ittage_ind_mp']:.4f}",
            f"{r['pred_hsw_cyc']:.3f}", f"{r['err_hsw_pct']:+.2f}%",
            f"{r['pred_tage_cyc']:.3f}", f"{r['err_tage_pct']:+.2f}%",
            f"{r['pred_cg_cyc']:.3f}", f"{r['err_cg_pct']:+.2f}%",
        ]))
    OUT_TSV.write_text("\n".join(lines) + "\n")
    print("\n=== Peer 1 Gate 2 Core+Branch Projector Validation v2 (interim v1 preserved) ===")
    print(f"FE probe LSD: width={lsd_fit['uop_width']} bubble={lsd_fit['b_taken_cyc']} | DSB: width={dsb_fit['uop_width']} bubble={dsb_fit['b_taken_cyc']}")
    print(f"Penalties (cal ONLY on br_prng50, ind_prng8): hsw_c={hsw_cond_pen:.2f} tage_c={tage_cond_pen:.2f} itt_i={itt_ind_pen:.2f}")
    print(f"HaswellCbp+ITTAGE: all18 med={hsw_all_s['median_abs_err_pct']:.2f}% (p90={hsw_all_s['p90_abs_err_pct']:.2f}%, max={hsw_all_s['max_abs_err_pct']:.2f}%) | ho16 med={hsw_ho_s['median_abs_err_pct']:.2f}% | PASS={summary['gate2_hsw_pass_le_10pct']}")
    print(f"TAGE+Loop+ITTAGE:  all18 med={tage_all_s['median_abs_err_pct']:.2f}% (p90={tage_all_s['p90_abs_err_pct']:.2f}%, max={tage_all_s['max_abs_err_pct']:.2f}%) | ho16 med={tage_ho_s['median_abs_err_pct']:.2f}% | PASS={summary['gate2_tage_pass_le_10pct']}")
    print(f"Callgrind toy BTB: all18 med={cg_all_s['median_abs_err_pct']:.2f}% (max={cg_all_s['max_abs_err_pct']:.2f}%) | ho16 med={cg_ho_s['median_abs_err_pct']:.2f}%")
    print("\n".join(lines))


if __name__ == "__main__":
    main()
