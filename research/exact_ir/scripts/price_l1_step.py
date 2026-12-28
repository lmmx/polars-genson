#!/usr/bin/env python3
"""Separate per-fix pricing harness for the 5 L1 regression closure steps (F1..F4).
Runs strictly on the diagnostic panel (ZERO new blind corpora touched!).
Measures interleaved return_wall_ms, full_wall_ms (incl. drop drain), drop_work_ms,
drop_drain_ms, total_allocs, total_alloc_mb, peak_live_mb, peak_rss_mb, and
deterministic Callgrind (Ir, D1m, DLm, Bm).
"""

from __future__ import annotations

import json
import os
import sys
import subprocess
import tempfile
from pathlib import Path
from typing import Any

DATA = "/tmp/perf-swarm-5-data"
BIN_CG = "/tmp/ir-e2e-cg"
BIN_ALLOC = "/tmp/ir-e2e-alloc"

# Diagnostic panel covering all 5 target regressions + core Wikidata anchors (NO new blind corpora!)
PANEL = [
    ("wd_r90_claims", f"{DATA}/bench-data/r90.parquet", "claims", "claims_infer", 9, [1, 2, 4, 8]),
    ("wd_c0_claims", f"{DATA}/bench-data/c0.parquet", "claims", "claims_infer", 5, [1, 2, 4]),
    ("wd_s30_claims", f"{DATA}/bench-data/s30.parquet", "claims", "claims_infer", 5, [1, 4]),
    ("pr336_mixed", f"{DATA}/pr336_corpora/mixed.ndjson", "row", "default_ndjson", 7, [1, 4]),
    ("adv_shuffled_order", f"{DATA}/synth/adv_shuffled_key_order.ndjson", "row", "default_ndjson", 7, [1, 4]),
    ("pr336_php_empties", f"{DATA}/pr336_corpora/php_empties.ndjson", "row", "default_ndjson", 7, [1, 4]),
    ("churn_giant", f"{DATA}/pr336_corpora/churn_giant.ndjson", "row", "default_ndjson", 5, [1, 4]),
    ("churn_leaves", f"{DATA}/pr336_corpora/churn_leaves.ndjson", "row", "default_ndjson", 5, [1, 4]),
    ("text_few", f"{DATA}/pr336_corpora/text_few.ndjson", "row", "default_ndjson", 5, [1, 4]),
]

CG_PANEL = [
    ("pr336_mixed_500", f"{DATA}/pr336_corpora/mixed.ndjson", "row", "default_ndjson", 500),
    ("adv_shuffled_500", f"{DATA}/synth/adv_shuffled_key_order.ndjson", "row", "default_ndjson", 500),
    ("php_empties_500", f"{DATA}/pr336_corpora/php_empties.ndjson", "row", "default_ndjson", 500),
    ("churn_giant_16", f"{DATA}/pr336_corpora/churn_giant.ndjson", "row", "default_ndjson", None),
    ("wd_r90_claims_full", f"{DATA}/bench-data/r90.parquet", "claims", "claims_infer", None),
    ("wd_c0_claims_20", f"{DATA}/cg_slices/c0_claims_20.ndjson", "claims", "claims_infer", 20),
]


def run_json(cmd: list[str]) -> dict[str, Any]:
    out = subprocess.check_output(cmd, text=True)
    return json.loads(out.strip().splitlines()[-1])


def cg_run(arm: str, path: str, col: str, mode: str, lim: int | None) -> dict[str, int]:
    with tempfile.NamedTemporaryFile(prefix="cg_ab_", suffix=".out", delete=False) as tf:
        out = tf.name
    try:
        cmd = [
            "valgrind", "--tool=callgrind", "--cache-sim=yes", "--branch-sim=yes",
            "--collect-atstart=no", "--toggle-collect=*infer_window*",
            f"--callgrind-out-file={out}",
            BIN_CG, arm, path, col, mode, "--threads", "1", "--runs", "1",
        ]
        if lim is not None:
            cmd += ["--limit", str(lim)]
        subprocess.run(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=True)
        txt = Path(out).read_text(errors="replace")
        ev = dict(zip(
            next(l.split(":", 1)[1].split() for l in txt.splitlines() if l.startswith("events:")),
            [int(x) for x in next(l.split(":", 1)[1].split() for l in txt.splitlines() if l.startswith("summary:"))],
        ))
        return {
            "Ir": ev["Ir"],
            "D1m": ev.get("D1mr", 0) + ev.get("D1mw", 0),
            "DLm": ev.get("DLmr", 0) + ev.get("DLmw", 0),
            "Bm": ev.get("Bcm", 0) + ev.get("Bim", 0),
        }
    finally:
        if os.path.exists(out):
            os.unlink(out)


