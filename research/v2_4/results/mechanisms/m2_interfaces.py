"""Five competing performance interfaces for Wave 2 (M2) prospective evaluation.

All parameters come strictly from standalone orthogonal micro-probes and Wave 1
records (records/m2_calibration.json) — zero C6 timings, zero splits A/B/C/D,
zero AA1 confirmation data.

Interfaces:
  - I0_naive: Flat channel ns/byte + ideal 1/P + naive +-2.5% band (overconfident baseline).
  - I0_floor: Flat channel ns/byte + ideal 1/P + Wave 1 empirical contract noise floor
              (strong honesty baseline isolating pure mechanistic modeling value).
  - I2:       Ablated Layer 1 work-class pricing + ideal 1/P + Wave 1 noise floor
              (no serial gap_r_m/merge/drop, no task skew, no HT, no runtime state, no OOS).
  - I1:       Full Two-Layer Mechanistic + Nuisance-Dominance Interface (Layer 1 exact
              per-block work classes + serial stages + OOS guard; Layer 2 HT-aware makespan
              + worker readiness/teardown/allocator heap-cliff state + Theta_host box +
              Wave 1 contract noise floor -> calibrated 95% interval & 6-way verdict).
  - I3:       Canary-Normalized Fresh Interface (I1 physics paired with (B/C_B)/(A/C_A)
              estimand and Wave 1 ratio noise floor sigma_i3_k16).
"""

from dataclasses import asdict, dataclass
import math
from typing import Any

from scipy import stats

# Exact log-percent equivalent of CFAR's frozen +-5% band: 100 * ln(1.05) = 4.879016...
TAU_LOG_PCT = 100.0 * math.log(1.05)
ALPHA = 0.05
WINKLER_MULT = 2.0 / ALPHA  # 40.0 for 95% nominal intervals


@dataclass(frozen=True)
class RuntimeState:
    """Explicit Layer 2 runtime/contract state for one arm."""

    parked: bool = False  # True when inter-call gap >= 500 us busy-spin
    sync_drop: bool = False  # True when builder dropped synchronously (SYNC_DROP=1)
    purge_policy: str = "neg1"  # "neg1", "zero", or "unspecified"
    direct_1t: bool = False  # True when P=1 bypasses pool.install
    prewake: bool = False  # Informational; not credited at oversubscribed P=4


@dataclass(frozen=True)
class Contract:
    """Benchmark observation contract."""

    p: int  # Worker thread count in {1, 2, 3, 4}
    regime: str  # "warm", "fresh", or "canary_fresh"
    n: int  # Paired pools (warm) or fresh processes per arm (fresh/canary_fresh)
    k: int  # Retained calls per arm per pool/process
    tau_pct: float = TAU_LOG_PCT


def _block_work_ns(block: dict, rates: dict, tier: str) -> float:
    """Layer 1 parallel work (ns) for one interned.rs chunk block (zero double-counting)."""
    n_members = block["key_pos_hits"] + block["key_hash_hits"] + block["key_inserts"]
    return (
        block["rows"] * rates["row_parse"]
        + n_members * rates[f"key_member_{tier}"]
        + block["bytes_ws"] * rates[f"ws_byte_{tier}"]
        + block["bytes_val_plain"] * rates[f"val_plain_byte_{tier}"]
        + block["bytes_val_esc"] * rates[f"val_esc_byte_{tier}"]
        + block["key_esc_visits"] * rates["key_esc_visit"]
        + block["bytes_key_esc"] * rates["key_esc_byte"]
        + block["key_hash_hits"] * rates["key_hash_miss"]
        + block["wide_map_inserts"] * rates["wide_map_insert"]
        + block["obj_new"] * rates["obj_new"]
    )


def _ht_makespan_ns(
    block_weights: list[float], p: int, ht_eff_map: dict[int, float]
) -> float:
    """HT-aware greedy list-scheduling makespan over 4P blocks on P workers.

    Limits:
      - Uniform blocks of total weight W -> W / ht_eff[P].
      - Single straggler block w_max -> w_max (runs solo at ht_eff[1] = 1.0).
    """
    if p == 1:
        return sum(block_weights)
    loads = [0.0] * p
    for w in block_weights:
        idx = min(range(p), key=loads.__getitem__)
        loads[idx] += w
    loads.sort()
    t = 0.0
    prev = 0.0
    for i, ld in enumerate(loads):
        active = p - i
        delta = ld - prev
        if delta > 0.0:
            rate = ht_eff_map[active] / active
            t += delta / rate
        prev = ld
    return t


