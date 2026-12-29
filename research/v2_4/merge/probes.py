"""Independent primitive work contrasts and matched-route development ladders.

Use fresh output files. The service build counts Ir and measures service
times on separate runs. Neither build is a wall driver for scoring.
"""

import argparse
import hashlib
import itertools
import json
import os
import subprocess
import sys
from pathlib import Path
from tempfile import TemporaryDirectory

from census import DRIVER, HERE, census, require

PRIOR = HERE.parents[1] / "v2_3"
SERVICE = DRIVER.with_name("merge_service")
DISTILL = Path(os.environ.get("CFAR_DRIVER", DRIVER.with_name("distill_driver")))
THREADS = (1, 2, 4)


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def env(p):
    settings = dict(os.environ, RAYON_NUM_THREADS=str(p), MIMALLOC_PURGE_DELAY="-1")
    settings.pop("GENSON_PARALLEL", None)
    return settings


def run(spec, path, service=True, prefix=()):
    _, col, mode = spec
    args = [SERVICE, path, col, mode, "1" if prefix else "13"]
    if not service:
        args = [DISTILL, "infer", path, col, mode, "--runs", "1"]
    return json.loads(subprocess.check_output([*prefix, *args], env=env(1)))


def counter(path, spec, c, service):
    with TemporaryDirectory() as tmp:
        raw, log = Path(tmp) / "counts", Path(tmp) / "log"
        witness = run(
            spec,
            path,
            service,
            [
                "valgrind",
                "--tool=callgrind",
                "--combine-dumps=yes",
                "--collect-atstart=no",
                f"--callgrind-out-file={raw}",
                f"--log-file={log}",
            ],
        )
        require(witness["schema_hash"] == c["schema_hash"], "different schema under Callgrind")
        names, costs = [], []
        for part in raw.read_text(errors="replace").split("\npart: ")[1:]:
            fields = dict(
                line.split(": ", 1)
                for line in part.splitlines()
                if line.startswith(("desc: Trigger:", "totals:", "events:"))
            )
            require(fields["events"] == "Ir", "count-only probe expected")
            names.append(fields["desc"].removeprefix("Trigger: Client Request: cfar."))
            costs.append(int(fields["totals"]))
        total = int(next(s for s in log.read_text().splitlines() if "Collected :" in s).split()[-1])
        require(
            sum(costs) == total and names[-2:] == ["end", "Trigger: Program termination"],
            "unaccounted work",
        )
        if not service:
            require(names.count("merge") == 1, "missing forced merge")
            return {"merge": costs[names.index("merge")]}
        require(names[:-2] == ["serial", "property"] * len(c["property_groups"]), "property cuts")
        return {
            "serial": sum(costs[:-2:2]) + costs[-2],
            "property": sum(costs[1:-2:2]),
            "merge": sum(costs[:-1]),
            "tail": costs[-1],
        }


def capture(spec, path, verify_threads=False):
    c = census(spec, path)
    service = c["route"] == "interned"
    observations = {"source": digest(path), "spec": spec, "census": c}
    if service:
        native = run(spec, path)
        require(native["schema_hash"] == c["schema_hash"], "service schema mismatch")
        require(
            all(n == len(c["property_groups"]) for _, _, n in native["measurements"]),
            "service cuts",
        )
        observations["native_ns"] = [r[:2] for r in native["measurements"]]
    observations["Ir"] = counter(path, spec, c, service)
    if verify_threads:
        by_thread = {}
        for p in THREADS:
            other = census(spec, path, p=p) if p != 1 else c
            fields = [
                "accumulator",
                "admitted",
                "processed",
                "schema_hash",
                "growth",
                "parallel",
                "property_groups",
                "force_groups",
                "expanded",
                "rewrite",
                "write_schema",
            ]
            require(all(c[k] == other[k] for k in fields), "thread-dependent structure")
            require(
                all(c["merge"][k] == v for k, v in other["merge"].items() if k != "row_tasks"),
                "different merged states",
            )
            by_thread[str(p)] = {
                "row_tasks": other["merge"]["row_tasks"],
                "property_tasks": other["merge"]["property_tasks"],
                "blocks": other["blocks"],
                "schema_hash": other["schema_hash"],
            }
        observations["threads"] = by_thread
    return observations


def permuted(n, width, require_all=False, independent=False):
    # Reverse index order to ensure the first positional field varies. Every
    # root is distinct by insertion order, with exactly the same vocabulary.
    orders = itertools.islice(itertools.permutations(range(width)), n)
    rows = [
        {f"p{j:03}": {f"u{j:03}": 0} if independent else 0 for j in order[::-1]} for order in orders
    ]
    return [rows[0] if require_all else {}, *rows]


