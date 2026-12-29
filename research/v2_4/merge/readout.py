"""Recompute the merge investigation entirely from archived development observations."""

import argparse
import hashlib
import json
import math
from statistics import median

from .calibrate import calibrate
from .census import HERE, require, validate
from .growth import PRICES, STAGES, coverage, grow, merge_work, parallel_fraction
from .stretch import calibrate as stretch_prices
from .stretch import summary

PRIOR = HERE.parents[1] / "v2_3"
RECEIPTS = HERE / "receipts"


def read(name):
    return json.loads((RECEIPTS / f"{name}.json").read_text())


def error(pred, actual):
    return 100 * (pred / actual - 1)


def frame(observation):
    c = observation["census"]
    return {
        "rows": c["rows"],
        "bytes": c["bytes"],
        "census": c,
        "counts": {"merge": {"Ir": observation["Ir"]["merge"]}},
    }


def work_trial(low, high, full):
    lo, hi, target = [frame(x) for x in (low, high, full)]
    c = full["census"]
    raw = merge_work(c)
    pred = grow("merge", lo, hi, target)
    observed = full["Ir"]["merge"]
    return {
        "n": c["rows"],
        "bytes": c["bytes"],
        "anchor_n": hi["rows"],
        "distinct": c["distinct"],
        "expanded": c["expanded"],
        "admitted": c["admitted"],
        "raw": raw,
        "pred": pred,
        "actual": observed,
        "raw_error": error(raw, observed),
        "error": error(pred, observed),
        "gaps": coverage(c, hi["census"]),
    }


def unforced(row):
    c = row["census"]
    validate(c)
    ir = row["Ir"]
    require(ir["merge"] == ir["serial"] + ir["property"], "instruction conservation")
    require(
        all(t["schema_hash"] == c["schema_hash"] for t in row["threads"].values()),
        "schema mismatch",
    )
    require(set(row["threads"]) == {"1", "2", "4"}, "thread sweep")
    pred = merge_work(c)
    share = parallel_fraction(c)
    native = median(group / total for total, group in row["native_ns"][4:])
    return {
        "n": c["rows"],
        "bytes": c["bytes"],
        "roots": c["admitted"],
        "chunk_count": len(c["chunk_distinct"]),
        "nodes": c["accumulator"]["nodes"],
        "states": c["merge"]["absorbed"],
        "skips": c["merge"]["skipped"],
        "aliases": c["merge"]["aliases"],
        "tasks": [row["threads"][p]["row_tasks"] for p in ("1", "2", "4")],
        "batches": c["merge"]["property_batches"],
        "callbacks": c["merge"]["property_tasks"],
        "outer_tasks": sum(map(len, c["property_groups"])),
        "raw": pred,
        "observed": ir["merge"],
        "error": error(pred, ir["merge"]),
        "predicted_share": share,
        "ir_share": ir["property"] / ir["merge"],
        "native_share": native,
    }


