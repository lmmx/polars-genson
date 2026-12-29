"""Create a timing-free inventory with sparse simulations and a structural census."""

from pathlib import Path
from tempfile import TemporaryDirectory
import os
import subprocess
import json
import math
import polars as pl

from common import PRIOR, P, REC, VERSION, check, digest, run
from inventory import expected, witness, verify
from trace_work import materialize, partitions, slices


def simulate(spec, path, read_only=False, binary=REC):
    """Conserve all Ir in nonoverlapping Callgrind parts. Discard all timings."""
    with TemporaryDirectory() as tmp:
        raw, log = Path(tmp) / "parts", Path(tmp) / "log"
        prefix = [
            "valgrind",
            "--tool=callgrind",
            "--combine-dumps=yes",
            "--collect-atstart=no",
            f"--callgrind-out-file={raw}",
            f"--log-file={log}",
        ]
        if read_only:
            # The command's limit is after read_string_column_arrays. This
            # decodes only one record, but reads the unmodified entire column.
            args = [
                *prefix,
                binary,
                "pipe",
                path,
                spec[1],
                "map_labels_pipe",
                PRIOR / "labels.avsc",
                "--limit",
                "1",
                "--runs",
                "1",
            ]
            env = dict(os.environ, RAYON_NUM_THREADS="1", MIMALLOC_PURGE_DELAY="-1")
            obj = json.loads(subprocess.check_output(args, env=env))
            check(obj["rows"] == 1 and obj["threads"] == 1, "physical read protocol")
        else:
            obj = run(spec, path, prefix=prefix, binary=binary)
        counts, visits = partitions(raw.read_text(errors="replace"))
        (total,) = [
            int(line.split("Collected :")[1])
            for line in log.read_text().splitlines()
            if "Collected :" in line
        ]
        check(sum(v["Ir"] for v in counts.values()) == total, "Ir mismatch")
        if read_only:
            check(visits["parquet_read"] == 1, "physical read coverage")
            return counts["parquet_read"]["Ir"]
        return dict(
            counts=counts,
            visits=visits,
            total_ir=total,
            order=[s for s in counts if s != "glue"],
            schema_hash=obj.get("schema_hash"),
            rows=obj["rows"],
            bytes=obj["bytes"],
        )


def observe(spec, path, info, counters):
    from merge.census import census

    evidence = census(spec, path)
    record = dict(
        **info,
        inventory=expected(spec, info["rows"])[2],
        census=evidence,
        schema_hash=evidence.get("schema_hash"),
        sched={p: witness(spec, path, int(p)) for p in P},
    )
    if counters:
        sim = simulate(spec, path)
        check(
            all(sim[k] == record[k] for k in ("schema_hash", "rows", "bytes")),
            "simulation identity",
        )
        record.update(sim)
    verify(spec, record, counters)
    return record


def distill(spec, path):
    from ownership import layout
    from merge.growth import coverage

    path = Path(path)
    expected(spec, 1)
    if spec[0] == "infer":
        if path.suffix == ".parquet":
            rows = (
                pl.read_parquet(path, columns=[spec[1]])[spec[1]].drop_nulls().to_list()
            )
        elif path.name.endswith(".array.json"):
            rows = [path.read_bytes().decode()]
        else:
            # Match BufRead::lines: remove CRLF, retain significant byte lengths.
            rows = [
                s.removesuffix("\r")
                for s in path.read_bytes().decode().split("\n")
                if s.strip()
            ]
    else:
        column = pl.read_parquet(path, columns=[spec[1]])[spec[1]]
        check(not column.null_count(), "null pipeline row")
        rows = column.to_list()
    n = len(rows)
    lens = [len(row.encode()) for row in rows]
    sizes = slices(rows, spec)
    chunks = {}
    for p in P:
        step = math.ceil(n / (4 * int(p)))
        chunks[p] = [sum(lens[i : i + step]) for i in range(0, n, step)]
    samples = []
    with TemporaryDirectory() as tmp:
        for m in sizes:
            if samples:
                if samples[-1]["rows"] == n:
                    break
                m = min(n, max(m, 2 * samples[-1]["rows"]))
            sub, info = materialize(rows, m, spec, Path(tmp))
            samples.append(observe(spec, sub, info, True))
    full = observe(
        spec, path, dict(rows=n, bytes=sum(lens), sha256=digest(path)), False
    )
    escalations = []
    while missing := coverage(full["census"], samples[-1]["census"]):
        current = samples[-1]["rows"]
        check(current < n, "full coverage impossible")
        with TemporaryDirectory() as tmp:
            sub, info = materialize(rows, min(n, 2 * current), spec, Path(tmp))
            escalations.append(dict(rows=current, reasons=missing))
            samples.append(observe(spec, sub, info, True))
    if spec[0] != "infer":
        check(
            spec[1:3] in (["labels", "map_labels"], ["labels", "map_labels_pipe"]),
            "physical read probe supports labels only",
        )
        full["read_ir"] = simulate(spec, path, read_only=True)
    return dict(
        **full,
        version=VERSION,
        spec=spec,
        driver=digest(REC),
        samples=samples,
        escalations=escalations,
        chunks=chunks,
        arenas=layout(spec, path, full["census"]),
        schema_sha256=digest(PRIOR / spec[3]) if spec[0] == "pipe" else None,
    )
