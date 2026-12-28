#!/usr/bin/env python3
"""Final L1-only regression closure verification & strict per-cell guard audit
against frozen PR #336 (9a0a8cb) and baseline_master (43621a2), PLUS a separate
check of PR #336 current head (43610e9 / 5a2aacb) on all affected churn cells.

Implements locked protocol from PR336-L1-CLOSURE-FREEZE.md:
  - Generates the 7 locked brand-new blind synthetic corpora into /tmp/perf-swarm-5-data/new_blind/
  - Runs interleaved multi-round measurements (alternating arm order each round) measuring
    return_wall_ms, full_wall_ms (including deferred drop drain), drop_work_ms,
    drop_drain_ms, total_allocs, total_alloc_mb, peak_live_mb, and peak_rss_mb.
  - Verifies 100% byte-exact JSON Schema (--no-avro), Avro, and Arrow hash parity on EVERY corpus.
  - Runs deterministic 1T Callgrind (Ir, D1m, DLm, Bm) on 6 diagnostic + 7 new blind slices (13 total).
  - Audits EVERY frozen guard G1..G5 and EVERY individual new-blind cell (no regressions hidden by averages).
  - Separately benchmarks current PR #336 head (43610e9) on all affected churn cells.
"""

from __future__ import annotations

import json
import math
import os
import random
import subprocess
import tempfile
from collections import defaultdict
from pathlib import Path
from typing import Any

DATA = "/tmp/perf-swarm-5-data"
NEW_BLIND = Path(f"{DATA}/new_blind")
BIN_CG = "/tmp/ir-e2e-cg"
BIN_ALLOC = "/tmp/ir-e2e-alloc"

ARMS = ["baseline_master", "pr336_summary", "DirectSlot_L1_only"]
CHURN_HEAD_ARMS = ["baseline_master", "pr336_summary", "pr336_head_43610e9", "DirectSlot_L1_only"]


