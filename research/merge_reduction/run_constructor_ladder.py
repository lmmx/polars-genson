#!/usr/bin/env python3
"""
run_constructor_ladder.py — Measure the L0..L4 constructor-first lower-bound ladder
on training corpora ONLY (before implementing or comparing full consumers).

Outputs:
  - research/merge_reduction/results/constructor_ladder.json
  - research/merge_reduction/results/constructor_ladder.tsv
"""

from __future__ import annotations

import csv
import json
import re
import subprocess
from pathlib import Path
from typing import Any

REPO_ROOT = Path(__file__).resolve().parents[2]
OUT_DIR = Path(__file__).resolve().parent / "results"
LOG_DIR = Path("/tmp/merge-research-logs")

BIN_REL = "/tmp/merge-bench-rel"
BIN_ALLOC = "/tmp/merge-bench-alloc"
BIN_CG = "/tmp/merge-bench-cg"

ARMS = [
    "L0_lex_noop",
    "L1_lex_key_intern",
    "L2_ctor_in_place_summary",
    "L3_ctor_flat_rowstates",
    "L4_ctor_shipped_rowstates",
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
]


def run_json(cmd: list[str]) -> dict[str, Any]:
    out = subprocess.check_output(cmd, text=True, stderr=subprocess.DEVNULL)
    for line in reversed(out.splitlines()):
        line = line.strip()
        if line.startswith("{"):
            return json.loads(line)
    raise RuntimeError(f"No JSON line in output for {cmd}: {out!r}")


def parse_callgrind_totals(cg_file: Path) -> dict[str, int]:
    text = cg_file.read_text()
    events: list[str] = []
    totals: list[int] = []
    for line in text.splitlines():
        if line.startswith("events:"):
            events = line.split(":", 1)[1].strip().split()
        elif line.startswith("summary:"):
            totals = [int(x) for x in line.split(":", 1)[1].strip().split()]
            break
    if not events or not totals:
        raise RuntimeError(f"Missing events/summary in {cg_file}")
    d = dict(zip(events, totals))
    return {
        "Ir": d.get("Ir", 0),
        "D1m": d.get("D1mr", 0) + d.get("D1mw", 0),
        "DLm": d.get("DLmr", 0) + d.get("DLmw", 0),
        "Bcm": d.get("Bcm", 0),
        "Bim": d.get("Bim", 0),
    }


