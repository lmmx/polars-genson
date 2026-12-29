"""Reproduce forced-coverage escalation without changing the first measurements."""

import argparse
import json
import sys
from pathlib import Path
from tempfile import TemporaryDirectory

from stress import cases, observe, require, stratified_indices

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
from merge.growth import coverage


def escalate(original):
    profiles = {}
    with TemporaryDirectory() as tmp:
        for name, rows in cases():
            if not name.isdigit():
                continue
            path = Path(tmp) / "fixture.ndjson"
            full = original[name]["census"]
            anchor = original["high"]["census"]
            profiles[name] = []
            while coverage(full, anchor):
                require(anchor["rows"] < len(rows), "missing coverage at full")
                n = min(len(rows), 2 * anchor["rows"])
                selected = stratified_indices(rows, n)
                path.write_text("".join(rows[i] + "\n" for i in selected))
                state = observe(path, ["infer", "v", "labels_forced"])
                profiles[name].append(state)
                anchor = state["census"]
    return profiles


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("original", type=Path)
    parser.add_argument("out", type=Path)
    args = parser.parse_args()
    require(not args.out.exists(), "fresh output required")
    result = escalate(json.loads(args.original.read_text()))
    with args.out.open("x") as output:
        json.dump(result, output, sort_keys=True, separators=(",", ":"))
        output.write("\n")
