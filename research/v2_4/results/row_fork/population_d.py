"""Predeclared same-objects comparisons. Fresh namespaces and source files."""

import csv
import hashlib
import io
import json
import random
import subprocess

import polars as pl

from context_d import HERE, check, digest, read

# isort: split
from corpus_b import canonical, compact, sha, value

SPLIT = read(HERE / "split_d.json")
SPEC = ["infer", "item", "default_ndjson"]
SPLIT["workloads"] = {}
SPLIT["pairs"] = []
NAMES = [*SPLIT["blobs"], *SPLIT["generated"]]
for idx, (name, arm) in enumerate(zip(NAMES, SPLIT["alternatives"], strict=True)):
    SPLIT["workloads"][name] = ["plain", "alternate", arm]
    for j, alt in enumerate(["alternate", arm]):
        base, cand = ("plain", alt) if (idx + j) % 2 == 0 else (alt, "plain")
        SPLIT["pairs"].append([alt, name, base, cand])


def cases():
    for s, arms in SPLIT["workloads"].items():
        for arm in arms:
            yield s + "/" + arm, s, arm, SPEC


def public(repos, name):
    origin, sig = SPLIT["blobs"][name]
    _, rev, prefix = SPLIT["trees"][origin]
    doc = subprocess.check_output(
        ["git", "-C", repos[origin], "show", f"{rev}:{prefix}{name}.csv"]
    )
    check(
        hashlib.sha1(b"blob %d\0" % len(doc) + doc).hexdigest() == sig,
        "wrong public data",
    )
    reader = csv.reader(io.StringIO(doc.decode("utf-8-sig"), newline=""))
    head = next(reader)
    check(len(set(head)) == len(head) >= 2, "header")
    for row in reader:
        if row:
            check(len(row) <= len(head), "wide row")
            yield {
                k: value(row[j] if j < len(row) else None) for j, k in enumerate(head)
            }


def generate(name, params):
    seed, n, width, kind = params
    rng = random.Random(seed)
    keys = [f"d{seed}_{name}_{j:02}" for j in range(width)]
    for i in range(n):
        fields = {}
        for j, k in enumerate(keys):
            r = rng.randrange(10_000_000)
            if kind == "counts":
                x = i if j == 0 else r % ((j + 1) ** 3 + 13)
            elif kind == "text":
                x = f"{i % 47:02} • {r:07} • {name}" if j else f"{seed}-{i}"
            elif kind == "decimal":
                x = round((r - 5000000) / (100 + j * 47), 4)
            elif kind == "mixed":
                x = (bool(r % 2), r, f"{name}-{i % 227}")[j % 3]
            else:
                check(kind == "missing", "generator")
                x = None if j > 0 and (i // 31 + j) % 7 == 0 else r
            fields[k] = x
        yield fields


def spelled(k):
    # Escape every BMP scalar in the field name, leaving astral ones native.
    return '"' + "".join(f"\\u{ord(c):04x}" if ord(c) < 65536 else c for c in k) + '"'


def encode(row, i, arm):
    if arm == "escape":
        return (
            "{" + ",".join(spelled(k) + ":" + compact(v) for k, v in row.items()) + "}"
        )
    if arm == "space":
        return json.dumps(
            row, ensure_ascii=False, allow_nan=False, separators=(", ", " :         ")
        )
    choose = {
        "plain": False,
        "alternate": i % 2 == 1,
        "runs": (i // 5) % 2 == 1,
        "constant": i > 0,
    }
    return compact(dict(reversed(row.items())) if choose[arm] else row)


def materialize(vega, sea, folder, seen):
    folder.mkdir(exist_ok=False, parents=True)
    files = {}
    for name, arms in SPLIT["workloads"].items():
        if name in SPLIT["blobs"]:
            records = list(public({"vega": vega, "sea": sea}, name))
        else:
            records = list(generate(name, SPLIT["generated"][name]))
        check(len(records) >= 16, "input too short")
        keys = set()
        expected = [canonical(compact(row)) for row in records]
        for arm in arms:
            rows = [encode(row, i, arm) for i, row in enumerate(records)]
            logical = list(map(canonical, rows))
            check(logical == expected, "logical change")
            ids = set(map(sha, rows))
            keys.update(ids)
            keys.update(logical)
            check(keys.isdisjoint(seen), "prior or cross-source row")
            name_on_disk = f"{name}-{arm}.parquet"
            dst = folder / name_on_disk
            pl.DataFrame({SPEC[1]: rows}).write_parquet(dst)
            check(pl.read_parquet(dst)[SPEC[1]].to_list() == rows, "physical mismatch")
            files[name + "/" + arm] = {
                "file": name_on_disk,
                "sha256": digest(dst),
                "logical": sha("".join(logical)),
                "ordered": sha("\n".join(rows)),
                "distinct": len(ids),
                "rows": len(rows),
                "bytes": sum(len(r.encode()) for r in rows),
            }
        seen.update(keys)
    return files
