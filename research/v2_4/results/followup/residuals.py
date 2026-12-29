"""Examine the spent B tails. No forecast or held-out score imports this file."""

import argparse
import json
from pathlib import Path
import random
import sys
from tempfile import TemporaryDirectory
from statistics import median

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "transfer"))
from shared import P, read, write, digest, check
from runner import tracefile, sources, locked, PRED, RESULT
from inventory import witness
from capture import simulate
from probes import row_cases, PRICES, FLAT
from reader_probe import readers, KNOWN, pl

# Denominator sensitivity, unchanged instructions with positional key
# misses, underpredicted parallel walls, and multiple layouts of one input.
B_CASES = (
    "airports/plain",
    "airports/serial",
    "species/plain",
    "species/serial",
    "rotor/plain",
    "rotor/plain.rotate",
    "windvectors/plain",
    "ion/claims",
    "ticker/automatic",
    "ticker/forced",
    "ports/sites",
    "vectors/known",
    "vectors/known.raw",
    "vectors/known.pages",
    "vectors/cold",
)
PROBES = (
    "stream-6-int",
    "stream-16-real",
    "path-12-permute",
    "reader-bulk-many",
    "reader-small-plain",
)


def old_controls(folder):
    for name, rows in row_cases():
        if name in PROBES:
            dest = folder / (name + ".ndjson")
            dest.write_text("\n".join(rows) + "\n")
            yield name, FLAT, dest
    for name, rows, opts in readers():
        if name in PROBES:
            dest = folder / (name + ".parquet")
            pl.DataFrame({"labels": rows}).write_parquet(dest, **opts)
            yield name, KNOWN, dest


def capture(folder):
    locked(True)
    roster = sources(folder)
    cases = {}
    full = {}
    for key in B_CASES:
        trace = read(tracefile(key))
        t = trace["primary"]
        path = folder / roster[key]["file"]
        cases[key] = (t["spec"], path, t)
        print("full", key, flush=True)
        s = simulate(t["spec"], path)
        check(
            all(t[f] == s[f] for f in ("bytes", "rows", "schema_hash"))
            and set(s["counts"]) == set(t["samples"][-1]["counts"]),
            "unmatched full count",
        )
        full[key] = s
    with TemporaryDirectory() as tmp:
        for name, spec, path in old_controls(Path(tmp)):
            c = read(PRICES / (name + ".json"))
            check(c["sha256"] == digest(path) and c["spec"] == spec, "bad control")
            cases[name] = (spec, path, c)
        check(len(cases) == len(B_CASES) + len(PROBES), "roster")
        out = {k: {p: [] for p in P} for k in cases}
        jobs = [(k, p) for k in cases for p in P]
        orders = []
        rng = random.Random(9720155)
        for i in range(9):
            print("round", i, flush=True)
            rng.shuffle(jobs)
            orders.append(list(jobs))
            for k, p in jobs:
                spec, path, t = cases[k]
                plan, s = witness(spec, path, int(p), 6, calibration=True)
                check(plan == t["sched"][p], "different schedule")
                out[k][p].append(
                    dict(window=s["window"], glue=s["glue"], stages=s["stages"])
                )
    return dict(
        score=digest(RESULT),
        forecasts=digest(PRED),
        full=full,
        order=orders,
        observed=out,
    )


def describe(records):
    check(
        records["score"] == digest(RESULT) and records["forecasts"] == digest(PRED),
        "score changed",
    )
    forecasts = read(PRED)["arms"]
    times = read(RESULT)["v25"]["observed"]
    by_arm = {}
    for name, sim in records["full"].items():
        v = forecasts[name]["v25"]
        out = {}
        for p in P:
            native = records["observed"][name][p]
            row = {}
            for k, item in v["stages"].items():
                if item.get("empty"):
                    continue
                f = item["detail"][p]

                def get(key, native=native, k=k):
                    return median(x["stages"][k][key] for x in native)

                cell = {
                    "Ir": sim["counts"][k]["Ir"],
                    "estimated_1T_Ir": item["ir"]["1"],
                    "predicted_ns": item["ns"][p],
                    "measured_ns": get("span")
                    if k != "glue"
                    else median(x["glue"] for x in native),
                }
                if k != "glue" and get("tasks") and get("tasks") == f["tasks"]:
                    # A worker union counts each worker once and a global union
                    # counts simultaneous tasks once. Subtraction is per run.
                    factors = []
                    for x in native:
                        s = x["stages"][k]
                        ideal = s["work"] / int(p)
                        nonideal = s["span"] - s["gap"] - ideal
                        check(nonideal >= 0, "capacity")
                        factors.append([ideal, nonideal, s["gap"]])
                    cell.update(
                        ideal_ns=f["ideal_ns"],
                        wall_above_ideal_ns=item["ns"][p] - f["ideal_ns"],
                        measured_ideal_ns=median(x[0] for x in factors),
                        busy_excess_ns=median(x[1] for x in factors),
                        gap_ns=get("gap"),
                    )
                row[k] = cell
            out[p] = dict(
                stages=row,
                window_ns=median(x["window"] for x in native),
                original_ns=times[name][p]["ms"] * 1e6,
            )
        by_arm[name] = out
    comparisons = {}
    for name in PROBES:
        r = read(PRICES / (name + ".json"))
        k = "rows" if name.startswith(("stream", "path")) else "parquet_read"
        comparison = {}
        for p in P:

            def amount(obs, p=p, k=k):
                return median(x["stages"][k]["span"] for x in obs[p])

            comparison[p] = 100 * (
                amount(records["observed"][name]) / amount(r["native"]) - 1
            )
        comparisons[name] = comparison
    return dict(cells=by_arm, controls_shift_pct=comparisons)


if __name__ == "__main__":
    arg = argparse.ArgumentParser()
    arg.add_argument("--data", type=Path)
    opt = arg.parse_args()
    raw = HERE / "observations.json"
    output = HERE / "decomposition.json"
    if opt.data:
        write(raw, capture(opt.data), compact=True)
        write(output, describe(read(raw)))
    else:
        check(read(output) == describe(read(raw)), "bad diagnostic")
        print("diagnostics replayed")
