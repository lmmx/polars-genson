#!/usr/bin/env python3
"""Run the isolated constructor-first pricing ladder (L0, L1, L2_s1, L4_rowstates, C1..C5).

Collects deterministic Callgrind Ir/D1m/DLm (isolated to `ctor_window`), exact primitive op
counts, exact allocation counts/MB, and multi-round 1T/4T wall times across real Wikidata,
synthetic, and adverse uniqueness/order workloads.
"""

from __future__ import annotations

import json
import os
import re
import subprocess
import tempfile
from pathlib import Path
from typing import Any

DATA = "/tmp/perf-swarm-5-data"
BIN_REL = "/tmp/ir-ctor-rel"
BIN_ALLOC = "/tmp/ir-ctor-alloc"
BIN_CG = "/tmp/ir-ctor-cg"

ARMS = [
    "L0_lex_noop",
    "L1_lex_key_intern",
    "L2_s1_in_place",
    "L4_shipped_rowstates",
    "C1_slot_guard",
    "C2_freq_count",
    "C3_dedup_skel",
    "C4_direct_wide",
    "C5_cow_factored",
]

# (name, full_path, cg_path, col, wrap, cg_limit, full_runs)
WORKLOADS = [
    ("wd_c0_claims", f"{DATA}/bench-data/c0.parquet", f"{DATA}/cg_slices/c0_claims_20.ndjson", "claims", "claims", 20, 3),
    ("wd_s30_claims", f"{DATA}/bench-data/s30.parquet", f"{DATA}/cg_slices/s30_claims_30.ndjson", "claims", "claims", 30, 3),
    ("wd_pp_claims_30", f"{DATA}/synth/pp_claims_200.ndjson", f"{DATA}/synth/pp_claims_200.ndjson", "claims", "claims", 3, 3),
    ("wd_c0_sitelinks", f"{DATA}/bench-data/c0.parquet", f"{DATA}/cg_slices/c0_sitelinks_200.ndjson", "sitelinks", "sitelinks", 200, 3),
    ("wd_c0_labels", f"{DATA}/bench-data/c0.parquet", f"{DATA}/cg_slices/c0_labels_200.ndjson", "labels", "labels", 200, 3),
    ("wd_c0_aliases", f"{DATA}/bench-data/c0.parquet", f"{DATA}/cg_slices/c0_aliases_200.ndjson", "aliases", "aliases", 200, 3),
    ("syn_wide", f"{DATA}/synth/cal_syn_wide_record.ndjson", f"{DATA}/synth/cal_syn_wide_record.ndjson", "row", "none", 200, 3),
    ("adv_unique_keys", f"{DATA}/synth/adv_unique_keys_per_row.ndjson", f"{DATA}/synth/adv_unique_keys_per_row.ndjson", "row", "none", 300, 3),
    ("adv_shuffled_order", f"{DATA}/synth/adv_shuffled_key_order.ndjson", f"{DATA}/synth/adv_shuffled_key_order.ndjson", "row", "none", 500, 3),
]


def run_json(cmd: list[str]) -> dict[str, Any]:
    out = subprocess.check_output(cmd, text=True)
    return json.loads(out.strip().splitlines()[-1])


