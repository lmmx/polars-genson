"""Three-way randomized negative control, all original BARE runs retained."""

import gzip
from itertools import permutations
import json
from pathlib import Path
import random
from statistics import median
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "key_service"))
from context_c import read, write, P, BARE, check, digest
from experiment_c import trace, sources, locked, RESULT
from sources_c import SPEC, NAMES
from trace_work import run
from scores import summary
from evaluate import outside_band

RAW = HERE / "same_file.json.gz"
ALIASES = ("A", "copy", "rare")


def design():
    orders = {}
    rng = random.Random(148991)
    for src in NAMES:
        for p in P:
            runs = list(permutations(ALIASES)) * 2
            rng.shuffle(runs)
            orders[src, p] = runs
    blocks = []
    for i in range(12):
        batch = [[src, p, list(perms[i])] for (src, p), perms in orders.items()]
        rng.shuffle(batch)
        blocks.append(batch)
    return blocks


def collect(folder):
    locked(True)
    roster = sources(folder)
    blocks = design()
    for i, batch in enumerate(blocks):
        print("same-file round", i, flush=True)
        for job in batch:
            src, p, arms = job
            out = []
            for alias in arms:
                key = src + ("/rare" if alias == "rare" else "/plain")
                t = read(trace(key))["prior"]["primary"]
                obj = run(
                    SPEC, folder / roster[key]["file"], int(p), runs=11, binary=BARE
                )
                check(
                    obj["schema_hash"] == t["schema_hash"]
                    and obj["bytes"] == t["bytes"]
                    and obj["rows"] == t["rows"],
                    "mismatched call",
                )
                out.append(
                    dict(
                        file=t["sha256"],
                        schema=t["schema_hash"],
                        ms=[1000 * r["wall"] for r in obj["runs"]],
                    )
                )
            job.append(out)
    return dict(score=digest(RESULT), bare=digest(BARE), blocks=blocks)


def save(f, d):
    with f.open("xb") as stream:
        stream.write(
            gzip.compress(
                json.dumps(d, separators=(",", ":"), allow_nan=False).encode(), mtime=0
            )
        )


def load(f):
    return json.loads(gzip.decompress(f.read_bytes()))


def summarize(d):
    check(d["score"] == digest(RESULT), "stale score")
    check(
        [[job[:3] for job in batch] for batch in d["blocks"]] == design(),
        "different process order",
    )
    records = {(src, p): {a: [] for a in ALIASES} for src in NAMES for p in P}
    files = sources()
    for batch in d["blocks"]:
        for src, p, order, observations in batch:
            check(
                len({r["schema"] for r in observations}) == 1
                and observations[0]["schema"],
                "output mismatch",
            )
            for alias, r in zip(order, observations, strict=True):
                k = src + ("/rare" if alias == "rare" else "/plain")
                check(
                    files[k]["sha256"] == r["file"]
                    and len(r["ms"]) == 11
                    and min(r["ms"]) > 0,
                    "input mismatch",
                )
                records[src, p][alias].append(r["ms"][3:])
    rows = []
    for (src, p), arms in records.items():
        for k in ("copy", "rare"):

            def delta(i, n, arms=arms, k=k):
                def observed(a):
                    return median(t for block in arms[a][i : i + n] for t in block)

                return 100 * (observed(k) / observed("A") - 1)

            grouped = [delta(i, 3) for i in range(0, 12, 3)]
            rows.append(
                dict(
                    source=src,
                    p=p,
                    arm=k,
                    pooled=delta(0, 12),
                    groups=grouped,
                    individual=[delta(i, 1) for i in range(12)],
                )
            )

    def aggregate(rs):
        groups = [g for r in rs for g in r["groups"]]
        return dict(
            n=len(groups),
            outside=sum(map(outside_band, groups)),
            delta_pp=summary(groups),
            pooled_pp=summary(r["pooled"] for r in rs),
            pooled_outside=sum(outside_band(r["pooled"]) for r in rs),
            flips=sum(min(r["groups"]) < 0 < max(r["groups"]) for r in rs),
            consistently_outside=sum(
                all(map(outside_band, r["groups"]))
                and min(r["groups"]) * max(r["groups"]) > 0
                for r in rs
            ),
        )

    return dict(
        cells=rows,
        by_arm={
            k: {
                p: aggregate(
                    [r for r in rows if r["arm"] == k and p in (r["p"], "all")]
                )
                for p in ("all", *P)
            }
            for k in ("copy", "rare")
        },
    )


if __name__ == "__main__":
    out = HERE / "placebo.json"
    if len(sys.argv) > 1:
        save(RAW, collect(Path(sys.argv[1])))
        write(out, summarize(load(RAW)))
    check(summarize(load(RAW)) == read(out), "replay")
    print(read(out)["by_arm"]["copy"]["all"])
