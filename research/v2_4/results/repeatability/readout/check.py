"""Cross-check both contrasts directly from clock records without importing study code."""

import gzip
import json
import math
from collections import defaultdict
from pathlib import Path
from statistics import mean, median, stdev

import numpy as np
from scipy import stats

ROOT = Path(__file__).resolve().parents[1]
RECORDS = ROOT / "records"


def verify(cond, message):
    if not cond:
        raise ValueError(message)


def close(x, y):
    np.testing.assert_allclose(x, y, rtol=1e-8, atol=1e-9)


def bounds(a, b, mode, aggregates, alpha):
    if mode == "fresh":
        interval = stats.ttest_ind(b, a, equal_var=False).confidence_interval(1 - alpha)
        s = math.hypot(stdev(a), stdev(b))
    else:
        interval = stats.ttest_rel(b, a).confidence_interval(1 - alpha)
        s = stdev(y - x for x, y in zip(a, b, strict=True))
    second = stats.ttest_1samp(aggregates, 0).confidence_interval(1 - alpha)
    h = max(interval.high - interval.low, second.high - second.low) / 2
    center = mean(b) - mean(a)
    return s, [100 * math.expm1(center + u * h) for u in (-1, 1)]


def check_n(unit, epoch, budget):
    delta = math.log(1.05)
    for label, n in budget.items():

        def success(k, label=label):
            if label.startswith("detect"):
                if label == "detect80_unit":
                    df, sd = k - 1, unit
                else:
                    df, sd = k // 4 - 1, epoch
                t0 = stats.t.isf(0.025, df)
                tails = stats.nct.cdf([-t0, t0], df, math.sqrt(k) * delta / sd)
                return 1 - tails[1] + tails[0] >= 0.8
            alpha = 0.025 / 9 if label == "family_half95" else 0.025
            return max(
                stats.t.isf(alpha, k - 1) * unit, stats.t.isf(alpha, k // 4 - 1) * epoch
            ) <= delta * math.sqrt(k)

        verify(
            n % 4 == 0 and n >= 16 and success(n) and (n == 16 or not success(n - 4)),
            "budget",
        )


def replay(phase, report, n):
    data = json.loads(gzip.decompress((RECORDS / f"{phase}.json.gz").read_bytes()))
    cells = json.loads((RECORDS / report).read_bytes())["contracts"]
    values = defaultdict(lambda: defaultdict(dict))
    verify(len(data["epochs"]) == n // 4, "epoch count")
    starts = set()
    for block in data["epochs"]:
        for job, _, _, result in block["jobs"]:
            name, p, mode, labels, r, clock, slots = job
            verify(
                result["pid"] not in starts and not clock and len(slots) == 1,
                "not independent",
            )
            starts.add(result["pid"])
            obs = result["pools"][0][1]
            # Exactly the last eight measurements in each physical slot.
            for i, label in enumerate(labels):
                index = (slots[0][0] + i) % 2
                walls = [row[2] - row[1] for row in obs if row[0] == index]
                verify(len(walls) == 12, "missing warm-up or call")
                cell = values[mode, f"{name}/{p}T"][r]
                verify(label not in cell, "duplicate")
                cell[label] = math.log(median(walls[-8:]))
    verify(len(starts) == 27 * n and len(values) == 18, "missing job")
    for (mode, key), v in values.items():
        table = cells[mode]["cells"][key]
        a = [v[i]["A"] for i in range(n)]
        b = [v[i]["B"] for i in range(n)]
        agg = [mean(b[i : i + 4]) - mean(a[i : i + 4]) for i in range(0, n, 4)]
        unit, pt = bounds(a, b, mode, agg, 0.05)
        _, family = bounds(a, b, mode, agg, 0.05 / 9)
        close(100 * math.expm1(mean(agg)), table["pct"])
        close(pt, table["point_95"])
        close(family, table["family_95"])
        close(unit, table["log_sd_unit"])
        close(2 * stdev(agg), table["log_sd_epoch_sqrt_n"])
        verify_bootstrap(a, b, mode, table["bootstrap"])
        check_n(unit, 2 * stdev(agg), table["budget"])
        power = min(table["bootstrap"][k] for k in ("power_minus", "power_plus"))
        passed = -5 < family[0] <= 0 <= family[1] < 5 and power >= 0.8
        verify(passed == table["adequate"], "decision")
    print(
        phase,
        len(starts),
        "processes,",
        len(values),
        "contrasts and",
        len(values) * 4,
        "budgets verified",
    )
    return {key for _, key in values}


def verify_bootstrap(a, b, mode, report):
    """Recompute the seeded decisions with distribution routines for whole batches."""
    n = len(a)
    blocks = n // 4
    indices = np.random.default_rng(report["seed"]).integers(
        blocks, size=(4096, blocks)
    )
    x, y = [np.asarray(z).reshape(-1, 4)[indices].reshape(-1, n) for z in (a, b)]
    if mode == "warm":
        ci = stats.ttest_rel(y, x, axis=1).confidence_interval(0.95)
    else:
        ci = stats.ttest_ind(y, x, axis=1, equal_var=False).confidence_interval(0.95)
    z = (y - x).reshape(4096, blocks, 4).mean(axis=2)
    guard = stats.ttest_1samp(z, 0, axis=1).confidence_interval(0.95)
    observed = mean(b) - mean(a)
    lo, hi = (
        np.minimum(ci.low, guard.low) - observed,
        np.maximum(ci.high, guard.high) - observed,
    )
    close(np.mean(lo > -math.log(1.05)), report["power_plus"])
    close(np.mean(hi < -math.log(0.95)), report["power_minus"])
    close(np.mean((lo > 0) | (hi < 0)), report["null_rejection"])


def verify_components(x, levels, receipt):
    """Use successive reductions in unexplained SS with an orthogonal task term."""
    y = x.reshape(-1) - x.mean()
    total = y @ y
    residual = total
    n = y.size
    m = {}
    fixed = 0
    if "task" in levels:
        means = y.reshape(-1, x.shape[-1]).mean(axis=0)
        total -= np.sum(means**2) * n / len(means)
        fixed = len(means) - 1
    groups = 1
    for key, k in zip(levels, x.shape, strict=True):
        previous = groups
        groups *= k
        parts = y.reshape(groups, -1)
        r = float(parts.var(axis=1).sum() * (n // groups))
        ss = residual - r
        df = groups - previous
        if key == "task":
            ss -= np.sum(means**2) * n / len(means)
            df -= fixed
        close(ss / total * 100, receipt["ss_pct"][key])
        m[key] = ss / df
        residual = r
    last = 0
    width = 1
    for key, k in reversed(list(zip(levels, x.shape, strict=True))):
        close((m[key] - last) / width, receipt["components_log2"][key])
        last = m[key]
        width *= k


def check_nested():
    data = json.loads(gzip.decompress((RECORDS / "nested.json.gz").read_bytes()))
    cells = json.loads((RECORDS / "components.json").read_bytes())["contracts"]
    all_rows = defaultdict(lambda: defaultdict(list))
    for epoch in data["epochs"]:
        for job, _, _, out in epoch["jobs"]:
            name, p, mode, _, _, traced, orders = job
            m = 2 if mode == "warm" else 1
            z = all_rows[mode, f"{name}/{p}T", "traced" if traced else "bare"]
            for (a_slot, _), (_, events, logs) in zip(
                orders, out["pools"], strict=True
            ):
                kept = events[4 * m :]
                walls = [e[2] - e[1] for e in kept]
                z["wall"].append(np.log(walls))
                arms = [
                    math.log(
                        median(v[2] - v[1] for v in kept if v[0] == (a_slot + j) % m)
                    )
                    for j in range(m)
                ]
                z["summary"].append(arms[0] if m == 1 else arms[1] - arms[0])
                if traced:
                    tasks = sorted(
                        (v for batch in logs for v in batch if v[0] == "parse"),
                        key=lambda v: v[3],
                    )
                    for key, col in [("task_cpu", 5), ("task_wall", 3)]:
                        durations = []
                        for start in range(4 * m * 4 * p, len(tasks), 4 * p):
                            ordered = sorted(
                                tasks[start : start + 4 * p], key=lambda v: v[1]
                            )
                            durations.append([v[col + 1] - v[col] for v in ordered])
                        z[key].append(np.log(durations))
    count = 0
    for (mode, cell, build), vals in all_rows.items():
        for key, samples in vals.items():
            x = np.array(samples)
            x = x.reshape(12, 3, *x.shape[1:])
            verify_components(
                x,
                ["process", "pool", "call", "task"][: x.ndim],
                cells[mode][cell][build][key],
            )
            count += 1
    verify(count == 108, "lost nested tables")
    print(count, "nested variance tables verified")


if __name__ == "__main__":
    sizing = replay("sizing", "planning.json", 32)
    confirmation = replay("confirmation", "confirmation.json", 64)
    verify(sizing.isdisjoint(confirmation), "common source identity")
    check_nested()
