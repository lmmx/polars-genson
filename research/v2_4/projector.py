"""CFAR 2.4. Positive stage budgets and explicit fork ownership, no target times."""

import math
import hashlib
import json

from common import P, PRIOR, VERSION, digest, check, read
from ownership import local_work
from inventory import verify
from merge import growth
from pricing import MODEL, SCHED, price, previous
from schedule.project import fork, remote_drop
from trace_work import differential_scale_counter


def validate(t):
    check(t["version"] == VERSION, "unknown distillate")
    spec = t["spec"]
    route = verify(spec, t, False)
    check(
        t["schema_sha256"] == (digest(PRIOR / spec[3]) if route == "known" else None),
        "schema identity",
    )
    check(set(t["chunks"]) == set(t["arenas"]) == set(P), "missing partitions")
    c = t["census"]
    check(t["arenas"]["1"] == c.get("blocks", []), "wrong arena")
    for p, b in t["arenas"].items():
        n = t["rows"]
        step = math.ceil(n / (4 * int(p)))
        check(
            len(t["chunks"][p]) == math.ceil(n / step)
            and sum(t["chunks"][p]) == t["bytes"]
            and all(x > 0 for x in t["chunks"][p]),
            "wrong chunk table",
        )
        if route in ("interned", "forced"):
            check(
                [v["rows"] for v in b] == [min(step, n - i) for i in range(0, n, step)]
                and all(
                    type(v[k]) is int and v[k] >= 0
                    for v in b
                    for k in ("objects", "keys", "states", "joins")
                ),
                "wrong local tables",
            )
        else:
            check(b == [], "unexpected arena")
    samples = t["samples"]
    check(
        len(samples) >= 2 or len(samples) == 1 and samples[0]["rows"] == t["rows"],
        "incomplete ladder",
    )
    last = 0
    for anchor in samples:
        check(
            verify(spec, anchor) == route and anchor["census"]["driver"] == c["driver"],
            "route or build drift",
        )
        skew = anchor["bytes"] * t["rows"] / (anchor["rows"] * t["bytes"]) - 1
        check(abs(skew) <= 0.05 and abs(anchor["skew"] - skew) < 1e-10, "sample skew")
        check(last < anchor["rows"] <= t["rows"], "bad ladder order")
        last = anchor["rows"]
    check(not growth.coverage(c, samples[-1]["census"]), "uncovered force work")
    check(
        t.get("escalations", [])
        == [
            dict(rows=a["rows"], reasons=growth.coverage(c, a["census"]))
            for a in samples[1:-1]
        ]
        and all(x["reasons"] for x in t.get("escalations", [])),
        "missing escalation record",
    )
    return route


def units(stage, t, book, flags):
    """Separate stage growth from p-dependent extra local table work."""
    lo, hi = t["samples"][0], t["samples"][-1]
    c = t["census"]
    if stage == "parquet_read":
        check(type(t["read_ir"]) is int and t["read_ir"] > 0, "physical read evidence")
        return dict.fromkeys(P, t["read_ir"]), 0.0
    if stage in growth.STAGES:
        point = growth.grow(stage, lo, hi, t)
        alt = growth.grow(stage, lo, lo, t)
        return dict.fromkeys(P, point), abs(math.log(point / alt)) / 2
    if stage in ("rows", "glue") and c["route"] in ("interned", "forced"):
        marginal = book["arena"][stage]

        def remainder(anchor):
            observed = anchor["counts"][stage]["Ir"]
            rest = observed - local_work(anchor["census"]["blocks"], marginal)
            if rest < 0:
                check(stage == "glue", "entry cost exceeds row work")
                flags.add("cleanup price saturated")
            return max(0, rest)

        if stage == "rows":
            streaming = remainder(hi) * t["bytes"] / hi["bytes"]
            alternate = remainder(lo) * t["bytes"] / lo["bytes"]
        elif t["spec"][0] == "infer":
            streaming, alternate = remainder(hi), remainder(lo)
        else:
            streaming = differential_scale_counter(
                remainder(lo), lo["rows"], remainder(hi), hi["rows"], t["rows"]
            )["pred"]
            alternate = remainder(hi) * t["rows"] / hi["rows"]
        counts = {p: streaming + local_work(t["arenas"][p], marginal) for p in P}
        alt = alternate + local_work(t["arenas"]["1"], marginal)
        return counts, abs(math.log(counts["1"] / alt)) / 2
    point = previous.grow(stage, lo, hi, t)
    alt = hi["counts"][stage]["Ir"] * t["bytes"] / hi["bytes"]
    return dict.fromkeys(P, point), abs(math.log(point / alt)) / 2


