"""A/A uncertainty, budgets and power. All resampling units are complete epochs."""

import math

import numpy as np
from scipy.stats import nct, t

from design import (
    ARM_RUNS,
    CONFIRM_N,
    CONTRACTS,
    EPOCH,
    HOLD,
    SIZE,
    SIZING_N,
    WARMUP,
    P,
    check,
    key_of,
)

ALPHA = 0.05
BAND = (math.log(0.95), math.log(1.05))
DELTA = min(abs(x) for x in BAND)
FAMILY = len(HOLD) * len(P)
DRAWS = 4096
POWER = 0.8


def summary_rows(groups, name, p, mode, n):
    """The shared index for fresh A and B is arbitrary within each epoch."""
    values = np.zeros((n, 2, ARM_RUNS))
    cpu = np.zeros_like(values)
    first = np.zeros((n, 2))
    slot_a = np.full(n, -1, dtype=int)
    for (src, threads, contract, arm, r, traced, spec), pools in groups:
        if (src, threads, contract) != (name, p, mode):
            continue
        check(not traced and len(pools) == 1, "wrong build for endpoint")
        calls = pools[0][1]
        slot_a[r] = spec[0][0]
        for label in arm:
            j = "AB".index(label)
            slot = j ^ slot_a[r] if mode == "warm" else 0
            seq = [(b - a, c) for s, a, b, c, _ in calls if s == slot]
            check(
                len(seq) == ARM_RUNS + WARMUP and not values[r, j].any(),
                "duplicate or missing arm",
            )
            first[r, j] = seq[0][0]
            values[r, j], cpu[r, j] = np.array(seq[WARMUP:]).T
    check((values > 0).all() and (cpu > 0).all(), "incomplete units")
    return values, cpu, first, slot_a


def contrasts(logs):
    return logs[..., 1] - logs[..., 0]


