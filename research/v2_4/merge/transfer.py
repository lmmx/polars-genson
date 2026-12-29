"""Test the fixed structural ratios on development inputs outside the prices.

No wall sweep. Existing full simulations are reused when available.
"""

import argparse
import json
import sys
from pathlib import Path
from tempfile import TemporaryDirectory

from probes import PRIOR, census, challenges, counter, digest, require, write_rows

sys.path.insert(0, str(PRIOR))
from trace_work import _load_all_rows, materialize, stratified_indices


def observe(path, spec):
    c = census(spec, path)
    ir = counter(path, spec, c, c["route"] == "interned")
    return {"source": digest(path), "spec": spec, "census": c, "Ir": ir}


def fixtures():
    yield from challenges()
    # Same count of distinct rows and expanded states as force_nested. Every
    # anonymous map value is a string, with no per-row record unification.
    yield "force_flat", [{f"v{i:04}_{j:02}": "x" for j in range(41)} for i in range(512)]
    # A zero-property schema still requires an inspection of each input.
    yield "empty", [{}] * 4096
    # Stable outer key vocabulary with varying order and nullable records.
    yield (
        "rotating",
        [
            {
                f"v{(i + j) % 53:02}": {"a": None if (i + j) % 7 == 0 else 3, "b": [i]}
                for j in range(6)
            }
            for i in range(512)
        ],
    )


def trial(directory):
    for name, rows in fixtures():
        print(name, file=sys.stderr, flush=True)
        path = directory / "slice.ndjson"
        spec = ["infer", "v", "labels_forced" if name.startswith("force_") else "default_ndjson"]
        snapshots = []
        for n in [30, 90]:
            chosen = stratified_indices([json.dumps(r, separators=(",", ":")) for r in rows], n)
            write_rows(path, [rows[i] for i in chosen])
            x = observe(path, spec)
            x["indices"] = chosen
            snapshots.append(x)
        if name in ("force_flat", "empty", "rotating"):
            write_rows(path, rows)
            snapshots.append(observe(path, spec))
        yield name, snapshots


def sites(source, directory):
    trace = json.loads((PRIOR / "results/r30_sites.json").read_text())
    full = json.loads((PRIOR / "receipts/full_r30_sites.json").read_text())
    spec = trace["spec"]
    require(digest(source) == trace["sha256"] == full["source"], "r30 source")
    rows = _load_all_rows(str(source), spec[1], 2**63 - 1)
    for sample in trace["samples"]:
        path, meta = materialize(rows, sample["rows"], spec, directory)
        require(meta["indices_sha256"] == sample["indices_sha256"], "wrong archived sample")
        c = census(spec, path)
        require(sample["schema_hash"] == c["schema_hash"], "archived hash mismatch")
        yield {
            "source": digest(path),
            "spec": spec,
            "census": c,
            "Ir": {"merge": sample["counts"]["merge"]["Ir"]},
        }
    c = census(spec, source)
    require(full["schema"] == c["schema_hash"], "archived full hash mismatch")
    yield {
        "source": digest(source),
        "spec": spec,
        "census": c,
        "Ir": {"merge": full["counts"]["merge"]["Ir"]},
    }


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("r30", type=Path)
    parser.add_argument("out", type=Path)
    args = parser.parse_args()
    require(not args.out.exists(), "fresh output required")
    with TemporaryDirectory() as tmp:
        rows = dict(trial(Path(tmp)))
        rows["r30_sites"] = list(sites(args.r30, Path(tmp)))
    with args.out.open("x") as output:
        json.dump(rows, output, sort_keys=True, separators=(",", ":"))
        output.write("\n")
