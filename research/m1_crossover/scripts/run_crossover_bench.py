#!/usr/bin/env python3
"""Reproducible runner for the M1 proof-to-implementation crossover benchmarks.

Builds isolated release binaries in `/tmp/m1-target-*` (NEVER enabling `cost-counters`
or `alloc-stats` on timing or Callgrind binaries!), enforces the parity gate across
all semantics-preserving arms, then collects:
  - crossover_parity.json
  - crossover_timings.json   (solo ABBA, 1T & 4T, 5 reps)
  - crossover_callgrind.json (1T Valgrind Callgrind, --toggle-collect='*measured*')
  - crossover_allocs.json    (1T alloc-stats)
  - crossover_counters.json  (1T cost-counters)
"""

from __future__ import annotations

import argparse
import json
import os
import re
import statistics
import subprocess
import sys
import tempfile
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[3]
DATA_DIR = REPO_ROOT / "research" / "m1_crossover" / "data"
DATA_DIR.mkdir(parents=True, exist_ok=True)

ARMS = {
    "baseline": "avro,parquet",
    "m1_early_map": "avro,parquet,m1-early-map",
    "m1_forced_dag": "avro,parquet,m1-forced-dag-bypass",
    "m1_both": "avro,parquet,m1-early-map,m1-forced-dag-bypass",
    "m1_sem_corr": "avro,parquet,m1-semantic-correction-postmerge",
}

INFER_WORKLOADS = [
    # Class 1: Admissible forced-map scalars
    "synth_wide_forced_str",
    "synth_outer_rec_forced_str",
    "c0_labels_forced",
    "c0_descriptions_forced",
    "r50_labels_forced",
    "r50_descriptions_forced",
    # Class 2: Map-shaped real Wikidata workloads
    "c0_sitelinks_forced",
    "c0_labels_prod",
    "c0_aliases_prod",
    # Class 3: Nested claims (M1 inactive)
    "c0_claims_prod",
    "s30_claims_prod",
    "pp_claims_30",
    # Class 4: Adversarial fallback / edge cases
    "late_incompat_last_row",
    "early_incompat_row0",
    "dup_key_homog",
    "dup_key_mixed_ce13",
    "outer_null_absent",
    "nested_forced_map",
    "ce8_no_unify_forced",
]

COLD_PIPE_WORKLOADS = [
    "c0_labels_forced",
    "c0_descriptions_forced",
    "c0_sitelinks_forced",
    "c0_claims_prod",
]

CALLGRIND_TARGETS = [
    ("synth_wide_forced_str", "infer"),
    ("synth_outer_rec_forced_str", "infer"),
    ("c0_labels_forced", "infer"),
    ("c0_descriptions_forced", "infer"),
    ("c0_sitelinks_forced", "infer"),
    ("late_incompat_last_row", "infer"),
    ("c0_labels_forced", "cold_pipe"),
    ("c0_sitelinks_forced", "cold_pipe"),
]

# Arm configurations to test (label, binary_arm, policy)
TIMING_ARMS = [
    ("baseline", "baseline", None),
    ("m1_early_allow_empty", "m1_early_map", "allow_empty"),
    ("m1_early_strict", "m1_early_map", "strict"),
    ("m1_forced_dag", "m1_forced_dag", None),
    ("m1_both_allow_empty", "m1_both", "allow_empty"),
    ("m1_sem_corr", "m1_sem_corr", None),
]

SEM_PRESERVING_LABELS = [
    "baseline",
    "m1_early_allow_empty",
    "m1_early_strict",
    "m1_forced_dag",
    "m1_both_allow_empty",
]