def topology(k, t, p, book):
    c = t["census"]
    if k == "merge":
        if c["route"] == "forced":
            return c["force_groups"]
        return c["property_groups"]
    if k == "glue":
        return []
    ws = t["sched"][p]["stages"][k]["weights"]
    if not ws:
        return []
    if k == "rows":
        # Each arena belongs to exactly one scheduled block.
        unit = book["arena"]["rows"]
        hi = t["samples"][-1]
        stream = (
            hi["counts"]["rows"]["Ir"] - local_work(hi["census"]["blocks"], unit)
        ) / hi["bytes"]
        ws = [
            x * stream + local_work([block], unit)
            for x, block in zip(ws, t["arenas"][p], strict=True)
        ]
    return [ws]


def project(t, book=None, scheduler=None):
    book = book or read(MODEL)
    scheduler = scheduler or read(SCHED / "prices.json")
    check(book["version"] == VERSION, "wrong prices")
    route = validate(t)
    totals = dict(scheduler["dispatch_ns"])
    stages = {}
    flags = set()
    c = t["census"]
    for k in t["samples"][-1]["counts"]:
        if t["inventory"][k] == "empty_marker":
            stages[k] = dict(empty=True, ns=dict.fromkeys(P, 0))
            continue
        ir, drift = units(k, t, book, flags)
        groups = {p: topology(k, t, p, book) for p in P}
        prop = k == "merge" and route == "interned"
        force = k == "merge" and route == "forced"
        tariff = price(book, k, route, ir["1"], any(groups.values()) and not prop)
        if prop and groups["1"]:
            tariff["stretch"] = book["property_stretch"]
            tariff["stretch_dispersion"] = book["property_dispersion"]
        budget = {p: ir[p] * tariff["rate"] for p in P}
        share = growth.parallel_fraction(c) if prop else tariff["share"]
        if force:
            # Ordered dedup grows with *input rows*, including repeated states.
            costs = growth.prices()["forced"]
            serial = (costs["fixed"] + costs["rows"] * t["rows"]) * tariff["rate"]
            share = max(0, 1 - serial / budget["1"]) if c["distinct"] else 0
        ref = fork(
            groups["1"], budget["1"] * share if groups["1"] else 0, 1, scheduler
        )["overhead_ns"]
        detail = {}
        ns = {}
        for p in P:
            potential = budget[p]
            inside = potential * share if groups[p] else 0
            serial = potential - inside
            # The 1T controls already include one fork. Replace its overhead.
            if prop:
                inside = max(0, inside - ref)
            else:
                deduction = min(serial, ref)
                serial -= deduction
                inside = max(0, inside - (ref - deduction))
            factor = tariff["stretch"][p]
            if k in ("glue", "drop"):
                serial *= factor
            sched = fork(
                groups[p], inside, int(p), scheduler, stretch=factor, ordered_ns=serial
            )
            remote = (
                remote_drop(c["distinct"] - c["admitted"], sched, int(p), scheduler)
                if force
                else 0
            )
            ns[p] = serial + sched["ns"] + remote
            check(math.isfinite(ns[p]) and ns[p] > 0, "invalid service cost")
            detail[p] = dict(
                serial_ns=serial,
                remote_ns=remote,
                topology=hashlib.sha256(json.dumps(groups[p]).encode()).hexdigest(),
                **sched,
            )
            totals[p] += ns[p]
        stages[k] = dict(
            ir=ir,
            ns=ns,
            service=tariff,
            share=share,
            anchor_drift=drift,
            replaced_overhead_ns=ref,
            detail=detail,
        )
    return dict(
        version=VERSION,
        ms={p: v / 1e6 for p, v in totals.items()},
        flags=sorted(flags),
        dispatch_ns=scheduler["dispatch_ns"],
        stages=stages,
    )
