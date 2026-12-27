#!/usr/bin/env python3
"""Independent audit of Stage 2 v2.1.0-cfar calibration (original vs corrected cache) and blind validation.

Read-only diagnostics ONLY — ZERO refitting, ZERO edits to frozen constants or manifest.
"""

from __future__ import annotations

import hashlib
import json
import statistics
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]
IFACE_DIR = REPO_ROOT / "research" / "interface"
RESULTS_DIR = IFACE_DIR / "results"


def sha256(p: Path) -> str:
    return hashlib.sha256(p.read_bytes()).hexdigest()


def percentile(xs: list[float], q: float) -> float:
    s = sorted(xs)
    if not s:
        return 0.0
    idx = (len(s) - 1) * q
    lo = int(idx)
    hi = min(lo + 1, len(s) - 1)
    frac = idx - lo
    return s[lo] * (1.0 - frac) + s[hi] * frac


def dist_stats(rows: list[dict], key: str) -> dict:
    if not rows:
        return {"n": 0}
    abs_e = [abs(r[key]) for r in rows]
    sgn_e = [r[key] for r in rows]
    worst = max(rows, key=lambda r: abs(r[key]))
    return {
        "n": len(rows),
        "p50_abs_pct": round(percentile(abs_e, 0.50), 2),
        "p75_abs_pct": round(percentile(abs_e, 0.75), 2),
        "p90_abs_pct": round(percentile(abs_e, 0.90), 2),
        "max_abs_pct": round(max(abs_e), 2),
        "median_signed_pct": round(statistics.median(sgn_e), 2),
        "mean_signed_pct": round(statistics.mean(sgn_e), 2),
        "worst_id": worst["id"],
        "worst_err_pct": round(worst[key], 2),
    }


def load_stage_attribution(path: Path) -> dict[str, list[dict]]:
    by_wl: dict[str, list[dict]] = {}
    if not path.exists():
        return by_wl
    lines = path.read_text(encoding="utf-8").splitlines()
    if len(lines) < 2:
        return by_wl
    hdr = lines[0].split("\t")
    for ln in lines[1:]:
        if not ln.strip():
            continue
        parts = ln.split("\t")
        row = {hdr[i]: parts[i] for i in range(min(len(hdr), len(parts)))}
        wl = row["workload"]
        by_wl.setdefault(wl, []).append({
            "stage": row["stage"],
            "mode": row["mode"],
            "workers": int(row["workers"]),
            "span_4t_ms": float(row["span_4t_ms"]),
            "imbalance": float(row["imbalance"]),
            "allocs": int(row["allocs"]),
            "alloc_MB": float(row["alloc_MB"]),
            "peak_MB": float(row["peak_MB"]),
            "alloc_ratio": float(row["alloc_ratio"]),
        })
    return by_wl


def load_purge_delta(path: Path) -> dict[str, dict]:
    out = {}
    if not path.exists():
        return out
    lines = path.read_text(encoding="utf-8").splitlines()
    if len(lines) < 2:
        return out
    hdr = lines[0].split("\t")
    for ln in lines[1:]:
        if not ln.strip():
            continue
        parts = ln.split("\t")
        row = {hdr[i]: parts[i] for i in range(min(len(hdr), len(parts)))}
        out[row["id"]] = row
    return out


