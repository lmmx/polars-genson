#!/usr/bin/env python3
"""Diagnostic qualification of fe3ce19 DirectSlot_L1_only vs verbatim PR #336 (9a0a8cb)
and baseline_master (43621a2) on a common head, with per-phase wall timings, quartiles,
alloc-stats, and targeted Callgrind per-function attribution (merge_from & node_to_dag).
Does NOT touch fresh blind datasets (r10/r30/r70/s10/s50/s70/s90).
"""

from __future__ import annotations

import json
import os
import subprocess
import tempfile
from pathlib import Path
from typing import Any

DATA = "/tmp/perf-swarm-5-data"
BIN_CG = "/tmp/ir-e2e-cg"
BIN_ALLOC = "/tmp/ir-e2e-alloc"

ARMS = ["baseline_master", "pr336_summary", "DirectSlot_L1_only"]

# Diagnostic workloads (training + r90/r50 + PR #336 churn shapes; fresh blind datasets untouched)
DIAG_WORKLOADS = [
    ("wd_r90_claims", f"{DATA}/bench-data/r90.parquet", "claims", "claims_infer", 11, [1, 2, 4, 8]),
    ("wd_c0_claims", f"{DATA}/bench-data/c0.parquet", "claims", "claims_infer", 5, [1, 4]),
    ("wd_s30_claims", f"{DATA}/bench-data/s30.parquet", "claims", "claims_infer", 7, [1, 4]),
    ("wd_pp_claims_30", f"{DATA}/synth/pp_claims_200.ndjson", "claims", "claims_infer", 5, [1, 4]),
    ("wd_r50_claims", f"{DATA}/bench-data/r50.parquet", "claims", "claims_infer", 7, [1, 4]),
    ("wd_c0_labels", f"{DATA}/bench-data/c0.parquet", "labels", "map_labels", 7, [1, 4]),
    ("wd_c0_descriptions", f"{DATA}/bench-data/c0.parquet", "descriptions", "map_descriptions", 7, [1, 4]),
    ("wd_c0_aliases", f"{DATA}/bench-data/c0.parquet", "aliases", "map_aliases", 7, [1, 4]),
    ("wd_c0_sitelinks_unforced", f"{DATA}/bench-data/c0.parquet", "sitelinks", "sitelinks_unforced", 7, [1, 4]),
    ("wd_c0_sitelinks_forced", f"{DATA}/bench-data/c0.parquet", "sitelinks", "sitelinks_forced", 3, [1, 4]),
    ("adv_unique_keys", f"{DATA}/synth/adv_unique_keys_per_row.ndjson", "row", "default_ndjson", 5, [1, 4]),
    ("adv_shuffled_order", f"{DATA}/synth/adv_shuffled_key_order.ndjson", "row", "default_ndjson", 7, [1, 4]),
    ("churn_records", f"{DATA}/pr336_corpora/churn_records.ndjson", "row", "default_ndjson", 5, [1, 4]),
    ("churn_leaves", f"{DATA}/pr336_corpora/churn_leaves.ndjson", "row", "default_ndjson", 5, [1, 4]),
    ("churn_giant", f"{DATA}/pr336_corpora/churn_giant.ndjson", "row", "default_ndjson", 5, [1, 4]),
    ("text_few", f"{DATA}/pr336_corpora/text_few.ndjson", "row", "default_ndjson", 5, [1, 4]),
    ("late_churn", f"{DATA}/pr336_corpora/late_churn.ndjson", "row", "default_ndjson", 5, [1, 4]),
    ("late_refusal", f"{DATA}/pr336_corpora/late_refusal.ndjson", "row", "default_ndjson", 5, [1, 4]),
]

