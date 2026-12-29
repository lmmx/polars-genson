"""Matched r30 and synthetic counterfactuals. Development only."""

import argparse
import gzip
import json
import os
import subprocess
from hashlib import sha256
from pathlib import Path
from tempfile import TemporaryDirectory

if __package__:
    from .calibrate import HERE, PROBE, THREADS, digest, run
else:
    from calibrate import HERE, PROBE, THREADS, digest, run

BARE = PROBE.with_name("bare_driver")
SPEC = ["infer", "sitelinks", "sitelinks_forced"]
R30 = json.loads((HERE.parents[1] / "v2_3/split.json").read_text())["reserve"]["r30"]


def synthetic(packed):
    # Same 64 ordered unique rows, 6,336 repeats, exact row multiset for
    # each of the 16 parse blocks. Change only their first arrival groups.
    def row(i):
        return json.dumps(
            {
                f"slot{i:02}-{j}": {"site": "s", "title": "t", "badges": []}
                for j in range(4)
            },
            separators=(",", ":"),
        )

    rows = [row(0)] * 6400
    for i in range(64):
        block, item = divmod(i, 4)
        rows[block * 400 + item * (1 if packed else 100)] = row(i)
    return rows


def fixtures(path):
    import polars as pl

    if digest(path) != R30:
        raise ValueError("expected development r30")
    real = (
        pl.read_parquet(path, columns=["sitelinks"])["sitelinks"].drop_nulls().to_list()
    )
    return {"r30": real, "packed": synthetic(True), "spread": synthetic(False)}


def cases():
    return {
        "r30": ("r30", 100, False),
        "small": ("r30", 25, False),
        "large": ("r30", 400, False),
        "one": ("r30", 2699, False),
        "serial_check": ("r30", 100, True),
        "packed": ("packed", 100, False),
        "spread": ("spread", 100, False),
    }


def bare(path, p):
    env = dict(os.environ, RAYON_NUM_THREADS=str(p), MIMALLOC_PURGE_DELAY="-1")
    env.pop("GENSON_PARALLEL", None)
    return json.loads(
        subprocess.check_output(
            [BARE, SPEC[0], path, *SPEC[1:], "--runs", "9"], env=env
        )
    )


def manifest(rows):
    return {
        "rows": len(rows),
        "bytes": sum(len(r.encode()) for r in rows),
        "ordered_sha": sha256("\n".join(rows).encode()).hexdigest(),
        "blocks": [
            sha256("\n".join(sorted(rows[i : i + 400])).encode()).hexdigest()
            for i in range(0, len(rows), 400)
        ],
    }


def collect(path):
    parquet = path
    inputs = fixtures(path)
    cases_spec = cases()
    out = {
        "source": R30,
        "bare_driver": digest(BARE),
        "probe": digest(PROBE),
        "inputs": {name: manifest(rows) for name, rows in inputs.items()},
        "cases": cases_spec,
        "samples": [],
    }
    with TemporaryDirectory() as tmp:
        files = {}
        for name, rows in inputs.items():
            file = files[name] = Path(tmp) / f"{name}.ndjson"
            if any("\n" in r or "\r" in r or not r.strip() for r in rows):
                raise ValueError("NDJSON round trip would change fixture")
            file.write_text("\n".join(rows) + "\n")
        # Counterbalance process order, share no mutable pool across arms.
        entries = list(cases_spec.items())
        for r in range(9):
            for k in range(len(entries)):
                name, (source, chunk, inner) = entries[(r + k) % len(entries)]
                path = files[source]
                for t in range(len(THREADS)):
                    p = THREADS[(r + k + t) % len(THREADS)]
                    clock = 2 if r % 2 == 0 else 1
                    arm = run(
                        p, "infer", 10, path, SPEC[2], chunk, str(inner).lower(), clock
                    )
                    sample = dict(round=r, case=name, p=p, clock=clock, **arm)
                    if chunk == 100 and not inner:
                        sample["bare"] = bare(parquet if source == "r30" else path, p)
                    out["samples"].append(sample)
    return out


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("source", type=Path)
    parser.add_argument("destination", type=Path)
    args = parser.parse_args()
    data = collect(args.source)
    with args.destination.open("xb") as out:
        out.write(
            gzip.compress(json.dumps(data, separators=(",", ":")).encode(), mtime=0)
        )