def _est_call_heap_bytes(inv: dict) -> float:
    """Estimated per-call mimalloc heap working set (blocks + RowStates + 100-row chunks)."""
    t1 = inv["by_p"]["1"]["totals"]
    return float(t1["est_block_alloc_bytes"] + 1600 * inv["n_chunks_100"])


def _predict_arm_i1_ns(
    inv: dict,
    p: int,
    state: RuntimeState,
    cal: dict,
    *,
    ht_scale: float = 1.0,
    wake_overhead_ns: float | None = None,
    purge_override: str | None = None,
) -> dict[str, float]:
    """Full Layer 1 + Layer 2 wall-time prediction (ns) for a single arm."""
    rates = cal["layer1_rates_ns"]
    host = cal["layer2_host"]
    purge = cal["purge_model"]
    tier = "l2" if inv["bytes"] < rates["l2_bytes_cutoff"] else "llc"

    ht_eff_map = {
        k: (1.0 if k == 1 else max(1.0, host["ht_eff"][str(k)] * ht_scale))
        for k in (1, 2, 3, 4)
    }

    p_rec = inv["by_p"][str(p)]
    block_w = [_block_work_ns(b, rates, tier) for b in p_rec["blocks"]]
    makespan_ns = _ht_makespan_ns(block_w, p, ht_eff_map)

    gap_r_m_ns = inv["rows"] * rates["dedup_row"]
    merge_dag_ns = inv["n_distinct_merged"] * rates["distinct_merged"]
    # Local drop(blocks) + extra cross-thread penalty scaled by remote prob (P-1)/P (3/4 at P=4).
    xthread_frac = 0.0 if p == 1 else ((p - 1.0) / p) / 0.75
    obj_drop_ns = p_rec["totals"]["obj_new"] * (
        rates["local_obj_drop"] + xthread_frac * rates["xthread_obj_4t"]
    )

    fixed_out_ns = rates["base_fixed_out_ns"]
    if p == 1 and state.direct_1t:
        fixed_out_ns = max(0.0, fixed_out_ns - host["pool_install_save_ns"])

    fork_ns = (
        host["fork_overhead_ns"][str(p)]
        if wake_overhead_ns is None
        else wake_overhead_ns
    )
    async_drop_ns = (
        0.0 if (p == 1 or state.sync_drop) else host["async_spawn_ns"][str(p)]
    )
    park_ns = 0.0 if (p == 1 or not state.parked) else host["park_penalty_ns"][str(p)]

    eff_purge = state.purge_policy if purge_override is None else purge_override
    if eff_purge == "zero":
        heap_b = _est_call_heap_bytes(inv)
        purge_1t = (
            max(0.0, heap_b - purge["cliff_heap_bytes"])
            * purge["extra_ns_per_heap_byte"]
        )
        # Geometric mean of fully parallel (1/ht_eff) and mmap_lock-serial (1.0)
        purge_ns = purge_1t / math.sqrt(ht_eff_map[p])
    else:
        purge_ns = 0.0

    total_ns = (
        makespan_ns
        + gap_r_m_ns
        + merge_dag_ns
        + obj_drop_ns
        + fixed_out_ns
        + fork_ns
        + async_drop_ns
        + park_ns
        + purge_ns
    )
    return {
        "total_ns": total_ns,
        "makespan_ns": makespan_ns,
        "gap_r_m_ns": gap_r_m_ns,
        "merge_dag_ns": merge_dag_ns,
        "obj_drop_ns": obj_drop_ns,
        "fixed_out_ns": fixed_out_ns,
        "fork_ns": fork_ns,
        "async_drop_ns": async_drop_ns,
        "park_ns": park_ns,
        "purge_ns": purge_ns,
    }


def _se_contract_pct(contract: Contract, cal: dict, regime_override: str | None = None) -> float:
    """Sampling SE in log-percent from Wave 1 empirical dispersion."""
    host = cal["layer2_host"]
    reg = contract.regime if regime_override is None else regime_override
    ps = str(contract.p)
    if reg == "warm":
        sigma = host["sigma_warm_k16"][ps] * math.sqrt(16.0 / contract.k)
    elif reg == "fresh":
        # Between-process variance dominates; do not shrink below k=16 floor when k>16
        sigma = host["sigma_fresh_k16"][ps] * max(1.0, math.sqrt(16.0 / contract.k))
    elif reg == "canary_fresh":
        sigma = host["sigma_i3_k16"][ps] * max(1.0, math.sqrt(16.0 / contract.k))
    else:
        raise ValueError(f"unknown regime: {reg}")
    return 100.0 * sigma / math.sqrt(contract.n)


