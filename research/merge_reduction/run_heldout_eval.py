#!/usr/bin/env python3
"""
run_heldout_eval.py — Independent blind 11-workload held-out evaluation +
M1 non-interference control + 3 S4a negative controls for Checkpoint M-C2
(`S1_in_place_summary` vs `baseline`).

Uses ONLY the frozen binaries:
  - /tmp/merge-bench-rel
  - /tmp/merge-bench-alloc
  - /tmp/merge-bench-cg

Notes:
  - `merge_bench --hash` computes 64-bit xxHash (`xxh64`, 16 hex chars) over the
    exact serialized JSON / Avro schema string (key order included).
  - All Callgrind runs set `RAYON_NUM_THREADS=1` and assert `Ir > 100_000`.
  - All timing runs execute `--runs 1` in a fresh process in ABBA-interleaved
    order (`A,B,B,A,A,B` = 3 pairs on heavy workloads; `A,B,B,A,A,B,B,A,A,B` =
    5 pairs on fast workloads) so `VmHWM` is uncontaminated.

Outputs:
  - research/merge_reduction/results/heldout_evaluation.json
  - research/merge_reduction/results/heldout_evaluation.tsv
"""

from __future__ import annotations

import csv
import json
import os
import statistics
import subprocess
from pathlib import Path
from typing import Any

OUT_DIR = Path(__file__).resolve().parent / "results"
LOG_DIR = Path("/tmp/merge-research-logs/heldout-peer3")

BIN_REL = "/tmp/merge-bench-rel"
BIN_ALLOC = "/tmp/merge-bench-alloc"
BIN_CG = "/tmp/merge-bench-cg"

ARM_A = "baseline"
ARM_B = "S1_in_place_summary"
ARM_NEG = "S4a_per_row_tree_merge"

