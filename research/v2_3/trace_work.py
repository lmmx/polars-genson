"""Route-aware Callgrind partitions and independent native scheduling witnesses."""

import json
import math
import os
import struct
import subprocess
import sys
from collections import defaultdict
from hashlib import sha256
from pathlib import Path
from tempfile import TemporaryDirectory

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "v2_2"))
import polars as pl
from stratified_sample import _load_all_rows, choose_slice_sizes, stratified_indices
from stratified_sample import differential_scale_counter as differential_scale_counter

DRIVER = Path(os.environ.get("CFAR_DRIVER", HERE / "target/release/examples/distill_driver"))
THREADS = (1, 2, 4)
STAGES = (
    "rows",
    "merge",
    "write_schema",
    "rewrite",
    "materialise",
    "reorder",
    "avro",
    "normalise",
    "parquet_read",
    "extract",
    "decode",
    "conform",
    "drop",
)


def digest(path):
    return sha256(Path(path).read_bytes()).hexdigest()


def check(condition, message):
    if not condition:
        raise ValueError(message)


def run(spec, path, p=1, runs=1, sched=None, prefix=(), parity=False, binary=DRIVER):
    cmd, col, mode, *extra = spec
    args = [*prefix, binary, cmd, path, col, mode]
    env = dict(os.environ, RAYON_NUM_THREADS=str(p), MIMALLOC_PURGE_DELAY="-1")
    env.pop("GENSON_PARALLEL", None)
    if cmd == "pipe":
        args.append(HERE / extra[0])
    elif extra:
        check(extra in (["parallel"], ["sequential"]), "bad route override")
        env["GENSON_PARALLEL"] = str(int(extra == ["parallel"]))
    if sched:
        args.extend(["--sched", sched])
    if parity:
        args.append("--hash")
    obj = json.loads(subprocess.check_output([*args, "--runs", str(runs)], env=env))
    check(obj["threads"] == p and len(obj["runs"]) == runs, "driver protocol mismatch")
    return obj


def schedule(path):
    header, sep, data = path.read_bytes().partition(b"\nend\n")
    lines = header.decode().splitlines()
    check(sep and lines[0] == "sched 1", "invalid schedule")
    fields = dict(
        line.split(" ", 1) for line in lines[1:] if not line.startswith(("meta ", "stage "))
    )
    meta = {k: v for _, k, v in (s.split() for s in lines if s.startswith("meta "))}
    stages = [s.split()[2] for s in lines if s.startswith("stage ")]
    check(tuple(stages) == STAGES and len(data) == int(fields["events"]) * 32, "bad event table")
    start, stop = int(meta["enter_ns"]), int(meta["exit_ns"])
    check(0 <= start < stop, "missing window")
    spans, tasks = defaultdict(list), defaultdict(list)
    for sid, kind, worker, tid, a, b, weight in struct.iter_unpack("<BBHIQQQ", data):
        check(
            sid < len(stages)
            and kind in (0, 3)
            and worker < int(fields["threads"])
            and start <= a <= b <= stop,
            "invalid interval",
        )
        name = stages[sid]
        if kind == 0:
            spans[name].append((a, b))
        else:
            tasks[name].append((a, b, worker, tid, weight))
    check(tasks.keys() <= spans.keys(), "orphan tasks")
    timeline = sorted(t for group in spans.values() for t in group)
    check(all(t[1] <= u[0] for t, u in zip(timeline, timeline[1:])), "overlapping stages")
    report = {}
    for name, intervals in spans.items():
        events = sorted(tasks[name])
        busy = end = work = 0
        workers = {}
        for a, b, worker, tid, weight in events:
            check(any(l <= a <= b <= r for l, r in intervals), "task outside stage")
            # Rayon can execute another force task while waiting at an inner join.
            # Count each worker-nanosecond once, even for nested intervals.
            work += max(0, b - max(workers.get(worker, 0), a))
            workers[worker] = max(workers.get(worker, 0), b)
            busy += max(0, b - max(end, a))
            end = max(end, b)
        span = sum(b - a for a, b in intervals)
        report[name] = dict(
            span=span,
            visits=len(intervals),
            tasks=len(events),
            work=work,
            nested=sum(b - a for a, b, *_ in events) - work,
            workers=len(workers),
            gap=span - busy,
            weight=sum(t[-1] for t in events),
        )
    return dict(
        stages=report,
        enter=start,
        window=stop - start,
        glue=stop - start - sum(s["span"] for s in report.values()),
    )


def capture(spec, path, p, runs=3):
    with TemporaryDirectory() as tmp:
        log = Path(tmp) / "run.sched"
        obj = run(spec, path, p, runs, log)
        return obj, schedule(log)


def slices(rows, spec):
    n = len(rows)
    check(n > 0, "empty input")
    sizes = list(choose_slice_sizes(n, sum(len(r.encode()) for r in rows), spec[0]))
    floor = 1
    if spec[0] != "pipe" and n >= 10 and "sequential" not in spec:
        floor = min(16, n)
    low = min(n, max(floor, sizes[0]))
    high = min(n, max(sizes[1], 2 * low))
    if high == low or n <= 16:
        return [n]
    return [low, high]


def materialize(rows, n, spec, directory):
    # Grow unrepresentative samples, never silently reuse old slice files.
    total = sum(len(r.encode()) for r in rows)
    while True:
        indices = stratified_indices(rows, n)
        sub = [rows[i] for i in indices]
        size = sum(len(r.encode()) for r in sub)
        skew = size * len(rows) / (n * total) - 1
        if abs(skew) <= 0.05:
            break
        n = min(len(rows), n * 2)
    path = directory / f"sample{n}.parquet"
    pl.DataFrame({spec[1]: sub}).write_parquet(path)
    return path, dict(
        rows=n,
        bytes=size,
        skew=skew,
        sha256=digest(path),
        indices_sha256=sha256(json.dumps(indices).encode()).hexdigest(),
    )


