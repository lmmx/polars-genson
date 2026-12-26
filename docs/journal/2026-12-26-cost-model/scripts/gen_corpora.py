#!/usr/bin/env python3
"""Deterministic corpus generator for Perf Swarm 5.

Generates independent synthetic JSON/NDJSON/array corpora into /tmp/perf-swarm-5-data/synth/
and writes corpora_manifest.json (with exact seeds, row counts, byte sizes, skew stats,
and calibration vs blind-held-out split) without touching any repo datasets.
"""

from __future__ import annotations

import hashlib
import json
import math
import random
from pathlib import Path
from typing import Any

import polars as pl

DATA_ROOT = Path("/tmp/perf-swarm-5-data")
BENCH_DATA = DATA_ROOT / "bench-data"
SYNTH_DIR = DATA_ROOT / "synth"
MANIFEST_OUT = (
    Path(__file__).resolve().parent.parent / "corpora_manifest.json"
)
REPO_ROOT = Path(__file__).resolve().parents[4]

LANGUAGES = [
    "en", "fr", "de", "es", "it", "nl", "pl", "ru", "ja", "zh",
    "pt", "sv", "uk", "ca", "cs", "fi", "hu", "ko", "ar", "he",
    "id", "ro", "tr", "vi", "fa", "da", "nb", "el", "bg", "sr",
    "en-gb", "zh-hant", "zh-hans", "pt-br", "eo", "la", "cy", "ga", "eu", "gl",
]