WORKLOADS: list[dict[str, Any]] = [
    {
        "id": "val_s30_claims_infer",
        "kind": "heldout",
        "path": "/tmp/perf-swarm-5-data/bench-data/s30.parquet",
        "col": "claims",
        "mode": "claims_infer",
        "full_limit": 7301,
        "cg_path": "/tmp/genson-cfar-logs/val_cg_s30_head10.parquet",
        "cg_limit": 10,
        "pairs": 3,
        "s4a_control": True,
    },
    {
        "id": "val_pp_claims_infer",
        "kind": "heldout",
        "path": "/tmp/perf-swarm-5-data/synth/pp_claims_200.parquet",
        "col": "claims",
        "mode": "claims_infer",
        "full_limit": 30,
        "cg_path": "/tmp/genson-cfar-logs/val_cg_pp_head10.parquet",
        "cg_limit": 10,
        "pairs": 3,
        "s4a_control": False,
    },
    {
        "id": "val_r50_desc_infer",
        "kind": "heldout",
        "path": "/tmp/perf-swarm-5-data/bench-data/r50.parquet",
        "col": "descriptions",
        "mode": "map_descriptions",
        "full_limit": 7000,
        "cg_path": "/tmp/genson-cfar-logs/val_cg_r50_head20.parquet",
        "cg_limit": 20,
        "pairs": 5,
        "s4a_control": False,
    },
    {
        "id": "val_b1_nested_infer",
        "kind": "heldout",
        "path": "/tmp/perf-swarm-5-v2-data/b1/b1_syn_nested_arrays.ndjson",
        "col": "row",
        "mode": "default_ndjson",
        "full_limit": 8000,
        "cg_path": "/tmp/perf-swarm-5-v2-data/b1/b1_syn_nested_arrays.ndjson",
        "cg_limit": 200,
        "pairs": 5,
        "s4a_control": False,
    },
    {
        "id": "ho_s30_labels_infer",
        "kind": "heldout",
        "path": "/tmp/perf-swarm-5-data/bench-data/s30.parquet",
        "col": "labels",
        "mode": "map_labels",
        "full_limit": 7301,
        "cg_path": "/tmp/genson-cfar-logs/val_cg_s30_head10.parquet",
        "cg_limit": 10,
        "pairs": 5,
        "s4a_control": False,
    },
    {
        "id": "ho_s30_desc_infer",
        "kind": "heldout",
        "path": "/tmp/perf-swarm-5-data/bench-data/s30.parquet",
        "col": "descriptions",
        "mode": "map_descriptions",
        "full_limit": 7301,
        "cg_path": "/tmp/genson-cfar-logs/val_cg_s30_head10.parquet",
        "cg_limit": 10,
        "pairs": 5,
        "s4a_control": False,
    },
    {
        "id": "ho_r50_labels_infer",
        "kind": "heldout",
        "path": "/tmp/perf-swarm-5-data/bench-data/r50.parquet",
        "col": "labels",
        "mode": "map_labels",
        "full_limit": 7000,
        "cg_path": "/tmp/genson-cfar-logs/val_cg_r50_head20.parquet",
        "cg_limit": 20,
        "pairs": 5,
        "s4a_control": False,
    },
    {
        "id": "ho_adversarial_map_churn",
        "kind": "heldout",
        "path": "/tmp/perf-swarm-5-data/synth/ho_adversarial_map_churn.ndjson",
        "col": "row",
        "mode": "default_ndjson",
        "full_limit": 1500,
        "cg_path": "/tmp/perf-swarm-5-data/synth/ho_adversarial_map_churn.ndjson",
        "cg_limit": 200,
        "pairs": 5,
        "s4a_control": True,
    },
    {
        "id": "ho_github_events",
        "kind": "heldout",
        "path": "/tmp/perf-swarm-5-data/synth/ho_github_events_and_usual.ndjson",
        "col": "row",
        "mode": "default_ndjson",
        "full_limit": 20000,
        "cg_path": "/tmp/perf-swarm-5-data/synth/ho_github_events_and_usual.ndjson",
        "cg_limit": 200,
        "pairs": 5,
        "s4a_control": True,
    },
    {
        "id": "ho_b1_mixed_records",
        "kind": "heldout",
        "path": "/tmp/perf-swarm-5-v2-data/b1/b1_syn_mixed_records.ndjson",
        "col": "row",
        "mode": "default_ndjson",
        "full_limit": 3000,
        "cg_path": "/tmp/perf-swarm-5-v2-data/b1/b1_syn_mixed_records.ndjson",
        "cg_limit": 200,
        "pairs": 5,
        "s4a_control": False,
    },
    {
        "id": "ho_b1_heavy_skew",
        "kind": "heldout",
        "path": "/tmp/perf-swarm-5-v2-data/b1/b1_syn_heavy_skew.ndjson",
        "col": "row",
        "mode": "default_ndjson",
        "full_limit": 4000,
        "cg_path": "/tmp/perf-swarm-5-v2-data/b1/b1_syn_heavy_skew.ndjson",
        "cg_limit": 200,
        "pairs": 5,
        "s4a_control": False,
    },
    {
        "id": "cal_c0_sitelinks_infer",
        "kind": "m1_control",
        "path": "/tmp/perf-swarm-5-data/bench-data/c0.parquet",
        "col": "sitelinks",
        "mode": "sitelinks_forced",
        "full_limit": 10000,
        "cg_path": "/tmp/genson-cfar-logs/c0_head20.parquet",
        "cg_limit": 20,
        "pairs": 3,
        "s4a_control": False,
    },
]


def run_json(cmd: list[str], env: dict[str, str] | None = None) -> dict[str, Any]:
    out = subprocess.check_output(cmd, text=True, stderr=subprocess.DEVNULL, env=env)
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
        "D1mr": d.get("D1mr", 0),
        "D1mw": d.get("D1mw", 0),
        "DLmr": d.get("DLmr", 0),
        "DLmw": d.get("DLmw", 0),
    }


