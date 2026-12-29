"""Independent parser controls. Actual aggregate service conditions ALL schedules."""

import json
import random
import sys
from collections import defaultdict
from hashlib import sha256
from pathlib import Path
from statistics import median
from tempfile import TemporaryDirectory

from scan_book import HERE, PRICE, RAW, check, digest, load, read, tables, write
from schedule_loss import forecast

# isort: split
import itertools

from capacity import PROBE, SCHED, STAGES, probe, save
from schedule.account import occupancy

MODES = ["original", "fixed", "duration"]
ROWS = HERE / "parser.json.gz"
SCORE = HERE / "transfer.json"
FAMILIES = {"digits": 3, "rotate": 9, "mixture": 17}
BLOCKS = [16, 64, 256, 1024, 3072]
TAILS = [0, 12]


def design():
    rng = random.Random(926541)
    runs = []
    for _ in range(9):
        jobs = [[family, b, k] for family in FAMILIES for b in BLOCKS for k in TAILS]
        rng.shuffle(jobs)
        runs.append(jobs)
    return runs


def strings(family, block, trim):
    check(family in FAMILIES and block in BLOCKS and trim in TAILS, "case")
    w = FAMILIES[family]
    fields = [f"probe7_{family}_{block:04}_{trim:02}_{j:02}" for j in range(w)]
    for i in range(16 * block - trim):
        values = [100000 + (i * 97 + j * 737) % 900000 for j in range(w)]
        if family == "mixture":
            values = [str(x) if j % 3 == 1 else x for j, x in enumerate(values)]
        keys = fields[i % w :] + fields[: i % w] if family == "rotate" else fields
        yield json.dumps(dict(zip(keys, values, strict=True)), separators=(",", ":"))


def fingerprint(job):
    data = "\n".join(strings(*job)).encode()
    return data, sha256(data).hexdigest()


def collect():
    check(digest(PROBE) == read(SCHED)["probe"], "observer")
    rounds = design()
    with TemporaryDirectory() as td:
        paths = {}
        for i, job in enumerate(rounds[0]):
            data, sig = fingerprint(job)
            f = Path(td) / f"{i}.jsonl"
            f.write_bytes(data)
            paths[tuple(job)] = f, sig
        for i, batch in enumerate(rounds):
            print("contrast round", i, flush=True)
            for job in batch:
                path, sig = paths[tuple(job)]
                o = probe(4, "infer", 10, path, "default_ndjson", 100, "false", 2)
                job.extend([sig, o])
    save(ROWS, {"table": digest(PRICE), "probe": digest(PROBE), "rounds": rounds})


def measure(r, b, trim):
    check(len(r["events"]) == 4 and len(r["walls"]) == 10 and r["hash"], "capture")
    for a, l, h, d, proc in r["walls"]:
        check(a <= l < h <= d and proc > 0, "wall")
    events = defaultdict(list)
    for w, data in enumerate(r["events"]):
        for stage, i, k, start, end, ca, cb in data:
            check(l <= start <= end <= h and 0 < ca <= cb, "bounds")
            events[stage].append((start, end, i, k, w, ca, cb))
    check(
        set(events) == set(STAGES) | {"parse"}
        and all(len(events[s]) == 1 for s in STAGES),
        "inventory",
    )
    stages = [events[s][0] for s in STAGES]
    check(
        all(x[1] <= y[0] and x[4] == y[4] for x, y in itertools.pairwise(stages)),
        "order",
    )
    lo, hi = stages[0][:2]
    tasks = events["parse"]
    check(
        sorted((t[2], t[3]) for t in tasks)
        == [(i, b - (i == 15) * trim) for i in range(16)]
        and all(lo <= x[0] <= x[1] <= hi for x in tasks),
        "task coverage",
    )
    oc = occupancy(tasks, 4)
    check(oc["nested"] == 0, "not a single-level fork")
    return oc["work"] / 4, hi - lo


def score(d, book):
    check(
        d["probe"] == read(SCHED)["probe"]
        and d["table"] == digest(PRICE)
        and [[r[:3] for r in batch] for batch in d["rounds"]] == design(),
        "provenance",
    )
    digests = {tuple(job): fingerprint(job)[1] for job in design()[0]}
    samples = defaultdict(list)
    hashes = {}
    for batch in d["rounds"]:
        for family, b, t, sig, r in batch:
            k = family, b, t
            check(
                digests[k] == sig and hashes.setdefault(k, r["hash"]) == r["hash"],
                "identity",
            )
            samples[k].append(measure(r, b, t))
    rows = []
    for (family, b, t), g in sorted(samples.items()):
        ideal = median(x for x, _ in g)
        slots = median(y - x for x, y in g)
        wall = median(y for x, y in g)
        weights = [4 * ideal * n / (16 * b - t) for n in ([b] * 15 + [b - t])]
        methods = {}
        for mode in MODES:
            cost, used = forecast(weights, book, mode)
            methods[mode] = {
                "loss_ns": cost,
                "supported": used,
                "slot_error_us": abs(cost - slots) / 1000,
                "row_error_pct": abs((ideal + cost) / wall - 1) * 100,
            }
        rows.append(
            {
                "family": family,
                "block": b,
                "trim": t,
                "ideal_ns": ideal,
                "loss_ns": slots,
                "wall_ns": wall,
                "methods": methods,
            }
        )

    def agg(group):
        return {
            mode: {
                "cells": len(group),
                "used": sum(r["methods"][mode]["supported"] for r in group),
                **{
                    k: median(r["methods"][mode][k] for r in group)
                    for k in ("slot_error_us", "row_error_pct")
                },
            }
            for mode in MODES
        }

    pooled = agg(rows)
    f, old, duration = [pooled[k] for k in ("fixed", "original", "duration")]
    tests = book["increased"] | {
        "vs_original": f["slot_error_us"] <= 0.8 * old["slot_error_us"],
        "vs_duration": f["slot_error_us"] < duration["slot_error_us"],
        "row": f["row_error_pct"] < old["row_error_pct"],
    }
    return {
        "raw": digest(ROWS),
        "cells": rows,
        "pooled": pooled,
        "families": {k: agg([r for r in rows if r["family"] == k]) for k in FAMILIES},
        "tests": tests,
        "warrants_trial": all(tests.values()),
    }


if __name__ == "__main__":
    book = tables(load(RAW))
    check(book == read(PRICE), "prices")
    if len(sys.argv) > 1 and sys.argv[1] == "collect":
        collect()
        write(SCORE, score(load(ROWS), book))
    result = score(load(ROWS), book)
    check(result == read(SCORE), "replay")
    print(result["pooled"], result["tests"])
