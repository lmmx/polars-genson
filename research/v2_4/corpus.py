"""Frozen CFAR A inputs. Metadata selection before opening the pinned blobs."""
import hashlib
import json
import random
import subprocess
from pathlib import Path

import polars as pl

HERE = Path(__file__).resolve().parent
SPLIT = json.loads((HERE / "split.json").read_text())


def compact(obj):
    return json.dumps(obj, ensure_ascii=False, allow_nan=False, separators=(",", ":"))


def external(repo, name):
    rev = SPLIT["revision"] + ":data/" + name + ".json"
    src = subprocess.check_output(["git", "-C", repo, "show", rev])
    blob = hashlib.sha1(b"blob %d\0" % len(src) + src).hexdigest()
    if blob != SPLIT["blobs"][name]:
        raise ValueError("external data mismatch")
    table = json.loads(src)
    if isinstance(table, dict):
        table = table["features"]
    if not isinstance(table, list) or not table:
        raise ValueError("not a record collection")
    return [compact(x) for x in table]


def generate(name, config):
    seed, n, width = config
    rng = random.Random(seed)
    ns = f"v{seed}_"
    for i in range(n):
        if name in {"delta", "reef", "strata"}:
            # Saturation, late key arrival, and large repeated trees. Key names
            # obey Avro's lexical restrictions even before map conversion.
            if name == "delta":
                fan, pool = rng.randint(1, width), 79
            elif name == "reef":
                fan = 1 + int(width * rng.random() ** 4)
                pool = 193 if i < n * 0.8 else 1901
            else:
                fan, pool = rng.randint(width // 2, width), width * 2
            obj = {}
            for k in rng.sample(range(pool), fan):
                value = {"type": "amount", "value": {"amount": str(i), "unit": ns + str(k)}}
                entry = {"mainsnak": {"property": ns + str(k), "datavalue": value}}
                if k % 5 == 0:
                    entry["qualifiers"] = {ns + str(k % 19): [{"rank": k}]}
                obj[ns + str(k)] = [entry]
        elif name in {"constellation", "ripple"}:
            # Recurrent pre-force states and variable inner sizes.
            variant = rng.randrange(47 if name == "ripple" else 769)
            obj = {ns + str(variant + j): {"site": ns + str(variant), "title": str(i),
                   "badges": [ns] * (1 + variant % 3)}
                   for j in range(1 + variant % width)}
        else:
            obj = {ns + str(j): f"{ns}{i}/{rng.getrandbits(48):012x}"
                   for j in rng.sample(range(width * 4), rng.randint(1, width))}
        yield compact(obj)


def cases():
    for source, arms in SPLIT["workloads"].items():
        for arm in arms:
            mode, _, variant = arm.partition(".")
            yield source + "/" + arm, source, variant, SPLIT["specs"][mode]


def materialize(repo, out, forbidden):
    """Check disjoint row sets across sources. Arms deliberately share a source."""
    out.mkdir(exist_ok=False, parents=True)
    seen = set(forbidden)
    manifest = {}
    for source in SPLIT["workloads"]:
        if source in SPLIT["blobs"]:
            rows = external(repo, source)
        else:
            rows = list(generate(source, SPLIT["generated"][source]))
        ids = {hashlib.sha256(row.encode()).hexdigest() for row in rows}
        if ids & seen:
            raise ValueError(f"overlap in {source}")
        seen.update(ids)
        for key, src, variant, spec in cases():
            if src != source:
                continue
            target = out / (key.replace("/", "-") + ".parquet")
            data = rows
            if variant == "cluster":
                data = sorted(rows, key=lambda row: next(iter(json.loads(row))))
            if variant == "reverse":
                data = rows[::-1]
            pl.DataFrame({spec[1]: data}).write_parquet(
                target, compression="uncompressed" if variant == "raw" else "zstd",
                row_group_size=127 if variant == "groups" else len(rows))
            manifest[key] = dict(rows=len(data), unique=len(ids),
                row_set=hashlib.sha256("".join(sorted(ids)).encode()).hexdigest(),
                ordered=hashlib.sha256("\n".join(data).encode()).hexdigest(),
                file=target.name, sha256=hashlib.sha256(target.read_bytes()).hexdigest())
    return manifest
