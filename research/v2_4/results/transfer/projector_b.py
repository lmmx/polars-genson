"""2.5.0 supports projection from a sealed, timing-free primary plus extra inventories."""

import math
from shared import P, VERSION, check, read
from book import MODEL
import evidence
import paths
import readers
from projector import project as primary
from uncertainty import loadings as shared_loadings, interval
from evaluate import decide


def loadings(result, p):
    factors = shared_loadings(result, p)
    if "reader_noise" in result:
        # The empirical overlap error here measures the full span. It
        # includes unsplit readers. Charge it on the full span as well.
        stage = result["stages"]["parquet_read"]
        price = stage["service"]
        key = "parquet_read." + price["group"] + "." + ",".join(price["controls"])
        total = result["ms"][p] * 1e6
        factors[f"stretch.{p}.{key}"] = (
            stage["ns"][p] * price["stretch_dispersion"][p] / total
        )
        tail = sum(result["stages"][k]["ns"][p] for k in ("decode", "conform", "drop"))
        factors[f"batch.{p}." + price["group"]] = (
            result["reader_noise"][p] * tail / total
        )
    return factors


def bounds(result):
    ms = result["ms"]
    loads = {p: loadings(result, p) for p in P}
    return {
        **{"wall" + p: interval(ms[p], loads[p]) for p in P},
        **{"scale" + p: interval(ms[p] / ms["1"], loads[p], loads["1"]) for p in P[1:]},
    }


def pair(a, b, p):
    ratio = b["ms"][p] / a["ms"][p]
    delta = 100 * (ratio - 1)
    limits = [100 * (x - 1) for x in interval(ratio, loadings(b, p), loadings(a, p))]
    return dict(pred=delta, interval=limits, decision=decide(delta, limits))


def project(d, book=None):
    book = book or read(MODEL)
    check(book["version"] == VERSION, "stale prices")
    evidence.validate(d)
    t = d["primary"]
    if d["reuse"] is not None:
        check(book["local"] == d["reuse"]["driver"], "different path driver")
    result = primary(t)
    result["version"] = VERSION
    result["replaced"] = []
    row, flag = paths.project(d, book["rows"])
    if flag:
        result["flags"].append(flag)
    stages = result["stages"]
    if row is not None:
        stages["rows"] = row
        result["replaced"].append("rows")
    if d["physical"] is not None:
        physical = book["physical"]
        stages["parquet_read"] = readers.project(
            d["physical"], t["sched"], t["read_ir"], physical
        )
        result["reader_noise"] = physical["downstream"]
        result["replaced"].append("parquet_read")
    for p in P:
        total = result["dispatch_ns"][p]
        for s in stages.values():
            ns = s["ns"][p]
            if s.get("empty"):
                check(ns == 0, "nonempty structural zero")
                continue
            f = s["detail"][p]
            check(
                ns > 0
                and math.isfinite(ns)
                and math.isclose(f["serial_ns"] + f["ns"] + f["remote_ns"], ns)
                and math.isclose(
                    f["ns"] * int(p), f["service_ns"] + f["idle_ns"], abs_tol=1e-5
                ),
                "budget conservation",
            )
            total += ns
        result["ms"][p] = total / 1e6
    result["bounds"] = bounds(result)
    return result