def generate_new_blind_corpora() -> dict[str, str]:
    NEW_BLIND.mkdir(parents=True, exist_ok=True)
    paths: dict[str, str] = {}

    # 10. nb_wide_sparse_50: 4,000 rows, 50 ascending optional keys with 30% presence + gaps
    p = NEW_BLIND / "nb_wide_sparse_50.ndjson"
    if not p.exists():
        rng = random.Random(2026122701)
        lines = []
        for r in range(4000):
            parts = [f'"id":{r}']
            for k in range(50):
                if rng.random() < 0.30:
                    v = rng.choice([str(k), f"{k}.5", '"val"', "null", "true"])
                    parts.append(f'"opt_{k:02d}":{v}')
            lines.append("{" + ",".join(parts) + "}")
        p.write_text("\n".join(lines) + "\n", encoding="utf-8")
    paths["nb_wide_sparse_50"] = str(p)

    # 11. nb_wide_shuffled_40: 4,000 rows, 40 uniformly shuffled keys per row
    p = NEW_BLIND / "nb_wide_shuffled_40.ndjson"
    if not p.exists():
        rng = random.Random(2026122702)
        keys = [f"fld_{k:02d}" for k in range(40)]
        lines = []
        for r in range(4000):
            perm = keys[:]
            rng.shuffle(perm)
            parts = [f'"{k}":{r + i if i % 2 == 0 else chr(34) + "s" + chr(34)}' for i, k in enumerate(perm)]
            lines.append("{" + ",".join(parts) + "}")
        p.write_text("\n".join(lines) + "\n", encoding="utf-8")
    paths["nb_wide_shuffled_40"] = str(p)

    # 12. nb_nested_empties_mix: 8,000 rows, nested arrays of {}/[]/2-field records, cross-row {} vs []
    p = NEW_BLIND / "nb_nested_empties_mix.ndjson"
    if not p.exists():
        lines = []
        for r in range(8000):
            q = "{}" if (r % 2 == 0) else "[]"
            items = ",".join(f'{{"q":{q},"n":{i},"e":{{}}}}' for i in range(12))
            lines.append(f'{{"l":[{items}],"meta":{{}}}}')
        p.write_text("\n".join(lines) + "\n", encoding="utf-8")
    paths["nb_nested_empties_mix"] = str(p)

    # 13. nb_giant_churn_strings: 12 rows x ~1.2 MB all-string 30-field unique-key churn (ZERO numbers/arrays!)
    p = NEW_BLIND / "nb_giant_churn_strings.ndjson"
    if not p.exists():
        lines = []
        rec_body = ",".join(f'"s{f}":"payload_value_{f:02d}"' for f in range(30))
        for r in range(12):
            entries = ",".join(f'"u_{r}_{k}":{{{rec_body}}}' for k in range(1600))
            lines.append('{"m":{' + entries + "}}")
        p.write_text("\n".join(lines) + "\n", encoding="utf-8")
    paths["nb_giant_churn_strings"] = str(p)

    # 14. nb_giant_churn_mixed_late: 20 clean rows + 8 x 1 MB giant numeric/mixed unique-key churn rows
    p = NEW_BLIND / "nb_giant_churn_mixed_late.ndjson"
    if not p.exists():
        lines = []
        for r in range(20):
            lines.append(f'{{"m":{{"stable_a":{{"f0":{r},"f1":"ok"}},"stable_b":{{"f0":{r + 1},"f1":"ok"}}}}}}')
        for r in range(8):
            entries = []
            for k in range(2500):
                body = ",".join(f'"f{f}":{f + k}' for f in range(30))
                entries.append(f'"late_{r}_{k}":{{{body}}}')
            lines.append('{"m":{' + ",".join(entries) + "}}")
        p.write_text("\n".join(lines) + "\n", encoding="utf-8")
    paths["nb_giant_churn_mixed_late"] = str(p)

    # 15. nb_wide_req_80_drift: 3,000 rows, 80 keys (req_wide > 64), 10 required + 70 drifting optional
    p = NEW_BLIND / "nb_wide_req_80_drift.ndjson"
    if not p.exists():
        rng = random.Random(2026122705)
        req_keys = [0, 1, 2, 3, 4, 68, 69, 70, 71, 72]
        lines = []
        for r in range(3000):
            keys = list(req_keys)
            for k in range(80):
                if k not in req_keys and rng.random() < 0.45:
                    keys.append(k)
            if r % 5 == 0:
                rng.shuffle(keys)
            else:
                keys.sort()
            parts = [f'"k{k:02d}":{r if k % 3 == 0 else chr(34) + "x" + chr(34)}' for k in keys]
            lines.append("{" + ",".join(parts) + "}")
        p.write_text("\n".join(lines) + "\n", encoding="utf-8")
    paths["nb_wide_req_80_drift"] = str(p)

    # 16. nb_deep_escape_unions: 4,000 rows, depth-5 escaped Unicode keys, num promo, null/absent & unions
    p = NEW_BLIND / "nb_deep_escape_unions.ndjson"
    if not p.exists():
        lines = []
        for r in range(4000):
            num = "9223372036854775808" if r % 11 == 0 else (f"{r}.25" if r % 3 == 0 else str(r))
            val = "null" if r % 7 == 0 else (f'[{num}, "s"]' if r % 13 == 0 else f'{{"\\u0061":{num},"b":"v"}}')
            esc_k = r'"\u006b_esc"' if r % 4 == 0 else '"k_esc"'
            lines.append(
                f'{{{esc_k}:{{"l1":{{"l2":{{"l3":{{"leaf":{val},"flag":{"true" if r%2==0 else "false"}}}}}}}}},"id":{r}}}'
            )
        p.write_text("\n".join(lines) + "\n", encoding="utf-8")
    paths["nb_deep_escape_unions"] = str(p)

    return paths


def run_json(cmd: list[str]) -> dict[str, Any]:
    out = subprocess.check_output(cmd, text=True)
    return json.loads(out.strip().splitlines()[-1])


def percentile(xs: list[float], p: float) -> float:
    s = sorted(xs)
    pos = p * (len(s) - 1)
    lo, hi = math.floor(pos), math.ceil(pos)
    return s[lo] * (1.0 - (pos - lo)) + s[hi] * (pos - lo)


