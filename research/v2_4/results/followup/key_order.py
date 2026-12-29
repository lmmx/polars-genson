"""Isolate a positional key miss while keeping the object lookup path fixed."""

import argparse
import json
import random
from pathlib import Path
from statistics import median, quantiles
from tempfile import TemporaryDirectory

from residuals import HERE, FLAT, P, read, write, check, digest, witness, simulate
from shared import LOCAL
from common import REC
from book import MODEL
from merge.census import census
from evidence import checked, OLD, EVENTS

RAW = HERE / "key_order.json"
REPORT = HERE / "contrasts.json"
KEYS = (7, 31)
SETS = {"calibration": [5, 23], "width": [11], "burst": [7, 17]}


def generate(w, length, burst):
    keys = [f"t{k:03}" + ("z" * (length - 4)) for k in range(w)]
    period = 4 if burst else 1
    a, b = [], []
    for i in range(w * 16 * 12):
        pos = (i // period) % w
        # The only string slot visits each position. In the shifted arm
        # it visits key (2*pos)%w, which is a permutation for all odd w.
        values = [
            (f"experiment_{i:05}" if burst else "xy")
            if k == pos
            else (10000 + (i % 80000) if burst else 1025)
            for k in range(w)
        ]
        for rows, order in ((a, keys), (b, keys[pos:] + keys[:pos])):
            rows.append(
                json.dumps(dict(zip(order, values, strict=True)), separators=(",", ":"))
            )
    return a, b


def summarize(c):
    acc = {p: {} for p in P}
    for p in P:
        blocks = c[p]["blocks"]
        checked(
            [{k: b[k] for k in OLD} for b in blocks],
            [{k: b[k] for k in EVENTS} for b in blocks],
        )
        acc[p] = {key: sum(b[key] for b in blocks) for key in sorted(OLD | EVENTS)}
    return acc


def probe(name, w, length, burst, tmp):
    out = {}
    for tag, rows in zip(("static", "rotate"), generate(w, length, burst), strict=True):
        path = tmp / (tag + ".ndjson")
        path.write_text("\n".join(rows) + "\n")
        counter = simulate(FLAT, path)
        c = {p: census(FLAT, path, int(p), binary=LOCAL) for p in P}
        check(
            all(
                x["schema_hash"] == counter["schema_hash"] and x["rows"] == len(rows)
                for x in c.values()
            ),
            "invalid control",
        )
        out[tag] = dict(
            source=digest(path),
            counts=counter,
            inventory=summarize(c),
            blocks={p: c[p]["blocks"] for p in P},
            runs={p: [] for p in P},
        )
    verify(out, w)
    jobs = [(p, x) for p in P for x in [True, False] * 6]
    rng = random.Random(991900 + 10 * w + length)
    rng.shuffle(jobs)
    for p, first in jobs:
        for tag in ("static", "rotate") if first else ("rotate", "static"):
            plan, obs = witness(
                FLAT, tmp / (tag + ".ndjson"), int(p), 6, calibration=True
            )
            check(
                plan["schema_hash"] == out[tag]["counts"]["schema_hash"]
                and plan["stages"]["rows"]["tasks"] == 4 * int(p),
                "unmatched worker",
            )
            out[tag]["runs"][p].append(obs["stages"]["rows"])
    return dict(name=name, width=w, length=length, order=jobs, arms=out)


def verify(out, w):
    a, b = out["static"], out["rotate"]
    check(
        a["source"] != b["source"]
        and all(
            a["counts"][k] == b["counts"][k] for k in ("rows", "bytes", "schema_hash")
        ),
        "unmatched inputs",
    )
    for p in P:
        x, y = a["inventory"][p], b["inventory"][p]
        check(
            x["key_hits"] > y["key_hits"] and x["objects"] == w * 4 * int(p),
            "missing contrast",
        )
        check(all(x[k] == y[k] for k in x if k != "key_hits"), "unmatched path")
        for r, s in zip(a["blocks"][p], b["blocks"][p], strict=True):
            check(
                all(r[k] == s[k] for k in r if k != "key_hits"),
                "unmatched local inventory",
            )


def collect():
    with TemporaryDirectory() as tmp:
        results = []
        for category, widths in SETS.items():
            for w in widths:
                for length in KEYS:
                    print(category, w, length, flush=True)
                    results.append(
                        probe(category, w, length, category == "burst", Path(tmp))
                    )
    return dict(
        price=digest(MODEL), rec=digest(REC), count=digest(LOCAL), cases=results
    )


def analyze(data):
    check(data["price"] == digest(MODEL), "changed price")
    book = read(MODEL)["rows"]
    points = []
    check(
        [(c["name"], c["width"], c["length"]) for c in data["cases"]]
        == [(k, w, n) for k in SETS for w in SETS[k] for n in KEYS],
        "contrast roster",
    )
    for c in data["cases"]:
        verify(c["arms"], c["width"])
        a, b = c["arms"]["static"], c["arms"]["rotate"]
        for p in P:
            check(
                all(c["order"].count([p, f]) == 6 for f in (True, False)),
                "unbalanced order",
            )
            x, y = a["inventory"][p], b["inventory"][p]
            hits = x["key_hits"] - y["key_hits"]
            price = book["rates"][p]
            ratio = x["object_hits"] / x["object_visits"]
            preliminary = book["unit"]["miss"] * (
                ratio * price["stable"] + (1 - ratio) * price["lookup"]
            )
            deltas = [
                (r["work"] - l["work"]) / hits
                for l, r in zip(a["runs"][p], b["runs"][p], strict=True)
            ]
            check(len(deltas) == 12, "missing repetitions")
            q1, q2, q3 = quantiles(deltas, method="inclusive")
            ir = (
                (
                    b["counts"]["counts"]["rows"]["Ir"]
                    - a["counts"]["counts"]["rows"]["Ir"]
                )
                / hits
                if p == "1"
                else None
            )
            points.append(
                dict(
                    set=c["name"],
                    w=c["width"],
                    length=c["length"],
                    p=p,
                    misses=hits,
                    Ir=ir,
                    expected=preliminary,
                    measured=q2,
                    quartiles=[q1, q3],
                    positive=sum(v > 0 for v in deltas),
                )
            )
    train = [v for v in points if v["set"] == "calibration"]
    tests = {}
    for category in ("width", "burst"):
        for p in P:
            group = [v for v in points if v["set"] == category and v["p"] == p]
            for item in group:
                item["alternative"] = median(
                    v["measured"]
                    for v in train
                    if v["length"] == item["length"] and v["p"] == p
                )
            tests[category + "-" + p] = {
                k: median(abs(x[k] - x["measured"]) for x in group)
                for k in ("expected", "alternative")
            }
    positive = all(p["measured"] > 0 for p in points)
    transfer = all(t["alternative"] < t["expected"] for t in tests.values())
    return dict(
        points=points,
        mae_ns=tests,
        positive=positive,
        transfer=transfer,
        warrants_trial=positive and transfer,
    )


if __name__ == "__main__":
    args = argparse.ArgumentParser()
    args.add_argument("--collect", action="store_true")
    if args.parse_args().collect:
        write(RAW, collect(), compact=True)
        write(REPORT, analyze(read(RAW)))
    check(analyze(read(RAW)) == read(REPORT), "replay")
    print(read(REPORT)["mae_ns"], read(REPORT)["warrants_trial"])
