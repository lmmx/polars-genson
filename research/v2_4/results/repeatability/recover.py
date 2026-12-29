"""Optional recovery of only previously published, already measured D files."""

import argparse
import sys
from pathlib import Path

from design import HOLD, SIZE, D, check, digest, inventory

sys.path.insert(0, str(D.parent))
from population_d import SPLIT, encode, generate, pl, public, sha


def recover(vega, output):
    output.mkdir(parents=True, exist_ok=False)
    files = inventory()
    for name in SIZE + HOLD:
        f = files[name]
        if name in SPLIT["blobs"]:
            records = public({"vega": vega}, name)
        else:
            records = generate(name, SPLIT["generated"][name])
        rows = [encode(row, i, "plain") for i, row in enumerate(records)]
        check(sha("\n".join(rows)) == f["ordered"], "logical copy")
        path = output / f["file"]
        pl.DataFrame({"item": rows}).write_parquet(path)
        check(digest(path) == f["sha256"], "different Parquet bytes")
        print(f["file"], f["sha256"])


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("vega", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    recover(args.vega, args.output)
