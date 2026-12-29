"""Heuristic log intervals. Share primitive-price errors in derived ratios."""

import math

from common import P
from evaluate import BAND, decide
from pricing import previous

# Use the predeclared noise band as a two-sigma floor for a call.
NOISE = BAND / 200


def loadings(result, p):
    total = result["ms"][p] * 1e6
    factors = {}
    for stage, d in result["stages"].items():
        if d.get("empty"):
            continue
        price = d["service"]
        pool = stage + "." + price["group"] + "." + ",".join(price["controls"])
        w = d["ns"][p] / total
        factors["price." + pool] = w * price["dispersion"]
        factors["anchor." + pool] = w * d["anchor_drift"]
        obs = d["detail"][p]
        task = obs["task_ns"] / total
        if stage in ("glue", "drop"):
            task = w
        factors["stretch." + p + "." + pool] = task * price["stretch_dispersion"][p]
        # Coordination is the least transferable part. Allow an entire
        # overhead term either way at two standard deviations.
        factors["coord." + p + "." + pool + "." + obs["topology"]] = (
            obs["overhead_ns"] + obs["remote_ns"]
        ) / (2 * total)
    factors["dispatch." + p] = result["dispatch_ns"][p] / (2 * total)
    return factors


def interval(value, right, left=None):
    # First-order propagation on log(T), with perfect correlation for
    # like prices. Residual call noise is independent across arms.
    variance = NOISE**2 * (1 if left is None else 2)
    left = left or {}
    variance += sum(
        (right.get(k, 0) - left.get(k, 0)) ** 2
        for k in sorted(right.keys() | left.keys())
    )
    factor = math.exp(1.96 * math.sqrt(variance))
    return [value / factor, value * factor]


def bounds(result):
    ms = result["ms"]
    load = {p: loadings(result, p) for p in P}
    return {
        **{"wall" + p: interval(ms[p], load[p]) for p in P},
        **{"scale" + p: interval(ms[p] / ms["1"], load[p], load["1"]) for p in P[1:]},
    }


def pair(a, b, p, legacy=False):
    delta = 100 * (b["ms"][p] / a["ms"][p] - 1)
    if legacy:
        limits = previous.decide(a, b, p)["interval"]
    else:
        limits = [
            100 * (x - 1)
            for x in interval(b["ms"][p] / a["ms"][p], loadings(b, p), loadings(a, p))
        ]
    return dict(pred=delta, interval=limits, decision=decide(delta, limits))
