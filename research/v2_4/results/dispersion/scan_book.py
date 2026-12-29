"""Separate scheduling loss from aggregate task service at fixed workload."""

import sys
from collections import defaultdict
from statistics import median, pstdev

from acquisition import HERE, RAW, design, digest, load

# isort: split
from placebo import check, read, write

SIZES = (32, 128, 512, 2048, 8192, 32768)
TOTAL = sum([9102, 16158, 743, 20839, 55902, 8309, 781, 60230, 841, 36017, 810, 997])
PRICE = HERE / "tables.json"


def sequence(rep, rate):
    jobs = [(n, tail) for n in SIZES for tail in (False, True)]
    seed = rep // 2 + 1031
    for j in range(len(jobs) - 1, 0, -1):
        seed = (seed * 1664525 + 1013904223) % (1 << 64)
        i = seed % (j + 1)
        jobs[i], jobs[j] = jobs[j], jobs[i]
    return [
        [n, last, r]
        for i, (n, last) in enumerate(jobs)
        for r in ([0, rate] if (rep + i) % 2 == 0 else [rate, 0])
    ]


def cv(x):
    return pstdev(x) * len(x) / sum(x) * 100


def measure(p, frame):
    size, quarter, rate, host, before, span, after, tasks = frame
    check(
        size in SIZES
        and type(quarter) is bool
        and len(tasks) == p * 4
        and 0 <= host < p
        and min(before, span, after) > 0,
        "frame",
    )
    demand = [size] * (p * 4)
    if quarter:
        demand[-1] //= 4
    slots = [[] for _ in range(p)]
    cpu_unit = []
    cpu_scan = []
    done = []
    for (w, a, b, c, n, total), d in zip(tasks, demand, strict=True):
        check(
            0 <= w < p
            and 0 <= a < b <= span
            and c > 0
            and n > 0
            and total == n * TOTAL,
            "task result",
        )
        check((b - a >= d * rate if rate else n == d), "incomplete scan")
        slots[w].append((a, b))
        cpu_unit.append(c / d)
        cpu_scan.append(c / n)
        done.append(n / d)
    offered = span * p
    arrivals = finish = intra = work = 0
    for group in slots:
        prev = 0
        for a, b in sorted(group):
            check(prev <= a, "overlap")
            if prev:
                intra += a - prev
            else:
                arrivals += a
            work += b - a
            prev = b
        finish += span - prev
    check(work + arrivals + intra + finish == offered, "loss identity")
    return {
        "mean_ns": work / len(tasks),
        "cpu_cv_pct": cv(cpu_unit),
        "cpu_per_scan_cv_pct": cv(cpu_scan),
        "throughput_ratio": sum(done) / len(done),
        "completed_cv_pct": cv(done),
        "slots_ns": (offered - work) / p,
        "arrival_ns": arrivals / p,
        "finish_ns": finish / p,
        "internal_ns": intra / p,
        "first_ns": min(t[1] for t in tasks),
        "return_ns": span - max(t[2] for t in tasks),
        "span_ns": span,
        "active": sum(bool(w) for w in slots),
        "equal": int(all(len(w) == 4 for w in slots)),
    }


def tables(d):
    check(
        d["source"] == digest(HERE / "scan.rs")
        and [(r["p"], r["rep"]) for r in d["runs"]] == design(),
        "run identity",
    )
    groups = defaultdict(list)
    for rec in d["runs"]:
        p, rep, rate = rec["p"], rec["rep"], rec["rate"]
        pilots = rec["pilots"]
        check([v[:3] for v in pilots] == [[2048, False, 0]] * 7 and rate > 0, "pilots")
        for f in pilots:
            measure(p, f)
        vals = sorted(t[2] - t[1] for v in pilots[2:] for t in v[-1])
        check(
            (vals[len(vals) // 2] + 1024) // 2048 == rate
            and [f[:3] for f in rec["rows"]] == sequence(rep, rate),
            "order or duration",
        )
        for f in rec["rows"]:
            n, last, r = f[:3]
            groups[p, n, last, "duration" if r else "fixed"].append(measure(p, f))
    table = {}
    for p in (1, 2, 4):
        table[str(p)] = {}
        for mode in ("fixed", "duration"):
            table[str(p)][mode] = {}
            for last in (False, True):
                axis = []
                for n in SIZES:
                    g = groups[p, n, last, mode]
                    check(len(g) == 12, "missing sample")
                    z = {k: median(v[k] for v in g) for k in g[0]}
                    z["iterations"] = n
                    z["equal_count"] = sum(v["equal"] for v in g)
                    z["slots_mad_ns"] = median(
                        abs(v["slots_ns"] - z["slots_ns"]) for v in g
                    )
                    check(not axis or z["mean_ns"] > axis[-1]["mean_ns"], "time axis")
                    axis.append(z)
                table[str(p)][mode]["quarter" if last else "full"] = axis
    a = table["4"]["fixed"]["full"]
    b = table["4"]["duration"]["full"]
    long = [
        i for i in range(len(SIZES)) if min(a[i]["mean_ns"], b[i]["mean_ns"]) > 64000
    ]
    check(len(long) >= 2, "missing long tasks")
    effect = {
        mode: {k: median(axis[i][k] for i in long) for k in axis[0]}
        for mode, axis in (("fixed", a), ("duration", b))
    }
    contrast = {
        k: effect["fixed"][k] > effect["duration"][k]
        for k in ("cpu_cv_pct", "slots_ns")
    }
    return {
        "raw": digest(RAW),
        "probe": d["probe"],
        "table": table,
        "iterations": [SIZES[i] for i in long],
        "long_equal_4T": effect,
        "increased": contrast,
    }


if __name__ == "__main__":
    out = tables(load(RAW))
    if len(sys.argv) > 1 and sys.argv[1] == "price":
        write(PRICE, out)
    check(read(PRICE) == out, "replay")
    print(out["iterations"], out["increased"])
    for k, v in out["long_equal_4T"].items():
        print(k, {a: round(b, 3) for a, b in v.items()})
