"""Split C development control. No new prices or changes to held-out scores."""

import random
import sys
from collections import defaultdict
from itertools import pairwise
from math import ceil
from pathlib import Path
from statistics import median, pstdev, quantiles
from tempfile import TemporaryDirectory

import polars as pl

from placebo import (
    HERE,
    NAMES,
    RESULT,
    SPEC,
    P,
    check,
    digest,
    load,
    locked,
    read,
    save,
    sources,
    trace,
    write,
)

# isort: split
from experiment_c import PRED
from schedule.account import occupancy
from schedule.calibrate import PROBE
from schedule.calibrate import run as probe

RAW = HERE / "clocks.json.gz"
OUT = HERE / "capacity.json"
STAGES = ("rows", "merge", "write_schema", "rewrite", "materialise", "reorder")
SCHED = HERE.parents[1] / "schedule/measurements/scheduler.json"
CASES = [s + "/" + a for s in NAMES for a in ("plain", "rotate")]


def design():
    rng = random.Random(54415309)
    rounds = []
    for _ in range(7):
        batch = [[key, p] for key in CASES for p in P]
        rng.shuffle(batch)
        rounds.append(batch)
    return rounds


def collect(folder):
    locked(True)
    roster = sources(folder)
    check(digest(PROBE) == read(SCHED)["probe"], "different clock binary")
    batches = design()
    with TemporaryDirectory() as td:
        paths = {}
        for k in CASES:
            f = roster[k]
            t = read(trace(k))["prior"]["primary"]
            rows = pl.read_parquet(folder / f["file"], columns=[SPEC[1]])[
                SPEC[1]
            ].to_list()
            path = Path(td) / (k.replace("/", "-") + ".jsonl")
            path.write_bytes("\n".join(rows).encode())
            check(
                digest(path) == f["ordered"]
                and len(rows) == f["rows"] == t["rows"]
                and path.stat().st_size + 1 - len(rows) == t["bytes"],
                "ordered bytes",
            )
            paths[k] = path
        for i, batch in enumerate(batches):
            print("occupancy round", i, flush=True)
            for job in batch:
                k, p = job
                rec = probe(int(p), SPEC[0], 10, paths[k], SPEC[2], 100, "false", 2)
                job.append(rec)
    return {
        "score": digest(RESULT),
        "forecast": digest(PRED),
        "probe": digest(PROBE),
        "ordered": {k: roster[k]["ordered"] for k in CASES},
        "batches": batches,
    }


def inspect(sample, t, p):
    """Flat row fork only. A visited stage with zero tasks is still required."""
    n, q = t["rows"], int(p)
    inv = t["sched"][p]["stages"]
    check(
        t["spec"] == SPEC
        and t["census"]["route"] == "interned"
        and t["census"]["chunk_size"] == 100
        and set(inv) == set(STAGES),
        "route",
    )
    check(sample["hash"] == t["schema_hash"], "output")
    check(len(sample["walls"]) == 10 and len(sample["events"]) == q, "capture")
    for a, b, c, d, cpu in sample["walls"]:
        check(0 <= a <= b < c <= d and cpu > 0, "call")
    events = defaultdict(list)
    for worker, table in enumerate(sample["events"]):
        for stage, i, count, start, end, ca, cb in table:
            check(
                b <= start <= end <= c and 0 < ca <= cb and i >= 0 and count >= 0,
                "event",
            )
            events[stage].append((start, end, i, count, worker, ca, cb))
    check(set(events) == set(STAGES) | {"parse"}, "missing or unexpected stage")
    check(all(len(events[s]) == inv[s]["visits"] == 1 for s in STAGES), "stage count")
    stages = [events[s][0] for s in STAGES]
    check(
        all(x[1] <= y[0] and x[4] == y[4] for x, y in pairwise(stages)), "stage order"
    )
    step = ceil(n / (4 * q))
    expect = [(i, min(step, n - k)) for i, k in enumerate(range(0, n, step))]
    tasks = events["parse"]
    check(
        sorted((x[2], x[3]) for x in tasks) == expect
        and len(tasks) == inv["rows"]["tasks"]
        and all(inv[s]["tasks"] == 0 for s in STAGES[1:]),
        "task inventory",
    )
    lo, hi = stages[0][:2]
    check(all(lo <= x[0] <= x[1] <= hi for x in tasks), "unbounded task")
    oc = occupancy(tasks, q)
    check(oc["nested"] == 0 and oc["cpu"] > 0, "flat worker")
    first, last = min(v[0] for v in tasks), max(v[1] for v in tasks)
    launch = finish = gap = 0
    for worker in range(q):
        times = [(a, b) for a, b, _, _, w, *_ in tasks if w == worker]
        begin = min((a for a, _ in times), default=last)
        done = max((b for _, b in times), default=last)
        launch += begin - first
        finish += last - done
        gap += done - begin - sum(b - a for a, b in times)
    check((last - first) * q == launch + finish + gap + oc["work"], "worker budgets")
    costs = [(cb - ca) / count for _, _, _, count, _, ca, cb in tasks]
    ns = {
        "service": oc["cpu"] / q,
        "off_cpu": (oc["work"] - oc["cpu"]) / q,
        "unused": oc["capacity_loss"] / q,
        "gaps": hi - lo - oc["busy"],
    }
    check(sum(ns.values()) == hi - lo, "time identity")
    return dict(
        **ns,
        pre=first - lo,
        arrival=launch / q,
        inner=gap / q,
        drain=finish / q,
        tail=hi - last,
        cpu_cv_pct=100 * pstdev(costs) * len(costs) / sum(costs),
        equal_four=int(
            all(len([t for t in tasks if t[4] == w]) == 4 for w in range(q))
        ),
        rows=hi - lo,
        work=oc["work"] / q,
        slots=hi - lo - oc["work"] / q,
        other=d - a - (hi - lo),
        dispatch=d - c + b - a,
        wall=d - a,
        steady=median(v[3] - v[0] for v in sample["walls"][2:-1]),
        workers=oc["workers"],
        tasks=len(tasks),
    )


