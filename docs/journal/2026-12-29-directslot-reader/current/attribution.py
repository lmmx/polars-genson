"""Partition mixed value-reader misses using all direct jumps in the raw profiles."""
from pathlib import Path
import json
import lzma
import sys

from directions import read

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from probe import EVENTS, sites


def counts(folder, tag):
    path = folder / f"jumps-{tag}.cg.xz"
    rows = lzma.open(path, "rt", errors="replace").read().splitlines()
    cmd, = [r.split()[1:] for r in rows if r.startswith("cmd: ")]
    assert Path(cmd[1]).name == "mixed.ndjson" and cmd[2:] == ["row", "default_ndjson", "1", "cg", "500"]
    arm = Path(cmd[0]).name.removeprefix("plain-")
    assert "events: " + " ".join(EVENTS) in rows and "positions: instr line" in rows
    summary, = [r.split()[1:] for r in rows if r.startswith("summary: ")]
    totals, = [r.split()[1:] for r in rows if r.startswith("totals: ")]
    assert summary == totals
    full = dict(zip(EVENTS, map(int, summary), strict=True))
    result = json.loads((folder / f"jumps-{tag}.json").read_text())
    assert result["rows"] == 500 and result["bytes"] == 141622 and result["samples"][0][0]
    assert result["hashes"] == ["57f470342835f8db", "e98ee587846ccfa8"]
    return arm, path, sites(rows), full["Bcm"] + full["Bim"]


def show(folder):
    both = [counts(folder, tag) for tag in ("stock", "wider")]
    assert both[0][0] == both[1][0]
    # Inspect every reader PC with a conditional miss under either predictor.
    # Include recursion contexts with zero misses when determining direction.
    pcs = {s[1] for _, _, records, _ in both for s in records if s[2]}
    assert pcs
    first = None
    for tag, (arm, path, records, window) in zip(("stock", "wider"), both, strict=True):
        n, taken, misses = read(path, pcs)
        assert all(n[p] > 0 and max(taken[p], misses[p]) <= n[p] for p in pcs)
        if first is None:
            first = n, taken
        else:
            assert first == (n, taken)
        constant = sum(misses[p] for p in pcs if taken[p] in {0, n[p]})
        bcm = sum(s[3] for s in records)
        bim = sum(s[5] for s in records)
        assert bcm == sum(misses.values()) and 0 < bcm + bim < window
        print(arm, tag, window, bcm + bim, constant, bcm - constant, bim, window - bcm - bim, sep="\t")


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Assertions required")
    print("arm", "predictor", "window_Bm", "reader_Bm", "one_direction_Bcm",
          "both_directions_Bcm", "reader_Bim", "outside_reader_Bm", sep="\t")
    for p in sys.argv[1:] or [HERE / "references", *sorted(HERE.glob("[0-9][0-9]-*"))]:
        show(Path(p))