def run_interleaved(
    suite: str,
    workloads: list[tuple[str, str, str, str, int, list[int]]],
    arms: list[str] = ARMS,
) -> list[dict[str, Any]]:
    rows_out: list[dict[str, Any]] = []
    print(f"\n=== {suite} ===")
    print(
        f"{'workload':<26} {'T':>2} {'arm':<19} | {'ret_ms':>7} {'full_ms':>7} {'drpW':>5} {'drpD':>5} "
        f"{'rows':>6} {'mrg':>5} {'toDag':>5} | {'allocMB':>7} {'liveMB':>6} {'rssMB':>6} {'fb':>2}"
    )
    print("-" * 136)

    for wname, path, col, mode, n_rounds, tlist in workloads:
        # 1. Exact JSON Schema (--no-avro) parity check at 4T across all arms
        json_ref = None
        for arm in arms:
            rj = run_json([BIN_CG, arm, path, col, mode, "--threads", "4", "--runs", "1", "--no-avro"])
            if arm == "baseline_master":
                json_ref = rj["schema_hash"]
            else:
                assert rj["schema_hash"] == json_ref, (
                    f"JSON SCHEMA PARITY FAIL on {wname} arm={arm}: {rj['schema_hash']} != {json_ref}"
                )

        for t in tlist:
            all_full: dict[str, list[float]] = {a: [] for a in arms}
            all_ret: dict[str, list[float]] = {a: [] for a in arms}
            all_pm: dict[str, list[dict[str, Any]]] = {a: [] for a in arms}
            rss_vals: dict[str, list[float]] = {a: [] for a in arms}
            meta: dict[str, dict[str, Any]] = {}
            alloc_info: dict[str, dict[str, Any]] = {}

            for arm in arms:
                ra = run_json([BIN_ALLOC, arm, path, col, mode, "--threads", str(t), "--runs", "1"])
                alloc_info[arm] = ra

            n_arms = len(arms)
            for rnd in range(n_rounds):
                rot = rnd % n_arms
                order = arms[rot:] + arms[:rot]
                for arm in order:
                    r = run_json([BIN_CG, arm, path, col, mode, "--threads", str(t), "--runs", "3"])
                    all_full[arm].extend(r["all_wall_ms"])
                    all_ret[arm].extend(r["all_return_ms"])
                    all_pm[arm].append(r["phase_medians"])
                    rss_vals[arm].append(r["peak_rss_mb"])
                    meta[arm] = r

            ref_pair = (meta["baseline_master"]["schema_hash"], meta["baseline_master"]["arrow_hash"])
            for arm in arms:
                pair = (meta[arm]["schema_hash"], meta[arm]["arrow_hash"])
                assert pair == ref_pair, f"AVRO/ARROW PARITY FAIL on {wname} T={t} arm={arm}: {pair} != {ref_pair}"

            for arm in arms:
                pms = all_pm[arm]
                ra = alloc_info[arm]
                m = meta[arm]
                med_full = round(percentile(all_full[arm], 0.5), 3)
                med_ret = round(percentile(all_ret[arm], 0.5), 3)
                p25 = round(percentile(all_full[arm], 0.25), 3)
                p75 = round(percentile(all_full[arm], 0.75), 3)
                med_rss = round(percentile(rss_vals[arm], 0.5), 2)
                pm_med = {
                    k: round(percentile([p[k] for p in pms], 0.5), 3)
                    for k in ("rows_ms", "merge_ms", "write_schema_ms", "rewrite_ms", "avro_ms", "drop_work_ms", "drop_drain_ms")
                }
                pm_med["fell_back"] = pms[-1]["fell_back"]
                pm_med["blocks"] = pms[-1]["blocks"]
                rec = {
                    "suite": suite,
                    "workload": wname,
                    "threads": t,
                    "arm": arm,
                    "samples": len(all_full[arm]),
                    "rows": m["rows"],
                    "bytes": m["bytes"],
                    "return_wall_ms": med_ret,
                    "full_wall_ms": med_full,
                    "p25_wall_ms": p25,
                    "p75_wall_ms": p75,
                    "peak_rss_mb": med_rss,
                    "total_allocs": ra["total_allocs"],
                    "total_alloc_mb": ra["total_alloc_mb"],
                    "peak_live_mb": ra["peak_live_mb"],
                    "phase_medians": pm_med,
                    "json_schema_hash": json_ref,
                    "avro_schema_hash": m["schema_hash"],
                    "arrow_hash": m["arrow_hash"],
                }
                rows_out.append(rec)
                fb = "Y" if pm_med["fell_back"] else "."
                print(
                    f"{wname:<26} {t:>2} {arm:<19} | {med_ret:>7.2f} {med_full:>7.2f} "
                    f"{pm_med['drop_work_ms']:>5.2f} {pm_med['drop_drain_ms']:>5.2f} "
                    f"{pm_med['rows_ms']:>6.2f} {pm_med['merge_ms']:>5.2f} {pm_med['write_schema_ms']:>5.2f} | "
                    f"{ra['total_alloc_mb']:>7.2f} {ra['peak_live_mb']:>6.1f} {med_rss:>6.1f} {fb:>2}",
                    flush=True,
                )
    return rows_out


