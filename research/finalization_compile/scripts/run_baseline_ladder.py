#!/usr/bin/env python3
"""Run baseline finalization/conversion cost ladder (F0..F7), census, E2E infer,
and cold_pipe measurements on clean separate binaries.

Produces:
  research/finalization_compile/data/baseline_census.json
  research/finalization_compile/data/baseline_ladder_cg.json
  research/finalization_compile/data/baseline_ladder_alloc.json
  research/finalization_compile/data/baseline_e2e_and_cold_pipe.json
"""

import argparse
import json
import os
import re
import statistics
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
DATA_DIR = ROOT / "research" / "finalization_compile" / "data"
CG_CACHE = Path("/tmp/ps5-cg-cache")
BIN_CG = Path("/tmp/ps5-target-cg/release/examples/finalise_bench")
BIN_ALLOC = Path("/tmp/ps5-target-alloc/release/examples/finalise_bench")

LADDER_STAGES = [
    "stage_f0_traverse",
    "stage_f1_to_dag",
    "stage_f2a_preprocess",
    "stage_f2b_rewrite",
    "stage_f3_materialise",
    "stage_drop_dag",
    "stage_f4_reorder",
    "stage_f7c_json_ser",
    "stage_f5a_avro_clone",
    "stage_drop_json_val",
    "stage_f5b_empty_arr",
    "stage_f5c_empty_obj",
    "stage_f6_avrotize",
    "stage_drop_avro_clone",
    "stage_f7a_arrow_fields",
    "stage_f7b_arrow_plan",
]

AVROTIZE_SUBFUNCS = [
    ("avrotize_process_definition", r"avrotize::converter::definitions::.*process_definition"),
    ("avrotize_resolve_refs", r"avrotize::converter::resolve_definition_refs"),
    ("avrotize_disambiguate", r"avrotize::converter::postprocess::disambiguate_named_types"),
    ("avrotize_inline_deps", r"avrotize::dependency_resolver::inline_dependencies_of"),
    ("avrotize_adjust_deps", r"avrotize::dependency_resolver::adjust_resolved_dependencies"),
    ("avrotize_strip_bookkeeping", r"avrotize::converter::postprocess::strip_bookkeeping"),
    ("avrotize_union_members", r"avrotize::converter::unions::union_members"),
    ("avrotize_avro_name", r"avrotize::common::names::avro_name"),
]

REWRITE_SUBFUNCS = [
    ("dag_canonical", r"genson_core::dag::Dag>::canonical"),
    ("dag_intern_scratch", r"genson_core::dag::Dag>::intern_scratch"),
    ("dag_sym", r"genson_core::dag::Dag>::sym"),
    ("dag_same", r"genson_core::dag::Dag>::same"),
    ("ondag_unified_values", r"OnDag>::unified_values"),
    ("ondag_identical_record_values", r"OnDag>::identical_record_values"),
    ("ondag_unify_record_schemas", r"OnDag>::unify_record_schemas"),
    ("ondag_check_unifiable", r"OnDag>::check_unifiable_schemas"),
    ("ondag_unify_field_schemas", r"OnDag>::unify_field_schemas"),
    ("ondag_unify_anyof", r"OnDag>::unify_anyof_schemas"),
    ("ondag_contains_anyof", r"OnDag>::contains_anyof"),
    ("ondag_process_anyof", r"OnDag>::process_anyof_unions"),
    ("ondag_non_null", r"OnDag>::non_null"),
]

E2E_STAGES = [
    "rows",
    "merge",
    "write_schema",
    "rewrite",
    "materialise",
    "reorder",
    "avro",
]


def run_cmd(cmd, env=None, cwd=ROOT):
    proc = subprocess.run(cmd, cwd=cwd, env=env, text=True, capture_output=True)
    if proc.returncode != 0:
        sys.stderr.write(f"FAILED: {' '.join(map(str, cmd))}\nSTDOUT:\n{proc.stdout}\nSTDERR:\n{proc.stderr}\n")
        proc.check_returncode()
    return proc.stdout


