#!/usr/bin/env python3
"""Reproducible full-lifetime screening driver for Genson cross-stage storage organisations.

Runs:
  1. Parity check (--mode verify) at 1T and 4T on selected splits.
  2. Full-lifetime allocation counts & peak live heap (--mode alloc) at 1T and 4T.
  3. Deterministic 1T Callgrind instruction counts (--mode callgrind) with
     --collect-atstart=no --toggle-collect=*measured_window*.
  4. Interleaved, balanced-order full-lifetime wall times & VmHWM RSS at 1T and 4T.

Every measurement asserts identical output hash across all 6 orgs against org0a.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import platform
import statistics
import subprocess
import sys
import time
from pathlib import Path

ORGS = ["org0a", "org0b", "org1", "org2", "org3", "org4"]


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


def list_workloads(bench_rel: Path, splits: set[str]) -> list[tuple[str, str]]:
    res = subprocess.run([str(bench_rel), "--list"], capture_output=True, text=True, check=True)
    out = []
    for line in res.stdout.strip().splitlines():
        name, split = line.strip().split("\t")
        if split in splits:
            out.append((name, split))
    return out


def run_verify(bench_rel: Path, workloads: list[tuple[str, str]]) -> None:
    for threads in (1, 4):
        for wl, split in workloads:
            res = subprocess.run(
                [str(bench_rel), "--mode", "verify", "--workload", wl, "--threads", str(threads)],
                capture_output=True,
                text=True,
            )
            if res.returncode != 0:
                raise RuntimeError(
                    f"VERIFY FAILED on {wl} ({split}) T={threads}:\n{res.stdout}\n{res.stderr}"
                )
            print(f"[verify T={threads}] {res.stdout.strip()}", flush=True)


def run_alloc(bench_alloc: Path, workloads: list[tuple[str, str]], orgs: list[str]) -> dict:
    results: dict = {}
    for threads in (1, 4):
        tkey = f"t{threads}"
        results[tkey] = {}
        for wl, split in workloads:
            results[tkey][wl] = {"split": split, "orgs": {}}
            ref_hash = None
            for org in orgs:
                res = subprocess.run(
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
                    capture_output=True,
                    text=True,
                    check=True,
                )
                row = parse_json_line(res.stdout)
                if ref_hash is None:
                    ref_hash = row["hash"]
                elif row["hash"] != ref_hash:
                    raise RuntimeError(
                        f"ALLOC HASH MISMATCH {wl} T={threads} {org}: {row['hash']} != {ref_hash}"
                    )
                results[tkey][wl]["orgs"][org] = row
            o0a = results[tkey][wl]["orgs"]["org0a"]
            o3 = results[tkey][wl]["orgs"]["org3"]
            print(
                f"[alloc T={threads}] {wl:<28} "
                f"org0a={o0a['allocs']:>8} allocs / {o0a['peak_live_bytes']/1e6:>6.2f} MB  |  "
                f"org3={o3['allocs']:>8} allocs / {o3['peak_live_bytes']/1e6:>6.2f} MB",
                flush=True,
            )
    return results


def run_callgrind(
    bench_rel: Path,
    workloads: list[tuple[str, str]],
    orgs: list[str],
    cg_dir: Path,
    reuse_cg: bool = False,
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
                    [str(bench_rel), "--mode", "callgrind", "--workload", wl, "--org", org, "--threads", "1"],
                    capture_output=True,
                    text=True,
                    check=True,
                )
                row = parse_json_line(res.stdout)
                row["ir"] = ir_cached
                row["wall_under_valgrind_s"] = 0.0
                row["callgrind_file"] = str(cg_out)
            else:
                cmd = [
                    "valgrind",
                    "--tool=callgrind",
                    "--collect-atstart=no",
                    "--toggle-collect=*measured_window*",
                    f"--callgrind-out-file={cg_out}",
                    str(bench_rel),
                    "--mode",
                    "callgrind",
                    "--workload",
                    wl,
                    "--org",
                    org,
                    "--threads",
                    "1",
                ]
                t0 = time.monotonic()
                res = subprocess.run(cmd, capture_output=True, text=True)
                dt = time.monotonic() - t0
                if res.returncode != 0:
                    raise RuntimeError(
                        f"CALLGRIND FAILED on {wl} {org}:\n{res.stdout}\n{res.stderr}"
                    )
                row = parse_json_line(res.stdout)
                ir = parse_callgrind_ir(cg_out)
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
    outer_iters: int,
    inner_rounds: int,
) -> dict:
    results: dict = {}
    for threads in (1, 4):
        tkey = f"t{threads}"
        results[tkey] = {}
        for wl, split in workloads:
            samples: dict[str, list[float]] = {o: [] for o in orgs}
            rss_kb: dict[str, list[int]] = {o: [] for o in orgs}
            meta: dict[str, dict] = {}
            ref_hash = None
            for it in range(outer_iters):
                # Balanced alternating order across outer iterations to cancel host drift
                order = orgs if (it % 2 == 0) else list(reversed(orgs))
                for org in order:
                    res = subprocess.run(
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
                        capture_output=True,
                        text=True,
                        check=True,
                    )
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
            wl_entry = {"split": split, "orgs": {}}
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


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--bench-rel", required=True, type=Path)
    ap.add_argument("--bench-alloc", required=True, type=Path)
    ap.add_argument("--splits", default="train,adverse")
    ap.add_argument("--workloads", default="", help="Optional comma-separated explicit workload names")
    ap.add_argument("--orgs", default=",".join(ORGS), help="Comma-separated orgs to measure")
    ap.add_argument("--out", required=True, type=Path)
    ap.add_argument("--cg-dir", required=True, type=Path)
    ap.add_argument("--outer-iters", type=int, default=3)
    ap.add_argument("--inner-rounds", type=int, default=3)
    ap.add_argument("--skip-callgrind", action="store_true")
    ap.add_argument("--reuse-cg", action="store_true")
    ap.add_argument("--skip-verify", action="store_true")
    args = ap.parse_args()

    orgs = [o.strip() for o in args.orgs.split(",") if o.strip()]
    splits = {s.strip() for s in args.splits.split(",") if s.strip()}
    if args.workloads.strip():
        wanted = {w.strip() for w in args.workloads.split(",") if w.strip()}
        all_wl = list_workloads(args.bench_rel, {"train", "heldout", "p2_heldout", "adverse"})
        workloads = [(w, s) for w, s in all_wl if w in wanted]
    else:
        workloads = list_workloads(args.bench_rel, splits)
    print(f"Selected {len(workloads)} workloads (orgs={orgs}):", flush=True)
    for wl, sp in workloads:
        print(f"  - {wl} ({sp})", flush=True)

    gates_path = Path("research/storage_organisations/FROZEN-GATES.json")
    gates_sha = hashlib.sha256(gates_path.read_bytes()).hexdigest() if gates_path.exists() else None
    p2_gates_path = Path("research/storage_organisations/PHASE2-FROZEN-GATES.json")
    p2_gates_sha = (
        hashlib.sha256(p2_gates_path.read_bytes()).hexdigest() if p2_gates_path.exists() else None
    )
    git_rev = subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip()

    if not args.skip_verify:
        run_verify(args.bench_rel, workloads)

    alloc_res = run_alloc(args.bench_alloc, workloads, orgs)
    wall_res = run_wall(args.bench_rel, workloads, orgs, args.outer_iters, args.inner_rounds)
    cg_res = (
        {}
        if args.skip_callgrind
        else run_callgrind(args.bench_rel, workloads, orgs, args.cg_dir, reuse_cg=args.reuse_cg)
    )

    payload = {
        "meta": {
            "timestamp_utc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
            "git_head": git_rev,
            "frozen_gates_sha256": gates_sha,
            "phase2_frozen_gates_sha256": p2_gates_sha,
            "platform": platform.platform(),
            "cpu_count": os.cpu_count(),
            "splits": sorted(splits),
            "orgs": orgs,
            "outer_iters": args.outer_iters,
            "inner_rounds": args.inner_rounds,
        },
        "alloc": alloc_res,
        "wall": wall_res,
        "callgrind": cg_res,
    }
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(json.dumps(payload, indent=2) + "\n", encoding="utf-8")
    print(f"\nSaved full receipts to {args.out}", flush=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())
