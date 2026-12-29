"""Projected task weights and memory ownership from structural passes, no times."""

from pathlib import Path
import sys
from tempfile import TemporaryDirectory
from statistics import median

from arena import occupancy
from common import HERE, P, check, digest, read, write
from controls import controls
from inventory import verify
from merge.census import census


def prices(data):
    def contrast(stage):
        rates = {}
        for w, arms in data["experiments"].items():
            a, b = arms["grouped"], arms["interleaved"]
            x, y = [v["sim"]["counts"][stage]["Ir"] for v in (a, b)]
            delta = occupancy(b["blocks"]["1"]) - occupancy(a["blocks"]["1"])
            rates[w] = (y - x) / delta
        # Controls with scalar values set the rate. Reserved nested contrasts
        # cross-check transfer without participating in the estimate.
        price = median(rates[k] for k in ("1", "9"))
        return dict(
            ir_per_entry=price,
            contrasts=rates,
            check_pct={k: 100 * (price / rates[k] - 1) for k in ("4", "11")},
        )

    return {k: contrast(k) for k in ("rows", "glue")}


def layout(spec, path, c):
    if c["route"] in ("sequential", "known"):
        return {p: [] for p in P}
    tables = {"1": c["blocks"]}
    for p in P[1:]:
        other = census(spec, path, int(p))
        for field in (
            "bytes",
            "rows",
            "driver",
            "route",
            "schema_hash",
            "growth",
            "distinct",
            "admitted",
            "force_groups",
            "accumulator",
        ):
            check(c[field] == other[field], f"unmatched structural pass {field}")
        tables[p] = other["blocks"]
    return tables


def collect(data, dest):
    plans = {}
    with TemporaryDirectory() as tmp:
        for name, spec, path in controls(data / "c0.parquet", Path(tmp)):
            rec = read(HERE / f"receipts/controls/{name}.json")
            check(rec["sha256"] == digest(path), "stale control")
            c = census(spec, path)
            verify(spec, dict(**rec, census=c))
            plans[name] = dict(census=c, arenas=layout(spec, path, c))
    write(dest / "ownership.json", plans, compact=True)


if __name__ == "__main__":
    from development import DEV, CASES

    data = Path(sys.argv[1])
    if "--dev" in sys.argv:
        for key in CASES:
            t = read(DEV / (key + ".json"))
            path = data / (key.split("_")[0] + ".parquet")
            check(digest(path) == t["sha256"], "bad source")
            write(DEV / (key + ".arenas.json"), layout(t["spec"], path, t["census"]))
    else:
        collect(data, HERE / "receipts")


def local_work(blocks, tariff):
    # RowStates::new() installs six entries before the first user row.
    check(all(b["states"] >= 6 for b in blocks), "missing scalar seeds")
    return (occupancy(blocks) - 6 * len(blocks)) * tariff["ir_per_entry"] + len(
        blocks
    ) * tariff["ir_per_block"]


def seed_prices(series, stage, marginal):
    """Cancel per-row cost at fixed four blocks, then remove dynamic entries."""
    fixed = []
    for rows in series.values():
        costs = {r["n"]: r["counts"][stage]["Ir"] for r in rows}
        check(all(len(r["blocks"]) == min(r["n"], 4) for r in rows), "seed dispatch")
        per_row = (costs[16] - costs[4]) / 12
        first = rows[0]["blocks"]
        fixed.append(
            (costs[4] - costs[2]) / 2 - per_row - marginal * (occupancy(first) - 6)
        )
    check(len(fixed) == 2 and min(fixed) > 0, "seed pricing")
    return median(fixed)