def direct(n, width, wrap):
    return [
        {f"r{i:04}": {f"u{i:04}_{j:03}": {"a": 0} if wrap else 0 for j in range(width)}}
        for i in range(n)
    ]


def controls():
    for n in [256, 2048]:
        yield f"repeat_{n}", [{}] * n
        yield f"alias_{n}", [{f"k{i:04}": 0} for i in range(n)]
        for width in [8, 48]:
            yield f"perm_{width}_{n}", permuted(n, width)
        yield f"intersect_{n}", permuted(n, 48, require_all=True)
        yield f"skip_{n}", permuted(n, 48, independent=True)
        yield f"force_repeat_{n}", [{"u0000": "s"}] * n
    for width in [1, 12]:
        yield f"leaf_{width}", direct(512, width, False)
        yield f"object_{width}", direct(512, width, True)
        yield f"force_{width}", [{f"u{i:04}_{j:02}": "s" for j in range(width)} for i in range(512)]


def challenges():
    # Identical row/byte/depth histograms. One knob controls distinct roots,
    # another controls repeated subtrees and their order below the root.
    def generate(d, period=1, offset=False, width=8):
        return [
            {
                f"r{i % d:04}": 0,
                **{
                    f"p{j:04}": {f"u{(i + offset * j) % period:04}": [{"x": 0, "y": False}]}
                    for j in range(width)
                },
            }
            for i in range(512)
        ]

    for d in [1, 8, 64, 512]:
        yield f"roots_{d}", generate(d)
    for period in [16, 512]:
        for offset in [False, True]:
            yield f"children_{period}_{int(offset)}", generate(512, period, offset)
    yield "force_nested", generate(512, 16, True)


def write_rows(path, objects):
    path.write_text("".join(json.dumps(o, separators=(",", ":")) + "\n" for o in objects))


def synthetic(source):
    with TemporaryDirectory() as tmp:
        path = Path(tmp) / "fixture.ndjson"
        for name, rows in source():
            print(name, file=sys.stderr, flush=True)
            write_rows(path, rows)
            mode = "labels_forced" if name.startswith("force_") else "default_ndjson"
            yield name, capture(["infer", "v", mode], path, verify_threads=source == challenges)


def real(pinned):
    sys.path.insert(0, str(PRIOR))
    from trace_work import _load_all_rows, materialize

    split = json.loads((PRIOR / "split.json").read_text())
    require(digest(pinned) == split["reserve"]["r30"], "expected opened r30")
    spec = split["cells"]["claims"]
    archive = json.loads((PRIOR / "results/r30_claims.json").read_text())
    full = json.loads((PRIOR / "receipts/full_r30_claims.json").read_text())
    rows = _load_all_rows(str(pinned), spec[1], 2**63 - 1)
    with TemporaryDirectory() as tmp:
        for n in [30, 90, 180, 360, 720, 1440, len(rows)]:
            print(f"r30_{n}", file=sys.stderr, flush=True)
            path = pinned
            if n != len(rows):
                path, info = materialize(rows, n, spec, Path(tmp))
                require(info["rows"] == n, "unexpected slice resizing")
            x = capture(spec, path, verify_threads=True)
            if n != len(rows):
                x["indices_sha256"] = info["indices_sha256"]
            if n in (30, 90):
                reference = next(s for s in archive["samples"] if s["rows"] == n)
                require(
                    reference["indices_sha256"] == x["indices_sha256"]
                    and reference["schema_hash"] == x["census"]["schema_hash"],
                    "archived slice mismatch",
                )
            if n == len(rows):
                require(full["schema"] == x["census"]["schema_hash"], "archived full mismatch")
            yield str(n), x


def collect(study, source):
    if study == "r30":
        rows = dict(real(source))
    else:
        rows = dict(synthetic({"primitives": controls, "matched": challenges}[study]))
    return {
        "study": study,
        "machine": next(
            s for s in Path("/proc/cpuinfo").read_text().splitlines() if s.startswith("model name")
        ),
        "valgrind": subprocess.check_output(["valgrind", "--version"], text=True).strip(),
        "rustc": subprocess.check_output(["rustc", "-V"], text=True).strip(),
        "service": digest(SERVICE),
        "distill": digest(DISTILL),
        "records": rows,
    }


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("study", choices=("r30", "primitives", "matched"))
    parser.add_argument("out", type=Path)
    parser.add_argument("--source", type=Path)
    args = parser.parse_args()
    require(not args.out.exists(), "fresh output required")
    result = collect(args.study, args.source)
    with args.out.open("x") as output:
        json.dump(result, output, sort_keys=True, separators=(",", ":"))
        output.write("\n")
