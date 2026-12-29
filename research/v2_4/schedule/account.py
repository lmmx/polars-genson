"""Check stage, fork, task, time and control inventories, then partition the call."""

import itertools
from collections import defaultdict
from math import ceil
from statistics import median

STAGES = ["rows", "merge", "write_schema", "rewrite", "materialise", "reorder", "avro"]


def require(condition, label):
    if not condition:
        raise ValueError(label)


def union(intervals):
    end = total = 0
    for a, b in sorted(intervals):
        require(0 <= a <= b, "bad interval")
        total += max(0, b - max(a, end))
        end = max(end, b)
    return total


def occupancy(tasks, p):
    """Nested events on one worker consume only their outer union."""
    by_worker = defaultdict(list)
    cpu = defaultdict(list)
    peak = 0
    intervals = []
    for a, b, i, _, w, c, d in tasks:
        by_worker[w].append((a, b))
        cpu[w].append((c, d))
        intervals.append((a, b))
        peak = max(peak, b - a)
    for w, records in by_worker.items():
        require(0 <= w < p, "worker outside pool")
        stack = []
        for start, end in sorted(records, key=lambda t: (t[0], -t[1])):
            while stack and start >= stack[-1]:
                stack.pop()
            require(not stack or end <= stack[-1], "crossing worker intervals")
            stack.append(end)
    busy = union(intervals)
    occupied = sum(map(union, by_worker.values()))
    require(busy <= occupied <= busy * p, "task capacity")
    return {
        "work": occupied,
        "cpu": sum(map(union, cpu.values())),
        "busy": busy,
        "capacity_loss": busy * p - occupied,
        "max_task": peak,
        "workers": len(by_worker),
        "nested": sum(b - a for a, b in intervals) - occupied,
    }


