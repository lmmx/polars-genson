"""Paired development forecasts. Reuse 2.3 anchors and existing native receipts."""

from statistics import median

from common import HERE, P, PRIOR, read, write
from development import DEV, CASES
from experiment import estimates, MODEL
from scores import errors


def compute():
    scheduler = read(HERE / "schedule/measurements/summary.json")["calls"]["r30"]
    book = read(MODEL)
    records = {}
    for name in CASES:
        t = dict(
            **read(DEV / (name + ".json")), arenas=read(DEV / (name + ".arenas.json"))
        )
        versions = estimates(t, book)
        if name == "r30_sites":
            observed = {p: scheduler[p]["bare"] / 1e6 for p in P}
        else:
            observed = {
                p: 1000 * median(x for b in blocks for x in b[3:])
                for p, blocks in read(DEV / (name + ".bare.json"))["seconds"].items()
            }
        row = dict(actual_ms=observed)
        for version, f in versions.items():
            row[version] = dict(ms=f["ms"], errors=errors(f["ms"], observed))
        if name in ("r30_claims", "r30_sites"):
            truth = read(PRIOR / f"receipts/full_{name}.json")["actual_ir"]
            for version, f in versions.items():
                values = {
                    k: (d["Ir"] if version == "v23" else d["ir"]["1"])
                    for k, d in f["stages"].items()
                }
                values["total"] = sum(values.values())
                row[version].update(
                    ir=values,
                    ir_error={k: 100 * (v / truth[k] - 1) for k, v in values.items()},
                )
            row["merge"] = versions["v24"]["stages"]["merge"]
        records[name] = row
    return records


if __name__ == "__main__":
    write(DEV / "comparison.json", compute())