CG_SLICES = [
    ("wd_r90_claims_full", f"{DATA}/bench-data/r90.parquet", "claims", "claims_infer", 1081),
    ("wd_r90_claims_20", f"{DATA}/cg_slices/r90_claims_20.ndjson", "claims", "claims_infer", 20),
    ("wd_c0_claims_20", f"{DATA}/cg_slices/c0_claims_20.ndjson", "claims", "claims_infer", 20),
    ("wd_s30_claims_30", f"{DATA}/cg_slices/s30_claims_30.ndjson", "claims", "claims_infer", 30),
    ("wd_pp_claims_3", f"{DATA}/synth/pp_claims_200.ndjson", "claims", "claims_infer", 3),
    ("wd_c0_labels_200", f"{DATA}/cg_slices/c0_labels_200.ndjson", "labels", "map_labels", 200),
    ("wd_c0_sitelinks_200", f"{DATA}/cg_slices/c0_sitelinks_200.ndjson", "sitelinks", "sitelinks_unforced", 200),
]


def run_json(cmd: list[str]) -> dict[str, Any]:
    out = subprocess.check_output(cmd, text=True)
    return json.loads(out.strip().splitlines()[-1])


def run_callgrind(arm: str, path: str, col: str, mode: str, limit: int, threads: int = 1) -> dict[str, Any]:
    with tempfile.NamedTemporaryFile(prefix="cg_diag_", suffix=".out", delete=False) as tf:
        cg_out = tf.name
    try:
        cmd = [
            "valgrind",
            "--tool=callgrind",
            "--cache-sim=yes",
            "--collect-atstart=no",
            "--toggle-collect=*infer_window*",
            f"--callgrind-out-file={cg_out}",
            BIN_CG,
            arm,
            path,
            col,
            mode,
            "--limit",
            str(limit),
            "--threads",
            str(threads),
            "--runs",
            "1",
        ]
        subprocess.run(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=True)
        txt = Path(cg_out).read_text(encoding="utf-8", errors="replace")
        events_line = None
        summary_line = None
        for line in txt.splitlines():
            if line.startswith("events:"):
                events_line = line.split(":", 1)[1].strip().split()
            elif line.startswith("summary:"):
                summary_line = [int(x) for x in line.split(":", 1)[1].strip().split()]
        assert events_line and summary_line
        ev = dict(zip(events_line, summary_line))
        ir = ev.get("Ir", 0)
        assert ir > 100_000, f"tiny Ir={ir} for {arm}"
        ann = subprocess.check_output(["callgrind_annotate", "--inclusive=yes", cg_out], text=True)
        top_fns = []
        for line in ann.splitlines():
            for pat in ("ingest_block", "of_rows", "merge_from", "absorb", "to_dag", "node_to_dag", "obj_to_dag", "rewrite_objects", "repeats", "from_utf8"):
                if pat in line and "%" in line:
                    top_fns.append(line.strip())
                    break
        return {
            "Ir": ir,
            "D1m": ev.get("D1mr", 0) + ev.get("D1mw", 0),
            "DLm": ev.get("DLmr", 0) + ev.get("DLmw", 0),
            "key_fns": top_fns[:15],
        }
    finally:
        if os.path.exists(cg_out):
            os.unlink(cg_out)


