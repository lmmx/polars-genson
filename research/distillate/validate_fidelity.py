#!/usr/bin/env python3
"""Stage 1: Trace fidelity and overhead validation against unmodified 7b97888 bin_release.

Validates on 4 diverse anchor workloads:
  1. c0_claims_pipe   (50 rows Lackey / 200 rows CG / 10k rows sched+overhead)
  2. c0_claims_infer  (50 rows Lackey / 200 rows CG / 10k rows sched+overhead)
  3. c0_sitelinks_inf (100 rows Lackey / 500 rows CG / 10k rows sched+overhead)
  4. syn_narrow_inf   (2000 rows Lackey / 10k rows CG / 100k rows sched+overhead)

Checks:
  - Output exactness (schema_hash / Arrow hashes match unmodified 7b97888)
  - Lackey dstl 1 instruction count vs unmodified 7b97888 Callgrind Ir
  - `projectors cache --machine cg` L1/LL misses on Lackey dstl 1 vs Callgrind D1/DL misses
  - `distill_driver` (no sched / with sched 1 / with alloc 1) overhead vs unmodified 7b97888 bin_release
"""

from __future__ import annotations

import json
import os
import re
import statistics
import subprocess
import sys
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]
DIST_DIR = REPO_ROOT / "research" / "distillate"
RESULTS_DIR = DIST_DIR / "results"
OUT_DSTL = Path("/tmp/genson-cfar-logs")

BIN_BASE = Path("/tmp/perf-swarm-5-target-base/release/examples/cost_bench")
BIN_DRV = Path("/tmp/genson-cfar-target-wt/release/examples/distill_driver")
BIN_DRV_ALLOC = Path("/tmp/genson-cfar-target-wt-alloc/release/examples/distill_driver")
BIN_DIST = Path("/tmp/genson-cfar-target-dist/release/distillate")
BIN_PROJ = Path("/tmp/genson-cfar-target-proj/release/projectors")

ANCHORS = [
    {
        "id": "c0_claims_pipe",
        "cmd": "pipe",
        "path": "/tmp/perf-swarm-5-data/bench-data/c0.parquet",
        "cg_path": "/tmp/genson-cfar-logs/c0_head3.parquet",
        "col": "claims",
        "mode": "claims_strict",
        "avsc": "/tmp/perf-swarm-5-data/schemas/claims.avsc",
        "lackey_limit": 3,
        "full_limit": 10000,
    },
    {
        "id": "c0_claims_infer",
        "cmd": "infer",
        "path": "/tmp/perf-swarm-5-data/bench-data/c0.parquet",
        "cg_path": "/tmp/genson-cfar-logs/c0_head3.parquet",
        "col": "claims",
        "mode": "claims_infer",
        "avsc": None,
        "lackey_limit": 3,
        "full_limit": 10000,
    },
    {
        "id": "c0_sitelinks_infer",
        "cmd": "infer",
        "path": "/tmp/perf-swarm-5-data/bench-data/c0.parquet",
        "cg_path": "/tmp/genson-cfar-logs/c0_head20.parquet",
        "col": "sitelinks",
        "mode": "sitelinks_forced",
        "avsc": None,
        "lackey_limit": 20,
        "full_limit": 10000,
    },
    {
        "id": "syn_narrow_infer",
        "cmd": "infer",
        "path": "/tmp/perf-swarm-5-data/synth/cal_syn_narrow_ndjson.ndjson",
        "cg_path": "/tmp/perf-swarm-5-data/synth/cal_syn_narrow_ndjson.ndjson",
        "col": "row",
        "mode": "default_ndjson",
        "avsc": None,
        "lackey_limit": 200,
        "full_limit": 100000,
    },
]


def run_json(cmd: list[str], env: dict[str, str]) -> dict:
    out = subprocess.check_output(cmd, env=env, text=True)
    for line in reversed(out.splitlines()):
        line = line.strip()
        if line.startswith("{") and line.endswith("}"):
            return json.loads(line)
    raise RuntimeError(f"No JSON line in {cmd}:\n{out}")


