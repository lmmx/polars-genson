#!/usr/bin/env python3
"""Run Perf Swarm 5 candidate measurement campaign (C1, C1+C2, C1+C2+C3, fallback, ABBA/RSS).

Uses separate binaries per arm without overwriting CP1 baseline binaries:
  /tmp/ps5-target-{c1,c2,c3}-{cg,alloc,rel}/release/examples/finalise_bench
  /tmp/ps5-target-base-rel/release/examples/finalise_bench

Produces:
  research/finalization_compile/data/candidate_provenance.json
  research/finalization_compile/data/candidate_ladder_cg.json
  research/finalization_compile/data/candidate_ladder_alloc.json
  research/finalization_compile/data/candidate_e2e_and_cold_pipe.json
  research/finalization_compile/data/candidate_abba_and_rss.json
  research/finalization_compile/data/candidate_fallback.json
"""

import argparse
import hashlib
import json
import os
import re
import statistics
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
DATA_DIR = ROOT / "research" / "finalization_compile" / "data"
CG_CACHE = Path("/tmp/ps5-cg-cache-cand")

ARMS = {
    "base": "finalise-bench",
    "c1": "finalise-bench compile-typed-dag",
    "c2": "finalise-bench compile-direct-avro",
    "c3": "finalise-bench compile-direct-arrow",
}

ALL_CORPORA = [
    "real_pp_claims_30",
    "syn_sc_claims",
    "real_x1818_l26_wiki",
    "real_x1818_l12_wiki",
    "real_claims_pq",
    "syn_sc_entities",
    "syn_wide_norewrite_2000",
    "real_x1818_l26_def",
    "syn_wide_collision_500",
    "real_x1818_l12_def",
    "syn_sc_labels",
    "syn_many_unions_100",
    "syn_many_unions_100_nowrap",
    "syn_deep_12_norewrite",
    "real_ddminv2",
    "real_prune_sensors",
    "syn_unify_hetero_200",
    "real_labels_pq_map",
    "real_labels_pq_forced",
    "syn_sc_events",
    "syn_sc_narrow",
    "syn_sc_usual",
]

E2E_CORPORA = [
    "syn_sc_entities",
    "syn_wide_collision_500",
    "syn_wide_norewrite_2000",
    "real_prune_sensors",
    "real_x1818_l12_def",
    "real_x1818_l12_wiki",
    "real_claims_pq",
    "syn_sc_claims",
    "syn_deep_12_norewrite",
    "syn_sc_labels",
    "syn_sc_narrow",
    "syn_sc_events",
    "syn_sc_usual",
    "real_labels_pq_map",
    "real_labels_pq_forced",
]

COLD_PIPE_CORPORA = [
    "real_claims_pq",
    "real_x1818_l12_wiki",
    "real_x1818_l12_def",
    "real_prune_sensors",
    "syn_wide_norewrite_2000",
    "syn_sc_claims",
    "syn_deep_12_norewrite",
    "syn_sc_labels",
    "syn_sc_narrow",
    "syn_sc_events",
    "real_labels_pq_map",
]

ABBA_CORPORA = [
    ("real_pp_claims_30", True),
    ("syn_sc_claims", True),
    ("real_x1818_l26_wiki", True),
    ("real_x1818_l26_def", True),
    ("syn_sc_entities", True),
    ("syn_wide_norewrite_2000", True),
    ("syn_wide_collision_500", True),
    ("syn_sc_narrow", True),
]

STAGE_PATTERNS = [
    ("stage_f0_traverse", r"stage_f0_traverse"),
    ("stage_f1_to_dag", r"stage_f1_to_dag"),
    ("stage_f2a_preprocess", r"stage_f2a_preprocess"),
    ("stage_f2b_rewrite", r"stage_f2b_rewrite"),
    ("stage_f3_materialise", r"stage_f3_materialise"),
    ("stage_f3_f4_reordered", r"stage_f3_f4_reordered"),
    ("stage_drop_dag", r"stage_drop_dag"),
    ("stage_f4_reorder", r"stage_f4_reorder"),
    ("stage_f7c_json_ser", r"stage_f7c_json_ser"),
    ("stage_f5a_avro_clone", r"stage_f5a_avro_clone"),
    ("stage_drop_json_val", r"stage_drop_json_val"),
    ("stage_f5b_empty_arr", r"stage_f5b_empty_arr"),
    ("stage_f5c_empty_obj", r"stage_f5c_empty_obj"),
    ("stage_f6_avrotize", r"stage_f6_avrotize"),
    ("stage_drop_avro_clone", r"stage_drop_avro_clone"),
    ("stage_f7a_arrow_fields", r"stage_f7a_arrow_fields"),
    ("stage_f7b_arrow_plan", r"stage_f7b_arrow_plan"),
    ("stage_c2_dag_to_avro_ir", r"stage_c2_dag_to_avro_ir|stage_c2_dag_to_artifact"),
    ("stage_c2_ir_to_value", r"stage_c2_ir_to_value"),
    ("stage_c2_ir_to_json", r"stage_c2_ir_to_json"),
    ("stage_c3_ir_to_arrow_fields", r"stage_c3_ir_to_arrow_fields"),
    ("stage_c3_ir_to_arrow_plan", r"stage_c3_ir_to_arrow_plan"),
    ("fallback_admit_and_try", r"run_fallback_schema_probe.*closure#0|fallback_admit_and_try"),
    ("fallback_shipped_after_bail", r"fallback_shipped_after_bail"),
    ("fallback_baseline_f3f6", r"fallback_baseline_f3f6"),
    ("cold_pipe_decode", r"stage_cold_pipe_decode"),
    ("cold_pipe_direct_decode", r"stage_cold_pipe_direct_arrow.*closure"),
]

