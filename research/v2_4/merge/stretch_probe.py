"""Measure property callbacks on independent synthetic development controls."""

import argparse
import json
import subprocess
from pathlib import Path
from tempfile import TemporaryDirectory

from probes import DRIVER, census, digest, env, require, write_rows
from stretch import summary

SERVICE = DRIVER.with_name("merge_stretch")


def inputs():
    def flat(n, k, spike=0):
        return [
            {f"r{i:05}": {f"c{i:05}_{j}": i for j in range(spike if i == 0 and spike else k)}}
            for i in range(n)
        ]

    yield "compact", flat(72, 3)
    yield "broad", flat(769, 24)
    yield "concentrated", flat(512, 4, 3072)
    yield (
        "nested",
        [
            {f"p{i % 24:03}": {f"s{i:04}": {f"u{i:04}_{j}": [i] for j in range(8)}}}
            for i in range(24 * 37)
        ],
    )
    yield (
        "repeat",
        [
            {f"r{i:05}": False, **{f"k{j}": {f"branch{j}": 1} for j in range(20)}}
            for i in range(1536)
        ],
    )
    yield (
        "hierarchy",
        [
            {
                f"k{(i * 7 + j) % 193}": [
                    {
                        "obj": {f"value{(i // 77 + j) % 9}": i},
                        "ref": [{f"k{(i // 31 + 11 * j) % 21}": "w"}],
                        "meta": {"a": i, "b": False},
                    }
                ]
                for j in range(4)
            }
            for i in range(768)
        ],
    )


def probe(rotation):
    records = {}
    with TemporaryDirectory() as tmp:
        path = Path(tmp) / "fixture.ndjson"
        configs = list(inputs())
        for name, rows in configs[rotation * 2 :] + configs[: rotation * 2]:
            write_rows(path, rows)
            c = census(["infer", "v", "default_ndjson"], path)
            records[name] = {"source": digest(path), "census": c, "sweeps": {}}
            order = (1, 2, 4)
            for p in order[rotation:] + order[:rotation]:
                obs = json.loads(
                    subprocess.check_output(
                        [SERVICE, path, "v", "default_ndjson", "16"], env=env(p)
                    )
                )
                records[name]["sweeps"][str(p)] = obs
                print(name, p, summary(c, obs, p), flush=True)
    return {"service": digest(SERVICE), "records": records}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--rotation", type=int, default=0, choices=(0, 1, 2))
    args = parser.parse_args()
    require(not args.out.exists(), "fresh output required")
    study = probe(args.rotation)
    with args.out.open("x") as output:
        json.dump(study, output, sort_keys=True, separators=(",", ":"))
        output.write("\n")