def mechanism_diag(w: dict, c: dict[str, float], stages: list[dict]) -> dict:
    sc = w["scaled_counters"]
    cp = w["components_1t_ms"]
    ghz = c["ghz"]
    cyc_to_ms = 1.0 / (ghz * 1e6)
    br_cond_ms = (sc["Bcm"] * c["branch_mispredict_cyc"]) * cyc_to_ms
    br_ind_ms = (sc["Bim"] * c["branch_mispredict_cyc"]) * cyc_to_ms

    act1 = w["actual_1t_ms"]
    pred_core_only = max(cp["core"], cp["cache_l2_l3"]) + cp["fault"]
    pred_core_cond = max(cp["core"] + br_cond_ms, cp["cache_l2_l3"]) + cp["fault"]
    pred_core_all = max(cp["core"] + br_cond_ms + br_ind_ms, cp["cache_l2_l3"]) + cp["fault"]

    cg_bpr = w["cg_bytes"] / max(w["cg_rows"], 1)
    full_bpr = w["full_bytes"] / max(w["full_rows"], 1)
    bpr_ratio = cg_bpr / max(full_bpr, 1e-9)

    stage_sum_4t = sum(s["span_4t_ms"] for s in stages)
    unattributed_4t_ms = w["actual_4t_ms"] - stage_sum_4t

    pred_speedup_4t = w["actual_1t_ms"] / max(w["pred_4t_scale_ms"], 1e-6)
    act_speedup_4t = w["speedup_4t"]

    reasons = []
    if abs(w["err_1t_pct"]) > 25.0 or abs(w["err_4t_hw_pct"]) > 25.0 or abs(w["err_4t_scale_pct"]) > 25.0:
        if w["actual_1t_ms"] < 15.0:
            reasons.append(f"sub-15ms fixed Rayon/startup floor (act_1t={act1:.1f}ms, unattr_4t={unattributed_4t_ms:+.2f}ms)")
        if bpr_ratio > 1.25 or bpr_ratio < 0.80:
            reasons.append(f"slice skew: cg_bytes/row={cg_bpr:.0f} vs full_bytes/row={full_bpr:.0f} ({bpr_ratio:.2f}x)")
        if (br_cond_ms + br_ind_ms) / max(cp["core"], 1e-6) > 0.35:
            reasons.append(
                f"Callgrind toy BTB/predictor over-penalty: br={br_cond_ms+br_ind_ms:.1f}ms "
                f"(cond={br_cond_ms:.1f}, ind={br_ind_ms:.1f}) = {(br_cond_ms+br_ind_ms)/max(cp['core'],1e-6)*100:.0f}% of core; "
                f"core-only err={(pred_core_only-act1)/act1*100:+.1f}% vs core+br={(pred_core_all-act1)/act1*100:+.1f}%"
            )
        if w["alloc"]["peak_live_MB"] > 45.0 and w["err_1t_pct"] < -15.0:
            reasons.append(
                f"working set >45 MiB L3 ({w['alloc']['peak_live_MB']:.1f} MiB peak live, "
                f"{w['alloc']['total_alloc_MB']:.1f} MiB alloc churn): unloaded L3/DRAM underestimation"
            )
        if w["err_1t_pct"] < -15.0 and w["alloc"]["peak_live_MB"] <= 45.0:
            reasons.append("non-audited loop IPC lower than 4.0 dispatch ceiling or higher L3/DRAM latency")
        if abs(w["err_4t_scale_pct"]) > 25.0 and w["actual_4t_ms"] >= 15.0:
            reasons.append(
                f"4T scaling residual: actual speedup {act_speedup_4t:.2f}x vs pred {pred_speedup_4t:.2f}x "
                f"(f_ser={w['parallel']['f_ser']:.3f}, imb_4t={w['parallel']['imb_4t']:.3f})"
            )
        if not reasons:
            reasons.append("KVM host wall jitter / unmodeled cache-line BW contention")

    return {
        "id": w["id"],
        "family": w["family"],
        "cg_bytes_per_row": round(cg_bpr, 1),
        "full_bytes_per_row": round(full_bpr, 1),
        "bpr_ratio": round(bpr_ratio, 3),
        "br_cond_ms": round(br_cond_ms, 3),
        "br_ind_ms": round(br_ind_ms, 3),
        "br_over_core_pct": round((br_cond_ms + br_ind_ms) / max(cp["core"], 1e-6) * 100.0, 1),
        "err_1t_core_only_pct": round((pred_core_only - act1) / act1 * 100.0, 2),
        "err_1t_core_cond_pct": round((pred_core_cond - act1) / act1 * 100.0, 2),
        "err_1t_core_all_pct": round((pred_core_all - act1) / act1 * 100.0, 2),
        "act_speedup_4t": round(act_speedup_4t, 3),
        "pred_speedup_4t": round(pred_speedup_4t, 3),
        "stage_sum_4t_ms": round(stage_sum_4t, 3),
        "unattributed_4t_ms": round(unattributed_4t_ms, 3),
        "reasons": reasons,
    }