def parse_callgrind(cg_file: Path):
    out = run_cmd(["callgrind_annotate", "--inclusive=yes", "--threshold=100", str(cg_file)])
    m_tot = re.search(r"([\d,]+) \(100\.0%\)\s+PROGRAM TOTALS", out)
    total = int(m_tot.group(1).replace(",", "")) if m_tot else 0
    costs = {}
    for line in out.splitlines():
        if "'2" in line:
            continue
        m = re.match(r"\s*([\d,]+) \([ \d.]+%\)\s+(?:\S+?:)?(\S.*?)(?: \[.*\])?$", line)
        if m:
            name = m.group(2)
            n = int(m.group(1).replace(",", ""))
            costs[name] = max(costs.get(name, 0), n)
    return total, costs


def match_max(costs: dict, pattern: str) -> int:
    rx = re.compile(pattern)
    vals = [n for f, n in costs.items() if rx.search(f)]
    return max(vals) if vals else 0


def run_callgrind_ladder(corpus: str):
    CG_CACHE.mkdir(parents=True, exist_ok=True)
    out_file = CG_CACHE / f"cg.ladder.{corpus}.out"
    env = dict(os.environ, RAYON_NUM_THREADS="1")
    cmd = [
        "valgrind",
        "--tool=callgrind",
        "--collect-atstart=no",
        "--toggle-collect=*on_the_pool*",
        f"--callgrind-out-file={out_file}",
        str(BIN_CG),
        "--mode",
        "ladder",
        "--corpus",
        corpus,
        "--runs",
        "1",
    ]
    stdout = run_cmd(cmd, env=env)
    bench_out = json.loads(stdout)
    total, costs = parse_callgrind(out_file)
    stages = {
        s: match_max(costs, rf"genson_core::finalise_probe::{s}(?:$|::|<)")
        for s in LADDER_STAGES
    }
    avrotize_sub = {k: match_max(costs, pat) for k, pat in AVROTIZE_SUBFUNCS}
    rewrite_sub = {k: match_max(costs, pat) for k, pat in REWRITE_SUBFUNCS}
    # Top 15 functions by inclusive Ir for diagnostics
    top_funcs = sorted(costs.items(), key=lambda kv: kv[1], reverse=True)[:15]
    return {
        "corpus": corpus,
        "rows": bench_out["rows"],
        "bytes": bench_out["bytes"],
        "processed": bench_out["processed"],
        "total_ir": total,
        "stages_ir": stages,
        "avrotize_sub_ir": avrotize_sub,
        "rewrite_sub_ir": rewrite_sub,
        "receipt": bench_out["receipt"],
        "top_funcs": top_funcs,
    }


def run_callgrind_e2e(corpus: str, mode: str, avro: bool = True):
    CG_CACHE.mkdir(parents=True, exist_ok=True)
    tag = f"{mode}.avro{int(avro)}" if mode == "e2e" else mode
    out_file = CG_CACHE / f"cg.{tag}.{corpus}.out"
    env = dict(os.environ, RAYON_NUM_THREADS="1")
    cmd = [
        "valgrind",
        "--tool=callgrind",
        "--collect-atstart=no",
        "--toggle-collect=*on_the_pool*",
        f"--callgrind-out-file={out_file}",
        str(BIN_CG),
        "--mode",
        mode,
        "--corpus",
        corpus,
        "--runs",
        "1",
    ]
    if mode == "e2e":
        cmd += ["--avro", "1" if avro else "0"]
    stdout = run_cmd(cmd, env=env)
    bench_out = json.loads(stdout)
    total, costs = parse_callgrind(out_file)
    stages = {
        s: match_max(costs, rf"genson_core::phase::{s}(?:$|::<)")
        for s in E2E_STAGES
    }
    if mode == "cold_pipe":
        stages["cold_pipe_decode"] = match_max(
            costs, r"genson_core::finalise_probe::stage_cold_pipe_decode"
        )
    attributed = sum(stages.values())
    return {
        "corpus": corpus,
        "mode": mode,
        "avro": avro,
        "rows": bench_out["rows"],
        "bytes": bench_out["bytes"],
        "schema_hash": bench_out["schema_hash"],
        "total_ir": total,
        "stages_ir": stages,
        "unattributed_ir": total - attributed,
        "finalise_ir": sum(stages[s] for s in ("write_schema", "rewrite", "materialise", "reorder", "avro")),
        "front_ir": stages["rows"] + stages["merge"],
        "decode_ir": stages.get("cold_pipe_decode", 0),
    }


