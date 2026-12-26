#!/usr/bin/env python3
"""Run calibration or held-out measurements for Perf Swarm 5.

Strictly enforces separation of binaries:
  - bin_release:  clean 7b97888 (--release --features avro,parquet) -> wall/user/sys/minflt/maxrss + callgrind
  - bin_alloc:    research branch (--release --features avro,parquet,alloc-stats) -> exact 1T allocs/bytes/peak_live
  - bin_counters: research branch (--release --features avro,parquet,cost-counters) -> deterministic op counts

Usage:
  run_calibration.py --split calibration --phase counters|allocs|callgrind|timings|micros|all
  run_calibration.py --split heldout     --phase counters  # ONLY counters before Checkpoint 3!
  run_calibration.py --split heldout     --phase allocs|callgrind|timings|all  # AFTER Checkpoint 3!
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import subprocess
import sys
from pathlib import Path

from parse_callgrind import parse_callgrind

CAMPAIGN_DIR = Path(__file__).resolve().parent.parent
MANIFEST = json.loads((CAMPAIGN_DIR / "corpora_manifest.json").read_text())
DATA_ROOT = Path("/tmp/perf-swarm-5-data")
SCHEMAS_DIR = DATA_ROOT / "schemas"
CG_SLICES_DIR = DATA_ROOT / "cg_slices"
TMP_CG = Path("/tmp/perf-swarm-5-cg")

BIN_RELEASE = Path("/tmp/perf-swarm-5-target-base/release/examples/cost_bench")
BIN_ALLOC = Path("/tmp/perf-swarm-5-target-alloc/release/examples/cost_bench")
BIN_COUNTERS = Path("/tmp/perf-swarm-5-target-counters/release/examples/cost_bench")


def build_cmd_for_corpus(name: str, entry: dict, use_cg_slice: bool = False) -> tuple[str, list[str]]:
    """Return (cmd_kind, args_after_binary) for the primary workload of a corpus."""
    mode = entry["mode"]
    pq_path = entry.get("parquet_path", "")
    if use_cg_slice and pq_path and mode in (
        "claims_strict", "claims_nonstrict", "claims_strict_and_infer",
        "map_labels_pipe", "map_aliases_pipe", "map_descriptions_pipe",
        "sitelinks_pipe", "pp_claims_pipe", "syn_narrow_pipe", "syn_wide_pipe",
    ):
        cand = CG_SLICES_DIR / f"{name}.parquet"
        if cand.exists():
            pq_path = str(cand)

    if mode in ("claims_strict", "claims_strict_and_infer"):
        return "pipe", ["pipe", pq_path, entry["column"], "claims_strict", str(SCHEMAS_DIR / "claims.avsc")]
    if mode == "claims_nonstrict":
        return "pipe", ["pipe", pq_path, entry["column"], "claims_nonstrict", str(SCHEMAS_DIR / "claims.avsc")]
    if mode == "map_labels_pipe":
        return "pipe", ["pipe", pq_path, entry["column"], "map_labels_pipe", str(SCHEMAS_DIR / "labels.avsc")]
    if mode == "map_aliases_pipe":
        return "pipe", ["pipe", pq_path, entry["column"], "map_aliases_pipe", str(SCHEMAS_DIR / "aliases.avsc")]
    if mode == "map_descriptions_pipe":
        return "pipe", ["pipe", pq_path, entry["column"], "map_descriptions_pipe", str(SCHEMAS_DIR / "descriptions.avsc")]
    if mode == "sitelinks_pipe":
        return "pipe", ["pipe", pq_path, entry["column"], "sitelinks_pipe", str(SCHEMAS_DIR / "sitelinks.avsc")]
    if mode == "pp_claims_pipe":
        return "pipe", ["pipe", pq_path, entry["column"], "pp_claims_pipe", str(SCHEMAS_DIR / "pp_claims.avsc")]
    if mode == "syn_narrow_pipe":
        return "pipe", ["pipe", pq_path, entry["column"], "syn_narrow_pipe", str(SCHEMAS_DIR / "syn_narrow.avsc")]
    if mode == "syn_wide_pipe":
        return "pipe", ["pipe", pq_path, entry["column"], "syn_wide_pipe", str(SCHEMAS_DIR / "syn_wide.avsc")]
    if mode == "claims_infer":
        return "infer", ["infer", entry["parquet_path"], entry["column"], "claims_infer"]
    if mode == "map_labels":
        return "infer", ["infer", entry["parquet_path"], entry["column"], "map_labels"]
    if mode == "map_aliases":
        return "infer", ["infer", entry["parquet_path"], entry["column"], "map_aliases"]
    if mode == "map_descriptions":
        return "infer", ["infer", entry["parquet_path"], entry["column"], "map_descriptions"]
    if mode == "sitelinks":
        return "infer", ["infer", entry["parquet_path"], entry["column"], "sitelinks_forced"]
    if mode == "pp_claims_extract_infer":
        return "infer", ["infer", entry["parquet_path"], entry["column"], "pp_claims_extract_infer"]
    if mode == "hetero_avro":
        return "infer", ["infer", entry["ndjson_path"], entry["column"], "hetero_avro"]
    if mode == "fallback_no_delim":
        return "infer", ["infer", entry["ndjson_path"], entry["column"], "default_nodelim"]
    if mode == "array_blob_nodelim":
        return "infer", ["infer", entry["array_json_path"], entry["column"], "array_blob_nodelim"]
    if mode == "events_and_forced_map":
        return "infer", ["infer", entry["ndjson_path"], entry["column"], "forced_payload"]
    if mode == "unify_maps_high_churn":
        return "infer", ["infer", entry["ndjson_path"], entry["column"], "unify_maps"]
    return "infer", ["infer", entry.get("ndjson_path", entry["parquet_path"]), entry["column"], "default_ndjson"]


def run_json(cmd: list[str], env: dict[str, str]) -> dict:
    out = subprocess.check_output(cmd, env=env, text=True)
    for line in reversed(out.splitlines()):
        line = line.strip()
        if line.startswith("{") and line.endswith("}"):
            return json.loads(line)
    raise RuntimeError(f"No JSON line in output of {cmd}:\n{out}")


def verify_distinct_binaries() -> dict[str, str]:
    hashes = {}
    for label, p in [("release", BIN_RELEASE), ("alloc", BIN_ALLOC), ("counters", BIN_COUNTERS)]:
        if p.exists():
            hashes[label] = hashlib.sha256(p.read_bytes()).hexdigest()[:16]
    vals = list(hashes.values())
    assert len(vals) == len(set(vals)), f"Duplicate binary hashes detected! {hashes}"
    return hashes


def collect_counters(split: str, out_dir: Path) -> None:
    corpora = MANIFEST[split]
    env = dict(os.environ, RAYON_NUM_THREADS="1")
    results = {}
    for name, entry in corpora.items():
        cmd_kind, base_args = build_cmd_for_corpus(name, entry, use_cg_slice=False)
        _, slice_args = build_cmd_for_corpus(name, entry, use_cg_slice=True)
        cg_rows = entry["callgrind_rows"]
        print(f"[counters:{split}] {name} (full + cg_slice={cg_rows})", file=sys.stderr, flush=True)
        full_1 = run_json([str(BIN_COUNTERS), *base_args, "--runs", "1"], env)
        full_2 = run_json([str(BIN_COUNTERS), *base_args, "--runs", "1"], env)
        assert full_1["counters"] == full_2["counters"], f"Non-deterministic counters on {name}!"
        limit_args = [] if cmd_kind == "pipe" and (CG_SLICES_DIR / f"{name}.parquet").exists() else ["--limit", str(cg_rows)]
        slice_res = run_json([str(BIN_COUNTERS), *slice_args, *limit_args, "--runs", "1"], env)
        results[name] = {
            "cmd": cmd_kind,
            "mode": entry["mode"],
            "rows": full_1["rows"],
            "bytes": full_1["bytes"],
            "cg_rows": slice_res["rows"],
            "cg_bytes": slice_res["bytes"],
            "deterministic_verified": True,
            "counters": full_1["counters"],
            "cg_slice_counters": slice_res["counters"],
        }
    out_dir.mkdir(parents=True, exist_ok=True)
    (out_dir / "counters.json").write_text(json.dumps(results, indent=2) + "\n")
    print(f"Wrote {out_dir / 'counters.json'}")


def collect_allocs(split: str, out_dir: Path) -> None:
    corpora = MANIFEST[split]
    env = dict(os.environ, RAYON_NUM_THREADS="1")
    results = {}
    for name, entry in corpora.items():
        cmd_kind, slice_args = build_cmd_for_corpus(name, entry, use_cg_slice=True)
        cg_rows = entry["callgrind_rows"]
        limit_args = [] if cmd_kind == "pipe" and (CG_SLICES_DIR / f"{name}.parquet").exists() else ["--limit", str(cg_rows)]
        print(f"[allocs:{split}] {name} (cg_rows={cg_rows})", file=sys.stderr, flush=True)
        res = run_json([str(BIN_ALLOC), *slice_args, *limit_args, "--runs", "1"], env)
        stages = res.get("alloc_stages", [])
        results[name] = {
            "cmd": cmd_kind,
            "mode": entry["mode"],
            "rows": res["rows"],
            "bytes": res["bytes"],
            "stages": stages,
            "total_allocs": sum(s["allocations"] for s in stages),
            "total_bytes": sum(s["bytes"] for s in stages),
            "max_peak_live": max((s["peak_live"] for s in stages), default=0),
        }
    out_dir.mkdir(parents=True, exist_ok=True)
    (out_dir / "allocs.json").write_text(json.dumps(results, indent=2) + "\n")
    print(f"Wrote {out_dir / 'allocs.json'}")


def collect_callgrind(split: str, out_dir: Path) -> None:
    TMP_CG.mkdir(parents=True, exist_ok=True)
    corpora = MANIFEST[split]
    env = dict(os.environ, RAYON_NUM_THREADS="1")
    results = {}
    for name, entry in corpora.items():
        cmd_kind, slice_args = build_cmd_for_corpus(name, entry, use_cg_slice=True)
        cg_rows = entry["callgrind_rows"]
        limit_args = [] if cmd_kind == "pipe" and (CG_SLICES_DIR / f"{name}.parquet").exists() else ["--limit", str(cg_rows)]
        cg_file = TMP_CG / f"cg.{split}.{name}.out"
        print(f"[callgrind:{split}] {name} (cg_rows={cg_rows})", file=sys.stderr, flush=True)
        subprocess.run(
            [
                "valgrind", "--tool=callgrind",
                "--cache-sim=yes", "--branch-sim=yes",
                "--toggle-collect=cost_bench::measured::on_the_pool*",
                f"--callgrind-out-file={cg_file}",
                str(BIN_RELEASE), *slice_args, *limit_args, "--runs", "1",
            ],
            env=env, check=True, capture_output=True,
        )
        parsed = parse_callgrind(cg_file)
        if parsed["totals"].get("Ir", 0) == 0:
            raise RuntimeError(f"Callgrind captured Ir=0 on {name}! Check toggle-collect symbol.")
        parsed["cmd"] = cmd_kind
        parsed["mode"] = entry["mode"]
        parsed["rows"] = cg_rows
        parsed["full_rows"] = entry["rows"]
        results[name] = parsed
    out_dir.mkdir(parents=True, exist_ok=True)
    (out_dir / "callgrind.json").write_text(json.dumps(results, indent=2) + "\n")
    print(f"Wrote {out_dir / 'callgrind.json'}")


def collect_timings(split: str, out_dir: Path, runs: int = 6) -> None:
    corpora = MANIFEST[split]
    results = {}
    for name, entry in corpora.items():
        cmd_kind, base_args = build_cmd_for_corpus(name, entry, use_cg_slice=False)
        print(f"[timings:{split}] {name} (1T/2T/4T + purge_off, runs={runs})", file=sys.stderr, flush=True)
        entry_res: dict = {
            "cmd": cmd_kind,
            "mode": entry["mode"],
            "rows": entry["rows"],
            "bytes": entry["bytes"],
            "threads": {},
        }
        for th in (1, 2, 4):
            env = dict(os.environ, RAYON_NUM_THREADS=str(th))
            r = run_json([str(BIN_RELEASE), *base_args, "--runs", str(runs)], env)
            entry_res["threads"][str(th)] = r
        env_np = dict(os.environ, RAYON_NUM_THREADS="4", MIMALLOC_PURGE_DELAY="-1")
        entry_res["purge_off_4t"] = run_json([str(BIN_RELEASE), *base_args, "--runs", str(runs)], env_np)
        env_np1 = dict(os.environ, RAYON_NUM_THREADS="1", MIMALLOC_PURGE_DELAY="-1")
        entry_res["purge_off_1t"] = run_json([str(BIN_RELEASE), *base_args, "--runs", str(runs)], env_np1)
        results[name] = entry_res
    out_dir.mkdir(parents=True, exist_ok=True)
    (out_dir / "timings.json").write_text(json.dumps(results, indent=2) + "\n")
    print(f"Wrote {out_dir / 'timings.json'}")


def collect_micros(out_dir: Path) -> None:
    TMP_CG.mkdir(parents=True, exist_ok=True)
    env = dict(os.environ, RAYON_NUM_THREADS="1")
    c0_pq = str(DATA_ROOT / "bench-data/c0.parquet")
    c0_slice = str(CG_SLICES_DIR / "cal_wd_c0_claims_strict.parquet")
    results: dict = {"micros": {}, "norms": {}}
    specs = [
        ("validate_serde_once", c0_pq, "claims", 200),
        ("simd_tape", c0_pq, "claims", 200),
        ("arrow_string_floor", c0_pq, "claims", 200),
        ("value_parse_only", c0_pq, "claims", 100),
        ("parquet_read", c0_slice if Path(c0_slice).exists() else c0_pq, "claims", 200),
        ("extract_keyed", c0_pq, "claims", 1000),
        ("extract_all", c0_pq, "claims", 200),
        ("extract_value", c0_pq, "claims", 50),
    ]
    for kind, path, col, lim in specs:
        print(f"[micro] {kind} (limit={lim})", file=sys.stderr, flush=True)
        res = run_json([str(BIN_RELEASE), "micro", kind, path, col, "--limit", str(lim), "--runs", "5"], env)
        cg_file = TMP_CG / f"cg.micro.{kind}.out"
        subprocess.run(
            [
                "valgrind", "--tool=callgrind",
                "--cache-sim=yes", "--branch-sim=yes",
                "--toggle-collect=cost_bench::measured::on_the_pool*",
                f"--callgrind-out-file={cg_file}",
                str(BIN_RELEASE), "micro", kind, path, col, "--limit", str(lim), "--runs", "1",
            ],
            env=env, check=True, capture_output=True,
        )
        res["cg"] = parse_callgrind(cg_file, top_n=20)
        results["micros"][kind] = res

    # Also collect norm comparisons (arrow_plan vs arrow_plan_strict vs arrow_to_json vs value_path vs value_to_json)
    norm_specs = [
        ("labels_arrow_plan", c0_pq, "labels", "arrow_plan", str(SCHEMAS_DIR / "labels.avsc"), "labels", 1000),
        ("labels_arrow_strict", c0_pq, "labels", "arrow_plan_strict", str(SCHEMAS_DIR / "labels.avsc"), "labels", 1000),
        ("labels_arrow_to_json", c0_pq, "labels", "arrow_to_json", str(SCHEMAS_DIR / "labels.avsc"), "labels", 1000),
        ("labels_value_path", c0_pq, "labels", "value_path", str(SCHEMAS_DIR / "labels.avsc"), "labels", 1000),
        ("labels_value_to_json", c0_pq, "labels", "value_to_json", str(SCHEMAS_DIR / "labels.avsc"), "labels", 1000),
        ("claims_arrow_plan", c0_pq, "claims", "arrow_plan", str(SCHEMAS_DIR / "claims.avsc"), "claims", 100),
        ("claims_arrow_strict", c0_pq, "claims", "arrow_plan_strict", str(SCHEMAS_DIR / "claims.avsc"), "claims", 100),
        ("claims_arrow_to_json", c0_pq, "claims", "arrow_to_json", str(SCHEMAS_DIR / "claims.avsc"), "claims", 100),
        ("claims_value_path", c0_pq, "claims", "value_path", str(SCHEMAS_DIR / "claims.avsc"), "claims", 100),
        ("claims_value_to_json", c0_pq, "claims", "value_to_json", str(SCHEMAS_DIR / "claims.avsc"), "claims", 100),
    ]
    for label, path, col, nmode, avsc, wrap, lim in norm_specs:
        print(f"[norm] {label} (limit={lim})", file=sys.stderr, flush=True)
        cmd_tail = ["norm", path, col, nmode, avsc, "--wrap-root", wrap, "--limit", str(lim)]
        res = run_json([str(BIN_RELEASE), *cmd_tail, "--runs", "5"], env)
        cres = run_json([str(BIN_COUNTERS), *cmd_tail, "--runs", "1"], env)
        res["counters"] = cres.get("counters", {})
        cg_file = TMP_CG / f"cg.norm.{label}.out"
        subprocess.run(
            [
                "valgrind", "--tool=callgrind",
                "--cache-sim=yes", "--branch-sim=yes",
                "--toggle-collect=cost_bench::measured::on_the_pool*",
                f"--callgrind-out-file={cg_file}",
                str(BIN_RELEASE), *cmd_tail, "--runs", "1",
            ],
            env=env, check=True, capture_output=True,
        )
        res["cg"] = parse_callgrind(cg_file, top_n=15)
        results["norms"][label] = res

    out_dir.mkdir(parents=True, exist_ok=True)
    # Keep top-level keys compatible with fit_model.py (flatten micros + keep norms)
    flat = dict(results["micros"])
    flat["_norms"] = results["norms"]
    (out_dir / "micros.json").write_text(json.dumps(flat, indent=2) + "\n")
    print(f"Wrote {out_dir / 'micros.json'}")


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--split", choices=["calibration", "heldout"], required=True)
    ap.add_argument("--phase", choices=["counters", "allocs", "callgrind", "timings", "micros", "all"], required=True)
    ap.add_argument("--runs", type=int, default=6)
    args = ap.parse_args()

    hashes = verify_distinct_binaries()
    print(f"Binary SHA256 prefixes: {hashes}", file=sys.stderr)
    out_dir = CAMPAIGN_DIR / "data" / args.split
    if args.phase in ("counters", "all"):
        collect_counters(args.split, out_dir)
    if args.phase in ("allocs", "all"):
        collect_allocs(args.split, out_dir)
    if args.phase in ("callgrind", "all"):
        collect_callgrind(args.split, out_dir)
    if args.phase in ("timings", "all"):
        collect_timings(args.split, out_dir, args.runs)
    if args.phase in ("micros", "all") and args.split == "calibration":
        collect_micros(out_dir)


if __name__ == "__main__":
    main()