def main() -> None:
    rec = json.loads((IFACE_DIR / "freeze_receipt.json").read_text(encoding="utf-8"))
    fp = json.loads((IFACE_DIR / "frozen_physics.json").read_text(encoding="utf-8"))
    c = {k: float(v["value"]) for k, v in fp["constants"].items()}

    # Verify freeze integrity independently
    sha_ok = {
        "manifest.json": sha256(IFACE_DIR / "manifest.json") == rec["manifest_sha256"],
        "frozen_physics.json": sha256(IFACE_DIR / "frozen_physics.json") == rec["frozen_physics_sha256"],
        "core_audit.json": sha256(RESULTS_DIR / "core_audit.json") == rec["core_audit_sha256"],
        "probe-vm.tsv": sha256(REPO_ROOT / "research/distillate/results/probe-vm.tsv") == rec["probe_vm_sha256"],
        "probe-smt-alloc.json": sha256(REPO_ROOT / "research/distillate/results/probe-smt-alloc.json") == rec["probe_smt_alloc_sha256"],
    }
    assert all(sha_ok.values()), f"Freeze integrity violation: {sha_ok}"

    cal_orig = json.loads((RESULTS_DIR / "cal_results_original_stale_cache.json").read_text(encoding="utf-8"))
    cal_corr = json.loads((RESULTS_DIR / "cal_results.json").read_text(encoding="utf-8"))
    val = json.loads((RESULTS_DIR / "val_results.json").read_text(encoding="utf-8"))
    stages_by_wl = load_stage_attribution(RESULTS_DIR / "stage_attribution.tsv")
    purge = load_purge_delta(RESULTS_DIR / "purge_delta.tsv")

    cal_orig_w = {w["id"]: w for w in cal_orig["workloads"]}
    cal_corr_w = {w["id"]: w for w in cal_corr["workloads"]}
    val_ws = val["workloads"]

    # Stratifications of blind validation
    val_nontriv = [w for w in val_ws if w["actual_1t_ms"] >= 50.0]
    val_pipe = [w for w in val_ws if w["family"] == "pipe"]
    val_infer = [w for w in val_ws if w["family"] == "infer"]

    strat = {}
    for label, subset in [
        ("all_8", val_ws),
        ("nontrivial_ge_50ms", val_nontriv),
        ("pipe", val_pipe),
        ("infer", val_infer),
    ]:
        strat[label] = {
            "err_1t_hw": dist_stats(subset, "err_1t_pct"),
            "err_4t_hw": dist_stats(subset, "err_4t_hw_pct"),
            "err_2t_scale": dist_stats(subset, "err_2t_scale_pct"),
            "err_4t_scale": dist_stats(subset, "err_4t_scale_pct"),
        }

    cal_cmp = {
        "original_stale_cache": {
            "err_1t_hw": dist_stats(cal_orig["workloads"], "err_1t_pct"),
            "err_4t_hw": dist_stats(cal_orig["workloads"], "err_4t_hw_pct"),
            "err_2t_scale": dist_stats(cal_orig["workloads"], "err_2t_scale_pct"),
            "err_4t_scale": dist_stats(cal_orig["workloads"], "err_4t_scale_pct"),
        },
        "corrected_provenance_matched": {
            "err_1t_hw": dist_stats(cal_corr["workloads"], "err_1t_pct"),
            "err_4t_hw": dist_stats(cal_corr["workloads"], "err_4t_hw_pct"),
            "err_2t_scale": dist_stats(cal_corr["workloads"], "err_2t_scale_pct"),
            "err_4t_scale": dist_stats(cal_corr["workloads"], "err_4t_scale_pct"),
        },
    }

    val_diags = [mechanism_diag(w, c, stages_by_wl.get(w["id"], [])) for w in val_ws]
    cal_diags = [mechanism_diag(w, c, stages_by_wl.get(w["id"], [])) for w in cal_corr["workloads"]]

    audit = {
        "freeze_version": rec["version"],
        "freeze_sha_checks_pass": sha_ok,
        "calibration_comparison": cal_cmp,
        "validation_stratified": strat,
        "validation_diagnostics": val_diags,
        "calibration_diagnostics": cal_diags,
        "purge_delta": purge,
    }
    (RESULTS_DIR / "validation_audit.json").write_text(json.dumps(audit, indent=2) + "\n", encoding="utf-8")

    # Build readable markdown audit report
    md = [
        "# Stage 2 Independent Validation Audit (`v2.1.0-cfar`)",
        "",
        f"Freeze integrity: **5/5 SHA-256 checks passed** (`frozen_physics_sha256={rec['frozen_physics_sha256'][:16]}…`, `manifest_sha256={rec['manifest_sha256'][:16]}…`). Zero refitting performed.",
        "",
        "## 1. Original vs Corrected Calibration Scores (Stale 50-Row `cal_syn_wide_infer` Cache Fix)",
        "",
        "C2a's calibration run reused a stale 50-row `cg.iface.cal_syn_wide_infer.out` after `manifest.json` raised `cg_limit` to `200`. Fixing ONLY cache provenance hygiene (zero model or constant edits):",
        "",
        "| Workload | Orig 1T Err | Corr 1T Err | Orig 4T HW Err | Corr 4T HW Err | Orig 4T Scale Err | Corr 4T Scale Err |",
        "|---|---:|---:|---:|---:|---:|---:|",
    ]
    for w in cal_corr["workloads"]:
        o = cal_orig_w[w["id"]]
        md.append(
            f"| `{w['id']}` | {o['err_1t_pct']:+.2f}% | {w['err_1t_pct']:+.2f}% | "
            f"{o['err_4t_hw_pct']:+.2f}% | {w['err_4t_hw_pct']:+.2f}% | "
            f"{o['err_4t_scale_pct']:+.2f}% | {w['err_4t_scale_pct']:+.2f}% |"
        )
    md += [
        "",
        "| Calibration Summary | P50 Abs | P75 Abs | Max Abs | Median Signed | Worst |",
        "|---|---:|---:|---:|---:|---|",
    ]
    for label, d in [("Orig (stale 50-row)", cal_cmp["original_stale_cache"]), ("Corrected (200-row)", cal_cmp["corrected_provenance_matched"])]:
        for mk in ("err_1t_hw", "err_4t_hw", "err_2t_scale", "err_4t_scale"):
            s = d[mk]
            md.append(f"| {label} `{mk}` | {s['p50_abs_pct']:.2f}% | {s['p75_abs_pct']:.2f}% | {s['max_abs_pct']:.2f}% | {s['median_signed_pct']:+.2f}% | `{s['worst_id']}` ({s['worst_err_pct']:+.2f}%) |")

    md += [
        "",
        "## 2. Full Per-Workload Blind Unseen Validation (All 8 Workloads)",
        "",
        "| Workload | Family | 1T Act (ms) | 1T Pred HW | 1T Err (ms / %) | 2T Act | 2T Pred Sc | 2T Err | 4T Act | 4T Pred HW (Err) | 4T Pred Sc (Err) | Speedup Act/Pred | `f_ser` | `imb_4t` | Alloc MB (Peak / Ratio) |",
        "|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|",
    ]
    for w in val_ws:
        d1 = w["pred_1t_ms"] - w["actual_1t_ms"]
        ps = w["actual_1t_ms"] / max(w["pred_4t_scale_ms"], 1e-6)
        md.append(
            f"| `{w['id']}` | {w['family']} | {w['actual_1t_ms']:.1f} | {w['pred_1t_ms']:.1f} | "
            f"{d1:+.1f} / {w['err_1t_pct']:+.1f}% | {w['actual_2t_ms']:.1f} | {w['pred_2t_scale_ms']:.1f} | "
            f"{w['err_2t_scale_pct']:+.1f}% | {w['actual_4t_ms']:.1f} | "
            f"{w['pred_4t_hw_ms']:.1f} ({w['err_4t_hw_pct']:+.1f}%) | "
            f"{w['pred_4t_scale_ms']:.1f} ({w['err_4t_scale_pct']:+.1f}%) | "
            f"{w['speedup_4t']:.2f}x / {ps:.2f}x | {w['parallel']['f_ser']:.3f} | {w['parallel']['imb_4t']:.3f} | "
            f"{w['alloc']['total_alloc_MB']:.1f} ({w['alloc']['peak_live_MB']:.1f} / {w['alloc']['alloc_ratio']:.1f}x) |"
        )

    md += [
        "",
        "## 3. Stratified Blind Validation Distributions",
        "",
        "| Stratum | Metric | `n` | P50 Abs | P75 Abs | P90 Abs | Max Abs | Median Signed | Mean Signed | Worst |",
        "|---|---|---:|---:|---:|---:|---:|---:|---:|---|",
    ]
    for label, d in strat.items():
        for mk in ("err_1t_hw", "err_4t_hw", "err_2t_scale", "err_4t_scale"):
            s = d[mk]
            md.append(
                f"| `{label}` | `{mk}` | {s['n']} | {s['p50_abs_pct']:.2f}% | {s['p75_abs_pct']:.2f}% | "
                f"{s['p90_abs_pct']:.2f}% | {s['max_abs_pct']:.2f}% | {s['median_signed_pct']:+.2f}% | "
                f"{s['mean_signed_pct']:+.2f}% | `{s['worst_id']}` ({s['worst_err_pct']:+.2f}%) |"
            )

    md += [
        "",
        "## 4. Mechanism-Level Diagnostic Audit (Read-Only, Zero Refitting)",
        "",
        "| Workload | `cg` B/row | `full` B/row | Ratio | `br_cond` ms | `br_ind` ms | `br/core` | Err Core-Only | Err Core+Cond | Err Core+All | Unattr 4T ms | Primary Root Cause(s) |",
        "|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|",
    ]
    for d in val_diags:
        reason_str = "; ".join(d["reasons"]) if d["reasons"] else "within ±25%"
        md.append(
            f"| `{d['id']}` | {d['cg_bytes_per_row']:.0f} | {d['full_bytes_per_row']:.0f} | {d['bpr_ratio']:.2f}x | "
            f"{d['br_cond_ms']:.1f} | {d['br_ind_ms']:.1f} | {d['br_over_core_pct']:.0f}% | "
            f"{d['err_1t_core_only_pct']:+.1f}% | {d['err_1t_core_cond_pct']:+.1f}% | {d['err_1t_core_all_pct']:+.1f}% | "
            f"{d['unattributed_4t_ms']:+.2f} | {reason_str} |"
        )

    (RESULTS_DIR / "validation_audit.md").write_text("\n".join(md) + "\n", encoding="utf-8")
    print(f"Wrote {RESULTS_DIR / 'validation_audit.md'} and validation_audit.json")


if __name__ == "__main__":
    main()
