"""Write the synthetic NDJSON inputs of in_place_bench.py to a directory.

    python3 gen_corpora.py <research gen_corpora.py> <out dir>

The first group comes from the research branch's own generators (its seeds; the path to
`docs/journal/2026-12-26-cost-model/scripts/gen_corpora.py` at aa5e897), the second stands
for the three `b1_syn_*` held-out inputs, whose generator was not committed there, and the
third are shapes chosen against reading in place.
"""

import importlib.util
import json
import random
import sys
import types
from pathlib import Path


def nested(rng, i):
    return {
        "id": i,
        "groups": [
            {
                "name": f"g{rng.randrange(9)}",
                "members": [
                    {"uid": rng.randrange(1000), "roles": ["r"] * rng.randrange(4)} for _ in range(rng.randrange(1, 5))
                ],
            }
            for _ in range(rng.randrange(1, 5))
        ],
    }


def mixed(rng, i):
    row = {"id": i}
    for k in range(40):
        if rng.random() < 0.5:
            row[f"opt_{k}"] = [i, "s", None, 1.5, {"a": 1}][k % 5]
    return row


def skew(rng, i):
    if rng.random() < 0.02:
        return {"id": i, "blob": {f"w{k}": {"x": k, "y": [str(k)] * 3} for k in range(rng.randrange(100, 600))}}
    return {"id": i, "kind": "small", "v": rng.randrange(9)}


# Keys of every map's own, each a wide record: the tree keeps a copy of the record for each
# key, where interned row states keep one
def churn_records(rng, i):
    record = {f"f{k}": k for k in range(30)}
    return {"m": {f"k{i}_{j}": record for j in range(40)}}


# The same in one huge row for each block of 4 threads: a tree given up only once it is whole
def churn_giant(rng, i):
    record = {f"f{k}": k for k in range(30)}
    return {"m": {f"k{i}_{j}": record for j in range(4_000)}}


def churn_leaves(rng, i):
    return {"m": {f"k{i}_{j}": {"a": 1} for j in range(200)}}


# Records under keys of their own again, but of strings long enough that the text for each
# value is as much as in real data; then the same beside `shared` values that every row has
def churn_text(ids, fields, length, shared=0, first=None):
    record = {f"field_{k}": "x" * length for k in range(fields)}
    if first is not None:
        record["field_0"] = first
    rest = {"s": [{"a": "xxxxxxxx", "b": 1, "c": None}] * shared} if shared else {}
    return lambda rng, i: {"m": {f"id{i}_{j}": record for j in range(ids)}, **rest}


# Records of lists of scalars, whose items share a node: many values read for each node,
# though no row shares any with another
def churn_scalars(rng, i):
    return {"m": {f"id{i}_{j}": {f"field_{k}": [1] * 12 for k in range(30)} for j in range(40)}}


# Records under keys drawn from `pool`, so each key comes back, but not soon
def pool(size):
    record = {f"field_{k}": "x" * 8 for k in range(10)}
    return lambda rng, i: {"m": {f"id{rng.randrange(size)}": record for _ in range(24)}}


# Keys that all rows share for the first half, and keys of their own from then on
def late_churn(rng, i):
    record = {f"field_{k}": "x" * 8 for k in range(10)}
    return {"m": {f"id{i}_{j}" if i > 3_000 else f"k{j}": record for j in range(24)}}


# A long list of objects in each row, whose keys no other row has
def churn_lists(rng, i):
    return {"l": [{f"k{i}_{j}": [1]} for j in range(12)]}


# The last row of all is one that is not read in place, so everything is read twice
def late_refusal(rng, i, n=20_000):
    row = nested(rng, i)
    if i == n - 1:
        row["mixed"] = [{"x": {}}, {"x": []}] * 6
    return row


# One node of an empty map in some rows and an empty list in others (as PHP writes them),
# in lists long enough to be refused were they mixed within one row
def php_empties(rng, i):
    return {"l": [{"q": {} if i % 2 else [], "n": j} for j in range(12)]}


OWN = {
    "nested": (nested, 20_000),
    "mixed": (mixed, 5_000),
    "skew": (skew, 6_000),
    "churn_records": (churn_records, 1_500),
    "churn_leaves": (churn_leaves, 2_000),
    "churn_giant": (churn_giant, 16),
    "churn_lists": (churn_lists, 20_000),
    "late_refusal": (late_refusal, 20_000),
    "php_empties": (php_empties, 10_000),
    "text_wide": (churn_text(40, 30, 8), 1_500),
    "text_long": (churn_text(40, 30, 80), 1_500),
    "text_many": (churn_text(5, 20, 10), 20_000),
    "text_small": (churn_text(1, 8, 12), 200_000),
    "text_beside_1": (churn_text(8, 30, 8, 62), 1_500),
    "text_beside_4": (churn_text(8, 30, 8, 248), 1_500),
    "text_beside_8": (churn_text(8, 30, 8, 496), 1_500),
    "text_giant": (churn_text(2_000, 30, 8, first=[1, 1, 1]), 64),
    "text_few": (churn_text(40, 5, 8), 3_000),
    "churn_scalars": (churn_scalars, 1_500),
    "pool_16": (pool(3_000), 2_000),
    "pool_64": (pool(750), 2_000),
    "late_churn": (late_churn, 6_000),
}
THEIRS = {
    "narrow": "gen_narrow",
    "wide": "gen_wide_record",
    "deep_escaped": "gen_deep_escaped",
    "hetero": "gen_hetero_unions",
    "events": "gen_events",
    "api_logs": "gen_api_logs",
    "map_churn": "gen_adversarial_map_churn",
}

if __name__ == "__main__":
    sys.modules.setdefault("polars", types.ModuleType("polars"))  # imported, not needed here
    sys.modules["polars"].DataFrame = None
    spec = importlib.util.spec_from_file_location("theirs", sys.argv[1])
    theirs = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(theirs)
    out = Path(sys.argv[2])
    for name, function in THEIRS.items():
        (out / f"{name}.ndjson").write_text("\n".join(getattr(theirs, function)()) + "\n")
    for name, (row, n) in OWN.items():
        rng = random.Random(name)
        lines = (json.dumps(row(rng, i), separators=(",", ":")) for i in range(n))
        (out / f"{name}.ndjson").write_text("\n".join(lines) + "\n")
