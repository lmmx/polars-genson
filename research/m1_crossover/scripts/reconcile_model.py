#!/usr/bin/env python3
"""Reconcile M1 crossover forecasts against actual op counts, Callgrind Ir, timings, and allocs.

Compares four columns per benchmark workload/arm:
  (A) Original 0468d61 model forecasts (-62.3% sitelinks, -14.9% claims)
  (B) Constructor-first 39-op CostVocab forecasts (constructor_pricing.json)
  (C) Actual measured op counts (crossover_counters.json) priced via UNMODIFIED frozen_model.json v2.0.0
  (D) Actual VM measurements (crossover_callgrind.json Ir, crossover_timings.json 1T/4T, crossover_allocs.json MB)

NEVER modifies frozen_model.json.
"""

from __future__ import annotations

import hashlib
import json
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[3]
M1_DIR = REPO_ROOT / "research" / "m1_crossover"
DATA_DIR = M1_DIR / "data"
FROZEN_PATH = M1_DIR / "cost_model_ref" / "frozen_model.json"
EXPECTED_FROZEN_SHA = "023c6a64dbff80ad9a926de892c11ac4665b6fb78fdff1f4390ab8aa8c5c4924"


def sha256_file(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def price_counters(counters: dict[str, int], prices: dict[str, dict]) -> dict:
    ir = 0.0
    dlm = 0.0
    alloc_bytes = 0.0
    ns_1t = 0.0
    unpriced: dict[str, int] = {}
    breakdown: dict[str, float] = {}
    for name, count in counters.items():
        if count == 0:
            continue
        p = prices.get(name)
        if p is None:
            unpriced[name] = count
            continue
        c_ir = count * float(p.get("ir", 0.0))
        ir += c_ir
        dlm += count * float(p.get("dlm", 0.0))
        alloc_bytes += count * float(p.get("alloc_bytes", 0.0))
        ns_1t += count * float(p.get("ns_1t", 0.0))
        breakdown[name] = round(c_ir, 1)
    top_ops = sorted(breakdown.items(), key=lambda kv: -kv[1])[:8]
    return {
        "priced_ir": round(ir),
        "priced_dlm": round(dlm),
        "priced_alloc_mb": round(alloc_bytes / (1024 * 1024), 2),
        "priced_ms_1t": round(ns_1t / 1e6, 3),
        "unpriced_counters": unpriced,
        "top_ir_ops": top_ops,
    }


def pct_delta(cand: float, base: float) -> float | None:
    if base == 0:
        return None
    return round((cand - base) / base * 100.0, 2)


def main() -> int:
    actual_sha = sha256_file(FROZEN_PATH)
    if actual_sha != EXPECTED_FROZEN_SHA:
        raise SystemExit(
            f"frozen_model.json SHA mismatch! got={actual_sha} expected={EXPECTED_FROZEN_SHA}"
        )
    frozen = json.loads(FROZEN_PATH.read_text())
    prices = frozen["primitive_prices"]

    cp = json.loads((DATA_DIR / "constructor_pricing.json").read_text())
    timings = json.loads((DATA_DIR / "crossover_timings.json").read_text())
    counters = json.loads((DATA_DIR / "crossover_counters.json").read_text())
    allocs = json.loads((DATA_DIR / "crossover_allocs.json").read_text())
    cg = json.loads((DATA_DIR / "crossover_callgrind.json").read_text())
    parity = json.loads((DATA_DIR / "crossover_parity.json").read_text())

    # Price every workload/arm from actual measured counters
    priced_actual: dict = {}
    for key, arms in counters.items():
        priced_actual[key] = {}
        for arm, rec in arms.items():
            priced_actual[key][arm] = price_counters(rec.get("counters", {}), prices)

    # Build headline reconciliation table matching (A) 0468d61, (B) constructor-first, (C) actual counters priced, (D) measured VM
    reconciliations = []
    for key in sorted(timings["workloads"].keys()):
        t_1t = timings["workloads"][key]["1T"]
        t_4t = timings["workloads"][key]["4T"]
        base_1t = t_1t["baseline"]["wall_ms"]["median"]
        base_4t = t_4t["baseline"]["wall_ms"]["median"]
        base_cg = cg.get(key, {}).get("baseline", {}).get("Ir")
        base_priced = priced_actual.get(key, {}).get("baseline", {}).get("priced_ir")
        base_alloc_mb = (
            allocs.get(key, {}).get("baseline", {}).get("total_bytes", 0) / (1024 * 1024)
        )

        entry = {
            "key": key,
            "baseline": {
                "wall_1t_ms": base_1t,
                "wall_4t_ms": base_4t,
                "callgrind_ir": base_cg,
                "priced_ir_from_actual_counters": base_priced,
                "alloc_mb": round(base_alloc_mb, 2),
                "ir_model_over_actual_ratio": (
                    round(base_priced / base_cg, 3) if (base_cg and base_priced) else None
                ),
            },
            "arms": {},
        }
        for arm in t_1t:
            if arm == "baseline":
                continue
            cand_1t = t_1t[arm]["wall_ms"]["median"]
            cand_4t = t_4t[arm]["wall_ms"]["median"]
            cand_cg = cg.get(key, {}).get(arm, {}).get("Ir")
            cand_priced = priced_actual.get(key, {}).get(arm, {}).get("priced_ir")
            cand_alloc_b = allocs.get(key, {}).get(arm, {}).get("total_bytes")
            cand_alloc_mb = (
                round(cand_alloc_b / (1024 * 1024), 2) if cand_alloc_b is not None else None
            )
            entry["arms"][arm] = {
                "wall_1t_ms": cand_1t,
                "wall_1t_delta_pct": pct_delta(cand_1t, base_1t),
                "wall_4t_ms": cand_4t,
                "wall_4t_delta_pct": pct_delta(cand_4t, base_4t),
                "callgrind_ir": cand_cg,
                "callgrind_ir_delta_pct": (
                    pct_delta(cand_cg, base_cg) if (cand_cg and base_cg) else None
                ),
                "priced_ir_from_actual_counters": cand_priced,
                "priced_ir_delta_pct": (
                    pct_delta(cand_priced, base_priced) if (cand_priced and base_priced) else None
                ),
                "alloc_mb": cand_alloc_mb,
                "alloc_mb_delta_pct": (
                    pct_delta(cand_alloc_mb, base_alloc_mb)
                    if (cand_alloc_mb is not None and base_alloc_mb > 0)
                    else None
                ),
                "ir_model_over_actual_ratio": (
                    round(cand_priced / cand_cg, 3) if (cand_cg and cand_priced) else None
                ),
                "m1_counters": {
                    k: v
                    for k, v in counters[key][arm].get("counters", {}).items()
                    if k.startswith("m1_") and v > 0
                },
                "unpriced_counters": priced_actual[key][arm]["unpriced_counters"],
            }
        reconciliations.append(entry)

    cp_map = {c["candidate"]: c for c in cp["comparisons"]}
    headline_comparison = [
        {
            "label": "c0_labels_forced (m1_early_allow_empty)",
            "orig_0468d61_forecast_ir_delta_pct": None,
            "constructor_first_forecast_ir_delta_pct": cp_map["m1_s1_c0_labels_forced"]["ir_delta_pct"],
            "actual_counters_priced_ir_delta_pct": next(
                r for r in reconciliations if r["key"] == "infer:c0_labels_forced"
            )["arms"]["m1_early_allow_empty"]["priced_ir_delta_pct"],
            "actual_callgrind_ir_delta_pct": next(
                r for r in reconciliations if r["key"] == "infer:c0_labels_forced"
            )["arms"]["m1_early_allow_empty"]["callgrind_ir_delta_pct"],
            "actual_wall_1t_delta_pct": next(
                r for r in reconciliations if r["key"] == "infer:c0_labels_forced"
            )["arms"]["m1_early_allow_empty"]["wall_1t_delta_pct"],
            "actual_wall_4t_delta_pct": next(
                r for r in reconciliations if r["key"] == "infer:c0_labels_forced"
            )["arms"]["m1_early_allow_empty"]["wall_4t_delta_pct"],
            "actual_alloc_mb_delta_pct": next(
                r for r in reconciliations if r["key"] == "infer:c0_labels_forced"
            )["arms"]["m1_early_allow_empty"]["alloc_mb_delta_pct"],
        },
        {
            "label": "c0_labels_forced cold_pipe (m1_early_allow_empty)",
            "orig_0468d61_forecast_ir_delta_pct": None,
            "constructor_first_forecast_ir_delta_pct": cp_map["cold_pipe_m1_s1_c0_labels_forced"]["ir_delta_pct"],
            "actual_counters_priced_ir_delta_pct": next(
                r for r in reconciliations if r["key"] == "cold_pipe:c0_labels_forced"
            )["arms"]["m1_early_allow_empty"]["priced_ir_delta_pct"],
            "actual_callgrind_ir_delta_pct": next(
                r for r in reconciliations if r["key"] == "cold_pipe:c0_labels_forced"
            )["arms"]["m1_early_allow_empty"]["callgrind_ir_delta_pct"],
            "actual_wall_1t_delta_pct": next(
                r for r in reconciliations if r["key"] == "cold_pipe:c0_labels_forced"
            )["arms"]["m1_early_allow_empty"]["wall_1t_delta_pct"],
            "actual_wall_4t_delta_pct": next(
                r for r in reconciliations if r["key"] == "cold_pipe:c0_labels_forced"
            )["arms"]["m1_early_allow_empty"]["wall_4t_delta_pct"],
            "actual_alloc_mb_delta_pct": next(
                r for r in reconciliations if r["key"] == "cold_pipe:c0_labels_forced"
            )["arms"]["m1_early_allow_empty"]["alloc_mb_delta_pct"],
        },
        {
            "label": "c0_sitelinks_forced (m1_forced_dag)",
            "orig_0468d61_forecast_ir_delta_pct": -62.3,
            "constructor_first_forecast_ir_delta_pct": cp_map["m1_r2_memoized_c0_sitelinks_direct_dag_bypass"]["ir_delta_pct"],
            "actual_counters_priced_ir_delta_pct": next(
                r for r in reconciliations if r["key"] == "infer:c0_sitelinks_forced"
            )["arms"]["m1_forced_dag"]["priced_ir_delta_pct"],
            "actual_callgrind_ir_delta_pct": next(
                r for r in reconciliations if r["key"] == "infer:c0_sitelinks_forced"
            )["arms"]["m1_forced_dag"]["callgrind_ir_delta_pct"],
            "actual_wall_1t_delta_pct": next(
                r for r in reconciliations if r["key"] == "infer:c0_sitelinks_forced"
            )["arms"]["m1_forced_dag"]["wall_1t_delta_pct"],
            "actual_wall_4t_delta_pct": next(
                r for r in reconciliations if r["key"] == "infer:c0_sitelinks_forced"
            )["arms"]["m1_forced_dag"]["wall_4t_delta_pct"],
            "actual_alloc_mb_delta_pct": next(
                r for r in reconciliations if r["key"] == "infer:c0_sitelinks_forced"
            )["arms"]["m1_forced_dag"]["alloc_mb_delta_pct"],
        },
        {
            "label": "c0_sitelinks_forced (m1_sem_corr, SEGREGATED)",
            "orig_0468d61_forecast_ir_delta_pct": -62.3,
            "constructor_first_forecast_ir_delta_pct": cp_map["m1_r3_segregated_semcorr_postmerge_sitelinks"]["ir_delta_pct"],
            "actual_counters_priced_ir_delta_pct": next(
                r for r in reconciliations if r["key"] == "infer:c0_sitelinks_forced"
            )["arms"]["m1_sem_corr"]["priced_ir_delta_pct"],
            "actual_callgrind_ir_delta_pct": next(
                r for r in reconciliations if r["key"] == "infer:c0_sitelinks_forced"
            )["arms"]["m1_sem_corr"]["callgrind_ir_delta_pct"],
            "actual_wall_1t_delta_pct": next(
                r for r in reconciliations if r["key"] == "infer:c0_sitelinks_forced"
            )["arms"]["m1_sem_corr"]["wall_1t_delta_pct"],
            "actual_wall_4t_delta_pct": next(
                r for r in reconciliations if r["key"] == "infer:c0_sitelinks_forced"
            )["arms"]["m1_sem_corr"]["wall_4t_delta_pct"],
            "actual_alloc_mb_delta_pct": None,
        },
        {
            "label": "cold_pipe:c0_sitelinks_forced (m1_forced_dag)",
            "orig_0468d61_forecast_ir_delta_pct": None,
            "constructor_first_forecast_ir_delta_pct": None,
            "actual_counters_priced_ir_delta_pct": next(
                r for r in reconciliations if r["key"] == "cold_pipe:c0_sitelinks_forced"
            )["arms"]["m1_forced_dag"]["priced_ir_delta_pct"],
            "actual_callgrind_ir_delta_pct": next(
                r for r in reconciliations if r["key"] == "cold_pipe:c0_sitelinks_forced"
            )["arms"]["m1_forced_dag"]["callgrind_ir_delta_pct"],
            "actual_wall_1t_delta_pct": next(
                r for r in reconciliations if r["key"] == "cold_pipe:c0_sitelinks_forced"
            )["arms"]["m1_forced_dag"]["wall_1t_delta_pct"],
            "actual_wall_4t_delta_pct": next(
                r for r in reconciliations if r["key"] == "cold_pipe:c0_sitelinks_forced"
            )["arms"]["m1_forced_dag"]["wall_4t_delta_pct"],
            "actual_alloc_mb_delta_pct": next(
                r for r in reconciliations if r["key"] == "cold_pipe:c0_sitelinks_forced"
            )["arms"]["m1_forced_dag"]["alloc_mb_delta_pct"],
        },
        {
            "label": "c0_descriptions_forced (m1_early_allow_empty)",
            "orig_0468d61_forecast_ir_delta_pct": None,
            "constructor_first_forecast_ir_delta_pct": None,
            "actual_counters_priced_ir_delta_pct": next(
                r for r in reconciliations if r["key"] == "infer:c0_descriptions_forced"
            )["arms"]["m1_early_allow_empty"]["priced_ir_delta_pct"],
            "actual_callgrind_ir_delta_pct": next(
                r for r in reconciliations if r["key"] == "infer:c0_descriptions_forced"
            )["arms"]["m1_early_allow_empty"]["callgrind_ir_delta_pct"],
            "actual_wall_1t_delta_pct": next(
                r for r in reconciliations if r["key"] == "infer:c0_descriptions_forced"
            )["arms"]["m1_early_allow_empty"]["wall_1t_delta_pct"],
            "actual_wall_4t_delta_pct": next(
                r for r in reconciliations if r["key"] == "infer:c0_descriptions_forced"
            )["arms"]["m1_early_allow_empty"]["wall_4t_delta_pct"],
            "actual_alloc_mb_delta_pct": next(
                r for r in reconciliations if r["key"] == "infer:c0_descriptions_forced"
            )["arms"]["m1_early_allow_empty"]["alloc_mb_delta_pct"],
        },
        {
            "label": "c0_descriptions_forced (m1_early_strict)",
            "orig_0468d61_forecast_ir_delta_pct": None,
            "constructor_first_forecast_ir_delta_pct": None,
            "actual_counters_priced_ir_delta_pct": next(
                r for r in reconciliations if r["key"] == "infer:c0_descriptions_forced"
            )["arms"]["m1_early_strict"]["priced_ir_delta_pct"],
            "actual_callgrind_ir_delta_pct": next(
                r for r in reconciliations if r["key"] == "infer:c0_descriptions_forced"
            )["arms"]["m1_early_strict"]["callgrind_ir_delta_pct"],
            "actual_wall_1t_delta_pct": next(
                r for r in reconciliations if r["key"] == "infer:c0_descriptions_forced"
            )["arms"]["m1_early_strict"]["wall_1t_delta_pct"],
            "actual_wall_4t_delta_pct": next(
                r for r in reconciliations if r["key"] == "infer:c0_descriptions_forced"
            )["arms"]["m1_early_strict"]["wall_4t_delta_pct"],
            "actual_alloc_mb_delta_pct": next(
                r for r in reconciliations if r["key"] == "infer:c0_descriptions_forced"
            )["arms"]["m1_early_strict"]["alloc_mb_delta_pct"],
        },
        {
            "label": "late_incompat_last_row (m1_early_allow_empty)",
            "orig_0468d61_forecast_ir_delta_pct": None,
            "constructor_first_forecast_ir_delta_pct": None,
            "actual_counters_priced_ir_delta_pct": next(
                r for r in reconciliations if r["key"] == "infer:late_incompat_last_row"
            )["arms"]["m1_early_allow_empty"]["priced_ir_delta_pct"],
            "actual_callgrind_ir_delta_pct": next(
                r for r in reconciliations if r["key"] == "infer:late_incompat_last_row"
            )["arms"]["m1_early_allow_empty"]["callgrind_ir_delta_pct"],
            "actual_wall_1t_delta_pct": next(
                r for r in reconciliations if r["key"] == "infer:late_incompat_last_row"
            )["arms"]["m1_early_allow_empty"]["wall_1t_delta_pct"],
            "actual_wall_4t_delta_pct": next(
                r for r in reconciliations if r["key"] == "infer:late_incompat_last_row"
            )["arms"]["m1_early_allow_empty"]["wall_4t_delta_pct"],
            "actual_alloc_mb_delta_pct": next(
                r for r in reconciliations if r["key"] == "infer:late_incompat_last_row"
            )["arms"]["m1_early_allow_empty"]["alloc_mb_delta_pct"],
        },
        {
            "label": "c0_claims_prod (M1-C STOPPED at pricing gate)",
            "orig_0468d61_forecast_ir_delta_pct": -14.87,
            "constructor_first_forecast_ir_delta_pct": cp_map["m1_c_claims_constructor_first_identical_input"]["ir_delta_pct"],
            "actual_counters_priced_ir_delta_pct": None,
            "actual_callgrind_ir_delta_pct": None,
            "actual_wall_1t_delta_pct": next(
                r for r in reconciliations if r["key"] == "infer:c0_claims_prod"
            )["arms"]["m1_both_allow_empty"]["wall_1t_delta_pct"],
            "actual_wall_4t_delta_pct": next(
                r for r in reconciliations if r["key"] == "infer:c0_claims_prod"
            )["arms"]["m1_both_allow_empty"]["wall_4t_delta_pct"],
            "actual_alloc_mb_delta_pct": next(
                r for r in reconciliations if r["key"] == "infer:c0_claims_prod"
            )["arms"]["m1_both_allow_empty"]["alloc_mb_delta_pct"],
        },
    ]

    # Break-even & model calibration diagnostics (directly from measured JSONs; NO model tuning)
    def get_cg(key: str, arm: str) -> int:
        return int(cg[key][arm]["Ir"])

    def get_w1(key: str, arm: str) -> float:
        return float(timings["workloads"][key]["1T"][arm]["wall_ms"]["median"])

    def get_cnt(key: str, arm: str, name: str) -> int:
        return int(counters[key][arm]["counters"].get(name, 0))

    # 1. Fallback-rate break-even p* = gain_admit / (gain_admit + cost_fallback)
    # Using c0_labels_forced (real Wikidata) and late_incompat_last_row (2000x50 worst-case)
    lbl_gain_ir = get_cg("infer:c0_labels_forced", "baseline") - get_cg(
        "infer:c0_labels_forced", "m1_early_allow_empty"
    )
    lbl_gain_w1 = get_w1("infer:c0_labels_forced", "baseline") - get_w1(
        "infer:c0_labels_forced", "m1_early_allow_empty"
    )
    # If c0_labels_forced itself fell back at the very last row, it pays its full Pass-1 scan (m1_early_allow_empty Ir)
    # before replaying baseline (exact empirical check from late_incompat_last_row: pass1 ~ admit_ir).
    lbl_pass1_ir = get_cg("infer:c0_labels_forced", "m1_early_allow_empty")
    lbl_pass1_w1 = get_w1("infer:c0_labels_forced", "m1_early_allow_empty")
    lbl_p_star_ir = round(lbl_gain_ir / (lbl_gain_ir + lbl_pass1_ir), 4)
    lbl_p_star_w1 = round(lbl_gain_w1 / (lbl_gain_w1 + lbl_pass1_w1), 4)

    # Compare against c0_labels_forced under m1_forced_dag as the stronger baseline!
    lbl_vs_dag_gain_ir = get_cg("infer:c0_labels_forced", "m1_forced_dag") - get_cg(
        "infer:c0_labels_forced", "m1_early_allow_empty"
    )
    lbl_vs_dag_p_star_ir = round(lbl_vs_dag_gain_ir / (lbl_vs_dag_gain_ir + lbl_pass1_ir), 4)

    # Empirical late_incompat_last_row (1,999x50 + 1 incompatible) & synth_wide_forced_str
    late_fb_penalty_ir = get_cg("infer:late_incompat_last_row", "m1_early_allow_empty") - get_cg(
        "infer:late_incompat_last_row", "baseline"
    )
    late_fb_penalty_w1 = get_w1("infer:late_incompat_last_row", "m1_early_allow_empty") - get_w1(
        "infer:late_incompat_last_row", "baseline"
    )
    synth_gain_ir = get_cg("infer:synth_wide_forced_str", "baseline") - get_cg(
        "infer:synth_wide_forced_str", "m1_early_allow_empty"
    )
    synth_gain_w1 = get_w1("infer:synth_wide_forced_str", "baseline") - get_w1(
        "infer:synth_wide_forced_str", "m1_early_allow_empty"
    )
    # Scale late_incompat_last_row penalty per entry to synth_wide_forced_str (400k entries vs 99,951 entries)
    late_entries = get_cnt("infer:late_incompat_last_row", "m1_early_allow_empty", "m1_admit_entry")
    late_ir_per_entry = round(late_fb_penalty_ir / max(late_entries, 1), 2)
    lbl_entries = get_cnt("infer:c0_labels_forced", "m1_early_allow_empty", "m1_admit_entry")
    lbl_ir_per_entry = round(lbl_pass1_ir / max(lbl_entries, 1), 2)
    synth_entries = get_cnt("infer:synth_wide_forced_str", "m1_early_allow_empty", "m1_admit_entry")
    synth_pass1_ir = get_cg("infer:synth_wide_forced_str", "m1_early_allow_empty")
    synth_ir_per_entry = round(synth_pass1_ir / max(synth_entries, 1), 2)
    synth_p_star_ir = round(synth_gain_ir / (synth_gain_ir + synth_pass1_ir), 4)
    synth_p_star_w1 = round(synth_gain_w1 / (synth_gain_w1 + get_w1("infer:synth_wide_forced_str", "m1_early_allow_empty")), 4)

    # Row-0 reject overhead (c0_sitelinks_forced & early_incompat_row0)
    early_rej_w1_ms = round(
        get_w1("infer:early_incompat_row0", "m1_early_allow_empty")
        - get_w1("infer:early_incompat_row0", "baseline"),
        4,
    )
    sitelinks_rej_ir = get_cg("infer:c0_sitelinks_forced", "m1_early_allow_empty") - get_cg(
        "infer:c0_sitelinks_forced", "baseline"
    )

    # c0_descriptions_forced strict vs allow_empty fallback break-even (4 empty rows out of 10,000!)
    desc_allow_ir = get_cg("infer:c0_descriptions_forced", "m1_early_allow_empty")
    desc_strict_ir = get_cg("infer:c0_descriptions_forced", "m1_early_strict")
    desc_base_ir = get_cg("infer:c0_descriptions_forced", "baseline")

    # 2. cold_pipe E2E dilution ratios
    lbl_norm_ir = get_cg("cold_pipe:c0_labels_forced", "baseline") - get_cg(
        "infer:c0_labels_forced", "baseline"
    )
    lbl_norm_ir_early = get_cg("cold_pipe:c0_labels_forced", "m1_early_allow_empty") - get_cg(
        "infer:c0_labels_forced", "m1_early_allow_empty"
    )
    sl_norm_ir = get_cg("cold_pipe:c0_sitelinks_forced", "baseline") - get_cg(
        "infer:c0_sitelinks_forced", "baseline"
    )
    sl_norm_ir_dag = get_cg("cold_pipe:c0_sitelinks_forced", "m1_forced_dag") - get_cg(
        "infer:c0_sitelinks_forced", "m1_forced_dag"
    )

    # 3. Callgrind vs frozen_model.json v2.0.0 ratio across all Callgrind targets
    model_vs_cg_ratios = []
    for key, arms in sorted(cg.items()):
        for arm, rec in arms.items():
            actual_ir = int(rec["Ir"])
            priced_ir = priced_actual.get(key, {}).get(arm, {}).get("priced_ir")
            model_vs_cg_ratios.append(
                {
                    "key": key,
                    "arm": arm,
                    "callgrind_ir": actual_ir,
                    "priced_ir_from_actual_counters": priced_ir,
                    "model_over_callgrind": (
                        round(priced_ir / actual_ir, 4) if priced_ir else None
                    ),
                    "error_pct": (
                        round((priced_ir - actual_ir) / actual_ir * 100.0, 2)
                        if priced_ir
                        else None
                    ),
                }
            )

    # Direct comparison against 0468d61 ref_c0_sitelinks_forced_7b97888 (15.03B Ir for 10k rows)
    sl_0468d61_forecast_ir = cp_map["m1_r2_memoized_c0_sitelinks_direct_dag_bypass"]["base_ir"]
    sl_actual_10k_ir = get_cg("infer:c0_sitelinks_forced", "baseline")

    break_even_analysis = {
        "m1_early_map_fallback_break_even": {
            "c0_labels_forced_vs_baseline": {
                "gain_ir": lbl_gain_ir,
                "worst_case_pass1_cost_ir": lbl_pass1_ir,
                "p_star_ir": lbl_p_star_ir,
                "gain_1t_ms": round(lbl_gain_w1, 4),
                "worst_case_pass1_1t_ms": round(lbl_pass1_w1, 4),
                "p_star_1t_ms": lbl_p_star_w1,
                "admit_entries": lbl_entries,
                "total_pass1_ir_per_entry": lbl_ir_per_entry,
            },
            "c0_labels_forced_vs_m1_forced_dag": {
                "gain_ir": lbl_vs_dag_gain_ir,
                "worst_case_pass1_cost_ir": lbl_pass1_ir,
                "p_star_ir": lbl_vs_dag_p_star_ir,
            },
            "synth_wide_forced_str_vs_baseline": {
                "gain_ir": synth_gain_ir,
                "worst_case_pass1_cost_ir": synth_pass1_ir,
                "p_star_ir": synth_p_star_ir,
                "p_star_1t_ms": synth_p_star_w1,
                "admit_entries": synth_entries,
                "total_pass1_ir_per_entry": synth_ir_per_entry,
            },
            "late_incompat_last_row_measured": {
                "admit_entries_before_reject": late_entries,
                "penalty_ir": late_fb_penalty_ir,
                "penalty_ir_pct": pct_delta(
                    get_cg("infer:late_incompat_last_row", "m1_early_allow_empty"),
                    get_cg("infer:late_incompat_last_row", "baseline"),
                ),
                "penalty_ir_per_entry": late_ir_per_entry,
                "penalty_1t_ms": round(late_fb_penalty_w1, 4),
                "penalty_1t_pct": pct_delta(
                    get_w1("infer:late_incompat_last_row", "m1_early_allow_empty"),
                    get_w1("infer:late_incompat_last_row", "baseline"),
                ),
            },
            "early_reject_row0": {
                "early_incompat_row0_delta_1t_ms": early_rej_w1_ms,
                "c0_sitelinks_row0_reject_delta_ir": sitelinks_rej_ir,
                "c0_sitelinks_row0_reject_delta_pct": pct_delta(
                    get_cg("infer:c0_sitelinks_forced", "m1_early_allow_empty"),
                    sl_actual_10k_ir,
                ),
            },
            "c0_descriptions_4_empty_rows_effect": {
                "baseline_ir": desc_base_ir,
                "allow_empty_ir": desc_allow_ir,
                "allow_empty_delta_pct": pct_delta(desc_allow_ir, desc_base_ir),
                "strict_ir": desc_strict_ir,
                "strict_delta_pct": pct_delta(desc_strict_ir, desc_base_ir),
                "strict_minus_allow_empty_ir": desc_strict_ir - desc_allow_ir,
            },
        },
        "cold_pipe_e2e_dilution": {
            "c0_labels_forced": {
                "norm_conform_ir_baseline": lbl_norm_ir,
                "norm_conform_ir_m1_early": lbl_norm_ir_early,
                "infer_ir_delta_pct_early": pct_delta(
                    get_cg("infer:c0_labels_forced", "m1_early_allow_empty"),
                    get_cg("infer:c0_labels_forced", "baseline"),
                ),
                "cold_pipe_ir_delta_pct_early": pct_delta(
                    get_cg("cold_pipe:c0_labels_forced", "m1_early_allow_empty"),
                    get_cg("cold_pipe:c0_labels_forced", "baseline"),
                ),
                "norm_share_of_baseline_pct": round(
                    lbl_norm_ir / get_cg("cold_pipe:c0_labels_forced", "baseline") * 100.0, 2
                ),
                "norm_share_of_m1_early_pct": round(
                    lbl_norm_ir_early / get_cg("cold_pipe:c0_labels_forced", "m1_early_allow_empty") * 100.0, 2
                ),
            },
            "c0_sitelinks_forced": {
                "norm_conform_ir_baseline": sl_norm_ir,
                "norm_conform_ir_m1_forced_dag": sl_norm_ir_dag,
                "infer_ir_delta_pct_dag": pct_delta(
                    get_cg("infer:c0_sitelinks_forced", "m1_forced_dag"),
                    sl_actual_10k_ir,
                ),
                "cold_pipe_ir_delta_pct_dag": pct_delta(
                    get_cg("cold_pipe:c0_sitelinks_forced", "m1_forced_dag"),
                    get_cg("cold_pipe:c0_sitelinks_forced", "baseline"),
                ),
                "norm_share_of_baseline_pct": round(
                    sl_norm_ir / get_cg("cold_pipe:c0_sitelinks_forced", "baseline") * 100.0, 2
                ),
                "norm_share_of_m1_dag_pct": round(
                    sl_norm_ir_dag / get_cg("cold_pipe:c0_sitelinks_forced", "m1_forced_dag") * 100.0, 2
                ),
            },
        },
        "sitelinks_0468d61_slice_resolution": {
            "frozen_model_10k_forecast_ir": round(sl_0468d61_forecast_ir),
            "measured_10k_callgrind_ir": sl_actual_10k_ir,
            "error_pct": round((sl_0468d61_forecast_ir - sl_actual_10k_ir) / sl_actual_10k_ir * 100.0, 2),
            "note": "0468d61's 2.014B Ir Callgrind came from its 500-row slice (corpora_manifest.json:88 callgrind_rows=500), NOT full 10,000 rows! Full 10k-row Callgrind matches frozen_model.json v2.0.0 within +1.34%.",
        },
        "model_vs_callgrind_ratios": model_vs_cg_ratios,
    }

    out = {
        "schema_version": 2,
        "frozen_model_sha256": actual_sha,
        "frozen_model_unmodified": True,
        "parity_mismatches": len(parity["mismatches"]),
        "sem_corr_deltas": parity["sem_corr_deltas"],
        "headline_comparison": headline_comparison,
        "break_even_analysis": break_even_analysis,
        "reconciliations": reconciliations,
    }
    out_path = DATA_DIR / "model_vs_actual.json"
    out_path.write_text(json.dumps(out, indent=2) + "\n")
    print(f"Wrote {out_path}")
    print("\n=== HEADLINE MODEL VS ACTUAL ===")
    for h in headline_comparison:
        print(
            f"  {h['label']:52s}  orig={str(h['orig_0468d61_forecast_ir_delta_pct']):>6s}%  "
            f"cf={str(h['constructor_first_forecast_ir_delta_pct']):>6s}%  "
            f"act_cnt={str(h['actual_counters_priced_ir_delta_pct']):>6s}%  "
            f"cg_Ir={str(h['actual_callgrind_ir_delta_pct']):>6s}%  "
            f"1T={str(h['actual_wall_1t_delta_pct']):>6s}%  "
            f"4T={str(h['actual_wall_4t_delta_pct']):>6s}%  "
            f"alloc={str(h['actual_alloc_mb_delta_pct']):>6s}%"
        )
    print("\n=== BREAK-EVEN SUMMARY ===")
    print(json.dumps({k: v for k, v in break_even_analysis.items() if k != "model_vs_callgrind_ratios"}, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
