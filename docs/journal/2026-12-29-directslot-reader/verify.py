"""Independent numerical cross-check from raw receipts and the HOLD inventory."""
import csv
import json
from pathlib import Path
from statistics import geometric_mean, median
import sys

from subjects import S1

Q = Path(__file__).resolve().parent.with_name("2026-12-29-directslot-qualification")
MIB = 1 << 20


def table(folder, filename):
    with (folder / filename).open() as f:
        return list(csv.DictReader(f, delimiter="\t"))


def audit(folder, arm):
    entries = [json.loads(line) for line in (folder / "raw.jsonl").read_text().splitlines()]
    data = dict(entries)
    assert len(data) == len(entries)
    ids = [S1, arm]
    assert ids[0] != ids[1]
    old = dict(map(json.loads, (Q / "raw.jsonl").read_text().splitlines()))
    assert set(data) == set(old)
    for key, records in data.items():
        assert len(records) == len(old[key])
        for r, prior in zip(records, old[key], strict=True):
            assert r["arm"] == ids[int(prior["arm"] == "28400ee2")]
            assert all(r[k] == prior[k] for k in ("action", "pair", "rows", "bytes", "hashes"))
            if r["action"] == "check":
                assert r["route"] == prior["route"]
            else:
                assert len(r["samples"]) == len(prior["samples"])
                for fast, (ret, end, work, drain), (n, size, peak) in r["samples"]:
                    assert fast == prior["samples"][0][0]
                    assert end >= ret > 0 and min(work, drain) >= 0
                    if r["action"] == "alloc":
                        assert min(n, size, peak) > 0
                    else:
                        assert (n, size, peak) == (0, 0, 0)
    print("verified", len(entries), "paired records against HOLD including every route and hash")

    counters = table(folder, "counters.tsv")
    assert len(counters) == 13
    for row, orig in zip(counters, table(Q, "counters.tsv"), strict=True):
        name = row["name"]
        assert name == orig["name"]
        if name == "adv_shuffled_500":
            assert row["status"] == "MISSING"
            continue
        a, b = [r["events"] for r in data[f"cg-{name}-1"]]
        for label, e in zip(("S1", "L1"), (a, b)):
            assert int(row[label + "_Ir"]) == e["Ir"]
            assert int(row[label + "_Bm"]) == e["Bcm"] + e["Bim"]
        ir = b["Ir"] / a["Ir"]
        bm = (b["Bcm"] + b["Bim"]) / (a["Bcm"] + a["Bim"])
        failures = []
        if name.startswith("pr336_mixed"):
            if ir > 1:
                failures.append("G1-Ir")
            if bm > 1.02:
                failures.append("G1-Bm")
        if name.startswith("php_") and ir > 1:
            failures.append("G2-Ir")
        if name.startswith("churn_giant") and ir > 0.95:
            failures.append("G3-Ir")
        if name.startswith("nb_") and ir > 1:
            failures.append("blind-Ir")
        assert row["status"] == (",".join(failures) or "ok")
        print(name, f"Ir {ir:.6f} Bm {bm:.6f}", row["status"])

    blind, failed = [], []
    cells = table(folder, "cells.tsv")
    assert len(cells) == 109
    for row, orig in zip(cells, table(Q, "cells.tsv"), strict=True):
        assert all(row[k] == orig[k] for k in list(orig)[:11])
        name, t = row["name"], row["threads"]
        if name == "adv_shuffled_order":
            assert row["status"] == "MISSING"
            continue
        observations = data[f"wall-{name}-{t}"]
        alloc = [r["samples"][0][2] for r in observations if r["action"] == "alloc"]
        process = [[r for r in observations if r["arm"] == a and r["action"] == "wall"] for a in ids]
        a, b = [median(m[1] for p in group for _, m, _ in p["samples"]) for group in process]
        x, y = [median(p["rss"] for p in group) for group in process]
        (_, alloc_a, peak_a), (_, alloc_b, peak_b) = alloc
        assert abs(float(row["ratio"]) - b/a) <= 0.00000051
        flags = set()
        if name == "pr336_mixed" and b > a*1.05+0.2:
            flags.add("G1-wall")
        if name == "pr336_php_empties" and b > a*1.05+0.2:
            flags.add("G2-wall")
        if name == "churn_giant":
            if b > a:
                flags.add("G3-wall")
            if alloc_b > alloc_a:
                flags.add("G3-alloc")
        if t == "2" and name in {"wd_r90_claims", "wd_c0_claims", "blind_r70_claims", "blind_s90_claims"}:
            if b > a*1.05+0.3:
                flags.add("G4-wall")
        if "l1_closure_panel" in row["suites"] or "l1_new_blind" in row["suites"]:
            if peak_b > peak_a + MIB/2:
                flags.add("G5-live")
            if y > x*1.05+3:
                flags.add("G5-RSS")
            if alloc_a >= MIB/2 and alloc_b > alloc_a + MIB/5:
                flags.add("G5-alloc")
        if "l1_new_blind" in row["suites"]:
            blind.append(b/a)
            if b > a*1.08+0.3:
                flags.add("blind-wall")
        assert flags == set(row["status"].split(",")) - {"ok"}, (name, t, flags, row["status"])
        if flags:
            failed.append((name, t, sorted(flags)))
    assert len(blind) == 34
    print("blind geometric mean", geometric_mean(blind), "passes", geometric_mean(blind) < 1)
    print("failed measured lifetime cells", len(failed))
    for name, t, flags in failed:
        print(name, t, ",".join(flags))
    print("HOLD including unavailable shuffled checks")


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Assertions required")
    audit(Path(sys.argv[1]), sys.argv[2])
