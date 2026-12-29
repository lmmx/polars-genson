"""Negative row membership across the old reserves, A, and all B controls."""

import json
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory
import polars as pl

from shared import BASE, HERE, check, digest, read, write
from corpus_b import sha, canonical
from probes import row_cases
from reader_probe import readers
import vocabulary
from arena import contrast
from corpus import cases as cases_a
from disjoint import inventory
from experiment import sources, ROOT, MANIFEST
from schedule.compare import synthetic
from schedule.teardown import controls as retire
import create_and_freeze_split as old

PROVENANCE = HERE / "exclusion.json"


def exclusions(repo, opened):
    forbidden, receipt = inventory(repo)
    check(receipt == read(BASE / "receipts/exclusion.json"), "prior inventory")
    evidence = {
        "prior": digest(BASE / "receipts/exclusion.json"),
        "A": digest(MANIFEST),
    }
    groups = {}

    def add(name, rows, logical=False):
        ids = set()
        n = 0
        for row in rows:
            n += 1
            ids.add(sha(row))
            if logical:
                ids.add(canonical(row))
        forbidden.update(ids)
        groups[name] = {"n": n, "hashes": len(ids), "sha256": sha("".join(sorted(ids)))}

    for f in sorted(vars(old)):
        if f.startswith("gen_v22_"):
            add(f, getattr(old, f)())
    with TemporaryDirectory() as d:
        for seed in (2201, 23091):
            p = Path(d) / "xl.ndjson"
            subprocess.run(
                [sys.executable, ROOT / "bench/claims_rows.py", "120", p, str(seed)],
                check=True,
            )
            with p.open() as stream:
                add(f"xl-{seed}", (line.rstrip("\n") for line in stream))
    files = sources(opened)
    seen = set()
    for name, src, variant, spec in cases_a():
        if src not in seen:
            add(
                "A." + src,
                pl.read_parquet(opened / files[name]["file"])[spec[1]].to_list(),
                True,
            )
            seen.add(src)

    # Some older controls are scripts with unqualified local imports.
    script = """
import json
import probes, stretch_probe, transfer, stress
for fn in (probes.controls,transfer.fixtures,stretch_probe.inputs):
    for _,rows in fn():
        for row in rows:
            print(json.dumps(row,separators=(",",":")))
for _,rows in stress.cases():
    print("\\n".join(rows))
"""
    rows = subprocess.check_output(
        [sys.executable, "-c", script], cwd=BASE / "merge", text=True
    ).splitlines()
    add("peer.merge", rows)
    add("peer.schedule", synthetic(True) + sum((retire(w) for w in (1, 4, 8)), []))
    add(
        "arena",
        [
            s
            for w, n in ((1, False), (9, False), (4, True), (11, True))
            for s in contrast(128, w, n)["grouped"]
        ]
        + ["{}", '{"dev":"v"}'],
    )
    for w, k, rows in vocabulary.inputs():
        add("vocab-" + w + "-" + k, rows, True)
    for name, rows in row_cases():
        add(name, rows, True)
    for name, rows, _ in readers():
        if name.endswith("-flat"):
            add(name, rows, True)
    return forbidden, dict(
        evidence,
        groups=groups,
        distinct_hashes=len(forbidden),
        membership=sha("".join(sorted(forbidden))),
    )


if __name__ == "__main__":
    _, receipt = exclusions(*map(Path, sys.argv[1:]))
    write(PROVENANCE, receipt)
