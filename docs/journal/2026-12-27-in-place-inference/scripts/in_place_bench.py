"""Shipped inference against reading in place, on in_place_bench's binaries.

    python3 in_place_bench.py <bin dir> <data dir> <out.json> [--rounds N] [--only a,b]

Each run is a fresh process, the two ways in the order A B B A. Reports the medians, and a
verdict by the scorecard's rule on times: a change of 3% or more, the interquartile ranges
apart. The binaries: `bench`, and `bench-alloc` built with `alloc-stats`.
"""

import argparse
import json
import os
import statistics
import subprocess
from pathlib import Path

WD = [(c, "claims", "claims") for c in ("c0", "s30", "r50", "s90")]
WD += [(c, f, f"map:{f}") for c in ("c0", "s30", "r50") for f in ("labels", "descriptions", "aliases")]
WD += [("c0", "sitelinks", "forced:sitelinks")]
SYNTH = [
    "narrow",
    "wide",
    "deep_escaped",
    "hetero",
    "events",
    "api_logs",
    "map_churn",
    "nested",
    "mixed",
    "skew",
    "churn_records",
    "churn_leaves",
    "churn_giant",
    "churn_lists",
    "late_refusal",
    "php_empties",
    "text_wide",
    "text_long",
    "text_many",
    "text_small",
    "text_beside_1",
    "text_beside_4",
    "text_beside_8",
    "text_giant",
    "text_few",
    "churn_scalars",
    "pool_16",
    "pool_64",
    "late_churn",
]


def cases(data):
    for chunk, field, mode in WD:
        yield f"{chunk}_{field}", [data / "wd" / f"{chunk}.parquet", field, mode]
    yield "pp_claims", [data / "synth" / "pp_claims.ndjson", "-", "claims"]
    for name in SYNTH:
        yield name, [data / "synth" / f"{name}.ndjson", "-", "default"]


def run(binary, args, in_place, threads):
    env = {**os.environ, "RAYON_NUM_THREADS": str(threads), "GENSON_IN_PLACE": str(int(in_place))}
    return json.loads(
        subprocess.run([binary, *map(str, args)], env=env, check=True, capture_output=True, text=True).stdout
    )


def verdict(a, b):
    qa, qb = statistics.quantiles(a, n=4), statistics.quantiles(b, n=4)
    change = statistics.median(b) / statistics.median(a) - 1
    apart = qa[2] < qb[0] or qb[2] < qa[0]
    return "=" if abs(change) < 0.03 or not apart else ("faster" if change < 0 else "SLOWER")


if __name__ == "__main__":
    p = argparse.ArgumentParser()
    p.add_argument("bin", type=Path)
    p.add_argument("data", type=Path)
    p.add_argument("out", type=Path)
    p.add_argument("--rounds", type=int, default=5)
    p.add_argument("--only")
    a = p.parse_args()
    results = {}
    print("input | threads | wall ms | x | verdict | cpu ms | x | verdict | rss MB | allocs | bytes MB | peak live MB")
    for name, args in cases(a.data):
        if a.only and name not in a.only.split(","):
            continue
        for threads in (1, 4):
            runs = {False: [], True: []}
            for r in range(a.rounds):
                for way in (False, True) if r % 2 == 0 else (True, False):
                    runs[way].append(run(a.bin / "bench", args, way, threads))
            hashes = {r["schema"] for way in runs.values() for r in way}
            assert len(hashes) == 1, (name, threads, hashes)
            med = lambda way, k: statistics.median(r[k] for r in runs[way])
            allocs = {way: run(a.bin / "bench-alloc", args, way, threads)["stages"] for way in runs}
            total = lambda way, i: sum(s[i] for s in allocs[way])
            peak = lambda way: max(s[3] for s in allocs[way])
            cells = [name, str(threads)]
            for k in ("wall", "cpu"):
                x, y = med(False, k), med(True, k)
                cells += [
                    f"{x * 1e3:.1f} -> {y * 1e3:.1f}",
                    f"{x / y:.2f}",
                    verdict([r[k] for r in runs[False]], [r[k] for r in runs[True]]),
                ]
            cells += [
                f"{med(False, 'rss_kb') / 1024:.0f} -> {med(True, 'rss_kb') / 1024:.0f}",
                f"{total(False, 1)} -> {total(True, 1)}",
                f"{total(False, 2) / 1e6:.1f} -> {total(True, 2) / 1e6:.1f}",
                f"{peak(False) / 1e6:.1f} -> {peak(True) / 1e6:.1f}",
            ]
            print(" | ".join(cells), flush=True)
            results[f"{name}/{threads}"] = {
                "runs": {str(w): v for w, v in runs.items()},
                "stages": {str(w): v for w, v in allocs.items()},
            }
    a.out.write_text(json.dumps(results))
