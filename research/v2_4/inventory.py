"""Route-independent evidence requirements for scheduled and simulated work."""

import math
import struct
from collections import defaultdict
from pathlib import Path
from tempfile import TemporaryDirectory

from common import P, REC, STAGES, check, run
from trace_work import schedule

ABSENT = 2**64 - 1
INFER = {
    "default_ndjson",
    "default_avro",
    "map_labels",
    "labels_forced",
    "map_descriptions",
    "descriptions_forced",
    "sitelinks_forced",
    "map_aliases",
    "claims_infer",
    "claims_cold_pipe",
    "default_cold_pipe",
    "hetero_avro",
    "unify_maps",
}


def expected(spec, n):
    cmd, _, mode, *args = spec
    check(n > 0 and cmd in {"infer", "pipe", "cold_pipe"}, "unknown command")
    check(
        (cmd == "pipe" and mode == "map_labels_pipe" and args == ["labels.avsc"])
        or (
            cmd == "infer"
            and mode in INFER
            and args in ([], ["sequential"], ["parallel"])
        )
        or (cmd == "cold_pipe" and mode in INFER - {"default_ndjson"} and not args),
        "unsupported configuration",
    )
    route = "known"
    active = []
    if cmd != "infer":
        active += ["parquet_read", "extract"]
    if cmd != "pipe":
        active.append("rows")
        route = "sequential"
        if args == ["parallel"] or (not args and n >= 10):
            active.append("merge")
            route = "forced" if mode.endswith("_forced") else "interned"
        active += ["write_schema", "rewrite", "materialise", "reorder"]
        if mode != "default_ndjson":
            active.append("avro")
    if cmd != "infer":
        active += ["decode", "conform", "drop"]
    status = {s: "work" if s in active else "not_on_route" for s in STAGES}
    status["glue"] = "work"
    if "extract" in active and "claims" not in mode:
        status["extract"] = "empty_marker"
    if "decode" in active:
        status["normalise"] = "inside_decode"
    return route, active, status


def witness(spec, path, p, runs=1, calibration=False):
    """Validate the interval file before erasing durations and worker placement."""
    with TemporaryDirectory() as tmp:
        log = Path(tmp) / "events"
        obj = run(spec, path, p, runs, log, binary=REC)
        parsed = schedule(log)
        header, data = log.read_bytes().split(b"\nend\n", 1)
    lines = header.decode().splitlines()
    check(f"threads {p}" in lines, "wrong pool")
    (planned,) = [int(x.split()[2]) for x in lines if x.startswith("meta read_parts ")]
    tasks = defaultdict(list)
    order = []
    for sid, kind, _, tid, _, _, weight in struct.iter_unpack("<BBHIQQQ", data):
        name = STAGES[sid]
        if kind == 0:
            order.append(name)
        else:
            tasks[name].append((tid, weight))
    out = {}
    for name, obs in parsed["stages"].items():
        ids = sorted(tasks[name])
        check(
            [k for k, _ in ids] == list(range(obs["tasks"])), "duplicate or lost tasks"
        )
        weights = [w for _, w in ids]
        if name == "merge":
            check(all(w == 1 for w in weights), "force task weight")
            weights = []  # multiplicity and expanded structural weights are in census
        out[name] = dict(
            visits=obs["visits"],
            tasks=obs["tasks"],
            weight=obs["weight"],
            weights=weights,
        )
    identity = {k: obj[k] for k in ("rows", "bytes", "schema_hash") if k in obj}
    top = dict(order=order, read_parts=planned, stages=out, **identity)
    if calibration:
        return top, parsed
    return top


def verify(spec, sample, counters=True, *, calibration=False):
    n, size = sample["rows"], sample["bytes"]
    route, active, status = expected(spec, n)
    check(status == sample["inventory"], "bad stage inventory")
    check(set(sample["sched"]) == set(P), "missing thread count")
    c = sample.get("census")
    check(c is not None or calibration, "missing structural census")
    if c is not None:
        from merge.census import validate

        validate(c)
        check(
            c["route"] == route
            and c["rows"] == n
            and c["bytes"] == size
            and c["threads"] == 1
            and c.get("schema_hash") == sample.get("schema_hash"),
            "census mismatch",
        )
    if route == "forced" and c is None:
        check(
            sample["sched"]["1"]["stages"]["merge"]["tasks"] > 0, "empty force control"
        )
    for p, plan in sample["sched"].items():
        check(
            plan["order"] == active and set(plan["stages"]) == set(active),
            "stage coverage",
        )
        check(
            plan["rows"] == n
            and plan["bytes"] == size
            and plan.get("schema_hash") == sample.get("schema_hash"),
            "schedule identity",
        )
        step = math.ceil(n / (4 * int(p)))
        nt = math.ceil(n / step)
        parts = plan["read_parts"]
        if "parquet_read" in active:
            check(parts == 0 or 2 <= parts <= 4 * int(p), "read plan")
        else:
            check(parts == ABSENT, "unexpected read plan")
        slim = (
            plan["stages"]["decode"]["weight"] if status["extract"] == "work" else size
        )
        for name, phase in plan["stages"].items():
            check(phase["visits"] == 1, "repeated marker")
            count, weight = 0, 0
            if name == "parquet_read":
                count, weight = parts, n if parts else 0
            if name == "extract" and status[name] == "work":
                count, weight = nt, size
            if name == "decode" or (name == "rows" and route != "sequential"):
                count, weight = nt, slim
            if name == "conform":
                count, weight = nt, n
            if name == "merge" and route == "forced":
                count = weight = (
                    c["distinct"]
                    if c
                    else sample["sched"]["1"]["stages"]["merge"]["tasks"]
                )
            check(
                (count, weight) == (phase["tasks"], phase["weight"]),
                f"{name} task loss",
            )
            ws = phase["weights"]
            if name == "conform":
                check(
                    ws == [min(step, n - i) for i in range(0, n, step)],
                    "conform partition",
                )
            if (
                count
                and name in {"rows", "decode", "extract"}
                and (name == "extract" or status["extract"] != "work")
                and "chunks" in sample
            ):
                check(ws == sample["chunks"][p], "different chunk weights")
            if name == "merge":
                check(not ws, "unexpected force weights")
            else:
                check(
                    len(ws) == count
                    and sum(ws) == weight
                    and all(type(w) is int and w > 0 for w in ws),
                    f"{name} weights",
                )
    if counters:
        counts, visits = sample["counts"], sample["visits"]
        check(
            sample["order"] == active and set(counts) == {*active, "glue"},
            "counter coverage",
        )
        check(
            visits == dict.fromkeys(active, 1) | {"glue": len(active) + 2},
            "marker coverage",
        )
        check(
            all(type(v["Ir"]) is int and v["Ir"] > 0 for v in counts.values())
            and sum(v["Ir"] for v in counts.values()) == sample["total_ir"],
            "Ir conservation",
        )
    return route
