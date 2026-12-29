"""Recalculate the per-cell verdict from raw paired receipts and the pinned matrices."""

import csv
import json
from pathlib import Path
from statistics import median, geometric_mean
import sys

from build import S1, L1
from panel import panels, SUITES, WATCH

ARMS = (S1[:8], L1[:8])
MIB = 2**20
REFUSE = {
    "churn_giant",
    "churn_records",
    "late_churn",
    "small_block_churn_500",
    "nb_giant_churn_strings",
    "nb_giant_churn_mixed_late",
}
CLAIMS = {"wd_r90_claims", "wd_c0_claims", "blind_r70_claims", "blind_s90_claims"}
G1 = {"pr336_mixed", "adv_shuffled_order"}
G1_CG = {"pr336_mixed_500", "adv_shuffled_500"}


def save(path, rows):
    with path.open("w") as f:
        writer = csv.DictWriter(
            f, fieldnames=max(rows, key=len), restval="-", delimiter="\t", lineterminator="\n"
        )
        writer.writeheader()
        for row in rows:
            writer.writerow({k: f"{v:.6f}" if isinstance(v, float) else v for k, v in row.items()})


def paired(records, action, count):
    pairs = [r for r in records if r["action"] == action]
    assert len(pairs) == count * 2
    for i in range(count):
        p = pairs[2 * i : 2 * i + 2]
        assert [(v["arm"], v["pair"]) for v in p] == [(a, i) for a in ARMS[:: (-1) ** i]]
    return [[r for r in pairs if r["arm"] == arm] for arm in ARMS]


def check(records, cell):
    for r in records:
        assert (r["rows"], r["bytes"]) == (cell["rows"], cell["bytes"])
        assert r["hashes"] == cell["hashes"][int(r["action"] != "check") :]
        if r["action"] == "check":
            assert len(r["route"]) == 2
        else:
            assert r["rss"] > 0
            assert len(r["samples"]) == (3 if r["action"] == "wall" else 1)
            for _, (ret, full, work, drain), mem in r["samples"]:
                assert full >= ret > 0 and work >= 0 and drain >= 0
                if r["action"] == "alloc":
                    assert min(mem) > 0


def metrics(checks, alloc, wall):
    samples = [s for r in wall for s in r["samples"]]
    fast = checks[0]["route"] + [s[0] for s in alloc[0]["samples"] + samples]
    route = "fast" if all(fast) else "fallback" if not any(fast) else "mixed"
    cols = ("return_ms", "full_ms", "work_ms", "drain_ms")
    counts, size, peak = alloc[0]["samples"][0][2]
    return dict(
        route=route,
        **{k: median(s[1][i] for s in samples) for i, k in enumerate(cols)},
        allocs=counts,
        alloc_mib=size / MIB,
        peak_mib=peak / MIB,
        rss_mib=median(r["rss"] for r in wall),
    )


def gates(name, t, suites, p, d):
    w, z = p["full_ms"], d["full_ms"]
    a, b = p["alloc_mib"], d["alloc_mib"]
    for arm, result in (("S1", p), ("L1", d)):
        if result["route"] != ("fallback" if name in REFUSE else "fast"):
            yield arm + "-route"
    if name in G1 and z > w * 1.05 + 0.2:
        yield "G1-wall"
    if name == "pr336_php_empties" and z > w * 1.05 + 0.2:
        yield "G2-wall"
    if name == "churn_giant":
        if z > w:
            yield "G3-wall"
        if b > a:
            yield "G3-alloc"
    if name in CLAIMS and t == 2 and z > w * 1.05 + 0.3:
        yield "G4-wall"
    if SUITES[0] in suites or SUITES[1] in suites:
        if d["peak_mib"] > p["peak_mib"] + 0.5:
            yield "G5-live"
        if d["rss_mib"] > p["rss_mib"] * 1.05 + 3:
            yield "G5-RSS"
        if a >= 0.5 and b > a + 0.2:
            yield "G5-alloc"
    if SUITES[1] in suites and z > w * 1.08 + 0.3:
        yield "blind-wall"


def cg_gates(name, p, d):
    if name in G1_CG:
        if d["Ir"] > p["Ir"]:
            yield "G1-Ir"
        if d["Bm"] > 1.02 * p["Bm"]:
            yield "G1-Bm"
    if name == "php_empties_500" and d["Ir"] > p["Ir"]:
        yield "G2-Ir"
    if name == "churn_giant_16" and d["Ir"] > 0.95 * p["Ir"]:
        yield "G3-Ir"
    if name.startswith("nb_") and d["Ir"] > p["Ir"]:
        yield "blind-Ir"


def counters(r):
    e = r["events"]
    assert e["Ir"] > 0 and e["Bcm"] + e["Bim"] > 0
    return dict(Ir=e["Ir"], Bm=e["Bcm"] + e["Bim"], D1m=e["D1mr"] + e["D1mw"], DLm=e["DLmr"] + e["DLmw"])


def prefix(p, d):
    return {label + "_" + k: v for label, a in (("S1", p), ("L1", d)) for k, v in a.items()}


