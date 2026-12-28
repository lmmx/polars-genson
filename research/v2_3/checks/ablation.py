"""Post-freeze diagnostic, using the unmodified v2.2 growth laws on seed 2201."""

import json
import math
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(HERE))
from trace_work import differential_scale_counter

FIXED = ("rewrite", "write_schema", "avro", "materialise", "reorder")


def buckets(counts):
    fixed = sum(counts[s] for s in FIXED)
    merge = counts.get("merge", 0)
    return dict(fixed=fixed, merge=merge, streaming=sum(counts.values()) - fixed - merge)


def extrapolate(low, high, full):
    lo, hi = buckets(low["ir"]), buckets(high["ir"])
    alpha = (
        math.log(hi["merge"] / lo["merge"]) / math.log(high["n"] / low["n"])
        if lo["merge"] and hi["merge"]
        else 0
    )
    result = {}
    for name in lo:
        mode = "linear_with_fixed"
        if name == "fixed" or (name == "merge" and alpha < 0.70):
            mode = "schema_sublinear"
        result[name] = differential_scale_counter(
            lo[name],
            low["bytes"],
            hi[name],
            high["bytes"],
            full["bytes"],
            mode,
            low["n"],
            high["n"],
            full["rows"],
        )["pred"]
    return dict(
        rows=[low["n"], high["n"]],
        low=lo,
        high=hi,
        alpha=alpha,
        projected=result,
        total=sum(result.values()),
    )


def main():
    receipts = HERE / "receipts"
    old = json.loads((receipts / "routes.json").read_text())
    corrected = json.loads((receipts / "diagnostic_xl.json").read_text())
    assert old["xl_container"] == corrected["sha256"]

    def sample(n, route):
        r = next(
            t for t in old["records"] if t["n"] == n and t["kind"] == "xl" and t["route"] == route
        )
        return dict(n=n, bytes=r["1"]["bytes"], ir=r["Ir"])

    new = [
        dict(n=s["rows"], bytes=s["bytes"], ir={k: v["Ir"] for k, v in s["counts"].items()})
        for s in corrected["samples"]
    ]
    return dict(
        mixed=extrapolate(sample(4, "auto"), sample(12, "auto"), corrected),
        forced_low=extrapolate(sample(4, "parallel"), sample(12, "auto"), corrected),
        matched=extrapolate(*new, corrected),
    )


if __name__ == "__main__":
    print(json.dumps(main(), indent=2))
