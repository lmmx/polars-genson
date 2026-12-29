"""Process-level same-file interquartile ranges and attached binary checks."""

from math import isfinite
from statistics import median

from capacity import HERE, P, check, iqr, load, read, trace
from placebo import RAW, sources, summarize


def variability():
    data = load(RAW)
    doc = summarize(data)
    check(doc == read(HERE / "placebo.json"), "summaries")
    check(
        data["bare"]
        == read(HERE.parent / "key_service/freeze_c.json")["binaries"]["bare_driver"],
        "binary",
    )
    schema = {k: read(trace(k))["prior"]["primary"]["schema_hash"] for k in sources()}
    for block in data["blocks"]:
        for src, _, labels, observations in block:
            for label, r in zip(labels, observations, strict=True):
                k = src + ("/rare" if label == "rare" else "/plain")
                check(
                    schema[k] == r["schema"]
                    and all(isfinite(v) and v > 0 for v in r["ms"]),
                    "schema or wall",
                )
    for arm in ["copy", "rare"]:
        for p in ["all", *P]:
            rows = [r for r in doc["cells"] if r["arm"] == arm and p in ("all", r["p"])]
            yield (
                arm,
                p,
                median(iqr(r["individual"]) for r in rows),
                median(iqr(r["groups"]) for r in rows),
            )


if __name__ == "__main__":
    for arm, p, rounds, groups in variability():
        print(f"{arm} {p} individual IQR {rounds:.2f} pp, triplet IQR {groups:.2f} pp")
