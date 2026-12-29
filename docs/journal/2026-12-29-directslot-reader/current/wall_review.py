"""List all per-cell wall limits and form a physical replay list without pooling samples."""
from pathlib import Path
import csv
import json
from statistics import median
import sys

Q = Path(__file__).resolve().parents[2] / "2026-12-29-directslot-qualification"
CLAIMS = {"wd_c0_claims", "wd_r90_claims", "blind_r70_claims", "blind_s90_claims"}


def limit(name, t, suites):
    if name in {"pr336_mixed", "adv_shuffled_order"}:
        return "G1", 1.05, 0.2
    if name == "pr336_php_empties":
        return "G2", 1.05, 0.2
    if name == "churn_giant":
        return "G3", 1.0, 0.0
    if name in CLAIMS and t == 2:
        return "G4", 1.05, 0.3
    if "l1_new_blind" in suites:
        return "blind", 1.08, 0.3


def cells(path):
    with (path / "cells.tsv").open() as f:
        rows = list(csv.DictReader(f, delimiter="\t"))
    assert len(rows) == 109
    return rows


def stats(records, arm):
    samples = [t for r in records if r["arm"] == arm and r["action"] == "wall" for _, t, _ in r["samples"]]
    ret, full, _, drain = zip(*samples, strict=True)
    return len(full), (min(full), median(full), max(full), median(ret), median(drain))


def times(path):
    raw = dict(map(json.loads, (path / "raw.jsonl").read_text().splitlines()))
    fields = ["min_ms", "full_ms", "max_ms", "return_ms", "drain_ms"]
    print("name", "T", "gate", "S1", "L1", "n_each",
          *(side + "_" + col for side in ("S1", "L1") for col in fields),
          "limit_ms", "over_ms", "wall", sep="\t")
    n = failed = absent = 0
    for row in cells(path):
        name, t = row["name"], int(row["threads"])
        rule = limit(name, t, row["suites"])
        if not rule:
            continue
        key = f"wall-{name}-{t}"
        gate, factor, addition = rule
        if row["status"] == "MISSING":
            assert key not in raw and name == "adv_shuffled_order"
            print(name, t, gate, *(["-"] * 15), "MISSING", sep="\t")
            absent += 1
            continue
        records = raw[key]
        a, b = (r["arm"] for r in records if r["action"] == "alloc")
        ca, x = stats(records, a)
        cb, y = stats(records, b)
        assert ca == cb == int(row["samples"])
        bound = factor*x[1] + addition
        fail = y[1] > bound
        assert fail == (gate + "-wall" in row["status"].split(","))
        print(name, t, gate, a, b, ca,
              *(f"{v:.6f}" for v in (*x, *y, bound, y[1]-bound)),
              "FAIL" if fail else "ok", sep="\t")
        n += 1
        failed += fail
    assert n == 44 and absent == 2
    if path.resolve() == Q:
        assert failed == 10


def controls(path):
    """Recompute the six diagnostic repeats without using the frozen scorer."""
    raw = dict(map(json.loads, (path / "raw.jsonl").read_text().splitlines()))
    with (path / "controls.tsv").open() as f:
        observed = list(csv.DictReader(f, delimiter="\t"))
    keys = {r for r in raw if r.startswith("control-")}
    assert len(keys) == len(observed) == 8
    print("name", "T", "unit", "primary", *(f"pair_{i}" for i in range(6)), "over", "confirmed", sep="\t")
    for row in observed:
        name, t = row["name"], row["threads"]
        k = f"{name}-{t}"
        key = "control-" + k
        keys.remove(key)
        first = raw["wall-" + k]
        a, b = (r["arm"] for r in first if r["action"] == "alloc")
        assert a != b
        alloc = name == "churn_records"
        unit, action, threshold = ("MiB", "alloc", 0.2) if alloc else ("%", "wall", 2.0)
        assert row["unit"] == unit

        def value(rows):
            if alloc:
                (r,) = rows
                return r["samples"][0][2][1] / (1 << 20)
            return median(s[1][1] for r in rows for s in r["samples"])

        def change(x, y):
            return (y - x) if alloc else (y/x - 1)*100

        primary = change(*(value([r for r in first if r["arm"] == arm and r["action"] == action])
                           for arm in (a, b)))
        records = raw[key]
        assert len(records) == 12
        xs, ys, deltas = [], [], []
        for i in range(6):
            left, right = records[i*2:i*2+2][::(-1)**i]
            assert [r["arm"] for r in (left, right)] == [a, b]
            assert all(r["pair"] == i and r["action"] == action for r in (left, right))
            xs.append(value([left]))
            ys.append(value([right]))
            deltas.append(change(xs[-1], ys[-1]))
        n = sum(d > threshold for d in deltas)
        confirmed = primary > threshold and n >= 5 and median(deltas) > threshold
        expected = dict(initial=primary, S1_control=median(xs), L1_control=median(ys),
                        paired_delta=median(deltas), min_delta=min(deltas), max_delta=max(deltas))
        assert all(abs(float(row[k]) - v) <= 0.00000051 for k, v in expected.items())
        assert int(row["over"]) == n and row["confirmed"] == str(confirmed)
        print(name, t, unit, *(f"{v:.6f}" for v in [primary, *deltas]), n, confirmed, sep="\t")
    assert not keys


def priority(path):
    print("stage", "name", "T", "HOLD_flags", "current_flags", sep="\t")
    for a, b in zip(cells(Q), cells(path), strict=True):
        name, t = a["name"], int(a["threads"])
        assert (name, t) == (b["name"], int(b["threads"]))
        rule = limit(name, t, a["suites"])
        if rule and rule[0] != "blind":
            stage = "first"
        elif a["status"] != "ok" or b["status"] != "ok":
            stage = "follow-up"
        else:
            continue
        print(stage, name, t, a["status"], b["status"], sep="\t")


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Assertions required")
    mode, path = sys.argv[1:]
    {"times": times, "priority": priority, "controls": controls}[mode](Path(path))
