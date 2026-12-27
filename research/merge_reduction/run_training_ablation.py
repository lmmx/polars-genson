#!/usr/bin/env python3
"""
run_training_ablation.py — Head-to-head training-set falsification & ablation across
all 6 competing arms (baseline, S1, S1P, S2, S3, S4a) on the 7 frozen training corpora.

Verifies exact bit-for-bit JSON Schema AND Avro Schema hash parity against baseline.
Outputs:
  - research/merge_reduction/results/training_ablation.json
  - research/merge_reduction/results/training_ablation.tsv
"""

from __future__ import annotations

import csv
import json
import subprocess
from pathlib import Path
from typing import Any

OUT_DIR = Path(__file__).resolve().parent / "results"
LOG_DIR = Path("/tmp/merge-research-logs")

BIN_REL = "/tmp/merge-bench-rel"
BIN_ALLOC = "/tmp/merge-bench-alloc"
BIN_CG = "/tmp/merge-bench-cg"

ARMS = [
    "baseline",
    "S1_in_place_summary",
    "S1P_in_place_par_merge",
    "S2_flat_rowstates_merge",
    "S3_surgical_alloc_fix",
    "S4a_per_row_tree_merge",
]

TRAINING = [
    {
        "id": "cal_c0_claims_infer",
        "path": "/tmp/perf-swarm-5-data/bench-data/c0.parquet",
        "cg_path": "/tmp/genson-cfar-logs/c0_head20.parquet",
        "col": "claims",
        "mode": "claims_infer",
        "cg_limit": 20,
        "full_limit": 10000,
    },
    {
        "id": "cal_c0_labels_infer",
        "path": "/tmp/perf-swarm-5-data/bench-data/c0.parquet",
        "cg_path": "/tmp/genson-cfar-logs/c0_head20.parquet",
        "col": "labels",
        "mode": "map_labels",
        "cg_limit": 20,
        "full_limit": 10000,
    },
    {
        "id": "cal_c0_aliases_infer",
        "path": "/tmp/perf-swarm-5-data/bench-data/c0.parquet",
        "cg_path": "/tmp/genson-cfar-logs/c0_head20.parquet",
        "col": "aliases",
        "mode": "map_aliases",
        "cg_limit": 20,
        "full_limit": 10000,
    },
    {
        "id": "cal_syn_wide_infer",
        "path": "/tmp/perf-swarm-5-data/synth/cal_syn_wide_record.ndjson",
        "cg_path": "/tmp/perf-swarm-5-data/synth/cal_syn_wide_record.ndjson",
        "col": "row",
        "mode": "default_ndjson",
        "cg_limit": 200,
        "full_limit": 10000,
    },
    {
        "id": "cal_syn_narrow_infer",
        "path": "/tmp/perf-swarm-5-data/synth/cal_syn_narrow_ndjson.ndjson",
        "cg_path": "/tmp/perf-swarm-5-data/synth/cal_syn_narrow_ndjson.ndjson",
        "col": "row",
        "mode": "default_ndjson",
        "cg_limit": 2000,
        "full_limit": 100000,
    },
    {
        "id": "cal_syn_hetero_unions",
        "path": "/tmp/perf-swarm-5-data/synth/cal_syn_hetero_unions.ndjson",
        "cg_path": "/tmp/perf-swarm-5-data/synth/cal_syn_hetero_unions.ndjson",
        "col": "row",
        "mode": "default_ndjson",
        "cg_limit": 500,
        "full_limit": 100000,
    },
    {
        "id": "cal_syn_deep_escaped",
        "path": "/tmp/perf-swarm-5-data/synth/cal_syn_deep_escaped.ndjson",
        "cg_path": "/tmp/perf-swarm-5-data/synth/cal_syn_deep_escaped.ndjson",
        "col": "row",
        "mode": "default_ndjson",
        "cg_limit": 500,
        "full_limit": 100000,
    },
]


def run_json(cmd: list[str]) -> dict[str, Any]:
    out = subprocess.check_output(cmd, text=True, stderr=subprocess.DEVNULL)
    for line in reversed(out.splitlines()):
        line = line.strip()
        if line.startswith("{"):
            return json.loads(line)
    raise RuntimeError(f"No JSON line for {cmd}: {out!r}")