def parse_cg_totals(cg_file: Path) -> dict[str, int]:
    out = subprocess.check_output(["callgrind_annotate", "--inclusive=yes", "--threshold=99", str(cg_file)], text=True)
    cols = ["Ir"]
    for line in out.splitlines():
        if line.strip().startswith("Ir") and "Dr" in line:
            cols = line.strip().split()
            break
    for line in out.splitlines():
        if "PROGRAM TOTALS" in line:
            cleaned = re.sub(r"\([^)]*\)", "", line).replace("PROGRAM TOTALS", "")
            vals = [int(x.replace(",", "")) for x in cleaned.split() if re.fullmatch(r"[\d,]+", x)]
            return {c: vals[i] for i, c in enumerate(cols) if i < len(vals)}
    return {}


def parse_proj_cache_totals(txt: str) -> dict[str, int]:
    # Exact schema from research/projectors/src/cache.rs:694:
    # log stage line_acc L1 L2 L3 DRAM load_lines load_L1miss load_L2miss load_L3miss
    # loads stores load_rec_L1miss store_rec_L1miss load_rec_L2miss store_rec_L2miss
    totals = {"loads": 0, "stores": 0, "d1_miss": 0, "ll_miss": 0, "line_acc": 0, "line_l1_miss": 0, "line_l2_miss": 0}
    for line in txt.splitlines():
        parts = line.split("\t")
        if len(parts) >= 17 and parts[1] == "ALL":
            totals["line_acc"] += int(parts[2])
            totals["line_l1_miss"] += int(parts[4]) + int(parts[5]) + int(parts[6])
            totals["line_l2_miss"] += int(parts[5]) + int(parts[6])
            totals["loads"] += int(parts[11])
            totals["stores"] += int(parts[12])
            totals["d1_miss"] += int(parts[13]) + int(parts[14])
            totals["ll_miss"] += int(parts[15]) + int(parts[16])
    return totals


def drv_args(
    a: dict,
    limit: int,
    runs: int,
    sched: Path | None = None,
    alloc: Path | None = None,
    emit_marks: bool = False,
    do_hash: bool = False,
    path_override: str | None = None,
) -> list[str]:
    cmd = [a["cmd"], path_override or a["path"], a["col"], a["mode"]]
    if a["cmd"] == "pipe":
        cmd.append(a["avsc"])
    cmd += ["--limit", str(limit), "--runs", str(runs)]
    if sched:
        cmd += ["--sched", str(sched)]
    if alloc:
        cmd += ["--alloc", str(alloc)]
    if emit_marks:
        cmd.append("--emit-marks")
    if do_hash:
        cmd.append("--hash")
    return cmd


def base_args(a: dict, limit: int, runs: int, path_override: str | None = None) -> list[str]:
    cmd = [a["cmd"], path_override or a["path"], a["col"], a["mode"]]
    if a["cmd"] == "pipe":
        cmd.append(a["avsc"])
    cmd += ["--limit", str(limit), "--runs", str(runs)]
    return cmd


def med_warm(runs: list[dict], field: str) -> float:
    w = runs[1:] if len(runs) > 1 else runs
    return float(statistics.median(r[field] for r in w))


