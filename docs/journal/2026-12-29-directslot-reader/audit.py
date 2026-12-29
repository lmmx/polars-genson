"""Independently check screen completeness, binaries, primary results and memory."""
from pathlib import Path
import json
import sys

from subjects import S1

HERE = Path(__file__).resolve().parent
Q = HERE.with_name("2026-12-29-directslot-qualification")
REF = dict(map(json.loads, (Q / "raw.jsonl").read_text().splitlines()))
WIDE = {"nb_wide_sparse_50", "nb_wide_shuffled_40", "nb_wide_req_80_drift"}
BAIL = {"churn_giant", "small_block_churn_500", "nb_giant_churn_strings", "nb_giant_churn_mixed_late"}
FULL = WIDE | BAIL | {"pr336_mixed", "pr336_php_empties"}
SLICES = {n.removesuffix("_drift") + "_500" for n in WIDE | {"pr336_mixed", "php_empties"}}
HASHES = {}


def audit(folder):
    arms = set()
    stats = {}
    for file, action in [("cg", "cg"), ("wide-index", "cg"), ("check", "check"), ("alloc", "alloc")]:
        rows = list(map(json.loads, (folder / (file + ".jsonl")).read_text().splitlines()))
        expected = (
            {(n, 1, i) for n in SLICES for i in range(3 if n == "pr336_mixed_500" else 1)}
            if action == "cg" else {(n, t, 0) for n in FULL for t in (1, 4)}
        )
        assert len(rows) == 2 * len(expected)
        for a, b in zip(rows[::2], rows[1::2], strict=True):
            name, t, i = (a[k] for k in ("name", "t", "pair"))
            expected.remove((name, t, i))
            if i % 2:
                a, b = b, a
            assert a["arm"] == S1 and b["arm"] != a["arm"]
            arms.add(b["arm"])
            ref = REF[f"{'wall' if action == 'alloc' else action}-{name}-{t}"][0]
            for r in (a, b):
                key = r["arm"], action == "alloc"
                assert HASHES.setdefault(key, r["binary"]) == r["binary"]
                assert (name, t, i, action) == (r["name"], r["t"], r["pair"], r["action"])
                assert all(r[k] == ref[k] for k in ("rows", "bytes", "hashes"))
                if action == "check":
                    assert r["route"] == [name not in BAIL] * 2
                else:
                    assert len(r["samples"]) == 1 and r["samples"][0][0] == (name not in BAIL)
            if action == "alloc":
                x, y = [r["samples"][0][2] for r in (a, b)]
                assert min(x + y) > 0
                assert y[2] - x[2] <= 2**19
                assert x[1] < 2**19 or y[1] - x[1] <= 0.2 * 2**20
                assert name != "churn_giant" or y[1] <= x[1]
                if t == 1 and name == "pr336_mixed":
                    print(folder.name, "mixed requested bytes", x[1], y[1])
            if action == "cg":
                x, y = [r["events"] for r in (a, b)]
                ir = y["Ir"] / x["Ir"]
                bm = (y["Bcm"] + y["Bim"]) / (x["Bcm"] + x["Bim"])
                assert ir > 0 and bm > 0
                stats[file, name, i] = ir, bm
                if name == "pr336_mixed_500":
                    for r in (a, b):
                        assert all(m == cm + im and cm <= c and im <= j
                                   for m, _, c, cm, j, im, _ in r["sites"])
        assert not expected
    assert len(arms) == 1
    for file in ("cg", "wide-index"):
        mixed = [stats[file, "pr336_mixed_500", i] for i in range(3)]
        ir, bm = zip(*mixed)
        print(folder.name, next(iter(arms)), file, "mixed Ir %.6f..%.6f Bm %.6f..%.6f" %
              (min(ir), max(ir), min(bm), max(bm)))
    print("stock misses", [(n, i, ir, bm) for (f, n, i), (ir, bm) in stats.items()
                           if f == "cg" and (ir > 1 or (n == "pr336_mixed_500" and bm > 1.02))])


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Assertions required")
    root = HERE if S1 == "43610e93" else HERE / "current"
    for p in sys.argv[1:] or sorted(root.glob("[0-9][0-9]-*")):
        audit(Path(p))
