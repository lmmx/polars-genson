#!/usr/bin/env python3
"""Reproducible full-lifetime screening and physical qualification driver for
Genson cross-stage storage organisations.

Collects:
  1. Parity checks (--mode verify) across configured thread counts (e.g. 1T/2T/4T/8T),
     saved as structured JSON entries.
  2. Full-lifetime allocation counts, bytes, and peak live heap (--mode alloc) across
     configured thread counts in Williams-balanced org order.
  3. Interleaved, Williams-balanced full-lifetime wall times & VmHWM RSS (--mode wall)
     across configured thread counts.
  4. Deterministic 1T Callgrind instruction counts (--mode callgrind) with
     --collect-atstart=no --toggle-collect=*measured_window* (optionally using a
     separate unstripped/debug-info binary via --bench-cg).
  5. Optional balanced hardware PMU counter sweeps (--pmu-mode required|auto|skip)
     wrapping --mode wall with `perf stat -x ,`, handling both homogeneous and
     hybrid Intel P-core/E-core PMU event prefixes (`cpu_core/`, `cpu_atom/`).

Every measurement asserts identical output hash across all orgs against the first org.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import math
import os
import platform
import re
import shutil
import statistics
import subprocess
import sys
import time
from pathlib import Path

ORGS = ["org0a", "org0b", "org1", "org2", "org3", "org4"]
DEFAULT_PMU_EVENTS = [
    "cycles",
    "instructions",
    "branches",
    "branch-misses",
    "L1-dcache-load-misses",
    "LLC-load-misses",
]
ALL_SPLITS = ("train", "heldout", "p2_heldout", "adverse")
VERIFY_LINE_RE = re.compile(
    r"^VERIFY PASS\s+(\S+)\s+\((\S+)\s*\)\s+rows=(\d+)\s+org2_abort=(true|false)\s+org3_fast=(\d+)/(\d+)$"
)


def sha256_file(path: Path | None) -> str | None:
    if path is None or not path.exists():
        return None
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def parse_json_line(stdout: str) -> dict:
    for line in reversed(stdout.strip().splitlines()):
        line = line.strip()
        if line.startswith("{") and line.endswith("}"):
            return json.loads(line)
    raise RuntimeError(f"No JSON output line found in:\n{stdout}")


def parse_callgrind_ir(path: Path) -> int:
    with path.open("r", encoding="utf-8", errors="replace") as f:
        for line in f:
            if line.startswith("summary:"):
                parts = line.split()
                if len(parts) >= 2:
                    return int(parts[1])
    raise RuntimeError(f"No summary: line in callgrind file {path}")


def williams_base_rows(orgs: list[str]) -> list[list[str]]:
    """Return a balanced Williams Latin square over `orgs`.

    - Even k (e.g. k=4): k rows; every org appears once per slot and every
      ordered pair (a -> b) appears once.
    - Odd k (e.g. k=3): 2k rows (k cyclic rows + their exact reverses); every
      org appears twice per slot and every ordered pair appears twice.
    """
    k = len(orgs)
    if k <= 1:
        return [list(orgs)]
    rows: list[list[str]] = []
    for r in range(k):
        row = []
        for j in range(k):
            if j % 2 == 0:
                idx = (r + j // 2) % k
            else:
                idx = (r - (j + 1) // 2) % k
            row.append(orgs[idx])
        rows.append(row)
    if k % 2 == 1:
        rows.extend([list(reversed(r)) for r in rows])
    return rows


def build_williams_schedule(orgs: list[str], outer_iters: int) -> list[list[str]]:
    base = williams_base_rows(orgs)
    return [list(base[i % len(base)]) for i in range(outer_iters)]


def wrap_taskset(cmd: list[str], taskset_cpus: str) -> list[str]:
    if taskset_cpus:
        return ["taskset", "-c", taskset_cpus, *cmd]
    return cmd


def list_workloads(bench_rel: Path, splits: set[str]) -> list[tuple[str, str]]:
    res = subprocess.run([str(bench_rel), "--list"], capture_output=True, text=True, check=True)
    out = []
    for line in res.stdout.strip().splitlines():
        name, split = line.strip().split("\t")
        if split in splits:
            out.append((name, split))
    return out


def normalize_perf_event_name(raw_event: str, requested_events: list[str]) -> str | None:
    """Normalize a Linux `perf stat -x ,` event name to its canonical requested name.

    Handles:
      - plain names: `cycles`, `L1-dcache-load-misses`
      - privilege modifiers: `cycles:u`, `instructions:uk`
      - hybrid Intel PMU wrappers: `cpu_core/cycles/`, `cpu_atom/cycles/u`,
        `cpu_core/L1-dcache-load-misses/u`
    """
    ev = raw_event.strip()
    if not ev:
        return None
    # Strip trailing `:u`, `:k`, `:uk`, etc.
    if ":" in ev and "/" not in ev.split(":", 1)[1]:
        ev = ev.split(":", 1)[0]
    # Strip PMU prefix like `cpu_core/cycles/` or `cpu_atom/cycles/u`
    if "/" in ev:
        m = re.match(r"^[^/]+/([^/]+)/(?:[a-zA-Z0-9:]+)?$", ev)
        if m:
            ev = m.group(1)
    # Strip any remaining `:modifier`
    if ":" in ev:
        ev = ev.split(":", 1)[0]
    if ev in requested_events:
        return ev
    # Case-insensitive fallback (e.g. llc-load-misses vs LLC-load-misses)
    ev_low = ev.lower()
    for req in requested_events:
        if req.lower() == ev_low:
            return req
    return None


def parse_perf_stat_csv(
    stderr: str, requested_events: list[str]
) -> tuple[dict[str, float], dict[str, str]]:
    """Parse `perf stat -x ,` CSV stderr.

    Aggregates hybrid PMU slices (e.g. `cpu_core/cycles/` + `cpu_atom/cycles/`) into
    each canonical event while preserving raw strings in `raw_events`. Fails closed if
    any requested event has zero numeric observations (e.g. `<not supported>` or missing).
    """
    totals: dict[str, float] = {}
    saw_numeric: set[str] = set()
    raw_events: dict[str, str] = {}

    for line in stderr.splitlines():
        line = line.strip()
        if not line or line.startswith("#"):
            continue
        parts = line.split(",")
        if len(parts) < 3:
            continue
        val_str = parts[0].strip()
        raw_ev = parts[2].strip()
        canon = normalize_perf_event_name(raw_ev, requested_events)
        if canon is None:
            continue
        raw_events[raw_ev] = val_str
        if val_str in ("", "<not supported>", "<not counted>"):
            continue
        try:
            val = float(val_str.replace("_", ""))
        except ValueError:
            continue
        if not math.isfinite(val):
            continue
        totals[canon] = totals.get(canon, 0.0) + val
        saw_numeric.add(canon)

    missing = [ev for ev in requested_events if ev not in saw_numeric]
    if missing:
        raise RuntimeError(
            f"perf stat missing/unsupported required events {missing}.\n"
            f"Parsed raw_events={raw_events}\nFull perf stderr:\n{stderr}"
        )
    return totals, raw_events


def probe_perf(perf_bin: str, pmu_events: list[str], taskset_cpus: str) -> tuple[bool, str]:
    if shutil.which(perf_bin) is None and not Path(perf_bin).exists():
        return False, f"perf binary not found: {perf_bin}"
    # Run a short ~15-25 ms CPU burn rather than /bin/true (~0.2 ms) so all 6 events get
    # scheduled across multiple 4 ms Linux perf multiplexing ticks on SMT/hybrid hosts.
    cmd = wrap_taskset(
        [
            perf_bin,
            "stat",
            "-x",
            ",",
            "-e",
            ",".join(pmu_events),
            "--",
            sys.executable,
            "-c",
            "sum(range(500_000))",
        ],
        taskset_cpus,
    )
    env = {**os.environ, "LC_ALL": "C"}
    res = subprocess.run(cmd, capture_output=True, text=True, env=env)
    if res.returncode != 0:
        return False, f"perf probe exited {res.returncode}: {res.stderr.strip()}"
    try:
        parse_perf_stat_csv(res.stderr, pmu_events)
    except Exception as exc:
        return False, str(exc)
    return True, "ok"


def collect_host_metadata(taskset_cpus: str) -> dict:
    cpu_model = "unknown"
    try:
        for line in Path("/proc/cpuinfo").read_text(encoding="utf-8", errors="replace").splitlines():
            if line.lower().startswith("model name"):
                cpu_model = line.split(":", 1)[1].strip()
                break
    except Exception:
        pass

    governors: set[str] = set()
    for p in sorted(Path("/sys/devices/system/cpu").glob("cpu[0-9]*/cpufreq/scaling_governor")):
        try:
            governors.add(p.read_text(encoding="utf-8").strip())
        except Exception:
            pass

    smt_active = None
    smt_path = Path("/sys/devices/system/cpu/smt/active")
    if smt_path.exists():
        try:
            smt_active = smt_path.read_text(encoding="utf-8").strip()
        except Exception:
            pass

    rustc_ver = "unknown"
    try:
        rustc_ver = subprocess.check_output(["rustc", "--version"], text=True).strip()
    except Exception:
        pass

    git_head = subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip()
    core_tree = subprocess.check_output(["git", "rev-parse", "HEAD:genson-core"], text=True).strip()
    git_dirty = bool(
        subprocess.check_output(["git", "status", "--porcelain"], text=True).strip()
    )

    return {
        "timestamp_utc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        "git_head": git_head,
        "git_dirty": git_dirty,
        "genson_core_tree_sha": core_tree,
        "cargo_lock_sha256": sha256_file(Path("Cargo.lock")),
        "platform": platform.platform(),
        "kernel": platform.release(),
        "cpu_model": cpu_model,
        "cpu_count": os.cpu_count(),
        "cpu_governors": sorted(governors),
        "smt_active": smt_active,
        "rustc_version": rustc_ver,
        "taskset_cpus": taskset_cpus or None,
    }


def run_verify(
    bench_rel: Path,
    workloads: list[tuple[str, str]],
    threads_list: list[int],
    taskset_cpus: str = "",
) -> dict:
    results: dict = {}
    for threads in threads_list:
        tkey = f"t{threads}"
        results[tkey] = {}
        for wl, split in workloads:
            cmd = wrap_taskset(
                [str(bench_rel), "--mode", "verify", "--workload", wl, "--threads", str(threads)],
                taskset_cpus,
            )
            res = subprocess.run(cmd, capture_output=True, text=True)
            if res.returncode != 0:
                raise RuntimeError(
                    f"VERIFY FAILED on {wl} ({split}) T={threads}:\n{res.stdout}\n{res.stderr}"
                )
            line = res.stdout.strip().splitlines()[-1].strip()
            m = VERIFY_LINE_RE.match(line)
            if not m:
                raise RuntimeError(
                    f"Unexpected verify output format on {wl} T={threads}: {line!r}"
                )
            results[tkey][wl] = {
                "split": split,
                "pass": True,
                "rows": int(m.group(3)),
                "org2_abort": m.group(4) == "true",
                "org3_fast": int(m.group(5)),
                "org3_total": int(m.group(6)),
            }
            print(f"[verify T={threads}] {line}", flush=True)
    return results


def run_alloc(
    bench_alloc: Path,
    workloads: list[tuple[str, str]],
    orgs: list[str],
    threads_list: list[int],
    taskset_cpus: str = "",
) -> dict:
    results: dict = {}
    for threads in threads_list:
        tkey = f"t{threads}"
        results[tkey] = {}
        for idx, (wl, split) in enumerate(workloads):
            # Rotate order across workloads for symmetry
            order = build_williams_schedule(orgs, idx + 1)[-1]
            results[tkey][wl] = {"split": split, "order": order, "orgs": {}}
            ref_hash = None
            for org in order:
                cmd = wrap_taskset(
                    [
                        str(bench_alloc),
                        "--mode",
                        "alloc",
                        "--workload",
                        wl,
                        "--org",
                        org,
                        "--threads",
                        str(threads),
                    ],
                    taskset_cpus,
                )
                res = subprocess.run(cmd, capture_output=True, text=True, check=True)
                row = parse_json_line(res.stdout)
                if ref_hash is None:
                    ref_hash = row["hash"]
                elif row["hash"] != ref_hash:
                    raise RuntimeError(
                        f"ALLOC HASH MISMATCH {wl} T={threads} {org}: {row['hash']} != {ref_hash}"
                    )
                results[tkey][wl]["orgs"][org] = row
            # Re-order dict keys canonically in `orgs` order
            results[tkey][wl]["orgs"] = {o: results[tkey][wl]["orgs"][o] for o in orgs}
            parts = []
            for o in ("org0a", "org0b", "org3"):
                if o in results[tkey][wl]["orgs"]:
                    r = results[tkey][wl]["orgs"][o]
                    parts.append(
                        f"{o}={r['allocs']:>8} allocs / {r['peak_live_bytes']/1e6:>6.2f} MB"
                    )
            print(f"[alloc T={threads}] {wl:<28} " + "  |  ".join(parts), flush=True)
    return results


def run_callgrind(
    bench_cg: Path,
    workloads: list[tuple[str, str]],
    orgs: list[str],
    cg_dir: Path,
    reuse_cg: bool = False,
    taskset_cpus: str = "",
) -> dict:
    cg_dir.mkdir(parents=True, exist_ok=True)
    results: dict = {}
    for wl, split in workloads:
        results[wl] = {"split": split, "orgs": {}}
        ref_hash = None
        for org in orgs:
            cg_out = cg_dir / f"{wl}__{org}.cg"
            ir_cached = None
            if reuse_cg and cg_out.exists():
                try:
                    val = parse_callgrind_ir(cg_out)
                    if val > 0:
                        ir_cached = val
                except Exception:
                    ir_cached = None
            if ir_cached is not None:
                res = subprocess.run(
                    wrap_taskset(
                        [
                            str(bench_cg),
                            "--mode",
                            "callgrind",
                            "--workload",
                            wl,
                            "--org",
                            org,
                            "--threads",
                            "1",
                        ],
                        taskset_cpus,
                    ),
                    capture_output=True,
                    text=True,
                    check=True,
                )
                row = parse_json_line(res.stdout)
                row["ir"] = ir_cached
                row["wall_under_valgrind_s"] = 0.0
                row["callgrind_file"] = str(cg_out)
            else:
                cmd = wrap_taskset(
                    [
                        "valgrind",
                        "--tool=callgrind",
                        "--collect-atstart=no",
                        "--toggle-collect=*measured_window*",
                        f"--callgrind-out-file={cg_out}",
                        str(bench_cg),
                        "--mode",
                        "callgrind",
                        "--workload",
                        wl,
                        "--org",
                        org,
                        "--threads",
                        "1",
                    ],
                    taskset_cpus,
                )
                t0 = time.monotonic()
                res = subprocess.run(cmd, capture_output=True, text=True)
                dt = time.monotonic() - t0
                if res.returncode != 0:
                    raise RuntimeError(
                        f"CALLGRIND FAILED on {wl} {org}:\n{res.stdout}\n{res.stderr}"
                    )
                row = parse_json_line(res.stdout)
                ir = parse_callgrind_ir(cg_out)
                if ir <= 0:
                    raise RuntimeError(
                        f"CALLGRIND returned Ir={ir} on {wl} {org} — check that "
                        f"--bench-cg was built with CARGO_PROFILE_RELEASE_STRIP=none "
                        f"CARGO_PROFILE_RELEASE_DEBUG=1"
                    )
                row["ir"] = ir
                row["wall_under_valgrind_s"] = round(dt, 2)
                row["callgrind_file"] = str(cg_out)
            if ref_hash is None:
                ref_hash = row["hash"]
            elif row["hash"] != ref_hash:
                raise RuntimeError(
                    f"CALLGRIND HASH MISMATCH {wl} {org}: {row['hash']} != {ref_hash}"
                )
            results[wl]["orgs"][org] = row
        parts = [f"{o.replace('org','')}={results[wl]['orgs'][o]['ir']/1e6:>7.1f}" for o in orgs]
        suffix = ""
        if "org3" in results[wl]["orgs"] and "org0a" in results[wl]["orgs"] and "org0b" in results[wl]["orgs"]:
            ir0a = results[wl]["orgs"]["org0a"]["ir"]
            ir0b = results[wl]["orgs"]["org0b"]["ir"]
            ir3 = results[wl]["orgs"]["org3"]["ir"]
            suffix = f" ({(ir3/ir0a - 1)*100:>+5.1f}% vs 0a, {(ir3/ir0b - 1)*100:>+5.1f}% vs 0b)"
        print(f"[cg 1T] {wl:<28} Ir(M): " + "  ".join(parts) + suffix, flush=True)
    return results


def run_wall(
    bench_rel: Path,
    workloads: list[tuple[str, str]],
    orgs: list[str],
    threads_list: list[int],
    outer_iters: int,
    inner_rounds: int,
    taskset_cpus: str = "",
) -> dict:
    schedule = build_williams_schedule(orgs, outer_iters)
    results: dict = {}
    for threads in threads_list:
        tkey = f"t{threads}"
        results[tkey] = {}
        for wl, split in workloads:
            samples: dict[str, list[float]] = {o: [] for o in orgs}
            rss_kb: dict[str, list[int]] = {o: [] for o in orgs}
            meta: dict[str, dict] = {}
            ref_hash = None
            for order in schedule:
                for org in order:
                    cmd = wrap_taskset(
                        [
                            str(bench_rel),
                            "--mode",
                            "wall",
                            "--workload",
                            wl,
                            "--org",
                            org,
                            "--threads",
                            str(threads),
                            "--rounds",
                            str(inner_rounds),
                        ],
                        taskset_cpus,
                    )
                    res = subprocess.run(cmd, capture_output=True, text=True, check=True)
                    row = parse_json_line(res.stdout)
                    if ref_hash is None:
                        ref_hash = row["hash"]
                    elif row["hash"] != ref_hash:
                        raise RuntimeError(
                            f"WALL HASH MISMATCH {wl} T={threads} {org}: {row['hash']} != {ref_hash}"
                        )
                    samples[org].extend(row["wall_ms"])
                    rss_kb[org].append(row["peak_rss_kb"])
                    meta[org] = {
                        "rows": row["rows"],
                        "bytes": row["bytes"],
                        "hash": row["hash"],
                        "blocks_fast": row["blocks_fast"],
                        "blocks_total": row["blocks_total"],
                        "spec_aborted": row["spec_aborted"],
                        "lex_passes_est": row["lex_passes_est"],
                    }
            wl_entry = {"split": split, "order_schedule": schedule, "orgs": {}}
            for org in orgs:
                xs = sorted(samples[org])
                med = statistics.median(xs)
                q1 = xs[len(xs) // 4]
                q3 = xs[(3 * len(xs)) // 4]
                wl_entry["orgs"][org] = {
                    **meta[org],
                    "samples_ms": [round(x, 4) for x in samples[org]],
                    "median_ms": round(med, 4),
                    "min_ms": round(xs[0], 4),
                    "max_ms": round(xs[-1], 4),
                    "iqr_ms": round(q3 - q1, 4),
                    "peak_rss_kb_median": int(statistics.median(rss_kb[org])),
                    "peak_rss_kb_max": max(rss_kb[org]),
                }
            results[tkey][wl] = wl_entry
            m0a = wl_entry["orgs"].get("org0a", {}).get("median_ms")
            m0b = wl_entry["orgs"].get("org0b", {}).get("median_ms")
            m3 = wl_entry["orgs"].get("org3", {}).get("median_ms")
            parts = [f"{o.replace('org','')}={wl_entry['orgs'][o]['median_ms']:>6.2f}" for o in orgs]
            suffix = ""
            if m3 is not None and m0a is not None and m0b is not None:
                suffix = f" ({(m3/m0a - 1)*100:>+5.1f}% vs 0a, {(m3/m0b - 1)*100:>+5.1f}% vs 0b)"
            print(f"[wall T={threads}] {wl:<28} ms: " + "  ".join(parts) + suffix, flush=True)
    return results


def run_pmu(
    bench_rel: Path,
    workloads: list[tuple[str, str]],
    orgs: list[str],
    threads_list: list[int],
    pmu_events: list[str],
    pmu_outer_iters: int,
    pmu_rounds: int,
    perf_bin: str = "perf",
    taskset_cpus: str = "",
) -> dict:
    schedule = build_williams_schedule(orgs, pmu_outer_iters)
    event_arg = ",".join(pmu_events)
    results: dict = {}
    for threads in threads_list:
        tkey = f"t{threads}"
        results[tkey] = {}
        for wl, split in workloads:
            counter_samples: dict[str, dict[str, list[float]]] = {
                o: {ev: [] for ev in pmu_events} for o in orgs
            }
            raw_samples: dict[str, list[dict[str, str]]] = {o: [] for o in orgs}
            wall_samples: dict[str, list[float]] = {o: [] for o in orgs}
            rss_kb: dict[str, list[int]] = {o: [] for o in orgs}
            meta: dict[str, dict] = {}
            ref_hash = None
            for order in schedule:
                for org in order:
                    cmd = wrap_taskset(
                        [
                            perf_bin,
                            "stat",
                            "-x",
                            ",",
                            "-e",
                            event_arg,
                            "--",
                            str(bench_rel),
                            "--mode",
                            "wall",
                            "--workload",
                            wl,
                            "--org",
                            org,
                            "--threads",
                            str(threads),
                            "--rounds",
                            str(pmu_rounds),
                        ],
                        taskset_cpus,
                    )
                    env = {**os.environ, "LC_ALL": "C"}
                    res = subprocess.run(cmd, capture_output=True, text=True, env=env)
                    if res.returncode != 0:
                        raise RuntimeError(
                            f"PMU FAILED on {wl} T={threads} {org}:\n{res.stdout}\n{res.stderr}"
                        )
                    row = parse_json_line(res.stdout)
                    if ref_hash is None:
                        ref_hash = row["hash"]
                    elif row["hash"] != ref_hash:
                        raise RuntimeError(
                            f"PMU HASH MISMATCH {wl} T={threads} {org}: {row['hash']} != {ref_hash}"
                        )
                    totals, raw = parse_perf_stat_csv(res.stderr, pmu_events)
                    for ev in pmu_events:
                        counter_samples[org][ev].append(totals[ev])
                    raw_samples[org].append(raw)
                    wall_samples[org].extend(row["wall_ms"])
                    rss_kb[org].append(row["peak_rss_kb"])
                    meta[org] = {
                        "rows": row["rows"],
                        "bytes": row["bytes"],
                        "hash": row["hash"],
                        "rounds_per_proc": pmu_rounds,
                        "blocks_fast": row["blocks_fast"],
                        "blocks_total": row["blocks_total"],
                        "spec_aborted": row["spec_aborted"],
                    }
            wl_entry = {
                "split": split,
                "events": pmu_events,
                "order_schedule": schedule,
                "orgs": {},
            }
            for org in orgs:
                med_counters = {
                    ev: round(statistics.median(counter_samples[org][ev]), 2)
                    for ev in pmu_events
                }
                wl_entry["orgs"][org] = {
                    **meta[org],
                    "samples_ms": [round(x, 4) for x in wall_samples[org]],
                    "median_ms": round(statistics.median(wall_samples[org]), 4),
                    "peak_rss_kb_max": max(rss_kb[org]),
                    "counters_samples": {
                        ev: [round(x, 2) for x in counter_samples[org][ev]]
                        for ev in pmu_events
                    },
                    "counters_median": med_counters,
                    "raw_events_samples": raw_samples[org],
                }
            results[tkey][wl] = wl_entry
            parts = []
            for o in orgs:
                ins = wl_entry["orgs"][o]["counters_median"].get("instructions", 0.0)
                cyc = wl_entry["orgs"][o]["counters_median"].get("cycles", 0.0)
                ipc = ins / cyc if cyc > 0 else 0.0
                parts.append(f"{o.replace('org','')}={ins/1e6:>6.1f}M({ipc:.2f}IPC)")
            print(f"[pmu  T={threads}] {wl:<28} " + "  ".join(parts), flush=True)
    return results


def parse_threads(spec: str) -> list[int]:
    out = []
    for tok in spec.split(","):
        tok = tok.strip()
        if not tok:
            continue
        t = int(tok)
        if t <= 0:
            raise ValueError(f"Invalid thread count: {t}")
        if t not in out:
            out.append(t)
    if not out:
        raise ValueError("Empty --threads list")
    return out


def main() -> int:
    ap = argparse.ArgumentParser(
        description="Balanced full-lifetime benchmark & physical qualification driver"
    )
    ap.add_argument("--bench-rel", required=True, type=Path, help="Release storage_org_bench binary")
    ap.add_argument(
        "--bench-alloc",
        type=Path,
        default=None,
        help="Release storage_org_bench binary compiled with alloc-stats (required unless --verify-only or --skip-alloc)",
    )
    ap.add_argument(
        "--bench-cg",
        type=Path,
        default=None,
        help="Optional unstripped/debug-info binary for Callgrind (defaults to --bench-rel)",
    )
    ap.add_argument("--splits", default="train,adverse", help="Comma-separated splits")
    ap.add_argument(
        "--verify-splits",
        default="",
        help="Optional override comma-separated splits for verify step (defaults to --splits)",
    )
    ap.add_argument("--workloads", default="", help="Optional comma-separated explicit workload names")
    ap.add_argument("--orgs", default=",".join(ORGS), help="Comma-separated orgs to measure")
    ap.add_argument(
        "--threads",
        default="1,4",
        help="Comma-separated thread counts for verify, alloc, wall, and pmu (e.g. 1,2,4,8)",
    )
    ap.add_argument("--out", required=True, type=Path, help="Output JSON receipt path")
    ap.add_argument(
        "--cg-dir",
        type=Path,
        default=None,
        help="Directory for Callgrind .cg output files (required unless --skip-callgrind or --verify-only)",
    )
    ap.add_argument("--outer-iters", type=int, default=3, help="Outer balanced process iterations for wall")
    ap.add_argument("--inner-rounds", type=int, default=3, help="Inner timed rounds per process for wall")
    ap.add_argument("--skip-callgrind", action="store_true")
    ap.add_argument("--reuse-cg", action="store_true")
    ap.add_argument("--skip-verify", action="store_true")
    ap.add_argument("--skip-alloc", action="store_true")
    ap.add_argument("--skip-wall", action="store_true")
    ap.add_argument("--verify-only", action="store_true", help="Run only verify step and save structured JSON")
    ap.add_argument(
        "--pmu-mode",
        choices=("skip", "auto", "required"),
        default="skip",
        help="Balanced perf stat PMU sweep mode: skip (default), auto, or required (fail closed)",
    )
    ap.add_argument(
        "--pmu-events",
        default=",".join(DEFAULT_PMU_EVENTS),
        help="Comma-separated perf stat PMU events",
    )
    ap.add_argument(
        "--pmu-outer-iters",
        type=int,
        default=4,
        help="Outer balanced process iterations per thread/workload for PMU sweep",
    )
    ap.add_argument(
        "--pmu-rounds",
        type=int,
        default=3,
        help="Inner rounds passed to --mode wall under perf stat",
    )
    ap.add_argument("--perf-bin", default="perf", help="perf executable name or path")
    ap.add_argument(
        "--taskset-cpus",
        default="",
        help="Optional CPU list for `taskset -c` pinning (e.g. 0-7 on hybrid P-cores)",
    )
    ap.add_argument(
        "--feature-label",
        default="storage-org,record-avro",
        help="Build feature label recorded in meta (e.g. 'storage-org,record-avro' or 'storage-org')",
    )
    args = ap.parse_args()

    if not args.bench_rel.exists():
        raise FileNotFoundError(f"--bench-rel not found: {args.bench_rel}")

    if args.verify_only:
        args.skip_alloc = True
        args.skip_wall = True
        args.skip_callgrind = True
        args.pmu_mode = "skip"
        args.skip_verify = False

    if not args.skip_alloc:
        if args.bench_alloc is None:
            ap.error("--bench-alloc is required unless --skip-alloc or --verify-only is set")
        if not args.bench_alloc.exists():
            raise FileNotFoundError(f"--bench-alloc not found: {args.bench_alloc}")

    bench_cg = args.bench_cg or args.bench_rel
    if not args.skip_callgrind:
        if not bench_cg.exists():
            raise FileNotFoundError(f"--bench-cg not found: {bench_cg}")
        if args.cg_dir is None:
            ap.error("--cg-dir is required unless --skip-callgrind or --verify-only is set")

    orgs = [o.strip() for o in args.orgs.split(",") if o.strip()]
    bad_orgs = [o for o in orgs if o not in ORGS]
    if bad_orgs or not orgs:
        raise ValueError(f"Invalid --orgs: {orgs} (allowed: {ORGS})")

    threads_list = parse_threads(args.threads)
    pmu_events = [e.strip() for e in args.pmu_events.split(",") if e.strip()]

    splits = {s.strip() for s in args.splits.split(",") if s.strip()}
    bad_splits = splits - set(ALL_SPLITS)
    if bad_splits:
        raise ValueError(f"Unknown --splits: {sorted(bad_splits)} (allowed: {ALL_SPLITS})")

    all_wl = list_workloads(args.bench_rel, set(ALL_SPLITS))
    all_wl_names = {w for w, _ in all_wl}
    if args.workloads.strip():
        wanted = [w.strip() for w in args.workloads.split(",") if w.strip()]
        unknown = [w for w in wanted if w not in all_wl_names]
        if unknown:
            raise ValueError(f"Unknown --workloads: {unknown}")
        wanted_set = set(wanted)
        workloads = [(w, s) for w, s in all_wl if w in wanted_set]
    else:
        workloads = [(w, s) for w, s in all_wl if s in splits]
    if not workloads:
        raise ValueError("Zero workloads selected")

    if args.verify_splits.strip():
        v_splits = {s.strip() for s in args.verify_splits.split(",") if s.strip()}
        verify_workloads = [(w, s) for w, s in all_wl if s in v_splits]
    else:
        verify_workloads = workloads

    # Probe PMU before running expensive work so --pmu-mode required fails fast & closed
    pmu_active = False
    pmu_status = "skipped"
    if args.pmu_mode in ("auto", "required"):
        ok, msg = probe_perf(args.perf_bin, pmu_events, args.taskset_cpus)
        if not ok:
            if args.pmu_mode == "required":
                raise RuntimeError(f"--pmu-mode required failed preflight check: {msg}")
            pmu_status = f"unavailable: {msg}"
            print(f"[pmu auto] skipping PMU ({msg})", flush=True)
        else:
            pmu_active = True
            pmu_status = "collected"

    print(
        f"Selected {len(workloads)} workloads (orgs={orgs}, threads={threads_list}, pmu={pmu_status}):",
        flush=True,
    )
    for wl, sp in workloads:
        print(f"  - {wl} ({sp})", flush=True)

    gates_path = Path("research/storage_organisations/FROZEN-GATES.json")
    gates_sha = sha256_file(gates_path)
    p2_gates_path = Path("research/storage_organisations/PHASE2-FROZEN-GATES.json")
    p2_gates_sha = sha256_file(p2_gates_path)
    host_meta = collect_host_metadata(args.taskset_cpus)

    verify_res = (
        {}
        if args.skip_verify
        else run_verify(args.bench_rel, verify_workloads, threads_list, args.taskset_cpus)
    )
    alloc_res = (
        {}
        if args.skip_alloc
        else run_alloc(args.bench_alloc, workloads, orgs, threads_list, args.taskset_cpus)
    )
    wall_res = (
        {}
        if args.skip_wall
        else run_wall(
            args.bench_rel,
            workloads,
            orgs,
            threads_list,
            args.outer_iters,
            args.inner_rounds,
            args.taskset_cpus,
        )
    )
    cg_res = (
        {}
        if args.skip_callgrind
        else run_callgrind(
            bench_cg,
            workloads,
            orgs,
            args.cg_dir,
            reuse_cg=args.reuse_cg,
            taskset_cpus=args.taskset_cpus,
        )
    )
    pmu_res = (
        run_pmu(
            args.bench_rel,
            workloads,
            orgs,
            threads_list,
            pmu_events,
            args.pmu_outer_iters,
            args.pmu_rounds,
            perf_bin=args.perf_bin,
            taskset_cpus=args.taskset_cpus,
        )
        if pmu_active
        else {}
    )

    payload = {
        "meta": {
            **host_meta,
            "frozen_gates_sha256": gates_sha,
            "phase2_frozen_gates_sha256": p2_gates_sha,
            "feature_label": args.feature_label,
            "bench_rel_sha256": sha256_file(args.bench_rel),
            "bench_alloc_sha256": sha256_file(args.bench_alloc),
            "bench_cg_sha256": sha256_file(bench_cg) if not args.skip_callgrind else None,
            "splits": sorted(splits),
            "workloads": [w for w, _ in workloads],
            "orgs": orgs,
            "threads": threads_list,
            "outer_iters": args.outer_iters,
            "inner_rounds": args.inner_rounds,
            "pmu_mode": args.pmu_mode,
            "pmu_status": pmu_status,
            "pmu_events": pmu_events if pmu_active else [],
            "pmu_outer_iters": args.pmu_outer_iters if pmu_active else 0,
            "pmu_rounds": args.pmu_rounds if pmu_active else 0,
        },
        "verify": verify_res,
        "alloc": alloc_res,
        "wall": wall_res,
        "callgrind": cg_res,
        "pmu": pmu_res,
    }
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(json.dumps(payload, indent=2) + "\n", encoding="utf-8")
    print(f"\nSaved full receipts to {args.out}", flush=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())
