"""Content and sorted logical-object exclusion set up to the D lock."""

import sys
from pathlib import Path

import polars as pl

from context_d import HERE, check, digest, read, write

# isort: split
import experiment_c as c
import sources_c
import transfer_test
from corpus_b import canonical, sha

RECEIPT = HERE / "excluded.json"


def excluded(old, a, b, opened_c):
    seen, proof = sources_c.exclusions(old, a, b)
    check(proof == read(sources_c.EXCLUSIONS), "prior membership")
    for r in c.sources(opened_c).values():
        rows = pl.read_parquet(opened_c / r["file"], columns=["item"])["item"].to_list()
        check(
            sha("\n".join(rows)) == r["ordered"]
            and sha("".join(map(canonical, rows))) == r["logical"],
            "changed prior rows",
        )
        seen.update(map(sha, rows))
        seen.update(map(canonical, rows))
    old_ids = len(seen)
    for specs in transfer_test.design()[0]:
        for row in transfer_test.strings(*specs):
            seen.add(sha(row))
            seen.add(canonical(row))
    return seen, {
        "before": digest(sources_c.EXCLUSIONS),
        "c": digest(c.MANIFEST),
        "parser": digest(transfer_test.ROWS),
        "through_c": old_ids,
        "count": len(seen),
        "sha256": sha("".join(sorted(seen))),
    }


if __name__ == "__main__":
    _, rec = excluded(*map(Path, sys.argv[1:]))
    write(RECEIPT, rec)
    print(rec)
