#!/usr/bin/env python3
"""Run independent mechanism ablations M1-M5 into data/ablations/ablations.json.

Strictly NO redesign committed to src/ — uses clean baseline bin_release, bin_alloc,
bin_counters, plus pre-collapsed map slices and micro/mode comparisons.
All wall/CPU timings must be run SOLO (no competing CPU load).
"""

from __future__ import annotations

import json
import os
import subprocess
import sys
from pathlib import Path

import numpy as np

from parse_callgrind import parse_callgrind

CAMPAIGN_DIR = Path(__file__).resolve().parent.parent
DATA_ROOT = Path("/tmp/perf-swarm-5-data")
SCHEMAS_DIR = DATA_ROOT / "schemas"
CG_SLICES_DIR = DATA_ROOT / "cg_slices"
ABL_DATA_DIR = DATA_ROOT / "ablations"
TMP_CG = Path("/tmp/perf-swarm-5-cg")

BIN_RELEASE = Path("/tmp/perf-swarm-5-target-base/release/examples/cost_bench")
BIN_ALLOC = Path("/tmp/perf-swarm-5-target-alloc/release/examples/cost_bench")
BIN_COUNTERS = Path("/tmp/perf-swarm-5-target-counters/release/examples/cost_bench")


def run_json(cmd: list[str], env: dict[str, str]) -> dict:
    out = subprocess.check_output(cmd, env=env, text=True)
    for line in reversed(out.splitlines()):
        line = line.strip()
        if line.startswith("{") and line.endswith("}"):
            return json.loads(line)
    raise RuntimeError(f"No JSON line in {cmd}:\n{out}")


def cg_run(name: str, args: list[str], env: dict[str, str]) -> dict:
    TMP_CG.mkdir(parents=True, exist_ok=True)
    cg_file = TMP_CG / f"cg.abl.{name}.out"
    if not cg_file.exists() or cg_file.stat().st_size == 0:
        subprocess.run(
            [
                "valgrind", "--tool=callgrind",
                "--cache-sim=yes", "--branch-sim=yes",
                "--toggle-collect=cost_bench::measured::on_the_pool*",
                f"--callgrind-out-file={cg_file}",
                str(BIN_RELEASE), *args, "--runs", "1",
            ],
            env=env, check=True, capture_output=True,
        )
    return parse_callgrind(cg_file, top_n=20)


def abba_pair(name_a: str, args_a: list[str], name_b: str, args_b: list[str], env: dict[str, str], runs: int = 4) -> dict:
    """Interleaved A-B-B-A timing comparison to neutralize thermal/host drift."""
    a_runs, b_runs = [], []
    for _ in range(2):
        a_runs.extend(run_json([str(BIN_RELEASE), *args_a, "--runs", str(runs)], env)["runs"][1:])
        b_runs.extend(run_json([str(BIN_RELEASE), *args_b, "--runs", str(runs)], env)["runs"][1:])
        b_runs.extend(run_json([str(BIN_RELEASE), *args_b, "--runs", str(runs)], env)["runs"][1:])
        a_runs.extend(run_json([str(BIN_RELEASE), *args_a, "--runs", str(runs)], env)["runs"][1:])

    def stats(rs: list[dict]) -> dict:
        return {
            "wall_med_s": round(float(np.median([r["wall"] for r in rs])), 6),
            "user_med_s": round(float(np.median([r["user"] for r in rs])), 6),
            "user_iqr_s": round(float(np.percentile([r["user"] for r in rs], 75) - np.percentile([r["user"] for r in rs], 25)), 6),
            "sys_med_s": round(float(np.median([r["sys"] for r in rs])), 6),
            "rss_mb": round(float(np.median([r.get("maxrss_kb", 0) for r in rs])) / 1024.0, 1),
        }

    sa, sb = stats(a_runs), stats(b_runs)
    delta_user_pct = (sb["user_med_s"] - sa["user_med_s"]) / max(sa["user_med_s"], 1e-9) * 100.0
    delta_wall_pct = (sb["wall_med_s"] - sa["wall_med_s"]) / max(sa["wall_med_s"], 1e-9) * 100.0
    return {name_a: sa, name_b: sb, "delta_user_pct": round(delta_user_pct, 2), "delta_wall_pct": round(delta_wall_pct, 2)}


