"""Derive prices from primitive captures. The opened development anchor is excluded."""

import argparse
import gzip
import json
from pathlib import Path
from statistics import median

if __package__:
    from . import calibrate, wake
    from .account import inventory, require
else:
    import calibrate
    import wake
    from account import inventory, require


def read(path):
    with gzip.open(path) if path.suffix == ".gz" else path.open() as src:
        return json.load(src)


def remote_price(controls, p):
    if p == 1:
        return 0.0
    paired = {}
    for sample in controls:
        if sample["p"] != p:
            continue
        require(sample["case"] in ("width1", "width4", "width8"), "unknown control")
        key = (sample["case"], sample["round"])
        pair = paired.setdefault(key, {})
        require(sample["local"] not in pair, "duplicate retirement control")
        pair[sample["local"]] = inventory(sample, 160, 100, 159)
    require(len(paired) == 21, "missing retirement controls")
    rates = []
    for pair in paired.values():
        remote, local = pair[False], pair[True]
        require(
            remote["remote"] > 0 and local["remote"] == 0, "missing ownership contrast"
        )
        rates.append((remote["retire"] - local["retire"]) / remote["remote"])
    return median(rates)


def compute(directory):
    baseline = calibrate.calibrate(read(directory / "scheduler.json"))
    waves = wake.prices(read(directory / "activation.json.gz"))
    controls = [
        sample
        for sample in read(directory / "retire.json.gz")["samples"]
        if sample["case"] in ("width1", "width4", "width8")
    ]
    return {
        **baseline,
        "version": "2.4.1-schedule",
        "activation": waves,
        "remote_drop_ns": {
            str(p): remote_price(controls, p) for p in calibrate.THREADS
        },
    }


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("measurements", type=Path)
    parser.add_argument("destination", type=Path)
    args = parser.parse_args()
    calibrate.dump(args.destination, compute(args.measurements))
