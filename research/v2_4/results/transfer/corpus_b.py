"""New inputs disjoint from the public and generated sources of A."""

import csv
import hashlib
import io
import json
import random
import re
import subprocess
import polars as pl

from shared import HERE, check, digest, read
from corpus import SPLIT as ORIGINAL, compact

SPLIT = read(HERE / "split_b.json")


def cases():
    for src, arms in SPLIT["workloads"].items():
        for arm in arms:
            mode, _, variant = arm.partition(".")
            yield src + "/" + arm, src, variant, ORIGINAL["specs"][mode]


def value(x):
    if x == "" or x is None:
        return None
    if re.fullmatch(r"-?(?:0|[1-9]\d{0,14})(?:\.\d+)?", x):
        return float(x) if "." in x else int(x)
    return x


def external(repo, name):
    rev = SPLIT["revision"] + ":data/" + name + ".csv"
    raw = subprocess.check_output(["git", "-C", repo, "show", rev])
    blob = hashlib.sha1(b"blob %d\0" % len(raw) + raw).hexdigest()
    check(blob == SPLIT["blobs"][name], "different public source")
    reader = csv.reader(io.StringIO(raw.decode("utf-8-sig"), newline=""))
    header = next(reader)
    check(len(header) == len(set(header)) and header, "nonunique csv header")
    for row in reader:
        if not row:
            continue
        check(len(row) <= len(header), "extra csv columns")
        yield compact(
            {k: value(row[j] if j < len(row) else None) for j, k in enumerate(header)}
        )


def generate(name, config):
    seed, n, w = config
    rng = random.Random(seed)
    ns = f"b{seed}_"
    for i in range(n):
        if name in {"annotated", "rotor"}:
            # Stable vocabulary, intermittent missing values, and sparse type changes.
            mask = rng.getrandbits(w) if name == "annotated" else 0
            item = {
                ns + str(j): (
                    None
                    if mask & (1 << j) and j % 3 != 0
                    else rng.randrange(10000)
                    if j % 2
                    else f"u{i}_{j}"
                )
                for j in range(w)
            }
        elif name in {"ion", "archive"}:
            # Repeated small evidence paths, correlated width and optional references.
            window = 1 + rng.randrange(w)
            start = rng.randrange(w * 7 if name == "ion" else 19)
            item = {}
            for j in range(window):
                k = ns + str((start + 2 * j) % (12 * w))
                node = {
                    "mainsnak": {
                        "property": k,
                        "datavalue": {"value": f"{ns}{i}", "type": "string"},
                    },
                    "rank": "preferred" if i % 7 == 0 else "normal",
                }
                if j % 4 == 0:
                    node["references"] = [
                        {
                            "snaks": {
                                ns + str(j): [{"property": k, "snaktype": "novalue"}]
                            }
                        }
                    ]
                item[k] = [node]
        elif name in {"ports", "craters"}:
            level = rng.getrandbits(13) % (93 if name == "ports" else 333)
            item = {
                ns + str(level + 2 * j): {
                    "site": ns + str(j),
                    "title": f"ref-{i}",
                    "badges": [ns + str(j)] * (i % 2),
                }
                for j in range(1 + level % w)
            }
        else:
            check(name in {"ticker", "vectors", "dictionary", "pulses"}, "generator")
            width = w if name == "ticker" else 1 + rng.randrange(w * 2)
            if name == "pulses":
                width = w * 3 if i % 17 == 0 else w // 2
            keys = rng.sample(range(w * 5), width)
            item = {ns + str(k): f"{i}/{rng.getrandbits(88):022x}" for k in keys}
        yield compact(item)


def change(rows, variant):
    if variant == "rotate":
        result = []
        for i, row in enumerate(rows):
            items = list(json.loads(row).items())
            pos = i % len(items)
            result.append(compact(dict(items[pos:] + items[:pos])))
        return result
    if variant == "reverse":
        return rows[::-1]
    if variant == "cluster":
        return sorted(rows, key=lambda row: next(iter(json.loads(row))))
    check(
        variant in ("", "pages", "groups", "dense", "four", "raw", "rawgroups"),
        "variant",
    )
    return rows


def sha(row):
    return hashlib.sha256(row.encode()).hexdigest()


def canonical(row):
    return sha(
        json.dumps(
            json.loads(row), sort_keys=True, ensure_ascii=False, separators=(",", ":")
        )
    )


def materialize(repo, out, forbidden):
    out.mkdir(exist_ok=False, parents=True)
    seen = set(forbidden)
    manifest = {}
    for src in SPLIT["workloads"]:
        rows = list(
            external(repo, src)
            if src in SPLIT["blobs"]
            else generate(src, SPLIT["generated"][src])
        )
        logical = sorted(map(canonical, rows))
        membership = set(logical) | set(map(sha, rows))
        check(rows and not membership & seen, f"duplicate row in {src}")
        for key, source, variant, spec in cases():
            if src != source:
                continue
            data = change(rows, variant)
            check(sorted(map(canonical, data)) == logical, "different row multiset")
            ids = set(map(sha, data))
            check(not ids & seen, "changed rows not disjoint")
            membership.update(ids)
            path = out / (key.replace("/", "-") + ".parquet")
            size = {
                "groups": 109,
                "rawgroups": 109,
                "dense": 31,
                "four": (len(data) + 3) // 4,
            }.get(variant, len(data))
            pl.DataFrame({spec[1]: data}).write_parquet(
                path,
                compression="uncompressed" if variant.startswith("raw") else "zstd",
                row_group_size=size,
                data_page_size=98304 if variant == "pages" else None,
            )
            manifest[key] = dict(
                rows=len(data),
                unique=len(ids),
                logical=sha("".join(logical)),
                row_set=sha("".join(sorted(ids))),
                ordered=sha("\n".join(data)),
                file=path.name,
                sha256=digest(path),
            )
        seen.update(membership)
    return manifest