def sampling(logs, mode):
    """Return SDs on the sqrt(n) scale, df and block means. Batch axes are optional."""
    n = logs.shape[-2]
    d = contrasts(logs)
    if mode == "warm":
        v = d.var(axis=-1, ddof=1)
        df = n - 1
    else:
        a = logs[..., 0].var(axis=-1, ddof=1)
        b = logs[..., 1].var(axis=-1, ddof=1)
        v = a + b
        df = np.divide(v * v, a * a + b * b, out=np.ones_like(v), where=v > 0) * (n - 1)
    blocks = d.reshape(*d.shape[:-1], n // EPOCH, EPOCH).mean(axis=-1)
    vb = EPOCH * blocks.var(axis=-1, ddof=1)
    return np.sqrt(v), df, np.sqrt(vb), blocks


def radii(stats, n, alpha):
    sd, df, sb, _ = stats
    left = sd * t.ppf(1 - alpha / 2, df) / math.sqrt(n)
    right = sb * t.ppf(1 - alpha / 2, n // EPOCH - 1) / math.sqrt(n)
    return left, right, np.maximum(left, right)


def detect(n, sd, df, size=ALPHA):
    """Two-sided t-test under a fixed log location shift, for planning only."""
    if sd == 0:
        return 1.0
    critical = t.ppf(1 - size / 2, df)
    shift = math.sqrt(n) * DELTA / sd
    return nct.sf(critical, df, shift) + nct.cdf(-critical, df, shift)


def first_n(test):
    # A minimum of four complete epochs, also for the ordinary calculation.
    lo, hi = 3, 4
    while not test(hi * EPOCH):
        hi *= 2
        check(hi <= 2**18, "budget beyond support")
    while hi > lo + 1:
        mid = (lo + hi) // 2
        if test(mid * EPOCH):
            hi = mid
        else:
            lo = mid
    return hi * EPOCH


def budgets(sd, sb):
    # The n-1 df lower bound also covers a Welch comparison with equal sample sizes.
    def critical(n, alpha):
        return max(
            sd * t.ppf(1 - alpha / 2, n - 1), sb * t.ppf(1 - alpha / 2, n // EPOCH - 1)
        ) / math.sqrt(n)

    return {
        "half95": first_n(lambda n: critical(n, ALPHA) <= DELTA),
        "family_half95": first_n(lambda n: critical(n, ALPHA / FAMILY) <= DELTA),
        "detect80_unit": first_n(lambda n: detect(n, sd, n - 1) >= POWER),
        "detect80_epoch": first_n(lambda n: detect(n, sb, n // EPOCH - 1) >= POWER),
    }


def ratio(x):
    return 100 * math.expm1(float(x))


def ci(mu, half):
    return [ratio(mu - half), ratio(mu + half)]


def bootstrap(logs, mode, seed):
    """Resample entire chronological epochs. Center only the final contrast."""
    n = len(logs)
    rng = np.random.default_rng(seed)
    h = n // EPOCH
    ix = rng.integers(0, h, size=(DRAWS, h))
    sim = logs.reshape(h, EPOCH, 2)[ix].reshape(DRAWS, n, 2)
    stats = sampling(sim, mode)
    half = radii(stats, n, ALPHA)[-1]
    d = contrasts(sim).mean(axis=1) - contrasts(logs).mean()
    # A sign-correct exclusion of zero under a hypothetical +/-5% change.
    gains = (d + BAND[0] + half < 0).mean()
    losses = (d + BAND[1] - half > 0).mean()
    tails = np.quantile(d, [0.025, 0.975])
    return {
        "draws": DRAWS,
        "seed": seed,
        "power_minus": float(gains),
        "power_plus": float(losses),
        "null_rejection": float((np.abs(d) > half).mean()),
        "null_outside_band": float(((d < BAND[0]) | (d > BAND[1])).mean()),
        "centered_95_pct": [ratio(x) for x in tails],
        "sd_unit_q10_q90": np.quantile(stats[0], [0.10, 0.90]).tolist(),
        "sd_epoch_q10_q90": np.quantile(stats[2], [0.10, 0.90]).tolist(),
    }


def descriptive(values, mode):
    # This is the same mean-log target on both sides of the design-effect check.
    x = np.log(values)
    m = x.mean(axis=-1)
    if mode == "warm":
        z = x[:, 1, :] - x[:, 0, :]
        naive = z.var(ddof=1)
        proper = z.mean(axis=1).var(ddof=1)
    else:
        naive = sum(x[:, j, :].var(ddof=1) for j in range(2))
        proper = m.var(axis=0, ddof=1).sum()
    check(naive > 0, "zero raw dispersion")
    return {
        "raw_mean_log_design_effect": float(proper * ARM_RUNS / naive),
        "within_pool_log_sd": float(np.sqrt(x.var(axis=-1, ddof=1).mean())),
        "raw_median_ms": float(np.median(values) / 1e6),
    }


def stress(values, mode, logs, blocks):
    # Fixed diagnostics. They cannot change the predeclared level or choose a sample.
    n = len(values)
    # A secondary budget prefix can have an odd number of epochs.
    merged = None
    if len(blocks) % 2 == 0:
        means = blocks.reshape(-1, 2).mean(axis=1)
        h = (
            t.ppf(1 - ALPHA / (2 * FAMILY), len(means) - 1)
            * means.std(ddof=1)
            / math.sqrt(len(means))
        )
        merged = ci(float(contrasts(logs).mean()), h)
    leave = (blocks.sum() - blocks) / (len(blocks) - 1)
    curves = {}
    for k in [2, 4, 8]:
        sub = np.log(np.median(values[:, :, :k], axis=-1))
        sd, _, sb, _ = sampling(sub, mode)
        curves[str(k)] = [float(sd), float(sb)]
    return {
        "merged_epoch_95": merged,
        "drop_epoch_pct_range": [ratio(leave.min()), ratio(leave.max())],
        "raw_n": n,
        "retained_n_sds": curves,
    }


def readout(values, mode, seed):
    logs = np.log(np.median(values, axis=-1))
    n = len(logs)
    check(n % EPOCH == 0 and n >= 16, "need complete epochs")
    check(mode in CONTRACTS and logs.shape == (n, 2), "dimensions")
    stats = sampling(logs, mode)
    sd, df, sb, blocks = stats
    diff = float(contrasts(logs).mean())
    point = radii(stats, n, ALPHA)
    family = radii(stats, n, ALPHA / FAMILY)
    boot = bootstrap(logs, mode, seed)
    budget = budgets(sd, sb)
    # Componentwise 90th percentiles are a planning sensitivity, not a confidence bound.
    high = budgets(boot["sd_unit_q10_q90"][1], boot["sd_epoch_q10_q90"][1])
    h = float(family[-1])
    gates = {
        "zero_in_interval": abs(diff) <= h,
        "inside_band": diff - h > BAND[0] and diff + h < BAND[1],
        "power": min(boot["power_plus"], boot["power_minus"]) >= POWER,
    }
    groups = {}
    for width in [4, 8, 16, 32, 64]:
        if n % width:
            continue
        xx = contrasts(logs).reshape(-1, width).mean(axis=1)
        groups[str(width)] = {
            "outside": int(((xx < BAND[0]) | (xx > BAND[1])).sum()),
            "total": len(xx),
            "pct": [ratio(v) for v in xx],
        }
    return {
        "n": n,
        "processes": n * (2 if mode == "fresh" else 1),
        "per_arm_retained_calls": ARM_RUNS * n,
        "geomean_of_within_arm_medians_ms": (np.exp(logs.mean(axis=0)) / 1e6).tolist(),
        "log_sd_arms": logs.std(axis=0, ddof=1).tolist(),
        "log_sd_unit": float(sd),
        "log_sd_epoch_sqrt_n": float(sb),
        "warm_log_correlation": float(np.corrcoef(logs.T)[0, 1])
        if mode == "warm"
        else None,
        "df_unit": float(df),
        "df_epoch": len(blocks) - 1,
        "pct": ratio(diff),
        "point_95": ci(diff, point[-1]),
        "family_95": ci(diff, h),
        "half_logs_95": [float(v) for v in point],
        "half_logs_family": [float(v) for v in family],
        "epoch_lag1": float(np.corrcoef(blocks[:-1], blocks[1:])[0, 1]),
        "half_deltas_pct": [ratio(x.mean()) for x in np.array_split(blocks, 2)],
        "nonoverlap": groups,
        "stress": stress(values, mode, logs, blocks),
        "bootstrap": boot,
        "budget": budget,
        "budget_q90": high,
        "gates": gates,
        "adequate": all(gates.values()),
        **descriptive(values, mode),
    }


def summarize(groups, phase):
    check(phase in ("sizing", "confirmation"), "unexpected endpoint")
    planning = phase == "sizing"
    names = SIZE if planning else HOLD
    n = SIZING_N if planning else CONFIRM_N
    summary = {}
    for k, mode in enumerate(CONTRACTS):
        cells = {}
        for i, name in enumerate(names):
            for p in P:
                values, cpu, first, slot = summary_rows(groups, name, p, mode, n)
                seed = 590090 + k * 100 + i * 10 + p + (0 if planning else 1000)
                result = readout(values, mode, seed)
                result["cpu_per_wall_median"] = float(np.median(cpu / values))
                result["first_to_retained_median"] = float(
                    np.median(first / np.median(values, axis=-1))
                )
                if mode == "warm":
                    d = contrasts(np.log(np.median(values, axis=-1)))
                    result["a_loaded_first_last_pct"] = [
                        ratio(d[slot == j].mean()) for j in (0, 1)
                    ]
                cells[key_of(name, p)] = result

        def maxima(key, cells=cells):
            return {
                v: max(c[key][v] for c in cells.values())
                for v in next(iter(cells.values()))[key]
            }

        limits = maxima("budget")
        failures = {
            k: [g for g, ok in v["gates"].items() if not ok]
            for k, v in cells.items()
            if not v["adequate"]
        }
        summary[mode] = {
            "cells": cells,
            "max_n": limits,
            "max_n_q90": maxima("budget_q90"),
            "under_cap": max(limits.values()) <= CONFIRM_N,
            "failures": failures,
            "precision_verdict": (
                "sizing only"
                if planning
                else ("adequate at 64" if not failures else "inadequate at 64")
            ),
        }
    return summary