def main() -> None:
    env1 = dict(os.environ, RAYON_NUM_THREADS="1")
    out: dict = {"m1_map_collapse": {}, "m2_validation_fusion": {}, "m3_ordinal_keys": {}, "m4_parallel_reduction": {}, "m5_direct_typed": {}, "stop10_simd_vs_tape": {}}

    # M1: Early map-path collapse upper bound (uncollapsed vs pre-collapsed slices)
    m1_pairs = [
        ("c0_200", str(CG_SLICES_DIR / "cal_wd_c0_claims_strict.parquet"), "claims", str(ABL_DATA_DIR / "c0_200_collapsed.ndjson")),
        ("s30_200", str(CG_SLICES_DIR / "ho_wd_s30_claims.parquet"), "claims", str(ABL_DATA_DIR / "s30_200_collapsed.ndjson")),
        ("pp_30", str(DATA_ROOT / "synth/pp_claims_200.parquet"), "claims", str(ABL_DATA_DIR / "pp_30_collapsed.ndjson")),
    ]
    for label, orig_pq, col, col_ndjson in m1_pairs:
        print(f"[M1] {label}", file=sys.stderr, flush=True)
        args_a = ["infer", orig_pq, col, "claims_infer"]
        args_b = ["infer", col_ndjson, col, "claims_infer"]
        t_pair = abba_pair("orig", args_a, "collapsed", args_b, env1, runs=2)
        cg_a = cg_run(f"m1_{label}_orig", args_a, env1)
        cg_b = cg_run(f"m1_{label}_col", args_b, env1)
        c_a = run_json([str(BIN_COUNTERS), *args_a, "--runs", "1"], env1)["counters"]
        c_b = run_json([str(BIN_COUNTERS), *args_b, "--runs", "1"], env1)["counters"]
        al_a = run_json([str(BIN_ALLOC), *args_a, "--runs", "1"], env1).get("alloc_stages", [])
        al_b = run_json([str(BIN_ALLOC), *args_b, "--runs", "1"], env1).get("alloc_stages", [])
        out["m1_map_collapse"][label] = {
            "abba_1t": t_pair,
            "cg_orig_ir": cg_a["totals"].get("Ir", 0),
            "cg_collapsed_ir": cg_b["totals"].get("Ir", 0),
            "ir_delta_pct": round((cg_b["totals"].get("Ir", 0) - cg_a["totals"].get("Ir", 0)) / max(cg_a["totals"].get("Ir", 1), 1) * 100.0, 2),
            "stages_orig": {k: v["Ir"] for k, v in cg_a["stages"].items()},
            "stages_collapsed": {k: v["Ir"] for k, v in cg_b["stages"].items()},
            "allocs_orig": sum(s["allocations"] for s in al_a),
            "allocs_collapsed": sum(s["allocations"] for s in al_b),
            "bytes_orig": sum(s["bytes"] for s in al_a),
            "bytes_collapsed": sum(s["bytes"] for s in al_b),
            "key_counters_orig": {k: c_a[k] for k in ("row_key_insert_new", "row_obj_new", "absorb_interned_visit", "ordermap_insert", "to_dag_node", "rewrite_visit_node", "unify_pair_compute", "state_hash_obj_req_rehash")},
            "key_counters_collapsed": {k: c_b[k] for k in ("row_key_insert_new", "row_obj_new", "absorb_interned_visit", "ordermap_insert", "to_dag_node", "rewrite_visit_node", "unify_pair_compute", "state_hash_obj_req_rehash")},
        }

    # M1 bonus: DAG rewrite vs Values rewrite (debug=true) on c0_200
    print("[M1] rewrite_dag_vs_values c0_200", file=sys.stderr, flush=True)
    args_dag = ["infer", str(CG_SLICES_DIR / "cal_wd_c0_claims_strict.parquet"), "claims", "claims_infer"]
    args_val = ["infer", str(CG_SLICES_DIR / "cal_wd_c0_claims_strict.parquet"), "claims", "claims_infer", "--values-rewrite"]
    cg_dag = cg_run("m1_rewrite_dag", args_dag, env1)
    cg_val = cg_run("m1_rewrite_val", args_val, env1)
    out["m1_map_collapse"]["rewrite_dag_vs_values_c0_200"] = {
        "dag_stages": {k: v["Ir"] for k, v in cg_dag["stages"].items()},
        "values_stages": {k: v["Ir"] for k, v in cg_val["stages"].items()},
        "dag_total_ir": cg_dag["totals"].get("Ir", 0),
        "values_total_ir": cg_val["totals"].get("Ir", 0),
    }

    # M2: Validation + inference fusion (fallback serde_ignored share on array/fallback + L6 decode cert ceiling)
    print("[M2] validation_fusion", file=sys.stderr, flush=True)
    cal_c = json.loads((CAMPAIGN_DIR / "data/calibration/counters.json").read_text())
    cal_cg = json.loads((CAMPAIGN_DIR / "data/calibration/callgrind.json").read_text())
    ho_c = json.loads((CAMPAIGN_DIR / "data/heldout/counters.json").read_text())
    ho_cg = json.loads((CAMPAIGN_DIR / "data/heldout/callgrind.json").read_text())
    model = json.loads((CAMPAIGN_DIR / "frozen_model.json").read_text())
    serde_ir_per_b = model["primitive_prices"]["serde_ignored_byte"]["ir"]
    for label, src_c, src_cg in [
        ("cal_syn_array_and_fallback", cal_c, cal_cg),
        ("cal_syn_array_blob", cal_c, cal_cg),
        ("ho_api_logs_json_array", ho_c, ho_cg),
    ]:
        if label not in src_c or label not in src_cg:
            continue
        cc = src_c[label]["cg_slice_counters"]
        tot_ir = src_cg[label]["totals"].get("Ir", 1)
        s_ir = cc.get("serde_ignored_byte", 0) * serde_ir_per_b
        out["m2_validation_fusion"][label] = {
            "total_ir": tot_ir,
            "serde_ignored_byte": cc.get("serde_ignored_byte", 0),
            "est_serde_ir": round(s_ir),
            "est_serde_share_pct": round(s_ir / max(tot_ir, 1) * 100.0, 2),
            "wrap_doc_copy_byte": cc.get("wrap_doc_copy_byte", 0),
            "brace_split_byte": cc.get("brace_split_byte", 0),
            "read_whole_byte": cc.get("read_whole_byte", 0),
        }

    # M3: Ordinal key representations (hash_obj req rehash + OrderMap + Dag::sym counts)
    print("[M3] ordinal_keys", file=sys.stderr, flush=True)
    for label in ("cal_wd_c0_claims_infer", "cal_wd_pp_claims", "cal_wd_c0_labels", "cal_syn_wide_record"):
        if label not in cal_c or label not in cal_cg:
            continue
        cc = cal_c[label]["cg_slice_counters"]
        tot_ir = cal_cg[label]["totals"].get("Ir", 1)
        out["m3_ordinal_keys"][label] = {
            "total_ir": tot_ir,
            "row_key_pos_hit": cc.get("row_key_pos_hit", 0),
            "row_key_hash_hit": cc.get("row_key_hash_hit", 0),
            "row_key_insert_new": cc.get("row_key_insert_new", 0),
            "state_hash_obj_req_rehash": cc.get("state_hash_obj_req_rehash", 0),
            "ordermap_insert": cc.get("ordermap_insert", 0),
            "ordermap_lookup": cc.get("ordermap_lookup", 0),
            "dag_sym_lookup": cc.get("dag_sym_lookup", 0),
            "dag_sym_insert": cc.get("dag_sym_insert", 0),
        }

    # M4: Parallel reduction scaling summary from timings.json (1T/2T/4T)
    print("[M4] parallel_scaling", file=sys.stderr, flush=True)
    cal_tm = json.loads((CAMPAIGN_DIR / "data/calibration/timings.json").read_text())
    ho_tm = json.loads((CAMPAIGN_DIR / "data/heldout/timings.json").read_text())
    for label, src_tm in [
        ("cal_wd_c0_claims_strict", cal_tm),
        ("cal_wd_c0_claims_infer", cal_tm),
        ("cal_wd_pp_claims", cal_tm),
        ("cal_syn_narrow_ndjson", cal_tm),
        ("cal_wd_c0_labels", cal_tm),
        ("ho_wd_s30_claims", ho_tm),
        ("ho_wd_s30_claims_infer", ho_tm),
    ]:
        if label not in src_tm:
            continue
        th = src_tm[label]["threads"]
        def med_w(t: str) -> float:
            rs = th[t]["runs"]
            warm = rs[1:] if len(rs) > 1 else rs
            return float(np.median([r["wall"] for r in warm]))
        w1, w2, w4 = med_w("1"), med_w("2"), med_w("4")
        out["m4_parallel_reduction"][label] = {
            "wall_1t_s": round(w1, 6),
            "wall_2t_s": round(w2, 6),
            "wall_4t_s": round(w4, 6),
            "speedup_2t": round(w1 / max(w2, 1e-9), 3),
            "speedup_4t": round(w1 / max(w4, 1e-9), 3),
        }

    # M5: Direct schema-guided normalization (strict vs nonstrict ABBA on c0 & s30 + extract modes)
    print("[M5] strict_vs_nonstrict c0_claims", file=sys.stderr, flush=True)
    avsc_c = str(SCHEMAS_DIR / "claims.avsc")
    c0_full = str(DATA_ROOT / "bench-data/c0.parquet")
    s30_full = str(DATA_ROOT / "bench-data/s30.parquet")
    for label, pq_full, pq_slice in [
        ("c0", c0_full, str(CG_SLICES_DIR / "cal_wd_c0_claims_strict.parquet")),
        ("s30", s30_full, str(CG_SLICES_DIR / "ho_wd_s30_claims.parquet")),
    ]:
        a_s = ["pipe", pq_full, "claims", "claims_strict", avsc_c]
        a_n = ["pipe", pq_full, "claims", "claims_nonstrict", avsc_c]
        ab = abba_pair("strict", a_s, "nonstrict", a_n, env1, runs=2)
        cg_s = cg_run(f"m5_{label}_strict", ["pipe", pq_slice, "claims", "claims_strict", avsc_c], env1)
        cg_n = cg_run(f"m5_{label}_nonstrict", ["pipe", pq_slice, "claims", "claims_nonstrict", avsc_c], env1)
        out["m5_direct_typed"][f"{label}_strict_vs_nonstrict"] = {
            "abba_1t": ab,
            "cg_strict_decode_ir": cg_s["stages"].get("stage_decode", {}).get("Ir", 0),
            "cg_nonstrict_decode_ir": cg_n["stages"].get("stage_decode", {}).get("Ir", 0),
            "decode_ir_delta_pct": round(
                (cg_n["stages"].get("stage_decode", {}).get("Ir", 0) - cg_s["stages"].get("stage_decode", {}).get("Ir", 0))
                / max(cg_s["stages"].get("stage_decode", {}).get("Ir", 1), 1) * 100.0, 2
            ),
        }

    # Live STOP-10 re-check: simd-json::to_tape throughput vs tape::lex on c0, s30, narrow, api_logs
    print("[STOP-10] simd_tape live check", file=sys.stderr, flush=True)
    for label, path, col, lim in [
        ("c0_claims", c0_full, "claims", 200),
        ("s30_claims", s30_full, "claims", 200),
        ("syn_narrow", str(DATA_ROOT / "synth/cal_syn_narrow_ndjson.ndjson"), "row", 10000),
        ("api_logs", str(DATA_ROOT / "synth/ho_api_logs_json_array.ndjson"), "row", 2000),
    ]:
        r = run_json([str(BIN_RELEASE), "micro", "simd_tape", path, col, "--limit", str(lim), "--runs", "5"], env1)
        warm = r["runs"][1:]
        med_u = float(np.median([x["user"] for x in warm]))
        mb_s = (r["bytes"] / 1e6) / max(med_u, 1e-9)
        out["stop10_simd_vs_tape"][label] = {
            "bytes": r["bytes"],
            "nodes": r["out"],
            "simd_user_s": round(med_u, 6),
            "simd_mb_per_s": round(mb_s, 1),
        }

    out_path = CAMPAIGN_DIR / "data/ablations/ablations.json"
    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_text(json.dumps(out, indent=2) + "\n")
    print(f"Wrote {out_path}")


if __name__ == "__main__":
    main()
