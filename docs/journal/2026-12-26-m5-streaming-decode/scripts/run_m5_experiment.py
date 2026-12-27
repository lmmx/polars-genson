#!/usr/bin/env python3
"""Execute the M5 discriminating experiment (strictly solo, no competing CPU load).

Three distinct binaries (verified by SHA-256):
  - bin_release: /tmp/m5-target-release/release/examples/m5_bench  (--release --features avro,parquet,m5-stream)
  - bin_cg:      /tmp/m5-target-cg/release/examples/m5_bench       (same + DEBUG=true STRIP=none for callgrind)
  - bin_alloc:   /tmp/m5-target-alloc/release/examples/m5_bench    (same + alloc-stats)

Outputs under docs/journal/2026-12-26-m5-streaming-decode/data/:
  - parity.json
  - callgrind.json
  - allocs.json
  - abba_timings.json
  - rss_isolated.json
  - ctor_and_fallback.json
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import subprocess
import sys
import time
from pathlib import Path

CAMPAIGN_DIR = Path(__file__).resolve().parent.parent
DATA_DIR = CAMPAIGN_DIR / "data"
EXP_DATA = Path("/tmp/m5-exp-data")
BENCH_DATA = EXP_DATA / "bench-data"
SLICES_DIR = EXP_DATA / "slices"
SCHEMAS_DIR = EXP_DATA / "schemas"
TMP_CG = Path("/tmp/m5-exp-cg")

REPO_ROOT = CAMPAIGN_DIR.parent.parent.parent
BIN_RELEASE = Path("/tmp/m5-target-release/release/examples/m5_bench")
BIN_CG = Path("/tmp/m5-target-cg/release/examples/m5_bench")
BIN_ALLOC = Path("/tmp/m5-target-alloc/release/examples/m5_bench")

C0_FULL = str(BENCH_DATA / "c0.parquet")
S30_FULL = str(BENCH_DATA / "s30.parquet")
C0_200 = str(SLICES_DIR / "c0_200.parquet")
S30_200 = str(SLICES_DIR / "s30_200.parquet")
CLAIMS_AVSC = str(SCHEMAS_DIR / "claims.avsc")
LABELS_AVSC = str(SCHEMAS_DIR / "labels.avsc")
DESCS_AVSC = str(SCHEMAS_DIR / "descriptions.avsc")
ALIASES_AVSC = str(SCHEMAS_DIR / "aliases.avsc")
PP_CLAIMS = str(REPO_ROOT / "genson-cli/tests/data/claims_fixture_x30.jsonl")

CONTROLS = [
    "lex_noop_sink",              # C0
    "lex_vec_tape",               # C1
    "stream_schema_noop_builder", # C2
    "stock_nonstrict",            # C3
    "stock_strict",               # C4
    "m5_stream_strict_reparse",   # C5a
    "m5_stream_strict",           # C6
    "m5_stream_nonstrict",        # C7
]

STAGES = [
    "stage_parquet_read",
    "stage_extract",
    "stage_decode",
    "stage_conform",
    "stage_ctor",
]


def median(xs: list[float]) -> float:
    s = sorted(xs)
    n = len(s)
    if n == 0:
        return 0.0
    m = n // 2
    return (s[m - 1] + s[m]) / 2.0 if n % 2 == 0 else s[m]


def iqr(xs: list[float]) -> float:
    if len(xs) < 2:
        return 0.0
    s = sorted(xs)
    def q(p: float) -> float:
        idx = p * (len(s) - 1)
        lo = int(idx)
        hi = min(lo + 1, len(s) - 1)
        return s[lo] + (s[hi] - s[lo]) * (idx - lo)
    return q(0.75) - q(0.25)


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def run_json(cmd: list[str], env: dict[str, str]) -> dict:
    out = subprocess.check_output(cmd, env=env, text=True)
    for line in reversed(out.splitlines()):
        line = line.strip()
        if line.startswith("{") and line.endswith("}"):
            return json.loads(line)
    raise RuntimeError(f"No JSON line in {cmd}:\n{out}")


def verify_binaries() -> dict[str, str]:
    hashes = {}
    for label, p in [("release", BIN_RELEASE), ("cg", BIN_CG), ("alloc", BIN_ALLOC)]:
        assert p.exists(), f"Missing binary: {p}"
        hashes[label] = sha256_file(p)[:16]
    assert len(set(hashes.values())) == len(hashes), f"Duplicate binary hashes: {hashes}"
    return hashes


def parse_callgrind(cg_file: Path, top_n: int = 25) -> dict:
    inc_out = subprocess.check_output(
        ["callgrind_annotate", "--inclusive=yes", "--threshold=99", str(cg_file)],
        text=True,
    )
    exc_out = subprocess.check_output(
        ["callgrind_annotate", "--inclusive=no", "--threshold=99", str(cg_file)],
        text=True,
    )

    def parse_header(text: str) -> list[str]:
        for line in text.splitlines():
            if line.strip().startswith("Ir") and "Dr" in line:
                return line.strip().split()
        return ["Ir"]

    def parse_totals(text: str, cols: list[str]) -> dict[str, int]:
        for line in text.splitlines():
            if "PROGRAM TOTALS" in line:
                cleaned = re.sub(r"\([^)]*\)", "", line).replace("PROGRAM TOTALS", "")
                vals = [int(x.replace(",", "")) for x in cleaned.split() if re.fullmatch(r"[\d,]+", x)]
                return {c: vals[i] for i, c in enumerate(cols) if i < len(vals)}
        return {}

    def parse_rows(text: str, cols: list[str]) -> list[tuple[dict[str, int], str]]:
        rows = []
        for line in text.splitlines():
            if not re.match(r"^\s*[\d,.]", line) or "PROGRAM TOTALS" in line or "file:function" in line:
                continue
            cleaned = re.sub(r"\([^)]*\)", "", line)
            parts = cleaned.split()
            if len(parts) <= len(cols):
                continue
            try:
                vals = [int(parts[i].replace(",", "")) for i in range(len(cols))]
            except ValueError:
                continue
            func = " ".join(parts[len(cols):])
            rows.append(({cols[i]: vals[i] for i in range(len(cols))}, func))
        return rows

    cols = parse_header(inc_out)
    totals = parse_totals(inc_out, cols)
    inc_rows = parse_rows(inc_out, cols)
    exc_rows = parse_rows(exc_out, cols)

    stage_costs = {}
    for st in STAGES:
        pat = rf"m5_bench::{st}(::<|$)"
        best = None
        for ev, fn in inc_rows:
            fn_name = fn.split(":", 1)[-1] if ":" in fn and not fn.startswith("<") else fn
            fn_name = re.sub(r"\s+\[.*\]$", "", fn_name)
            if "'2" in fn_name:
                continue
            if re.search(pat, fn_name):
                if best is None or ev["Ir"] > best["Ir"]:
                    best = ev
        if best is not None:
            stage_costs[st] = best

    top_exclusive = [
        {"fn": re.sub(r"\s+\[.*\]$", "", fn), "events": ev}
        for ev, fn in exc_rows[:top_n]
    ]
    return {
        "columns": cols,
        "totals": totals,
        "stages": stage_costs,
        "top_exclusive": top_exclusive,
    }


def cg_run(name: str, args: list[str], env: dict[str, str]) -> dict:
    TMP_CG.mkdir(parents=True, exist_ok=True)
    cg_file = TMP_CG / f"cg.{name}.out"
    print(f"[callgrind] {name}", file=sys.stderr, flush=True)
    t0 = time.time()
    subprocess.run(
        [
            "valgrind", "--tool=callgrind",
            "--cache-sim=yes", "--branch-sim=yes",
            "--toggle-collect=m5_bench::measured::on_the_pool*",
            f"--callgrind-out-file={cg_file}",
            str(BIN_CG), *args, "--runs", "1",
        ],
        env=env, check=True, capture_output=True,
    )
    parsed = parse_callgrind(cg_file)
    ir = parsed["totals"].get("Ir", 0)
    if ir == 0:
        raise RuntimeError(f"Callgrind captured Ir=0 on {name}! Check toggle-collect symbol.")
    parsed["elapsed_s"] = round(time.time() - t0, 2)
    print(f"  -> Ir={ir:,d} ({parsed['elapsed_s']}s)", file=sys.stderr, flush=True)
    return parsed


def phase_parity() -> None:
    env = dict(os.environ, RAYON_NUM_THREADS="4")
    checks = {}
    specs = [
        ("c0_200_claims", [C0_200, "claims", CLAIMS_AVSC]),
        ("s30_200_claims", [S30_200, "claims", CLAIMS_AVSC]),
        ("c0_full_claims", [C0_FULL, "claims", CLAIMS_AVSC]),
        ("s30_full_claims", [S30_FULL, "claims", CLAIMS_AVSC]),
        ("pp_claims_30", [PP_CLAIMS, "claims", CLAIMS_AVSC]),
        ("c0_labels", [C0_FULL, "labels", LABELS_AVSC, "--no-claims"]),
        ("c0_descriptions", [C0_FULL, "descriptions", DESCS_AVSC, "--no-claims"]),
        ("c0_aliases", [C0_FULL, "aliases", ALIASES_AVSC, "--no-claims"]),
    ]
    for name, sargs in specs:
        print(f"[parity] {name}", file=sys.stderr, flush=True)
        checks[name] = run_json([str(BIN_RELEASE), "parity", *sargs], env)
        assert checks[name]["exact_match"] is True
    out = {
        "binary_sha256_prefix": sha256_file(BIN_RELEASE)[:16],
        "c0_parquet_sha256": sha256_file(Path(C0_FULL)),
        "s30_parquet_sha256": sha256_file(Path(S30_FULL)),
        "claims_avsc_sha256": sha256_file(Path(CLAIMS_AVSC)),
        "checks": checks,
    }
    (DATA_DIR / "parity.json").write_text(json.dumps(out, indent=2) + "\n")
    print(f"Wrote {DATA_DIR / 'parity.json'}", file=sys.stderr)


def phase_callgrind() -> None:
    env1 = dict(os.environ, RAYON_NUM_THREADS="1")
    results: dict = {"controls": {}, "pipe": {}, "ctor": {}}
    for ds_name, pq in [("c0_200", C0_200), ("s30_200", S30_200)]:
        results["controls"][ds_name] = {}
        for ctrl in CONTROLS:
            results["controls"][ds_name][ctrl] = cg_run(
                f"decode.{ds_name}.{ctrl}",
                ["decode", pq, "claims", ctrl, CLAIMS_AVSC],
                env1,
            )
        results["pipe"][ds_name] = {}
        for var in ("stock_strict", "m5_stream_strict"):
            results["pipe"][ds_name][var] = cg_run(
                f"pipe.{ds_name}.{var}",
                ["pipe", pq, "claims", var, CLAIMS_AVSC],
                env1,
            )
    for var in ("stock", "m5"):
        results["ctor"][var] = cg_run(
            f"ctor.{var}",
            ["ctor", CLAIMS_AVSC, "--variant", var, "--iters", "100"],
            env1,
        )

    # Cross-check stock_strict stage_decode Ir against 0468d61e reference
    c0_ref = 1_291_714_884
    s30_ref = 308_020_833
    c0_got = results["pipe"]["c0_200"]["stock_strict"]["stages"]["stage_decode"]["Ir"]
    s30_got = results["pipe"]["s30_200"]["stock_strict"]["stages"]["stage_decode"]["Ir"]
    c0_diff_pct = (c0_got - c0_ref) / c0_ref * 100.0
    s30_diff_pct = (s30_got - s30_ref) / s30_ref * 100.0
    results["baseline_crosscheck"] = {
        "c0_200_ref_stage_decode_ir": c0_ref,
        "c0_200_got_stage_decode_ir": c0_got,
        "c0_200_diff_pct": round(c0_diff_pct, 3),
        "s30_200_ref_stage_decode_ir": s30_ref,
        "s30_200_got_stage_decode_ir": s30_got,
        "s30_200_diff_pct": round(s30_diff_pct, 3),
    }
    print(f"[crosscheck] c0_200={c0_diff_pct:+.2f}%, s30_200={s30_diff_pct:+.2f}%", file=sys.stderr)
    (DATA_DIR / "callgrind.json").write_text(json.dumps(results, indent=2) + "\n")
    print(f"Wrote {DATA_DIR / 'callgrind.json'}", file=sys.stderr)


def phase_allocs() -> None:
    env1 = dict(os.environ, RAYON_NUM_THREADS="1")
    results: dict = {"controls": {}, "pipe": {}, "ctor": {}}
    for ds_name, pq in [
        ("c0_200", C0_200),
        ("s30_200", S30_200),
        ("c0_full", C0_FULL),
        ("s30_full", S30_FULL),
    ]:
        results["controls"][ds_name] = {}
        for ctrl in CONTROLS:
            print(f"[allocs] decode.{ds_name}.{ctrl}", file=sys.stderr, flush=True)
            results["controls"][ds_name][ctrl] = run_json(
                [str(BIN_ALLOC), "decode", pq, "claims", ctrl, CLAIMS_AVSC, "--runs", "1"],
                env1,
            )
        results["pipe"][ds_name] = {}
        for var in ("stock_strict", "m5_stream_strict"):
            print(f"[allocs] pipe.{ds_name}.{var}", file=sys.stderr, flush=True)
            results["pipe"][ds_name][var] = run_json(
                [str(BIN_ALLOC), "pipe", pq, "claims", var, CLAIMS_AVSC, "--runs", "1"],
                env1,
            )
    for var in ("stock", "m5"):
        print(f"[allocs] ctor.{var}", file=sys.stderr, flush=True)
        results["ctor"][var] = run_json(
            [str(BIN_ALLOC), "ctor", CLAIMS_AVSC, "--variant", var, "--iters", "100", "--runs", "1"],
            env1,
        )
    (DATA_DIR / "allocs.json").write_text(json.dumps(results, indent=2) + "\n")
    print(f"Wrote {DATA_DIR / 'allocs.json'}", file=sys.stderr)


def summarize_runs(runs: list[dict], fields: list[str]) -> dict:
    out = {}
    for f in fields:
        vals = [float(r[f]) for r in runs if f in r]
        if vals:
            out[f"{f}_med"] = round(median(vals), 6)
            out[f"{f}_iqr"] = round(iqr(vals), 6)
            out[f"{f}_min"] = round(min(vals), 6)
            out[f"{f}_max"] = round(max(vals), 6)
    return out


def abba_pair(cmd_a: list[str], cmd_b: list[str], env: dict[str, str], runs: int = 4, cycles: int = 2) -> dict:
    """Interleaved A-B-B-A timing (default 2 cycles x 2 reps x 3 warm = 12 warm samples/arm)."""
    a_warm, b_warm = [], []
    a_meta, b_meta = {}, {}
    order = ["A", "B", "B", "A"] * cycles
    for step in order:
        if step == "A":
            res = run_json([str(BIN_RELEASE), *cmd_a, "--runs", str(runs)], env)
            a_warm.extend(res["runs"][1:] if len(res["runs"]) > 1 else res["runs"])
            a_meta = {k: v for k, v in res.items() if k != "runs"}
        else:
            res = run_json([str(BIN_RELEASE), *cmd_b, "--runs", str(runs)], env)
            b_warm.extend(res["runs"][1:] if len(res["runs"]) > 1 else res["runs"])
            b_meta = {k: v for k, v in res.items() if k != "runs"}
    fields = ["wall", "user", "sys", "minflt", "maxrss_kb", "decode_wall", "decode_user", "decode_sys", "decode_minflt"]
    return {
        "order": order,
        "runs_per_invocation": runs,
        "warm_samples_per_arm": len(a_warm),
        "stock_meta": a_meta,
        "m5_meta": b_meta,
        "stock": summarize_runs(a_warm, fields),
        "m5": summarize_runs(b_warm, fields),
        "stock_raw": a_warm,
        "m5_raw": b_warm,
    }


def phase_abba(part: str = "all") -> None:
    out_path = DATA_DIR / "abba_timings.json"
    if out_path.exists() and part != "all":
        results: dict = json.loads(out_path.read_text())
    else:
        results = {"pipe": {}, "decode": {}, "control_ladder_1t": {}}
    configs = [
        ("1t_default", {"RAYON_NUM_THREADS": "1"}),
        ("4t_default", {"RAYON_NUM_THREADS": "4"}),
        ("1t_nopurge", {"RAYON_NUM_THREADS": "1", "MIMALLOC_PURGE_DELAY": "-1"}),
        ("4t_nopurge", {"RAYON_NUM_THREADS": "4", "MIMALLOC_PURGE_DELAY": "-1"}),
    ]
    for ds_name, pq in [("c0_full", C0_FULL), ("s30_full", S30_FULL)]:
        short = "c0" if ds_name == "c0_full" else "s30"
        if part in ("all", f"{short}_abba"):
            results["pipe"][ds_name] = {}
            results["decode"][ds_name] = {}
            for cfg_name, extra_env in configs:
                env = dict(os.environ, **extra_env)
                print(f"[abba] pipe.{ds_name}.{cfg_name}", file=sys.stderr, flush=True)
                results["pipe"][ds_name][cfg_name] = abba_pair(
                    ["pipe", pq, "claims", "stock_strict", CLAIMS_AVSC],
                    ["pipe", pq, "claims", "m5_stream_strict", CLAIMS_AVSC],
                    env,
                    runs=4,
                    cycles=2,
                )
                print(f"[abba] decode.{ds_name}.{cfg_name}", file=sys.stderr, flush=True)
                results["decode"][ds_name][cfg_name] = abba_pair(
                    ["decode", pq, "claims", "stock_strict", CLAIMS_AVSC],
                    ["decode", pq, "claims", "m5_stream_strict", CLAIMS_AVSC],
                    env,
                    runs=4,
                    cycles=2,
                )
            out_path.write_text(json.dumps(results, indent=2) + "\n")
            print(f"Checkpointed {out_path} ({short}_abba)", file=sys.stderr, flush=True)

        if part in ("all", f"{short}_ladder"):
            # Full 8-way control ladder at 1T (default + nopurge for C4/C6 covered above)
            env1 = dict(os.environ, RAYON_NUM_THREADS="1")
            ladder = {}
            order = CONTROLS + list(reversed(CONTROLS))
            raw: dict[str, list[dict]] = {c: [] for c in CONTROLS}
            for c in order:
                print(f"[ladder_1t] {ds_name}.{c}", file=sys.stderr, flush=True)
                res = run_json([str(BIN_RELEASE), "decode", pq, "claims", c, CLAIMS_AVSC, "--runs", "4"], env1)
                raw[c].extend(res["runs"][1:])
            for c in CONTROLS:
                ladder[c] = summarize_runs(raw[c], ["wall", "user", "sys", "minflt", "maxrss_kb"])
                ladder[c]["raw"] = raw[c]
            results["control_ladder_1t"][ds_name] = ladder
            out_path.write_text(json.dumps(results, indent=2) + "\n")
            print(f"Checkpointed {out_path} ({short}_ladder)", file=sys.stderr, flush=True)

    print(f"Wrote {out_path}", file=sys.stderr)


def phase_rss() -> None:
    """Fresh single-run processes (--runs 1, 3 ABBA cycles = 6 fresh processes/arm)."""
    results: dict = {"pipe": {}, "decode": {}}
    configs = [
        ("1t_default", {"RAYON_NUM_THREADS": "1"}),
        ("4t_default", {"RAYON_NUM_THREADS": "4"}),
        ("1t_nopurge", {"RAYON_NUM_THREADS": "1", "MIMALLOC_PURGE_DELAY": "-1"}),
        ("4t_nopurge", {"RAYON_NUM_THREADS": "4", "MIMALLOC_PURGE_DELAY": "-1"}),
    ]
    for ds_name, pq in [("c0_full", C0_FULL), ("s30_full", S30_FULL)]:
        results["pipe"][ds_name] = {}
        results["decode"][ds_name] = {}
        for mode in ("pipe", "decode"):
            for cfg_name, extra_env in configs:
                env = dict(os.environ, **extra_env)
                print(f"[rss] {mode}.{ds_name}.{cfg_name}", file=sys.stderr, flush=True)
                a_runs, b_runs = [], []
                for step in ["A", "B", "B", "A", "A", "B", "B", "A", "A", "B", "B", "A"]:
                    var = "stock_strict" if step == "A" else "m5_stream_strict"
                    res = run_json([str(BIN_RELEASE), mode, pq, "claims", var, CLAIMS_AVSC, "--runs", "1"], env)
                    (a_runs if step == "A" else b_runs).append(res["runs"][0])
                a_rss = [r["maxrss_kb"] / 1024.0 for r in a_runs]
                b_rss = [r["maxrss_kb"] / 1024.0 for r in b_runs]
                med_a, med_b = median(a_rss), median(b_rss)
                results[mode][ds_name][cfg_name] = {
                    "stock_rss_mb_med": round(med_a, 2),
                    "stock_rss_mb_iqr": round(iqr(a_rss), 2),
                    "m5_rss_mb_med": round(med_b, 2),
                    "m5_rss_mb_iqr": round(iqr(b_rss), 2),
                    "rss_delta_pct": round((med_b - med_a) / med_a * 100.0, 3),
                    "stock_raw_mb": [round(x, 2) for x in a_rss],
                    "m5_raw_mb": [round(x, 2) for x in b_rss],
                }
    (DATA_DIR / "rss_isolated.json").write_text(json.dumps(results, indent=2) + "\n")
    print(f"Wrote {DATA_DIR / 'rss_isolated.json'}", file=sys.stderr)


def phase_ctor_fallback() -> None:
    env1 = dict(os.environ, RAYON_NUM_THREADS="1")
    ctor = {}
    for var in ("stock", "m5"):
        print(f"[ctor] {var}", file=sys.stderr, flush=True)
        ctor[var] = run_json([str(BIN_RELEASE), "ctor", CLAIMS_AVSC, "--variant", var, "--iters", "500", "--runs", "6"], env1)
        ctor[f"{var}_alloc"] = run_json([str(BIN_ALLOC), "ctor", CLAIMS_AVSC, "--variant", var, "--iters", "100", "--runs", "1"], env1)
    fallback = {}
    for ds_name, pq, lim in [("c0_200", C0_200, 200), ("s30_200", S30_200, 200), ("c0_full", C0_FULL, 10000)]:
        fallback[ds_name] = {}
        for kind in ("pruned", "dup_key", "malformed", "misfit"):
            for rate in (0.01, 0.05):
                key = f"{kind}_{int(rate*100)}pct"
                print(f"[fallback] {ds_name}.{key}", file=sys.stderr, flush=True)
                res = run_json(
                    [str(BIN_RELEASE), "fallback", pq, "claims", CLAIMS_AVSC, "--kind", kind, "--rate", str(rate), "--limit", str(lim), "--runs", "5"],
                    env1,
                )
                su = [r["user"] for r in res["stock"][1:]]
                mu = [r["user"] for r in res["m5"][1:]]
                res["stock_user_med"] = round(median(su), 6)
                res["m5_user_med"] = round(median(mu), 6)
                res["delta_user_pct"] = round((median(mu) - median(su)) / max(median(su), 1e-9) * 100.0, 2)
                fallback[ds_name][key] = res
    # Isolated batch-granularity fallback measurements at 4T batch size on c0_full
    batch_cases = [
        ("pruned", 0.0625, "last", "pruned_1of16_last"),
        ("pruned", 0.125, "last", "pruned_2of16_last"),
        ("dup_key", 0.0625, "last", "dup_key_1of16_last"),
        ("dup_key", 0.125, "last", "dup_key_2of16_last"),
        ("dup_key", 1.0, "last", "dup_key_all16_last"),
        ("pruned", 0.0625, "first", "pruned_1of16_first"),
        ("dup_key", 0.0625, "first", "dup_key_1of16_first"),
    ]
    for kind, rate, pos, key in batch_cases:
        print(f"[fallback] c0_full.{key}", file=sys.stderr, flush=True)
        res = run_json(
            [
                str(BIN_RELEASE), "fallback", C0_FULL, "claims", CLAIMS_AVSC,
                "--kind", kind, "--rate", str(rate), "--pos", pos,
                "--batch-rows", "625", "--batch-mode", "--limit", "10000", "--runs", "5",
            ],
            env1,
        )
        su = [r["user"] for r in res["stock"][1:]]
        mu = [r["user"] for r in res["m5"][1:]]
        res["stock_user_med"] = round(median(su), 6)
        res["m5_user_med"] = round(median(mu), 6)
        res["delta_user_pct"] = round((median(mu) - median(su)) / max(median(su), 1e-9) * 100.0, 2)
        fallback["c0_full"][key] = res
    out = {
        "binary_sha256_prefix": sha256_file(BIN_RELEASE)[:16],
        "ctor": ctor,
        "fallback": fallback,
    }
    (DATA_DIR / "ctor_and_fallback.json").write_text(json.dumps(out, indent=2) + "\n")
    print(f"Wrote {DATA_DIR / 'ctor_and_fallback.json'}", file=sys.stderr)


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--phase", choices=["parity", "callgrind", "allocs", "abba", "rss", "ctor_fallback", "all"], required=True)
    ap.add_argument("--abba-part", choices=["all", "c0_abba", "c0_ladder", "s30_abba", "s30_ladder"], default="all")
    args = ap.parse_args()
    DATA_DIR.mkdir(parents=True, exist_ok=True)
    hashes = verify_binaries()
    print(f"Binary SHA256 prefixes: {hashes}", file=sys.stderr, flush=True)
    if args.phase in ("parity", "all"):
        phase_parity()
    if args.phase in ("callgrind", "all"):
        phase_callgrind()
    if args.phase in ("allocs", "all"):
        phase_allocs()
    if args.phase in ("abba", "all"):
        phase_abba(args.abba_part)
    if args.phase in ("rss", "all"):
        phase_rss()
    if args.phase in ("ctor_fallback", "all"):
        phase_ctor_fallback()


if __name__ == "__main__":
    main()
