"""Nested diagnostic. Clock data cannot enter the deployment intervals."""

import sys
from bisect import bisect_right
from collections import defaultdict
from itertools import pairwise
from math import ceil, prod

import numpy as np

from design import (
    ARM_RUNS,
    CONTRACTS,
    DIAGNOSTIC_N,
    HERE,
    SIZE,
    STAGES,
    WARMUP,
    P,
    check,
    key_of,
)

sys.path.insert(0, str(HERE.parents[1]))
from schedule.account import occupancy


def decompose(x, levels):
    """Orthogonal SS and signed moments. A task index has a fixed work offset."""
    x = np.asarray(x, dtype=float)
    check(x.ndim == len(levels) and min(x.shape) > 1, "unbalanced data")
    if levels[-1] == "task":
        # Every same-index task is the identical row block on each invocation.
        x = x - x.mean(axis=tuple(range(x.ndim - 1)), keepdims=True)
    total = float(np.sum((x - x.mean()) ** 2))
    check(total > 0, "constant sample")
    ss, ms = {}, {}
    parent = x.mean()
    for i, name in enumerate(levels):
        k = prod(x.shape[i + 1 :])
        value = x.mean(axis=tuple(range(i + 1, x.ndim)), keepdims=True)
        ss[name] = float(k * np.sum((value - parent) ** 2))
        df = (prod(x.shape[:i]) - int(name == "task")) * (x.shape[i] - 1)
        ms[name] = ss[name] / df
        parent = value
    check(
        np.isclose(sum(ss.values()), total, atol=1e-10, rtol=1e-10), "variance balance"
    )
    mom = {}
    for i, name in enumerate(levels):
        next_ms = ms[levels[i + 1]] if i + 1 < len(levels) else 0.0
        mom[name] = (ms[name] - next_ms) / prod(x.shape[i + 1 :])
    return {
        "ss_pct": {k: 100 * v / total for k, v in ss.items()},
        "components_log2": mom,
        "mean_squares": ms,
        "centered_rms_log": float(np.sqrt(total / x.size)),
    }


def with_sensitivity(x, levels):
    result = decompose(x, levels)
    omit = [
        decompose(np.delete(x, i, axis=0), levels)["components_log2"]
        for i in range(len(x))
    ]
    result["drop_one_process_range"] = {
        k: [min(row[k] for row in omit), max(row[k] for row in omit)] for k in levels
    }
    return result


def inspect(calls, clocks, n, p):
    """Partition a pool's events by install interval, including every warm-up."""
    starts = [x[1] for x in calls]
    by_call = [defaultdict(list) for _ in starts]
    for w, events in enumerate(clocks):
        for stage, i, count, a, b, ca, cb in events:
            j = bisect_right(starts, a) - 1
            check(
                j >= 0 and starts[j] <= a < b <= calls[j][2] and 0 < ca < cb,
                "event outside call",
            )
            by_call[j][stage].append((a, b, i, count, w, ca, cb))
    expected = []
    width = ceil(n / (4 * p))
    for i, offset in enumerate(range(0, n, width)):
        expected.append((i, min(n - offset, width)))
    check(len(expected) == 4 * p, "row partition")
    results = []
    for ev, call in zip(by_call, calls, strict=True):
        check(
            set(ev) == {*STAGES, "parse"} and all(len(ev[s]) == 1 for s in STAGES),
            "stage inventory",
        )
        windows = [ev[s][0] for s in STAGES]
        check(
            all(x[1] <= y[0] and x[4] == y[4] for x, y in pairwise(windows)),
            "stage order",
        )
        tasks = sorted(ev["parse"], key=lambda z: z[2])
        check([(x[2], x[3]) for x in tasks] == expected, "task inventory")
        a, b = windows[0][:2]
        check(all(a <= x[0] < x[1] <= b for x in tasks), "task outside row stage")
        oc = occupancy(tasks, p)
        cpu = [x[6] - x[5] for x in tasks]
        elapsed = [x[1] - x[0] for x in tasks]
        check(
            not oc["nested"] and oc["cpu"] == sum(cpu) and oc["work"] == sum(elapsed),
            "overlap on one worker",
        )
        wall = call[2] - call[1]
        pieces = [
            oc["cpu"] / p,
            (oc["work"] - oc["cpu"]) / p,
            (b - a) - oc["work"] / p,
            wall - (b - a),
        ]
        check(sum(pieces) == wall, "wall identity")
        results.append((cpu, elapsed, pieces, oc["workers"]))
    return results


