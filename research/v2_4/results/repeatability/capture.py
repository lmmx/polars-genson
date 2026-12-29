"""One process at a time. Keep warm-ups, all calls and all observer events."""

import fcntl
import gzip
import json
import os
import platform
import subprocess
import time
from pathlib import Path

from design import (
    BINS,
    HOLD,
    SIZE,
    P,
    check,
    digest,
    encode,
    inventory,
    plan_hash,
    schedule,
)


def examples():
    return Path(os.environ["CARGO_TARGET_DIR"]).resolve() / "release" / "examples"


def binaries():
    return {b: digest(examples() / b) for b in BINS}


def read_config(part):
    path = Path("/sys/fs/cgroup") / part
    return path.read_text().strip() if path.exists() else None


def host():
    return {
        "kernel": platform.release(),
        "machine": platform.machine(),
        "model": next(
            x.split(":", 1)[1].strip()
            for x in Path("/proc/cpuinfo").read_text().splitlines()
            if x.startswith("model name")
        ),
        "allowed": sorted(os.sched_getaffinity(0)),
        "cpu_max": read_config("cpu.max"),
        "mimalloc_purge_delay": "-1",
        "rayon": "explicit P per process",
        "GENSON_PARALLEL": None,
    }


def status():
    return {
        "utc_ns": time.time_ns(),
        "cpu_stat": read_config("cpu.stat"),
        "load": os.getloadavg(),
        "monotonic_ns": time.monotonic_ns(),
    }


def run_one(job, src, files):
    name, p, mode, _, _, traced, pools = job
    file = src / files[name]["file"]
    copies = 2 if mode == "warm" else 1
    binary = examples() / BINS[traced]
    env = dict(os.environ, MIMALLOC_PURGE_DELAY="-1", RAYON_NUM_THREADS=str(p))
    env.pop("GENSON_PARALLEL", None)
    args = [binary, str(p), file, str(copies), *[q for _, q in pools]]
    start = time.monotonic_ns()
    proc = subprocess.Popen(args, env=env, stdout=subprocess.PIPE)
    data, _ = proc.communicate()
    end = time.monotonic_ns()
    check(proc.returncode == 0, f"failed job {job}")
    result = json.loads(data)
    check(result["pid"] == proc.pid, "launch identity")
    return [job, start, end, result]


def capture(phase, src, path, binding):
    files = inventory()
    names = HOLD if phase == "confirmation" else SIZE
    actual = {n: digest(src / files[n]["file"]) for n in names}
    check(all(actual[n] == files[n]["sha256"] for n in names), "input drift")
    check(not path.exists(), "immutable capture")
    partial = path.with_suffix(".inprogress")
    with open(Path(os.environ.get("AA_MUTEX", "/tmp/cfar24.lock")), "a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        plan = schedule(phase)
        meta = {
            "phase": phase,
            "binding": binding,
            "binaries": binaries(),
            "host": host(),
            "plan": plan_hash(phase),
            "files": actual,
            "start": status(),
        }
        epochs = []
        # The exclusive progress file also preserves partial evidence if interrupted.
        with partial.open("xb") as log:
            log.write(encode(meta) + b"\n")
            for i, jobs in enumerate(plan):
                jobs_out = []
                for job in jobs:
                    result = run_one(job, src, files)
                    log.write(encode(result) + b"\n")
                    jobs_out.append(result)
                epochs.append({"jobs": jobs_out, "end": status()})
                log.flush()
                print(phase, i + 1, "/", len(plan), "epochs", flush=True)
        check(
            all(actual[n] == digest(src / files[n]["file"]) for n in names)
            and binaries() == meta["binaries"]
            and host() == meta["host"],
            "run drift",
        )
        with path.open("xb") as stream:
            stream.write(
                gzip.compress(
                    encode({"meta": meta, "epochs": epochs}), compresslevel=6, mtime=0
                )
            )
        partial.unlink()


def check_proc(job, result, f):
    _, p, mode, _, _, traced, pools = job
    copies = 1 if mode == "fresh" else 2
    check(
        p in P
        and result["threads"] == p
        and result["pid"] > 0
        and result["copies"] == copies
        and result["sizes"] == [f["rows"], f["bytes"]]
        and result["traced"] is traced
        and len(pools) == len(result["pools"]),
        "configuration",
    )
    worker_ids = set()
    last = 0
    for (_, order), (workers, calls, clocks) in zip(
        pools, result["pools"], strict=True
    ):
        check([w[0] for w in workers] == list(range(p)), "worker count")
        for _, worker in workers:
            check(worker not in worker_ids, "worker reused")
            worker_ids.add(worker)
        check(len(clocks) == (p if traced else 0), "observer coverage")
        check(len(order) == len(calls), "missing calls")
        for pos, (slot, start, end, cpu, schema) in zip(order, calls, strict=True):
            check(
                slot == int(pos)
                and last <= start < end
                and cpu > 0
                and schema == f["schema"],
                "order, timing or output change",
            )
            last = end


def unpack(path, phase, binding, lock):
    data = json.loads(gzip.decompress(path.read_bytes()))
    meta = data["meta"]
    files = lock["inputs"]
    names = HOLD if phase == "confirmation" else SIZE
    check(
        meta["phase"] == phase
        and meta["binding"] == binding
        and meta["plan"] == plan_hash(phase) == lock["schedules"][phase]
        and meta["files"] == {n: files[n]["sha256"] for n in names}
        and meta["host"] == lock["host"]
        and meta["binaries"] == lock["binaries"],
        "provenance",
    )
    last = meta["start"]["monotonic_ns"]
    groups = []
    epochs = data["epochs"]
    check(len(epochs) == len(schedule(phase)), "lost epoch")
    pids = set()
    for plan, batch in zip(schedule(phase), epochs, strict=True):
        check(len(plan) == len(batch["jobs"]), "lost process")
        for expected, (job, start, end, result) in zip(
            plan, batch["jobs"], strict=True
        ):
            check(job == expected and last <= start < end, "schedule or clock")
            last = end
            check(result["pid"] not in pids, "duplicate PID")
            pids.add(result["pid"])
            check_proc(job, result, files[job[0]])
            groups.append((job, result["pools"]))
        check(last <= batch["end"]["monotonic_ns"], "unclosed epoch")
        last = batch["end"]["monotonic_ns"]
    return groups, meta["start"], epochs[-1]["end"]
