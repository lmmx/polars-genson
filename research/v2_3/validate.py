"""Separate prediction-only and timing-only processes with receipts linking the two."""

import json
import subprocess
import sys
from pathlib import Path
from statistics import median, quantiles
from tempfile import TemporaryDirectory

from scores import errors, historical, pair_summary, summary
from trace_work import DRIVER, HERE, check, digest, distill, run

SPLIT = json.loads((HERE / "split.json").read_text())
BARE = DRIVER.with_name("bare_driver")


def write(path, obj):
    with path.open("x") as f:
        json.dump(obj, f, indent=2, allow_nan=False)
        f.write("\n")


def files():
    return [
        *sorted(HERE.glob("*.py")),
        HERE / "labels.avsc",
        HERE / "markers.c",
        HERE / "split.json",
        HERE / "protocol.md",
        HERE / "model.json",
        HERE / "receipts/probes.json",
        HERE / "receipts/routes.json",
    ]


def manifest():
    root = HERE.parents[1]
    sources = [
        root / SPLIT["additional_reserve"]["generator"],
        root / "bench/data/claims.parquet",
        *sorted((root / "genson-cli/tests/data/claims").glob("x1818_L*.jsonl")),
        HERE.parent / "v2_2/stratified_sample.py",
        *sorted((HERE.parent / "distillate/recorder").glob("*.*")),
    ]
    return {str(f.relative_to(root)): digest(f) for f in files() + sources}


def check_freeze():
    receipt = json.loads((HERE / "freeze.json").read_text())
    check(receipt["hashes"] == manifest(), "freeze mismatch")
    for key, path in [("driver", DRIVER), ("bare", BARE)]:
        check(digest(path) == receipt[key], f"wrong {key} binary")
    return digest(HERE / "freeze.json")


def reserve(data):
    for name, expected in SPLIT["reserve"].items():
        path = data / (name + ".parquet")
        check(digest(path) == expected, f"reserve mismatch {name}")
        for cell, spec in SPLIT["cells"].items():
            yield f"{name}_{cell}", spec, path
    extra = SPLIT["additional_reserve"]
    with TemporaryDirectory() as tmp:
        path = Path(tmp) / "xl.parquet"
        subprocess.run(
            [
                sys.executable,
                HERE.parents[1] / extra["generator"],
                str(extra["rows"]),
                path,
                str(extra["seed"]),
            ],
            check=True,
        )
        yield "xl", SPLIT["cells"]["claims"], path


def predict(data, out):
    from model import project

    freeze = check_freeze()
    out.mkdir(parents=True, exist_ok=True)
    prediction = {}
    for key, spec, path in reserve(data):
        print("predict", key, flush=True)
        trace = distill(spec, path)
        log = out / (key + ".json")
        write(log, trace)
        prediction[key] = dict(source=digest(path), trace=digest(log), **project(trace))
    write(
        out / "predictions.json",
        dict(freeze=freeze, workloads=prediction, pairs=pair_forecasts(prediction)),
    )


def pair_forecasts(prediction):
    from model import decide

    pairs = []
    for name in SPLIT["reserve"]:
        for a, b in SPLIT["pairs"]:
            base, cand = name + "_" + a, name + "_" + b
            for p in map(str, SPLIT["pair_threads"]):
                pairs.append(
                    dict(
                        base=base,
                        candidate=cand,
                        p=p,
                        **decide(prediction[base], prediction[cand], p),
                    )
                )
    return pairs


def measure(data, out):
    freeze = check_freeze()
    pred = json.loads((out / "predictions.json").read_text())
    check(freeze == pred["freeze"], "predictions from wrong model")
    actual = {}
    for key, spec, path in reserve(data):
        forecast = pred["workloads"][key]
        check(
            digest(path) == forecast["source"]
            and digest(out / (key + ".json")) == forecast["trace"],
            "different workload or trace",
        )
        trace = json.loads((out / (key + ".json")).read_text())
        print("measure", key, flush=True)
        actual[key] = {}
        for p in SPLIT["threads"]:
            cost = run(spec, path, p, SPLIT["runs"], binary=BARE)
            # Pipeline hashes traverse arrays. Keep parity runs outside the timing sample.
            bare = run(spec, path, p, parity=True, binary=BARE)
            rec = run(spec, path, p, parity=True)
            check(
                all(bare[k] == cost[k] == trace[k] for k in ("rows", "bytes")),
                "full input mismatch",
            )
            fields = ["rows", "bytes"] + [k for k in ("schema_hash", "arrow_hash") if k in bare]
            check(all(bare[k] == rec[k] for k in fields), "recorder parity failed")
            actual[key][str(p)] = {
                "runs": cost["runs"],
                "bare": {k: bare[k] for k in fields},
                "recorder": {k: rec[k] for k in fields},
            }
    write(out / "actual.json", dict(predictions=digest(out / "predictions.json"), workloads=actual))


def evaluate(out):
    pred = json.loads((out / "predictions.json").read_text())
    obs = json.loads((out / "actual.json").read_text())
    check(obs["predictions"] == digest(out / "predictions.json"), "wrong forecast")
    cells = {}
    for key, forecast in pred["workloads"].items():
        times, iqr = {}, {}
        for p, data in obs["workloads"][key].items():
            walls = [r["wall"] * 1000 for r in data["runs"][SPLIT["warm_skip"] :]]
            times[p] = median(walls)
            qs = quantiles(walls, n=4, method="inclusive")
            iqr[p] = qs[2] - qs[0]
        cells[key] = dict(
            actual=times, iqr=iqr, pred=forecast["ms"], errors=errors(forecast["ms"], times)
        )

    def aggregate(keys):
        return {
            err: summary(cells[k]["errors"][err] for k in keys) for err in cells["xl"]["errors"]
        }

    real = aggregate([k for k in cells if k != "xl"])
    pairs = []
    for row in pred["pairs"]:
        a, b, p = row["base"], row["candidate"], row["p"]
        x = obs["workloads"][a][p]["bare"]
        y = obs["workloads"][b][p]["bare"]
        field = "arrow_hash" if "arrow_hash" in x else "schema_hash"
        parity = bool(int(x[field], 16)) and all(x[k] == y[k] for k in ("rows", "bytes", field))
        delta = 100 * (cells[b]["actual"][p] / cells[a]["actual"][p] - 1)
        pairs.append(
            {
                **row,
                "actual": delta,
                "error_pp": row["pred"] - delta,
                "parity": parity,
                "decision": row["decision"] if parity else "ABSTAIN",
            }
        )
    targets = SPLIT["targets_pct"]
    paired = pair_summary(pairs, SPLIT["noise_pct"])
    accuracy = paired["outside"]["conditional_accuracy"]
    paired["decided_sign_outside_pass"] = (
        accuracy is not None and accuracy * 100 >= targets["decided_sign_outside"]
    )
    return dict(
        workloads=cells,
        real=real,
        by_chunk={
            name: aggregate([k for k in cells if k.startswith(name + "_")])
            for name in SPLIT["reserve"]
        },
        gates={k: real[k]["median"] <= targets[k] for k in real if k in targets},
        pairs=pairs,
        paired=paired,
        historical_v22=historical(HERE.parent / "v2_2/results"),
    )