def inventory(sample, n, chunk, duplicates=None):
    p = sample["p"]
    require(len(sample["events"]) == p and p in (1, 2, 4), "wrong pool")
    require(len(sample["walls"]) == 10, "wrong run count")
    require(sample["clock"] in (1, 2), "bad capture mode")
    require(n > 0 and chunk > 0, "bad shape")
    for a, b, c, d, cpu in sample["walls"]:
        require(0 <= a <= b < c <= d and cpu > 0, "bad call")
    events = defaultdict(list)
    for worker, table in enumerate(sample["events"]):
        for stage, first, count, start, end, ca, cb in table:
            require(
                b <= start <= end <= c
                and 0 <= ca <= cb
                and (sample["clock"] == 2) == bool(ca) == bool(cb)
                and first >= 0
                and count >= 0,
                "bad event",
            )
            events[stage].append((start, end, first, count, worker, ca, cb))
    names = set(STAGES) | {"parse", "fork", "force"}
    if duplicates is not None:
        names |= {"kept", "retire"}
    require(set(events) == names, "unexpected or missing stage")
    for group in events.values():
        group.sort()
    require(all(len(events[s]) == 1 for s in STAGES), "stage visits")
    stages = {s: events[s][0] for s in STAGES}
    require(
        all(stages[s][1] <= stages[t][0] for s, t in itertools.pairwise(STAGES)),
        "stage order",
    )
    host = stages["merge"][4]
    require(all(stages[s][4] == host for s in STAGES), "stage owner")
    step = ceil(n / (4 * p))
    expected = [(i, min(step, n - k)) for i, k in enumerate(range(0, n, step))]
    require(sorted((t[2], t[3]) for t in events["parse"]) == expected, "parse coverage")
    require(
        all(
            stages["rows"][0] <= t[0] <= t[1] <= stages["rows"][1]
            for t in events["parse"]
        ),
        "parse outside stage",
    )
    forces = sorted(events["force"], key=lambda x: x[2])
    require(
        [(x[2], x[3]) for x in forces] == [(i, 1) for i in range(len(forces))],
        "force task coverage",
    )
    forks = events["fork"]
    require(len(forks) == ceil(n / chunk), "missing fork, including empty")
    prev = stages["merge"][0]
    offset = 0
    launch = ret = gaps = busy = 0
    lower = 0.0
    for lo, hi, first, count, w, *_ in forks:
        require(
            prev <= lo <= hi <= stages["merge"][1] and first == offset and w == host,
            "misplaced fork",
        )
        group = forces[first : first + count]
        require(
            len(group) == count and all(lo <= t[0] <= t[1] <= hi for t in group),
            "task outside fork",
        )
        occ = occupancy(group, p)
        pre = min([t[0] for t in group], default=lo) - lo
        tail = hi - max([t[1] for t in group], default=hi)
        launch += pre
        ret += tail
        busy += occ["busy"]
        gaps += hi - lo - pre - tail - occ["busy"]
        lower += max(occ["max_task"], occ["work"] / p)
        offset += count
        prev = hi
    require(offset == len(forces), "orphan force")
    rows = occupancy(events["parse"], p)
    merge = occupancy(forces, p)
    require(busy == merge["busy"], "double-counted fork")
    spans = {k: t[1] - t[0] for k, t in stages.items()}
    out = {
        "wall": d - a,
        "process_cpu": cpu,
        "install_in": b - a,
        "install_out": d - c,
        "glue": c - b - sum(spans.values()),
        "other": sum(v for k, v in spans.items() if k not in ("rows", "merge")),
        "rows": spans["rows"],
        "row_tasks": len(events["parse"]),
        "rows_gap": spans["rows"] - rows["busy"],
        "merge": spans["merge"],
        "force_tasks": len(forces),
        "force_remote": sum(t[4] != host for t in forces),
        "forks": len(forks),
        "empty": sum(not t[3] for t in forks),
        "fork_entry": launch,
        "fork_exit": ret,
        "fork_gap": gaps,
        "fork_span": busy + launch + ret + gaps,
        "global_ideal": merge["work"] / p,
        "grouped_bound": lower,
        "ordered": spans["merge"] - (busy + launch + ret + gaps),
    }
    for part, metrics in (("parse", rows), ("force", merge)):
        out.update({f"{part}_{k}": v for k, v in metrics.items()})
    require(
        out["wall"]
        == sum(
            out[s]
            for s in ("install_in", "install_out", "glue", "other", "rows", "merge")
        )
        and out["merge"] == out["ordered"] + out["fork_span"]
        and out["fork_span"] * p
        == out["force_work"] + out["force_capacity_loss"] + p * (gaps + launch + ret)
        and all(x >= 0 for x in out.values()),
        "occupancy or call conservation",
    )
    if duplicates is not None:
        kept = {x[2] for x in events["kept"]}
        retire = events["retire"]
        require(
            len(kept) == len(events["kept"]) == len(forces) - duplicates
            and len(retire) == len(forks)
            and all(x[4] == host for x in events["kept"]),
            "duplicate count",
        )
        require(
            all(
                0 <= t[2] < len(forces)
                and t[3] == 1
                and forces[t[2]][1] <= t[0] <= t[1] <= stages["merge"][1]
                for t in events["kept"]
            ),
            "kept builder without active force",
        )
        for i, (group, drop) in enumerate(zip(forks, retire)):
            limit = forks[i + 1][0] if i + 1 < len(forks) else stages["merge"][1]
            start, end = group[2], group[2] + group[3]
            require(
                group[1] <= drop[0] <= drop[1] <= limit
                and drop[2] == start
                and drop[3] == sum(j not in kept for j in range(start, end))
                and drop[4] == host,
                "duplicate boundary",
            )
        out.update(
            retire=sum(t[1] - t[0] for t in retire),
            retire_cpu=sum(t[6] - t[5] for t in retire),
            duplicates=duplicates,
            remote=sum(t[4] != host and t[2] not in kept for t in forces),
        )
        require(out["retire"] <= out["ordered"], "destructor coverage")
    if sample["clock"] == 1:
        for key in ("force_cpu", "parse_cpu", "retire_cpu"):
            if key in out:
                out[key] = None
    return out


def steady(sample):
    # Drop first two warmups. Last sample is instrumented separately.
    return median(d - a for a, _, _, d, _ in sample["walls"][2:-1])
