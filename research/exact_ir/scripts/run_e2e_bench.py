#!/usr/bin/env python3
"""Run matched end-to-end exact inference benchmarks & full-corpus parity verification
comparing:
  - baseline_master    (unmodified shipped infer_json_schema_from_strings)
  - S1_in_place_ref    (matched reference of 9feb4328's S1_in_place_summary)
  - DirectSlot_L1_only (frozen DirectSlotIR Layer-1 + unmodified OnDag)
  - DirectSlot_L1_L2Q  (frozen DirectSlotIR Layer-1 + proved Layer-2 Field-Independent Quotient)

Collects deterministic Callgrind Ir/D1m/DLm (isolated to infer_window), full-corpus
per-stage alloc-stats (rows, merge, write_schema, rewrite, materialise, reorder, avro),
peak RSS, 3-run median 1T/4T wall & user ms, and asserts ZERO schema/Avro/Arrow hash
mismatches on every corpus across 1T and 4T!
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

ARMS = [
    "baseline_master",
    "S1_in_place_ref",
    "DirectSlot_L1_only",
    "DirectSlot_L1_L2Q",
]

# (name, split, full_path, cg_path, col, mode, cg_limit, runs)
WORKLOADS = [
    # Training real Wikidata
    ("wd_c0_claims", "train", f"{DATA}/bench-data/c0.parquet", f"{DATA}/cg_slices/c0_claims_20.ndjson", "claims", "claims_infer", 20, 3),
    ("wd_s30_claims", "train", f"{DATA}/bench-data/s30.parquet", f"{DATA}/cg_slices/s30_claims_30.ndjson", "claims", "claims_infer", 30, 3),
    ("wd_pp_claims_30", "train", f"{DATA}/synth/pp_claims_200.ndjson", f"{DATA}/synth/pp_claims_200.ndjson", "claims", "claims_infer", 3, 3),
    ("wd_c0_labels", "train", f"{DATA}/bench-data/c0.parquet", f"{DATA}/cg_slices/c0_labels_200.ndjson", "labels", "map_labels", 200, 3),
    ("wd_c0_descriptions", "train", f"{DATA}/bench-data/c0.parquet", f"{DATA}/cg_slices/c0_descriptions_200.ndjson", "descriptions", "map_descriptions", 200, 3),
    ("wd_c0_aliases", "train", f"{DATA}/bench-data/c0.parquet", f"{DATA}/cg_slices/c0_aliases_200.ndjson", "aliases", "map_aliases", 200, 3),
    ("wd_c0_sitelinks_unforced", "train", f"{DATA}/bench-data/c0.parquet", f"{DATA}/cg_slices/c0_sitelinks_200.ndjson", "sitelinks", "sitelinks_unforced", 200, 3),
    ("wd_c0_sitelinks_forced", "forced_check", f"{DATA}/bench-data/c0.parquet", f"{DATA}/cg_slices/c0_sitelinks_200.ndjson", "sitelinks", "sitelinks_forced", 200, 3),
    # Blind held-out real Wikidata
    ("blind_wd_r50_claims", "blind_heldout", f"{DATA}/bench-data/r50.parquet", f"{DATA}/cg_slices/r50_claims_20.ndjson", "claims", "claims_infer", 20, 3),
    ("blind_wd_r90_claims", "blind_heldout", f"{DATA}/bench-data/r90.parquet", f"{DATA}/cg_slices/r90_claims_20.ndjson", "claims", "claims_infer", 20, 3),
    # Held-out & synthetic
    ("ho_github_events", "blind_heldout", f"{DATA}/synth/ho_github_events_and_usual.ndjson", f"{DATA}/synth/ho_github_events_and_usual.ndjson", "row", "default_ndjson", 200, 3),
    ("syn_wide", "synth", f"{DATA}/synth/cal_syn_wide_record.ndjson", f"{DATA}/synth/cal_syn_wide_record.ndjson", "row", "default_ndjson", 200, 3),
    # Adverse uniqueness / order / edge / drift regimes
    ("adv_unique_keys", "adverse", f"{DATA}/synth/adv_unique_keys_per_row.ndjson", f"{DATA}/synth/adv_unique_keys_per_row.ndjson", "row", "default_ndjson", 300, 3),
    ("adv_shuffled_order", "adverse", f"{DATA}/synth/adv_shuffled_key_order.ndjson", f"{DATA}/synth/adv_shuffled_key_order.ndjson", "row", "default_ndjson", 500, 3),
    ("adv_dup_null_num", "adverse", f"{DATA}/synth/adv_dup_null_num.ndjson", f"{DATA}/synth/adv_dup_null_num.ndjson", "row", "default_ndjson", 500, 3),
    ("adv_late_drift", "adverse", f"{DATA}/synth/adv_late_drift.ndjson", f"{DATA}/synth/adv_late_drift.ndjson", "row", "default_ndjson", 500, 3),
]


def run_json(cmd: list[str]) -> dict[str, Any]:
    out = subprocess.check_output(cmd, text=True)
    return json.loads(out.strip().splitlines()[-1])


def run_callgrind(arm: str, path: str, col: str, mode: str, limit: int) -> tuple[int, int, int]:
    with tempfile.NamedTemporaryFile(prefix="cg_e2e_", suffix=".out", delete=False) as tf:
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
            "1",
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
        assert events_line and summary_line, f"missing callgrind summary for {arm}"
        ev = dict(zip(events_line, summary_line))
        ir = ev.get("Ir", 0)
        assert ir > 100_000, f"callgrind captured unexpectedly small Ir={ir} for {arm}"
        d1m = ev.get("D1mr", 0) + ev.get("D1mw", 0)
        dlm = ev.get("DLmr", 0) + ev.get("DLmw", 0)
        return ir, d1m, dlm
    finally:
        if os.path.exists(cg_out):
            os.unlink(cg_out)


def main() -> None:
    out_dir = Path("research/exact_ir/data")
    out_dir.mkdir(parents=True, exist_ok=True)

    results: list[dict[str, Any]] = []
    header = (
        f"{'workload':<24} {'arm':<19} {'cg_Ir':>12} {'dIr_B%':>7} {'dIr_S1%':>8} "
        f"{'allocs':>10} {'rew_al':>9} {'1T_ms':>8} {'4T_ms':>8} {'rssMB':>6} {'parity':>6}"
    )
    print(header)
    print("-" * len(header))

    for wname, split, path, cg_path, col, mode, cg_lim, runs in WORKLOADS:
        w_rows: list[dict[str, Any]] = []
        base_hash_json = None
        base_hash_avro = None
        base_hash_arrow = None
        base_ir = None
        s1_ir = None

        for arm in ARMS:
            ir, d1m, dlm = run_callgrind(arm, cg_path, col, mode, cg_lim)
            r_alloc = run_json([BIN_ALLOC, arm, path, col, mode, "--threads", "1", "--runs", "1"])
            r_1t = run_json([BIN_CG, arm, path, col, mode, "--threads", "1", "--runs", str(runs)])
            r_4t = run_json([BIN_CG, arm, path, col, mode, "--threads", "4", "--runs", str(runs)])
            r_json_1t = run_json([BIN_CG, arm, path, col, mode, "--threads", "1", "--runs", "1", "--no-avro"])
            r_json_4t = run_json([BIN_CG, arm, path, col, mode, "--threads", "4", "--runs", "1", "--no-avro"])

            if arm == "baseline_master":
                base_ir = ir
                base_hash_json = r_json_1t["schema_hash"]
                base_hash_avro = r_1t["schema_hash"]
                base_hash_arrow = r_1t["arrow_hash"]
            elif arm == "S1_in_place_ref":
                s1_ir = ir

            parity_ok = (
                r_json_1t["schema_hash"] == base_hash_json
                and r_json_4t["schema_hash"] == base_hash_json
                and r_1t["schema_hash"] == base_hash_avro
                and r_4t["schema_hash"] == base_hash_avro
                and r_1t["arrow_hash"] == base_hash_arrow
                and r_4t["arrow_hash"] == base_hash_arrow
            )
            assert parity_ok, (
                f"EXACT PARITY MISMATCH on {wname} arm={arm}!\n"
                f"  json 1T={r_json_1t['schema_hash']} 4T={r_json_4t['schema_hash']} base={base_hash_json}\n"
                f"  avro 1T={r_1t['schema_hash']} 4T={r_4t['schema_hash']} base={base_hash_avro}\n"
                f"  arrow 1T={r_1t['arrow_hash']} 4T={r_4t['arrow_hash']} base={base_hash_arrow}"
            )

            stages = r_alloc["stages"]
            rew_allocs = stages.get("rewrite", {}).get("allocs", 0)
            rows_allocs = stages.get("rows", {}).get("allocs", 0)
            merge_allocs = stages.get("merge", {}).get("allocs", 0)
            ws_allocs = stages.get("write_schema", {}).get("allocs", 0)

            rec = {
                "workload": wname,
                "split": split,
                "mode": mode,
                "arm": arm,
                "cg_limit": cg_lim,
                "rows": r_1t["rows"],
                "bytes": r_1t["bytes"],
                "cg_Ir": ir,
                "cg_D1m": d1m,
                "cg_DLm": dlm,
                "total_allocs_1t": r_alloc["total_allocs"],
                "total_alloc_mb_1t": r_alloc["total_alloc_mb"],
                "peak_live_mb_1t": r_alloc["peak_live_mb"],
                "rows_allocs_1t": rows_allocs,
                "merge_allocs_1t": merge_allocs,
                "write_schema_allocs_1t": ws_allocs,
                "rewrite_allocs_1t": rew_allocs,
                "stages_1t": stages,
                "wall_1t_ms": r_1t["median_wall_ms"],
                "user_1t_ms": r_1t["median_user_ms"],
                "wall_4t_ms": r_4t["median_wall_ms"],
                "user_4t_ms": r_4t["median_user_ms"],
                "peak_rss_1t_mb": r_1t["peak_rss_mb"],
                "peak_rss_4t_mb": r_4t["peak_rss_mb"],
                "json_schema_hash": r_json_1t["schema_hash"],
                "avro_schema_hash": r_1t["schema_hash"],
                "arrow_fields_hash": r_1t["arrow_hash"],
                "parity_exact": parity_ok,
            }
            w_rows.append(rec)

        assert base_ir and s1_ir
        for rec in w_rows:
            d_b = (rec["cg_Ir"] - base_ir) * 100.0 / base_ir
            d_s1 = (rec["cg_Ir"] - s1_ir) * 100.0 / s1_ir
            rec["delta_Ir_vs_base_pct"] = round(d_b, 2)
            rec["delta_Ir_vs_S1_pct"] = round(d_s1, 2)
            print(
                f"{rec['workload']:<24} {rec['arm']:<19} {rec['cg_Ir']:>12,} {d_b:>+6.1f}% {d_s1:>+7.1f}% "
                f"{rec['total_allocs_1t']:>10,} {rec['rewrite_allocs_1t']:>9,} "
                f"{rec['wall_1t_ms']:>8.2f} {rec['wall_4t_ms']:>8.2f} {rec['peak_rss_1t_mb']:>6.1f} {'EXACT':>6}",
                flush=True,
            )
            results.append(rec)

    (out_dir / "e2e_bench.json").write_text(json.dumps(results, indent=2) + "\n", encoding="utf-8")
    tsv_lines = [
        "\t".join([
            "workload", "split", "mode", "arm", "cg_limit", "rows",
            "cg_Ir", "delta_Ir_vs_base_pct", "delta_Ir_vs_S1_pct", "cg_D1m", "cg_DLm",
            "total_allocs_1t", "total_alloc_mb_1t", "peak_live_mb_1t",
            "rows_allocs_1t", "merge_allocs_1t", "write_schema_allocs_1t", "rewrite_allocs_1t",
            "wall_1t_ms", "user_1t_ms", "wall_4t_ms", "user_4t_ms",
            "peak_rss_1t_mb", "peak_rss_4t_mb", "json_schema_hash", "avro_schema_hash", "arrow_fields_hash",
            "parity_exact",
        ])
    ]
    for r in results:
        tsv_lines.append("\t".join(str(x) for x in [
            r["workload"], r["split"], r["mode"], r["arm"], r["cg_limit"], r["rows"],
            r["cg_Ir"], r["delta_Ir_vs_base_pct"], r["delta_Ir_vs_S1_pct"], r["cg_D1m"], r["cg_DLm"],
            r["total_allocs_1t"], r["total_alloc_mb_1t"], r["peak_live_mb_1t"],
            r["rows_allocs_1t"], r["merge_allocs_1t"], r["write_schema_allocs_1t"], r["rewrite_allocs_1t"],
            r["wall_1t_ms"], r["user_1t_ms"], r["wall_4t_ms"], r["user_4t_ms"],
            r["peak_rss_1t_mb"], r["peak_rss_4t_mb"], r["json_schema_hash"], r["avro_schema_hash"], r["arrow_fields_hash"],
            r["parity_exact"],
        ]))
    (out_dir / "e2e_bench.tsv").write_text("\n".join(tsv_lines) + "\n", encoding="utf-8")
    print(f"\nSaved {len(results)} matched end-to-end measurements (100% EXACT parity) to {out_dir}/e2e_bench.{{json,tsv}}")


if __name__ == "__main__":
    main()