def _t_crit_95(contract: Contract, regime_override: str | None = None) -> float:
    """Exact two-sided 95% t-quantile matching warm paired (df=n-1) or fresh unpaired (df=2n-2)."""
    reg = contract.regime if regime_override is None else regime_override
    df = max(1, contract.n - 1) if reg == "warm" else max(1, 2 * contract.n - 2)
    return float(stats.t.ppf(1.0 - ALPHA / 2.0, df=df))


def _mechanical_verdict(
    ci_lo: float,
    ci_hi: float,
    tau_pct: float,
    *,
    out_of_support: bool = False,
    regime_dependent: bool = False,
) -> str:
    if out_of_support:
        return "OUT_OF_SUPPORT"
    if regime_dependent:
        return "REGIME_DEPENDENT"
    if ci_hi < -tau_pct:
        return "GO"
    if ci_lo > tau_pct:
        return "STOP"
    if ci_lo > -tau_pct and ci_hi < tau_pct:
        return "TIE"
    return "UNRESOLVABLE_AT_N"


def _same_arm(inv_a: dict, state_a: RuntimeState, inv_b: dict, state_b: RuntimeState) -> bool:
    return (
        inv_a["ordered_sha256"] == inv_b["ordered_sha256"]
        and state_a == state_b
    )


def predict_i0_naive(
    inv_a: dict,
    inv_b: dict,
    state_a: RuntimeState,
    state_b: RuntimeState,
    contract: Contract,
    cal: dict,
) -> dict[str, Any]:
    """I0_naive: flat channel ns/byte + ideal 1/P + naive +-2.5% band."""
    rate = cal["channel_flat_ns_per_byte"]
    ta = inv_a["bytes"] * rate / contract.p
    tb = inv_b["bytes"] * rate / contract.p
    y_hat = 100.0 * math.log(tb / ta)
    half = 2.5  # Pre-Wave-1 naive 1T-calibrated band
    ci_lo, ci_hi = y_hat - half, y_hat + half
    verdict = _mechanical_verdict(ci_lo, ci_hi, contract.tau_pct)
    return {
        "interface": "I0_naive",
        "y_hat_pct": y_hat,
        "ci95_pct": [ci_lo, ci_hi],
        "mre_pct": half,
        "verdict": verdict,
        "t_a_us": ta / 1e3,
        "t_b_us": tb / 1e3,
    }


def predict_i0_floor(
    inv_a: dict,
    inv_b: dict,
    state_a: RuntimeState,
    state_b: RuntimeState,
    contract: Contract,
    cal: dict,
) -> dict[str, Any]:
    """I0_floor: flat channel ns/byte + ideal 1/P + Wave 1 empirical noise floor."""
    rate = cal["channel_flat_ns_per_byte"]
    ta = inv_a["bytes"] * rate / contract.p
    tb = inv_b["bytes"] * rate / contract.p
    y_hat = 100.0 * math.log(tb / ta)
    reg_eff = "fresh" if contract.regime == "canary_fresh" else None
    se = _se_contract_pct(contract, cal, regime_override=reg_eff)
    tcrit = _t_crit_95(contract, regime_override=reg_eff)
    diff = not _same_arm(inv_a, state_a, inv_b, state_b)
    half = math.hypot(tcrit * se, 1.5 if diff else 0.0)
    ci_lo, ci_hi = y_hat - half, y_hat + half
    verdict = _mechanical_verdict(ci_lo, ci_hi, contract.tau_pct)
    return {
        "interface": "I0_floor",
        "y_hat_pct": y_hat,
        "ci95_pct": [ci_lo, ci_hi],
        "mre_pct": tcrit * se,
        "verdict": verdict,
        "t_a_us": ta / 1e3,
        "t_b_us": tb / 1e3,
    }


