"""Compare raw screening records to the exact pinned binary inventory."""
import csv
import json
from pathlib import Path
import re
import sys

from variants import ARMS, BASE, NEW

HERE = Path(__file__).resolve().parent
S1 = BASE[:8]
REVISIONS = {r[:8]: r for r in [BASE, *(a for a, _ in ARMS), *NEW]}


def inventory(folder):
    if folder == HERE:
        with (folder / "features.tsv").open() as f:
            rows = list(csv.DictReader(f, delimiter="\t"))
        for r in rows:
            assert r["probe"] in {"plain", "alloc"}
            required = {"avro", "avrotize", "default", "parquet", "probe" + r["arm"]}
            if r["probe"] == "alloc":
                required.add("alloc-stats")
            assert set(r["enabled"].split(",")) == required
        result = {(r["arm"], r["probe"] == "alloc"): r["sha256"] for r in rows}
    else:
        rows = [s.split()[:3] for s in (folder / "binaries.txt").read_text().splitlines()]
        assert {r[1] for r in rows} == {"avro,parquet", "avro,parquet,alloc-stats"}
        assert all(REVISIONS[h[:8]] == h for h, _, _ in rows)
        result = {(h[:8], "alloc-stats" in flags): digest for h, flags, digest in rows}
    assert len(result) == len(rows) == len(set(result.values()))
    assert all(re.fullmatch("[a-f0-9]{64}", digest) for digest in result.values())
    assert set(result) == {(arm, flag) for arm in REVISIONS for flag in (False, True)}
    return result


def records(path):
    return list(map(json.loads, path.read_text().splitlines()))


def references(expected):
    with (HERE.parent / "qualification/features.tsv").open() as f:
        old = {(r["arm"], r["probe"] == "alloc"): r["sha256"]
               for r in csv.DictReader(f, delimiter="\t") if r["arm"] == "43610e93"}
    both = old | expected
    # Reference-only run. Require the original strict G3 allocation failure.
    ref = HERE / "references"
    flags = []
    for mode in ("cg", "wide-index", "check", "alloc"):
        rows = records(ref / (mode + ".jsonl"))
        assert len(rows) == (14 if mode in {"cg", "wide-index"} else 36)
        # These two screens used the same order and case sequence.
        base = records(HERE / "00-hold" / (mode + ".jsonl"))
        for r, other in zip(rows, base, strict=True):
            assert r["arm"] == ("43610e93" if other["arm"] == S1 else S1)
            assert r["binary"] == both[r["arm"], mode == "alloc"]
            for key in ("action", "name", "pair", "t", "rows", "bytes", "hashes"):
                assert r[key] == other[key]
            if mode == "check":
                assert r["route"] == other["route"]
            else:
                assert r["samples"][0][0] == other["samples"][0][0]
        if mode == "alloc":
            for left, right in zip(rows[::2], rows[1::2], strict=True):
                x, y = [r["samples"][0][2] for r in (left, right)]
                assert min(x + y) > 0 and y[2] - x[2] <= 2**19
                assert x[1] < 2**19 or y[1] - x[1] <= (2**20) / 5
                if left["name"] == "churn_giant" and y[1] > x[1]:
                    flags.append((left["t"], y[1] - x[1]))
    assert flags == [(4, 9752)]
    giant = [r for r in rows if r["name"] == "churn_giant" and r["t"] == 4]
    assert [r["arm"] for r in giant] == ["43610e93", S1]
    a, b = [r["samples"][0][2][1] for r in giant]
    assert b - a == 9752
    for path in HERE.glob("*/self.jsonl"):
        for r in records(path):
            assert r["binary"] == expected[r["arm"], r["action"] == "alloc"]


def verify(folder):
    expected = inventory(folder)
    if folder == HERE:
        references(expected)
    seen = set()
    subjects = set()
    for directory in sorted(folder.glob("[0-9][0-9]-*")):
        cases = {}
        for stage in ("check", "alloc", "cg", "wide-index"):
            samples = records(directory / (stage + ".jsonl"))
            assert len(samples) == (14 if stage in {"cg", "wide-index"} else 36)
            for r in samples:
                k = r["arm"], stage == "alloc"
                assert expected[k] == r["binary"]
                seen.add(k)
            for i in range(0, len(samples), 2):
                a, b = samples[i:i+2][::(-1)**samples[i]["pair"]]
                assert a["arm"] == S1 and b["arm"] != S1
                assert a["hashes"] == b["hashes"]
                key = (stage, a["name"], a["t"], a["pair"])
                assert key not in cases
                cases[key] = (a, b)
        name = "pr336_mixed_500"
        arm, = {b["arm"] for a, b in cases.values()}
        assert arm not in subjects
        subjects.add(arm)
        for stage in ("cg", "wide-index"):
            ir, bm, reader = [], [], []
            for i in range(3):
                a, b = cases[stage, name, 1, i]
                x, y = a["events"], b["events"]
                ir.append(y["Ir"] / x["Ir"])
                bm.append((y["Bcm"]+y["Bim"]) / (x["Bcm"]+x["Bim"]))
                reader.append(sum(s[0] for s in b["sites"]) / sum(s[0] for s in a["sites"]))
            a, b = cases[stage, "php_empties_500", 1, 0]
            x, y = (r["events"] for r in (a, b))
            php = y["Ir"] / x["Ir"]
            php_bm = (y["Bcm"] + y["Bim"]) / (x["Bcm"] + x["Bim"])
            print("revision" if folder == HERE else "common", directory.name, arm, stage,
                  *(f"{v:.6f}" for group in [ir, bm, reader] for v in (min(group), max(group))),
                  f"{php:.6f}", f"{php_bm:.6f}", sep="\t")
    assert seen == set(expected)
    assert subjects == set(REVISIONS) - {S1}


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Assertions required")
    print("build", "variant", "arm", "stage", "Ir_min", "Ir_max", "Bm_min", "Bm_max",
          "reader_Bm_min", "reader_Bm_max", "PHP_Ir", "PHP_Bm", sep="\t")
    for root in sys.argv[1:] or (HERE, HERE / "common"):
        verify(Path(root).resolve())
