"""Resolve full-input symbol addresses without rerunning the simulator."""
import json
import lzma
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import probe
from sites import show

if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Assertions required")
    base, folder = map(Path, sys.argv[1:])
    for row in map(json.loads, (folder / "raw.jsonl").read_text().splitlines()):
        profile = folder / (row["name"] + "-" + row["arm"] + ".cg.xz")
        with lzma.open(profile, "rt", errors="replace") as stream:
            row["sites"] = probe.sites(stream.read().splitlines())
        print(row["name"], "address", "index_bits", "kind", "branches", "misses", "preceding and branch", sep="\t")
        show(base, row)