def build_binary(arm: str, suffix: str, extra_features: str) -> Path:
    features = ARMS[arm] + (f",{extra_features}" if extra_features else "")
    bin_dir = Path("/tmp/m1-bins")
    bin_dir.mkdir(parents=True, exist_ok=True)
    out_bin = bin_dir / f"m1_crossover_bench_{arm}{suffix}"
    if out_bin.exists():
        print(f"[SKIP] {arm}{suffix} already at {out_bin}", flush=True)
        return out_bin
    cmd = [
        "cargo",
        "build",
        "--release",
        "-p",
        "genson-core",
        "--example",
        "m1_crossover_bench",
        "--features",
        features,
    ]
    env = os.environ.copy()
    if extra_features == "":
        env["CARGO_PROFILE_RELEASE_STRIP"] = "none"
    print(f"[BUILD] {arm}{suffix} ({features})", flush=True)
    subprocess.run(cmd, cwd=REPO_ROOT, env=env, check=True)
    src_bin = REPO_ROOT / "target" / "release" / "examples" / "m1_crossover_bench"
    import shutil
    shutil.copy2(src_bin, out_bin)
    return out_bin


def run_once(
    binary: Path,
    workload: str,
    mode: str,
    threads: int,
    policy: str | None = None,
    runs: int = 1,
) -> dict:
    env = os.environ.copy()
    env["RAYON_NUM_THREADS"] = str(threads)
    env["GENSON_PARALLEL"] = "1"
    if policy is not None:
        env["GENSON_M1_POLICY"] = policy
    else:
        env.pop("GENSON_M1_POLICY", None)
    cmd = [str(binary), "--workload", workload, "--mode", mode, "--runs", str(runs)]
    proc = subprocess.run(cmd, env=env, capture_output=True, text=True, check=True)
    line = [ln for ln in proc.stdout.splitlines() if ln.strip().startswith("{")][-1]
    return json.loads(line)


def parse_callgrind_out(path: Path) -> dict:
    events: list[str] = []
    totals: dict[str, int] = {}
    for line in path.read_text(encoding="utf-8", errors="replace").splitlines():
        if line.startswith("events:"):
            events = line.split()[1:]
        elif line.startswith("summary:"):
            vals = [int(x) for x in line.split()[1:]]
            totals = dict(zip(events, vals))
    return totals


def run_callgrind(
    binary: Path, workload: str, mode: str, policy: str | None = None
) -> dict:
    env = os.environ.copy()
    env["RAYON_NUM_THREADS"] = "1"
    env["GENSON_PARALLEL"] = "1"
    if policy is not None:
        env["GENSON_M1_POLICY"] = policy
    else:
        env.pop("GENSON_M1_POLICY", None)
    with tempfile.NamedTemporaryFile(suffix=".cg", delete=False) as tf:
        cg_out = Path(tf.name)
    try:
        cmd = [
            "valgrind",
            "--tool=callgrind",
            "--cache-sim=yes",
            "--toggle-collect=m1_crossover_bench::measured::on_the_pool*",
            f"--callgrind-out-file={cg_out}",
            str(binary),
            "--workload",
            workload,
            "--mode",
            mode,
            "--runs",
            "1",
        ]
        proc = subprocess.run(cmd, env=env, capture_output=True, text=True, check=True)
        totals = parse_callgrind_out(cg_out)
        if totals.get("Ir", 0) == 0:
            raise RuntimeError(
                f"Callgrind captured Ir=0 on {mode}:{workload} ({binary})! Check toggle-collect symbol."
            )
        line = [ln for ln in proc.stdout.splitlines() if ln.strip().startswith("{")][-1]
        meta = json.loads(line)
        return {
            "Ir": totals.get("Ir", 0),
            "D1mr": totals.get("D1mr", 0),
            "DLmr": totals.get("DLmr", 0),
            "raw_summary": totals,
            "schema_hash": meta["schema_hash"],
            "avro_hash": meta["avro_hash"],
            "arrow_hash": meta["arrow_hash"],
        }
    finally:
        cg_out.unlink(missing_ok=True)


