"""Predeclared primitive comparison. Nominal duty is supplied by the generator."""

import argparse
from pathlib import Path
from statistics import median

if __package__:
    from . import wake
    from .calibrate import THREADS, dump
    from .price import read
    from .project import fork
else:
    import wake
    from calibrate import THREADS, dump
    from price import read
    from project import fork


def scenarios():
    for p in THREADS:
        for n in (7, 13, 20):
            for duration in (2000, 32000):
                for placement in range(3):
                    for pause in (0, 64000):
                        yield (p, n, duration, placement, pause)


def forecasts(baseline, candidate):
    rows = []
    for key in scenarios():
        p, n, duration, placement, pause = key
        weights = [5 if placement and i % 4 == 0 else 1 for i in range(n)]
        if placement == 2:
            weights.reverse()
        row = {"case": list(key)}
        for name, prices in (("initial", baseline), ("revised", candidate)):
            f = fork([weights], n * duration, p, prices, prior_ns=pause)
            row[name] = f["ns"]
        rows.append(row)
    return rows


def score(predictions, measured):
    observations = wake.groups(measured, "check")
    rows = []
    for row in predictions:
        samples = observations.pop(tuple(row["case"]))
        rows.append({**row, "observed": median(w[0] for w in samples)})
    if observations:
        raise ValueError("missing predictions")
    medians = {}
    for label, ps in (("multi", [2, 4]), ("1", [1]), ("2", [2]), ("4", [4])):
        medians[label] = {
            name: median(
                100 * abs(row[name] / row["observed"] - 1)
                for row in rows
                if row["case"][0] in ps
            )
            for name in ("initial", "revised")
        }
    return {"rows": rows, "median_absolute_pct": medians}


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("mode", choices=["forecast", "score"])
    parser.add_argument("first", type=Path)
    parser.add_argument("second", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    fn = forecasts if args.mode == "forecast" else score
    dump(args.output, fn(read(args.first), read(args.second)))
