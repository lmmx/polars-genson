#!/usr/bin/env python3
"""Gate 1: Revalidate distillate trace fidelity for v2.2 updated `distill_driver`
(preserving v2.1.0-cfar's `research/distillate/results/fidelity_validation.*` untouched).

Validates:
- All 4 original anchors (`c0_claims_pipe`, `c0_claims_infer`, `c0_sitelinks_infer`, `syn_narrow_infer`)
  against unmodified `7b97888` `cost_bench`
- New `cold_pipe` anchor (`c0_labels_cold_pipe`)
- Exact output hashes, live PIE marks, Lackey vs Callgrind `I` error <= 0.5%,
  `projectors cache --machine cg --virtual` D1m/DLm fidelity <= 2.5% on non-trivial anchors.
"""

from __future__ import annotations

import json
import os
import re
import subprocess
from pathlib import Path

import polars as pl

REPO_ROOT = Path(__file__).resolve().parents[2]
PROBES_DIR = REPO_ROOT / "research" / "v2_2" / "probes"
OUT_LOGS = Path("/tmp/genson-cfar-v2-2-logs/fidelity")

BIN_BASE = Path("/tmp/perf-swarm-5-target-base/release/examples/cost_bench")
BIN_DRV = Path("/tmp/genson-cfar-target-wt/release/examples/distill_driver")
BIN_DIST = Path("/tmp/genson-cfar-target-dist/release/distillate")
BIN_PROJ = Path("/tmp/genson-cfar-target-proj/release/projectors")


def run_json(cmd: list[str], env: dict[str, str]) -> dict:
    out = subprocess.check_output(cmd, env=env, text=True)
    for ln in reversed(out.splitlines()):
        ln = ln.strip()
        if ln.startswith("{") and ln.endswith("}"):
            return json.loads(ln)
    raise RuntimeError(f"No JSON line in {cmd}:\n{out}")


def parse_cg_totals(cg_file: Path) -> dict[str, int]:
    out = subprocess.check_output(["callgrind_annotate", "--inclusive=yes", "--threshold=99", str(cg_file)], text=True)
    cols = ["Ir"]
    for ln in out.splitlines():
        if ln.strip().startswith("Ir") and "Dr" in ln:
            cols = ln.strip().split()
            break
    for ln in out.splitlines():
        if "PROGRAM TOTALS" in ln:
            cleaned = re.sub(r"\([^)]*\)", "", ln).replace("PROGRAM TOTALS", "")
            vals = [int(x.replace(",", "")) for x in cleaned.split() if re.fullmatch(r"[\d,]+", x)]
            return {cols[i]: vals[i] for i in range(min(len(cols), len(vals)))}
    return {}


def parse_proj_cache_totals(txt: str) -> dict[str, int]:
    totals = {"loads": 0, "stores": 0, "d1_miss": 0, "ll_miss": 0}
    for ln in txt.splitlines():
        parts = ln.split("\t")
        if len(parts) >= 17 and parts[1] == "ALL":
            totals["loads"] += int(parts[11])
            totals["stores"] += int(parts[12])
            totals["d1_miss"] += int(parts[13]) + int(parts[14])
            totals["ll_miss"] += int(parts[15]) + int(parts[16])
    return totals


def parse_dstl_header(dstl_p: Path) -> dict | None:
    try:
        with dstl_p.open("rb") as f:
            hdr = f.read(1 << 16).decode("utf-8", errors="ignore")
        # Stop at binary section if present (dstl 1 header lines start with ascii keys)
        info: dict = {}
        for ln in hdr.splitlines():
            if ln.startswith("meta live_marks "):
                info["live_marks"] = ln.split("meta live_marks ", 1)[1].strip() == "true"
            elif ln.startswith("meta total_instructions "):
                info["total_insns"] = int(ln.split("meta total_instructions ", 1)[1].strip())
            elif ln.startswith("meta branch_sim "):
                info["branch_sim"] = json.loads(ln.split("meta branch_sim ", 1)[1].strip())
        if "total_insns" in info and "branch_sim" in info and "hsw_cond_miss" in info["branch_sim"]:
            return info
    except Exception:
        return None
    return None