def cg_run(arm: str, path: str, col: str, mode: str, lim: int | None) -> dict[str, int]:
    with tempfile.NamedTemporaryFile(prefix="cg_fin_", suffix=".out", delete=False) as tf:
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


def write_tsv(path: Path, rows: list[dict[str, Any]]) -> None:
    hdr = [
        "suite", "workload", "threads", "arm", "rows", "bytes",
        "return_ms", "full_ms", "p25_ms", "p75_ms", "drop_work_ms", "drop_drain_ms",
        "rows_ms", "merge_ms", "to_dag_ms", "fell_back",
        "allocs", "alloc_mb", "peak_live_mb", "rss_mb",
        "json_hash", "avro_hash", "arrow_hash",
    ]
    lines = ["\t".join(hdr)]
    for r in rows:
        pm = r["phase_medians"]
        lines.append("\t".join(str(x) for x in [
            r["suite"], r["workload"], r["threads"], r["arm"], r["rows"], r["bytes"],
            r["return_wall_ms"], r["full_wall_ms"], r["p25_wall_ms"], r["p75_wall_ms"],
            pm["drop_work_ms"], pm["drop_drain_ms"],
            pm["rows_ms"], pm["merge_ms"], pm["write_schema_ms"], int(pm["fell_back"]),
            r["total_allocs"], r["total_alloc_mb"], r["peak_live_mb"], r["peak_rss_mb"],
            r["json_schema_hash"], r["avro_schema_hash"], r["arrow_hash"],
        ]))
    path.write_text("\n".join(lines) + "\n", encoding="utf-8")


