"""Counterfactual: same input multiset and merge, different worker-local reuse."""

import json
from pathlib import Path
from tempfile import TemporaryDirectory

from common import HERE, P, REC, check, digest, write
from capture import simulate
from inventory import witness
from merge.census import census


def contrast(n, width, nested):
    def record(i):
        values = {f"dev_{i:04}_{j:02}": j for j in range(width)}
        return json.dumps({"root": [values]} if nested else values)

    # Preserve order of first observation of each state. Equal length strings,
    # 4 x 1T local arenas, 16 x 4T local arenas. Distinct per-block ownership.
    unique = [record(i) for i in range(n)]
    return {
        "grouped": [x for x in unique for _ in range(16)],
        "interleaved": unique * 16,
    }


def occupancy(blocks):
    return sum(b[k] for b in blocks for k in ("states", "objects", "keys", "joins"))


def probe(path, rows):
    path.write_text("\n".join(rows) + "\n")
    spec = ["infer", "item", "default_ndjson"]
    sim = simulate(spec, path)
    c = {p: census(spec, path, int(p)) for p in P}
    check(
        all(x["schema_hash"] == sim["schema_hash"] for x in c.values()),
        "different output",
    )
    native = {}
    for p in P:
        native[p] = []
        for _ in range(5):
            _, t = witness(spec, path, int(p), 6, calibration=True)
            native[p].append([t["stages"]["rows"]["work"], t["glue"]])
    return dict(
        sim=sim,
        blocks={p: x["blocks"] for p, x in c.items()},
        native=native,
        sha256=digest(path),
        distinct=c["1"]["distinct"],
    )


if __name__ == "__main__":
    with TemporaryDirectory() as d:
        data = {}
        for width, nested in [(1, False), (9, False), (4, True), (11, True)]:
            arms = contrast(128, width, nested)
            check(sorted(arms["grouped"]) == sorted(arms["interleaved"]), "not matched")
            out = {k: probe(Path(d) / "rows.ndjson", rows) for k, rows in arms.items()}
            for field in ("rows", "bytes", "schema_hash"):
                check(len({v["sim"][field] for v in out.values()}) == 1, "arm mismatch")
            data[str(width)] = out
        write(HERE / "receipts/arena.json", dict(driver=digest(REC), experiments=data))