def run_callgrind(arm: str, path: str, col: str, wrap: str, limit: int) -> tuple[int, int, int]:
    with tempfile.NamedTemporaryFile(prefix="cg_", suffix=".out", delete=False) as tf:
        cg_out = tf.name
    try:
        cmd = [
            "valgrind",
            "--tool=callgrind",
            "--cache-sim=yes",
            "--collect-atstart=no",
            "--toggle-collect=*ctor_window*",
            f"--callgrind-out-file={cg_out}",
            BIN_CG,
            arm,
            path,
            col,
            wrap,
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
        assert ir > 0, f"callgrind captured Ir=0 for {arm} (stripped binary?)"
        d1m = ev.get("D1mr", 0) + ev.get("D1mw", 0)
        dlm = ev.get("DLmr", 0) + ev.get("DLmw", 0)
        return ir, d1m, dlm
    finally:
        if os.path.exists(cg_out):
            os.unlink(cg_out)


def main() -> None:
    import sys

    arms = list(ARMS)
    out_prefix = "ctor_ladder"
    args = sys.argv[1:]
    i = 0
    while i < len(args):
        if args[i] == "--arms":
            i += 1
            arms = args[i].split(",")
        elif args[i] == "--out":
            i += 1
            out_prefix = args[i]
        else:
            raise SystemExit(f"unknown arg: {args[i]}")
        i += 1

    out_dir = Path("research/exact_ir/data")
    out_dir.mkdir(parents=True, exist_ok=True)

    results: list[dict[str, Any]] = []
    header = (
        f"{'workload':<19} {'arm':<24} {'cg_Ir':>12} {'dIr_L2%':>8} {'cg_D1m':>9} "
        f"{'allocs':>9} {'allocMB':>8} {'1T_ms':>8} {'4T_ms':>8} {'hashes':>9} {'slotH':>9} {'nodes':>8}"
    )
    print(header)
    print("-" * len(header))

    for wname, path, cg_path, col, wrap, cg_lim, runs in WORKLOADS:
        w_rows: list[dict[str, Any]] = []
        l2_ir = None
        l2_1t = None
        for arm in arms:
            ir, d1m, dlm = run_callgrind(arm, cg_path, col, wrap, cg_lim)
            r_alloc = run_json([BIN_ALLOC, arm, path, col, wrap, "--threads", "1", "--runs", "1"])
            r_cnt = run_json([BIN_REL, arm, path, col, wrap, "--threads", "1", "--runs", "1", "--count"])
            r_1t = run_json([BIN_REL, arm, path, col, wrap, "--threads", "1", "--runs", str(runs)])
            r_4t = run_json([BIN_REL, arm, path, col, wrap, "--threads", "4", "--runs", str(runs)])

            if arm == "L2_s1_in_place":
                l2_ir = ir
                l2_1t = r_1t["median_ms"]

            rec = {
                "workload": wname,
                "arm": arm,
                "cg_limit": cg_lim,
                "rows": r_1t["rows"],
                "bytes": r_1t["bytes"],
                "cg_Ir": ir,
                "cg_D1m": d1m,
                "cg_DLm": dlm,
                "allocs_1t": r_alloc["allocs"],
                "alloc_mb_1t": r_alloc["alloc_mb"],
                "peak_live_mb_1t": r_alloc.get("peak_live_mb", 0.0),
                "wall_1t_ms": r_1t["median_ms"],
                "wall_4t_ms": r_4t["median_ms"],
                "primitives": r_cnt["primitives"],
            }
            w_rows.append(rec)

        assert l2_ir and l2_1t is not None
        for rec in w_rows:
            d_ir = (rec["cg_Ir"] - l2_ir) * 100.0 / l2_ir if l2_ir else 0.0
            d_1t = (rec["wall_1t_ms"] - l2_1t) * 100.0 / l2_1t if l2_1t else 0.0
            rec["delta_Ir_vs_L2_pct"] = round(d_ir, 2)
            rec["delta_1t_vs_L2_pct"] = round(d_1t, 2)
            pr = rec["primitives"]
            print(
                f"{rec['workload']:<19} {rec['arm']:<24} {rec['cg_Ir']:>12,} {d_ir:>+7.1f}% "
                f"{rec['cg_D1m']:>9,} {rec['allocs_1t']:>9,} {rec['alloc_mb_1t']:>8.2f} "
                f"{rec['wall_1t_ms']:>8.2f} {rec['wall_4t_ms']:>8.2f} "
                f"{pr['key_hashes']:>9,} {pr['local_slot_hits']:>9,} {pr['nodes_allocated']:>8,}",
                flush=True,
            )
            results.append(rec)

    (out_dir / f"{out_prefix}.json").write_text(json.dumps(results, indent=2) + "\n", encoding="utf-8")
    tsv_lines = [
        "\t".join([
            "workload", "arm", "cg_limit", "rows", "cg_Ir", "delta_Ir_vs_L2_pct",
            "cg_D1m", "cg_DLm", "allocs_1t", "alloc_mb_1t", "peak_live_mb_1t", "wall_1t_ms", "wall_4t_ms",
            "delta_1t_vs_L2_pct", "total_keys", "key_hashes", "flat_key_probes",
            "wide_table_probes", "local_slot_hits", "template_obj_hits", "template_bailouts",
            "proto_share_hits", "cow_clones", "skel_dedup_skips", "nodes_allocated", "objs_allocated",
        ])
    ]
    for r in results:
        pr = r["primitives"]
        tsv_lines.append("\t".join(str(x) for x in [
            r["workload"], r["arm"], r["cg_limit"], r["rows"], r["cg_Ir"], r["delta_Ir_vs_L2_pct"],
            r["cg_D1m"], r["cg_DLm"], r["allocs_1t"], r["alloc_mb_1t"], r["peak_live_mb_1t"], r["wall_1t_ms"], r["wall_4t_ms"],
            r["delta_1t_vs_L2_pct"], pr["total_keys"], pr["key_hashes"], pr["flat_key_probes"],
            pr["wide_table_probes"], pr["local_slot_hits"], pr["template_obj_hits"], pr["template_bailouts"],
            pr["proto_share_hits"], pr["cow_clones"], pr["skel_dedup_skips"], pr["nodes_allocated"], pr["objs_allocated"],
        ]))
    (out_dir / f"{out_prefix}.tsv").write_text("\n".join(tsv_lines) + "\n", encoding="utf-8")
    print(f"\nSaved {len(results)} constructor measurements to {out_dir}/{out_prefix}.{{json,tsv}}")


if __name__ == "__main__":
    main()
