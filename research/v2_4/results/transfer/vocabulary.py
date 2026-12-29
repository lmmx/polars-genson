"""Fresh key price at fixed schema cardinality and zero adjacent key hits."""

from pathlib import Path
import json
from tempfile import TemporaryDirectory
from shared import LOCAL, check, digest, write
from merge.census import census
from probes import FLAT, simulate, vectors
from arena import occupancy


def inputs():
    for w in (4, 24, 12):
        for k in (2, 256):
            rows = []
            for i, text in enumerate(vectors(w, "build", n=1024)):
                # Exactly 256 rows per local arena, one distinct state per row.
                row = {
                    f"v{(i % k) * w + j:05}": v
                    for j, v in enumerate(json.loads(text).values())
                }
                rows.append(json.dumps(row, separators=(",", ":")))
            yield str(w), str(k), rows


def observe():
    out = {}
    with TemporaryDirectory() as d:
        path = Path(d) / "keys.ndjson"
        for w, k, rows in inputs():
            path.write_text("\n".join(rows) + "\n")
            sim = simulate(FLAT, path)
            c = census(FLAT, path, binary=LOCAL)
            check(sim["schema_hash"] == c["schema_hash"], "vocab drift")
            out.setdefault(w, {})[k] = dict(
                sha256=digest(path), sim=sim, blocks=c["blocks"]
            )
    return out


def contrast(series):
    result = {}
    for w, arms in series.items():
        a, b = arms["2"], arms["256"]
        check(a["sim"]["bytes"] == b["sim"]["bytes"], "changed bytes")
        for x, y in zip(a["blocks"], b["blocks"], strict=True):
            check(
                x["key_hits"] == y["key_hits"] == 0
                and x["objects"] == x["rows"] == 256
                and all(x[k] == y[k] for k in x if k != "keys"),
                "not isolated",
            )
        result[w] = (
            b["sim"]["counts"]["rows"]["Ir"] - a["sim"]["counts"]["rows"]["Ir"]
        ) / (occupancy(b["blocks"]) - occupancy(a["blocks"]))
    return result


if __name__ == "__main__":
    from shared import HERE

    rec = observe()
    write(HERE / "vocab.json", rec, compact=True)
    print(contrast(rec))
