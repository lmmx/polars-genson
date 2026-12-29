"""One isolated fixed-work fork. All other budgets are inherited unchanged."""

import math
from pathlib import Path

from context_d import PRICE, VERSION, B, P, check, digest, read

# isort: split
from book import MODEL
from evaluate import decide
from evidence import distill as capture
from evidence import validate as validate_b
from kernels import token
from paths import charge, counter, fixed
from projector_b import loadings as old_loadings
from projector_b import project as baseline
from schedule_loss import forecast, interpolate
from uncertainty import interval

SCAN_PRICE = "e5046253b41c4ba72f403a8503d1e6b9dabcf83504db9f2beced0e14f3cf94a2"


def partitions(d):
    """Typed row ownership evidence. No time measurement or worker assignment."""
    validate_b(d)
    if d["reuse"] is None:
        return None
    t = d["primary"]
    result = {}
    for p in P:
        rows = t["sched"][p]["stages"]["rows"]
        blocks = t["arenas"][p]
        check(
            rows["visits"] == 1
            and rows["weights"] == t["chunks"][p]
            and rows["tasks"] == len(blocks) > 0,
            "unwitnessed row fork",
        )
        width = math.ceil(t["rows"] / (4 * int(p)))
        parts = []
        offset = 0
        for b, size in zip(blocks, rows["weights"], strict=True):
            check(
                b["rows"] == min(width, t["rows"] - offset) > 0,
                "noncontiguous row block",
            )
            parts.append([offset, b["rows"], size])
            offset += b["rows"]
        check(
            offset == t["rows"] and sum(x[2] for x in parts) == t["bytes"], "ownership"
        )
        result[p] = parts
    return result


def wrap(d):
    return {"version": VERSION, "prior": d, "row_forks": partitions(d)}


def distill(spec, path):
    return wrap(capture(spec, Path(path)))


def task_weights(d, old):
    book = read(MODEL)["rows"]
    t = d["primary"]
    anchors, blocks = counter(t, d["reuse"])
    hi = t["samples"][-1]
    streaming = (
        hi["counts"]["rows"]["Ir"] - sum(fixed(x, book["unit"]) for x in anchors[-1])
    ) / hi["bytes"]
    cost, weights = charge(blocks["4"], t["chunks"]["4"], streaming, book, "4")
    f = old["detail"]["4"]
    check(
        cost == old["ir"]["4"]
        and token(weights) == f["topology"]
        and f["groups"] == 1
        and f["tasks"] == len(weights)
        and f["serial_ns"] == f["remote_ns"] == 0
        and math.isclose(sum(weights), f["service_ns"])
        and math.isclose(max(max(weights), sum(weights) / 4), f["lower_ns"]),
        "unreconciled demand",
    )
    return weights


def uncertainty(weights, table):
    # Same interpolation as the charged loss, but on empirical dispersion.
    mean = sum(weights) / 16
    f = max(0, min(1, (weights[-1] / (sum(weights[:-1]) / 15) - 0.25) / 0.75))
    scale = 0
    for group, share in (("quarter", 1 - f), ("full", f)):
        if share:
            data = [
                {"mean_ns": x["mean_ns"], "slots_ns": x["slots_mad_ns"]}
                for x in table[group]
            ]
            value = interpolate(data, mean)
            check(value is not None, "missing variability control")
            scale += value * share
    return 1.4826 * scale


def loadings(out, p, label):
    terms = old_loadings(out, p)
    info = out["row_schedule"]
    if p == "4" and info["replaced"]:
        keys = [k for k in terms if k.startswith("coord.4.rows.")]
        check(len(keys) == 1, "coordination sensitivity")
        floor = terms.pop(keys[0])
        # One independent residual for each warm process. No cancellation
        # across opposite sides of a comparison with identical topology.
        terms["slot." + label] = max(
            floor, info["dispersion_ns"] / (out["ms"][p] * 1e6)
        )
    return terms