def summarise(vals: list[float]) -> dict:
    s = sorted(vals)
    n = len(s)
    med = statistics.median(s)
    q1 = s[n // 4]
    q3 = s[(3 * n) // 4]
    return {
        "median": round(med, 4),
        "iqr": round(q3 - q1, 4),
        "min": round(s[0], 4),
        "max": round(s[-1], 4),
        "samples": [round(x, 4) for x in vals],
    }


def verify_bins(
    clean_bins: dict[str, Path],
    counter_bins: dict[str, Path],
    alloc_bins: dict[str, Path],
) -> int:
    import hashlib
    from datetime import datetime, timezone

    source_files = [
        REPO_ROOT / "genson-core" / "examples" / "m1_crossover_bench.rs",
        REPO_ROOT / "genson-core" / "src" / "schema.rs",
        REPO_ROOT / "genson-core" / "src" / "genson_rs" / "interned.rs",
        REPO_ROOT / "genson-core" / "Cargo.toml",
    ]
    source_mtimes = {
        str(p.relative_to(REPO_ROOT)): p.stat().st_mtime for p in source_files
    }
    max_src_mtime = max(source_mtimes.values())

    all_bins: list[tuple[str, str, Path]] = []
    for arm, p in clean_bins.items():
        all_bins.append((f"{arm}", "clean", p))
    for arm, p in counter_bins.items():
        all_bins.append((f"{arm}-counters", "counters", p))
    for arm, p in alloc_bins.items():
        all_bins.append((f"{arm}-alloc", "alloc", p))

    if len(all_bins) != 14:
        raise RuntimeError(f"expected 14 binaries, got {len(all_bins)}")

    records = []
    seen_shas: dict[str, str] = {}
    for label, kind, path in all_bins:
        if not path.exists():
            raise RuntimeError(f"missing binary: {path}")
        st = path.stat()
        if st.st_mtime <= max_src_mtime:
            raise RuntimeError(
                f"stale binary {label}: mtime={st.st_mtime} <= max_src_mtime={max_src_mtime}"
            )
        sha = hashlib.sha256(path.read_bytes()).hexdigest()
        if sha in seen_shas:
            raise RuntimeError(
                f"duplicate binary SHA-256 between {label} and {seen_shas[sha]}: {sha}"
            )
        seen_shas[sha] = label
        has_on_the_pool = None
        if kind == "clean":
            nm = subprocess.run(
                ["nm", "-C", str(path)],
                capture_output=True,
                text=True,
                check=True,
            )
            has_on_the_pool = "m1_crossover_bench::measured::on_the_pool" in nm.stdout
            if not has_on_the_pool:
                raise RuntimeError(
                    f"clean binary {label} missing m1_crossover_bench::measured::on_the_pool symbol"
                )
        records.append(
            {
                "label": label,
                "kind": kind,
                "path": str(path),
                "size_bytes": st.st_size,
                "mtime_utc": datetime.fromtimestamp(st.st_mtime, tz=timezone.utc).isoformat(),
                "sha256": sha,
                "has_on_the_pool_symbol": has_on_the_pool,
            }
        )

    # Functional provenance probes proving the compiled binaries match repaired source
    ce8_base = run_once(clean_bins["baseline"], "ce8_no_unify_forced", "infer", 1, None, 1)
    ce8_sem = run_once(clean_bins["m1_sem_corr"], "ce8_no_unify_forced", "infer", 1, None, 1)
    if ce8_base["schema_hash"] == ce8_sem["schema_hash"]:
        raise RuntimeError(
            "CE8 provenance probe failed: baseline and m1_sem_corr returned identical schema_hash"
        )

    cp_clean = run_once(clean_bins["baseline"], "c0_labels_forced", "cold_pipe", 1, None, 1)
    if cp_clean["arrow_hash"] == "0000000000000000":
        raise RuntimeError("cold_pipe clean probe returned zero arrow_hash")

    cp_alloc = run_once(alloc_bins["baseline"], "c0_labels_forced", "cold_pipe", 1, None, 1)
    stage_names = [s["stage"] for s in cp_alloc.get("allocs", {}).get("stages", [])]
    stage_map = {s["stage"]: s for s in cp_alloc.get("allocs", {}).get("stages", [])}
    for req_stage in ("stage_decode", "stage_conform"):
        if req_stage not in stage_map or stage_map[req_stage]["allocations"] <= 0:
            raise RuntimeError(
                f"cold_pipe alloc probe missing non-zero {req_stage}; stages={stage_names}"
            )

    cp_cnt = run_once(counter_bins["baseline"], "c0_labels_forced", "cold_pipe", 1, None, 1)
    cnts = cp_cnt.get("counters", {})
    if cnts.get("typed_put_map_entry", 0) <= 0:
        raise RuntimeError(
            f"cold_pipe counters probe has typed_put_map_entry={cnts.get('typed_put_map_entry', 0)}"
        )
    # Single inference pass check on c0_labels_forced (10,000 rows, 13,236,753 bytes):
    # tape_lex_byte for infer + normalise should be ~2x bytes (26.5M), NOT ~3x bytes (~40M)!
    tlb = cnts.get("tape_lex_byte", 0)
    single_bytes = cp_cnt["bytes"]
    if tlb > single_bytes * 2.5:
        raise RuntimeError(
            f"cold_pipe counters probe suggests double inference! tape_lex_byte={tlb}, input_bytes={single_bytes}"
        )

    out = {
        "schema_version": "1.0.0",
        "git_head": subprocess.check_output(
            ["git", "rev-parse", "HEAD"], cwd=REPO_ROOT, text=True
        ).strip(),
        "source_mtimes_utc": {
            k: datetime.fromtimestamp(v, tz=timezone.utc).isoformat()
            for k, v in source_mtimes.items()
        },
        "binary_count": len(records),
        "all_shas_distinct": True,
        "all_newer_than_sources": True,
        "all_clean_have_on_the_pool": True,
        "probes": {
            "ce8_baseline_schema_hash": ce8_base["schema_hash"],
            "ce8_sem_corr_schema_hash": ce8_sem["schema_hash"],
            "ce8_diverges_as_expected": True,
            "cold_pipe_labels_arrow_hash": cp_clean["arrow_hash"],
            "cold_pipe_labels_avro_hash": cp_clean["avro_hash"],
            "cold_pipe_labels_alloc_stages": stage_map,
            "cold_pipe_labels_typed_put_map_entry": cnts.get("typed_put_map_entry", 0),
            "cold_pipe_labels_tape_lex_byte": tlb,
            "cold_pipe_labels_input_bytes": single_bytes,
            "cold_pipe_single_inference_confirmed": True,
        },
        "binaries": records,
    }
    out_path = DATA_DIR / "binary_provenance.json"
    out_path.write_text(json.dumps(out, indent=2) + "\n")
    print(f"BINARY PROVENANCE OK: 14 distinct up-to-date binaries verified -> {out_path}")
    print(
        f"  CE8: base={ce8_base['schema_hash']} sem_corr={ce8_sem['schema_hash']} | "
        f"cold_pipe arrow={cp_clean['arrow_hash']} | "
        f"decode_allocs={stage_map['stage_decode']['allocations']} "
        f"conform_allocs={stage_map['stage_conform']['allocations']} | "
        f"typed_put_map_entry={cnts['typed_put_map_entry']} tape_lex_byte={tlb} (bytes={single_bytes})"
    )
    return 0


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--reps", type=int, default=5)
    ap.add_argument("--skip-callgrind", action="store_true")
    ap.add_argument("--only-build", action="store_true")
    ap.add_argument(
        "--phase",
        default="all",
        choices=[
            "all",
            "build_clean",
            "build_counters",
            "build_allocs",
            "verify_bins",
            "parity",
            "timings",
            "parity_timings",
            "counters_allocs",
            "callgrind",
        ],
    )
    ap.add_argument(
        "--workload-filter",
        default="",
        help="Comma-separated substrings to select targets (matches 'mode:workload')",
    )
    ap.add_argument(
        "--threads",
        type=int,
        default=0,
        choices=[0, 1, 4],
        help="Thread count for timings phase (0 = both 1T and 4T)",
    )
    ap.add_argument(
        "--cg-filter",
        default="",
        help="Comma-separated substrings to select Callgrind targets (e.g. 'synth_,infer:c0_labels')",
    )
    args = ap.parse_args()

    bin_dir = Path("/tmp/m1-bins")
    clean_bins = {arm: bin_dir / f"m1_crossover_bench_{arm}" for arm in ARMS}
    counter_bins = {
        arm: bin_dir / f"m1_crossover_bench_{arm}-counters"
        for arm in ["baseline", "m1_early_map", "m1_forced_dag", "m1_both", "m1_sem_corr"]
    }
    alloc_bins = {
        arm: bin_dir / f"m1_crossover_bench_{arm}-alloc"
        for arm in ["baseline", "m1_early_map", "m1_forced_dag", "m1_both"]
    }

    if args.phase in ("all", "build_clean"):
        clean_bins = {arm: build_binary(arm, "", "") for arm in ARMS}
    if args.phase in ("all", "build_counters"):
        counter_bins = {
            arm: build_binary(arm, "-counters", "cost-counters")
            for arm in ["baseline", "m1_early_map", "m1_forced_dag", "m1_both", "m1_sem_corr"]
        }
    if args.phase in ("all", "build_allocs"):
        alloc_bins = {
            arm: build_binary(arm, "-alloc", "alloc-stats")
            for arm in ["baseline", "m1_early_map", "m1_forced_dag", "m1_both"]
        }
    if args.only_build or args.phase in ("build_clean", "build_counters", "build_allocs"):
        return 0

    if args.phase == "verify_bins":
        return verify_bins(clean_bins, counter_bins, alloc_bins)

    all_targets = [(w, "infer") for w in INFER_WORKLOADS] + [
        (w, "cold_pipe") for w in COLD_PIPE_WORKLOADS
    ]
    w_filters = [f.strip() for f in args.workload_filter.split(",") if f.strip()]

    def target_selected(workload: str, mode: str) -> bool:
        key = f"{mode}:{workload}"
        return (not w_filters) or any(f in key for f in w_filters)

    # 1. Parity gate (must have 0 mismatches across all semantics-preserving arms!)
    if args.phase in ("all", "parity", "parity_timings"):
        print("\n=== [1/4] Parity Gate ===", flush=True)
        parity: dict = {"mismatches": [], "sem_corr_deltas": [], "results": {}}
        for workload, mode in all_targets:
            key = f"{mode}:{workload}"
            parity["results"][key] = {}
            base_res = run_once(clean_bins["baseline"], workload, mode, 1, None, 1)
            base_sig = (
                base_res["schema_hash"],
                base_res["avro_hash"],
                base_res["arrow_hash"],
                base_res["processed_count"],
            )
            for label, arm, pol in TIMING_ARMS:
                res = (
                    base_res
                    if label == "baseline"
                    else run_once(clean_bins[arm], workload, mode, 1, pol, 1)
                )
                sig = (
                    res["schema_hash"],
                    res["avro_hash"],
                    res["arrow_hash"],
                    res["processed_count"],
                )
                parity["results"][key][label] = {
                    "schema_hash": res["schema_hash"],
                    "avro_hash": res["avro_hash"],
                    "arrow_hash": res["arrow_hash"],
                    "processed_count": res["processed_count"],
                    "matches_baseline": sig == base_sig,
                }
                if mode == "cold_pipe" and res["arrow_hash"] == "0000000000000000":
                    raise RuntimeError(
                        f"cold_pipe returned zero arrow_hash on {key} ({label})! Normalization did not run."
                    )
                if label in SEM_PRESERVING_LABELS and sig != base_sig:
                    parity["mismatches"].append(
                        {"key": key, "arm": label, "got": sig, "baseline": base_sig}
                    )
                elif label == "m1_sem_corr" and sig != base_sig:
                    parity["sem_corr_deltas"].append(
                        {"key": key, "got": sig, "baseline": base_sig}
                    )
            status = "OK" if not any(m["key"] == key for m in parity["mismatches"]) else "FAIL"
            print(f"  [{status}] {key}", flush=True)
        (DATA_DIR / "crossover_parity.json").write_text(json.dumps(parity, indent=2) + "\n")
        if parity["mismatches"]:
            print(f"PARITY GATE FAILED: {parity['mismatches']}", file=sys.stderr)
            return 1
        print(
            f"PARITY GATE PASSED: 0 mismatches across {len(all_targets)} targets x {len(SEM_PRESERVING_LABELS)} arms!",
            flush=True,
        )

    # 2. Solo ABBA timings (1T and 4T) — resumable & incrementally saved
    if args.phase in ("all", "timings", "parity_timings"):
        print(f"\n=== [2/4] Solo ABBA Timings ({args.reps} reps, 1T & 4T) ===", flush=True)
        timings_path = DATA_DIR / "crossover_timings.json"
        if timings_path.exists():
            timings = json.loads(timings_path.read_text())
            if timings.get("reps") != args.reps:
                raise RuntimeError(
                    f"existing {timings_path} has reps={timings.get('reps')} != {args.reps}"
                )
        else:
            timings = {"reps": args.reps, "workloads": {}}
        req_threads = (1, 4) if args.threads == 0 else (args.threads,)
        for workload, mode in all_targets:
            if not target_selected(workload, mode):
                continue
            key = f"{mode}:{workload}"
            existing = timings["workloads"].setdefault(key, {})
            todo = [t for t in req_threads if f"{t}T" not in existing]
            if not todo:
                b1 = existing.get("1T", {}).get("baseline", {}).get("wall_ms", {}).get("median", 0.0)
                print(f"  [SKIP] {key:36s} 1T base={b1:7.2f}ms", flush=True)
                continue
            for threads in todo:
                buckets: dict[str, dict[str, list[float]]] = {
                    lbl: {"wall_ms": [], "user_ms": [], "sys_ms": [], "rss_kb": []}
                    for lbl, _, _ in TIMING_ARMS
                }
                for rep in range(args.reps):
                    order = TIMING_ARMS if rep % 2 == 0 else list(reversed(TIMING_ARMS))
                    for lbl, arm, pol in order:
                        res = run_once(clean_bins[arm], workload, mode, threads, pol, 1)
                        r0 = res["runs"][0]
                        for f in ("wall_ms", "user_ms", "sys_ms", "rss_kb"):
                            buckets[lbl][f].append(float(r0[f]))
                existing[f"{threads}T"] = {
                    lbl: {
                        "wall_ms": summarise(buckets[lbl]["wall_ms"]),
                        "user_ms": summarise(buckets[lbl]["user_ms"]),
                        "sys_ms": summarise(buckets[lbl]["sys_ms"]),
                        "max_rss_kb": max(buckets[lbl]["rss_kb"]),
                    }
                    for lbl, _, _ in TIMING_ARMS
                }
                timings_path.write_text(json.dumps(timings, indent=2) + "\n")
                bt = existing[f"{threads}T"]["baseline"]["wall_ms"]["median"]
                et = existing[f"{threads}T"]["m1_early_allow_empty"]["wall_ms"]["median"]
                dt = existing[f"{threads}T"]["m1_forced_dag"]["wall_ms"]["median"]
                print(
                    f"  {key:36s} {threads}T base={bt:7.2f}ms  early={et:7.2f}ms  dag={dt:7.2f}ms",
                    flush=True,
                )
        timings_path.write_text(json.dumps(timings, indent=2) + "\n")

    # 3. Deterministic op counters & alloc stats (1T) — resumable & incrementally saved
    if args.phase in ("all", "counters_allocs"):
        print("\n=== [3/4] Counters & Alloc Stats (1T) ===", flush=True)
        counters_path = DATA_DIR / "crossover_counters.json"
        allocs_path = DATA_DIR / "crossover_allocs.json"
        counters: dict = json.loads(counters_path.read_text()) if counters_path.exists() else {}
        allocs: dict = json.loads(allocs_path.read_text()) if allocs_path.exists() else {}
        for workload, mode in all_targets:
            if not target_selected(workload, mode):
                continue
            key = f"{mode}:{workload}"
            have_c = key in counters and len(counters[key]) == len(TIMING_ARMS)
            have_a = key in allocs and len(allocs[key]) == len(alloc_bins)
            if have_c and have_a:
                print(f"  [SKIP] {key}", flush=True)
                continue
            counters[key] = {}
            allocs[key] = {}
            for lbl, arm, pol in TIMING_ARMS:
                c_res = run_once(counter_bins[arm], workload, mode, 1, pol, 1)
                counters[key][lbl] = {
                    "processed_count": c_res["processed_count"],
                    "bytes": c_res["bytes"],
                    "rows": c_res["rows"],
                    "counters": c_res.get("counters", {}),
                }
                if arm in alloc_bins:
                    a_res = run_once(alloc_bins[arm], workload, mode, 1, pol, 1)
                    allocs[key][lbl] = a_res.get("allocs", {})
            counters_path.write_text(json.dumps(counters, indent=2) + "\n")
            allocs_path.write_text(json.dumps(allocs, indent=2) + "\n")
            print(f"  [OK] {key}", flush=True)
        counters_path.write_text(json.dumps(counters, indent=2) + "\n")
        allocs_path.write_text(json.dumps(allocs, indent=2) + "\n")

    # 4. Valgrind Callgrind (1T, clean binaries) — resumable & incrementally saved
    if args.phase in ("all", "callgrind") and not args.skip_callgrind:
        print("\n=== [4/4] Valgrind Callgrind (1T, clean binaries) ===", flush=True)
        cg_path = DATA_DIR / "crossover_callgrind.json"
        cg_data: dict = json.loads(cg_path.read_text()) if cg_path.exists() else {}
        filters = [f.strip() for f in args.cg_filter.split(",") if f.strip()]
        for workload, mode in CALLGRIND_TARGETS:
            key = f"{mode}:{workload}"
            if filters and not any(f in key for f in filters):
                continue
            cg_data.setdefault(key, {})
            cg_arms = [
                ("baseline", "baseline", None),
                ("m1_early_allow_empty", "m1_early_map", "allow_empty"),
                ("m1_forced_dag", "m1_forced_dag", None),
                ("m1_both_allow_empty", "m1_both", "allow_empty"),
            ]
            if workload == "c0_descriptions_forced":
                cg_arms.append(("m1_early_strict", "m1_early_map", "strict"))
            if workload == "c0_sitelinks_forced":
                cg_arms.append(("m1_sem_corr", "m1_sem_corr", None))
            for lbl, arm, pol in cg_arms:
                existing = cg_data[key].get(lbl)
                if existing and existing.get("Ir", 0) > 0:
                    print(
                        f"  [SKIP] {key:34s} {lbl:22s} Ir={existing['Ir']:>13,}",
                        flush=True,
                    )
                    continue
                cg = run_callgrind(clean_bins[arm], workload, mode, pol)
                cg_data[key][lbl] = cg
                cg_path.write_text(json.dumps(cg_data, indent=2) + "\n")
                print(
                    f"  {key:34s} {lbl:22s} Ir={cg['Ir']:>13,}  D1mr={cg['D1mr']:>11,}  DLmr={cg['DLmr']:>9,}",
                    flush=True,
                )
        cg_path.write_text(json.dumps(cg_data, indent=2) + "\n")

    print("\nALL BENCHMARKS COMPLETE.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
