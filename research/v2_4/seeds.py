"""Isolate preseeded states from the variable arena unit, at forced parallel dispatch."""

from pathlib import Path
from tempfile import TemporaryDirectory
from common import HERE, REC, check, digest, write
from capture import simulate
from merge.census import census


def measure():
    result = {}
    with TemporaryDirectory() as d:
        path = Path(d) / "small.ndjson"
        for row in ("{}", '{"dev":"v"}'):
            series = []
            for n in (1, 2, 3, 4, 8, 16, 32):
                path.write_text((row + "\n") * n)
                spec = ["infer", "item", "default_ndjson", "parallel"]
                c = census(spec, path)
                ir = simulate(spec, path)
                check(
                    c["schema_hash"] == ir["schema_hash"] and c["route"] == "interned",
                    "seed route",
                )
                series.append(dict(n=n, blocks=c["blocks"], counts=ir["counts"]))
            result[row] = series
    return dict(driver=digest(REC), series=result)


if __name__ == "__main__":
    write(HERE / "receipts/seeds.json", measure())