def predict_i2(
    inv_a: dict,
    inv_b: dict,
    state_a: RuntimeState,
    state_b: RuntimeState,
    contract: Contract,
    cal: dict,
) -> dict[str, Any]:
    """I2: ablated Layer 1 work-class sum + ideal 1/P + Wave 1 noise floor."""
    rates = cal["layer1_rates_ns"]
    slope_unc = cal["layer2_host"]["theta_host"]["slope_rel_unc"]

    def l1_sum(inv: dict) -> float:
        tier = "l2" if inv["bytes"] < rates["l2_bytes_cutoff"] else "llc"
        tot = inv["by_p"][str(contract.p)]["totals"]
        return _block_work_ns(tot, rates, tier) / contract.p

    ta = l1_sum(inv_a)
    tb = l1_sum(inv_b)
    y_hat = 100.0 * math.log(tb / ta)
    reg_eff = "fresh" if contract.regime == "canary_fresh" else None
    se = _se_contract_pct(contract, cal, regime_override=reg_eff)
    tcrit = _t_crit_95(contract, regime_override=reg_eff)
    diff = not _same_arm(inv_a, state_a, inv_b, state_b)
    half = math.hypot(
        tcrit * se,
        1.5 * slope_unc * abs(y_hat) if diff else 0.0,
        1.5 if diff else 0.0,
    )
    ci_lo, ci_hi = y_hat - half, y_hat + half
    verdict = _mechanical_verdict(ci_lo, ci_hi, contract.tau_pct)
    return {
        "interface": "I2",
        "y_hat_pct": y_hat,
        "ci95_pct": [ci_lo, ci_hi],
        "mre_pct": tcrit * se,
        "verdict": verdict,
        "t_a_us": ta / 1e3,
        "t_b_us": tb / 1e3,
    }


def _predict_full(
    inv_a: dict,
    inv_b: dict,
    state_a: RuntimeState,
    state_b: RuntimeState,
    contract: Contract,
    cal: dict,
    *,
    interface_name: str,
    regime_override: str | None = None,
) -> dict[str, Any]:
    """Shared Layer 1 + Layer 2 + Theta_host engine for I1 and I3."""
    host = cal["layer2_host"]
    theta = host["theta_host"]
    ps = str(contract.p)
    out_of_support = bool(inv_a["out_of_support"] or inv_b["out_of_support"])
    oos_reasons = list(inv_a["out_of_support_reasons"]) + list(inv_b["out_of_support_reasons"])

    # Nominal point prediction (if purge is unspecified, nominal uses "neg1" while Theta sweeps both)
    nom_pa = "neg1" if state_a.purge_policy == "unspecified" else state_a.purge_policy
    nom_pb = "neg1" if state_b.purge_policy == "unspecified" else state_b.purge_policy
    comp_a = _predict_arm_i1_ns(inv_a, contract.p, state_a, cal, purge_override=nom_pa)
    comp_b = _predict_arm_i1_ns(inv_b, contract.p, state_b, cal, purge_override=nom_pb)
    y_hat = 100.0 * math.log(comp_b["total_ns"] / comp_a["total_ns"])

    identical = _same_arm(inv_a, state_a, inv_b, state_b)
    if identical:
        regime_lo = regime_hi = 0.0
    else:
        ht_nom = host["ht_eff"][ps]
        ht_lo, ht_hi = theta["ht_eff_range"][ps]
        ht_scales = [1.0] if contract.p == 1 else [ht_lo / ht_nom, 1.0, ht_hi / ht_nom]
        wk_lo, wk_hi = theta["wake_overhead_range_ns"][ps]
        wakes = [0.0] if contract.p == 1 else [wk_lo, host["fork_overhead_ns"][ps], wk_hi]
        # Coupled allocator policy sweep when both arms share an unspecified purge policy
        if state_a.purge_policy == "unspecified" and state_b.purge_policy == "unspecified":
            purge_pairs = [("neg1", "neg1"), ("zero", "zero")]
        else:
            pa_opts = ["neg1", "zero"] if state_a.purge_policy == "unspecified" else [state_a.purge_policy]
            pb_opts = ["neg1", "zero"] if state_b.purge_policy == "unspecified" else [state_b.purge_policy]
            purge_pairs = [(pa, pb) for pa in pa_opts for pb in pb_opts]

        ys = []
        for hs in ht_scales:
            for wk in wakes:
                for pa, pb in purge_pairs:
                    ta = _predict_arm_i1_ns(
                        inv_a, contract.p, state_a, cal, ht_scale=hs, wake_overhead_ns=wk, purge_override=pa
                    )["total_ns"]
                    tb = _predict_arm_i1_ns(
                        inv_b, contract.p, state_b, cal, ht_scale=hs, wake_overhead_ns=wk, purge_override=pb
                    )["total_ns"]
                    ys.append(100.0 * math.log(tb / ta))
        regime_lo, regime_hi = min(ys), max(ys)

    tau = contract.tau_pct
    crosses_opp = regime_lo < -tau and regime_hi > tau
    wide_straddle = (regime_hi - regime_lo) > 2.0 * tau and (
        (regime_lo < -tau < regime_hi) or (regime_lo < tau < regime_hi)
    )
    regime_dependent = (not identical) and (crosses_opp or wide_straddle)

    se = _se_contract_pct(contract, cal, regime_override=regime_override)
    tcrit = _t_crit_95(contract, regime_override=regime_override)
    slope_unc = theta["slope_rel_unc"]
    if identical:
        half = tcrit * se
        ci_lo, ci_hi = -half, half
    else:
        center = 0.5 * (regime_lo + regime_hi)
        nuis_half = 0.5 * (regime_hi - regime_lo)
        # Quadrature combination of host-nuisance half-width, slope uncertainty,
        # unmodeled micro-arch residual (1.5 pp), and contract sampling 95% t-half-width.
        half = math.hypot(
            tcrit * se,
            nuis_half,
            1.5 * slope_unc * abs(y_hat),
            1.5,
        )
        ci_lo, ci_hi = center - half, center + half

    verdict = _mechanical_verdict(
        ci_lo,
        ci_hi,
        tau,
        out_of_support=out_of_support,
        regime_dependent=regime_dependent,
    )
    return {
        "interface": interface_name,
        "y_hat_pct": y_hat,
        "ci95_pct": [ci_lo, ci_hi],
        "regime_range_pct": [regime_lo, regime_hi],
        "mre_pct": tcrit * se,
        "verdict": verdict,
        "out_of_support": out_of_support,
        "out_of_support_reasons": oos_reasons,
        "regime_dependent": regime_dependent,
        "t_a_us": comp_a["total_ns"] / 1e3,
        "t_b_us": comp_b["total_ns"] / 1e3,
        "components_a_us": {k: v / 1e3 for k, v in comp_a.items()},
        "components_b_us": {k: v / 1e3 for k, v in comp_b.items()},
    }