def r30():
    ladder = read("r30")["records"]
    trace = json.loads((PRIOR / "results/r30_claims.json").read_text())
    full = json.loads((PRIOR / "receipts/full_r30_claims.json").read_text())
    c = ladder[str(trace["rows"])]["census"]
    require(full["schema"] == c["schema_hash"], "wrong r30 input")
    lo, hi = ({**s, "census": ladder[str(s["rows"])]["census"]} for s in trace["samples"])
    high = hi["census"]
    actual = full["actual_ir"]
    old = full["predicted_ir"]
    stage = {}
    for key in sorted(STAGES):
        predicted = grow(key, lo, hi, {**trace, "census": c})
        stage[key] = {
            "original": old[key],
            "observed": actual[key],
            "pred": predicted,
            "error": error(predicted, actual[key]),
        }
    a, b = lo["counts"]["merge"]["Ir"], hi["counts"]["merge"]["Ir"]
    alpha = math.log(b / a) / math.log(hi["rows"] / lo["rows"])
    slope = (b - a) / (hi["bytes"] - lo["bytes"])
    require(
        alpha >= 0.70 and math.isclose(a + slope * (trace["bytes"] - lo["bytes"]), old["merge"]),
        "wrong historical mode",
    )
    alternatives = {
        "linear_fixed": old["merge"],
        "per_row": b * c["rows"] / high["rows"],
        "power": b * (c["rows"] / high["rows"]) ** alpha,
        "per_root": b * c["distinct"] / high["distinct"],
        "per_accumulator_node": b * c["accumulator"]["nodes"] / high["accumulator"]["nodes"],
        "per_accepted_state": b * c["merge"]["absorbed"] / high["merge"]["absorbed"],
        "structural": stage["merge"]["pred"],
    }
    by_patch = {}
    for name, keys in {"merge": ["merge"], "schema": sorted(STAGES)}.items():
        x = old["total"] + sum(stage[k]["pred"] - old[k] for k in keys)
        by_patch[name] = {"new_total": x, "error": error(x, actual["total"])}
    return {
        "ladder": {k: unforced(v) for k, v in ladder.items()},
        "alpha": alpha,
        "stage": stage,
        "alternatives": alternatives,
        "unchanged_rows_and_glue": by_patch,
    }


def transfer():
    cases = read("matched")["records"]
    records = {}
    for name, inputs in read("transfer").items():
        full = inputs[2] if len(inputs) == 3 else cases[name]
        result = work_trial(inputs[0], inputs[1], full)
        if name in cases and full["census"]["route"] == "interned":
            result["partition"] = unforced(full)
        records[name] = result
    synthetic = [v for k, v in records.items() if k != "r30_sites"]
    return {
        "records": records,
        "synthetic_med_abs": median(abs(x["error"]) for x in synthetic),
        "synthetic_raw_med_abs": median(abs(x["raw_error"]) for x in synthetic),
        "synthetic_max_abs": max(abs(x["error"]) for x in synthetic),
    }


def stress():
    stress = read("stress")
    escalated = read("escalation")
    branch = {}
    for key, records in escalated.items():
        full = stress[key]
        c = full["census"]
        trials = []
        for anchor in [stress["high"], *records]:
            trials.append(work_trial(stress["low"], anchor, full))
        require(not trials[-1]["gaps"] and all(t["gaps"] for t in trials[:-1]), "escalation path")
        branch[key] = {"fresh_objects": c["merge"]["fresh_objects"], "attempts": trials}
    return branch


def stretch():
    replay = stretch_prices()
    require(replay == json.loads((HERE / "stretch.json").read_text()), "stretch drift")
    perturbation = {"elapsed": [], "cpu": []}
    for suffix in ("", "1", "2"):
        for item in read("stretch" + suffix)["records"].values():
            for p, obs in item["sweeps"].items():
                stats = summary(item["census"], obs, int(p))
                for mode, values in perturbation.items():
                    values.append(abs(stats[mode]["perturbation_pct"]))
    return {
        m: {
            "stretch": replay[m],
            "by_control": {
                n: {p: median(seq) for p, seq in vals.items()}
                for n, vals in replay["controls"][m].items()
            },
            "median_perturbation": median(values),
            "max_perturbation": max(values),
        }
        for m, values in perturbation.items()
    }


def readout():
    require(calibrate() == json.loads(PRICES.read_text()), "merge price drift")
    sources = {p.name: hashlib.sha256(p.read_bytes()).hexdigest() for p in RECEIPTS.glob("*.json")}
    return {
        "sources": sources,
        "r30": r30(),
        "transfer": transfer(),
        "stress": stress(),
        "stretch": stretch(),
    }


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true")
    output = readout()
    if parser.parse_args().check:
        require(output == json.loads((HERE / "readout.json").read_text()), "readout drift")
        print("merge evidence replayed")
    else:
        print(json.dumps(output, sort_keys=True, indent=2))
