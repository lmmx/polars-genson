"""Independent prices from stage service and task spans. No target timings."""

import fcntl
import os
import json
import platform
import random
import subprocess
import sys
from pathlib import Path
from tempfile import TemporaryDirectory

from common import PRIOR, P, REC, check, digest, read, write
from capture import simulate
from inventory import expected, verify, witness
from trace_work import materialize
import polars as pl


def controls(source, tmp):
    pinned = read(PRIOR / "split.json")
    check(digest(source) == pinned["calibration"]["c0"], "bad c0")
    for field, spec in pinned["cells"].items():
        if field not in {"claims", "sites", "labels"}:
            continue
        rows = pl.read_parquet(source, columns=[spec[1]])[spec[1]].to_list()
        for n in {"claims": (25, 87), "sites": (39, 301), "labels": (121,)}[field]:
            sub, _ = materialize(rows, n, spec, tmp)
            yield f"c0-{field}-{n}", spec, sub
    # Independent morphology controls. Vary key-set recurrence at fixed
    # population and width. Task multiplicity and encoding vary separately.
    rng = random.Random(771119)
    plain = ["infer", "item", "default_ndjson"]
    for w, n, keys in [(3, 2000, 3), (3, 2000, 53), (44, 470, 173), (11, 6600, 11)]:
        rows = [
            json.dumps(
                {f"dev{k}": rng.randrange(5000) for k in rng.sample(range(keys), w)}
            )
            for _ in range(n)
        ]
        path = tmp / "plain.parquet"
        pl.DataFrame({"item": rows}).write_parquet(path)
        yield f"vector-{w}-{keys}", plain, path
        if keys == w:
            yield f"tree-{w}", [*plain, "sequential"], path
    for w, n, variants in [(4, 1600, 23), (15, 780, 776), (6, 5800, 1700)]:
        rows = []
        for i in range(n):
            k = rng.randrange(variants)
            rows.append(
                json.dumps(
                    {
                        f"probe{j + k}": f"price/{i}/{rng.getrandbits(40):010x}"
                        for j in range(w)
                    }
                )
            )
        path = tmp / "labels.parquet"
        df = pl.DataFrame({"labels": rows})
        df.write_parquet(path)
        for tag, spec in [
            ("force", ["infer", "labels", "labels_forced"]),
            ("cold", pinned["cells"]["cold"]),
            ("reuse", pinned["cells"]["known"]),
        ]:
            yield f"{tag}-{w}", spec, path
        if w == 6:
            for variant, opts in [
                ("blocks", {"row_group_size": 160}),
                ("uncompressed", {"compression": "uncompressed"}),
            ]:
                df.write_parquet(path, **opts)
                yield variant, pinned["cells"]["known"], path
    # Active extraction and a real cold consumer. This control is outside
    # the scope of the labels-only physical read projector.
    spec = ["cold_pipe", "claims", "claims_cold_pipe"]
    rows = pl.read_parquet(source, columns=["claims"])["claims"].to_list()
    sub, _ = materialize(rows, 27, spec, tmp)
    yield "active-extraction", spec, sub


def observe(name, spec, path):
    sim = simulate(spec, path)
    schedules = {p: [] for p in P}
    top = {}
    for p in P:
        for _ in range(5):
            plan, obs = witness(spec, path, int(p), runs=6, calibration=True)
            check(plan == top.setdefault(p, plan), "unstable task counts")
            schedules[p].append(
                dict(stages=obs["stages"], glue=obs["glue"], window=obs["window"])
            )
    inv = expected(spec, sim["rows"])[2]
    route = verify(spec, dict(**sim, sched=top, inventory=inv), calibration=True)
    return dict(
        name=name,
        spec=spec,
        route=route,
        **sim,
        schedules=schedules,
        inventory=inv,
        sched=top,
        sha256=digest(path),
    )


def main(source, dest):
    dest.mkdir(exist_ok=True, parents=True)
    with TemporaryDirectory() as tmp:
        for name, spec, path in controls(source, Path(tmp)):
            print(name, flush=True)
            out = dest / f"{name}.json"
            if not out.exists():
                with Path(os.environ.get("CFAR_LOCK", "/tmp/cfar24.lock")).open(
                    "a"
                ) as lock:
                    fcntl.flock(lock, fcntl.LOCK_EX)
                    rec = observe(name, spec, path)
                write(out, dict(**rec, driver=digest(REC)), compact=True)
            check(
                read(out)["sha256"] == digest(path)
                and read(out)["driver"] == digest(REC),
                "stale probe",
            )
    write(
        dest / "host.json",
        dict(
            c0=digest(source),
            driver=digest(REC),
            cpu=next(
                s.split(": ")[1]
                for s in Path("/proc/cpuinfo").read_text().splitlines()
                if s.startswith("model name")
            ),
            system=platform.platform(),
            rustc=subprocess.check_output(["rustc", "-V"], text=True).strip(),
            valgrind=subprocess.check_output(
                ["valgrind", "--version"], text=True
            ).strip(),
            polars=pl.__version__,
            quota=Path("/sys/fs/cgroup/cpu.max").read_text().strip(),
        ),
    )


if __name__ == "__main__":
    main(Path(sys.argv[1]), Path(sys.argv[2]))
