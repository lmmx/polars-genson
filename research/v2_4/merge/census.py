"""Count schema work with a disposable copy of the shipped engine. No target timers."""

import hashlib
import itertools
import json
import math
import os
import subprocess
from functools import lru_cache
from pathlib import Path

HERE = Path(__file__).resolve().parent
DRIVER = Path(
    os.environ.get(
        "CFAR_CENSUS",
        Path(os.environ.get("CARGO_TARGET_DIR", HERE / "target")) / "release/examples/merge_census",
    )
)
VERSION = "merge-census-1"
EVENTS = [
    "row_tasks",
    "force_tasks",
    "absorbed",
    "skipped",
    "fresh",
    "direct",
    "objects",
    "fresh_objects",
    "properties",
    "intersect",
    "aliases",
    "builder_nodes",
    "property_batches",
    "property_tasks",
]
SHAPE = [
    "nodes",
    "max_depth",
    "states",
    "objects",
    "lists",
    "properties",
    "aliases",
    "required",
    "max_width",
    "strategies",
]
DAG = ["term", "get", "words", "intern", "rewritten"]


def require(cond, message):
    if not cond:
        raise ValueError("merge census: " + message)


def number(n):
    return type(n) is int and n >= 0


def fields(d, keys):
    require(all(number(d.get(k)) for k in keys), f"missing/bad fields from {keys}")


def groups(table):
    require(
        isinstance(table, list)
        and all(isinstance(row, list) and all(number(v) for v in row) for row in table),
        "bad group weights",
    )
    return sum(map(len, table)), sum(map(sum, table))


def validate(c):
    require(c.get("version") == VERSION, "unknown protocol")
    require(isinstance(c.get("driver"), str) and len(c["driver"]) == 64, "no driver hash")
    fields(c, ("rows", "input_rows", "bytes", "threads", "admitted"))
    route = c.get("route")
    require(
        route in ("interned", "forced", "known", "sequential"),
        "unknown route or fallback",
    )
    require(c["threads"] > 0 and 0 < c["rows"] >= c["input_rows"], "input mismatch")
    all_work, inside = c["merge"], c["parallel"]
    for bank in (all_work, inside):
        fields(bank, EVENTS)
        require(
            bank["fresh"] <= bank["absorbed"] and bank["fresh_objects"] <= bank["objects"],
            "freshness invariant",
        )
    require(all(inside[k] <= all_work[k] for k in EVENTS), "property work exceeds total")
    batches = c["property_groups"]
    nt, absorbed = groups(batches)
    require(
        nt <= all_work["property_tasks"]
        and len(batches) + inside["property_batches"] == all_work["property_batches"]
        and bool(batches) == bool(all_work["property_batches"])
        and (route == "forced" or all(len(batch) > 1 and min(batch) > 0 for batch in batches))
        and absorbed == inside["absorbed"]
        and all_work["property_tasks"] == inside["property_tasks"],
        "property accounting",
    )
    force_tasks, expanded = groups(c["force_groups"])
    require(force_tasks == all_work["force_tasks"], "missing force tasks")
    if route != "forced":
        require(not c["force_groups"] and not all_work["force_tasks"], "unexpected force")
    if route in ("known", "sequential"):
        require(
            not any(all_work.values()) and not c["admitted"] and not batches,
            "unexpected merge",
        )
    if route == "known":
        require(
            c["input_rows"] == 0 and "accumulator" not in c and "growth" not in c,
            "unexpected inference",
        )
        return
    fields(c, ("processed", "materialised", "output_nodes"))
    require(
        c["input_rows"] and c["schema_hash"] and c["output_nodes"] and c["materialised"],
        "empty inference",
    )
    acc = c["accumulator"]
    fields(acc, SHAPE)
    require(acc["nodes"] and acc["aliases"] <= acc["properties"], "bad accumulator")
    for stage in ("write_schema", "rewrite"):
        fields(c[stage], DAG)
    if route == "sequential":
        return
    fields(c, ("hashed", "distinct", "expanded", "chunk_size"))
    n, d = c["input_rows"], c["distinct"]
    require(
        c["admitted"] == c["processed"] <= d <= c["hashed"] <= n and d <= c["expanded"], "dedup"
    )
    require(
        0 < c["chunk_size"]
        and len(c["chunk_distinct"]) == math.ceil(n / c["chunk_size"])
        and all(number(v) for v in c["chunk_distinct"])
        and sum(c["chunk_distinct"]) == d,
        "chunk accounting",
    )
    step = math.ceil(n / (4 * c["threads"]))
    for block in c["blocks"]:
        fields(block, ("rows", "keys", "states", "objects", "joins"))
    require(
        [b["rows"] for b in c["blocks"]] == [min(step, n - i) for i in range(0, n, step)]
        and all_work["row_tasks"] == len(c["blocks"]),
        "row task accounting",
    )
    trajectory = c["growth"]
    cuts = [2**i for i in range(n.bit_length()) if 2**i < n] + [n]
    require(
        [x for x, _ in trajectory] == cuts
        and trajectory[-1] == [n, d]
        and all(number(y) and y <= x for x, y in trajectory)
        and all(0 <= b[1] - a[1] <= b[0] - a[0] for a, b in itertools.pairwise(trajectory)),
        "diversity curve",
    )
    if route == "forced":
        require(
            force_tasks == d
            and expanded == c["expanded"]
            and all(w > 0 for g in c["force_groups"] for w in g)
            and list(map(len, c["force_groups"])) == c["chunk_distinct"],
            "force coverage",
        )
    else:
        require(
            d == c["admitted"]
            and all_work["absorbed"] == acc["states"]
            and all_work["aliases"] == acc["aliases"]
            and all_work["fresh"] + acc["aliases"] == acc["nodes"] - int(d == 0),
            "absorbed states missing from accumulator",
        )


@lru_cache(maxsize=4)
def _digest(binary, mtime_ns, size):
    with binary.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def census(spec, path, p=1, limit=None, binary=None):
    """Measure actual state work on a whole input or a slice. The same p as the caller."""
    cmd, col, mode, *rest = spec
    require(cmd in ("infer", "cold_pipe", "pipe"), "bad command")
    require(
        not rest
        or (cmd == "pipe" and len(rest) == 1)
        or (cmd == "infer" and rest in (["parallel"], ["sequential"])),
        "bad override",
    )
    require(number(p) and p and (limit is None or (number(limit) and limit)), "bad count")
    driver = Path(binary or DRIVER)
    env = dict(os.environ, MIMALLOC_PURGE_DELAY="-1", RAYON_NUM_THREADS=str(p))
    env.pop("GENSON_PARALLEL", None)
    if rest and cmd == "infer":
        env["GENSON_PARALLEL"] = str(int(rest == ["parallel"]))
    args = [driver, cmd, path, col, mode, str(limit or (2**63 - 1))]
    record = json.loads(subprocess.check_output(args, env=env))
    stats = driver.stat()
    record.update(version=VERSION, driver=_digest(driver, stats.st_mtime_ns, stats.st_size))
    validate(record)
    expected = (
        "known"
        if cmd == "pipe"
        else (
            "sequential"
            if rest == ["sequential"] or not rest and record["input_rows"] < 10
            else "forced"
            if mode.endswith("_forced")
            else "interned"
        )
    )
    require(record["threads"] == p and record["route"] == expected, "route mismatch")
    return record
