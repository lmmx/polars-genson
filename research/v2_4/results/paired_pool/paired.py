"""Post-D counterfactual. Hold inputs and implementation, vary process and pool sharing."""

import json
import os
import random
import subprocess
import sys
from itertools import permutations
from pathlib import Path
from statistics import median, quantiles

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "row_fork"))
from run_d import (
    PRED,
    REC,
    RESULT,
    SPLIT,
    check,
    digest,
    locked,
    read,
    sources,
    trace,
    write,
)

# isort: split
import functools
import operator

from capture import simulate
from evaluate import outside_band
from placebo import load, save

DRIVER = REC.with_name("matched27")
BUILT = "6af44f7e4539f09069a0720052d431a2513cd09259aa20a78e692143adcea4c9"
COUNTS = HERE / "counts.json"
RAW = HERE / "observations.json.gz"
REPORT = HERE / "results.json"
CASES = [
    [s, "space", p]
    for m, s, _, _ in SPLIT["pairs"]
    if m == "space"
    for p in ("1", "2", "4")
] + [
    ["session", "escape", "2"],
    ["fragments", "escape", "4"],
    ["sector", "alternate", "2"],
    ["dots", "constant", "4"],
]
MODES = ("separate", "blocked", "mixed")


def keys(src, arm):
    return [src + "/plain", src + "/plain", src + "/" + arm]


def census(folder):
    locked(True)
    data = sources(folder)
    out = {}
    for key in sorted({k for src, arm, _ in CASES for k in keys(src, arm)}):
        print("count", key, flush=True)
        t = read(trace(key))["prior"]["primary"]
        s = simulate(t["spec"], folder / data[key]["file"])
        check(
            all(t[x] == s[x] for x in ("rows", "bytes", "schema_hash"))
            and all(s[x] == t["samples"][-1][x] for x in ("order", "visits"))
            and set(s["counts"])
            == {k for k, x in t["inventory"].items() if x == "work"},
            "coverage",
        )
        out[key] = s
    write(COUNTS, {"score": digest(RESULT), "driver": digest(REC), "arms": out})


def design():
    rng = random.Random(3137901)

    def orders():
        o = list(permutations(range(3))) * 2
        rng.shuffle(o)
        return [list(x) for x in o]

    layout = [orders() for _ in CASES]
    call = [orders() for _ in CASES]
    result = []
    for i in range(12):
        jobs = []
        for k, (src, arm, p) in enumerate(CASES):
            order = call[k][i]
            paths = layout[k][i]
            repeated = [[v] * 15 for v in order]
            interleaved = order * 3 + [item for group in orders() for item in group]
            for mode, schedule in zip(
                MODES,
                [
                    repeated,
                    [functools.reduce(operator.iadd, repeated, [])],
                    [interleaved],
                ],
                strict=True,
            ):
                jobs.append([src, arm, p, mode, paths, schedule])
        rng.shuffle(jobs)
        result.append(jobs)
    return result


def collect(folder):
    locked(True)
    roster = sources(folder)
    plan = design()
    for i, batch in enumerate(plan):
        print("paired round", i, flush=True)
        for job in batch:
            src, arm, p, _, layout, runs = job
            env = dict(os.environ, RAYON_NUM_THREADS=p, MIMALLOC_PURGE_DELAY="-1")
            env.pop("GENSON_PARALLEL", None)
            args = [folder / roster[keys(src, arm)[j]]["file"] for j in layout]
            results = []
            for run in runs:
                order = "".join(str(layout.index(j)) for j in run)
                results.append(
                    json.loads(
                        subprocess.check_output(
                            [DRIVER, "matched", *args, order], env=env
                        )
                    )
                )
            job.append(results)
    save(
        RAW,
        {
            "score": digest(RESULT),
            "driver": digest(DRIVER),
            "source": digest(HERE / "pair.rs"),
            "plan": plan,
        },
    )


def ratio(x, y):
    return 100 * (median(y) / median(x) - 1)


