"""Recompute diagnostic medians, matched contrasts and fixed-service ablations."""

import argparse
from collections import defaultdict
from itertools import product
from pathlib import Path
from statistics import median

if __package__:
    from . import wake
    from .account import inventory, require, steady
    from .calibrate import HERE, THREADS, dump
    from .compare import R30, cases, manifest, synthetic
    from .price import read
    from .project import fork, remote_drop
else:
    import wake
    from account import inventory, require, steady
    from calibrate import HERE, THREADS, dump
    from compare import R30, cases, manifest, synthetic
    from price import read
    from project import fork, remote_drop

ANCHOR = HERE.parent / "receipts/development/r30_sites.json"
MEASUREMENTS = HERE / "measurements"


def metrics(samples):
    result = {}
    for key in samples[0]:
        values = [s[key] for s in samples if s[key] is not None]
        result[key] = median(values)
    return result


def calls(raw, census):
    spec = cases()
    require(raw["source"] == R30, "development source")
    require(
        raw["cases"] == {case: list(info) for case, info in spec.items()},
        "case inventory",
    )
    for name in ("packed", "spread"):
        require(
            raw["inputs"][name] == manifest(synthetic(name == "packed")),
            "synthetic input",
        )
    require(
        raw["inputs"]["packed"]["blocks"] == raw["inputs"]["spread"]["blocks"],
        "multiset",
    )
    expected = set(product(spec, THREADS, range(9)))
    calls = defaultdict(list)
    paired = {}
    hashes = set()
    for s in raw["samples"]:
        name = s["case"]
        source, chunk, _ = spec[name]
        rows, p = raw["inputs"][source]["rows"], s["p"]
        expected.remove((name, p, s["round"]))
        out = inventory(s, rows, chunk)
        out["steady"] = steady(s)
        out["observer_pct"] = 100 * (out["wall"] / out["steady"] - 1)
        out["occupancy"] = out["force_work"] / (p * out["force_busy"])
        out["cpu_share"] = out["process_cpu"] / (p * out["wall"])
        out["force_cpu_occupancy"] = (
            out["force_cpu"] / out["force_work"] if s["clock"] == 2 else None
        )
        out["task_cpu_fraction"] = (
            (out["force_cpu"] + out["parse_cpu"]) / out["process_cpu"]
            if s["clock"] == 2
            else None
        )
        if source == "r30":
            require(
                s["hash"] == census["schema_hash"]
                and out["force_tasks"] == census["distinct"],
                "force count or output",
            )
            if chunk == 100:
                groups = sorted(
                    (t for worker in s["events"] for t in worker if t[0] == "fork"),
                    key=lambda event: event[3],
                )
                require(
                    [t[2] for t in groups] == census["chunk_distinct"], "group mismatch"
                )
        else:
            require(out["force_tasks"] == 64, "synthetic force count")
            hashes.add(s["hash"])
        if name in raw["inputs"]:
            bare = s["bare"]
            require(
                bare["schema_hash"] == s["hash"]
                and len(bare["runs"]) == 9
                and bare["threads"] == p
                and all(bare[k] == raw["inputs"][source][k] for k in ("rows", "bytes")),
                "output mismatch",
            )
            out["bare"] = median(round(1e9 * o["wall"]) for o in bare["runs"][2:])
        calls[name, p].append(out)
        paired[name, p, s["round"]] = out
    require(not expected and len(hashes) == 1, "missing call or parity")
    effects = {}
    for name in ("small", "large", "one", "serial_check", "packed"):
        base, metric = ("spread", "bare") if name == "packed" else ("r30", "steady")
        for p in THREADS:
            deltas = [
                100 * (paired[name, p, r][metric] / paired[base, p, r][metric] - 1)
                for r in range(9)
            ]
            effects[f"{name}-{p}"] = {
                "median_pct": median(deltas),
                "faster": sum(x < 0 for x in deltas),
                "range": [min(deltas), max(deltas)],
            }
    return {
        name: {str(p): metrics(calls[name, p]) for p in THREADS} for name in spec
    }, effects


