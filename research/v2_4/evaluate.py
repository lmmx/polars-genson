"""Independent of the profiler. Score forecasts and actions without pruning any cell."""

from math import isfinite, isclose
import re
from statistics import median, quantiles

from common import P, check
from corpus import SPLIT, cases
from scores import errors, pair_summary, summary

BAND = SPLIT["band"]
METRICS = ("wall1", "wall2", "wall4", "scale2", "scale4")


def outside_band(x):
    return abs(x) > BAND and not isclose(abs(x), BAND, abs_tol=1e-10, rel_tol=0)


def parity_ok(result, pipeline):
    fields = ["arrow_hash"] if pipeline else ["schema_hash"]
    if pipeline and "schema_hash" in result["bare"]:
        fields.append("schema_hash")
    for field in fields:
        val = result["bare"].get(field)
        if not (
            isinstance(val, str)
            and re.fullmatch("[0-9a-f]{16}", val)
            and int(val, 16)
            and result["recorder"].get(field) == val
        ):
            return False
    if pipeline:
        ipc = result.get("ipc")
        return bool(
            isinstance(ipc, str)
            and re.fullmatch("[0-9a-f]{64}", ipc)
            and int(ipc, 16)
            and result.get("ipc_legacy") == result["bare"]["arrow_hash"]
        )
    return True


def decide(pred, interval):
    lo, hi = interval
    check(all(map(isfinite, (lo, pred, hi))) and lo <= pred <= hi, "invalid interval")
    if hi < 0 and outside_band(hi):
        return "GO"
    if lo > 0 and outside_band(lo):
        return "STOP"
    return "ABSTAIN"


def ratio(x):
    return dict(
        wall1=x["1"],
        wall2=x["2"],
        wall4=x["4"],
        scale2=x["2"] / x["1"],
        scale4=x["4"] / x["1"],
    )


def reduce_runs(blocks):
    check(
        len(blocks) == SPLIT["blocks"] and all(len(b) == SPLIT["runs"] for b in blocks),
        "missing timing",
    )
    check(all(isfinite(t) and t > 0 for b in blocks for t in b), "invalid time")
    kept = [b[SPLIT["skip"] :] for b in blocks]
    merged = [t for b in kept for t in b]
    q = quantiles(merged, method="inclusive")
    return dict(ms=median(merged), iqr_ms=q[2] - q[0], medians=list(map(median, kept)))


def coverage(intervals):
    if not intervals:
        return dict(n=0)
    hits, width = [], []
    for value, pred, (a, b) in intervals:
        check(0 < a <= pred <= b and isfinite(b), "bad positive interval")
        hits.append(a <= value <= b)
        width.append(100 * (b - a) / pred)
    return dict(
        n=len(hits),
        hits=sum(hits),
        fraction=sum(hits) / len(hits),
        median_relative_width_pct=median(width),
    )


def aggregates(records):
    return {
        metric: dict(
            **summary(r["error"][metric] for r in records),
            interval=coverage(
                [
                    (r["actual"][metric], r["pred"][metric], r["bounds"][metric])
                    for r in records
                    if "bounds" in r
                ]
            ),
        )
        for metric in METRICS
    }


def pairs(rows):
    def group(items):
        stats = pair_summary(items, BAND)["all"]
        return dict(
            **stats,
            delta_error_pp=summary(r["pred"] - r["actual"] for r in items),
            interval_hits=sum(
                r["interval"][0] <= r["actual"] <= r["interval"][1] for r in items
            ),
            width_pp=median(r["interval"][1] - r["interval"][0] for r in items)
            if items
            else None,
            go=sum(r["decision"] == "GO" for r in items),
            stop=sum(r["decision"] == "STOP" for r in items),
            direction_flips=sum(r.get("direction_flip", False) for r in items),
            unstable_band=sum(r["unstable_band"] for r in items),
        )

    return dict(
        all=group(rows),
        outside=group([r for r in rows if outside_band(r["actual"])]),
        ties=group([r for r in rows if not outside_band(r["actual"])]),
        mechanisms={
            k: group([r for r in rows if r["mechanism"] == k])
            for k in sorted({r["mechanism"] for r in rows})
        },
        pool={p: group([r for r in rows if r["p"] == p]) for p in P},
    )