def control(cell, records, p, d):
    check(records, cell)
    assert all(s[0] == (cell["name"] not in REFUSE) for r in records for s in r["samples"])
    alloc = cell["name"] == "churn_records"

    def value(r):
        if alloc:
            return r["samples"][0][2][1] / MIB
        return median(s[1][1] for s in r["samples"])

    def delta(x, y):
        return y - x if alloc else (y / x - 1) * 100

    k = "alloc_mib" if alloc else "full_ms"
    first = delta(p[k], d[k])
    a, b = paired(records, "alloc" if alloc else "wall", 6)
    xs, ys = list(map(value, a)), list(map(value, b))
    ds = [delta(x, y) for x, y in zip(xs, ys, strict=True)]
    limit = 0.2 if alloc else 2.0
    over = sum(v > limit for v in ds)
    confirmed = first > limit and median(ds) > limit and over >= 5
    return dict(
        name=cell["name"],
        threads=cell["t"],
        unit="MiB" if alloc else "%",
        initial=first,
        S1_control=median(xs),
        L1_control=median(ys),
        paired_delta=median(ds),
        min_delta=min(ds),
        max_delta=max(ds),
        over=over,
        confirmed=confirmed,
    )


def score(folder):
    cells, aliases, cg = panels()
    data = {}
    for line in (folder / "raw.jsonl").read_text().splitlines():
        key, value = json.loads(line)
        assert key not in data
        data[key] = value
    rows, counters_out, controls, issues = [], [], [], []
    ratios = {k: [] for k in SUITES}
    for c in cells:
        n, t = c["name"], c["t"]
        alias = aliases[n, t]
        suites = [s for s, _ in alias]
        key = f"{n}-{t}"
        rec = dict(
            name=n,
            threads=t,
            suites=",".join(suites),
            file=c["file"],
            col=c["col"],
            mode=c["mode"],
            rows=c["rows"],
            bytes=c["bytes"],
            json_hash=c["hashes"][0],
            avro_hash=c["hashes"][1],
            arrow_hash=c["hashes"][2],
        )
        if "check-" + key not in data:
            rows.append(dict(**rec, status="MISSING"))
            issues.append(key + " MISSING parity and lifetime")
            continue
        checks, measurements = data.pop("check-" + key), data.pop("wall-" + key)
        check(checks + measurements, c)
        assert len(measurements) == (1 + c["rounds"]) * 2
        p, d = [
            metrics(*parts)
            for parts in zip(
                paired(checks, "check", 1),
                paired(measurements, "alloc", 1),
                paired(measurements, "wall", c["rounds"]),
                strict=True,
            )
        ]
        ratio = d["full_ms"] / p["full_ms"]
        for suite in suites:
            ratios[suite].append(ratio)
        failures = list(gates(n, t, suites, p, d))
        if failures:
            issues.append(key + " " + ",".join(failures))
        rows.append(
            dict(
                **rec,
                status=",".join(failures) or "ok",
                samples=3 * c["rounds"],
                ratio=ratio,
                **prefix(p, d),
            )
        )
        if (n, t) in WATCH | {("churn_records", 4)}:
            controls.append(control(c, data.pop("control-" + key), p, d))
    for c in cg:
        n = c["name"]
        key = f"cg-{n}-1"
        if key not in data:
            issues.append(n + " MISSING counters")
            counters_out.append(dict(name=n, status="MISSING"))
            continue
        (a,), (b,) = paired(data.pop(key), "cg", 1)
        for k in ("rows", "bytes", "hashes"):
            assert a[k] == b[k]
        if c["limit"]:
            assert a["rows"] == c["limit"]
        p, d = counters(a), counters(b)
        failures = list(cg_gates(n, p, d))
        for r in (a, b):
            expected = n not in ("churn_giant_16", "nb_giant_churn_strings_12")
            if r["samples"][0][0] != expected:
                failures.append(r["arm"] + "-route")
        if failures:
            issues.append(n + " " + ",".join(failures))
        counters_out.append(
            dict(
                name=n,
                status=",".join(failures) or "ok",
                rows=a["rows"],
                bytes=a["bytes"],
                S1_fast=a["samples"][0][0],
                L1_fast=b["samples"][0][0],
                avro_hash=a["hashes"][0],
                arrow_hash=a["hashes"][1],
                **prefix(p, d),
            )
        )
    assert not data and len(controls) == 8
    if len(ratios[SUITES[1]]) != 34 or geometric_mean(ratios[SUITES[1]]) >= 1:
        issues.append("second blind missing or mean >= 1")
    save(folder / "cells.tsv", rows)
    save(folder / "counters.tsv", counters_out)
    save(folder / "controls.tsv", controls)
    for k, v in ratios.items():
        print(k, len(v), f"{geometric_mean(v):.6f}", "over +2%", sum(x > 1.02 for x in v))
    print(*issues, sep="\n")
    print("HOLD" if issues else "Measured gates passed. Check contracts and independent review separately.")


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Run with Python assertions enabled")
    folder = Path(sys.argv[1])
    if len(sys.argv) == 3:
        with (folder / "raw.jsonl").open("x") as f:
            for path in sorted(Path(sys.argv[2]).glob("*.json")):
                print(json.dumps([path.stem, json.loads(path.read_text())], separators=(",", ":")), file=f)
    score(folder)
