"""Whole-input 1T diagnostics on the stock simulator, independent of frozen slices."""
from hashlib import sha256
import json
import lzma
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from probe import EVENTS, HOLD, Q, S1, capture, locate, panels, sites

NAMES = ("pr336_mixed", "pr336_php_empties", "nb_wide_shuffled_40")
MANIFEST = {Path(f).name: h for h, f in (row.split() for row in (Q / "inputs.sha256").read_text().splitlines())}


def plan(arm):
    assert (S1, HOLD) == ("b07d875a", "f82d65e0")
    ordered = [S1, HOLD, arm]
    assert len(set(ordered)) == 3
    cells = {c["name"]: c for c in panels()[0] if c["name"] in NAMES and c["t"] == 1}
    for i, name in enumerate(NAMES):
        c = cells[name]
        assert c["file"].endswith(".ndjson") and c["rows"] > 500 and not c.get("limit")
        for a in ordered[i:] + ordered[:i]:
            yield c, a, name + "-" + a + ".cg"


def collect(base, folder, arm):
    folder.mkdir()
    with (folder / "raw.jsonl").open("x") as log:
        for c, a, name in plan(arm):
            path = base / ("entire-" + arm + "-" + name)
            assert not path.exists()
            digest = sha256(locate(base, c).read_bytes()).hexdigest()
            assert digest == MANIFEST[c["file"]]
            row = capture(base, a, c, "cg", path)
            print(json.dumps(dict(input_sha256=digest, **row), separators=(",", ":")), file=log, flush=True)
            with lzma.open(folder / (name + ".xz"), "xb", preset=2) as f:
                f.write(path.read_bytes())
            print(c["name"], a, row["rows"], row["events"]["Ir"], file=sys.stderr, flush=True)


def report(folder, arm):
    hashes = {}
    for p in [HERE / "00-hold", folder.parent]:
        for r in map(json.loads, (p / "cg.jsonl").read_text().splitlines()):
            assert hashes.setdefault(r["arm"], r["binary"]) == r["binary"]
    assert set(hashes) == {S1, HOLD, arm}
    rows = map(json.loads, (folder / "raw.jsonl").read_text().splitlines())
    totals = {}
    for r, (c, a, name) in zip(rows, plan(arm), strict=True):
        assert (r["arm"], r["action"], r["binary"]) == (a, "cg", hashes[a])
        assert all(r[k] == c[k] for k in ("name", "rows", "bytes", "t"))
        assert r["hashes"] == c["hashes"][1:] and r["input_sha256"] == MANIFEST[c["file"]]
        assert len(r["samples"]) == 1 and r["samples"][0][0] and r["samples"][0][2] == [0, 0, 0]
        with lzma.open(folder / (name + ".xz"), "rt", errors="replace") as f:
            lines = f.read().splitlines()
        cmd, = [line.split()[1:] for line in lines if line.startswith("cmd: ")]
        assert Path(cmd[0]).name == "plain-" + a and Path(cmd[1]).name == c["file"]
        assert cmd[2:] == [c["col"], c["mode"], "1", "cg"]
        assert "creator: callgrind-3.24.0" in lines and "positions: instr line" in lines
        assert "events: " + " ".join(EVENTS) in lines
        for key in ("summary: ", "totals: "):
            counts, = [line.split()[1:] for line in lines if line.startswith(key)]
            assert r["events"] == dict(zip(EVENTS, map(int, counts), strict=True))
        e = r["events"]
        reader = sites(lines)
        misses = e["Bcm"] + e["Bim"]
        value = sum(s[0] for s in reader)
        assert 0 < value < misses
        totals[c["name"], a] = (c["rows"], e["Ir"], e["Bcm"], e["Bim"], misses, value)
    print("name", "arm", "rows", "Ir", "Bcm", "Bim", "Bm", "reader_Bm", "Ir/S1", "Bm/S1", "reader_Bm/S1", sep="\t")
    for name in NAMES:
        x = totals[name, S1]
        for a in (S1, HOLD, arm):
            y = totals[name, a]
            print(name, a, *y, *(f"{y[i]/x[i]:.6f}" for i in (1, 4, 5)), sep="\t")


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Assertions required")
    out, revision, *extra = sys.argv[1:]
    dest = Path(out).resolve()
    if extra:
        scratch, = extra
        collect(Path(scratch).resolve(), dest, revision)
    report(dest, revision)