def score(forecasts, measured, name):
    order = [key for key, *_ in cases()]
    check(set(forecasts["arms"]) == set(measured) == set(order), "missing workloads")
    records, cells, native = {}, [], {}
    pipes = {key: spec[0] != "infer" for key, _, _, spec in cases()}
    matches = {
        key: {p: parity_ok(measured[key][p], pipes[key]) for p in P} for key in order
    }
    for key in order:
        arm = forecasts["arms"][key][name]
        check(set(measured[key]) == set(P) == set(arm["ms"]), "threads")
        native[key] = {p: reduce_runs(measured[key][p]["blocks_ms"]) for p in P}
        obs = {p: native[key][p]["ms"] for p in P}
        record = dict(
            error=errors(arm["ms"], obs), pred=ratio(arm["ms"]), actual=ratio(obs)
        )
        if name == "v24":
            record["bounds"] = arm["bounds"]
        records[key] = record
    expected = [
        (m, s + "/" + a, s + "/" + b, p) for m, s, a, b in SPLIT["pairs"] for p in P
    ]
    predicted = forecasts["pairs"][name]
    check(len(predicted) == len(expected), "missing pairs")
    for (m, a, b, p), pred in zip(expected, predicted, strict=True):
        check(
            (m, a, b, p)
            == tuple(pred[k] for k in ("mechanism", "base", "candidate", "p")),
            "wrong pair",
        )
        key = "wall" + p
        check(
            pred["pred"]
            == 100 * (records[b]["pred"][key] / records[a]["pred"][key] - 1)
            and decide(pred["pred"], pred["interval"]) == pred["decision"],
            "pair forecast",
        )
        u, v = measured[a][p], measured[b][p]
        check(pipes[a] == pipes[b], "incomparable pair")
        parity = (
            matches[a][p]
            and matches[b][p]
            and (
                (
                    u["ipc"] == v["ipc"]
                    and u["bare"]["arrow_hash"] == v["bare"]["arrow_hash"]
                )
                if pipes[a]
                else u["bare"]["schema_hash"] == v["bare"]["schema_hash"]
            )
        )
        act = 100 * (native[b][p]["ms"] / native[a][p]["ms"] - 1)
        blocks = [
            100 * (y / x - 1)
            for x, y in zip(
                native[a][p]["medians"], native[b][p]["medians"], strict=True
            )
        ]
        cell = dict(
            **pred,
            parity=parity,
            actual=act,
            error_pp=pred["pred"] - act,
            blocks=blocks,
            direction_flip=min(blocks) < 0 < max(blocks),
            unstable_band=any(outside_band(d) != outside_band(act) for d in blocks),
        )
        if not parity:
            cell.update(decision="ABSTAIN", blocked=pred["decision"])
        cells.append(cell)
    overall = aggregates(list(records.values()))
    groups = {
        source: aggregates(
            [
                v
                for k, v in records.items()
                if (k.split("/")[0] in SPLIT["blobs"]) == (source == "public")
            ]
        )
        for source in ("public", "generated")
    }
    decisions = pairs(cells)
    outside, ties = decisions["outside"], decisions["ties"]
    gates = {
        k: overall[k]["median"] <= limit
        for k, limit in dict(wall1=15, wall4=15, scale2=10, scale4=10).items()
    }
    gates.update(
        parity=all(r["parity"] for r in cells)
        and all(matches[key][p] for key in order for p in P),
        magnitude=decisions["all"]["delta_error_pp"]["median"] <= 10,
        ordering=outside["conditional_accuracy"] == 1,
        coverage=bool(outside["n"] and outside["coverage"] >= 0.5),
        ties=bool(ties["n"] and not ties["decided"]),
    )
    return dict(
        gates=gates,
        overall=overall,
        by_source=groups,
        paired=decisions,
        workloads=records,
        cells=cells,
        observed=native,
    )
