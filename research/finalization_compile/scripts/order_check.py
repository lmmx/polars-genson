"""Supplemental order checks. Never include these in the decision medians."""

import argparse
import itertools
import json
import lzma
import os
import subprocess
from collections import defaultdict
from pathlib import Path
from statistics import median

from lifetime import GUARDS
from public_release import ARMS


def controls():
    # series, consumer, case, widths, arms, rotation cycles
    for case in GUARDS:
        yield "public", "avro", case, [1, 4], list(ARMS), 12
    for case in ["syn_sc_events", "syn_sc_narrow"]:
        yield "research", "pipe", case, [1, 4], ["c1", "c2"], 8
    yield "research", "avro", "syn_sc_claims", [4], ["c1", "c2"], 8
    for consumer in ["pipe", "metadata"]:
        yield (
            "research",
            consumer,
            "real_prune_sensors",
            [1, 4],
            ["base", "c1", "c2", "c3"],
            6,
        )
        yield "research", consumer, "syn_wide_norewrite_2000", [1, 4], ["c2", "c3"], 8
    for case in GUARDS:
        yield "isolated", "avro", case, [1, 4], ["base", "record"], 12
    yield "isolated", "pipe", "real_labels_pq_map", [1, 4], ["base", "record"], 8
    yield "isolated", "json", "real_claims_pq", [1, 4], ["base", "record"], 8
    for case in ["real_x1818_l12_wiki", "real_claims_pq", "syn_many_unions_100_nowrap"]:
        yield "isolated", "avro", case, [1, 4], ["base", "record"], 8


def schedule():
    for series, consumer, case, widths, arms, cycles in controls():
        n = len(arms)
        # Rotate the first arm. Use each traversal in both directions.
        for width, i, j in itertools.product(widths, range(cycles), range(n)):
            k = (i + j) % n
            order = arms[k:] + arms[:k]
            for reverse, sequence in enumerate((order, order[::-1])):
                for arm in sequence:
                    yield {
                        "series": series,
                        "consumer": consumer,
                        "corpus": case,
                        "threads": width,
                        "arm": arm,
                        "round": (i * n + j) * 2 + reverse,
                    }


def run(folders):
    env = {k: v for k, v in os.environ.items() if not k.startswith("GENSON_")}
    for item in schedule():
        env["RAYON_NUM_THREADS"] = str(item["threads"])
        exe = folders[item["series"]] / item["arm"]
        args = (
            [item["corpus"], "wall"]
            if item["series"] == "public"
            else [
                "--mode",
                "lifetime",
                "--consumer",
                item["consumer"],
                "--corpus",
                item["corpus"],
                "--native",
                "0",
            ]
        )
        sample = json.loads(subprocess.check_output([exe, *args], env=env))
        assert sample["threads"] == item["threads"] and sample.get("error") is None
        print(json.dumps({**item, **sample}, separators=(",", ":")), flush=True)


def check(folder):
    path = folder / "order.jsonl"
    raw = (
        path.read_bytes()
        if path.exists()
        else lzma.decompress(path.with_suffix(".jsonl.xz").read_bytes())
    )
    data = defaultdict(lambda: defaultdict(list))
    for r, item in zip(map(json.loads, raw.splitlines()), schedule(), strict=True):
        assert all(r[k] == v for k, v in item.items())
        assert r.get("error") is None
        if item["series"] == "public":
            assert r["processed"] == 8
        else:
            assert (item["consumer"] in ("avro", "json")) == (r["decoded"] == 0)
        group = data[r["series"], r["consumer"], r["corpus"], r["threads"]]
        group[r["arm"]].append(r)
    print(
        "series,consumer,case,threads,arm,parent,wall_ms,cpu_ms,wall_parent_pct,cpu_parent_pct,paired_median_pct,wins,n"
    )
    for key, arms in data.items():
        pairs = list(zip(list(arms)[1:], arms))
        if key[0] == "public":
            pairs.append(("record", "base"))
        for arm, parent in pairs:
            xs, ys = arms[arm], arms[parent]
            assert len({(r["processed"], r.get("decoded")) for r in xs + ys}) == 1
            times = []
            pct = []
            for k, scale in [("wall_ns", 1e6), ("cpu_us", 1e3)]:
                x = median(r[k] for r in xs)
                times.append(round(x / scale, 4))
                pct.append(round((x / median(r[k] for r in ys) - 1) * 100, 2))
            diffs = [
                (x["wall_ns"] / y["wall_ns"] - 1) * 100
                for x, y in zip(xs, ys, strict=True)
            ]
            print(
                *key,
                arm,
                parent,
                *times,
                *pct,
                round(median(diffs), 2),
                sum(x < 0 for x in diffs),
                len(xs),
                sep=",",
            )


if __name__ == "__main__":
    p = argparse.ArgumentParser()
    p.add_argument("mode", choices=["run", "check"])
    p.add_argument("folder", type=Path)
    p.add_argument("isolated", type=Path, nargs="?")
    p.add_argument("public", type=Path, nargs="?")
    args = p.parse_args()
    if args.mode == "run":
        run({"research": args.folder, "isolated": args.isolated, "public": args.public})
    else:
        check(args.folder)