def partitions(text):
    """Sum non-overlapping client-request parts including all inter-stage glue."""
    result = defaultdict(lambda: defaultdict(int))
    visits = defaultdict(int)
    names = []
    for part in text.split("\npart: ")[1:]:
        fields = {}
        for line in part.splitlines():
            for key in ("desc: Trigger: ", "events: ", "totals: "):
                if line.startswith(key):
                    fields[key] = line[len(key) :]
        trigger = fields["desc: Trigger: "]
        name = (
            "tail"
            if trigger == "Program termination"
            else trigger.removeprefix("Client Request: cfar.")
        )
        names.append(name)
        check(name in (*STAGES, "glue", "end", "tail"), f"unexpected trigger {trigger}")
        events = fields["events: "].split()
        vals = list(map(int, fields["totals: "].split()))
        check(events[0] == "Ir" and 0 < len(vals) <= len(events), "missing costs")
        key = "glue" if name in ("end", "tail") else name
        visits[key] += 1
        for i, event in enumerate(events):
            result[key][event] += vals[i] if i < len(vals) else 0
    check(
        names[-2:] == ["end", "tail"]
        and names[:-2:2] == ["glue"] * ((len(names) - 2) // 2)
        and all(n in STAGES for n in names[1:-2:2]),
        "incomplete or nested phase markers",
    )
    return dict(result), dict(visits)


def profile(spec, path):
    with TemporaryDirectory() as tmp:
        raw = Path(tmp) / "profile"
        log = Path(tmp) / "vg.log"
        obj = run(
            spec,
            path,
            prefix=[
                "valgrind",
                "--tool=callgrind",
                "--combine-dumps=yes",
                "--collect-atstart=no",
                "--cache-sim=yes",
                "--branch-sim=yes",
                "--D1=32768,8,64",
                "--LL=262144,8,64",
                f"--callgrind-out-file={raw}",
                f"--log-file={log}",
            ],
        )
        counts, visits = partitions(raw.read_text(errors="replace"))
        lines = log.read_text().splitlines()
        events = next(s.split("Events    :")[1].split() for s in lines if "Events    :" in s)
        totals = next(s.split("Collected :")[1].split() for s in lines if "Collected :" in s)
        for i, event in enumerate(events):
            check(
                sum(c[event] for c in counts.values())
                == (int(totals[i]) if i < len(totals) else 0),
                "counter conservation failed: " + event,
            )
        return obj, counts, visits


def verify_route(spec, n, counts, visits, schedules):
    for p, schedule_log in schedules.items():
        stages = schedule_log["stages"]
        check(
            set(counts) == set(stages) | {"glue"}
            and all(visits[k] == v["visits"] for k, v in stages.items()),
            "phase mismatch",
        )
        if spec[0] != "pipe":
            parallel = "parallel" in spec or ("sequential" not in spec and n >= 10)
            check(
                parallel == ("merge" in stages), "unexpected inference route or interned fallback"
            )
            check(not parallel or counts["merge"]["Ir"] > 0, "missing merge")
            expected = math.ceil(n / math.ceil(n / (4 * int(p)))) if parallel else 0
            check(stages["rows"]["tasks"] == expected, "missing row tasks")
        else:
            check("merge" not in stages and "rows" not in stages, "unexpected inference")
        for stage in ("decode", "conform"):
            if spec[0] != "infer":
                check(
                    stages[stage]["tasks"] == math.ceil(n / math.ceil(n / (4 * int(p)))),
                    "missing pipeline tasks",
                )


def trace_sample(spec, path, info):
    obj, counts, visits = profile(spec, path)
    schedules = {}
    for p in THREADS:
        witness, schedules[str(p)] = capture(spec, path, p)
        check(
            obj["rows"] == witness["rows"] == info["rows"]
            and obj["bytes"] == witness["bytes"] == info["bytes"],
            "slice mismatch",
        )
        check(obj.get("schema_hash") == witness.get("schema_hash"), "schema mismatch")
    verify_route(spec, info["rows"], counts, visits, schedules)
    return dict(
        **info, counts=counts, visits=visits, sched=schedules, schema_hash=obj.get("schema_hash")
    )


def distill(spec, path, limit=None):
    if spec[0] == "infer":
        rows = _load_all_rows(str(path), spec[1], 2**63 - 1)
    else:
        column = pl.read_parquet(path, columns=[spec[1]])[spec[1]]
        check(
            not column.null_count(),
            "nullable pipeline requires separate physical and inference counts",
        )
        rows = column.to_list()
    if limit is not None:
        check(0 < limit <= len(rows), "invalid full_limit")
        rows = rows[:limit]
    sizes = slices(rows, spec)
    lengths = [len(row.encode()) for row in rows]
    chunks = {}
    for p in THREADS:
        step = math.ceil(len(rows) / (4 * p))
        chunks[str(p)] = [sum(lengths[i : i + step]) for i in range(0, len(rows), step)]
    samples = []
    with TemporaryDirectory() as tmp:
        for n in sizes:
            if samples:
                if samples[-1]["rows"] == len(rows):
                    break
                n = min(len(rows), max(n, 2 * samples[-1]["rows"]))
            sub, info = materialize(rows, n, spec, Path(tmp))
            samples.append(trace_sample(spec, sub, info))
    return dict(
        spec=spec,
        sha256=digest(path),
        driver=digest(DRIVER),
        schema_sha256=digest(HERE / spec[3]) if spec[0] == "pipe" else None,
        rows=len(rows),
        bytes=sum(lengths),
        chunks=chunks,
        samples=samples,
    )