def retirement(raw, census):
    names = ["r30", "width1", "width4", "width8"]
    expected = set(product(names, THREADS, (False, True), range(7)))
    rows = defaultdict(list)
    hashes = defaultdict(set)
    for sample in raw["samples"]:
        case, p, local = (sample[k] for k in ("case", "p", "local"))
        expected.remove((case, p, local, sample["round"]))
        n, d = (
            (2699, census["distinct"] - census["admitted"])
            if case == "r30"
            else (160, 159)
        )
        out = inventory(sample, n, 100, d)
        require(not local or not out["remote"], "coordinator control")
        hashes[case].add(sample["hash"])
        rows[f"{case}-{p}-{'local' if local else 'parallel'}"].append(
            {
                k: out[k]
                for k in ("retire", "retire_cpu", "ordered", "remote", "duplicates")
            }
        )
    require(
        not expected
        and hashes["r30"] == {census["schema_hash"]}
        and all(len(v) == 1 for v in hashes.values()),
        "retire parity",
    )
    return {k: metrics(v) for k, v in sorted(rows.items())}


def ablation(census, prices):
    prior = HERE.parents[1] / "v2_3"
    old = read(prior / "results/predictions.json")["workloads"]["r30_sites"]
    model = read(prior / "model.json")
    groups = census["force_groups"]
    n = census["distinct"]
    merge = old["stages"]["merge"]
    variants = {
        "unit_flat": [[1] * n],
        "weighted_flat": [[x for group in groups for x in group]],
        "ordered": groups,
    }
    projections = {}
    for key, variant in variants.items():
        projections[key] = {}
        for p in THREADS:
            f = fork(
                variant,
                merge["task_ns"]["1"],
                p,
                prices,
                model["stretch"][str(p)]["merge"],
                ordered_ns=merge["serial_ns"],
            )
            f["remote_drop"] = remote_drop(n - census["admitted"], f, p, prices)
            projections[key][str(p)] = f
    return projections


def pulse(raw):
    out = {}
    for key, recordings in sorted(wake.groups(raw, "probe").items()):
        p, n, body, direction, pause = key
        if p != 4 or n != 4 or body != 16000:
            continue
        out[f"{direction}-{pause}"] = metrics(
            [
                {
                    "wall": span,
                    "tail": tail,
                    "first": starts[0],
                    "service": work,
                    "workers": len(starts),
                    "coordinator_off_cpu": max(0, span - cpu),
                }
                for span, cpu, starts, _, work, tail in recordings
            ]
        )
    return out


def unique_shapes(measured, forecasts):
    """Sensitivity only. Reversal at N=13 reproduces the same heavy positions."""
    groups = wake.groups(measured, "check")
    samples = defaultdict(list)
    predicted = {}
    for row in forecasts:
        p, n, body, orientation, pause = row["case"]
        weights = [5 if orientation and i % 4 == 0 else 1 for i in range(n)]
        if orientation == 2:
            weights.reverse()
        key = p, n, body, tuple(weights), pause
        samples[key].extend(x[0] for x in groups.pop(tuple(row["case"])))
        values = row["initial"], row["revised"]
        require(predicted.setdefault(key, values) == values, "orientation mismatch")
    require(not groups and len(samples) == 96, "control count")
    return {
        label: [
            median(
                100 * abs(predicted[k][i] / median(v) - 1)
                for k, v in samples.items()
                if k[0] in ps
            )
            for i in range(2)
        ]
        for label, ps in (("multi", [2, 4]), ("1", [1]), ("2", [2]), ("4", [4]))
    }


def compute(anchor=ANCHOR):
    raw = read(anchor)
    require(
        raw["sha256"] == R30 and raw["rows"] == 2699 and raw["bytes"] == 77768,
        "anchor mismatch",
    )
    census = raw["census"]
    report, pairs = calls(read(MEASUREMENTS / "calls.json.gz"), census)
    return {
        "calls": report,
        "pairs": pairs,
        "unique_shapes": unique_shapes(
            read(MEASUREMENTS / "verification_actual.json.gz"),
            read(MEASUREMENTS / "verification.json"),
        ),
        "retirement": retirement(read(MEASUREMENTS / "retire.json.gz"), census),
        "fixed_service": ablation(census, read(HERE / "prices.json")),
        "pulse": pulse(read(MEASUREMENTS / "activation.json.gz")),
    }


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--anchor", type=Path, default=ANCHOR)
    parser.add_argument("--out", type=Path, default=MEASUREMENTS / "summary.json")
    args = parser.parse_args()
    dump(args.out, compute(args.anchor))
