"""Conditional transfer test for the single 4T row fork. Inputs in ns."""

from math import isfinite

from scan_book import check

# isort: split
import itertools

from kernels import SCHEDULER
from schedule.project import fork


def interpolate(axis, mean):
    check(
        len(axis) == 6 and all(0 <= v["slots_ns"] and v["mean_ns"] > 0 for v in axis),
        "missing calibration",
    )
    if not axis[0]["mean_ns"] <= mean <= axis[-1]["mean_ns"]:
        return None
    for a, b in itertools.pairwise(axis):
        check(a["mean_ns"] < b["mean_ns"], "invalid bracket")
        if mean <= b["mean_ns"]:
            f = (mean - a["mean_ns"]) / (b["mean_ns"] - a["mean_ns"])
            return (1 - f) * a["slots_ns"] + f * b["slots_ns"]
    raise ValueError("bad axis")


def forecast(weights, book, mode):
    check(
        mode in ("original", "fixed", "duration")
        and weights
        and all(isfinite(v) and v > 0 for v in weights),
        "bad fork",
    )

    def fallback():
        f = fork([weights], sum(weights), 4, SCHEDULER)
        return f["ns"] - f["ideal_ns"], False

    if mode == "original" or len(weights) != 16:
        return fallback()
    ref = sum(weights[:-1]) / 15
    if any(abs(w / ref - 1) > 0.10 for w in weights[:-1]):
        return fallback()
    mean = sum(weights) / 16
    table = book["table"]["4"][mode]
    fraction = max(0, min(1, (weights[-1] / ref - 0.25) / 0.75))
    charge = 0
    for key, share in (("quarter", 1 - fraction), ("full", fraction)):
        if share:
            value = interpolate(table[key], mean)
            if value is None:
                return fallback()
            charge += share * value
    return max(charge, max(weights) - 4 * mean), True
