"""Post-opening probes of Split A only. Never a forecast input."""

from pathlib import Path
import sys
from statistics import median

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
from experiment import P, PRED, cases, sources, read, write, tracepath
from inventory import witness
from capture import simulate
from common import check

NAMES = (
    "movies/plain",
    "jobs/plain",
    "flights-20k/plain",
    "earthquakes/plain",
    "grove/automatic",
    "ledger/known",
    "ledger/known.groups",
    "ledger/known.raw",
    "observatory/known",
    "observatory/known.groups",
)


def diagnose(data):
    files = sources(data)
    specs = {k: s for k, _, _, s in cases()}
    pred = read(PRED)["arms"]
    result = {}
    for name in NAMES:
        print(name, flush=True)
        t = read(tracepath(name))
        spec = specs[name]
        path = data / files[name]["file"]
        sim = simulate(spec, path)
        check(t["schema_hash"] == sim["schema_hash"], "bad schema")
        obs = {}
        for p in P:
            obs[p] = []
            for _ in range(7):
                plan, measure = witness(spec, path, int(p), 6, calibration=True)
                check(plan == t["sched"][p], "schedule mismatch")
                obs[p].append(dict(stages=measure["stages"], glue=measure["glue"]))
        result[name] = dict(sim=sim, native=obs)
    return result


def summarize(results):
    forecasts = read(PRED)["arms"]
    for name, r in results.items():
        k = "rows" if "rows" in r["sim"]["counts"] else "parquet_read"
        v = forecasts[name]["v24"]["stages"][k]
        ir = r["sim"]["counts"][k]["Ir"]
        print(name, "Ir error", round(100 * (v["ir"]["1"] / ir - 1), 1))
        for p in P:
            stats = r["native"][p]

            def table(field):
                return median(x["stages"][k][field] for x in stats) / 1e6

            print(
                p,
                "pred",
                round(v["ns"][p] / 1e6, 3),
                "actual/work/gap",
                *[round(table(f), 3) for f in ("span", "work", "gap")],
                "other",
                round(
                    median(
                        x["glue"]
                        + sum(s["span"] for n, s in x["stages"].items() if n != k)
                        for x in stats
                    )
                    / 1e6,
                    3,
                ),
            )


if __name__ == "__main__":
    dest = Path(__file__).with_suffix(".json")
    if len(sys.argv) > 1:
        write(dest, diagnose(Path(sys.argv[1])), compact=True)
    summarize(read(dest))
