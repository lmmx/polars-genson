"""Join two independent four-pair blocks or recalculate their paired wall deltas."""

import argparse
import json
import lzma
from collections import defaultdict
from pathlib import Path
from statistics import median

from check_lifetime import PARENTS


def key(row):
    return (
        row.get("series", ""),
        row["consumer"],
        row.get("corpus", row.get("pruning")),
        row["threads"],
        row["arm"],
    )


def join(first, second):
    a = map(json.loads, first.read_text().splitlines())
    b = map(json.loads, second.read_text().splitlines())
    rows = list(zip(a, b, strict=True))
    for x, y in rows:
        assert (
            key(x) == key(y)
            and x["round"] == y["round"]
            and x["processed"] == y["processed"]
        )
    for block in (0, 1):
        for pair in rows:
            r = pair[block]
            assert 0 <= r["round"] < 8
            r["round"] += block * 8
            print(json.dumps(r, separators=(",", ":")))


def summarize(root):
    print(
        "series,consumer,case,threads,arm,parent,first_pct,second_pct,combined_pct,first_wins,second_wins"
    )
    for name in ["research", "isolated", "public", "pruning"]:
        raw = root / name / "wall.jsonl"
        lines = (
            raw.read_bytes()
            if raw.exists()
            else lzma.decompress(raw.with_suffix(".jsonl.xz").read_bytes())
        )
        d = defaultdict(list)
        for r in map(json.loads, lines.splitlines()):
            samples = d[key(r)]
            assert r["round"] == len(samples)
            samples.append(r["wall_ns"])
        for (series, consumer, case, width, arm), xs in sorted(d.items()):
            assert len(xs) == 16
            if arm == "base":
                continue
            for parent in (
                ["base", "off"]
                if arm == "record" and name == "public"
                else [PARENTS.get(arm, "base")]
            ):
                ref = d[series, consumer, case, width, parent]
                parts = [slice(0, 8), slice(8, None), slice(None)]
                deltas = [
                    round(100 * (median(xs[sl]) / median(ref[sl]) - 1), 2)
                    for sl in parts
                ]
                wins = [
                    sum(a < b for a, b in zip(xs[sl], ref[sl], strict=True))
                    for sl in parts[:2]
                ]
                print(
                    name + ("-" + series if series else ""),
                    consumer,
                    case,
                    width,
                    arm,
                    parent,
                    *deltas,
                    *wins,
                    sep=",",
                )


if __name__ == "__main__":
    p = argparse.ArgumentParser()
    p.add_argument("first", type=Path)
    p.add_argument("second", type=Path, nargs="?")
    args = p.parse_args()
    if args.second:
        join(args.first, args.second)
    else:
        summarize(args.first)