def audit_guards(
    closure_rows: list[dict[str, Any]],
    nb_rows: list[dict[str, Any]],
    cg_rows: list[dict[str, Any]],
) -> tuple[bool, list[str]]:
    failures: list[str] = []
    all_w = defaultdict(dict)
    for r in closure_rows + nb_rows:
        all_w[(r["workload"], r["threads"])][r["arm"]] = r
    cg_by = defaultdict(dict)
    for r in cg_rows:
        cg_by[r["slice"]][r["arm"]] = r

    # G1: Wide optional-key probes
    for s, w in [("pr336_mixed_500", "pr336_mixed"), ("adv_shuffled_500", "adv_shuffled_order")]:
        p, d = cg_by[s]["pr336_summary"], cg_by[s]["DirectSlot_L1_only"]
        if d["Ir"] > p["Ir"]:
            failures.append(f"G1 Ir FAIL {s}: DS {d['Ir']:,} > PR336 {p['Ir']:,}")
        if d["Bm"] > p["Bm"] * 1.02:
            failures.append(f"G1 Bm FAIL {s}: DS {d['Bm']:,} > 1.02*PR336 {p['Bm']:,}")
        for t in (1, 4):
            pw, dw = all_w[(w, t)]["pr336_summary"]["full_wall_ms"], all_w[(w, t)]["DirectSlot_L1_only"]["full_wall_ms"]
            if dw > pw * 1.05 + 0.2:
                failures.append(f"G1 wall FAIL {w} {t}T: DS {dw:.2f}ms > 1.05*PR336+0.2 ({pw:.2f}ms)")

    # G2: Empty-object overhead
    p, d = cg_by["php_empties_500"]["pr336_summary"], cg_by["php_empties_500"]["DirectSlot_L1_only"]
    if d["Ir"] > p["Ir"]:
        failures.append(f"G2 Ir FAIL php_empties_500: DS {d['Ir']:,} > PR336 {p['Ir']:,}")
    for t in (1, 4):
        pw, dw = all_w[("pr336_php_empties", t)]["pr336_summary"]["full_wall_ms"], all_w[("pr336_php_empties", t)]["DirectSlot_L1_only"]["full_wall_ms"]
        if dw > pw * 1.05 + 0.2:
            failures.append(f"G2 wall FAIL pr336_php_empties {t}T: DS {dw:.2f}ms > 1.05*PR336+0.2 ({pw:.2f}ms)")

    # G3: Intra-row giant-churn bailout
    p, d = cg_by["churn_giant_16"]["pr336_summary"], cg_by["churn_giant_16"]["DirectSlot_L1_only"]
    if d["Ir"] > p["Ir"] * 0.95:
        failures.append(f"G3 Ir FAIL churn_giant_16: DS {d['Ir']:,} > 0.95*PR336 {p['Ir']:,}")
    for t in (1, 4):
        pr, dr = all_w[("churn_giant", t)]["pr336_summary"], all_w[("churn_giant", t)]["DirectSlot_L1_only"]
        if dr["full_wall_ms"] > pr["full_wall_ms"]:
            failures.append(f"G3 wall FAIL churn_giant {t}T: DS {dr['full_wall_ms']:.2f}ms > PR336 {pr['full_wall_ms']:.2f}ms")
        if dr["total_alloc_mb"] > pr["total_alloc_mb"]:
            failures.append(f"G3 alloc FAIL churn_giant {t}T: DS {dr['total_alloc_mb']:.2f}MB > PR336 {pr['total_alloc_mb']:.2f}MB")

    # G4: 2T scaling
    for w in ("wd_r90_claims", "wd_c0_claims", "blind_r70_claims", "blind_s90_claims"):
        pr, dr = all_w[(w, 2)]["pr336_summary"], all_w[(w, 2)]["DirectSlot_L1_only"]
        if dr["full_wall_ms"] > pr["full_wall_ms"] * 1.05 + 0.3:
            failures.append(f"G4 2T FAIL {w}: DS {dr['full_wall_ms']:.2f}ms > 1.05*PR336+0.3 ({pr['full_wall_ms']:.2f}ms)")

    # G5: Full deferred-drop lifetime & peak memory across EVERY cell
    for (w, t), g in sorted(all_w.items()):
        pr, dr = g["pr336_summary"], g["DirectSlot_L1_only"]
        if dr["peak_live_mb"] > pr["peak_live_mb"] + 0.5:
            failures.append(f"G5 peak_live FAIL {w} {t}T: DS {dr['peak_live_mb']:.2f}MB > PR336+0.5 ({pr['peak_live_mb']:.2f}MB)")
        if dr["peak_rss_mb"] > pr["peak_rss_mb"] * 1.05 + 3.0:
            failures.append(f"G5 peak_rss FAIL {w} {t}T: DS {dr['peak_rss_mb']:.2f}MB > 1.05*PR336+3.0 ({pr['peak_rss_mb']:.2f}MB)")
        if pr["total_alloc_mb"] >= 0.5 and dr["total_alloc_mb"] > pr["total_alloc_mb"] + 0.2:
            failures.append(f"G5 alloc_mb FAIL {w} {t}T: DS {dr['total_alloc_mb']:.2f}MB > PR336+0.2 ({pr['total_alloc_mb']:.2f}MB)")

    # New-blind per-cell guards (NO regressions hidden by averages!)
    nb_ratios = []
    for (w, t), g in sorted(all_w.items()):
        if not w.startswith("nb_"):
            continue
        pr, dr = g["pr336_summary"], g["DirectSlot_L1_only"]
        is_churn = "churn" in w
        if is_churn and not dr["phase_medians"]["fell_back"]:
            failures.append(f"NB bail FAIL {w} {t}T: expected fell_back=True")
        if not is_churn and dr["phase_medians"]["fell_back"]:
            failures.append(f"NB false-bail FAIL {w} {t}T: unexpected fell_back=True")
        if dr["full_wall_ms"] > pr["full_wall_ms"] * 1.08 + 0.3:
            failures.append(f"NB cell wall FAIL {w} {t}T: DS {dr['full_wall_ms']:.2f}ms > 1.08*PR336+0.3 ({pr['full_wall_ms']:.2f}ms)")
        nb_ratios.append(dr["full_wall_ms"] / pr["full_wall_ms"])

    nb_gm = math.exp(sum(math.log(x) for x in nb_ratios) / len(nb_ratios))
    if nb_gm >= 1.0:
        failures.append(f"NB geomean FAIL: {nb_gm:.3f} >= 1.00")

    # Small-block churn 4T..32T must bail
    for t in (4, 8, 16, 32):
        if not all_w[("small_block_churn_500", t)]["DirectSlot_L1_only"]["phase_medians"]["fell_back"]:
            failures.append(f"Small-block churn {t}T FAIL: did not bail")

    # All new-blind Callgrind slices must satisfy DS Ir <= PR336 Ir
    for s, g in sorted(cg_by.items()):
        if s.startswith("nb_") and g["DirectSlot_L1_only"]["Ir"] > g["pr336_summary"]["Ir"]:
            failures.append(f"NB Callgrind Ir FAIL {s}: DS {g['DirectSlot_L1_only']['Ir']:,} > PR336 {g['pr336_summary']['Ir']:,}")

    return len(failures) == 0, failures


