"""Run one stage from the repository root. Save raw measurements without overwriting."""

import concurrent.futures
import json
import os
from pathlib import Path
import subprocess
import sys
import time

from build import S1, L1
from panel import panels, locate, WATCH

base = Path(sys.argv[1]).resolve()
stage = sys.argv[2]
out = base / "runs"
out.mkdir(exist_ok=True)
env = dict(os.environ, GENSON_IN_PLACE="1")
env.pop("GENSON_PARALLEL", None)
env.pop("GENSON_STREAM_DECODE", None)
arms = (S1[:8], L1[:8])
cells, _, slices = panels()


def one(cell, arm, action):
    path = locate(base, cell)
    name = cell["name"]
    kind = "alloc" if action == "alloc" else "plain"
    cmd = [base / f"{kind}-{arm}", path, cell["col"], cell["mode"], str(cell["t"]), action]
    if cell.get("limit"):
        cmd.append(str(cell["limit"]))
    if action == "cg":
        log = out / f"{name}-{arm}.out"
        cmd = [
            "valgrind",
            "--tool=callgrind",
            "--cache-sim=yes",
            "--branch-sim=yes",
            "--collect-atstart=no",
            "--toggle-collect=*infer_window*",
            f"--callgrind-out-file={log}",
        ] + cmd
    r = subprocess.run(
        ["taskset", "-c", env.get("CPUS", "0-3"), *cmd], env=env, capture_output=True, text=True
    )
    if r.returncode or "panicked" in r.stderr or (action != "cg" and r.stderr):
        raise RuntimeError((cmd, r.returncode, r.stderr[:2048]))
    data = json.loads(r.stdout)
    if action == "cg":
        lines = log.read_text(errors="replace").splitlines()

        def values(field):
            return next(s.split(":", 1)[1].split() for s in lines if s.startswith(field + ":"))

        events = dict(zip(values("events"), map(int, values("summary")), strict=True))
        assert events["Ir"] > 0 and (events["Bcm"] + events["Bim"]) > 0
        data["events"] = events
    if action != "cg":
        assert data["rows"] == cell["rows"] and data["bytes"] == cell["bytes"], (name, data)
        assert data["hashes"] == cell["hashes"][int(action != "check") :], (name, data, cell["hashes"])
    return data


def collect(cell):
    t, name = cell["t"], cell["name"]
    dest = out / f"{stage}-{name}-{t}.json"
    if not locate(base, cell).is_file():
        print("MISSING", name, t, flush=True)
        assert name in ("adv_shuffled_order", "adv_shuffled_500")
        return
    if dest.exists():
        return
    if stage == "wall":
        actions = ["alloc"] + ["wall"] * cell["rounds"]
    elif stage == "control":
        actions = ["alloc" if name == "churn_records" else "wall"] * 6
    else:
        assert stage in ("check", "cg")
        actions = [stage]
    results = []
    begin = time.monotonic()
    for action in actions:
        idx = sum(r["action"] == action for r in results) // 2
        for arm in arms[:: (-1) ** idx]:
            data = one(cell, arm, action)
            results.append(dict(arm=arm, action=action, pair=idx, **data))
    if stage == "cg":
        assert results[0]["hashes"] == results[1]["hashes"]
    with dest.open("x") as f:
        json.dump(results, f, separators=(",", ":"))
    print(stage, name, t, round(time.monotonic() - begin, 2), flush=True)


if not __debug__:
    raise SystemExit("Run with Python assertions enabled")

if stage == "cg":
    with concurrent.futures.ThreadPoolExecutor(2) as pool:
        list(pool.map(collect, slices))
elif stage == "check":
    with concurrent.futures.ThreadPoolExecutor(2) as pool:
        list(pool.map(collect, cells))
else:
    assert stage in ("wall", "control")
    for case in cells:
        if stage == "control" and (case["name"], case["t"]) not in WATCH | {("churn_records", 4)}:
            continue
        collect(case)
