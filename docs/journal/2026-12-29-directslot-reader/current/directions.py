"""Reconcile conditional sites in jump dumps, including zero-miss contexts."""
from collections import Counter
import csv
import lzma
from pathlib import Path
import sys


def read(path, pcs):
    lines = lzma.open(path, "rt", errors="replace").read().splitlines()
    events, = [line[8:].split() for line in lines if line.startswith("events: ")]
    bc, bcm = events.index("Bc"), events.index("Bcm")
    visits, taken, misses = Counter(), Counter(), Counter()
    for i, line in enumerate(lines):
        if not line.startswith("0x") or lines[i-1].startswith("calls="):
            continue
        pc, _, *vals = line.split()
        if pc not in pcs:
            continue
        if lines[i-1].startswith("jcnd="):
            count = lines[i-1].split()[0].split("=")[1]
            taken[pc] += int(count.split("/")[0])
            continue
        if len(vals) > bc:
            visits[pc] += int(vals[bc])
        if len(vals) > bcm:
            misses[pc] += int(vals[bcm])
    return visits, taken, misses


def report(folder, arm, other):
    with (folder / "sites.tsv").open() as f:
        pcs = {r["address"] for r in csv.DictReader(f, delimiter="\t")
               if r["arm"] == arm and r["kind"] == "Bc"} | set(other)
    assert pcs
    n, taken, stock = read(folder / "jumps-stock.cg.xz", pcs)
    n2, taken2, wide = read(folder / "jumps-wider.cg.xz", pcs)
    assert n == n2 and taken == taken2, (n, n2, taken, taken2)
    print("address", "low7", "visits", "taken", "stock_Bcm", "wide_Bcm", sep="\t")
    for pc in sorted(pcs, key=lambda k: (-stock[k], k)):
        assert n[pc] > 0 and max(taken[pc], stock[pc], wide[pc]) <= n[pc]
        print(pc, int(pc, 16) % 128, n[pc], taken[pc], stock[pc], wide[pc], sep="\t")


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Assertions required")
    report(Path(sys.argv[1]), sys.argv[2], sys.argv[3:])
