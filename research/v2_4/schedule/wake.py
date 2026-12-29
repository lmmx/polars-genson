"""Measure readiness and task granularity controls without any inference timings."""

import argparse
import gzip
import json
import os
import subprocess
from collections import defaultdict
from itertools import product
from pathlib import Path
from statistics import median

if __package__:
    from .account import require
    from .calibrate import PROBE, THREADS, digest
else:
    from account import require
    from calibrate import PROBE, THREADS, digest

WAKE = PROBE.with_name("wake24")
COUNTS = [1, 2, 3, 4, 5, 6, 8, 12, 16, 32, 64, 100]
MEANS = [0, 1000, 4000, 16000, 64000]


def collect(mode):
    raw = {"probe": digest(WAKE), "mode": mode, "runs": []}
    for repeat in range(3):
        for i in range(len(THREADS)):
            p = THREADS[(i + repeat) % len(THREADS)]
            env = dict(os.environ, RAYON_NUM_THREADS=str(p), MIMALLOC_PURGE_DELAY="-1")
            rows = json.loads(
                subprocess.check_output([WAKE, str(p), str(repeat), mode], env=env)
            )
            raw["runs"].append([p, repeat, rows])
    return raw


def groups(raw, mode):
    require(raw["mode"] == mode, "wrong experiment")
    counts, means = (COUNTS, MEANS) if mode == "probe" else ([7, 13, 20], [2000, 32000])
    keys = {
        (n, body, direction, pause)
        for n, body, pause in product(counts, means, (0, 64_000))
        for direction in range(3 if n > 1 and body else 1)
    }
    require(
        sorted((p, seed) for p, seed, _ in raw["runs"])
        == list(product(THREADS, range(3))),
        "missing process",
    )
    result = defaultdict(list)
    for p, _, rows in raw["runs"]:
        observed = defaultdict(int)
        for row in rows:
            n, mean, direction, pause, before, span, cpu, starts, gap, work, tail = row
            key = (n, mean, direction, pause)
            observed[key] += 1
            require(
                0 <= tail <= span
                and 1 <= len(starts) <= min(p, n)
                and sorted(starts) == starts
                and 0 <= starts[0] <= starts[-1] <= span - tail
                and n * (mean - 1) <= work <= span * p
                and 0 <= gap <= span * p - work
                and before >= pause
                and cpu >= 0,
                "impossible launch",
            )
            result[p, *key].append((span, cpu, starts, gap, work, tail))
        require(
            set(observed) == keys and set(observed.values()) == {7},
            "bad primitive inventory",
        )
    return result


def prices(raw):
    table = {str(p): {} for p in THREADS}
    for (p, n, mean, orientation, pause), data in sorted(groups(raw, "probe").items()):
        arrivals = [
            median(
                starts[i] if i < len(starts) else span for span, _, starts, *_ in data
            )
            for i in range(min(n, p))
        ]
        gaps = [
            gap / (n - len(starts))
            for _, _, starts, gap, _, _ in data
            if n > len(starts)
        ]
        key = f"{n}-{mean}-{orientation}-{pause}"
        table[str(p)][key] = [
            arrivals,
            median(gaps) if gaps else 0,
            median(tail for *_, tail in data),
        ]
    return {"counts": COUNTS, "means": MEANS, "table": table}


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("mode", choices=["probe", "check"])
    parser.add_argument("path", type=Path)
    args = parser.parse_args()
    data = collect(args.mode)
    with args.path.open("xb") as out:
        out.write(
            gzip.compress(json.dumps(data, separators=(",", ":")).encode(), mtime=0)
        )
    groups(data, args.mode)
