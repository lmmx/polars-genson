"""Calibrate stage service and scheduling separately from workload prediction."""

import json
import math
from collections import defaultdict
from statistics import median

from trace_work import HERE, THREADS, check, differential_scale_counter, verify_route

FIXED = {"write_schema", "rewrite", "materialise", "reorder", "avro"}


def calibrate(probes):
    split = json.loads((HERE / "split.json").read_text())
    check(probes["c0"] == split["calibration"]["c0"], "wrong calibration data")
    rates, shares = defaultdict(list), defaultdict(list)
    stretch = {str(p): defaultdict(list) for p in THREADS}
    for control in probes["records"]:
        samples = control["schedules"]
        for name, counts in control["counts"].items():
            times = [
                s["glue"] if name == "glue" else s["stages"][name]["span"] for s in samples["1"]
            ]
            # Empty extraction markers are not a service probe.
            active = name != "extract" or samples["1"][0]["stages"][name]["tasks"]
            if active and counts["Ir"] and median(times):
                rates[name].append(median(times) / counts["Ir"])
            if name == "glue":
                continue
            works = {
                p: median(s["stages"][name]["work"] for s in group) for p, group in samples.items()
            }
            if not works["1"]:
                continue
            shares[name].append(
                median(
                    1 - s["stages"][name]["gap"] / s["stages"][name]["span"] for s in samples["1"]
                )
            )
            for p, w in works.items():
                if w:
                    stretch[p][name].append(w / works["1"])
    return dict(
        version="2.3-stage",
        ns_per_ir={k: median(v) for k, v in rates.items()},
        task_share={k: median(v) for k, v in shares.items()},
        stretch={p: {k: median(v) for k, v in group.items()} for p, group in stretch.items()},
        dispatch_ns={p: median(v) for p, v in probes["dispatch_ns"].items()},
        noise_pct=split["noise_pct"],
    )


def grow(name, low, high, full):
    lo = low["counts"][name]["Ir"]
    hi = high["counts"][name]["Ir"]
    if name == "merge":
        check(lo > 0 and hi > 0, "cannot extrapolate missing merge")
    if high["rows"] == full["rows"]:
        return hi
    check(high["rows"] > low["rows"] and high["bytes"] > low["bytes"], "bad ladder")
    mode = "linear_with_fixed"
    if name in FIXED:
        mode = "schema_sublinear"
    if name == "merge":
        alpha = math.log(hi / lo) / math.log(high["rows"] / low["rows"])
        if high["sched"]["1"]["stages"][name]["tasks"]:
            mode = "merge_growth"
        elif alpha < 0.70:
            mode = "schema_sublinear"
    return differential_scale_counter(
        lo,
        low["bytes"],
        hi,
        high["bytes"],
        full["bytes"],
        mode,
        low["rows"],
        high["rows"],
        full["rows"],
    )["pred"]


def imbalance(weights, p):
    loads = [0] * p
    for w in sorted(weights, reverse=True):
        loads[loads.index(min(loads))] += w
    return max(loads) * p / sum(weights)


def project(trace, model=None):
    # Only task topology from the target. Neither wall nor native span is a price.
    if model is None:
        model = json.loads((HERE / "model.json").read_text())
    low, high = trace["samples"][0], trace["samples"][-1]
    for s in trace["samples"]:
        check(set(s["sched"]) == {"1", "2", "4"}, "missing scheduling sample")
        verify_route(trace["spec"], s["rows"], s["counts"], s["visits"], s["sched"])
        check(abs(s["skew"]) <= 0.05, "unrepresentative sample")
        if trace["spec"][0] != "pipe" and len(trace["spec"]) == 3:
            check((s["rows"] >= 10) == (trace["rows"] >= 10), "route crossover")
    check(low["counts"].keys() == high["counts"].keys(), "phase crossover")
    breakdown = {}
    totals = dict(model["dispatch_ns"])
    for stage in high["counts"]:
        ir = grow(stage, low, high, trace)
        work = ir * model["ns_per_ir"][stage]
        stages = high["sched"]["1"]["stages"]
        tasked = stage in stages and stages[stage]["tasks"] > 0
        frac = model["task_share"].get(stage, 0.0) if tasked else 0.0
        serial = work * (1 - frac)
        parallel = {}
        for p in totals:
            mult = 1.0
            if frac:
                if stage in {"rows", "decode", "extract"}:
                    mult = imbalance(trace["chunks"][p], int(p)) / int(p)
                else:
                    tasks = high["sched"][p]["stages"][stage]["tasks"]
                    mult = 1 / min(max(1, tasks), int(p))
            parallel[p] = work * frac * mult * model["stretch"][p].get(stage, 1.0)
            totals[p] += serial + parallel[p]
        breakdown[stage] = dict(Ir=ir, serial_ns=serial, task_ns=parallel)
    return dict(
        ms={p: t / 1e6 for p, t in totals.items()},
        stages=breakdown,
        dispatch_ns=model["dispatch_ns"],
        serial_share=sum(x["serial_ns"] for x in breakdown.values())
        / (totals["1"] - model["dispatch_ns"]["1"]),
    )


def decide(base, cand, p):
    # Preserve the v2.2 paired discrepancy rule at full floating precision.
    model = json.loads((HERE / "model.json").read_text())
    delta = 100 * (cand["ms"][p] / base["ms"][p] - 1)
    changed = min(1.0, max(0.25, abs(delta) / 100 + 0.15))
    radius = 1.96 * max(1.0, 1 + delta / 100) * math.hypot(8 * changed, 1.5)
    band = model["noise_pct"]
    decision = "ABSTAIN"
    if delta < -band and delta + radius < 0:
        decision = "GO"
    if delta > band and delta - radius > 0:
        decision = "STOP"
    return dict(pred=delta, interval=[delta - radius, delta + radius], decision=decision)
