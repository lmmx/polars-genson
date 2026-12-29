"""M1 Wave 1 runner: plumbing/canary calibration, freeze lock, serial capture, and verification."""

import argparse
import fcntl
import gzip
import json
import os
import platform
import statistics
import subprocess
import time
from pathlib import Path

from m1_design import (
    BASE_COMMIT,
    BINS,
    DEV_SOURCES,
    HERE,
    LIB_COMMIT,
    PLUMBING_SOURCE,
    ROOT,
    VERSION,
    canary_checksum,
    check,
    compute_canary_table,
    digest,
    encode,
    inventory,
    plan_hash,
    read_json,
    schedule,
)

RECORDS = HERE / "records"
LOCK_FILE = RECORDS / "freeze_m1.json"


def examples_dir() -> Path:
    return Path(os.environ["CARGO_TARGET_DIR"]).resolve() / "release" / "examples"


def binaries() -> dict:
    ex = examples_dir()
    return {b: digest(ex / b) for b in BINS}


def read_cgroup(part: str):
    p = Path("/sys/fs/cgroup") / part
    return p.read_text().strip() if p.exists() else None


def host_info() -> dict:
    return {
        "kernel": platform.release(),
        "machine": platform.machine(),
        "model": next(
            line.split(":", 1)[1].strip()
            for line in Path("/proc/cpuinfo").read_text().splitlines()
            if line.startswith("model name")
        ),
        "allowed": sorted(os.sched_getaffinity(0)),
        "cpu_max": read_cgroup("cpu.max"),
        "thp": Path("/sys/kernel/mm/transparent_hugepage/enabled").read_text().strip()
        if Path("/sys/kernel/mm/transparent_hugepage/enabled").exists()
        else None,
    }


def status() -> dict:
    return {
        "utc_ns": time.time_ns(),
        "monotonic_ns": time.monotonic_ns(),
        "load": os.getloadavg(),
        "cpu_stat": read_cgroup("cpu.stat"),
    }