def iqr(v):
    a, _, b = quantiles(v, method="inclusive")
    return b - a


def summarize(d):
    files = sources()
    check(
        d["score"] == digest(RESULT)
        and d["forecast"] == digest(PRED)
        and d["probe"] == read(SCHED)["probe"]
        and d["ordered"] == {k: files[k]["ordered"] for k in CASES},
        "provenance",
    )
    check([[job[:2] for job in batch] for batch in d["batches"]] == design(), "order")
    forecast = read(PRED)["arms"]
    observed = read(RESULT)["v26"]["observed"]
    traces = {k: read(trace(k))["prior"]["primary"] for k in CASES}
    raw = defaultdict(list)
    for batch in d["batches"]:
        for k, p, r in batch:
            raw[k, p].append(inspect(r, traces[k], p))
    cells = {}
    for k in CASES:
        cells[k] = {}
        for p in P:
            g = raw[k, p]
            m = {s: median(r[s] for r in g) for s in g[0]}
            model = forecast[k]["v26"]
            f = model["stages"]["rows"]["detail"][p]
            check(f["tasks"] == m["tasks"], "forecast inventory")
            m.update(
                projected=model["ms"][p] * 1e6,
                bare=observed[k][p]["ms"] * 1e6,
                f_rows=f["ns"],
                f_service=f["ideal_ns"],
                f_slots=f["ns"] - f["ideal_ns"],
                service_iqr_pct=100 * iqr([r["service"] for r in g]) / m["service"],
                slots_iqr_ns=iqr([r["slots"] for r in g]),
                wall_iqr_pct=100 * iqr([r["wall"] for r in g]) / m["wall"],
                steady_iqr_pct=100 * iqr([r["steady"] for r in g]) / m["steady"],
                instrument_pct=median(100 * (r["wall"] / r["steady"] - 1) for r in g),
                drift_pct=100 * (m["steady"] / (observed[k][p]["ms"] * 1e6) - 1),
                activity_pct=median(100 * r["work"] / r["rows"] for r in g),
            )
            for name in ("rows", "service", "slots"):
                m[name + "_residual"] = m[name] - m["f_" + name]
            m["other_residual"] = m["other"] - (m["projected"] - m["f_rows"])
            cells[k][p] = m
    stats = {}
    for p in P:
        rows = [cells[k][p] for k in CASES]
        summary = {s: median(r[s] for r in rows) for s in rows[0]}
        for part in ("service", "work", "rows", "bare", "steady", "wall"):
            f = {"service": "f_service", "work": "f_service", "rows": "f_rows"}.get(
                part, "projected"
            )
            errors = [100 * (r[f] / r[part] - 1) for r in rows]
            scaled = [
                100
                * (
                    (cells[k][p][f] / cells[k]["1"][f])
                    / (cells[k][p][part] / cells[k]["1"][part])
                    - 1
                )
                for k in CASES
            ]
            summary[part + "_error"] = {
                "signed": median(errors),
                "absolute": median(map(abs, errors)),
                "under": sum(v < 0 for v in errors),
                "ratio_signed": median(scaled),
                "ratio_absolute": median(map(abs, scaled)),
                "ratio_under": sum(v < 0 for v in scaled),
            }
        per_run = [r for k in CASES for r in raw[k, p]]
        summary.update(
            balanced=sum(r["equal_four"] for r in per_run),
            negative_off_cpu=sum(r["off_cpu"] < 0 for r in per_run),
            min_off_cpu=min(r["off_cpu"] for r in per_run),
            partial=sum(r["workers"] < int(p) for r in per_run),
            slots_under=sum(r["slots_residual"] > 0 for r in rows),
        )
        stats[p] = summary
    # Compare relative error after removing T1 scale per workload. Each term
    # comes from one capture. Medians of the parts need not sum.
    decomp = {}
    for p in P[1:]:
        by_key = {}
        for k in CASES:
            c = cells[k]
            ratio = c[p]["projected"] / c["1"]["projected"]

            def residual(record, q, c=c):
                m = c[q]
                return {
                    "service": record["service"] - m["f_service"],
                    "off_cpu": record["off_cpu"],
                    "slots": record["slots"] - m["f_slots"],
                    "other": record["other"] - m["projected"] + m["f_rows"],
                }

            diffs = []
            for left, right in zip(raw[k, "1"], raw[k, p], strict=True):
                a, b = residual(left, "1"), residual(right, p)
                z = {x: (b[x] - ratio * a[x]) / right["wall"] * 100 for x in a}
                total = 100 * (1 - ratio * left["wall"] / right["wall"])
                check(abs(sum(z.values()) - total) < 1e-8, "scaling budget")
                diffs.append(dict(**z, total=total))
            by_key[k] = {x: median(v[x] for v in diffs) for x in diffs[0]}
        decomp[p] = by_key
    return {
        "cells": cells,
        "stats": stats,
        "scaling_gap_pct": decomp,
        "captures": sum(len(g) for g in raw.values()),
    }


if __name__ == "__main__":
    if len(sys.argv) > 1:
        save(RAW, collect(Path(sys.argv[1])))
        write(OUT, summarize(load(RAW)))
    data = summarize(load(RAW))
    check(data == read(OUT), "clock replay")
    print(data["captures"], "captures checked")
