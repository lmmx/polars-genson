#!/usr/bin/env python3
"""Versioned CFAR interface. Predictions are reusable without Valgrind or the driver."""

import argparse
import json
import subprocess
import sys
from pathlib import Path

import validate
from model import calibrate, project
from trace_work import HERE, check, digest, distill


def audit(directory):
    subprocess.run(
        [sys.executable, HERE.parent / "v2_2/audit_v2_2.py", "--check-only"],
        check=True,
        stdout=subprocess.DEVNULL,
    )
    subprocess.run(
        [
            "git",
            "diff",
            "--exit-code",
            "29822a6",
            "--",
            "research/v2_2",
            "research/distillate",
            "research/projectors",
            "research/lean_interface",
            "research/interface",
            "genson-core",
        ],
        cwd=HERE.parents[1],
        check=True,
    )
    freeze = json.loads((HERE / "freeze.json").read_text())
    check(freeze["hashes"] == validate.manifest(), "freeze mismatch")
    model = calibrate(json.loads((HERE / "receipts/probes.json").read_text()))
    check(model == json.loads((HERE / "model.json").read_text()), "calibration mismatch")
    result = validate.evaluate(directory)
    check(result == json.loads((directory / "report.json").read_text()), "score mismatch")
    prediction = json.loads((directory / "predictions.json").read_text())
    check(prediction["freeze"] == digest(HERE / "freeze.json"), "wrong freeze")
    obs = json.loads((directory / "actual.json").read_text())["workloads"]
    expected = {
        f"{name}_{cell}" for name in validate.SPLIT["reserve"] for cell in validate.SPLIT["cells"]
    } | {"xl"}
    check(set(prediction["workloads"]) == set(obs) == expected, "missing cells")
    for key, forecast in prediction["workloads"].items():
        path = directory / (key + ".json")
        check(forecast["trace"] == digest(path), "trace mismatch")
        trace = json.loads(path.read_text())
        if key != "xl":
            chunk, cell = key.split("_")
            check(trace["sha256"] == validate.SPLIT["reserve"][chunk], "source mismatch")
            check(trace["spec"] == validate.SPLIT["cells"][cell], "cell spec mismatch")
        else:
            check(
                trace["spec"] == validate.SPLIT["cells"]["claims"]
                and trace["rows"] == validate.SPLIT["additional_reserve"]["rows"]
                and trace["sha256"]
                != json.loads((HERE / "receipts/routes.json").read_text())["xl_container"],
                "bad XL provenance",
            )
        if trace["spec"][0] == "pipe":
            check(trace["schema_sha256"] == digest(HERE / "labels.avsc"), "known schema mismatch")
        check(
            trace["driver"] == freeze["driver"] and forecast["source"] == trace["sha256"],
            "provenance mismatch",
        )
        check(all(forecast[k] == v for k, v in project(trace).items()), "project mismatch")
        check(set(obs[key]) == {"1", "2", "4"}, "missing threads")
        for measurement in obs[key].values():
            check(
                all(measurement["bare"][k] == trace[k] for k in ("rows", "bytes")), "size mismatch"
            )
            check(
                len(measurement["runs"]) == validate.SPLIT["runs"]
                and measurement["bare"] == measurement["recorder"],
                "bad measurement",
            )
    check(prediction["pairs"] == validate.pair_forecasts(prediction["workloads"]), "pair mismatch")
    return {
        "integrity": True,
        "cells": len(expected),
        "wall_and_scale": result["real"],
        "gates": result["gates"],
        "decisions": result["paired"],
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="command", required=True)
    d = sub.add_parser("distill")
    d.add_argument("--workload", type=Path, required=True)
    d.add_argument("--out", type=Path, required=True)
    sub.add_parser("project").add_argument("--distillate", type=Path, required=True)
    sub.add_parser("calibrate").add_argument("--probes", type=Path, required=True)
    for cmd in ["predict", "measure", "score", "audit"]:
        arg = sub.add_parser(cmd)
        arg.add_argument("--out", type=Path, default=HERE / "results")
        if cmd in ("predict", "measure"):
            arg.add_argument("--data", type=Path, required=True)
    args = parser.parse_args()
    if args.command == "distill":
        w = json.loads(args.workload.read_text())
        spec = [w["cmd"], w["col"], w["mode"]]
        if w["cmd"] == "pipe":
            spec.append(str(Path(w["avsc"]).resolve()))
        elif w.get("route"):
            spec.append(w["route"])
        trace = distill(spec, Path(w["path"]), w.get("full_limit"))
        return validate.write(args.out, trace)
    if args.command == "project":
        obj = project(json.loads(args.distillate.read_text()))
    elif args.command == "calibrate":
        obj = calibrate(json.loads(args.probes.read_text()))
    elif args.command == "predict":
        return validate.predict(args.data, args.out)
    elif args.command == "measure":
        return validate.measure(args.data, args.out)
    elif args.command == "score":
        return validate.write(args.out / "report.json", validate.evaluate(args.out))
    else:
        obj = audit(args.out)
    print(json.dumps(obj, indent=2, allow_nan=False))


if __name__ == "__main__":
    main()