def component_wall(parts):
    """Additive partition of variance, retaining covariance and signs."""
    values = np.asarray(parts).reshape(-1, 4)
    names = ["task_cpu_per_p", "within_task_gap", "unused_and_join", "outside_rows"]
    cov = np.cov(values.T)
    share = cov.sum(axis=1) / cov.sum()
    check(np.isclose(sum(share), 1.0), "wall decomposition")
    return {
        s: {
            "median_us": float(np.median(values[:, k]) / 1000),
            "sd_us": float(np.sqrt(cov[k, k]) / 1000),
            "cov_share_pct": float(100 * share[k]),
        }
        for k, s in enumerate(names)
    }


def nested_cell(groups, name, p, mode, trace, rows):
    take = [
        (job, pools)
        for job, pools in groups
        if job[:3] == [name, p, mode] and job[5] == trace
    ]
    take.sort(key=lambda z: z[0][4])
    check([q[0][4] for q in take] == list(range(DIAGNOSTIC_N)), "nested roster")
    labels = 1 if mode == "fresh" else 2
    shape = (DIAGNOSTIC_N, 3, ARM_RUNS * labels)
    wall = np.zeros(shape)
    medians = np.zeros(shape[:2])
    cpu, elapsed, parts, active = [], [], [], []
    for i, (job, pools) in enumerate(take):
        for j, ((slot, _), (_, calls, clocks)) in enumerate(
            zip(job[6], pools, strict=True)
        ):
            skip = WARMUP * labels
            retained = calls[skip:]
            wall[i, j] = [b - a for _, a, b, _, _ in retained]
            arm = [
                np.log(
                    np.median([b - a for s, a, b, _, _ in retained if s == q ^ slot])
                )
                for q in range(labels)
            ]
            medians[i, j] = arm[0] if labels == 1 else arm[1] - arm[0]
            if trace:
                for c, e, values, workers in inspect(calls, clocks, rows, p)[skip:]:
                    cpu.append(c)
                    elapsed.append(e)
                    parts.append(values)
                    active.append(workers)
    check(np.min(wall) > 0, "empty pool")
    result = {
        "wall": with_sensitivity(np.log(wall), ["process", "pool", "call"]),
        "summary": with_sensitivity(medians, ["process", "pool"]),
        "pool_position_wall_us": (np.median(wall, axis=(0, 2)) / 1000).tolist(),
        "retained_calls": int(wall.size),
        "wall_us": float(np.median(wall) / 1000),
    }
    if trace:
        for key, durations in [("task_cpu", cpu), ("task_wall", elapsed)]:
            x = np.asarray(durations).reshape(*shape, 4 * p)
            result[key] = with_sensitivity(
                np.log(x), ["process", "pool", "call", "task"]
            )
            result[key]["same_index_log_sd"] = (
                np.log(x).std(axis=(0, 1, 2), ddof=1).tolist()
            )
        result.update(
            {
                "parts": component_wall(parts),
                "mean_active_workers": float(np.mean(active)),
                "retained_tasks": len(cpu) * 4 * p,
            }
        )
    return result


def analyze_nested(groups, files):
    result = {}
    for mode in CONTRACTS:
        cells = {}
        for name in SIZE:
            for p in P:
                bare, shadow = [
                    nested_cell(groups, name, p, mode, trace, files[name]["rows"])
                    for trace in (False, True)
                ]
                cells[key_of(name, p)] = {
                    "bare": bare,
                    "traced": shadow,
                    "traced_minus_bare_pct": 100
                    * (shadow["wall_us"] / bare["wall_us"] - 1),
                }
        result[mode] = cells
    return result