def main() -> None:
    if len(sys.argv) < 3:
        print("usage: price_l1_step.py <step_tag> <arm1,arm2,...> [--skip-cg]")
        sys.exit(2)
    tag = sys.argv[1]
    arms = sys.argv[2].split(",")
    skip_cg = "--skip-cg" in sys.argv[3:]

    wall_rows = []
    print(f"\n=== ABLATION STEP: {tag} ({', '.join(arms)}) ===")
    print(
        f"{'workload':<20} {'T':>2} {'arm':<25} | {'ret_ms':>7} {'full_ms':>7} {'drpW':>5} {'drpD':>5} "
        f"{'rows':>6} {'mrg':>5} | {'allocMB':>7} {'liveMB':>6} {'rssMB':>6} {'fb':>2}"
    )
    print("-" * 124)

    for wname, path, col, mode, runs, tlist in PANEL:
        for t in tlist:
            # Measure allocs once per arm + interleaved full-lifetime wall runs
            for arm in arms:
                r = run_json([BIN_CG, arm, path, col, mode, "--threads", str(t), "--runs", str(runs)])
                ra = run_json([BIN_ALLOC, arm, path, col, mode, "--threads", str(t), "--runs", "1"])
                pm = r["phase_medians"]
                rec = {
                    "step": tag,
                    "workload": wname,
                    "threads": t,
                    "arm": arm,
                    "return_wall_ms": r["return_wall_ms"],
                    "full_wall_ms": r["full_wall_ms"],
                    "p25_wall_ms": r["p25_wall_ms"],
                    "p75_wall_ms": r["p75_wall_ms"],
                    "drop_work_ms": pm["drop_work_ms"],
                    "drop_drain_ms": pm["drop_drain_ms"],
                    "rows_ms": pm["rows_ms"],
                    "merge_ms": pm["merge_ms"],
                    "write_schema_ms": pm["write_schema_ms"],
                    "fell_back": pm["fell_back"],
                    "total_allocs": ra["total_allocs"],
                    "total_alloc_mb": ra["total_alloc_mb"],
                    "peak_live_mb": ra["peak_live_mb"],
                    "peak_rss_mb": r["peak_rss_mb"],
                    "schema_hash": r["schema_hash"],
                    "arrow_hash": r["arrow_hash"],
                }
                wall_rows.append(rec)
                fb = "Y" if pm["fell_back"] else "."
                print(
                    f"{wname:<20} {t:>2} {arm:<25} | {r['return_wall_ms']:>7.2f} {r['full_wall_ms']:>7.2f} "
                    f"{pm['drop_work_ms']:>5.2f} {pm['drop_drain_ms']:>5.2f} "
                    f"{pm['rows_ms']:>6.2f} {pm['merge_ms']:>5.2f} | "
                    f"{ra['total_alloc_mb']:>7.2f} {ra['peak_live_mb']:>6.1f} {r['peak_rss_mb']:>6.1f} {fb:>2}",
                    flush=True,
                )

    cg_rows = []
    if not skip_cg:
        print(f"\n--- CALLGRIND ({tag}) ---")
        for cname, path, col, mode, lim in CG_PANEL:
            for arm in arms:
                if arm in ("DirectSlot_L1_v0_defer_all", "DirectSlot_L1_sync_drop"):
                    continue
                ev = cg_run(arm, path, col, mode, lim)
                cg_rows.append({"step": tag, "slice": cname, "arm": arm, **ev})
                print(f"{cname:<20} {arm:<25} | Ir={ev['Ir']:>12,} D1m={ev['D1m']:>9,} DLm={ev['DLm']:>8,} Bm={ev['Bm']:>9,}", flush=True)

    out_path = Path("research/exact_ir/data/l1_ablation.json")
    existing = json.loads(out_path.read_text()) if out_path.exists() else {"steps": {}}
    existing["steps"][tag] = {"wall": wall_rows, "callgrind": cg_rows}
    out_path.write_text(json.dumps(existing, indent=2) + "\n", encoding="utf-8")
    print(f"\nRecorded step '{tag}' to {out_path}")


if __name__ == "__main__":
    main()
