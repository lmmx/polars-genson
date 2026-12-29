"""Measure independent scheduler primitives and check them at other granularities."""

import argparse
import json
import os
import platform
import subprocess
from collections import defaultdict
from hashlib import sha256
from pathlib import Path
from statistics import median

if __package__:
    from .project import fork
else:
    from project import fork

HERE = Path(__file__).resolve().parent
TARGET = Path(os.environ.get("CARGO_TARGET_DIR", HERE / "target"))
PROBE = TARGET / "release/examples/schedule24"
THREADS = (1, 2, 4)


def digest(path):
    return sha256(Path(path).read_bytes()).hexdigest()


def run(p, command, runs, *args):
    env = dict(os.environ, RAYON_NUM_THREADS=str(p), MIMALLOC_PURGE_DELAY="-1")
    env.pop("GENSON_PARALLEL", None)
    return json.loads(
        subprocess.check_output(
            [PROBE, str(p), command, str(runs), *map(str, args)], env=env
        )
    )


def collect():
    raw = {
        "probe": digest(PROBE),
        "cpu": next(
            x
            for x in Path("/proc/cpuinfo").read_text().splitlines()
            if x.startswith("model name")
        ),
        "system": platform.platform(),
        "rustc": subprocess.check_output(["rustc", "-V"], text=True).strip(),
        "dispatch": {},
        "waves": {},
    }
    for p in THREADS:
        raw["dispatch"][str(p)] = [run(p, "dispatch", 5) for _ in range(13)]
        raw["waves"][str(p)] = run(p, "primitives", 21)
    return raw


def calibrate(raw):
    prices = {"version": "2.4.0-schedule", "dispatch_ns": {}, "startup": {}, "fork": {}}
    for p in THREADS:
        key = str(p)
        dispatch = raw["dispatch"][key]
        if len(dispatch) != 13 or any(
            len(o[k]) != 5 for o in dispatch for k in ("warm", "parked")
        ):
            raise ValueError("incomplete dispatch probe")
        prices["dispatch_ns"][key] = median(sum(x) for o in dispatch for x in o["warm"])
        prices["startup"][key] = {
            "build_ns": median(o["build"] for o in dispatch),
            "first_ns": median(sum(o["first"]) for o in dispatch),
            "parked_ns": median(sum(x) for o in dispatch for x in o["parked"]),
        }
        groups = defaultdict(list)
        for n, budget, elapsed, tail, work, peak, arrivals, gaps in raw["waves"][key]:
            if not (
                0 <= tail <= elapsed
                and 0 <= peak <= work <= elapsed * p
                and work >= n * budget
                and (min(n, p) >= len(arrivals) > 0 if n else not arrivals)
                and 0 <= gaps <= elapsed * p - work
            ):
                raise ValueError("impossible wave")
            if budget == 25_000:
                groups[n].append((elapsed, tail, arrivals, gaps))
        if set(groups) != {0, 1, 2, 3, 4, 6, 8, 12, 16, 32, 64, 100}:
            raise ValueError("missing primitive")
        table = prices["fork"][key] = {}
        for n, rows in sorted(groups.items()):
            if len(rows) != 21:
                raise ValueError("incomplete calibration wave")
            # A worker not yet seen by the end is right-censored there.
            arrivals = [
                median(a[i] if i < len(a) else end for end, _, a, _ in rows)
                for i in range(min(n, p))
            ]
            gap = [g / (n - len(a)) for _, _, a, g in rows if n > len(a)]
            table[str(n)] = {
                "arrivals_ns": arrivals,
                "tail_ns": median(t for _, t, _, _ in rows),
                "gap_ns": median(gap) if gap else 0,
                "censored": sum(len(a) < min(n, p) for _, _, a, _ in rows),
            }
    return prices


def check_granularity(raw, prices):
    """On other work lengths take demand only from independent 1T tasks."""
    controls = {}
    for p in THREADS:
        waves = defaultdict(list)
        for n, budget, elapsed, _, service, _, starts, _ in raw["waves"][str(p)]:
            if budget in (500, 5_000) and n:
                waves[n, budget].append((elapsed, service, len(starts)))
        for (n, budget), rows in sorted(waves.items()):
            if p == 1:
                controls[n, budget] = median(s for _, s, _ in rows)
            demand = controls[n, budget]
            projected = fork([[1] * n], demand, p, prices, prior_ns=0)
            yield {
                "p": p,
                "n": n,
                "task_budget": budget,
                "demand_ns": demand,
                "actual_ns": median(t for t, _, _ in rows),
                "projected_ns": projected["ns"],
                "projected_workers": projected["worker_groups"],
                "actual_workers": median(k for _, _, k in rows),
            }


def dump(path, obj):
    path.parent.mkdir(exist_ok=True, parents=True)
    with path.open("x") as out:
        print(json.dumps(obj, separators=(",", ":")), file=out)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("directory", type=Path)
    args = parser.parse_args()
    data = collect()
    dump(args.directory / "scheduler.json", data)
    prices = calibrate(data)
    dump(args.directory / "prices.json", prices)
    dump(args.directory / "granularity.json", list(check_granularity(data, prices)))