def run_alloc(corpus: str, mode: str, avro: bool = True):
    env = dict(os.environ, RAYON_NUM_THREADS="1")
    cmd = [str(BIN_ALLOC), "--mode", mode, "--corpus", corpus, "--runs", "1"]
    if mode == "e2e":
        cmd += ["--avro", "1" if avro else "0"]
    return json.loads(run_cmd(cmd, env=env))


def run_timing(corpus: str, mode: str, threads: int, runs: int = 5, avro: bool = True):
    env = dict(os.environ, RAYON_NUM_THREADS=str(threads))
    cmd = [str(BIN_CG), "--mode", mode, "--corpus", corpus, "--runs", str(runs)]
    if mode == "e2e":
        cmd += ["--avro", "1" if avro else "0"]
    res = json.loads(run_cmd(cmd, env=env))
    # Drop run 0 warmup if runs > 1
    samples = res["runs"][1:] if len(res["runs"]) > 1 else res["runs"]
    return {
        "threads": threads,
        "wall_ms_med": statistics.median(r["wall"] for r in samples) * 1e3,
        "user_ms_med": statistics.median(r["user"] for r in samples) * 1e3,
        "sys_ms_med": statistics.median(r["sys"] for r in samples) * 1e3,
        "peak_rss_kb": res["peak_rss_kb"],
    }


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument(
        "--phase",
        choices=["census", "ladder", "e2e", "all"],
        default="all",
    )
    args = parser.parse_args()
    DATA_DIR.mkdir(parents=True, exist_ok=True)

    all_corpora = run_cmd([str(BIN_CG), "--list"]).split()

    if args.phase in ("census", "all"):
        print("[census] running structural census across all corpora...", file=sys.stderr)
        env = dict(os.environ, RAYON_NUM_THREADS="1")
        out = run_cmd([str(BIN_CG), "--mode", "census"], env=env)
        (DATA_DIR / "baseline_census.json").write_text(out)
        print(f"[census] wrote {DATA_DIR / 'baseline_census.json'}", file=sys.stderr)

    # Full isolated F0..F7 ladder across key corpora representing every structural regime
    ladder_corpora = [
        "real_pp_claims_30",
        "real_x1818_l26_wiki",
        "real_x1818_l26_def",
        "real_x1818_l12_wiki",
        "real_x1818_l12_def",
        "real_claims_pq",
        "real_labels_pq_map",
        "real_labels_pq_forced",
        "real_prune_sensors",
        "real_ddminv2",
        "syn_sc_claims",
        "syn_sc_entities",
        "syn_sc_labels",
        "syn_sc_events",
        "syn_sc_narrow",
        "syn_sc_usual",
        "syn_wide_norewrite_2000",
        "syn_wide_collision_500",
        "syn_unify_hetero_200",
        "syn_deep_12_norewrite",
        "syn_many_unions_100",
        "syn_many_unions_100_nowrap",
    ]

    if args.phase in ("ladder", "all"):
        cg_results = {}
        alloc_results = {}
        for c in ladder_corpora:
            print(f"[ladder-cg] {c}", file=sys.stderr)
            cg_results[c] = run_callgrind_ladder(c)
            print(f"[ladder-alloc] {c}", file=sys.stderr)
            alloc_results[c] = run_alloc(c, "ladder")
            (DATA_DIR / "baseline_ladder_cg.json").write_text(json.dumps(cg_results, indent=2))
            (DATA_DIR / "baseline_ladder_alloc.json").write_text(json.dumps(alloc_results, indent=2))
        print(f"[ladder] complete ({len(cg_results)} corpora)", file=sys.stderr)

    # End-to-end infer + cold_pipe Callgrind + allocs + 1T/4T timing on representative regimes
    # (including both finalization-dominated AND row/decode-dominated regimes!)
    e2e_corpora = [
        ("real_claims_pq", True),
        ("real_x1818_l12_wiki", True),
        ("real_x1818_l12_def", True),
        ("real_labels_pq_map", True),
        ("real_labels_pq_forced", False),
        ("real_prune_sensors", True),
        ("syn_sc_claims", True),
        ("syn_sc_entities", False),
        ("syn_sc_labels", True),
        ("syn_sc_events", True),
        ("syn_sc_narrow", True),
        ("syn_sc_usual", False),
        ("syn_wide_norewrite_2000", True),
        ("syn_wide_collision_500", False),
        ("syn_unify_hetero_200", True),
        ("syn_deep_12_norewrite", True),
        ("syn_many_unions_100", True),
    ]

    if args.phase in ("e2e", "all"):
        e2e_results = {}
        for c, do_cold_pipe in e2e_corpora:
            print(f"[e2e-cg] {c}", file=sys.stderr)
            entry = {
                "e2e_avro_cg": run_callgrind_e2e(c, "e2e", avro=True),
                "e2e_json_cg": run_callgrind_e2e(c, "e2e", avro=False),
                "e2e_avro_alloc": run_alloc(c, "e2e", avro=True),
                "e2e_avro_1t": run_timing(c, "e2e", threads=1, runs=4, avro=True),
                "e2e_avro_4t": run_timing(c, "e2e", threads=4, runs=4, avro=True),
            }
            if do_cold_pipe:
                print(f"[cold_pipe-cg] {c}", file=sys.stderr)
                entry["cold_pipe_cg"] = run_callgrind_e2e(c, "cold_pipe", avro=True)
                entry["cold_pipe_alloc"] = run_alloc(c, "cold_pipe", avro=True)
                entry["cold_pipe_1t"] = run_timing(c, "cold_pipe", threads=1, runs=3, avro=True)
                entry["cold_pipe_4t"] = run_timing(c, "cold_pipe", threads=4, runs=3, avro=True)
            e2e_results[c] = entry
            (DATA_DIR / "baseline_e2e_and_cold_pipe.json").write_text(
                json.dumps(e2e_results, indent=2)
            )
        # Also time real_pp_claims_30 & real_x1818_l26_wiki (1T/4T + allocs; callgrind on ladder already ran!)
        for big in ["real_pp_claims_30", "real_x1818_l26_wiki", "real_x1818_l26_def"]:
            print(f"[e2e-big] {big}", file=sys.stderr)
            e2e_results[big] = {
                "e2e_avro_alloc": run_alloc(big, "e2e", avro=True),
                "e2e_avro_1t": run_timing(big, "e2e", threads=1, runs=3, avro=True),
                "e2e_avro_4t": run_timing(big, "e2e", threads=4, runs=3, avro=True),
                "e2e_json_1t": run_timing(big, "e2e", threads=1, runs=3, avro=False),
                "e2e_json_4t": run_timing(big, "e2e", threads=4, runs=3, avro=False),
            }
            (DATA_DIR / "baseline_e2e_and_cold_pipe.json").write_text(
                json.dumps(e2e_results, indent=2)
            )
        print("[e2e] complete", file=sys.stderr)


if __name__ == "__main__":
    main()