def predict_i1(
    inv_a: dict,
    inv_b: dict,
    state_a: RuntimeState,
    state_b: RuntimeState,
    contract: Contract,
    cal: dict,
) -> dict[str, Any]:
    """I1: Full Two-Layer Mechanistic + Nuisance-Dominance Interface."""
    reg = "fresh" if contract.regime == "canary_fresh" else contract.regime
    return _predict_full(
        inv_a, inv_b, state_a, state_b, contract, cal, interface_name="I1", regime_override=reg
    )


def predict_i3(
    inv_a: dict,
    inv_b: dict,
    state_a: RuntimeState,
    state_b: RuntimeState,
    contract: Contract,
    cal: dict,
) -> dict[str, Any]:
    """I3: Canary-Normalized Fresh Interface ((B/C_B)/(A/C_A))."""
    reg = "canary_fresh" if contract.regime in ("fresh", "canary_fresh") else contract.regime
    return _predict_full(
        inv_a, inv_b, state_a, state_b, contract, cal, interface_name="I3", regime_override=reg
    )


def predict_all(
    inv_a: dict,
    inv_b: dict,
    state_a: RuntimeState,
    state_b: RuntimeState,
    contract: Contract,
    cal: dict,
) -> dict[str, dict[str, Any]]:
    """Evaluate all five competing interfaces prospectively on one cell."""
    out = {
        "I0_naive": predict_i0_naive(inv_a, inv_b, state_a, state_b, contract, cal),
        "I0_floor": predict_i0_floor(inv_a, inv_b, state_a, state_b, contract, cal),
        "I2": predict_i2(inv_a, inv_b, state_a, state_b, contract, cal),
        "I1": predict_i1(inv_a, inv_b, state_a, state_b, contract, cal),
    }
    if contract.regime == "canary_fresh":
        out["I3"] = predict_i3(inv_a, inv_b, state_a, state_b, contract, cal)
    return out


def winkler_score(ci_lo: float, ci_hi: float, y_obs: float, alpha: float = ALPHA) -> float:
    """Strictly proper (1 - alpha) Winkler Interval Score on log-percent. Lower is better."""
    mult = 2.0 / alpha
    width = ci_hi - ci_lo
    if y_obs < ci_lo:
        return width + mult * (ci_lo - y_obs)
    if y_obs > ci_hi:
        return width + mult * (y_obs - ci_hi)
    return width


def empirical_verdict(y_obs: float, obs_lo: float, obs_hi: float, tau_pct: float = TAU_LOG_PCT) -> str:
    """Empirical benchmark verdict from observed paired 95% CI."""
    if obs_hi < -tau_pct:
        return "GO"
    if obs_lo > tau_pct:
        return "STOP"
    if obs_lo > -tau_pct and obs_hi < tau_pct:
        return "TIE"
    return "UNRESOLVABLE_AT_N"


def contract_to_dict(c: Contract) -> dict[str, Any]:
    return asdict(c)


def state_to_dict(s: RuntimeState) -> dict[str, Any]:
    return asdict(s)