def parse_cg(cg_file: Path) -> dict[str, int]:
    events: list[str] = []
    totals: list[int] = []
    for line in cg_file.read_text().splitlines():
        if line.startswith("events:"):
            events = line.split(":", 1)[1].strip().split()
        elif line.startswith("summary:"):
            totals = [int(x) for x in line.split(":", 1)[1].strip().split()]
            break
    d = dict(zip(events, totals))
    return {
        "Ir": d.get("Ir", 0),
        "D1m": d.get("D1mr", 0) + d.get("D1mw", 0),
        "DLm": d.get("DLmr", 0) + d.get("DLmw", 0),
    }


def run_cg(wk: dict[str, Any], arm: str) -> dict[str, int]:
    cg_out = LOG_DIR / f"cg.train.{wk['id']}.{arm}.out"
    cmd = [
        "valgrind",
        "--tool=callgrind",
        "--cache-sim=yes",
        "--collect-atstart=no",
        "--toggle-collect=*infer_window*",
        f"--callgrind-out-file={cg_out}",
        BIN_CG,
        "infer",
        arm,
        wk["cg_path"],
        wk["col"],
        wk["mode"],
        "--limit",
        str(wk["cg_limit"]),
        "--threads",
        "1",
        "--runs",
        "1",
    ]
    env = dict(__import__("os").environ)
    env["RAYON_NUM_THREADS"] = "1"
    subprocess.run(cmd, check=True, env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    return parse_cg(cg_out)


def stage_allocs(stages: list[dict[str, Any]], name: str) -> tuple[int, int]:
    a, b = 0, 0
    for s in stages:
        if s["stage"] == name:
            a += s["allocs"]
            b += s["bytes"]
    return a, b


def main() -> None:
    OUT_DIR.mkdir(parents=True, exist_ok=True)
    LOG_DIR.mkdir(parents=True, exist_ok=True)

    rows: list[dict[str, Any]] = []
    mismatches = 0
    for wk in TRAINING:
        print(f"=== {wk['id']} ===", flush=True)
        # 1. Exact JSON Schema AND Avro Schema parity first
        base_json = run_json(
            [BIN_REL, "infer", "baseline", wk["path"], wk["col"], wk["mode"], "--limit", str(wk["full_limit"]), "--threads", "1", "--runs", "1", "--no-avro", "--hash"]
        )
        base_avro = run_json(
            [BIN_REL, "infer", "baseline", wk["path"], wk["col"], wk["mode"], "--limit", str(wk["full_limit"]), "--threads", "1", "--runs", "1", "--hash"]
        )
        base_4t = run_json(
            [BIN_REL, "infer", "baseline", wk["path"], wk["col"], wk["mode"], "--limit", str(wk["full_limit"]), "--threads", "4", "--runs", "1", "--hash"]
        )
        assert base_avro["schema_hash"] == base_4t["schema_hash"], f"Baseline 1T/4T mismatch on {wk['id']}"

        wk_recs: dict[str, dict[str, Any]] = {}
        for arm in ARMS:
            p_json = run_json(
                [BIN_REL, "infer", arm, wk["path"], wk["col"], wk["mode"], "--limit", str(wk["full_limit"]), "--threads", "4", "--runs", "1", "--no-avro", "--hash"]
            )
            p_avro = run_json(
                [BIN_REL, "infer", arm, wk["path"], wk["col"], wk["mode"], "--limit", str(wk["full_limit"]), "--threads", "4", "--runs", "1", "--hash"]
            )
            json_ok = p_json["schema_hash"] == base_json["schema_hash"]
            avro_ok = p_avro["schema_hash"] == base_avro["schema_hash"]
            if not (json_ok and avro_ok):
                mismatches += 1
                print(
                    f"  PARITY MISMATCH {wk['id']} {arm}: json={p_json['schema_hash']} vs {base_json['schema_hash']}, avro={p_avro['schema_hash']} vs {base_avro['schema_hash']}",
                    flush=True,
                )

            cg = run_cg(wk, arm)
            al4 = run_json(
                [BIN_ALLOC, "infer", arm, wk["path"], wk["col"], wk["mode"], "--limit", str(wk["full_limit"]), "--threads", "4", "--runs", "1"]
            )
            # 5-rep timings (solo fresh runs per arm? 5 reps inside process for training; ABBA in held-out!)
            t1 = run_json(
                [BIN_REL, "infer", arm, wk["path"], wk["col"], wk["mode"], "--limit", str(wk["full_limit"]), "--threads", "1", "--runs", "5"]
            )
            t4 = run_json(
                [BIN_REL, "infer", arm, wk["path"], wk["col"], wk["mode"], "--limit", str(wk["full_limit"]), "--threads", "4", "--runs", "5"]
            )
            r_a, r_b = stage_allocs(al4["stages"], "rows")
            m_a, m_b = stage_allocs(al4["stages"], "merge")
            w_a, w_b = stage_allocs(al4["stages"], "write_schema")
            rw_a, rw_b = stage_allocs(al4["stages"], "rewrite")

            rec = {
                "workload": wk["id"],
                "arm": arm,
                "json_parity": json_ok,
                "avro_parity": avro_ok,
                "schema_hash": p_avro["schema_hash"],
                "cg_Ir": cg["Ir"],
                "cg_D1m": cg["D1m"],
                "cg_DLm": cg["DLm"],
                "total_allocs_4t": al4["total_allocs"],
                "total_alloc_MB_4t": round(al4["total_alloc_bytes"] / (1024 * 1024), 3),
                "peak_live_MB_4t": round(al4["peak_live_bytes"] / (1024 * 1024), 3),
                "rows_allocs": r_a,
                "merge_allocs": m_a,
                "write_schema_allocs": w_a,
                "rewrite_allocs": rw_a,
                "rows_MB": round(r_b / (1024 * 1024), 3),
                "merge_MB": round(m_b / (1024 * 1024), 3),
                "write_schema_MB": round(w_b / (1024 * 1024), 3),
                "rewrite_MB": round(rw_b / (1024 * 1024), 3),
                "wall_1t_ms": t1["wall_ms_median"],
                "user_1t_ms": t1["user_ms_median"],
                "wall_4t_ms": t4["wall_ms_median"],
                "user_4t_ms": t4["user_ms_median"],
                "vm_hwm_MB_4t": round(t4["vm_hwm_kb"] / 1024.0, 2),
            }
            wk_recs[arm] = rec
            rows.append(rec)
            print(
                f"  {arm:24s} eq={'OK' if (json_ok and avro_ok) else 'BAD'}  "
                f"Ir={cg['Ir']:11,}  allocs={al4['total_allocs']:9,} ({rec['total_alloc_MB_4t']:6.2f} MB)  "
                f"1T={rec['wall_1t_ms']:7.2f} ms  4T={rec['wall_4t_ms']:6.2f} ms  HWM={rec['vm_hwm_MB_4t']:6.1f} MB",
                flush=True,
            )

        base = wk_recs["baseline"]
        for r in rows[-len(ARMS) :]:
            r["delta_Ir_pct"] = round(100.0 * (r["cg_Ir"] - base["cg_Ir"]) / max(base["cg_Ir"], 1), 2)
            r["delta_allocs_pct"] = round(100.0 * (r["total_allocs_4t"] - base["total_allocs_4t"]) / max(base["total_allocs_4t"], 1), 2)
            r["delta_1t_pct"] = round(100.0 * (r["wall_1t_ms"] - base["wall_1t_ms"]) / max(base["wall_1t_ms"], 1e-6), 2)
            r["delta_4t_pct"] = round(100.0 * (r["wall_4t_ms"] - base["wall_4t_ms"]) / max(base["wall_4t_ms"], 1e-6), 2)
            r["delta_hwm_pct"] = round(100.0 * (r["vm_hwm_MB_4t"] - base["vm_hwm_MB_4t"]) / max(base["vm_hwm_MB_4t"], 1e-6), 2)

    fields = [
        "workload",
        "arm",
        "json_parity",
        "avro_parity",
        "schema_hash",
        "cg_Ir",
        "delta_Ir_pct",
        "cg_D1m",
        "cg_DLm",
        "total_allocs_4t",
        "delta_allocs_pct",
        "total_alloc_MB_4t",
        "peak_live_MB_4t",
        "rows_allocs",
        "merge_allocs",
        "write_schema_allocs",
        "rewrite_allocs",
        "rows_MB",
        "merge_MB",
        "write_schema_MB",
        "rewrite_MB",
        "wall_1t_ms",
        "delta_1t_pct",
        "user_1t_ms",
        "wall_4t_ms",
        "delta_4t_pct",
        "user_4t_ms",
        "vm_hwm_MB_4t",
        "delta_hwm_pct",
    ]
    with (OUT_DIR / "training_ablation.tsv").open("w", newline="") as f:
        w = csv.DictWriter(f, fieldnames=fields, delimiter="\t", lineterminator="\n")
        w.writeheader()
        w.writerows(rows)
    (OUT_DIR / "training_ablation.json").write_text(
        json.dumps({"arms": ARMS, "mismatches": mismatches, "rows": rows}, indent=2) + "\n"
    )
    print(f"TRAINING_ABLATION_DONE rows={len(rows)} mismatches={mismatches}")


if __name__ == "__main__":
    main()
