"""Matched single-column probes. Hold JSON constant while changing physical layout."""

from pathlib import Path
from tempfile import TemporaryDirectory
import json
import random
import polars as pl
from shared import check, digest, read, write
from probes import PRICES, KNOWN, simulate, profiles
from physical import layout


def labels(n, w, seed):
    r = random.Random(seed)
    for i in range(n):
        yield json.dumps(
            {
                f"xreader_{k:03}": f"{r.getrandbits(64):016x}/m{i:06}"
                for k in r.sample(range(4 * w), w)
            },
            separators=(",", ":"),
        )


def readers():
    # At fixed payload change file codec, row groups and page cuts. One separate
    # width & population checks transfer after the estimator is specified.
    for series, n, w, seed in (
        ("small", 2048, 5, 21062),
        ("bulk", 8192, 5, 21063),
        ("wide", 4096, 17, 21064),
        ("check", 5120, 7, 21065),
    ):
        rows = list(labels(n, w, seed))
        for name, parts, raw, page in [
            ("flat", 1, False, None),
            ("plain", 1, True, None),
            ("four", 4, False, None),
            ("many", 32, False, None),
            ("dense", 128, False, None),
            ("plainmany", 32, True, None),
            ("pages", 1, False, 65536),
        ]:
            yield (
                f"reader-{series}-{name}",
                rows,
                dict(
                    compression="uncompressed" if raw else "zstd",
                    row_group_size=n // parts,
                    data_page_size=page,
                ),
            )


def collect():
    PRICES.mkdir(exist_ok=True)
    with TemporaryDirectory() as d:
        for name, rows, opts in readers():
            print(name, flush=True)
            path = Path(d) / "reader.parquet"
            pl.DataFrame({"labels": rows}).write_parquet(path, **opts)
            out = PRICES / (name + ".json")
            if out.exists():
                check(read(out)["sha256"] == digest(path), "stale layout")
                continue
            rec = profiles(KNOWN, path, simulate(KNOWN, path))
            inventory = layout(path, [len(x.encode()) for x in rows], rec["sched"])
            write(out, dict(**rec, physical=inventory), compact=True)


if __name__ == "__main__":
    collect()