def run_job(job: dict, data_dir: Path, inv: dict):
    ex = examples_dir()
    bpath = str(ex / job["bin"])
    file_path = str(data_dir / inv[job["src"]]["file"]) if job["copies"] > 0 else ""
    spec = {
        "p": job["p"],
        "file": file_path,
        "copies": job["copies"],
        "canary_iters": job["canary_iters"],
        "direct_1t": job["direct_1t"],
        "pin_mode": job["pin_mode"],
        "pools": job["pools"],
    }
    cmd = [bpath, json.dumps(spec, separators=(",", ":"))]
    if job.get("aslr_off"):
        cmd = ["setarch", platform.machine(), "-R", *cmd]
    env = dict(
        os.environ,
        RAYON_NUM_THREADS=str(job["p"]),
        OPENBLAS_NUM_THREADS="1",
        OMP_NUM_THREADS="1",
        **job.get("env", {}),
    )
    env.pop("GENSON_PARALLEL", None)
    t0 = time.monotonic_ns()
    proc = subprocess.Popen(cmd, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    out, err = proc.communicate()
    t1 = time.monotonic_ns()
    check(proc.returncode == 0, f"job failed ({proc.returncode}): {err.decode()}")
    res = json.loads(out)
    check(res["pid"] > 0 and res["threads"] == job["p"], "bad process response")
    verify_job_result(job, res, inv)
    return {"job": job, "start_ns": t0, "end_ns": t1, "res": res}


def verify_job_result(job: dict, res: dict, inv: dict):
    p = job["p"]
    f = inv[job["src"]]
    expected_schema = f["schema"]
    expected_canary = (
        canary_checksum(p, job["canary_iters"]) if job["canary_iters"] > 0 else None
    )
    check(res["copies"] == job["copies"], "copies mismatch")
    check(res["direct_1t"] is job["direct_1t"], "direct_1t mismatch")
    check(res["pin_mode"] == job["pin_mode"], "pin_mode mismatch")
    if job["copies"] > 0:
        check(res["sizes"] == [f["rows"], f["bytes"]], "sizes mismatch")
    check(len(res["pools"]) == len(job["pools"]), "pool count mismatch")

    seen_tids = set()
    last_ns = 0
    allowed = res["allowed_cpus"]
    for cmds, pool_rec in zip(job["pools"], res["pools"], strict=True):
        workers = pool_rec["workers"]
        check([w["idx"] for w in workers] == list(range(p)), "worker index mismatch")
        for w in workers:
            check(w["tid"] not in seen_tids, "worker thread reused across pools")
            seen_tids.add(w["tid"])
            # Verify pinning took effect if requested
            pm = job["pin_mode"]
            if pm != "none":
                exp_cpu = {
                    "same": allowed[0],
                    "split": allowed[1 % len(allowed)],
                    "distinct": allowed[(w["idx"] + 1) % len(allowed)],
                    "collide": allowed[1 % len(allowed)],
                    "share_main": allowed[w["idx"] % len(allowed)],
                }[pm]
                check(
                    w["cpu_before"] == exp_cpu and w["cpu_after"] == exp_cpu,
                    f"pinning failed: mode={pm} w={w['idx']} got {w['cpu_before']}/{w['cpu_after']} exp {exp_cpu}",
                )
        calls = pool_rec["calls"]
        check(len(calls) == len(cmds), "call count mismatch")
        for cmd, (kind, a, b, cpu, h) in zip(cmds, calls, strict=True):
            check(kind == cmd[0] and last_ns <= a < b and cpu > 0, "clock/order error")
            if kind == 2:
                check(h == expected_canary, f"canary checksum mismatch {h} != {expected_canary}")
            else:
                check(h == expected_schema, f"schema hash mismatch {h} != {expected_schema}")
            last_ns = b
        any_cap = res["traced"] and any(c[3] > 0 for c in cmds)
        check(len(pool_rec["clocks"]) == (p if any_cap else 0), "clock vector length")


def calibrate_plumbing(data_dir: Path):
    """Run plumbing smoke checks and canary calibration strictly on channel/plain."""
    inv = inventory()
    chan_file = data_dir / inv[PLUMBING_SOURCE]["file"]
    check(digest(chan_file) == inv[PLUMBING_SOURCE]["sha256"], "channel sha256 drift")

    # 1. Smoke test all 4 binaries + pin modes + ASLR-off + traced toggles on channel/plain
    smoke_jobs = [
        {"bin": "m1_bare", "src": PLUMBING_SOURCE, "p": 1, "copies": 1, "canary_iters": 0,
         "direct_1t": False, "pin_mode": "same", "env": {"MIMALLOC_PURGE_DELAY": "-1"},
         "aslr_off": True, "pools": [[[0, 0, 0, 0, 0, 0]] * 4]},
        {"bin": "m1_sync_bare", "src": PLUMBING_SOURCE, "p": 1, "copies": 1, "canary_iters": 0,
         "direct_1t": True, "pin_mode": "split", "env": {"MIMALLOC_PURGE_DELAY": "-1"},
         "aslr_off": False, "pools": [[[0, 0, 0, 0, 0, 0]] * 4]},
        {"bin": "m1_sysalloc", "src": PLUMBING_SOURCE, "p": 2, "copies": 1, "canary_iters": 0,
         "direct_1t": False, "pin_mode": "distinct", "env": {"MIMALLOC_PURGE_DELAY": "-1"},
         "aslr_off": False, "pools": [[[0, 0, 0, 0, 0, 0]] * 4]},
        {"bin": "m1_traced", "src": PLUMBING_SOURCE, "p": 4, "copies": 1, "canary_iters": 128,
         "direct_1t": False, "pin_mode": "share_main", "env": {"MIMALLOC_PURGE_DELAY": "-1"},
         "aslr_off": False,
         "pools": [[
             [0, 0, 0, 0, 0, 0],
             [0, 0, 0, 1, 0, 0],
             [0, 0, 1, 2, 1, 1],
             [0, 500, 0, 2, 0, 2],
             [2, 0, 0, 2, 0, 0],
         ]]},
    ]
    for sj in smoke_jobs:
        run_job(sj, data_dir, inv)
    print("All 4 binaries + pin modes + ASLR-off + toggles passed channel/plain smoke test!")

    # 2. Calibrate canary iteration counts purely from channel/plain 1T and scan(2048) 1T
    chan_walls = []
    scan_walls = []
    for _ in range(5):
        r_ch = run_job(
            {"bin": "m1_bare", "src": PLUMBING_SOURCE, "p": 1, "copies": 1,
             "canary_iters": 0, "direct_1t": False, "pin_mode": "none",
             "env": {"MIMALLOC_PURGE_DELAY": "-1"}, "aslr_off": False,
             "pools": [[[0, 0, 0, 0, 0, 0]] * 12]},
            data_dir, inv,
        )
        chan_walls.append(
            statistics.median([c[2] - c[1] for c in r_ch["res"]["pools"][0]["calls"][4:]])
        )
        r_sc = run_job(
            {"bin": "m1_bare", "src": PLUMBING_SOURCE, "p": 1, "copies": 0,
             "canary_iters": 2048, "direct_1t": False, "pin_mode": "none",
             "env": {"MIMALLOC_PURGE_DELAY": "-1"}, "aslr_off": False,
             "pools": [[[2, 0, 0, 0, 0, 0]] * 12]},
            data_dir, inv,
        )
        scan_walls.append(
            statistics.median([c[2] - c[1] for c in r_sc["res"]["pools"][0]["calls"][4:]])
        )
    cal = compute_canary_table(statistics.median(chan_walls), statistics.median(scan_walls), inv)
    print("Canary calibration from channel/plain:", json.dumps(cal, indent=2))
    return cal


def git(*cmd) -> str:
    return subprocess.check_output(["git", *cmd], cwd=ROOT, text=True).strip()


def source_files():
    return sorted(
        [
            HERE / name
            for name in (
                "accounts.md",
                "protocol.md",
                "peer_review_w0.md",
                "forensics.py",
                "forensics.json",
                "m1_obs.rs",
                "m1_driver.rs",
                "build_m1.py",
                "m1_design.py",
                "m1_capture.py",
                "m1_analyze.py",
                "test_m1.py",
            )
            if (HERE / name).exists()
        ]
    )


def freeze(data_dir: Path):
    check(not LOCK_FILE.exists(), "freeze_m1.json already exists")
    # Verify original evidence at 0da98b4 is untouched
    diff_old = git(
        "diff", "--name-only", BASE_COMMIT, "--", ".", ":(exclude)research/v2_4/results/mechanisms/**"
    )
    check(diff_old == "", f"original evidence modified: {diff_old}")
    # Verify all mechanism source files are committed
    for f in source_files():
        rel = str(f.relative_to(ROOT))
        check(
            git("rev-parse", f"HEAD:{rel}") == git("hash-object", str(f)),
            f"uncommitted file {rel}",
        )
    cal = calibrate_plumbing(data_dir)
    inv = inventory()
    # Verify all 3 dev inputs match exact manifest hashes (do not time them!)
    for src in DEV_SOURCES:
        check(
            digest(data_dir / inv[src]["file"]) == inv[src]["sha256"],
            f"input drift {src}",
        )
    doc = {
        "version": VERSION,
        "base_commit": BASE_COMMIT,
        "parent": git("rev-parse", "HEAD"),
        "core": LIB_COMMIT,
        "repeatability_tree": git("rev-parse", f"{BASE_COMMIT}:research/v2_4/results/repeatability"),
        "host": host_info(),
        "rustc": subprocess.check_output(["rustc", "-Vv"], text=True),
        "binaries": binaries(),
        "sources": {str(f.relative_to(ROOT)): digest(f) for f in source_files()},
        "inputs": inv,
        "canary_calibration": cal,
        "schedules": {c: plan_hash(c, cal) for c in ("C1", "C2", "C3", "C4", "C5")},
    }
    RECORDS.mkdir(parents=True, exist_ok=True)
    with LOCK_FILE.open("x") as f:
        json.dump(doc, f, indent=2, sort_keys=True, allow_nan=False)
        f.write("\n")
    print(f"Wrote {LOCK_FILE}")


def capture_control(control: str, data_dir: Path):
    doc = read_json(LOCK_FILE)
    check(binaries() == doc["binaries"], "binary digest mismatch vs freeze_m1.json")
    check(host_info() == doc["host"], "host drift vs freeze_m1.json")
    inv = doc["inputs"]
    for src in DEV_SOURCES:
        check(digest(data_dir / inv[src]["file"]) == inv[src]["sha256"], f"input drift {src}")
    out_path = RECORDS / f"{control.lower()}.json.gz"
    check(not out_path.exists(), f"{out_path} already exists (immutable)")
    cal = doc["canary_calibration"]
    plan = schedule(control, cal)
    check(plan_hash(control, cal) == doc["schedules"][control], "plan hash mismatch")

    partial = out_path.with_suffix(".inprogress")
    with open(os.environ.get("M1_MUTEX", "/tmp/cfar-m1.lock"), "a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        meta = {
            "version": VERSION,
            "control": control,
            "freeze_sha256": digest(LOCK_FILE),
            "binaries": doc["binaries"],
            "host": doc["host"],
            "plan": doc["schedules"][control],
            "start": status(),
        }
        epochs_out = []
        t_start = time.monotonic()
        with partial.open("xb") as log:
            log.write(encode(meta) + b"\n")
            for ep_i, jobs in enumerate(plan):
                ep_jobs = []
                for job in jobs:
                    rec = run_job(job, data_dir, inv)
                    log.write(encode(rec) + b"\n")
                    ep_jobs.append(rec)
                epochs_out.append({"jobs": ep_jobs, "end": status()})
                log.flush()
                dt = time.monotonic() - t_start
                print(
                    f"[{control}] epoch {ep_i + 1}/{len(plan)} done "
                    f"({len(ep_jobs)} procs, elapsed {dt:.1f}s)",
                    flush=True,
                )
        check(binaries() == doc["binaries"] and host_info() == doc["host"], "run drift")
        payload = {"meta": meta, "epochs": epochs_out}
        with out_path.open("xb") as f:
            f.write(gzip.compress(encode(payload), compresslevel=6, mtime=0))
        partial.unlink()
        print(f"Saved {out_path} ({out_path.stat().st_size} bytes)", flush=True)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("cmd", choices=["smoke", "freeze", "capture"])
    parser.add_argument("--control", choices=["C1", "C2", "C3", "C4", "C5"])
    parser.add_argument("--data", type=Path, required=True)
    args = parser.parse_args()
    if args.cmd == "smoke":
        calibrate_plumbing(args.data)
    elif args.cmd == "freeze":
        freeze(args.data)
    elif args.cmd == "capture":
        check(args.control is not None, "--control required")
        capture_control(args.control, args.data)


if __name__ == "__main__":
    main()
