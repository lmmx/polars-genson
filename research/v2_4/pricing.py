"""Rebuild the component price book exclusively from primitive and control receipts."""

from collections import defaultdict
from statistics import median
import math

from common import HERE, P, VERSION, check, read
from inventory import verify
from merge import calibrate as marginal
from merge.growth import STAGES
from ownership import prices, local_work, seed_prices
from schedule.price import compute
import model as previous

RAW = HERE / "receipts"
SCHED = HERE / "schedule"
MODEL = HERE / "model.json"


def pool(stage, route):
    if stage == "rows":
        return "tree" if route == "sequential" else "intern"
    if stage == "merge":
        return route
    if stage == "glue":
        return "worker" if route in ("interned", "forced") else route
    return "all"


def scale(price, n, counts, p):
    return 1 + (local_work(counts[p], price) - local_work(counts["1"], price)) / n


def calibrate():
    controls = RAW / "controls"
    host = read(controls / "host.json")
    ownership = read(RAW / "ownership.json")
    files = {f.stem for f in controls.glob("*.json")} - {"host"}
    check(set(ownership) == files and len(files) == 23, "control roster")
    records = []
    arena = prices(read(RAW / "arena.json"))
    for k, tariff in arena.items():
        tariff["ir_per_block"] = seed_prices(
            read(RAW / "seeds.json")["series"], k, tariff["ir_per_entry"]
        )
    book = defaultdict(list)
    for f in sorted(files):
        c = read(controls / (f + ".json"))
        check(c["driver"] == host["driver"] and c["name"] == f, "changed probe")
        route = verify(c["spec"], dict(**c, **ownership[f]))
        records.append(c)
        observations = c["schedules"]
        check(set(observations) == set(P), "missing pool")
        for p, group in observations.items():
            check(len(group) == 5, "probe multiplicity")
            for obs in group:
                check(
                    obs["window"]
                    == obs["glue"] + sum(x["span"] for x in obs["stages"].values()),
                    "window accounting",
                )
                for k, s in obs["stages"].items():
                    check(
                        0 <= s["gap"] <= s["span"]
                        and s["span"] - s["gap"]
                        <= s["work"]
                        <= int(p) * (s["span"] - s["gap"])
                        and s["tasks"] == c["sched"][p]["stages"][k]["tasks"],
                        "invalid task span",
                    )
        for k, count in c["counts"].items():
            if c["inventory"][k] != "work":
                continue
            ir = count["Ir"]

            def amount(p, unit):
                return median(
                    x["glue"] if k == "glue" else x["stages"][k][unit]
                    for x in observations[p]
                )

            span = amount("1", "span")
            tasked = k != "glue" and c["sched"]["1"]["stages"][k]["tasks"] > 0
            share = amount("1", "work") / span if tasked else 0
            stretch = {}
            for p in P:
                if tasked:
                    ratio = amount(p, "work") / amount("1", "work")
                elif k in ("glue", "drop"):
                    ratio = amount(p, "span") / span
                else:
                    ratio = 1
                if k in arena:
                    ratio /= scale(arena[k], ir, ownership[f]["arenas"], p)
                stretch[p] = ratio
            book[k].append(
                dict(
                    name=f,
                    ir=ir,
                    group=pool(k, route),
                    rate=span / ir,
                    share=share,
                    stretch=stretch,
                )
            )
    scheduler = compute(SCHED / "measurements")
    check(scheduler == read(SCHED / "prices.json"), "scheduler prices")
    check(marginal.calibrate() == read(HERE / "merge/prices.json"), "structural prices")
    from merge import stretch

    measured = stretch.calibrate()
    check(measured == read(HERE / "merge/stretch.json"), "property stretch")
    dispersion = {
        p: summarize(median(v[p]) for v in measured["controls"]["elapsed"].values())[1]
        for p in P
    }
    legacy = previous.calibrate(
        dict(
            c0=host["c0"],
            records=records,
            dispatch_ns={p: [v] for p, v in scheduler["dispatch_ns"].items()},
        )
    )
    return dict(
        version=VERSION,
        arena=arena,
        property_stretch=measured["elapsed"],
        property_dispersion=dispersion,
        service=book,
        baseline=legacy,
        clock=host["cpu"],
        calibration_driver=host["driver"],
    )


def summarize(values):
    vals = list(values)
    center = median(vals)
    check(center > 0 and all(math.isfinite(x) and x > 0 for x in vals), "invalid price")
    return center, 1.4826 * median(abs(math.log(x / center)) for x in vals)


def price(model, stage, route, ir, tasked):
    group = pool(stage, route)
    controls = [x for x in model["service"][stage] if x["group"] == group]
    if stage in STAGES - {"merge"}:
        controls = sorted(controls, key=lambda x: abs(math.log(x["ir"] / ir)))[:3]
    rate, spread = summarize(x["rate"] for x in controls)
    task_controls = [x for x in controls if x["share"] > 0] if tasked else controls
    share = median(x["share"] for x in task_controls) if tasked else 0
    stretches = {p: summarize(x["stretch"][p] for x in task_controls) for p in P}
    return dict(
        group=group,
        controls=sorted(x["name"] for x in controls),
        rate=rate,
        dispersion=spread,
        share=share,
        stretch={p: v[0] for p, v in stretches.items()},
        stretch_dispersion={p: v[1] for p, v in stretches.items()},
    )


if __name__ == "__main__":
    from common import write

    write(MODEL, calibrate())
