#!/usr/bin/env python3
"""Peer 5: Design and cryptographically freeze the fresh unseen v2.2 validation split
BEFORE any v2.2 calibration runs.

Guarantees:
- ZERO overlap with v2.1.0-cfar calibration (`c0.parquet`, seeds 0x5101-0x5105)
- ZERO overlap with v2.1.0-cfar held-out (`s30`, `r50`, `r90`, `pp_claims_200`, b1_*)
- ZERO overlap with M-C2 running merge-discovery session (`9feb432`)
- Preserves untouched reserve chunks (`s10`, `s50`, `r30`) for potential v2.2.1 revision
  if any predeclared gate fails on v2.2.

Outputs:
- /tmp/perf-swarm-5-v2-2-data/val_synth/* (deterministic unseen synthetic corpora)
- research/v2_2/split_v2_2.json
- research/v2_2/split_freeze_receipt.json
"""

from __future__ import annotations

import hashlib
import json
import math
import random
import subprocess
import sys
from pathlib import Path
from typing import Any

import polars as pl

REPO_ROOT = Path(__file__).resolve().parents[2]
V22_DIR = REPO_ROOT / "research" / "v2_2"
BENCH_DATA = Path("/tmp/perf-swarm-5-data/bench-data")
SCHEMAS_DIR = Path("/tmp/perf-swarm-5-data/schemas")
VAL_DATA_ROOT = Path("/tmp/perf-swarm-5-v2-2-data")
VAL_SYNTH = VAL_DATA_ROOT / "val_synth"


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1024 * 1024), b""):
            h.update(chunk)
    return h.hexdigest()


