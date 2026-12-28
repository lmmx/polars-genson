"""Independent service probes. Only the pinned c0 and generated inputs are admissible."""

import json
import platform
import subprocess
import sys
from pathlib import Path
from tempfile import TemporaryDirectory

from trace_work import (
    DRIVER,
    HERE,
    THREADS,
    _load_all_rows,
    capture,
    check,
    digest,
    materialize,
    profile,
    verify_route,
)


def observe(spec, path, info):
    obj, counts, visits = profile(spec, path)
    raw = {}
    for p in THREADS:
        captures = [capture(spec, path, p, runs=5) for _ in range(5)]
        check(
            all(x.get("schema_hash") == obj.get("schema_hash") for x, _ in captures), "probe parity"
        )
        raw[str(p)] = [s for _, s in captures]
    verify_route(spec, obj["rows"], counts, visits, {k: v[0] for k, v in raw.items()})
    return dict(spec=spec, sample=info, counts=counts, schedules=raw)


def probes(source):
    split = json.loads((HERE / "split.json").read_text())
    check(digest(source) == split["calibration"]["c0"], "calibration requires pinned c0")
    records = []
    with TemporaryDirectory() as tmp:
        directory = Path(tmp)
        for name, spec in split["cells"].items():
            print("probe", name, file=sys.stderr, flush=True)
            rows = _load_all_rows(str(source), spec[1], 10000)
            n = min(
                1024, max(32, round(1_000_000 * len(rows) / sum(len(r.encode()) for r in rows)))
            )
            path, info = materialize(rows, n, spec, directory)
            records.append(observe(spec, path, info))
        # A synthetic streaming control and an order-sensitive wide schema.
        for width, n in [(3, 4096), (96, 384)]:
            rows = [json.dumps({f"k{(i + j) % 257}": i for j in range(width)}) for i in range(n)]
            spec = ["infer", "row", "default_ndjson"]
            path, info = materialize(rows, n, spec, directory)
            records.append(observe(spec, path, info))
        tiny = directory / "tiny.ndjson"
        tiny.write_text('{"x":1}\n')
        dispatch = {}
        for p in THREADS:
            runs = [capture(spec, tiny, p, runs=9) for _ in range(21)]
            # Only the outside-window residual, on a one-row control.
            dispatch[str(p)] = [
                round(obj["runs"][-1]["wall"] * 1e9) - s["window"] for obj, s in runs
            ]
    return dict(
        c0=digest(source),
        driver=digest(DRIVER),
        system=platform.platform(),
        cpu=next(
            line
            for line in Path("/proc/cpuinfo").read_text().splitlines()
            if line.startswith("model name")
        ),
        valgrind=subprocess.check_output(["valgrind", "--version"], text=True).strip(),
        rustc=subprocess.check_output(["rustc", "-V"], text=True).strip(),
        dispatch_ns=dispatch,
        records=records,
    )


def extra_controls(source):
    """Exercise real page-level dispatch and nonempty invariant extraction."""
    split = json.loads((HERE / "split.json").read_text())
    check(digest(source) == split["calibration"]["c0"], "wrong control source")
    with TemporaryDirectory() as tmp:
        spec = ["cold_pipe", "claims", "claims_cold_pipe"]
        rows = _load_all_rows(str(source), "claims", 10000)
        path, info = materialize(rows, 32, spec, Path(tmp))
        claims = observe(spec, path, info)
    labels = _load_all_rows(str(source), "labels", 10000)
    info = dict(
        rows=len(labels),
        bytes=sum(len(r.encode()) for r in labels),
        sha256=digest(source),
        skew=0.0,
    )
    return [claims, observe(split["cells"]["known"], source, info)]


if __name__ == "__main__":
    source = Path(sys.argv[1])
    raw = probes(source)
    raw["records"].extend(extra_controls(source))
    print(json.dumps(raw, indent=2))