def run_callgrind(wk: dict[str, Any], arm: str) -> dict[str, int]:
    cg_out = LOG_DIR / f"cg.ctor.{wk['id']}.{arm}.out"
    cmd = [
        "valgrind",
        "--tool=callgrind",
        "--cache-sim=yes",
        "--branch-sim=yes",
        "--collect-atstart=no",
        "--toggle-collect=*ctor_window*",
        f"--callgrind-out-file={cg_out}",
        BIN_CG,
        "ctor",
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
    subprocess.run(cmd, check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    return parse_callgrind_totals(cg_out)


def main() -> None:
    OUT_DIR.mkdir(parents=True, exist_ok=True)
    LOG_DIR.mkdir(parents=True, exist_ok=True)

    rows: list[dict[str, Any]] = []
    for wk in TRAINING:
        print(f"=== {wk['id']} ===", flush=True)
        wk_results: dict[str, dict[str, Any]] = {}
        for arm in ARMS:
            cg = run_callgrind(wk, arm)
            al1 = run_json(
                [
                    BIN_ALLOC,
                    "ctor",
                    arm,
                    wk["path"],
                    wk["col"],
                    wk["mode"],
                    "--limit",
                    str(wk["full_limit"]),
                    "--threads",
                    "1",
                    "--runs",
                    "1",
                ]
            )
            al4 = run_json(
                [
                    BIN_ALLOC,
                    "ctor",
                    arm,
                    wk["path"],
                    wk["col"],
                    wk["mode"],
                    "--limit",
                    str(wk["full_limit"]),
                    "--threads",
                    "4",
                    "--runs",
                    "1",
                ]
            )
            t1 = run_json(
                [
                    BIN_REL,
                    "ctor",
                    arm,
                    wk["path"],
                    wk["col"],
                    wk["mode"],
                    "--limit",
                    str(wk["full_limit"]),
                    "--threads",
                    "1",
                    "--runs",
                    "5",
                ]
            )
            t4 = run_json(
                [
                    BIN_REL,
                    "ctor",
                    arm,
                    wk["path"],
                    wk["col"],
                    wk["mode"],
                    "--limit",
                    str(wk["full_limit"]),
                    "--threads",
                    "4",
                    "--runs",
                    "5",
                ]
            )
            rec = {
                "workload": wk["id"],
                "arm": arm,
                "cg_rows": wk["cg_limit"],
                "full_rows": t1["rows"],
                "full_bytes": t1["bytes"],
                "ok": t1["ok"],
                "cg_Ir": cg["Ir"],
                "cg_D1m": cg["D1m"],
                "cg_DLm": cg["DLm"],
                "cg_Bcm": cg["Bcm"],
                "cg_Bim": cg["Bim"],
                "allocs_1t": al1["allocs"],
                "alloc_MB_1t": round(al1["alloc_bytes"] / (1024 * 1024), 3),
                "peak_MB_1t": round(al1["peak_live"] / (1024 * 1024), 3),
                "allocs_4t": al4["allocs"],
                "alloc_MB_4t": round(al4["alloc_bytes"] / (1024 * 1024), 3),
                "peak_MB_4t": round(al4["peak_live"] / (1024 * 1024), 3),
                "wall_1t_ms": t1["wall_ms_median"],
                "user_1t_ms": t1["user_ms_median"],
                "wall_4t_ms": t4["wall_ms_median"],
                "user_4t_ms": t4["user_ms_median"],
            }
            wk_results[arm] = rec
            rows.append(rec)
            print(
                f"  {arm:26s} Ir={cg['Ir']:11,}  DLm={cg['DLm']:7,}  "
                f"alloc1T={al1['allocs']:9,} ({rec['alloc_MB_1t']:6.2f} MB)  "
                f"1T={rec['wall_1t_ms']:7.2f} ms  4T={rec['wall_4t_ms']:6.2f} ms",
                flush=True,
            )

        # Compute gap vs L1 and L4 on the fly
        l1 = wk_results["L1_lex_key_intern"]
        l4 = wk_results["L4_ctor_shipped_rowstates"]
        for r in rows[-len(ARMS) :]:
            r["delta_Ir_vs_L1"] = r["cg_Ir"] - l1["cg_Ir"]
            r["pct_Ir_vs_L4"] = round(100.0 * (r["cg_Ir"] - l4["cg_Ir"]) / max(l4["cg_Ir"], 1), 2)
            r["pct_1t_vs_L4"] = round(
                100.0 * (r["wall_1t_ms"] - l4["wall_1t_ms"]) / max(l4["wall_1t_ms"], 1e-6), 2
            )
            r["pct_alloc_vs_L4"] = round(
                100.0 * (r["allocs_1t"] - l4["allocs_1t"]) / max(l4["allocs_1t"], 1), 2
            )

    fields = [
        "workload",
        "arm",
        "cg_rows",
        "full_rows",
        "full_bytes",
        "ok",
        "cg_Ir",
        "cg_D1m",
        "cg_DLm",
        "cg_Bcm",
        "cg_Bim",
        "delta_Ir_vs_L1",
        "pct_Ir_vs_L4",
        "allocs_1t",
        "alloc_MB_1t",
        "peak_MB_1t",
        "allocs_4t",
        "alloc_MB_4t",
        "peak_MB_4t",
        "pct_alloc_vs_L4",
        "wall_1t_ms",
        "user_1t_ms",
        "wall_4t_ms",
        "user_4t_ms",
        "pct_1t_vs_L4",
    ]
    with (OUT_DIR / "constructor_ladder.tsv").open("w", newline="") as f:
        w = csv.DictWriter(f, fieldnames=fields, delimiter="\t", lineterminator="\n")
        w.writeheader()
        w.writerows(rows)

    (OUT_DIR / "constructor_ladder.json").write_text(
        json.dumps({"arms": ARMS, "workloads": [w["id"] for w in TRAINING], "rows": rows}, indent=2)
        + "\n"
    )
    print(f"CTOR_LADDER_OK rows={len(rows)}")


if __name__ == "__main__":
    main()