def main() -> None:
    out_dir = Path("research/exact_ir/data")
    out_dir.mkdir(parents=True, exist_ok=True)
    nb_paths = generate_new_blind_corpora()

    closure_workloads = [
        ("wd_r90_claims", f"{DATA}/bench-data/r90.parquet", "claims", "claims_infer", 3, [1, 2, 4, 8]),
        ("wd_c0_claims", f"{DATA}/bench-data/c0.parquet", "claims", "claims_infer", 2, [1, 2, 4, 8]),
        ("wd_s30_claims", f"{DATA}/bench-data/s30.parquet", "claims", "claims_infer", 3, [1, 4]),
        ("wd_pp_claims_30", f"{DATA}/synth/pp_claims_200.ndjson", "claims", "claims_infer", 2, [1, 4]),
        ("blind_r70_claims", f"{DATA}/bench-data/r70.parquet", "claims", "claims_infer", 3, [1, 2, 4]),
        ("blind_s90_claims", f"{DATA}/bench-data/s90.parquet", "claims", "claims_infer", 2, [1, 2, 4]),
        ("pr336_mixed", f"{DATA}/pr336_corpora/mixed.ndjson", "row", "default_ndjson", 3, [1, 4]),
        ("adv_shuffled_order", f"{DATA}/synth/adv_shuffled_key_order.ndjson", "row", "default_ndjson", 3, [1, 4]),
        ("pr336_php_empties", f"{DATA}/pr336_corpora/php_empties.ndjson", "row", "default_ndjson", 3, [1, 4]),
        ("churn_giant", f"{DATA}/pr336_corpora/churn_giant.ndjson", "row", "default_ndjson", 3, [1, 4]),
        ("churn_records", f"{DATA}/pr336_corpora/churn_records.ndjson", "row", "default_ndjson", 3, [1, 4]),
        ("churn_leaves", f"{DATA}/pr336_corpora/churn_leaves.ndjson", "row", "default_ndjson", 3, [1, 2, 4, 8]),
        ("text_few", f"{DATA}/pr336_corpora/text_few.ndjson", "row", "default_ndjson", 3, [1, 2, 4, 8]),
        ("late_churn", f"{DATA}/pr336_corpora/late_churn.ndjson", "row", "default_ndjson", 3, [1, 4]),
        ("small_block_churn_500", f"{DATA}/pr336_corpora/small_block_churn_500.ndjson", "row", "default_ndjson", 3, [1, 4, 8, 16, 32]),
    ]

    new_blind_workloads = [
        ("nb_r30_labels", f"{DATA}/bench-data/r30.parquet", "labels", "map_labels", 3, [1, 4]),
        ("nb_r30_sitelinks", f"{DATA}/bench-data/r30.parquet", "sitelinks", "sitelinks_unforced", 3, [1, 4]),
        ("nb_r50_labels", f"{DATA}/bench-data/r50.parquet", "labels", "map_labels", 3, [1, 4]),
        ("nb_r50_sitelinks", f"{DATA}/bench-data/r50.parquet", "sitelinks", "sitelinks_unforced", 3, [1, 4]),
        ("nb_r70_descriptions", f"{DATA}/bench-data/r70.parquet", "descriptions", "map_descriptions", 3, [1, 4]),
        ("nb_r70_sitelinks", f"{DATA}/bench-data/r70.parquet", "sitelinks", "sitelinks_unforced", 3, [1, 4]),
        ("nb_s30_labels", f"{DATA}/bench-data/s30.parquet", "labels", "map_labels", 3, [1, 4]),
        ("nb_s70_sitelinks", f"{DATA}/bench-data/s70.parquet", "sitelinks", "sitelinks_unforced", 3, [1, 4]),
        ("nb_s90_descriptions", f"{DATA}/bench-data/s90.parquet", "descriptions", "map_descriptions", 3, [1, 4]),
        ("nb_wide_sparse_50", nb_paths["nb_wide_sparse_50"], "row", "default_ndjson", 3, [1, 2, 4]),
        ("nb_wide_shuffled_40", nb_paths["nb_wide_shuffled_40"], "row", "default_ndjson", 3, [1, 2, 4]),
        ("nb_nested_empties_mix", nb_paths["nb_nested_empties_mix"], "row", "default_ndjson", 3, [1, 4]),
        ("nb_giant_churn_strings", nb_paths["nb_giant_churn_strings"], "row", "default_ndjson", 3, [1, 4]),
        ("nb_giant_churn_mixed_late", nb_paths["nb_giant_churn_mixed_late"], "row", "default_ndjson", 3, [1, 4]),
        ("nb_wide_req_80_drift", nb_paths["nb_wide_req_80_drift"], "row", "default_ndjson", 3, [1, 4]),
        ("nb_deep_escape_unions", nb_paths["nb_deep_escape_unions"], "row", "default_ndjson", 3, [1, 4]),
    ]

    # Separate check of current PR #336 head (43610e9 / 5a2aacb) on all affected churn cells
    pr336_head_churn_workloads = [
        ("small_block_churn_500", f"{DATA}/pr336_corpora/small_block_churn_500.ndjson", "row", "default_ndjson", 3, [1, 4, 8, 16, 32]),
        ("churn_giant", f"{DATA}/pr336_corpora/churn_giant.ndjson", "row", "default_ndjson", 3, [1, 4]),
        ("churn_records", f"{DATA}/pr336_corpora/churn_records.ndjson", "row", "default_ndjson", 3, [1, 4]),
        ("churn_leaves", f"{DATA}/pr336_corpora/churn_leaves.ndjson", "row", "default_ndjson", 3, [1, 4, 8]),
        ("text_few", f"{DATA}/pr336_corpora/text_few.ndjson", "row", "default_ndjson", 3, [1, 4, 8]),
        ("late_churn", f"{DATA}/pr336_corpora/late_churn.ndjson", "row", "default_ndjson", 3, [1, 4]),
        ("nb_giant_churn_strings", nb_paths["nb_giant_churn_strings"], "row", "default_ndjson", 3, [1, 4]),
        ("nb_giant_churn_mixed_late", nb_paths["nb_giant_churn_mixed_late"], "row", "default_ndjson", 3, [1, 4]),
    ]

    cg_slices: list[tuple[str, str, str, str, int | None]] = [
        ("pr336_mixed_500", f"{DATA}/pr336_corpora/mixed.ndjson", "row", "default_ndjson", 500),
        ("adv_shuffled_500", f"{DATA}/synth/adv_shuffled_key_order.ndjson", "row", "default_ndjson", 500),
        ("php_empties_500", f"{DATA}/pr336_corpora/php_empties.ndjson", "row", "default_ndjson", 500),
        ("churn_giant_16", f"{DATA}/pr336_corpora/churn_giant.ndjson", "row", "default_ndjson", None),
        ("wd_r90_claims_full", f"{DATA}/bench-data/r90.parquet", "claims", "claims_infer", None),
        ("wd_c0_claims_20", f"{DATA}/cg_slices/c0_claims_20.ndjson", "claims", "claims_infer", 20),
        ("nb_wide_sparse_50_500", nb_paths["nb_wide_sparse_50"], "row", "default_ndjson", 500),
        ("nb_wide_shuffled_40_500", nb_paths["nb_wide_shuffled_40"], "row", "default_ndjson", 500),
        ("nb_nested_empties_500", nb_paths["nb_nested_empties_mix"], "row", "default_ndjson", 500),
        ("nb_giant_churn_strings_12", nb_paths["nb_giant_churn_strings"], "row", "default_ndjson", None),
        ("nb_wide_req_80_500", nb_paths["nb_wide_req_80_drift"], "row", "default_ndjson", 500),
        ("nb_deep_escape_500", nb_paths["nb_deep_escape_unions"], "row", "default_ndjson", 500),
        ("nb_r70_sitelinks_full", f"{DATA}/bench-data/r70.parquet", "sitelinks", "sitelinks_unforced", None),
    ]

    closure_rows = run_interleaved("CLOSURE_PANEL", closure_workloads, ARMS)
    nb_rows = run_interleaved("NEW_BLIND_16", new_blind_workloads, ARMS)

    print("\n=== CALLGRIND 1T (6 DIAGNOSTIC + 7 NEW BLIND = 13 SLICES) ===")
    cg_rows = []
    for cname, path, col, mode, lim in cg_slices:
        res = {}
        for arm in ARMS:
            ev = cg_run(arm, path, col, mode, lim)
            res[arm] = ev
            cg_rows.append({"slice": cname, "arm": arm, **ev})
        b, p, d = res["baseline_master"], res["pr336_summary"], res["DirectSlot_L1_only"]
        print(
            f"{cname:<26} | B={b['Ir']:>12,} P={p['Ir']:>12,} D={d['Ir']:>12,} "
            f"| dIr(vsP)={(d['Ir']-p['Ir'])/p['Ir']*100:>+6.1f}% dD1m={(d['D1m']-p['D1m'])/max(p['D1m'],1)*100:>+6.1f}% "
            f"dBm={(d['Bm']-p['Bm'])/max(p['Bm'],1)*100:>+6.1f}%",
            flush=True,
        )

    pr336_head_rows = run_interleaved("PR336_HEAD_43610e9_CHURN_CHECK", pr336_head_churn_workloads, CHURN_HEAD_ARMS)

    passed, failures = audit_guards(closure_rows, nb_rows, cg_rows)

    (out_dir / "l1_closure_verify.json").write_text(
        json.dumps(
            {
                "closure_panel": closure_rows,
                "new_blind": nb_rows,
                "callgrind": cg_rows,
                "pr336_head_43610e9_churn": pr336_head_rows,
                "guards_passed": passed,
                "guard_failures": failures,
            },
            indent=2,
        ) + "\n",
        encoding="utf-8",
    )
    write_tsv(out_dir / "l1_closure_panel.tsv", closure_rows)
    write_tsv(out_dir / "l1_new_blind.tsv", nb_rows)
    write_tsv(out_dir / "l1_pr336_head_churn.tsv", pr336_head_rows)

    print("\n=== STRICT PER-CELL GUARD AUDIT (VS FROZEN 9a0a8cb) ===")
    if passed:
        print("ALL FROZEN GUARDS (G1..G5 + ALL 16 NEW BLIND CORPORA + ALL 13 CALLGRIND SLICES): PASS (0 failures!)")
    else:
        print(f"GUARD AUDIT FAILED ({len(failures)} failure(s)):")
        for f in failures:
            print("  FAIL:", f)


if __name__ == "__main__":
    main()