def main() -> None:
    OUT_DSTL.mkdir(parents=True, exist_ok=True)
    RESULTS_DIR.mkdir(parents=True, exist_ok=True)
    env1 = {**os.environ, "RAYON_NUM_THREADS": "1", "MIMALLOC_PURGE_DELAY": "-1"}
    env4 = {**os.environ, "RAYON_NUM_THREADS": "4", "MIMALLOC_PURGE_DELAY": "-1"}

    only = None
    reuse = "--reuse-traces" in sys.argv
    if "--only" in sys.argv:
        only = sys.argv[sys.argv.index("--only") + 1]

    marks = subprocess.check_output([str(BIN_DRV), "--print-marks"], text=True).strip()
    print(f"Stage marks: {marks[:90]}...", flush=True)

    json_path = RESULTS_DIR / "fidelity_validation.json"
    existing_by_id: dict[str, dict] = {}
    if json_path.exists():
        try:
            old = json.loads(json_path.read_text(encoding="utf-8"))
            for row in old.get("anchors", []):
                existing_by_id[row["id"]] = row
        except Exception:
            pass

    for a in ANCHORS:
        aid = a["id"]
        if only and aid != only:
            continue
        print(f"\n=== Anchor: {aid} ===", flush=True)
        lim = a["lackey_limit"]
        cg_path = a.get("cg_path", a["path"])

        # 1. Unmodified 7b97888 Callgrind on exact same small slice
        cg_file = OUT_DSTL / f"cg.{aid}.out"
        if not (reuse and cg_file.exists() and cg_file.stat().st_size > 1000):
            subprocess.check_call(
                [
                    "valgrind", "--tool=callgrind", "--cache-sim=yes", "--branch-sim=yes",
                    "--D1=32768,8,64", "--LL=262144,4,64",
                    "--collect-atstart=no", "--toggle-collect=*on_the_pool*",
                    f"--callgrind-out-file={cg_file}",
                    str(BIN_BASE), *base_args(a, lim, 1, path_override=cg_path),
                ],
                env=env1, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
            )
        cg = parse_cg_totals(cg_file)

        # 2. Streaming Valgrind Lackey -> dstl 1 on distill_driver (same exact slice, live PIE marks!)
        dstl_path = OUT_DSTL / f"lackey.{aid}.dstl"
        if reuse and dstl_path.exists() and dstl_path.stat().st_size > 1000:
            # Parse metadata from existing dstl 1 header
            meta = {}
            with open(dstl_path, "rb") as f:
                for raw in f:
                    ln = raw.decode("utf-8", errors="replace").strip()
                    if ln == "end":
                        break
                    if ln.startswith("meta "):
                        k, _, v = ln[5:].partition(" ")
                        meta[k] = v
            conv = {
                "out": str(dstl_path),
                "live_marks": meta.get("live_marks", "false") == "true",
                "total_insns": int(meta.get("total_instructions", "0")),
                "stage_insns": meta.get("instructions", ""),
            }
        else:
            p_val = subprocess.Popen(
                [
                    "valgrind", "--tool=lackey", "--trace-mem=yes", "--basic-counts=yes",
                    str(BIN_DRV), *drv_args(a, lim, 1, emit_marks=True, path_override=cg_path),
                ],
                env=env1, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True,
            )
            p_conv = subprocess.Popen(
                [
                    str(BIN_DIST), "lackey-stdin",
                    "--marks", marks,
                    "--out", str(dstl_path),
                    "--meta", f"anchor={aid} commit=7b97888 limit={lim}",
                ],
                stdin=p_val.stderr, stdout=subprocess.PIPE, text=True,
            )
            p_val.stderr.close()
            conv_out = p_conv.communicate()[0]
            p_val.wait()
            assert p_val.returncode == 0 and p_conv.returncode == 0, f"Lackey pipeline failed for {aid}"
            conv = json.loads(conv_out.strip().splitlines()[-1])

        # 3. Project Lackey dstl 1 through `projectors cache --machine cg --virtual`
        cache_txt = subprocess.check_output(
            [str(BIN_PROJ), "cache", "--machine", "cg", "--virtual", str(dstl_path)],
            text=True,
        )
        pc = parse_proj_cache_totals(cache_txt)

        # 4. Exact output hash check (isolated --hash --runs 1 so timing/Lackey stay clean)
        r_base1 = run_json([str(BIN_BASE), *base_args(a, a["full_limit"], 5)], env1)
        h_drv1 = run_json([str(BIN_DRV), *drv_args(a, a["full_limit"], 1, do_hash=True)], env1)
        h_drv4 = run_json([str(BIN_DRV), *drv_args(a, a["full_limit"], 1, do_hash=True)], env4)
        h_sch4 = run_json([str(BIN_DRV), *drv_args(a, a["full_limit"], 1, sched=OUT_DSTL / f"{aid}.h.sched", do_hash=True)], env4)
        if BIN_DRV_ALLOC.exists():
            h_all4 = run_json([str(BIN_DRV_ALLOC), *drv_args(a, a["full_limit"], 1, alloc=OUT_DSTL / f"{aid}.h.alloc", do_hash=True)], env4)
        else:
            h_all4 = None

        if a["cmd"] == "infer":
            exact = (
                r_base1["schema_hash"] == h_drv1["schema_hash"] == h_drv4["schema_hash"] == h_sch4["schema_hash"]
                and (h_all4 is None or h_all4["schema_hash"] == r_base1["schema_hash"])
            )
            hash_note = f"schema={r_base1['schema_hash']}"
        else:
            # For pipe, 1T has 4 Rayon chunks while 4T has 16 chunks, so chunk-wise arrow_hash
            # is compared across identical 4T chunkings (bare == sched == alloc), plus rows & bytes
            # match unmodified cost_bench at 1T.
            exact = (
                r_base1["rows"] == h_drv1["rows"] == h_drv4["rows"]
                and r_base1["bytes"] == h_drv1["bytes"] == h_drv4["bytes"]
                and h_drv4["arrow_hash"] == h_sch4["arrow_hash"]
                and (h_all4 is None or h_all4["arrow_hash"] == h_drv4["arrow_hash"])
            )
            hash_note = f"arrow_4t={h_drv4['arrow_hash']} arrow_1t={h_drv1['arrow_hash']}"

        # 5. Recorder overhead at 4T (unmodified 7b97888 vs drv bare vs drv+sched 1 vs drv+alloc 1, NO --hash)
        sched_path = OUT_DSTL / f"{aid}.4t.sched"
        alloc_path = OUT_DSTL / f"{aid}.4t.alloc"
        b4 = run_json([str(BIN_BASE), *base_args(a, a["full_limit"], 6)], env4)
        d4 = run_json([str(BIN_DRV), *drv_args(a, a["full_limit"], 6)], env4)
        s4 = run_json([str(BIN_DRV), *drv_args(a, a["full_limit"], 6, sched=sched_path)], env4)
        if BIN_DRV_ALLOC.exists():
            al4 = run_json([str(BIN_DRV_ALLOC), *drv_args(a, a["full_limit"], 4, alloc=alloc_path)], env4)
            al4_ms = med_warm(al4["runs"], "wall") * 1000.0
        else:
            al4_ms = 0.0

        b4_ms = med_warm(b4["runs"], "wall") * 1000.0
        d4_ms = med_warm(d4["runs"], "wall") * 1000.0
        s4_ms = med_warm(s4["runs"], "wall") * 1000.0
        sched_oh_vs_base = (s4_ms - b4_ms) / max(b4_ms, 1e-6) * 100.0
        sched_oh_vs_drv = (s4_ms - d4_ms) / max(d4_ms, 1e-6) * 100.0
        alloc_oh = (al4_ms - b4_ms) / max(b4_ms, 1e-6) * 100.0 if al4_ms > 0 else 0.0

        cg_ir = cg.get("Ir", 0)
        lak_i = conv["total_insns"]
        live_m = conv.get("live_marks", False)
        assert cg_ir > 0, f"Callgrind Ir == 0 for {aid}: {cg}"
        assert lak_i > 0, f"Lackey total_insns == 0 for {aid}: {conv}"
        i_err = (lak_i - cg_ir) / cg_ir * 100.0
        cg_d1m = cg.get("D1mr", 0) + cg.get("D1mw", 0)
        cg_dlm = cg.get("DLmr", 0) + cg.get("DLmw", 0)

        # Save parallel-alloc projection preview on 4T sched+alloc
        pa_out = subprocess.check_output(
            [str(BIN_PROJ), "parallel-alloc", "--sched", str(sched_path)]
            + (["--alloc", str(alloc_path)] if alloc_path.exists() else []),
            text=True,
        )
        (RESULTS_DIR / f"parallel_alloc.{aid}.4t.txt").write_text(pa_out, encoding="utf-8")

        print(f"  exact={exact} ({hash_note}) live_marks={live_m} cg_Ir={cg_ir:,d} lackey_I={lak_i:,d} (err={i_err:+.2f}%)", flush=True)
        print(f"  cg_D1m={cg_d1m:,d} proj_D1m={pc['d1_miss']:,d} (line={pc['line_l1_miss']:,d}) | cg_DLm={cg_dlm:,d} proj_DLm={pc['ll_miss']:,d} (line={pc['line_l2_miss']:,d})", flush=True)
        print(f"  4T wall: base={b4_ms:.2f}ms drv={d4_ms:.2f}ms sched={s4_ms:.2f}ms (vs_drv={sched_oh_vs_drv:+.2f}%, vs_base={sched_oh_vs_base:+.2f}%) alloc={al4_ms:.2f}ms ({alloc_oh:+.1f}%)", flush=True)

        existing_by_id[aid] = {
            "id": aid,
            "lackey_limit": lim,
            "full_limit": a["full_limit"],
            "exact_hash": exact,
            "hash_note": hash_note,
            "live_marks": live_m,
            "cg": cg,
            "lackey": conv,
            "i_err_pct": round(i_err, 3),
            "proj_cg_cache": pc,
            "wall_4t_ms": {
                "base": round(b4_ms, 3),
                "drv": round(d4_ms, 3),
                "sched": round(s4_ms, 3),
                "sched_oh_vs_drv_pct": round(sched_oh_vs_drv, 2),
                "sched_oh_vs_base_pct": round(sched_oh_vs_base, 2),
                "alloc": round(al4_ms, 3),
                "alloc_oh_vs_base_pct": round(alloc_oh, 2),
            },
        }

    ordered = [existing_by_id[a["id"]] for a in ANCHORS if a["id"] in existing_by_id]
    rows_tsv = ["anchor\texact_hash\tlive_marks\tcg_Ir\tlackey_I\tI_err_pct\tcg_D1m\tproj_D1m\tcg_DLm\tproj_DLm\tbase_4t_ms\tdrv_4t_ms\tsched_4t_ms\tsched_oh_vs_drv_pct\tsched_oh_vs_base_pct\talloc_4t_ms\talloc_oh_pct"]
    for row in ordered:
        cg = row["cg"]
        pc = row["proj_cg_cache"]
        w = row["wall_4t_ms"]
        cg_d1m = cg.get("D1mr", 0) + cg.get("D1mw", 0)
        cg_dlm = cg.get("DLmr", 0) + cg.get("DLmw", 0)
        rows_tsv.append(
            f"{row['id']}\t{row['exact_hash']}\t{row['live_marks']}\t{cg.get('Ir',0)}\t{row['lackey']['total_insns']}\t{row['i_err_pct']:.2f}\t"
            f"{cg_d1m}\t{pc['d1_miss']}\t{cg_dlm}\t{pc['ll_miss']}\t"
            f"{w['base']:.3f}\t{w['drv']:.3f}\t{w['sched']:.3f}\t{w['sched_oh_vs_drv_pct']:.2f}\t{w['sched_oh_vs_base_pct']:.2f}\t{w['alloc']:.3f}\t{w['alloc_oh_vs_base_pct']:.2f}"
        )

    summary = {"marks_spec": marks, "anchors": ordered}
    (RESULTS_DIR / "fidelity_validation.tsv").write_text("\n".join(rows_tsv) + "\n", encoding="utf-8")
    json_path.write_text(json.dumps(summary, indent=2) + "\n", encoding="utf-8")
    print(f"\nWrote {RESULTS_DIR / 'fidelity_validation.tsv'} ({len(ordered)}/{len(ANCHORS)} anchors)", flush=True)


if __name__ == "__main__":
    main()
