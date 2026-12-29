"""Matched duplicate teardown. Coordinate-local force is diagnostic only."""

import argparse
import gzip
import json
import os
import subprocess
from pathlib import Path
from tempfile import TemporaryDirectory

if __package__:
    from .calibrate import PROBE, THREADS, digest
    from .compare import R30, SPEC, fixtures
else:
    from calibrate import PROBE, THREADS, digest
    from compare import R30, SPEC, fixtures

BINARY = PROBE.with_name("retire24")


def controls(width):
    return [
        json.dumps(
            {
                f"key{i:03}{j}": {"site": "s", "title": "t", "badges": []}
                for j in range(width)
            },
            separators=(",", ":"),
        )
        for i in range(160)
    ]


def collect(path):
    env = dict(os.environ, MIMALLOC_PURGE_DELAY="-1")
    env.pop("GENSON_PARALLEL", None)
    raw = {"source": R30, "probe": digest(BINARY), "samples": []}
    cases = dict(
        r30=fixtures(path)["r30"], **{f"width{w}": controls(w) for w in (1, 4, 8)}
    )
    with TemporaryDirectory() as tmp:
        for name, rows in cases.items():
            path = Path(tmp) / (name + ".ndjson")
            path.write_text("\n".join(rows) + "\n")
            for r in range(7):
                for k in range(len(THREADS)):
                    p = THREADS[(k + r) % len(THREADS)]
                    env["RAYON_NUM_THREADS"] = str(p)
                    for i in range(2):
                        local = bool((r + i) % 2)
                        clock = 2 if r % 2 == 0 else 1
                        cmd = [
                            BINARY,
                            str(p),
                            "infer",
                            "10",
                            path,
                            SPEC[2],
                            "100",
                            "false",
                            str(clock),
                            str(local).lower(),
                        ]
                        out = json.loads(subprocess.check_output(cmd, env=env))
                        raw["samples"].append(
                            dict(
                                round=r, case=name, p=p, clock=clock, local=local, **out
                            )
                        )
    return raw


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("source", type=Path)
    parser.add_argument("out", type=Path)
    args = parser.parse_args()
    data = collect(args.source)
    with args.out.open("xb") as out:
        out.write(
            gzip.compress(json.dumps(data, separators=(",", ":")).encode(), mtime=0)
        )
