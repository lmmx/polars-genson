"""Split C. Preserve every ordered logical value while rotating key order."""

import csv
import hashlib
import io
import json
from pathlib import Path
import random
import subprocess
import sys
import polars as pl

from context_c import HERE, B, read, write, check, digest
from corpus_b import compact, canonical, sha, value
import runner as prior
from exclusion import exclusions as earlier
import key_order

SPLIT = read(HERE / "split_c.json")
SPEC = ["infer", "item", "default_ndjson"]
NAMES = [*SPLIT["blobs"], *SPLIT["generated"]]
SPLIT["workloads"] = dict.fromkeys(NAMES, SPLIT["variants"])
SPLIT["pairs"] = [
    [arm, source, "plain", arm] for source in NAMES for arm in SPLIT["variants"][1:]
]
EXCLUSIONS = HERE / "exclude.json"


def cases():
    for src in NAMES:
        for arm in SPLIT["variants"]:
            yield src + "/" + arm, src, arm, SPEC


def inputs(repo, source):
    if source in SPLIT["blobs"]:
        raw = subprocess.check_output(
            ["git", "-C", repo, "show", f"{SPLIT['revision']}:{source}.csv"]
        )
        blob = hashlib.sha1(b"blob %d\0" % len(raw) + raw).hexdigest()
        check(blob == SPLIT["blobs"][source], "source identity")
        csv_rows = csv.reader(io.StringIO(raw.decode("utf-8-sig"), newline=""))
        header = next(csv_rows)
        check(len(header) == len(set(header)) and len(header) >= 2, "invalid headers")
        for row in csv_rows:
            if row:
                check(len(row) <= len(header), "bad columns")
                yield {
                    k: value(row[j] if j < len(row) else None)
                    for j, k in enumerate(header)
                }
        return
    seed, n, w, size = SPLIT["generated"][source]
    rng = random.Random(seed)
    alphabet = "東京βϞабвø" if source == "unicode" else "abcdefghjklmnopqrstuvwxyz"
    keys = [
        f"{seed}{k:02}" + "".join(rng.choices(alphabet, k=size - 7)) for k in range(w)
    ]
    for i in range(n):
        row = {}
        for j, key in enumerate(keys):
            if source == "sparse" and j > 1 and rng.random() < 0.25:
                continue
            if source == "nullable" and j > 0 and rng.random() < 0.07:
                v = None
            elif source == "mixed":
                v = round(rng.uniform(-500, 500), 4) if j % 2 else f"m{i}/{j}"
            elif source == "essay":
                v = f"article {j} / {i} {rng.getrandbits(80):020x}"
            else:
                v = i if j == 0 else rng.randrange(100000)
            row[key] = v
        yield row


def transform(rows, arm):
    check(arm in SPLIT["variants"], "unknown intervention")
    out = []
    for i, row in enumerate(rows):
        fields = list(row.items())
        n = len(fields)
        offset = {
            "plain": 0,
            "rotate": i % n,
            "burst": (i // 7) % n,
            "rare": int(i % 41 == 17),
        }[arm]
        out.append(compact(dict(fields[offset:] + fields[:offset])))
    return out


def exclusions(old, opened_a, opened_b):
    seen, stamp = earlier(old, opened_a)
    check(stamp == read(B / "exclusion.json"), "old membership")
    files = prior.sources(opened_b)
    for key, _, _, spec in prior.cases():
        rows = pl.read_parquet(opened_b / files[key]["file"])[spec[1]].to_list()
        seen.update(map(sha, rows))
        seen.update(map(canonical, rows))
    for group, widths in key_order.SETS.items():
        for w in widths:
            for length in key_order.KEYS:
                for rows in key_order.generate(w, length, group == "burst"):
                    seen.update(map(sha, rows))
                    seen.update(map(canonical, rows))
    return seen, dict(
        count=len(seen),
        sha256=sha("".join(sorted(seen))),
        previous=digest(B / "exclusion.json"),
        b=digest(prior.MANIFEST),
        probes=digest(key_order.RAW),
    )


def materialize(repo, out, seen):
    out.mkdir(exist_ok=False, parents=True)
    files = {}
    for src in NAMES:
        rows = list(inputs(repo, src))
        check(len(rows) >= 10, "insufficient rows")
        logical = None
        local = set()
        for arm in SPLIT["variants"]:
            rendered = transform(rows, arm)
            ids = set(map(sha, rendered))
            semantics = list(map(canonical, rendered))
            if logical is None:
                logical = semantics
            check(semantics == logical, "different ordered objects")
            local.update(ids)
            local.update(semantics)
            check(not local & seen, "overlapping source")
            path = out / f"{src}-{arm}.parquet"
            pl.DataFrame({SPEC[1]: rendered}).write_parquet(path)
            files[src + "/" + arm] = dict(
                rows=len(rows),
                distinct=len(ids),
                logical=sha("".join(logical)),
                ordered=sha("\n".join(rendered)),
                sha256=digest(path),
                file=path.name,
            )
        seen.update(local)
    return files


if __name__ == "__main__":
    _, receipt = exclusions(*map(Path, sys.argv[1:]))
    write(EXCLUSIONS, receipt)
