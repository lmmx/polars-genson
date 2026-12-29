"""Audit deterministic perturbations and contrast all three arms against S1."""
import json
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
S1 = "b07d875a"
HOLD = "f82d65e0"


def read(path):
    return list(map(json.loads, path.read_text().splitlines()))


def report(folder):
    old = read(HERE.parent / "07-digits/stress.jsonl")
    records = read(folder / "stress.jsonl")
    assert len(old) == len(records) == 45
    binaries = {}
    for stage in ("alloc", "cg", "check"):
        for root in (HERE / "00-hold", folder):
            for r in read(root / (stage + ".jsonl")):
                assert binaries.setdefault((r["arm"], stage == "alloc"), r["binary"]) == r["binary"]
    arm, = {a for a, _ in binaries} - {HOLD, S1}
    print("name", "arm", "Ir", "Bm", "calls", "bytes", "live", "Ir/S1", "Bm/S1", "bytes-S1", sep="\t")
    for idx, name in enumerate(["next", "last", "reversed", "spaces", "sorted"]):
        arms = (S1, HOLD, arm)
        data = {a: [] for a in arms}
        for j, action in enumerate(["check", "cg", "alloc"]):
            for k, a in enumerate(arms[::(-1)**idx]):
                offset = (3*idx + j)*3 + k
                r, ref = records[offset], old[offset]
                assert [r[q] for q in ("name", "t", "action", "arm")] == [name, 1, action, a]
                assert r["binary"] == binaries[a, action == "alloc"]
                assert all(r[q] == ref[q] for q in ("input_sha256", "rows", "bytes", "hashes", "name", "action"))
                if action == "check":
                    assert r["route"] == [True, True]
                    continue
                assert len(r["samples"]) == 1 and r["samples"][0][0]
                if action == "cg":
                    e = r["events"]
                    data[a].extend([e["Ir"], e["Bcm"]+e["Bim"]])
                else:
                    data[a].extend(r["samples"][0][2])
        for a in arms:
            x, y = data[S1], data[a]
            assert len(y) == 5 and min(y) > 0
            print(name, a, *y, f"{y[0]/x[0]:.6f}", f"{y[1]/x[1]:.6f}", y[3]-x[3], sep="\t")


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Assertions required")
    report(Path(sys.argv[1]))
