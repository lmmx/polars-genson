"""An intentionally adversarial absence-of-coverage test, for development only."""

import argparse
import json
from pathlib import Path
from tempfile import TemporaryDirectory

from transfer import fixtures, observe, require, stratified_indices


def cases():
    rows = dict(fixtures())
    # Pad between tokens to keep all byte strata identical, including rare
    # layouts. Hide these layouts from the deterministic samples on purpose.
    n = 512
    anchors = [stratified_indices(["{ }"] * n, count) for count in (30, 90)]
    available = sorted(set(range(n)) - set(anchors[0]) - set(anchors[1]))

    def encode(row):
        s = json.dumps(row, separators=(",", ":"))
        return "{" + " " * (1024 - len(s)) + s[1:]

    for different in (0, 64, 256):
        out = [encode(r) for r in rows["force_flat"]]
        for i in available[:different]:
            out[i] = encode(rows["force_nested"][i])
        require(all(len(s.encode()) == 1024 for s in out), "unequal sizes")
        require(
            anchors == [stratified_indices(out, count) for count in (30, 90)], "different sample"
        )
        if not different:
            yield "low", [out[i] for i in anchors[0]]
            yield "high", [out[i] for i in anchors[1]]
        yield str(different), out


def run():
    result = {}
    with TemporaryDirectory() as tmp:
        path = Path(tmp) / "fixture.ndjson"
        for name, rows in cases():
            path.write_text("\n".join(rows) + "\n")
            result[name] = observe(path, ["infer", "v", "labels_forced"])
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    args = parser.parse_args()
    require(not args.out.exists(), "fresh output required")
    study = run()
    with args.out.open("x") as output:
        json.dump(study, output, sort_keys=True, separators=(",", ":"))
        output.write("\n")