def bounds(out):
    t = out["ms"]
    a = {p: loadings(out, p, p) for p in P}
    return {
        **{"wall" + p: interval(t[p], a[p]) for p in P},
        **{"scale" + p: interval(t[p] / t["1"], a[p], a["1"]) for p in P[1:]},
    }


def pair(a, b, p):
    check(
        a["version"] == b["version"] == VERSION
        and a["row_schedule"]["mode"] == b["row_schedule"]["mode"],
        "version or method",
    )
    ratio = b["ms"][p] / a["ms"][p]
    pred = 100 * (ratio - 1)
    limits = [
        100 * (x - 1)
        for x in interval(ratio, loadings(b, p, "right"), loadings(a, p, "left"))
    ]
    return {"pred": pred, "interval": limits, "decision": decide(pred, limits)}


def project(record, mode="fixed"):
    check(
        mode in ("fixed", "duration")
        and set(record) == {"version", "prior", "row_forks"}
        and record["version"] == VERSION,
        "wrong distillate",
    )
    check(digest(PRICE) == SCAN_PRICE, "scan calibration changed")
    d = record["prior"]
    parts = partitions(d)
    check(token(record["row_forks"]) == token(parts), "changed row partitions")
    out = baseline(d)
    check(
        digest(MODEL)
        == read(B / "freeze_b.json")["sources"][str(MODEL.relative_to(B.parents[3]))],
        "parent prices",
    )
    out["version"] = VERSION
    info = {
        "mode": mode,
        "replaced": False,
        "reason": "outside flat row route",
        "price": digest(PRICE),
    }
    out["row_schedule"] = info
    if "rows" not in out["replaced"]:
        return out
    check(parts is not None, "missing ownership")
    stage = out["stages"]["rows"]
    f = stage["detail"]["4"]
    weights = task_weights(d, stage)
    info.update(
        service_by_task_ns=weights,
        mean_ns=sum(weights) / len(weights),
        tail_ratio=weights[-1] / (sum(weights[:-1]) / (len(weights) - 1))
        if len(weights) > 1
        else None,
    )
    table = read(PRICE)
    cost, used = forecast(weights, table, mode)
    if not used:
        check(math.isclose(f["ns"], cost + f["ideal_ns"]), "fallback mismatch")
        info["reason"] = (
            "task count"
            if len(weights) != 16
            else "nonuniform tasks"
            if any(abs(w / (sum(weights[:-1]) / 15) - 1) > 0.10 for w in weights[:-1])
            else "mean outside calibration"
        )
        return out
    prior_ns = f["ns"]
    # Under this empirical fork model task_ns is balanced service. There is
    # no simulated worker assignment or identified peak. Lost capacity already
    # includes launch, imbalance and return. Discard all deterministic ownership.
    f.update(
        ns=f["ideal_ns"] + cost,
        task_ns=f["ideal_ns"],
        overhead_ns=cost,
        idle_ns=4 * cost,
        off_worker_items=None,
        worker_groups=None,
        task_ns_role="service/P",
        method=mode + "-workload-table",
    )
    check(
        f["ns"] + 1e-6 >= f["lower_ns"]
        and math.isclose(f["ns"] * 4, f["idle_ns"] + f["service_ns"]),
        "capacity",
    )
    stage["ns"]["4"] = f["ns"]
    total = out["dispatch_ns"]["4"] + sum(s["ns"]["4"] for s in out["stages"].values())
    check(math.isclose(total, out["ms"]["4"] * 1e6 - prior_ns + f["ns"]), "call budget")
    out["ms"]["4"] = total / 1e6
    info.update(
        replaced=True,
        reason="in range",
        loss_ns=cost,
        previous_loss_ns=prior_ns - f["ideal_ns"],
        dispersion_ns=uncertainty(weights, table["table"]["4"][mode]),
    )
    out["bounds"] = bounds(out)
    return out