IR_LINE_RE = re.compile(r"^\s*([0-9,]+)\s*\([^)]*\)\s*(.+)$")


def bin_path(arm: str, kind: str) -> Path:
    return Path(f"/tmp/ps5-target-{arm}-{kind}/release/examples/finalise_bench")


def sha256_file(p: Path) -> str:
    h = hashlib.sha256()
    with open(p, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def run_cmd(cmd, env=None):
    proc = subprocess.run(cmd, cwd=ROOT, env=env, text=True, capture_output=True)
    if proc.returncode != 0:
        sys.stderr.write(f"FAILED: {' '.join(map(str, cmd))}\nSTDOUT:\n{proc.stdout}\nSTDERR:\n{proc.stderr}\n")
        proc.check_returncode()
    return proc.stdout


def build_binaries(arms, kinds):
    prov = {}
    for arm in arms:
        feats = ARMS[arm]
        for kind in kinds:
            if arm == "base" and kind in ("cg", "alloc"):
                # Keep CP1 baseline cg/alloc binaries untouched!
                p = Path(f"/tmp/ps5-target-{kind}/release/examples/finalise_bench")
                prov[f"{arm}_{kind}"] = {"path": str(p), "sha256": sha256_file(p), "features": feats}
                continue
            target = f"/tmp/ps5-target-{arm}-{kind}"
            env = os.environ.copy()
            env["CARGO_TARGET_DIR"] = target
            full_feats = feats + (" alloc-stats" if kind == "alloc" else "")
            if kind == "cg":
                env["CARGO_PROFILE_RELEASE_DEBUG"] = "true"
                env["CARGO_PROFILE_RELEASE_STRIP"] = "none"
            print(f"[build] {arm}/{kind}: features='{full_feats}' -> {target}", flush=True)
            run_cmd(
                ["cargo", "build", "--release", "-p", "genson-core", "--example", "finalise_bench", "--features", full_feats],
                env=env,
            )
            p = bin_path(arm, kind)
            prov[f"{arm}_{kind}"] = {"path": str(p), "sha256": sha256_file(p), "features": full_feats}
    return prov


def parse_cg_file(out_path: Path):
    txt = run_cmd(["callgrind_annotate", "--inclusive=yes", str(out_path)])
    total_ir = None
    m_tot = re.search(r"^\s*([0-9,]+)\s*\(100\.0%\)\s+PROGRAM TOTALS", txt, re.M)
    if m_tot:
        total_ir = int(m_tot.group(1).replace(",", ""))
    stages = {}
    for line in txt.splitlines():
        m = IR_LINE_RE.match(line)
        if not m:
            continue
        ir = int(m.group(1).replace(",", ""))
        sym = m.group(2)
        for sname, pat in STAGE_PATTERNS:
            if sname not in stages and re.search(pat, sym):
                stages[sname] = ir
    return total_ir, stages


def parse_cg_inclusive_regex(out_path: Path, patterns: dict):
    txt = run_cmd(["callgrind_annotate", "--inclusive=yes", str(out_path)])
    total_ir = None
    m_tot = re.search(r"^\s*([0-9,]+)\s*\(100\.0%\)\s+PROGRAM TOTALS", txt, re.M)
    if m_tot:
        total_ir = int(m_tot.group(1).replace(",", ""))
    res = {}
    for label, pat in patterns.items():
        rx = re.compile(pat)
        best = 0
        for line in txt.splitlines():
            m = IR_LINE_RE.match(line)
            if not m:
                continue
            if rx.search(m.group(2)):
                ir = int(m.group(1).replace(",", ""))
                if ir > best:
                    best = ir
        res[label] = best
    return total_ir, res


def run_callgrind(binary: Path, args: list, out_path: Path):
    env = os.environ.copy()
    env["RAYON_NUM_THREADS"] = "1"
    cmd = [
        "valgrind",
        "--tool=callgrind",
        "--collect-atstart=no",
        "--toggle-collect=*on_the_pool*",
        f"--callgrind-out-file={out_path}",
        str(binary),
        *args,
    ]
    stdout = run_cmd(cmd, env=env)
    return json.loads(stdout.strip().splitlines()[-1])


def collect_ladder(arms):
    CG_CACHE.mkdir(parents=True, exist_ok=True)
    cg_out = {}
    alloc_out = {}
    for arm in arms:
        b_cg = bin_path(arm, "cg")
        b_alloc = bin_path(arm, "alloc")
        cg_rows = []
        alloc_rows = []
        for corpus in ALL_CORPORA:
            print(f"[ladder] {arm} {corpus}", flush=True)
            out_file = CG_CACHE / f"cg.cand_ladder.{arm}.{corpus}.out"
            rec = run_callgrind(b_cg, ["--mode", "cand_ladder", "--corpus", corpus, "--runs", "1"], out_file)
            total_ir, stages = parse_cg_file(out_file)
            cg_rows.append({
                "corpus": corpus,
                "total_ir": total_ir,
                "stages_ir": stages,
                "receipt": rec["receipt"],
            })
            env = os.environ.copy()
            env["RAYON_NUM_THREADS"] = "1"
            a_stdout = run_cmd([str(b_alloc), "--mode", "cand_ladder", "--corpus", corpus, "--runs", "1"], env=env)
            arec = json.loads(a_stdout.strip().splitlines()[-1])
            alloc_rows.append({
                "corpus": corpus,
                "receipt": arec["receipt"],
                "allocs": arec["allocs"],
            })
        cg_out[arm] = cg_rows
        alloc_out[arm] = alloc_rows
    (DATA_DIR / "candidate_ladder_cg.json").write_text(json.dumps(cg_out, indent=2))
    (DATA_DIR / "candidate_ladder_alloc.json").write_text(json.dumps(alloc_out, indent=2))


def collect_e2e_and_cold_pipe(arms):
    CG_CACHE.mkdir(parents=True, exist_ok=True)
    e2e_res = {}
    cp_res = {}
    for arm in arms:
        b_cg = bin_path(arm, "cg")
        e2e_rows = []
        for corpus in E2E_CORPORA:
            for avro in (0, 1):
                print(f"[e2e] {arm} {corpus} avro={avro}", flush=True)
                out_file = CG_CACHE / f"cg.e2e.{arm}.avro{avro}.{corpus}.out"
                rec = run_callgrind(b_cg, ["--mode", "e2e", "--corpus", corpus, "--avro", str(avro), "--runs", "1"], out_file)
                total_ir, _ = parse_cg_file(out_file)
                e2e_rows.append({
                    "corpus": corpus,
                    "avro": avro,
                    "total_ir": total_ir,
                    "schema_hash": rec["schema_hash"],
                    "schema_bytes": rec["schema_bytes"],
                })
        e2e_res[arm] = e2e_rows

        cp_rows = []
        mode = "cand_cold_pipe" if arm == "c3" else "cold_pipe"
        for corpus in COLD_PIPE_CORPORA:
            print(f"[cold_pipe] {arm} ({mode}) {corpus}", flush=True)
            out_file = CG_CACHE / f"cg.cp.{arm}.{corpus}.out"
            rec = run_callgrind(b_cg, ["--mode", mode, "--corpus", corpus, "--runs", "1"], out_file)
            total_ir, stages = parse_cg_file(out_file)
            cp_rows.append({
                "corpus": corpus,
                "mode": mode,
                "total_ir": total_ir,
                "stages_ir": stages,
                "schema_hash": rec["schema_hash"],
                "decode_hash": rec["decode_hash"],
            })
        cp_res[arm] = cp_rows
    (DATA_DIR / "candidate_e2e_and_cold_pipe.json").write_text(
        json.dumps({"e2e": e2e_res, "cold_pipe": cp_res}, indent=2)
    )


def collect_fallback():
    CG_CACHE.mkdir(parents=True, exist_ok=True)
    b_base_cg = Path("/tmp/ps5-target-cg/release/examples/finalise_bench")
    b_c2_cg = bin_path("c2", "cg")
    b_base_alloc = Path("/tmp/ps5-target-alloc/release/examples/finalise_bench")
    b_c2_alloc = bin_path("c2", "alloc")
    results = {}
    for kind in ("early_root", "last_prop", "depth_36", "admitted_wide"):
        print(f"[fallback] {kind}", flush=True)
        out_base = CG_CACHE / f"cg.fb.base.{kind}.out"
        out_c2 = CG_CACHE / f"cg.fb.c2.{kind}.out"
        rec_b = run_callgrind(b_base_cg, ["--mode", "fallback", "--kind", kind], out_base)
        rec_c = run_callgrind(b_c2_cg, ["--mode", "fallback", "--kind", kind], out_c2)
        tot_b, _ = parse_cg_file(out_base)
        tot_c, _ = parse_cg_file(out_c2)
        # Also get allocs
        env = os.environ.copy()
        env["RAYON_NUM_THREADS"] = "1"
        ab = json.loads(run_cmd([str(b_base_alloc), "--mode", "fallback", "--kind", kind], env=env).strip().splitlines()[-1])
        ac = json.loads(run_cmd([str(b_c2_alloc), "--mode", "fallback", "--kind", kind], env=env).strip().splitlines()[-1])
        delta_pct = ((tot_c - tot_b) / tot_b * 100.0) if tot_b else 0.0
        results[kind] = {
            "base_ir": tot_b,
            "c2_ir": tot_c,
            "delta_pct": round(delta_pct, 3),
            "c2_admitted": rec_c["admitted"],
            "hash_match": rec_b["avro_hash"] == rec_c["avro_hash"],
            "base_hash": rec_b["avro_hash"],
            "c2_hash": rec_c["avro_hash"],
            "base_allocs": ab["allocs"],
            "c2_allocs": ac["allocs"],
        }
    (DATA_DIR / "candidate_fallback.json").write_text(json.dumps(results, indent=2))


def collect_abba_and_rss(arms):
    out = {}
    for corpus, avro in ABBA_CORPORA:
        entry = {}
        for threads in (1, 4):
            # Interleaved ABBA-style order across arms, 5 fresh processes per arm
            samples = {arm: [] for arm in arms}
            for rep in range(5):
                order = arms if rep % 2 == 0 else list(reversed(arms))
                for arm in order:
                    env = os.environ.copy()
                    env["RAYON_NUM_THREADS"] = str(threads)
                    b = bin_path(arm, "rel")
                    t0 = time.perf_counter()
                    proc = subprocess.run(
                        [str(b), "--mode", "e2e", "--corpus", corpus, "--avro", "1" if avro else "0", "--runs", "1"],
                        cwd=ROOT, env=env, text=True, capture_output=True, check=True,
                    )
                    rec = json.loads(proc.stdout.strip().splitlines()[-1])
                    samples[arm].append({
                        "wall_ms": rec["runs"][0]["wall"] * 1000.0,
                        "user_ms": rec["runs"][0]["user"] * 1000.0,
                        "rss_kb": rec["peak_rss_kb"],
                        "schema_hash": rec["schema_hash"],
                    })
            t_summary = {}
            for arm in arms:
                ss = samples[arm]
                t_summary[arm] = {
                    "wall_ms_median": round(statistics.median(x["wall_ms"] for x in ss), 3),
                    "user_ms_median": round(statistics.median(x["user_ms"] for x in ss), 3),
                    "rss_kb_median": int(statistics.median(x["rss_kb"] for x in ss)),
                    "rss_kb_max": max(x["rss_kb"] for x in ss),
                    "schema_hash": ss[0]["schema_hash"],
                    "samples": ss,
                }
            entry[f"{threads}T"] = t_summary
            print(f"[abba] {corpus} {threads}T: " + ", ".join(
                f"{a}={t_summary[a]['wall_ms_median']}ms/{t_summary[a]['rss_kb_median']//1024}MB" for a in arms
            ), flush=True)
        out[corpus] = entry
    (DATA_DIR / "candidate_abba_and_rss.json").write_text(json.dumps(out, indent=2))


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--step", choices=["build", "ladder", "e2e", "fallback", "abba", "all"], default="all")
    ap.add_argument("--arms", default="c1,c2,c3")
    args = ap.parse_args()
    arms = args.arms.split(",")

    if args.step in ("build", "all"):
        build_arms = ["base", "c1", "c2", "c3"] if args.step == "all" else arms
        prov = build_binaries(build_arms, ["cg", "alloc", "rel"])
        prov_path = DATA_DIR / "candidate_provenance.json"
        if prov_path.exists():
            old = json.loads(prov_path.read_text())
            old.update(prov)
            prov = old
        prov_path.write_text(json.dumps(prov, indent=2))
    if args.step in ("ladder", "all"):
        collect_ladder([a for a in arms if a != "base"])
    if args.step in ("e2e", "all"):
        collect_e2e_and_cold_pipe([a for a in arms if a != "base"])
    if args.step in ("fallback", "all"):
        collect_fallback()
    if args.step in ("abba", "all"):
        abba_arms = ["base", "c1", "c2", "c3"] if args.step == "all" else arms
        collect_abba_and_rss(abba_arms)


if __name__ == "__main__":
    main()