def row_stats(rows: list[str]) -> dict[str, Any]:
    lens = [len(r.encode("utf-8")) for r in rows]
    lens_sorted = sorted(lens)
    n = len(lens)
    tot = sum(lens)
    mean = tot / n if n else 0.0
    n_batches = min(16, max(1, n))
    bsize = math.ceil(n / n_batches) if n else 1
    batch_bytes = [sum(lens[i : i + bsize]) for i in range(0, n, bsize)] or [0]
    mean_b = sum(batch_bytes) / len(batch_bytes) if batch_bytes else 1.0
    return {
        "rows": n,
        "bytes": tot,
        "mean_bytes": round(mean, 2),
        "p50_bytes": lens_sorted[n // 2] if n else 0,
        "p90_bytes": lens_sorted[min(n - 1, int(n * 0.90))] if n else 0,
        "p99_bytes": lens_sorted[min(n - 1, int(n * 0.99))] if n else 0,
        "max_bytes": lens_sorted[-1] if n else 0,
        "empty_obj_rows": sum(1 for r in rows if r.strip() == "{}"),
        "batch_skew_max_over_mean": round(max(batch_bytes) / mean_b, 4) if mean_b else 1.0,
    }


def parquet_col_stats(pq_path: Path, col: str) -> dict[str, Any]:
    df = pl.read_parquet(pq_path, columns=[col])
    rows = df[col].drop_nulls().to_list()
    st = row_stats(rows)
    st["file_sha256"] = sha256_file(pq_path)
    st["file_bytes"] = pq_path.stat().st_size
    return st


def write_synth(name: str, rows: list[str], col: str = "row") -> dict[str, Any]:
    VAL_SYNTH.mkdir(parents=True, exist_ok=True)
    ndjson_p = VAL_SYNTH / f"{name}.ndjson"
    pq_p = VAL_SYNTH / f"{name}.parquet"
    ndjson_p.write_text("\n".join(rows) + "\n", encoding="utf-8")
    pl.DataFrame({col: rows}).write_parquet(pq_p)
    st = row_stats(rows)
    st["ndjson_path"] = str(ndjson_p)
    st["parquet_path"] = str(pq_p)
    st["ndjson_sha256"] = sha256_file(ndjson_p)
    st["parquet_sha256"] = sha256_file(pq_p)
    return st


def gen_v22_narrow(n: int = 150_000, seed: int = 0x2201) -> list[str]:
    """Fresh unseen narrow records (telemetry/orders schema, distinct from cal_syn_narrow)."""
    rng = random.Random(seed)
    regions = ["eu-west", "us-east", "ap-south", "uk-lon"]
    statuses = ["ok", "retry", "queued", "done"]
    out = []
    for i in range(n):
        amt = round(rng.uniform(1.0, 500.0), 2) if (i % 3 == 0) else rng.randint(1, 500)
        flags = [f"f{rng.randint(0, 5)}" for _ in range(rng.randint(0, 3))]
        obj: dict[str, Any] = {
            "seq": i,
            "acct": f"a{i % 20000:05d}",
            "region": regions[i % 4],
            "status": statuses[rng.randint(0, 3)],
            "amount": amt,
            "verified": (i & 1) == 0,
            "flags": flags,
        }
        if i % 7 == 0:
            obj["note"] = None
        out.append(json.dumps(obj, separators=(",", ":")))
    return out


def gen_v22_narrow_cold_pipe(n: int = 50_000, seed: int = 0x2202) -> list[str]:
    """Fresh unseen narrow records for cold_pipe (infer -> avro -> pipe)."""
    rng = random.Random(seed)
    hosts = ["h01", "h02", "h03", "h04", "h05"]
    out = []
    for i in range(n):
        obj: dict[str, Any] = {
            "ev_id": i,
            "host": hosts[i % 5],
            "code": rng.choice([200, 200, 201, 204, 400, 503]),
            "lat_ms": round(rng.uniform(0.2, 120.0), 3),
            "ok": rng.random() > 0.08,
            "tags": [f"t{rng.randint(0, 7)}" for _ in range(rng.randint(1, 3))],
            "ctx": {"env": "prod" if i % 4 else "stg", "shard": i % 16},
        }
        if i % 5 == 0:
            obj["retry"] = rng.randint(1, 3)
        out.append(json.dumps(obj, separators=(",", ":")))
    return out


def gen_v22_wide(n: int = 3_000, width: int = 180, seed: int = 0x2203) -> list[str]:
    """Fresh unseen out-of-distribution wide records (180 keys vs 120 in cal_syn_wide, 20% sparse)."""
    rng = random.Random(seed)
    keys = [f"col_{k:03d}" for k in range(width)]
    out = []
    for i in range(n):
        obj: dict[str, Any] = {}
        for idx, k in enumerate(keys):
            if idx >= 4 and rng.random() < 0.20:
                continue
            m = idx % 5
            if m == 0:
                obj[k] = f"s_{i % 400}_{idx}"
            elif m == 1:
                obj[k] = (i * 13 + idx) % 100000
            elif m == 2:
                obj[k] = round((i % 75) * 0.25 + idx * 0.1, 3)
            elif m == 3:
                obj[k] = ((i + idx) % 3) == 0
            else:
                obj[k] = [idx % 7, (i + idx) % 11]
        out.append(json.dumps(obj, separators=(",", ":")))
    return out


def gen_v22_hetero_escaped(n: int = 8_000, seed: int = 0x2204) -> list[str]:
    """Fresh unseen heterogeneous union + escaped strings/keys + empty objects."""
    rng = random.Random(seed)
    escs = ['a\\nb', 'q\\"x', 'p\\\\r', 'u\\u00e9\\u03b1', 't\\t1']
    out = []
    for i in range(n):
        r = i % 7
        if r == 0:
            dyn: Any = i * 3
        elif r == 1:
            dyn = round(i * 0.125, 4)
        elif r == 2:
            dyn = f"{rng.choice(escs)}_{i % 40}"
        elif r == 3:
            dyn = (i % 2) == 0
        elif r == 4:
            dyn = {"k_a": i % 99, "k_b": rng.choice(escs)}
        elif r == 5:
            dyn = [i % 5, f"e_{i % 9}"]
        else:
            dyn = None

        obj: dict[str, Any] = {
            "row_id": i,
            "variant": dyn,
            "num_mix": i if (i % 3) else round(i * 0.5, 2),
            "escaped_text": f'msg\n"{rng.choice(escs)}"_{i % 120}',
        }
        if i % 4 != 0:
            obj["opt_nested"] = {"x": rng.randint(0, 50), "flag": (i % 2 == 0)}
        if i % 9 == 0:
            obj["empty_rec"] = {}
        if i % 6 == 0:
            obj["items"] = [] if i % 12 == 0 else [{"id": k, "v": f"v{k}"} for k in range(rng.randint(1, 4))]
        out.append(json.dumps(obj, separators=(",", ":")))
    return out


def gen_v22_sitelinks_large(n: int = 4_000, seed: int = 0x2205) -> list[str]:
    """Fresh unseen Wikidata-like sitelinks records with heavy serial merge churn (2..40 wikis/row)."""
    rng = random.Random(seed)
    wikis = [
        "enwiki", "frwiki", "dewiki", "eswiki", "itwiki", "nlwiki", "plwiki", "ruwiki",
        "jawiki", "zhwiki", "ptwiki", "svwiki", "ukwiki", "cawiki", "cswiki", "fiwiki",
        "huwiki", "kowiki", "arwiki", "hewiki", "idwiki", "rowiki", "trwiki", "viwiki",
        "fawiki", "dawiki", "nowiki", "elwiki", "bgwiki", "srwiki", "enwikiquote",
        "enwikisource", "commonswiki", "frwikisource", "dewikisource", "euwiki",
        "glwiki", "cywiki", "eowiki", "lawiki", "skwiki", "hrwiki", "slwiki", "ltwiki",
    ]
    badges_pool = [[], [], [], ["Q17437796"], ["Q17437798"], ["Q17437796", "Q70893996"]]
    out = []
    for i in range(n):
        # Heavy-tailed wiki count to mirror real Wikidata sitelinks skew
        if i % 25 == 0:
            k_n = rng.randint(25, 42)
        elif i % 10 == 0:
            k_n = 0
        else:
            k_n = rng.randint(2, 16)
        chosen = rng.sample(wikis, k_n)
        obj = {
            w: {
                "site": w,
                "title": f"Entity_{i % 2000}_{w}",
                "badges": rng.choice(badges_pool),
            }
            for w in chosen
        }
        out.append(json.dumps(obj, separators=(",", ":")))
    return out


def gen_v22_late_incompat_forced(n: int = 5_000, seed: int = 0x2206) -> list[str]:
    """Fresh unseen adversarial late-incompatibility forced-map corpus (4,999 scalar-map rows,
    row 4,999 has nested object value forcing M1 early-map fallback replay)."""
    rng = random.Random(seed)
    langs = ["en", "fr", "de", "es", "it", "ja", "zh", "pt", "ru", "nl", "pl", "sv", "ko", "ar"]
    out = []
    for i in range(n - 1):
        k_n = rng.randint(4, 12)
        obj = {lg: f"label_{i}_{lg}" for lg in rng.sample(langs, k_n)}
        out.append(json.dumps(obj, separators=(",", ":")))
    # Last row breaks homogeneous scalar invariant
    out.append(json.dumps({"en": "ok", "fr": {"nested": "breaks_early_map"}}, separators=(",", ":")))
    return out


def main() -> None:
    V22_DIR.mkdir(parents=True, exist_ok=True)
    VAL_SYNTH.mkdir(parents=True, exist_ok=True)

    # 1. Verify untouched Wikidata chunks against SHA256SUMS
    sums = {}
    for line in (BENCH_DATA / "SHA256SUMS").read_text(encoding="utf-8").splitlines():
        digest, fname = line.split()
        sums[fname] = digest
    for ch in ("r10", "r70", "s70", "s90"):
        p = BENCH_DATA / f"{ch}.parquet"
        actual = sha256_file(p)
        assert actual == sums[f"{ch}.parquet"], f"SHA mismatch for {ch}.parquet"

    # 2. Generate fresh unseen synthetic corpora (seeds 0x2201..0x2206 + claims_rows seed 2201)
    st_narrow = write_synth("v22_syn_narrow_infer", gen_v22_narrow())
    st_narrow_cp = write_synth("v22_syn_narrow_cold_pipe", gen_v22_narrow_cold_pipe())
    st_wide = write_synth("v22_syn_wide_infer", gen_v22_wide())
    st_hetero = write_synth("v22_syn_hetero_infer", gen_v22_hetero_escaped())
    st_sitelinks = write_synth("v22_syn_sitelinks_large", gen_v22_sitelinks_large(), col="sitelinks")
    st_late_incompat = write_synth("v22_syn_late_incompat_forced", gen_v22_late_incompat_forced(), col="labels")

    claims_xl_pq = VAL_SYNTH / "v22_claims_xl_120.parquet"
    subprocess.check_call(
        [sys.executable, str(REPO_ROOT / "bench" / "claims_rows.py"), "120", str(claims_xl_pq), "2201"]
    )
    st_claims_xl = parquet_col_stats(claims_xl_pq, "claims")

    # 3. Verify zero overlap with v2.1.0-cfar calibration & validation files
    v21_manifest = json.loads((REPO_ROOT / "research/interface/manifest.json").read_text(encoding="utf-8"))
    v21_paths = {w["path"] for sp in ("calibration", "validation") for w in v21_manifest[sp]}

    workloads = [
        # --- Real Wikidata large & medium (untouched chunks s90, s70, r10, r70) ---
        {
            "id": "v22_s90_claims_infer",
            "family": "infer",
            "size_class": "large",
            "source_class": "real_wikidata",
            "cmd": "infer",
            "path": str(BENCH_DATA / "s90.parquet"),
            "col": "claims",
            "mode": "claims_infer",
            "avsc": None,
            "full_limit": 8919,
            "stats": parquet_col_stats(BENCH_DATA / "s90.parquet", "claims"),
        },
        {
            "id": "v22_s70_claims_pipe",
            "family": "pipe",
            "size_class": "large",
            "source_class": "real_wikidata",
            "cmd": "pipe",
            "path": str(BENCH_DATA / "s70.parquet"),
            "col": "claims",
            "mode": "claims_strict",
            "avsc": str(SCHEMAS_DIR / "claims.avsc"),
            "full_limit": 6236,
            "stats": parquet_col_stats(BENCH_DATA / "s70.parquet", "claims"),
        },
        {
            "id": "v22_r10_claims_cold_pipe",
            "family": "cold_pipe",
            "size_class": "large",
            "source_class": "real_wikidata",
            "cmd": "cold_pipe",
            "path": str(BENCH_DATA / "r10.parquet"),
            "col": "claims",
            "mode": "claims_cold_pipe",
            "avsc": str(SCHEMAS_DIR / "claims.avsc"),
            "full_limit": 6541,
            "stats": parquet_col_stats(BENCH_DATA / "r10.parquet", "claims"),
        },
        {
            "id": "v22_s90_labels_infer",
            "family": "infer",
            "size_class": "medium",
            "source_class": "real_wikidata",
            "cmd": "infer",
            "path": str(BENCH_DATA / "s90.parquet"),
            "col": "labels",
            "mode": "map_labels",
            "avsc": None,
            "full_limit": 8919,
            "stats": parquet_col_stats(BENCH_DATA / "s90.parquet", "labels"),
        },
        {
            "id": "v22_r10_labels_pipe",
            "family": "pipe",
            "size_class": "short",
            "source_class": "real_wikidata",
            "cmd": "pipe",
            "path": str(BENCH_DATA / "r10.parquet"),
            "col": "labels",
            "mode": "map_labels_pipe",
            "avsc": str(SCHEMAS_DIR / "labels.avsc"),
            "full_limit": 6541,
            "stats": parquet_col_stats(BENCH_DATA / "r10.parquet", "labels"),
        },
        {
            "id": "v22_s90_desc_infer",
            "family": "infer",
            "size_class": "medium",
            "source_class": "real_wikidata",
            "cmd": "infer",
            "path": str(BENCH_DATA / "s90.parquet"),
            "col": "descriptions",
            "mode": "map_descriptions",
            "avsc": None,
            "full_limit": 8919,
            "stats": parquet_col_stats(BENCH_DATA / "s90.parquet", "descriptions"),
        },
        {
            "id": "v22_r70_desc_pipe",
            "family": "pipe",
            "size_class": "short",
            "source_class": "real_wikidata",
            "cmd": "pipe",
            "path": str(BENCH_DATA / "r70.parquet"),
            "col": "descriptions",
            "mode": "map_descriptions_pipe",
            "avsc": str(SCHEMAS_DIR / "descriptions.avsc"),
            "full_limit": 3764,
            "stats": parquet_col_stats(BENCH_DATA / "r70.parquet", "descriptions"),
        },
        {
            "id": "v22_r10_sitelinks_infer",
            "family": "infer",
            "size_class": "short",
            "source_class": "real_wikidata",
            "cmd": "infer",
            "path": str(BENCH_DATA / "r10.parquet"),
            "col": "sitelinks",
            "mode": "sitelinks_forced",
            "avsc": None,
            "full_limit": 6541,
            "stats": parquet_col_stats(BENCH_DATA / "r10.parquet", "sitelinks"),
        },
        # --- Large working-set > 45 MiB L3 real-structure claims ---
        {
            "id": "v22_claims_xl_infer",
            "family": "infer",
            "size_class": "large_gt_l3",
            "source_class": "real_claims_resampled",
            "cmd": "infer",
            "path": str(claims_xl_pq),
            "col": "claims",
            "mode": "claims_infer",
            "avsc": None,
            "full_limit": 120,
            "seed": 2201,
            "stats": st_claims_xl,
        },
        # --- Fresh unseen synthetic corpora (narrow, wide, hetero, large sitelinks, cold_pipe) ---
        {
            "id": "v22_syn_narrow_infer",
            "family": "infer",
            "size_class": "medium",
            "source_class": "synthetic_fresh",
            "cmd": "infer",
            "path": st_narrow["ndjson_path"],
            "col": "row",
            "mode": "default_ndjson",
            "avsc": None,
            "full_limit": 150000,
            "seed": "0x2201",
            "stats": st_narrow,
        },
        {
            "id": "v22_syn_narrow_cold_pipe",
            "family": "cold_pipe",
            "size_class": "medium",
            "source_class": "synthetic_fresh",
            "cmd": "cold_pipe",
            "path": st_narrow_cp["parquet_path"],
            "col": "row",
            "mode": "default_cold_pipe",
            "avsc": None,
            "full_limit": 50000,
            "seed": "0x2202",
            "stats": st_narrow_cp,
        },
        {
            "id": "v22_syn_wide_infer",
            "family": "infer",
            "size_class": "medium",
            "source_class": "synthetic_fresh",
            "cmd": "infer",
            "path": st_wide["ndjson_path"],
            "col": "row",
            "mode": "default_ndjson",
            "avsc": None,
            "full_limit": 3000,
            "seed": "0x2203",
            "stats": st_wide,
        },
        {
            "id": "v22_syn_hetero_infer",
            "family": "infer",
            "size_class": "short",
            "source_class": "synthetic_fresh",
            "cmd": "infer",
            "path": st_hetero["ndjson_path"],
            "col": "row",
            "mode": "hetero_avro",
            "avsc": None,
            "full_limit": 8000,
            "seed": "0x2204",
            "stats": st_hetero,
        },
        {
            "id": "v22_syn_sitelinks_large_infer",
            "family": "infer",
            "size_class": "large",
            "source_class": "synthetic_fresh",
            "cmd": "infer",
            "path": st_sitelinks["parquet_path"],
            "col": "sitelinks",
            "mode": "sitelinks_forced",
            "avsc": None,
            "full_limit": 4000,
            "seed": "0x2205",
            "stats": st_sitelinks,
        },
    ]

    for w in workloads:
        assert w["path"] not in v21_paths, f"Leakage: {w['path']} overlaps v2.1.0-cfar!"

    paired_mechanisms = [
        {
            "id": "pair_01_m1_early_map_s90_labels_infer",
            "category": "winner_large",
            "corpus": str(BENCH_DATA / "s90.parquet"),
            "col": "labels",
            "cmd": "infer",
            "mode": "labels_forced",
            "base_arm": "baseline_7b97888",
            "cand_arm": "m1_early_map_allow_empty",
            "threads": [1, 4],
            "expected_role": "constructor_and_merge_win",
        },
        {
            "id": "pair_02_m1_early_map_s90_labels_cold_pipe",
            "category": "winner_diluted",
            "corpus": str(BENCH_DATA / "s90.parquet"),
            "col": "labels",
            "cmd": "cold_pipe",
            "mode": "labels_forced",
            "base_arm": "baseline_7b97888",
            "cand_arm": "m1_early_map_allow_empty",
            "threads": [1, 4],
            "expected_role": "diluted_by_normalise_conform",
        },
        {
            "id": "pair_03_m1_forced_dag_v22_sitelinks_large_infer",
            "category": "winner_serial_merge",
            "corpus": st_sitelinks["parquet_path"],
            "col": "sitelinks",
            "cmd": "infer",
            "mode": "sitelinks_forced",
            "base_arm": "baseline_7b97888",
            "cand_arm": "m1_forced_dag_bypass",
            "threads": [1, 4],
            "expected_role": "serial_merge_win_amplified_at_4t",
        },
        {
            "id": "pair_04_m1_early_strict_fallback_r10_desc_infer",
            "category": "known_loser_fallback",
            "corpus": str(BENCH_DATA / "r10.parquet"),
            "col": "descriptions",
            "cmd": "infer",
            "mode": "descriptions_forced",
            "base_arm": "baseline_7b97888",
            "cand_arm": "m1_early_map_strict",
            "threads": [1, 4],
            "expected_role": "fallback_loss_empty_objects",
        },
        {
            "id": "pair_05_m1_early_late_incompat_fallback_infer",
            "category": "known_loser_late_fallback",
            "corpus": st_late_incompat["parquet_path"],
            "col": "labels",
            "cmd": "infer",
            "mode": "labels_forced",
            "base_arm": "baseline_7b97888",
            "cand_arm": "m1_early_map_allow_empty",
            "threads": [1, 4],
            "expected_role": "worst_case_late_fallback_loss",
        },
        {
            "id": "pair_06_m5_stream_decode_s70_claims_pipe",
            "category": "winner_decode",
            "corpus": str(BENCH_DATA / "s70.parquet"),
            "col": "claims",
            "cmd": "pipe",
            "mode": "claims_strict",
            "avsc": str(SCHEMAS_DIR / "claims.avsc"),
            "base_arm": "stock_typed_decode",
            "cand_arm": "m5_stream_decode",
            "threads": [1, 4],
            "expected_role": "parallel_decode_win_with_stage_dilution",
        },
        {
            "id": "pair_07_m5_stream_fallback_r10_claims_pipe",
            "category": "fallback_degradation",
            "corpus": str(BENCH_DATA / "r10.parquet"),
            "col": "claims",
            "cmd": "pipe",
            "mode": "claims_strict_pruned_fallback_2of16",
            "avsc": str(SCHEMAS_DIR / "claims.avsc"),
            "base_arm": "m5_stream_decode_clean",
            "cand_arm": "m5_stream_decode_fallback_2of16",
            "threads": [1, 4],
            "expected_role": "explicit_fallback_penalty_delta",
        },
        {
            "id": "pair_08_ctor_ladder_L2_vs_L4_v22_wide_infer",
            "category": "winner_constructor",
            "corpus": st_wide["ndjson_path"],
            "col": "row",
            "cmd": "ctor_ladder",
            "mode": "default_ndjson",
            "base_arm": "L4_ctor_shipped_rowstates",
            "cand_arm": "L2_ctor_in_place_summary",
            "threads": [1, 4],
            "expected_role": "constructor_win_on_wide_records",
        },
        {
            "id": "pair_09_near_tie_L2_vs_L3_v22_narrow_infer",
            "category": "near_tie_abstention",
            "corpus": st_narrow["ndjson_path"],
            "col": "row",
            "cmd": "ctor_ladder",
            "mode": "default_ndjson",
            "base_arm": "L3_ctor_flat_rowstates",
            "cand_arm": "L2_ctor_in_place_summary",
            "threads": [1, 4],
            "expected_role": "near_tie_inside_noise_band_abstain",
        },
        {
            "id": "pair_10_purge_policy_s70_claims_pipe_vs_s90_claims_infer",
            "category": "allocator_purge_contrast",
            "corpus": str(BENCH_DATA / "s70.parquet"),
            "contrast_corpus": str(BENCH_DATA / "s90.parquet"),
            "col": "claims",
            "cmd": "purge_contrast",
            "mode": "claims_strict_vs_claims_infer",
            "avsc": str(SCHEMAS_DIR / "claims.avsc"),
            "base_arm": "mimalloc_purge_default",
            "cand_arm": "mimalloc_purge_off",
            "threads": [4],
            "expected_role": "large_purge_win_on_pipe_near_zero_on_infer",
        },
    ]

    split = {
        "version": "2.2.0-split",
        "frozen_before_calibration": True,
        "base_commit": "c23c66abfd038e994072490e8e283472afb29ea4",
        "shipped_genson_commit": "7b97888a734f96d6ccd568a9b6c2d59821e59be3",
        "untouched_reserve_chunks_for_v2_2_1": ["s10.parquet", "s50.parquet", "r30.parquet"],
        "excluded_from_calibration": [
            "all v22_* workloads in this file",
            "v2.1.0-cfar val split (s30, r50, r90, pp_claims_200, b1_*)",
            "M-C2 running merge-discovery outcomes (commit 9feb432)",
        ],
        "predeclared_gates": {
            "gate_1_distillate_fidelity": {
                "exact_output_hash": True,
                "live_marks": True,
                "lackey_vs_callgrind_I_max_abs_pct": 0.5,
                "nontrivial_d1m_dlm_max_abs_pct": 2.5,
                "stratified_slice_b_per_row_max_skew_pct": 5.0,
            },
            "gate_2_individual_projectors": {
                "core_branch_probes_median_abs_pct": 10.0,
                "sampling_ladder_scale_invariance_median_abs_pct": 10.0,
                "cache_alloc_purge_probes_median_abs_pct": 15.0,
            },
            "gate_3_composed_unseen_absolute": {
                "unseen_1t_median_abs_pct_le": 15.0,
                "unseen_4t_median_abs_pct_le": 15.0,
                "unseen_2t_scale_median_abs_pct_le": 10.0,
                "unseen_4t_scale_median_abs_pct_le": 10.0,
            },
            "gate_4_paired_algorithm_deltas": {
                "outside_noise_band_ordering_accuracy_pct": 100.0,
                "known_losers_predicted_as_loss_pct": 100.0,
                "abstention_rule": "abstain (INCONCLUSIVE: MEASURE) when 95% uncertainty interval crosses zero or |pred_delta| < noise_band_pct",
            },
        },
        "workloads": workloads,
        "paired_mechanisms": paired_mechanisms,
        "extra_unseen_inputs": {
            "v22_syn_late_incompat_forced": st_late_incompat,
        },
    }

    split_path = V22_DIR / "split_v2_2.json"
    split_path.write_text(json.dumps(split, indent=2) + "\n", encoding="utf-8")

    file_hashes = {}
    for w in workloads:
        p = Path(w["path"])
        file_hashes[w["id"]] = {"path": str(p), "sha256": sha256_file(p)}
    file_hashes["v22_syn_late_incompat_forced"] = {
        "path": st_late_incompat["parquet_path"],
        "sha256": st_late_incompat["parquet_sha256"],
    }

    receipt = {
        "version": "2.2.0-split-freeze",
        "frozen_before_calibration": True,
        "split_v2_2_sha256": sha256_file(split_path),
        "workload_count": len(workloads),
        "paired_mechanism_count": len(paired_mechanisms),
        "input_file_hashes": file_hashes,
    }
    receipt_path = V22_DIR / "split_freeze_receipt.json"
    receipt_path.write_text(json.dumps(receipt, indent=2) + "\n", encoding="utf-8")
    print(f"FROZEN unseen v2.2 split: {len(workloads)} workloads, {len(paired_mechanisms)} paired mechanisms")
    print(f"  split_v2_2_sha256 = {receipt['split_v2_2_sha256']}")
    for w in workloads:
        st = w["stats"]
        print(
            f"  {w['id']:30s} [{w['family']:9s} {w['size_class']:11s}] "
            f"rows={st['rows']:7d} MB={st['bytes']/1e6:7.2f} mean={st['mean_bytes']:9.1f}B skew={st['batch_skew_max_over_mean']:.2f}"
        )


if __name__ == "__main__":
    main()
