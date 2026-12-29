"""Compose independently priced task service with the frozen fork simulator."""

import math
import hashlib
import json
from statistics import median

from shared import BASE, P, check, read
from schedule.project import fork

SCHEDULER = read(BASE / "schedule/prices.json")


def token(obj):
    return hashlib.sha256(
        json.dumps(obj, sort_keys=True, allow_nan=False).encode()
    ).hexdigest()


def measure(c, k, p, field):
    return median(s["stages"][k][field] for s in c["native"][p])


def robust(errors):
    values = list(errors)
    check(
        len(values) > 1 and all(math.isfinite(v) for v in values), "missing variation"
    )
    return 1.4826 * median(abs(v) for v in values)


def component(ir, task, outside, price, drift=0):
    # These probes separately price actual worker and ordered service. No
    # embedded fork cost remains to subtract from the worker budgets.
    detail = {}
    ns = {}
    for p in P:
        weights = task[p]
        serial = outside[p]
        check(all(v > 0 for v in weights) and serial >= 0, "nonpositive service")
        sched = fork(
            [weights] if weights else [],
            sum(weights),
            int(p),
            SCHEDULER,
            ordered_ns=serial,
        )
        ns[p] = serial + sched["ns"]
        check(math.isfinite(ns[p]) and ns[p] > 0, "invalid service")
        detail[p] = dict(
            serial_ns=serial, remote_ns=0, topology=token(weights), **sched
        )
    base = outside["1"] + sum(task["1"])
    return dict(
        ir=ir,
        ns=ns,
        detail=detail,
        anchor_drift=drift,
        share=sum(task["1"]) / base,
        replaced_overhead_ns=0,
        service=price
        | dict(
            rate=base / ir["1"],
            stretch={
                p: ((outside[p] + sum(task[p])) / ir[p]) / (base / ir["1"]) for p in P
            },
        ),
    )


def overhead(c, k, p):
    weights = c["sched"][p]["stages"][k]["weights"]
    check(weights, "missing tasks")
    return fork([weights], measure(c, k, p, "work"), int(p), SCHEDULER)["overhead_ns"]


def residuals(c, k, pred):
    obs = {p: measure(c, k, p, "span") for p in P}
    y = pred["ns"]
    return {p: math.log(y[p] / obs[p]) for p in P}