def analyze(d):
    lock = locked()
    check(d["driver"] == BUILT, "pair build")
    check(
        d["score"] == digest(RESULT)
        and d["source"] == digest(HERE / "pair.rs")
        and [[job[:6] for job in batch] for batch in d["plan"]] == design(),
        "order or source",
    )
    roster = sources()
    f = read(PRED)["arms"]
    counts = read(COUNTS)
    check(
        counts["score"] == digest(RESULT)
        and counts["driver"] == lock["binaries"][REC.name],
        "counts",
    )
    counter = counts["arms"]
    schemas = {}
    errors = {}
    for k, s in counter.items():
        t = read(trace(k))["prior"]["primary"]
        schemas[k] = t["schema_hash"]
        check(
            all(t[x] == s[x] for x in ("rows", "bytes", "schema_hash"))
            and all(s[x] == t["samples"][-1][x] for x in ("order", "visits"))
            and set(s["counts"])
            == {k for k, x in t["inventory"].items() if x == "work"}
            and sum(x["Ir"] for x in s["counts"].values()) == s["total_ir"],
            "full count",
        )
        v = f[k]["v27"]["stages"]
        errors[k] = {
            stage: 100 * (v[stage]["ir"]["1"] / record["Ir"] - 1)
            for stage, record in s["counts"].items()
            if record["Ir"]
        }
    groups = {(s, a, p, mode): [] for s, a, p in CASES for mode in MODES}
    total = 0
    for batch in d["plan"]:
        for s, a, p, mode, layout, runs, results in batch:
            labels = keys(s, a)
            check(len({schemas[k] for k in labels}) == 1, "different schemas")
            data = [[] for _ in range(3)]
            for run, r in zip(runs, results, strict=True):
                check(
                    r["threads"] == int(p)
                    and r["sizes"]
                    == [
                        [roster[labels[i]]["rows"], roster[labels[i]]["bytes"]]
                        for i in layout
                    ],
                    "sizes",
                )
                for j, event in zip(run, r["events"], strict=True):
                    q, wall, cpu, faults, h = event
                    check(
                        layout[q] == j
                        and h == schemas[labels[j]]
                        and wall > 0
                        and min(cpu, faults) >= 0,
                        "bad observation",
                    )
                    data[j].append((wall, cpu, faults))
                    total += 1
            check(all(len(g) == 15 for g in data), "repeats")
            groups[s, a, p, mode].append([g[3:] for g in data])
    cells = []
    for (s, a, p, mode), trials in groups.items():
        check(len(trials) == 12, "missing round")

        def delta(i, n, trial_arm, col=0, trials=trials):
            return ratio(
                *[
                    [row[col] for rep in trials[i : i + n] for row in rep[j]]
                    for j in [0, trial_arm]
                ]
            )

        base, _, alt = keys(s, a)
        result = {
            "source": s,
            "arm": a,
            "p": p,
            "mode": mode,
            "pred": 100 * (f[alt]["v27"]["ms"][p] / f[base]["v27"]["ms"][p] - 1),
            "row_ir": 100
            * (
                counter[alt]["counts"]["rows"]["Ir"]
                / counter[base]["counts"]["rows"]["Ir"]
                - 1
            ),
        }
        for j, k in ((1, "copy"), (2, "actual")):
            individual = [delta(i, 1, j) for i in range(12)]
            grouped = [delta(i, 3, j) for i in range(0, 12, 3)]
            q1, _, q3 = quantiles(individual, method="inclusive")
            result[k] = {
                "rounds": individual,
                "triplets": grouped,
                "pooled": delta(0, 12, j),
                "cpu": delta(0, 12, j, 1),
                "iqr_pp": q3 - q1,
                "flips": min(grouped) < 0 < max(grouped),
                "outside": sum(map(outside_band, grouped)),
                "stable": min(grouped) > 5 or max(grouped) < -5,
            }
        cells.append(result)
    summary = {}
    for mode in MODES:
        summary[mode] = {}
        for key in ("copy", "actual"):
            rows = [v[key] for v in cells if v["mode"] == mode]
            summary[mode][key] = {
                "cells": len(rows),
                "triplet_outside": sum(r["outside"] for r in rows),
                "pooled_outside": sum(outside_band(r["pooled"]) for r in rows),
                "flips": sum(r["flips"] for r in rows),
                "stable": sum(r["stable"] for r in rows),
                "iqr_pp": median(r["iqr_pp"] for r in rows),
            }
    return {
        "total": total,
        "raw": digest(RAW),
        "counts": digest(COUNTS),
        "full_ir_error_pct": errors,
        "summary": summary,
        "cells": cells,
    }


if __name__ == "__main__":
    if len(sys.argv) > 1:
        dest = Path(sys.argv[2])
        if sys.argv[1] == "counts":
            census(dest)
            sys.exit(0)
        check(sys.argv[1] == "capture", "command")
        collect(dest)
        write(REPORT, analyze(load(RAW)))
    r = analyze(load(RAW))
    check(r == read(REPORT), "replay")
    print(r["total"], r["summary"])