def main() -> None:
    out_dir = Path("research/exact_ir/data")
    out_dir.mkdir(parents=True, exist_ok=True)

    wall_rows: list[dict[str, Any]] = []
    print(
        f"{'workload':<24} {'T':>2} {'arm':<19} {'med_ms':>7} {'p25..p75':>13} "
        f"{'rows':>6} {'merge':>6} {'toDag':>6} {'rewr':>6} {'avro':>5} "
        f"{'blks':>4} {'fb':>2} {'allocs':>9} {'rssMB':>6}"
    )
    print("-" * 132)

    for wname, path, col, mode, runs, tlist in DIAG_WORKLOADS:
        # Interleave arms per thread count to cancel drift
        ref_hash: dict[int, tuple[str, str]] = {}
        alloc_cache: dict[tuple[str, int], dict[str, Any]] = {}
        for t in tlist:
            for arm in ARMS:
                r = run_json([BIN_CG, arm, path, col, mode, "--threads", str(t), "--runs", str(runs)])
                ra = run_json([BIN_ALLOC, arm, path, col, mode, "--threads", str(t), "--runs", "1"])
                alloc_cache[(arm, t)] = ra
                if arm == "baseline_master":
                    ref_hash[t] = (r["schema_hash"], r["arrow_hash"])
                else:
                    assert (r["schema_hash"], r["arrow_hash"]) == ref_hash[t], (
                        f"PARITY MISMATCH on {wname} T={t} arm={arm}"
                    )
                pm = r["phase_medians"]
                rec = {
                    "workload": wname,
                    "threads": t,
                    "arm": arm,
                    "runs": runs,
                    "rows": r["rows"],
                    "bytes": r["bytes"],
                    "median_wall_ms": r["median_wall_ms"],
                    "min_wall_ms": r["min_wall_ms"],
                    "p25_wall_ms": r["p25_wall_ms"],
                    "p75_wall_ms": r["p75_wall_ms"],
                    "max_wall_ms": r["max_wall_ms"],
                    "all_wall_ms": r["all_wall_ms"],
                    "median_user_ms": r["median_user_ms"],
                    "peak_rss_mb": r["peak_rss_mb"],
                    "total_allocs": ra["total_allocs"],
                    "total_alloc_mb": ra["total_alloc_mb"],
                    "peak_live_mb": ra["peak_live_mb"],
                    "stages_allocs": ra["stages"],
                    "phase_medians": pm,
                    "schema_hash": r["schema_hash"],
                    "arrow_hash": r["arrow_hash"],
                }
                wall_rows.append(rec)
                iqr = f"{r['p25_wall_ms']:.1f}..{r['p75_wall_ms']:.1f}"
                fb = "Y" if pm["fell_back"] else "."
                print(
                    f"{wname:<24} {t:>2} {arm:<19} {r['median_wall_ms']:>7.2f} {iqr:>13} "
                    f"{pm['rows_ms']:>6.2f} {pm['merge_ms']:>6.2f} {pm['write_schema_ms']:>6.2f} "
                    f"{pm['rewrite_ms']:>6.2f} {pm['avro_ms']:>5.2f} "
                    f"{pm['blocks']:>4} {fb:>2} {ra['total_allocs']:>9,} {r['peak_rss_mb']:>6.1f}",
                    flush=True,
                )

    print("\n=== CALLGRIND PER-FUNCTION ATTRIBUTION (1T) ===")
    cg_rows: list[dict[str, Any]] = []
    for cname, path, col, mode, lim in CG_SLICES:
        base_ir = None
        pr_ir = None
        for arm in ARMS:
            cg = run_callgrind(arm, path, col, mode, lim, 1)
            if arm == "baseline_master":
                base_ir = cg["Ir"]
            elif arm == "pr336_summary":
                pr_ir = cg["Ir"]
            d_b = (cg["Ir"] - base_ir) * 100.0 / base_ir if base_ir else 0.0
            d_p = (cg["Ir"] - pr_ir) * 100.0 / pr_ir if pr_ir else 0.0
            cg_rows.append({"slice": cname, "arm": arm, **cg, "dIr_base_pct": round(d_b, 2), "dIr_pr336_pct": round(d_p, 2)})
            print(
                f"{cname:<22} {arm:<19} Ir={cg['Ir']:>12,} ({d_b:+6.1f}% vs B, {d_p:+6.1f}% vs PR336) "
                f"D1m={cg['D1m']:>9,} DLm={cg['DLm']:>8,}",
                flush=True,
            )

    (out_dir / "pr336_diag.json").write_text(
        json.dumps({"wall": wall_rows, "callgrind": cg_rows}, indent=2) + "\n",
        encoding="utf-8",
    )
    print(f"\nSaved diagnosis to {out_dir}/pr336_diag.json")


if __name__ == "__main__":
    main()
