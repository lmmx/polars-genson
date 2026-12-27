#!/usr/bin/env python3
"""Full qualification of fixed DirectSlot_L1_only against verbatim PR #336 (9a0a8cb)
and baseline_master (43621a2) on a common head.

Strictly Layer-1 only (NO L2Q). Executes:
  A. Diagnostic recheck (all 18 workloads from PR336-QUALIFICATION-FREEZE.md)
  B. Fresh untouched blind slices (r10/r30/r70/s10/s50/s70/s90 + r90 non-claims + PR #336 held-out)
  C. Thread-count sweep (1T/2T/4T/8T) + 16T/32T small-block churn stress test
  D. Deterministic Callgrind (Ir/D1m/DLm) on diagnostic & fresh blind slices
  E. 100% JSON Schema (--no-avro), Avro, and Arrow exact hash parity across every corpus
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


def ensure_small_block_churn() -> str:
    p = Path(f"{DATA}/pr336_corpora/small_block_churn_500.ndjson")
    if not p.exists():
        lines = []
        for r in range(500):
            fields = ",".join(f'"f{f}":{f + r}' for f in range(30))
            entries = ",".join(f'"u_{r}_{k}":{{{fields}}}' for k in range(4))
            lines.append("{" + entries + "}")
        p.write_text("\n".join(lines) + "\n", encoding="utf-8")
    return str(p)


# Suite A: Diagnostic recheck (reconciling PR336-QUALIFICATION-FREEZE.md §3)
DIAG_WORKLOADS = [
    ("wd_r90_claims", f"{DATA}/bench-data/r90.parquet", "claims", "claims_infer", 11, [1, 2, 4, 8]),
    ("wd_c0_claims", f"{DATA}/bench-data/c0.parquet", "claims", "claims_infer", 5, [1, 2, 4, 8]),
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
    ("churn_records", f"{DATA}/pr336_corpora/churn_records.ndjson", "row", "default_ndjson", 5, [1, 2, 4, 8]),
    ("churn_leaves", f"{DATA}/pr336_corpora/churn_leaves.ndjson", "row", "default_ndjson", 5, [1, 2, 4, 8]),
    ("churn_giant", f"{DATA}/pr336_corpora/churn_giant.ndjson", "row", "default_ndjson", 5, [1, 4]),
    ("text_few", f"{DATA}/pr336_corpora/text_few.ndjson", "row", "default_ndjson", 5, [1, 2, 4, 8]),
    ("late_churn", f"{DATA}/pr336_corpora/late_churn.ndjson", "row", "default_ndjson", 5, [1, 4]),
    ("late_refusal", f"{DATA}/pr336_corpora/late_refusal.ndjson", "row", "default_ndjson", 5, [1, 4]),
]

# Suite B: Locked fresh untouched blind matrix (PR336-QUALIFICATION-FREEZE.md §4)
BLIND_WORKLOADS = [
    ("blind_r10_claims", f"{DATA}/bench-data/r10.parquet", "claims", "claims_infer", 7, [1, 4]),
    ("blind_r10_labels", f"{DATA}/bench-data/r10.parquet", "labels", "map_labels", 7, [1, 4]),
    ("blind_r10_descriptions", f"{DATA}/bench-data/r10.parquet", "descriptions", "map_descriptions", 7, [1, 4]),
    ("blind_r10_aliases", f"{DATA}/bench-data/r10.parquet", "aliases", "map_aliases", 7, [1, 4]),
    ("blind_r10_sitelinks", f"{DATA}/bench-data/r10.parquet", "sitelinks", "sitelinks_unforced", 7, [1, 4]),
    ("blind_r30_claims", f"{DATA}/bench-data/r30.parquet", "claims", "claims_infer", 7, [1, 4]),
    ("blind_r70_claims", f"{DATA}/bench-data/r70.parquet", "claims", "claims_infer", 9, [1, 2, 4, 8]),
    ("blind_s10_claims", f"{DATA}/bench-data/s10.parquet", "claims", "claims_infer", 7, [1, 4]),
    ("blind_s50_claims", f"{DATA}/bench-data/s50.parquet", "claims", "claims_infer", 7, [1, 4]),
    ("blind_s70_claims", f"{DATA}/bench-data/s70.parquet", "claims", "claims_infer", 7, [1, 4]),
    ("blind_s90_claims", f"{DATA}/bench-data/s90.parquet", "claims", "claims_infer", 7, [1, 2, 4, 8]),
    ("blind_r90_labels", f"{DATA}/bench-data/r90.parquet", "labels", "map_labels", 7, [1, 4]),
    ("blind_r90_descriptions", f"{DATA}/bench-data/r90.parquet", "descriptions", "map_descriptions", 7, [1, 4]),
    ("blind_r90_aliases", f"{DATA}/bench-data/r90.parquet", "aliases", "map_aliases", 7, [1, 4]),
    ("blind_r90_sitelinks", f"{DATA}/bench-data/r90.parquet", "sitelinks", "sitelinks_unforced", 7, [1, 4]),
    ("blind_pr336_nested", f"{DATA}/pr336_corpora/nested.ndjson", "row", "default_ndjson", 7, [1, 4]),
    ("blind_pr336_mixed", f"{DATA}/pr336_corpora/mixed.ndjson", "row", "default_ndjson", 7, [1, 4]),
    ("blind_pr336_skew", f"{DATA}/pr336_corpora/skew.ndjson", "row", "default_ndjson", 7, [1, 4]),
    ("blind_pr336_php_empties", f"{DATA}/pr336_corpora/php_empties.ndjson", "row", "default_ndjson", 7, [1, 4]),
]

CG_SLICES: list[tuple[str, str, str, str, int | None]] = [
    ("wd_r90_claims_full", f"{DATA}/bench-data/r90.parquet", "claims", "claims_infer", None),
    ("blind_r70_claims_full", f"{DATA}/bench-data/r70.parquet", "claims", "claims_infer", None),
    ("blind_r10_claims_100", f"{DATA}/bench-data/r10.parquet", "claims", "claims_infer", 100),
    ("blind_s90_claims_200", f"{DATA}/bench-data/s90.parquet", "claims", "claims_infer", 200),
    ("wd_c0_claims_20", f"{DATA}/cg_slices/c0_claims_20.ndjson", "claims", "claims_infer", 20),
    ("wd_s30_claims_500", f"{DATA}/bench-data/s30.parquet", "claims", "claims_infer", 500),
    ("wd_pp_claims_3", f"{DATA}/synth/pp_claims_200.ndjson", "claims", "claims_infer", 3),
    ("wd_c0_labels_200", f"{DATA}/cg_slices/c0_labels_200.ndjson", "labels", "map_labels", 200),
    ("wd_c0_sitelinks_200", f"{DATA}/cg_slices/c0_sitelinks_200.ndjson", "sitelinks", "sitelinks_unforced", 200),
    ("churn_leaves_500", f"{DATA}/pr336_corpora/churn_leaves.ndjson", "row", "default_ndjson", 500),
    ("blind_php_empties_500", f"{DATA}/pr336_corpora/php_empties.ndjson", "row", "default_ndjson", 500),
]


def run_json(cmd: list[str]) -> dict[str, Any]:
    out = subprocess.check_output(cmd, text=True)
    return json.loads(out.strip().splitlines()[-1])


def run_callgrind(arm: str, path: str, col: str, mode: str, limit: int | None, threads: int = 1) -> dict[str, Any]:
    with tempfile.NamedTemporaryFile(prefix="cg_qual_", suffix=".out", delete=False) as tf:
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
            "--threads",
            str(threads),
            "--runs",
            "1",
        ]
        if limit is not None:
            cmd.extend(["--limit", str(limit)])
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
            for pat in (
                "ingest_block",
                "of_rows",
                "merge_from",
                "absorb",
                "to_dag",
                "node_to_dag",
                "obj_to_dag",
                "rewrite_objects",
                "repeats",
                "check_copy_explosion",
                "from_utf8",
                "close_object",
            ):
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


def run_suite(
    suite_name: str,
    workloads: list[tuple[str, str, str, str, int, list[int]]],
    check_json_schema_parity: bool = True,
) -> list[dict[str, Any]]:
    rows_out: list[dict[str, Any]] = []
    print(f"\n=== {suite_name} ===")
    print(
        f"{'workload':<26} {'T':>2} {'arm':<19} {'med_ms':>7} {'p25..p75':>13} "
        f"{'rows':>6} {'merge':>6} {'toDag':>6} {'rewr':>6} {'avro':>5} "
        f"{'blks':>4} {'fb':>2} {'allocs':>9} {'allocMB':>8} {'rssMB':>6}"
    )
    print("-" * 145)

    for wname, path, col, mode, runs, tlist in workloads:
        # Check JSON Schema (--no-avro) parity once at 4T across all arms
        json_ref_hash = None
        if check_json_schema_parity:
            for arm in ARMS:
                rj = run_json([BIN_CG, arm, path, col, mode, "--threads", "4", "--runs", "1", "--no-avro"])
                if arm == "baseline_master":
                    json_ref_hash = rj["schema_hash"]
                else:
                    assert rj["schema_hash"] == json_ref_hash, (
                        f"JSON SCHEMA PARITY MISMATCH on {wname} arm={arm}: {rj['schema_hash']} != {json_ref_hash}"
                    )

        for t in tlist:
            ref_hash = None
            for arm in ARMS:
                r = run_json([BIN_CG, arm, path, col, mode, "--threads", str(t), "--runs", str(runs)])
                ra = run_json([BIN_ALLOC, arm, path, col, mode, "--threads", str(t), "--runs", "1"])
                if arm == "baseline_master":
                    ref_hash = (r["schema_hash"], r["arrow_hash"])
                else:
                    assert (r["schema_hash"], r["arrow_hash"]) == ref_hash, (
                        f"AVRO/ARROW PARITY MISMATCH on {wname} T={t} arm={arm}"
                    )
                pm = r["phase_medians"]
                rec = {
                    "suite": suite_name,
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
                    "json_schema_hash": json_ref_hash,
                    "avro_schema_hash": r["schema_hash"],
                    "arrow_hash": r["arrow_hash"],
                }
                rows_out.append(rec)
                iqr = f"{r['p25_wall_ms']:.1f}..{r['p75_wall_ms']:.1f}"
                fb = "Y" if pm["fell_back"] else "."
                print(
                    f"{wname:<26} {t:>2} {arm:<19} {r['median_wall_ms']:>7.2f} {iqr:>13} "
                    f"{pm['rows_ms']:>6.2f} {pm['merge_ms']:>6.2f} {pm['write_schema_ms']:>6.2f} "
                    f"{pm['rewrite_ms']:>6.2f} {pm['avro_ms']:>5.2f} "
                    f"{pm['blocks']:>4} {fb:>2} {ra['total_allocs']:>9,} {ra['total_alloc_mb']:>8.2f} {r['peak_rss_mb']:>6.1f}",
                    flush=True,
                )
    return rows_out


def write_tsv(path: Path, rows: list[dict[str, Any]]) -> None:
    hdr = [
        "suite",
        "workload",
        "threads",
        "arm",
        "rows",
        "bytes",
        "med_ms",
        "p25_ms",
        "p75_ms",
        "rows_ms",
        "merge_ms",
        "to_dag_ms",
        "rewrite_ms",
        "avro_ms",
        "blocks",
        "fell_back",
        "allocs",
        "alloc_mb",
        "peak_live_mb",
        "rss_mb",
        "json_hash",
        "avro_hash",
        "arrow_hash",
    ]
    lines = ["\t".join(hdr)]
    for r in rows:
        pm = r["phase_medians"]
        lines.append(
            "\t".join(
                str(x)
                for x in [
                    r["suite"],
                    r["workload"],
                    r["threads"],
                    r["arm"],
                    r["rows"],
                    r["bytes"],
                    r["median_wall_ms"],
                    r["p25_wall_ms"],
                    r["p75_wall_ms"],
                    pm["rows_ms"],
                    pm["merge_ms"],
                    pm["write_schema_ms"],
                    pm["rewrite_ms"],
                    pm["avro_ms"],
                    pm["blocks"],
                    int(pm["fell_back"]),
                    r["total_allocs"],
                    r["total_alloc_mb"],
                    r["peak_live_mb"],
                    r["peak_rss_mb"],
                    r["json_schema_hash"],
                    r["avro_schema_hash"],
                    r["arrow_hash"],
                ]
            )
        )
    path.write_text("\n".join(lines) + "\n", encoding="utf-8")


def main() -> None:
    out_dir = Path("research/exact_ir/data")
    out_dir.mkdir(parents=True, exist_ok=True)
    sb_churn_path = ensure_small_block_churn()

    diag_rows = run_suite("DIAG_RECHECK", DIAG_WORKLOADS)
    blind_rows = run_suite("FRESH_BLIND", BLIND_WORKLOADS)
    stress_rows = run_suite(
        "SMALL_BLOCK_CHURN_STRESS",
        [("small_block_churn_500", sb_churn_path, "row", "default_ndjson", 5, [1, 4, 8, 16, 32])],
    )

    print("\n=== CALLGRIND DETERMINISTIC COSTING (1T, DIAG + FRESH BLIND) ===")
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
            cg_rows.append(
                {
                    "slice": cname,
                    "arm": arm,
                    **cg,
                    "dIr_base_pct": round(d_b, 2),
                    "dIr_pr336_pct": round(d_p, 2),
                }
            )
            print(
                f"{cname:<24} {arm:<19} Ir={cg['Ir']:>12,} ({d_b:+6.1f}% vs B, {d_p:+6.1f}% vs PR336) "
                f"D1m={cg['D1m']:>9,} DLm={cg['DLm']:>8,}",
                flush=True,
            )

    (out_dir / "pr336_qualify.json").write_text(
        json.dumps(
            {
                "diag_recheck": diag_rows,
                "small_block_churn_stress": stress_rows,
                "callgrind": cg_rows,
            },
            indent=2,
        )
        + "\n",
        encoding="utf-8",
    )
    (out_dir / "pr336_blind.json").write_text(
        json.dumps({"fresh_blind": blind_rows}, indent=2) + "\n",
        encoding="utf-8",
    )
    write_tsv(out_dir / "pr336_qualify.tsv", diag_rows + stress_rows)
    write_tsv(out_dir / "pr336_blind.tsv", blind_rows)
    print(f"\nSaved qualification & blind receipts to {out_dir}/pr336_{{qualify,blind}}.{{json,tsv}}")


if __name__ == "__main__":
    main()
