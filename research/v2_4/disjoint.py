"""Commit a negative membership witness, without publishing source rows."""

from hashlib import sha256
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory

import polars as pl

from common import check, digest, write
from controls import controls

PIN = "e8c97e1d2b5f66c296e1b880deb66d31b4aeb006"


def inventory(repo):
    sums = subprocess.check_output(
        ["git", "-C", repo, "show", PIN + ":SHA256SUMS"], text=True
    )
    forbidden = set()
    files = {}

    def add(name, path, fields):
        total = 0
        for field in fields:
            series = pl.read_parquet(path, columns=[field])[field]
            for s in series.drop_nulls():
                forbidden.add(sha256(s.encode()).hexdigest())
                total += 1
        files[name] = dict(strings=total, file=digest(path))

    for line in sums.splitlines():
        checksum, name = line.split()
        path = repo / name
        check(digest(path) == checksum, "old data mismatch")
        add(name, path, pl.read_parquet_schema(path).names())
    with TemporaryDirectory() as tmp:
        for name, spec, path in controls(repo / "c0.parquet", Path(tmp)):
            add(name, path, [spec[1]])
    return forbidden, dict(
        files=files,
        distinct=len(forbidden),
        membership_sha256=sha256("".join(sorted(forbidden)).encode()).hexdigest(),
    )


if __name__ == "__main__":
    _, report = inventory(Path(sys.argv[1]))
    write(Path(sys.argv[2]), report)