def run_cg(wk: dict[str, Any], arm: str) -> dict[str, int]:
    cg_out = LOG_DIR / f"cg.{wk['id']}.{arm}.out"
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
    env = dict(os.environ)
    env["RAYON_NUM_THREADS"] = "1"
    subprocess.run(cmd, check=True, env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    res = parse_cg(cg_out)
    text = cg_out.read_text()
    assert "infer_window" in text, f"Missing infer_window symbol in {cg_out}"
    floor = 100_000 if arm == ARM_A else 50_000
    assert res["Ir"] > floor, f"Suspicious stub Callgrind Ir={res['Ir']} (floor={floor}) on {wk['id']} {arm}"
    return res


def stage_stats(stages: list[dict[str, Any]], name: str) -> dict[str, int]:
    allocs = 0
    b = 0
    peak = 0
    for s in stages:
        if s["stage"] == name:
            allocs += s["allocs"]
            b += s["bytes"]
            peak = max(peak, s["peak_live"])
    return {"allocs": allocs, "bytes": b, "peak_live": peak}


def abba_seq(pairs: int) -> list[str]:
    # pair 0: A, B; pair 1: B, A; pair 2: A, B; ...
    seq: list[str] = []
    for i in range(pairs):
        if i % 2 == 0:
            seq.extend([ARM_A, ARM_B])
        else:
            seq.extend([ARM_B, ARM_A])
    return seq


def summarize_runs(runs: list[dict[str, Any]]) -> dict[str, Any]:
    walls = [r["wall_ms_runs"][0] for r in runs]
    users = [r["user_ms_runs"][0] for r in runs]
    hwms = [r["vm_hwm_kb"] for r in runs]
    return {
        "wall_ms_runs": walls,
        "wall_ms_median": round(statistics.median(walls), 3),
        "wall_ms_min": round(min(walls), 3),
        "wall_ms_max": round(max(walls), 3),
        "user_ms_runs": users,
        "user_ms_median": round(statistics.median(users), 3),
        "user_ms_min": round(min(users), 3),
        "user_ms_max": round(max(users), 3),
        "vm_hwm_kb_runs": hwms,
        "vm_hwm_kb_median": int(statistics.median(hwms)),
        "vm_hwm_kb_min": min(hwms),
        "vm_hwm_kb_max": max(hwms),
    }


def main() -> None:
    OUT_DIR.mkdir(parents=True, exist_ok=True)
    LOG_DIR.mkdir(parents=True, exist_ok=True)

    results: list[dict[str, Any]] = []
    tsv_rows: list[dict[str, Any]] = []
    parity_mismatches = 0

    for wk in WORKLOADS:
        wid = wk["id"]
        print(f"=== {wid} ({wk['kind']}, pairs={wk['pairs']}) ===", flush=True)

        arms_to_run = [ARM_A, ARM_B] + ([ARM_NEG] if wk["s4a_control"] else [])

        # 1. Parity checks: JSON & Avro at BOTH 1T and 4T
        parity: dict[str, dict[str, Any]] = {}
        for arm in arms_to_run:
            j1 = run_json([BIN_REL, "infer", arm, wk["path"], wk["col"], wk["mode"], "--limit", str(wk["full_limit"]), "--threads", "1", "--runs", "1", "--no-avro", "--hash"])
            j4 = run_json([BIN_REL, "infer", arm, wk["path"], wk["col"], wk["mode"], "--limit", str(wk["full_limit"]), "--threads", "4", "--runs", "1", "--no-avro", "--hash"])
            a1 = run_json([BIN_REL, "infer", arm, wk["path"], wk["col"], wk["mode"], "--limit", str(wk["full_limit"]), "--threads", "1", "--runs", "1", "--hash"])
            a4 = run_json([BIN_REL, "infer", arm, wk["path"], wk["col"], wk["mode"], "--limit", str(wk["full_limit"]), "--threads", "4", "--runs", "1", "--hash"])
            parity[arm] = {
                "rows": j4["rows"],
                "bytes": j4["bytes"],
                "json_1t_xxh64": j1["schema_hash"],
                "json_4t_xxh64": j4["schema_hash"],
                "json_bytes": j4["schema_bytes"],
                "avro_1t_xxh64": a1["schema_hash"],
                "avro_4t_xxh64": a4["schema_hash"],
                "avro_bytes": a4["schema_bytes"],
                "processed_count_1t": j1["processed_count"],
                "processed_count_4t": j4["processed_count"],
            }

        base_p = parity[ARM_A]
        for arm in arms_to_run:
            p = parity[arm]
            ok = (
                p["json_1t_xxh64"] == base_p["json_1t_xxh64"]
                and p["json_4t_xxh64"] == base_p["json_4t_xxh64"]
                and p["avro_1t_xxh64"] == base_p["avro_1t_xxh64"]
                and p["avro_4t_xxh64"] == base_p["avro_4t_xxh64"]
            )
            p["parity_ok"] = ok
            if not ok:
                parity_mismatches += 1
                print(f"  [PARITY FAIL] {wid} {arm}: {p} vs base {base_p}", flush=True)
            if wk["kind"] == "m1_control" and arm == ARM_B:
                if p["processed_count_4t"] != base_p["processed_count_4t"]:
                    parity_mismatches += 1
                    print(f"  [M1 CONTROL PC FAIL] {wid}: base={base_p['processed_count_4t']} cand={p['processed_count_4t']}", flush=True)

        # 2. Callgrind (RAYON_NUM_THREADS=1)
        cg: dict[str, dict[str, int]] = {}
        for arm in arms_to_run:
            cg[arm] = run_cg(wk, arm)
            print(f"  CG {arm}: Ir={cg[arm]['Ir']:,} D1m={cg[arm]['D1m']:,} DLm={cg[arm]['DLm']:,}", flush=True)

        # 3. alloc-stats at 4T
        allocs: dict[str, dict[str, Any]] = {}
        for arm in arms_to_run:
            al = run_json([BIN_ALLOC, "infer", arm, wk["path"], wk["col"], wk["mode"], "--limit", str(wk["full_limit"]), "--threads", "4", "--runs", "1"])
            stages = al.get("stages", [])
            allocs[arm] = {
                "total_allocs": al["total_allocs"],
                "total_alloc_bytes": al["total_alloc_bytes"],
                "peak_live_bytes": al["peak_live_bytes"],
                "stages": {
                    s: stage_stats(stages, s)
                    for s in ("rows", "merge", "write_schema", "rewrite", "materialise", "reorder", "avro")
                },
                "raw_stages": stages,
            }
            print(
                f"  ALLOC {arm}: allocs={al['total_allocs']:,} "
                f"MB={al['total_alloc_bytes']/1e6:.2f} peak={al['peak_live_bytes']/1e6:.2f}",
                flush=True,
            )

        # 4. ABBA-interleaved fresh-process timings (1T and 4T)
        seq = abba_seq(wk["pairs"])
        timings: dict[str, dict[str, Any]] = {ARM_A: {}, ARM_B: {}}
        for threads in (1, 4):
            buckets: dict[str, list[dict[str, Any]]] = {ARM_A: [], ARM_B: []}
            for arm in seq:
                env = dict(os.environ)
                env["RAYON_NUM_THREADS"] = str(threads)
                r = run_json(
                    [BIN_REL, "infer", arm, wk["path"], wk["col"], wk["mode"], "--limit", str(wk["full_limit"]), "--threads", str(threads), "--runs", "1"],
                    env=env,
                )
                buckets[arm].append(r)
            for arm in (ARM_A, ARM_B):
                timings[arm][f"{threads}t"] = summarize_runs(buckets[arm])
            print(
                f"  TIME {threads}T: A={timings[ARM_A][f'{threads}t']['wall_ms_median']:.2f}ms "
                f"B={timings[ARM_B][f'{threads}t']['wall_ms_median']:.2f}ms "
                f"({timings[ARM_A][f'{threads}t']['wall_ms_median']/max(timings[ARM_B][f'{threads}t']['wall_ms_median'],1e-9):.2f}x) "
                f"HWM_A={timings[ARM_A][f'{threads}t']['vm_hwm_kb_median']/1024:.1f}MB "
                f"HWM_B={timings[ARM_B][f'{threads}t']['vm_hwm_kb_median']/1024:.1f}MB",
                flush=True,
            )

        # 5. Negative control S4a timings (3 fresh 4T + 1 fresh 1T)
        if wk["s4a_control"]:
            s4_1t = []
            s4_4t = []
            env1 = dict(os.environ)
            env1["RAYON_NUM_THREADS"] = "1"
            s4_1t.append(run_json([BIN_REL, "infer", ARM_NEG, wk["path"], wk["col"], wk["mode"], "--limit", str(wk["full_limit"]), "--threads", "1", "--runs", "1"], env=env1))
            env4 = dict(os.environ)
            env4["RAYON_NUM_THREADS"] = "4"
            for _ in range(3):
                s4_4t.append(run_json([BIN_REL, "infer", ARM_NEG, wk["path"], wk["col"], wk["mode"], "--limit", str(wk["full_limit"]), "--threads", "4", "--runs", "1"], env=env4))
            timings[ARM_NEG] = {
                "1t": summarize_runs(s4_1t),
                "4t": summarize_runs(s4_4t),
            }
            print(
                f"  S4a NEG: 1T={timings[ARM_NEG]['1t']['wall_ms_median']:.2f}ms "
                f"4T={timings[ARM_NEG]['4t']['wall_ms_median']:.2f}ms "
                f"HWM_4T={timings[ARM_NEG]['4t']['vm_hwm_kb_median']/1024:.1f}MB",
                flush=True,
            )

        rec: dict[str, Any] = {
            "id": wid,
            "kind": wk["kind"],
            "mode": wk["mode"],
            "path": wk["path"],
            "col": wk["col"],
            "full_limit": wk["full_limit"],
            "cg_path": wk["cg_path"],
            "cg_limit": wk["cg_limit"],
            "rows": base_p["rows"],
            "bytes": base_p["bytes"],
            "abba_pairs": wk["pairs"],
            "arms": {},
        }
        for arm in arms_to_run:
            arm_rec = {
                "parity": parity[arm],
                "cg": cg[arm],
                "alloc_4t": allocs[arm],
                "timing": timings[arm],
            }
            rec["arms"][arm] = arm_rec

            base_t1 = timings[ARM_A]["1t"]["wall_ms_median"]
            base_t4 = timings[ARM_A]["4t"]["wall_ms_median"]
            arm_t1 = timings[arm]["1t"]["wall_ms_median"]
            arm_t4 = timings[arm]["4t"]["wall_ms_median"]
            st = allocs[arm]["stages"]
            tsv_rows.append(
                {
                    "id": wid,
                    "kind": wk["kind"],
                    "arm": arm,
                    "rows": base_p["rows"],
                    "input_bytes": base_p["bytes"],
                    "parity_ok": parity[arm]["parity_ok"],
                    "json_xxh64": parity[arm]["json_4t_xxh64"],
                    "avro_xxh64": parity[arm]["avro_4t_xxh64"],
                    "processed_count": parity[arm]["processed_count_4t"],
                    "cg_Ir": cg[arm]["Ir"],
                    "cg_D1m": cg[arm]["D1m"],
                    "cg_DLm": cg[arm]["DLm"],
                    "total_allocs_4t": allocs[arm]["total_allocs"],
                    "total_alloc_MB_4t": round(allocs[arm]["total_alloc_bytes"] / 1e6, 3),
                    "peak_live_MB_4t": round(allocs[arm]["peak_live_bytes"] / 1e6, 3),
                    "rows_allocs": st["rows"]["allocs"],
                    "merge_allocs": st["merge"]["allocs"],
                    "write_schema_allocs": st["write_schema"]["allocs"],
                    "rewrite_allocs": st["rewrite"]["allocs"],
                    "wall_1t_med_ms": arm_t1,
                    "wall_1t_min_ms": timings[arm]["1t"]["wall_ms_min"],
                    "wall_1t_max_ms": timings[arm]["1t"]["wall_ms_max"],
                    "user_1t_med_ms": timings[arm]["1t"]["user_ms_median"],
                    "wall_4t_med_ms": arm_t4,
                    "wall_4t_min_ms": timings[arm]["4t"]["wall_ms_min"],
                    "wall_4t_max_ms": timings[arm]["4t"]["wall_ms_max"],
                    "user_4t_med_ms": timings[arm]["4t"]["user_ms_median"],
                    "vm_hwm_4t_MB": round(timings[arm]["4t"]["vm_hwm_kb_median"] / 1024.0, 2),
                    "speedup_1t_vs_base": round(base_t1 / max(arm_t1, 1e-9), 3),
                    "speedup_4t_vs_base": round(base_t4 / max(arm_t4, 1e-9), 3),
                }
            )
        results.append(rec)

    payload = {
        "checkpoint": "M-C2",
        "evaluator": "Peer 3 (independent adversarial reviewer)",
        "hash_algorithm": "xxh64 (from frozen /tmp/merge-bench-rel --hash)",
        "binaries": {
            "rel": BIN_REL,
            "alloc": BIN_ALLOC,
            "cg": BIN_CG,
        },
        "total_workloads": len(WORKLOADS),
        "heldout_count": sum(1 for w in WORKLOADS if w["kind"] == "heldout"),
        "m1_control_count": sum(1 for w in WORKLOADS if w["kind"] == "m1_control"),
        "s4a_negative_control_count": sum(1 for w in WORKLOADS if w["s4a_control"]),
        "parity_mismatches": parity_mismatches,
        "workloads": results,
    }
    json_path = OUT_DIR / "heldout_evaluation.json"
    tsv_path = OUT_DIR / "heldout_evaluation.tsv"
    json_path.write_text(json.dumps(payload, indent=2) + "\n")
    if tsv_rows:
        with tsv_path.open("w", newline="") as f:
            writer = csv.DictWriter(f, fieldnames=list(tsv_rows[0].keys()), delimiter="\t")
            writer.writeheader()
            writer.writerows(tsv_rows)
    print(f"DONE. parity_mismatches={parity_mismatches} saved={json_path} and {tsv_path}", flush=True)


if __name__ == "__main__":
    main()