class XorShift64:
    """Exact match to genson-core/examples/scorecard.rs Rng."""

    def __init__(self, seed: int) -> None:
        self.s = seed & 0xFFFFFFFFFFFFFFFF

    def below(self, n: int) -> int:
        s = self.s
        s ^= (s << 13) & 0xFFFFFFFFFFFFFFFF
        s ^= s >> 7
        s ^= (s << 17) & 0xFFFFFFFFFFFFFFFF
        self.s = s
        return s % n

    def chance(self, n: int) -> bool:
        return self.below(n) == 0

    def one(self, items: list[str]) -> str:
        return items[self.below(len(items))]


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
    total = sum(lens)
    mean = total / n if n else 0.0
    # 4-thread chunk skew proxy (16 batches = 4 * 4)
    n_batches = min(16, max(1, n))
    bsize = math.ceil(n / n_batches) if n else 1
    batch_bytes = [sum(lens[i : i + bsize]) for i in range(0, n, bsize)] or [0]
    mean_b = sum(batch_bytes) / len(batch_bytes) if batch_bytes else 1.0
    return {
        "rows": n,
        "bytes": total,
        "mean_bytes": round(mean, 1),
        "p50_bytes": lens_sorted[n // 2] if n else 0,
        "p99_bytes": lens_sorted[min(n - 1, int(n * 0.99))] if n else 0,
        "max_bytes": lens_sorted[-1] if n else 0,
        "batch_skew_max_over_mean": round(max(batch_bytes) / mean_b, 4) if mean_b else 1.0,
    }


def gen_narrow(n: int = 100_000, seed: int = 0x5101) -> list[str]:
    rng = XorShift64(seed)
    tags_pool = ['"a"', '"b"', '"c"', '"d"']
    srcs = ["web", "app"]
    out = []
    for i in range(n):
        score = f"{rng.below(9)}.5" if rng.chance(3) else str(rng.below(9))
        ntags = rng.below(4)
        tags = ",".join(rng.one(tags_pool) for _ in range(ntags))
        extra = ',"extra":null' if rng.chance(5) else ""
        active = "true" if rng.chance(2) else "false"
        out.append(
            f'{{"id":{i},"name":"user{i}","active":{active},"score":{score},'
            f'"tags":[{tags}],"meta":{{"source":"{rng.one(srcs)}","v":{1 + rng.below(3)}{extra}}}}}'
        )
    return out


def gen_wide_record(n: int = 2_000, width: int = 120, seed: int = 0x5102) -> list[str]:
    rng = random.Random(seed)
    keys = [f"field_{k:03d}" for k in range(width)]
    out = []
    for i in range(n):
        obj: dict[str, Any] = {}
        for k_idx, k in enumerate(keys):
            # 15% absent to stress lazy null padding + required intersection
            if k_idx >= 5 and rng.random() < 0.15:
                continue
            mod = k_idx % 4
            if mod == 0:
                obj[k] = f"val_{i % 500}_{k_idx}"
            elif mod == 1:
                obj[k] = i * 7 + k_idx
            elif mod == 2:
                obj[k] = round((i % 100) * 0.125 + k_idx * 0.5, 4)
            else:
                obj[k] = (i + k_idx) % 2 == 0
        out.append(json.dumps(obj, separators=(",", ":")))
    return out


def gen_deep_escaped(n: int = 2_000, depth: int = 10, seed: int = 0x5103) -> list[str]:
    rng = random.Random(seed)
    escapes = ['line\\nbreak', 'quote\\"here', 'slash\\\\path', 'uni\\u00e9\\u4e2d', 'tab\\tval']
    out = []
    for i in range(n):
        esc_key = f"k\\u004{i % 6}" if i % 4 == 0 else f"k{i % 6}"
        leaf_s = f'"{rng.choice(escapes)}_{i % 97}"'
        node = (
            f'{{"{esc_key}":{leaf_s},"plain":"abc_{i % 50}",'
            f'"arr":["{rng.choice(escapes)}",{i % 1000}]}}'
        )
        for d in range(depth):
            if d % 2 == 0:
                node = f'{{"lvl{d}":{node},"tag{d}":"t\\"{d}\\"{i % 7}"}}'
            else:
                node = f'{{"list{d}":[{node},{{"lvl{d}":null,"n":{i % 50}}}]}}'
        out.append(node)
    return out


def gen_hetero_unions(n: int = 5_000, seed: int = 0x5104) -> list[str]:
    rng = random.Random(seed)
    out = []
    for i in range(n):
        # Mix scalar kinds, int/float, null, empty record, array/scalar/object
        m_val: Any
        r = i % 6
        if r == 0:
            m_val = i
        elif r == 1:
            m_val = i + 0.5
        elif r == 2:
            m_val = f"s{i % 20}"
        elif r == 3:
            m_val = True
        elif r == 4:
            m_val = {"nested_a": i, "nested_b": f"b{i % 5}"}
        else:
            m_val = None

        rec_or_arr: Any
        ra = i % 5
        if ra == 0:
            rec_or_arr = [1, 2, "x"]
        elif ra == 1:
            rec_or_arr = {"x": rng.randint(0, 100), "y": "ok"}
        elif ra == 2:
            rec_or_arr = []
        elif ra == 3:
            rec_or_arr = 42
        else:
            rec_or_arr = None

        obj: dict[str, Any] = {
            "id": i,
            "mixed": m_val,
            "num": (i if i % 2 == 0 else i * 0.25),
            "poly": rec_or_arr,
        }
        if i % 3 != 0:
            obj["opt_str"] = f"opt_{i % 30}"
        if i % 4 == 0:
            obj["big"] = (1 << 63) + (i % 1000)  # > i64::MAX -> number
        if i % 7 == 0:
            obj["empty_obj"] = {}
        out.append(json.dumps(obj, separators=(",", ":")))
    return out


def gen_array_and_fallback(n: int = 4_000, seed: int = 0x5105) -> list[str]:
    """Rows containing braces inside strings (triggers fallback when delimiter=None)
    and long mixed lists (>= 10 items with both object and list, triggering LONG_LIST fallback)."""
    rng = random.Random(seed)
    out = []
    for i in range(n):
        msg = f"template {{user_{i % 50}}} => {{status: {rng.choice([200, 404, 500])}}}"
        payload = {"code": i % 50, "msg": msg, "latency_ms": round(rng.uniform(0.5, 250.0), 3)}
        if i % 10 == 0:
            items: list[Any] = [{"a": k} for k in range(6)] + [[k] for k in range(6)]
            payload["mixed_long"] = items
        if i % 3 == 0:
            payload["extra"] = f"val_{i % 11}"
        out.append(json.dumps(payload, separators=(",", ":")))
    return out


def gen_events(n: int = 20_000, seed: int = 0x2545F4914F6CDD1D ^ 6) -> list[str]:
    rng = XorShift64(seed)
    kinds = [
        "PushEvent", "IssuesEvent", "PullRequestEvent", "WatchEvent",
        "ForkEvent", "IssueCommentEvent", "CreateEvent",
    ]
    out = []
    for i in range(n):
        kind = rng.one(kinds)

        def user() -> str:
            uid = rng.below(10_000_000)
            extra = ',"display_name":"d"' if rng.chance(5) else ""
            sa = "true" if rng.chance(50) else "false"
            return f'{{"id":{uid},"login":"user{uid % 5000}","site_admin":{sa}{extra}}}'

        actor = user()
        hdr = (
            f'{{"id":"{10_000_000_000 + i}","type":"{kind}","actor":{actor},'
            f'"repo":{{"id":{rng.below(100_000_000)},"name":"org{rng.below(500)}/repo{rng.below(500)}"}},'
            f'"payload":'
        )
        if kind == "PushEvent":
            nc = rng.below(4)
            commits = ",".join(
                f'{{"sha":"{rng.below(1 << 64):016x}","author":{{"name":"a","email":"e"}},'
                f'"message":"m","distinct":{"true" if rng.chance(9) else "false"}}}'
                for _ in range(nc)
            )
            payload = (
                f'{{"push_id":{rng.below(1 << 40)},"size":{nc},"ref":"refs/heads/main",'
                f'"commits":[{commits}]}}'
            )
        elif kind in ("IssuesEvent", "IssueCommentEvent", "PullRequestEvent"):
            nl = rng.below(3)
            labels = ",".join(
                f'{{"name":"l{rng.below(20)}","color":"c"}}' for _ in range(nl)
            )
            closed = '"2026-01-02T03:04:05Z"' if rng.chance(2) else "null"
            state = rng.one(["open", "closed"])
            issue = (
                f'{{"number":{rng.below(10_000)},"title":"t","state":"{state}",'
                f'"labels":[{labels}],"user":{user()},"comments":{rng.below(50)},"closed_at":{closed}}}'
            )
            key = "pull_request" if kind == "PullRequestEvent" else "issue"
            comment = (
                f',"comment":{{"id":{rng.below(1 << 30)},"body":"b","user":{user()}}}'
                if kind == "IssueCommentEvent"
                else ""
            )
            action = rng.one(["opened", "closed", "reopened"])
            payload = f'{{"action":"{action}","{key}":{issue}{comment}}}'
        elif kind == "ForkEvent":
            payload = f'{{"forkee":{{"id":{rng.below(1 << 30)},"full_name":"f","public":true}}}}'
        elif kind == "CreateEvent":
            payload = (
                f'{{"ref":"v{rng.below(9)}","ref_type":"{rng.one(["tag", "branch"])}",'
                f'"master_branch":"main"}}'
            )
        else:
            payload = '{"action":"started"}'
        org = (
            f',"org":{{"id":{rng.below(1 << 20)},"login":"org{rng.below(500)}"}}'
            if rng.chance(3)
            else ""
        )
        pub = "false" if rng.chance(30) else "true"
        out.append(f'{hdr}{payload},"public":{pub},"created_at":"2026-03-10T13:00:00Z"{org}}}')
    return out


def gen_api_logs(n: int = 8_000, seed: int = 0x6201) -> list[str]:
    """Held-out API logs (sparse optional fields, escaped URLs, mixed ints/floats, braces in text)."""
    rng = random.Random(seed)
    endpoints = ["/v1/items/{id}", "/v2/search", "/v1/users/{uid}/profile", "/healthz", "/v2/batch"]
    methods = ["GET", "POST", "PUT", "DELETE"]
    out = []
    for i in range(n):
        obj: dict[str, Any] = {
            "ts": f"2026-12-26T{i % 24:02d}:{i % 60:02d}:{(i * 7) % 60:02d}Z",
            "method": rng.choice(methods),
            "path": rng.choice(endpoints) + f"?q=a\\b&k={i % 200}",
            "status": rng.choice([200, 200, 200, 201, 400, 404, 500]),
            "dur_ms": rng.randint(1, 500) if i % 2 == 0 else round(rng.uniform(0.1, 900.0), 3),
        }
        if rng.random() < 0.4:
            obj["trace_id"] = f"{i * 2654435761 % (1 << 64):016x}"
        if rng.random() < 0.25:
            obj["headers"] = {"ua": f"bot/{rng.randint(1,5)}", "enc": "gzip"}
        if rng.random() < 0.15:
            obj["err"] = {"code": rng.choice(["TIMEOUT", "BAD_REQ"]), "detail": f"bad {{token}} at {i}"}
        if rng.random() < 0.3:
            obj["bytes_out"] = rng.randint(0, 100_000)
        if rng.random() < 0.1:
            obj["retries"] = None
        out.append(json.dumps(obj, separators=(",", ":")))
    return out


def gen_adversarial_map_churn(n: int = 1_500, seed: int = 0x6202) -> list[str]:
    """Held-out out-of-distribution stress test: high-cardinality dynamic keys, low shape reuse, skewed lengths."""
    rng = random.Random(seed)
    out = []
    for i in range(n):
        # Heavy tail row sizes: 5% huge rows (200-500 dynamic keys), 95% small (5-25 keys)
        k_count = rng.randint(200, 500) if i % 20 == 0 else rng.randint(5, 25)
        dyn: dict[str, Any] = {}
        for _ in range(k_count):
            key = f"d_{rng.randint(0, 4000)}"
            dyn[key] = {"v": rng.randint(0, 1000), "s": f"x{rng.randint(0, 50)}"}
        obj = {"id": i, "dyn": dyn}
        out.append(json.dumps(obj, separators=(",", ":")))
    return out


def write_ndjson_and_parquet(name: str, rows: list[str], col: str = "row") -> dict[str, Any]:
    ndjson_path = SYNTH_DIR / f"{name}.ndjson"
    pq_path = SYNTH_DIR / f"{name}.parquet"
    ndjson_path.write_text("\n".join(rows) + "\n", encoding="utf-8")
    pl.DataFrame({col: rows}).write_parquet(pq_path)
    info = row_stats(rows)
    info.update(
        {
            "ndjson_path": str(ndjson_path),
            "parquet_path": str(pq_path),
            "column": col,
            "file_bytes": pq_path.stat().st_size,
            "ndjson_sha256": sha256_file(ndjson_path),
        }
    )
    return info


def main() -> None:
    SYNTH_DIR.mkdir(parents=True, exist_ok=True)
    # Prepare real philippesaade claims slice (first 200 rows from claims_fixture_x30.jsonl)
    x30 = REPO_ROOT / "genson-cli/tests/data/claims_fixture_x30.jsonl"
    x30_lines = [l for l in x30.read_text(encoding="utf-8").splitlines() if l.strip()]
    pp_claims_rows = x30_lines[:200]
    pp_claims_pq = SYNTH_DIR / "pp_claims_200.parquet"
    pp_claims_ndjson = SYNTH_DIR / "pp_claims_200.ndjson"
    pp_claims_ndjson.write_text("\n".join(pp_claims_rows) + "\n", encoding="utf-8")
    pl.DataFrame({"id": [f"Q{i}" for i in range(len(pp_claims_rows))], "claims": pp_claims_rows}).write_parquet(pp_claims_pq)

    # Also write outer JSON array version for cal_syn_array_and_fallback and ho_api_logs_json_array
    arr_rows = gen_array_and_fallback()
    arr_info = write_ndjson_and_parquet("cal_syn_array_and_fallback", arr_rows)
    arr_blob = SYNTH_DIR / "cal_syn_array_and_fallback.array.json"
    arr_blob.write_text("[" + ",".join(arr_rows) + "]\n", encoding="utf-8")
    arr_info["array_json_path"] = str(arr_blob)
    arr_info["array_json_bytes"] = arr_blob.stat().st_size

    api_rows = gen_api_logs()
    api_info = write_ndjson_and_parquet("ho_api_logs_json_array", api_rows)
    api_blob = SYNTH_DIR / "ho_api_logs_json_array.array.json"
    api_blob.write_text("[" + ",".join(api_rows) + "]\n", encoding="utf-8")
    api_info["array_json_path"] = str(api_blob)
    api_info["array_json_bytes"] = api_blob.stat().st_size

    # Verify bench-data SHA256SUMS
    sums = {}
    for line in (BENCH_DATA / "SHA256SUMS").read_text().splitlines():
        digest, fname = line.split()
        sums[fname] = digest

    def wd_entry(chunk: str, col: str, split: str, cg_rows: int, mode: str) -> dict[str, Any]:
        p = BENCH_DATA / f"{chunk}.parquet"
        df = pl.read_parquet(p, columns=[col])
        rows = df[col].drop_nulls().to_list()
        st = row_stats(rows)
        st.update(
            {
                "split": split,
                "source": f"lmmx/wikidata-pq@bench-data/{chunk}.parquet",
                "sha256": sums[f"{chunk}.parquet"],
                "verified_sha256": sha256_file(p),
                "parquet_path": str(p),
                "column": col,
                "mode": mode,
                "callgrind_rows": cg_rows,
            }
        )
        assert st["sha256"] == st["verified_sha256"], f"SHA mismatch for {chunk}"
        return st

    manifest = {
        "schema_version": "1.0.0",
        "data_root": str(DATA_ROOT),
        "calibration": {
            "cal_wd_c0_claims_strict": wd_entry("c0", "claims", "calibration", 200, "claims_strict"),
            "cal_wd_c0_claims_infer": wd_entry("c0", "claims", "calibration", 200, "claims_infer"),
            "cal_wd_c0_labels": wd_entry("c0", "labels", "calibration", 1000, "map_labels"),
            "cal_wd_c0_aliases": wd_entry("c0", "aliases", "calibration", 1000, "map_aliases"),
            "cal_wd_c0_sitelinks": wd_entry("c0", "sitelinks", "calibration", 500, "sitelinks"),
            "cal_wd_pp_claims": {
                **row_stats(pp_claims_rows),
                "split": "calibration",
                "source": "genson-cli/tests/data/claims_fixture_x30.jsonl[:200]",
                "ndjson_path": str(pp_claims_ndjson),
                "parquet_path": str(pp_claims_pq),
                "column": "claims",
                "mode": "pp_claims_extract_infer",
                "callgrind_rows": 50,
            },
            "cal_syn_narrow_ndjson": {
                **write_ndjson_and_parquet("cal_syn_narrow_ndjson", gen_narrow()),
                "split": "calibration",
                "seed": "0x5101",
                "mode": "default_ndjson",
                "callgrind_rows": 10000,
            },
            "cal_syn_wide_record": {
                **write_ndjson_and_parquet("cal_syn_wide_record", gen_wide_record()),
                "split": "calibration",
                "seed": "0x5102",
                "mode": "default_ndjson",
                "callgrind_rows": 500,
            },
            "cal_syn_deep_escaped": {
                **write_ndjson_and_parquet("cal_syn_deep_escaped", gen_deep_escaped()),
                "split": "calibration",
                "seed": "0x5103",
                "mode": "default_ndjson",
                "callgrind_rows": 500,
            },
            "cal_syn_hetero_unions": {
                **write_ndjson_and_parquet("cal_syn_hetero_unions", gen_hetero_unions()),
                "split": "calibration",
                "seed": "0x5104",
                "mode": "hetero_avro",
                "callgrind_rows": 1500,
            },
            "cal_syn_array_and_fallback": {
                **arr_info,
                "split": "calibration",
                "seed": "0x5105",
                "mode": "fallback_no_delim",
                "callgrind_rows": 1000,
            },
        },
        "heldout": {
            "ho_wd_s30_claims": wd_entry("s30", "claims", "heldout", 200, "claims_strict_and_infer"),
            "ho_wd_r50_claims_and_desc": wd_entry("r50", "claims", "heldout", 500, "claims_infer"),
            "ho_wd_r50_desc": wd_entry("r50", "descriptions", "heldout", 1000, "map_descriptions"),
            "ho_wd_r90_sitelinks": wd_entry("r90", "sitelinks", "heldout", 500, "sitelinks"),
            "ho_wd_r90_aliases": wd_entry("r90", "aliases", "heldout", 500, "map_aliases"),
            "ho_github_events_and_usual": {
                **write_ndjson_and_parquet("ho_github_events_and_usual", gen_events()),
                "split": "heldout",
                "seed": "0x2545f4914f6cdd1b",
                "mode": "events_and_forced_map",
                "callgrind_rows": 5000,
            },
            "ho_api_logs_json_array": {
                **api_info,
                "split": "heldout",
                "seed": "0x6201",
                "mode": "fallback_no_delim",
                "callgrind_rows": 2000,
            },
            "ho_adversarial_map_churn": {
                **write_ndjson_and_parquet("ho_adversarial_map_churn", gen_adversarial_map_churn()),
                "split": "heldout",
                "seed": "0x6202",
                "mode": "unify_maps_high_churn",
                "callgrind_rows": 300,
            },
        },
    }

    MANIFEST_OUT.write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
    print(f"Wrote {MANIFEST_OUT}")
    for split in ("calibration", "heldout"):
        print(f"=== {split} ===")
        for k, v in manifest[split].items():
            print(f"  {k:30s} rows={v['rows']:7d} bytes={v['bytes']:11d} skew={v['batch_skew_max_over_mean']:.2f}")


if __name__ == "__main__":
    main()