def main() -> None:
    import sys
    PROBES_DIR.mkdir(parents=True, exist_ok=True)
    OUT_LOGS.mkdir(parents=True, exist_ok=True)
    env1 = {**os.environ, "RAYON_NUM_THREADS": "1", "MIMALLOC_PURGE_DELAY": "-1"}
    resume = "--resume" in sys.argv
    trust_cache = "--trust-cache" in sys.argv
    only_ids = None
    if "--only" in sys.argv:
        only_ids = set(sys.argv[sys.argv.index("--only") + 1].split(","))

    # Materialize small head slices for exact anchor comparison
    c0_p = Path("/tmp/perf-swarm-5-data/bench-data/c0.parquet")
    h3 = OUT_LOGS / "c0_head3.parquet"
    h20 = OUT_LOGS / "c0_head20.parquet"
    if not h3.exists():
        pl.read_parquet(c0_p).head(3).write_parquet(h3)
    if not h20.exists():
        pl.read_parquet(c0_p).head(20).write_parquet(h20)

    anchors = [
        {"id": "c0_claims_pipe", "cmd": "pipe", "cg_path": str(h3), "col": "claims", "mode": "claims_strict", "avsc": "/tmp/perf-swarm-5-data/schemas/claims.avsc", "limit": 3, "has_base": True},
        {"id": "c0_claims_infer", "cmd": "infer", "cg_path": str(h3), "col": "claims", "mode": "claims_infer", "avsc": None, "limit": 3, "has_base": True},
        {"id": "c0_sitelinks_infer", "cmd": "infer", "cg_path": str(h20), "col": "sitelinks", "mode": "sitelinks_forced", "avsc": None, "limit": 20, "has_base": True},
        {"id": "syn_narrow_infer", "cmd": "infer", "cg_path": "/tmp/perf-swarm-5-data/synth/cal_syn_narrow_ndjson.ndjson", "col": "row", "mode": "default_ndjson", "avsc": None, "limit": 200, "has_base": True},
        {"id": "c0_labels_cold_pipe", "cmd": "cold_pipe", "cg_path": str(h20), "col": "labels", "mode": "map_labels", "avsc": None, "limit": 20, "has_base": False},
    ]

    marks = subprocess.check_output([str(BIN_DRV), "--print-marks"], text=True).strip()
    dist_mtime = BIN_DIST.stat().st_mtime
    rows = []
    for a in anchors:
        aid = a["id"]
        if only_ids is not None and aid not in only_ids:
            continue
        lim = a["limit"]
        args = [a["cmd"], a["cg_path"], a["col"], a["mode"]]
        if a["cmd"] == "pipe":
            args.append(a["avsc"])
        args += ["--limit", str(lim), "--runs", "1"]

        # Exactness check vs unmodified cost_bench when applicable
        exact_hash = True
        if a["has_base"]:
            jb = run_json([str(BIN_BASE), *args], env1)
            jd = run_json([str(BIN_DRV), *args], env1)
            if a["cmd"] == "infer":
                exact_hash = (jb["schema_hash"] == jd["schema_hash"]) and (jb["rows"] == jd["rows"]) and (jb["bytes"] == jd["bytes"])
            else:
                exact_hash = (jb["rows"] == jd["rows"]) and (jb["bytes"] == jd["bytes"])
        else:
            jd = run_json([str(BIN_DRV), *args, "--hash"], env1)
            exact_hash = (jd["rows"] == lim) and (jd["bytes"] > 0) and (jd["schema_hash"] != "0000000000000000")

        # Callgrind on unmodified cost_bench (or distill_driver for cold_pipe)
        cg_bin = BIN_BASE if a["has_base"] else BIN_DRV
        cg_file = OUT_LOGS / f"cg.{aid}.out"
        if not (resume and cg_file.exists() and cg_file.stat().st_size > 1000):
            subprocess.check_call(
                [
                    "valgrind", "--tool=callgrind", "--cache-sim=yes", "--branch-sim=yes",
                    "--D1=32768,8,64", "--LL=262144,4,64",
                    "--collect-atstart=no", "--toggle-collect=*on_the_pool*",
                    f"--callgrind-out-file={cg_file}",
                    str(cg_bin), *args,
                ],
                env=env1, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
            )
        cg = parse_cg_totals(cg_file)

        # Streaming Lackey -> dstl 1 on distill_driver (--vex-guest-chase=no avoids VEX superblock double-emission)
        dstl_p = OUT_LOGS / f"lackey.{aid}.dstl"
        can_reuse = resume and dstl_p.exists() and (trust_cache or dstl_p.stat().st_mtime >= dist_mtime)
        conv = parse_dstl_header(dstl_p) if can_reuse else None
        if conv is None:
            p_val = subprocess.Popen(
                [
                    "valgrind", "--vex-guest-chase=no", "--tool=lackey", "--trace-mem=yes", "--basic-counts=yes",
                    str(BIN_DRV), *args, "--emit-marks",
                ],
                env=env1, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True,
            )
            p_conv = subprocess.Popen(
                [
                    str(BIN_DIST), "lackey-stdin",
                    "--marks", marks, "--out", str(dstl_p),
                    "--binary", str(BIN_DRV),
                    "--meta", f"v22_fidelity anchor={aid} limit={lim}",
                ],
                stdin=p_val.stderr, stdout=subprocess.PIPE, text=True,
            )
            assert p_val.stderr is not None
            p_val.stderr.close()
            conv_out = p_conv.communicate()[0]
            p_val.wait()
            conv = json.loads(conv_out.strip().splitlines()[-1])

        # Project cache --machine cg --virtual
        cache_txt = subprocess.check_output(
            [str(BIN_PROJ), "cache", "--machine", "cg", "--virtual", str(dstl_p)],
            text=True,
        )
        pc = parse_proj_cache_totals(cache_txt)

        cg_ir = cg.get("Ir", 0)
        lk_i = conv["total_insns"]
        i_err = (lk_i - cg_ir) / max(cg_ir, 1) * 100.0
        cg_d1m = cg.get("D1mr", 0) + cg.get("D1mw", 0)
        cg_dlm = cg.get("DLmr", 0) + cg.get("DLmw", 0)
        d1_err = (pc["d1_miss"] - cg_d1m) / max(cg_d1m, 1) * 100.0
        dl_err = (pc["ll_miss"] - cg_dlm) / max(cg_dlm, 1) * 100.0
        bsim = conv.get("branch_sim", {})
        cg_bc = cg.get("Bc", 0)
        cg_bcm = cg.get("Bcm", 0)
        cg_bi = cg.get("Bi", 0)
        cg_bim = cg.get("Bim", 0)
        fused = bsim.get("fused_pairs", 0)
        insns_tot = bsim.get("insns_in_text", 0) + bsim.get("insns_ext", 0)

        row = {
            "id": aid,
            "exact_hash": exact_hash,
            "live_marks": bool(conv["live_marks"]),
            "branch_slide_ready": bool(bsim.get("slide_ready", False)),
            "cg_Ir": cg_ir,
            "lackey_I": lk_i,
            "I_err_pct": round(i_err, 3),
            "cg_D1m": cg_d1m,
            "proj_D1m": pc["d1_miss"],
            "D1m_err_pct": round(d1_err, 3),
            "cg_DLm": cg_dlm,
            "proj_DLm": pc["ll_miss"],
            "DLm_err_pct": round(dl_err, 3),
            "cg_Bc": cg_bc,
            "sim_cond_exec": bsim.get("cond_exec", 0),
            "cg_Bcm": cg_bcm,
            "sim_tage_cm": bsim.get("tage_cond_miss", 0),
            "sim_hsw_cm": bsim.get("hsw_cond_miss", 0),
            "sim_toy_cm": bsim.get("toy_cond_miss", 0),
            "cg_Bi": cg_bi,
            "sim_ind_exec": bsim.get("ind_exec", 0),
            "cg_Bim": cg_bim,
            "sim_ittage_im": bsim.get("ittage_ind_miss", 0),
            "sim_toy_im": bsim.get("toy_ind_miss", 0),
            "sim_total_taken": bsim.get("total_taken", 0),
            "sim_ext_taken": bsim.get("ext_taken", 0),
            "sim_call_exec": bsim.get("call_exec", 0),
            "sim_ret_exec": bsim.get("ret_exec", 0),
            "sim_rsb_rm": bsim.get("rsb_ret_miss", 0),
            "sim_fused_pairs": fused,
            "fused_frac": round(fused / max(lk_i, 1), 4),
            "insns_in_text_frac": round(
                bsim.get("insns_in_text", 0) / max(insns_tot, 1),
                4,
            ),
        }
        rows.append(row)
        print(
            f"[fidelity] {aid:20s}: hash={exact_hash} marks={row['live_marks']} "
            f"I_err={i_err:+.3f}% D1m_err={d1_err:+.2f}% DLm_err={dl_err:+.2f}% "
            f"Bc_cov={row['sim_cond_exec']/max(cg_bc,1):.3f} "
            f"HSW/CG={row['sim_hsw_cm']/max(cg_bcm,1):.3f} "
            f"TAGE/CG={row['sim_tage_cm']/max(cg_bcm,1):.3f} "
            f"ITT/CG={row['sim_ittage_im']/max(cg_bim,1):.3f} "
            f"fused={row['fused_frac']*100:.1f}%",
            flush=True,
        )

    gate_pass = all(
        r["exact_hash"] and r["live_marks"] and r["branch_slide_ready"] and abs(r["I_err_pct"]) <= 0.5
        for r in rows
    ) and all(
        abs(r["D1m_err_pct"]) <= 2.5 and abs(r["DLm_err_pct"]) <= 2.5
        for r in rows
        if r["cg_DLm"] >= 10_000
    )
    out = {"gate_1_pass": gate_pass, "anchors": rows}
    (PROBES_DIR / "fidelity_v2_2.json").write_text(json.dumps(out, indent=2) + "\n", encoding="utf-8")
    tsv = ["id\texact_hash\tlive_marks\tcg_Ir\tlackey_I\tI_err_pct\tcg_D1m\tproj_D1m\tD1m_err_pct\tcg_DLm\tproj_DLm\tDLm_err_pct"]
    for r in rows:
        tsv.append("\t".join(str(r[k]) for k in tsv[0].split("\t")))
    (PROBES_DIR / "fidelity_v2_2.tsv").write_text("\n".join(tsv) + "\n", encoding="utf-8")
    print(f"\n>>> Gate 1 Fidelity Revalidation PASS = {gate_pass}")


if __name__ == "__main__":
    main()
