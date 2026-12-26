#!/usr/bin/env python3
"""Measure exact prevalence and admissibility breakdown on real Wikidata corpora.

Uses identical original input bytes from /tmp/m1-crossover-data/ and repo-resident bench/data/.
Never drops empty `{}` rows silently; classifies every row and column under:
  1. Production config (wikidata-pq c757354 actual options)
  2. Strict v1 domain (forced-map + non-empty + homogeneous non-null scalar)
  3. Extended v2 domain (forced-map + homogeneous non-null scalar + empty `{}`)
  4. Record-valued breakdown (sitelinks)
  5. Nested claims breakdown (claims)
  6. Duplicate keys, inner/outer nulls, absent fields, non-objects
"""

from __future__ import annotations

import json
import sys
from collections import Counter
from pathlib import Path
from typing import Any

import polars as pl

REPO_ROOT = Path(__file__).resolve().parents[3]
DATA_ROOT = Path("/tmp/m1-crossover-data")
BENCH_DIR = DATA_ROOT / "bench-data"
OUT_JSON = REPO_ROOT / "research" / "m1_crossover" / "data" / "wikidata_prevalence_census.json"


def scalar_tag(v: Any) -> str:
    if v is None:
        return "null"
    if isinstance(v, bool):
        return "boolean"
    if isinstance(v, int):
        return "integer"
    if isinstance(v, float):
        return "number"
    if isinstance(v, str):
        return "string"
    if isinstance(v, list):
        return "array"
    if isinstance(v, dict):
        return "object"
    return "other"


def parse_with_dups(text: str) -> tuple[Any, int, int]:
    """Parse JSON while counting total duplicate keys and mixed-scalar dup keys at root."""
    dup_total = 0
    dup_mixed_scalar = 0
    dup_null = 0
    root_dups = 0

    def hook(pairs: list[tuple[str, Any]]) -> dict[str, Any]:
        nonlocal dup_total, dup_mixed_scalar, dup_null
        seen: dict[str, str] = {}
        out: dict[str, Any] = {}
        for k, v in pairs:
            t = scalar_tag(v)
            if k in seen:
                dup_total += 1
                prev = seen[k]
                if prev != t:
                    if prev == "null" or t == "null":
                        dup_null += 1
                    elif prev in ("boolean", "integer", "number", "string") and t in ("boolean", "integer", "number", "string"):
                        dup_mixed_scalar += 1
            seen[k] = t
            out[k] = v
        return out

    val = json.loads(text, object_pairs_hook=hook)
    return val, dup_total, dup_mixed_scalar


def analyze_map_column(rows: list[str | None], col_name: str, is_sitelinks: bool = False) -> dict[str, Any]:
    total_rows = len(rows)
    null_rows = 0
    empty_obj_rows = 0
    non_obj_rows = 0
    total_bytes = 0
    total_entries = 0
    distinct_keys: set[str] = set()
    value_types = Counter()
    row_class = Counter()
    dup_key_rows = 0
    dup_key_total = 0
    dup_mixed_rows = 0
    inner_null_rows = 0
    all_homogeneous_types = Counter()

    # Sitelinks-specific record stats
    sl_total_records = 0
    sl_with_url = 0
    sl_empty_badges = 0
    sl_nonempty_badges = 0
    sl_field_sets = Counter()
    sl_rows_mixed_record_shapes = 0

    # Fast duplicate check only when json might have dup keys (all rows checked cleanly)
    for raw in rows:
        if raw is None:
            null_rows += 1
            row_class["outer_null"] += 1
            continue
        b = len(raw.encode("utf-8"))
        total_bytes += b
        val, dt, dm = parse_with_dups(raw)
        if dt > 0:
            dup_key_rows += 1
            dup_key_total += dt
        if dm > 0:
            dup_mixed_rows += 1
        if not isinstance(val, dict):
            non_obj_rows += 1
            row_class["non_object"] += 1
            continue
        if not val:
            empty_obj_rows += 1
            row_class["empty_obj"] += 1
            continue
        tags = set()
        has_null = False
        row_shapes = set()
        for k, v in val.items():
            distinct_keys.add(k)
            total_entries += 1
            t = scalar_tag(v)
            value_types[t] += 1
            tags.add(t)
            if t == "null":
                has_null = True
            if is_sitelinks and t == "object":
                sl_total_records += 1
                fset = tuple(sorted(v.keys()))
                sl_field_sets[",".join(fset)] += 1
                if "url" in v:
                    sl_with_url += 1
                badges = v.get("badges")
                has_b = isinstance(badges, list) and len(badges) > 0
                if has_b:
                    sl_nonempty_badges += 1
                else:
                    sl_empty_badges += 1
                row_shapes.add((fset, has_b))
        if has_null:
            inner_null_rows += 1
        if is_sitelinks and len(row_shapes) > 1:
            sl_rows_mixed_record_shapes += 1
        if len(tags) == 1:
            only = next(iter(tags))
            if only in ("boolean", "integer", "number", "string"):
                if dm == 0:
                    row_class[f"homog_scalar:{only}"] += 1
                    all_homogeneous_types[only] += 1
                else:
                    row_class["dup_mixed_scalar"] += 1
            elif only == "null":
                row_class["homog_null"] += 1
            elif only == "array":
                row_class["homog_array"] += 1
            elif only == "object":
                row_class["homog_object"] += 1
        else:
            row_class["heterogeneous"] += 1

    # Batch-level admissibility
    non_empty_scalar_types = set(all_homogeneous_types.keys())
    has_non_scalar_or_null = any(
        k in row_class
        for k in ("outer_null", "non_object", "homog_null", "homog_array", "homog_object", "heterogeneous", "dup_mixed_scalar")
    )
    batch_strict_v1_admissible = (
        not has_non_scalar_or_null
        and empty_obj_rows == 0
        and len(non_empty_scalar_types) == 1
        and dup_mixed_rows == 0
    )
    batch_extended_v2_admissible = (
        not has_non_scalar_or_null
        and len(non_empty_scalar_types) <= 1
        and dup_mixed_rows == 0
    )

    out: dict[str, Any] = {
        "column": col_name,
        "total_rows": total_rows,
        "null_rows": null_rows,
        "non_null_rows": total_rows - null_rows,
        "empty_obj_rows": empty_obj_rows,
        "non_obj_rows": non_obj_rows,
        "total_bytes": total_bytes,
        "total_entries": total_entries,
        "distinct_keys": len(distinct_keys),
        "value_types": dict(value_types),
        "row_classes": dict(row_class),
        "dup_key_rows": dup_key_rows,
        "dup_key_total": dup_key_total,
        "dup_mixed_scalar_rows": dup_mixed_rows,
        "inner_null_rows": inner_null_rows,
        "batch_strict_v1_admissible": batch_strict_v1_admissible,
        "batch_extended_v2_admissible": batch_extended_v2_admissible,
        "strict_v1_row_frac": round(sum(all_homogeneous_types.values()) / max(total_rows, 1), 6),
        "extended_v2_row_frac": round((sum(all_homogeneous_types.values()) + empty_obj_rows) / max(total_rows, 1), 6),
        "dominant_scalar_types": dict(all_homogeneous_types),
    }
    if is_sitelinks:
        out["sitelinks_records"] = {
            "total_records": sl_total_records,
            "with_url": sl_with_url,
            "empty_badges": sl_empty_badges,
            "nonempty_badges": sl_nonempty_badges,
            "field_sets": dict(sl_field_sets),
            "rows_with_mixed_record_shapes": sl_rows_mixed_record_shapes,
        }
    return out


def analyze_claims_column(rows: list[str | None], col_name: str) -> dict[str, Any]:
    total_rows = len(rows)
    null_rows = 0
    empty_obj_rows = 0
    total_bytes = 0
    root_props = 0
    distinct_props: set[str] = set()
    total_stmts = 0
    stmts_with_qualifiers = 0
    qualifier_props = 0
    distinct_qualifier_props: set[str] = set()
    stmts_with_refs = 0
    total_refs = 0
    ref_snak_props = 0
    total_objects = 0
    total_keys = 0
    mainsnak_count = 0
    value_types_at_root = Counter()
    dup_key_total = 0

    def walk(v: Any) -> None:
        nonlocal total_objects, total_keys
        if isinstance(v, dict):
            total_objects += 1
            total_keys += len(v)
            for child in v.values():
                walk(child)
        elif isinstance(v, list):
            for child in v:
                walk(child)

    for raw in rows:
        if raw is None:
            null_rows += 1
            continue
        total_bytes += len(raw.encode("utf-8"))
        val, dt, _ = parse_with_dups(raw)
        dup_key_total += dt
        if not isinstance(val, dict):
            continue
        if not val:
            empty_obj_rows += 1
            continue
        walk(val)
        for p, stmts in val.items():
            distinct_props.add(p)
            root_props += 1
            value_types_at_root[scalar_tag(stmts)] += 1
            if isinstance(stmts, list):
                for st in stmts:
                    if not isinstance(st, dict):
                        continue
                    total_stmts += 1
                    if "mainsnak" in st:
                        mainsnak_count += 1
                    quals = st.get("qualifiers")
                    if isinstance(quals, dict) and quals:
                        stmts_with_qualifiers += 1
                        qualifier_props += len(quals)
                        distinct_qualifier_props.update(quals.keys())
                    refs = st.get("references")
                    if isinstance(refs, list) and refs:
                        stmts_with_refs += 1
                        total_refs += len(refs)
                        for ref in refs:
                            if isinstance(ref, dict) and isinstance(ref.get("snaks"), dict):
                                ref_snak_props += len(ref["snaks"])

    return {
        "column": col_name,
        "total_rows": total_rows,
        "null_rows": null_rows,
        "empty_obj_rows": empty_obj_rows,
        "total_bytes": total_bytes,
        "root_prop_entries": root_props,
        "distinct_root_props": len(distinct_props),
        "total_statements": total_stmts,
        "mainsnak_forced_record_count": mainsnak_count,
        "stmts_with_qualifiers_no_unify": stmts_with_qualifiers,
        "qualifier_prop_entries": qualifier_props,
        "distinct_qualifier_props": len(distinct_qualifier_props),
        "stmts_with_references": stmts_with_refs,
        "total_references": total_refs,
        "ref_snak_prop_entries": ref_snak_props,
        "total_objects": total_objects,
        "total_keys": total_keys,
        "dup_key_total": dup_key_total,
        "root_value_types": dict(value_types_at_root),
        "batch_strict_v1_admissible": False,
        "batch_extended_v2_admissible": False,
        "reason": "nested claims: automatic map_threshold=0, unify_maps=true, force_field_types={mainsnak:record}, no_unify={qualifiers}, force_scalar_promotion={...}",
    }


def main() -> None:
    datasets: list[tuple[str, Path, list[str]]] = [
        ("c0", BENCH_DIR / "c0.parquet", ["labels", "descriptions", "aliases", "sitelinks", "claims"]),
        ("s30", BENCH_DIR / "s30.parquet", ["labels", "descriptions", "aliases", "sitelinks", "claims"]),
        ("r50", BENCH_DIR / "r50.parquet", ["labels", "descriptions", "aliases", "sitelinks", "claims"]),
        ("r90", BENCH_DIR / "r90.parquet", ["labels", "descriptions", "aliases", "sitelinks", "claims"]),
        ("repo_labels", REPO_ROOT / "bench" / "data" / "labels.parquet", ["labels"]),
        ("repo_claims", REPO_ROOT / "bench" / "data" / "claims.parquet", ["claims"]),
        ("pp_claims_30", DATA_ROOT / "pp_claims_30.parquet", ["claims"]),
    ]

    report: dict[str, Any] = {
        "schema_version": "1.0.0",
        "provenance": {
            "baseline_master": "7b97888a734f96d6ccd568a9b6c2d59821e59be3",
            "lean_foundation_final": "69993b0e5fd0709099bc516da7bea94d6b5db0e0",
            "cost_model_ledger": "0468d61ef538aa02f0508814564f4e63ee026140",
            "wikidata_pq_production_calls": {
                "labels": "map_threshold=0 (NOT forced-map)",
                "descriptions": "map_threshold=0 (NOT forced-map)",
                "aliases": "map_threshold=0 (NOT forced-map)",
                "sitelinks_prod": "avro_schema=SITELINKS_AVRO (no inference)",
                "sitelinks_forced_cold": "force_field_types={'sitelinks':'map'} (record-valued, NOT scalar!)",
                "claims": "map_threshold=0, unify_maps=True, force_field_types={'mainsnak':'record'}, no_unify={'qualifiers'}, force_scalar_promotion={...}",
            },
        },
        "datasets": {},
    }

    for name, path, cols in datasets:
        if not path.exists():
            print(f"SKIP missing {path}", file=sys.stderr)
            continue
        schema = pl.read_parquet_schema(path)
        avail = [c for c in cols if c in schema]
        df = pl.read_parquet(path, columns=avail)
        print(f"Scanning {name} ({df.height} rows, cols={avail})...", file=sys.stderr, flush=True)
        d_out: dict[str, Any] = {"rows": df.height, "columns": {}}
        for c in avail:
            rows = df[c].to_list()
            if c == "claims":
                d_out["columns"][c] = analyze_claims_column(rows, c)
            else:
                d_out["columns"][c] = analyze_map_column(rows, c, is_sitelinks=(c == "sitelinks"))
        report["datasets"][name] = d_out

    # Summary: fraction of c0 bytes/cost in admissible subset under production vs explicit forced-map
    c0 = report["datasets"]["c0"]["columns"]
    total_c0_bytes = sum(c["total_bytes"] for c in c0.values())
    forced_scalar_bytes_v1 = sum(c["total_bytes"] for c in c0.values() if c["batch_strict_v1_admissible"])
    forced_scalar_bytes_v2 = sum(c["total_bytes"] for c in c0.values() if c["batch_extended_v2_admissible"])
    report["c0_byte_shares"] = {
        "total_json_bytes": total_c0_bytes,
        "by_column": {k: {"bytes": v["total_bytes"], "frac": round(v["total_bytes"] / total_c0_bytes, 6)} for k, v in c0.items()},
        "prod_config_early_map_admissible_bytes": 0,
        "prod_config_early_map_admissible_frac": 0.0,
        "if_forced_map_strict_v1_admissible_bytes": forced_scalar_bytes_v1,
        "if_forced_map_strict_v1_frac": round(forced_scalar_bytes_v1 / total_c0_bytes, 6),
        "if_forced_map_strict_v1_cols": [k for k, v in c0.items() if v["batch_strict_v1_admissible"]],
        "if_forced_map_strict_v1_note": "c0 labels has 0 empty {} rows (strict v1 admissible if forced); c0 descriptions has 4 empty {} rows (rejected by strict v1). Across r50, BOTH labels (4 empty) and descriptions (741 empty) are rejected by strict v1.",
        "if_forced_map_extended_v2_admissible_bytes": forced_scalar_bytes_v2,
        "if_forced_map_extended_v2_frac": round(forced_scalar_bytes_v2 / total_c0_bytes, 6),
        "if_forced_map_extended_v2_cols": [k for k, v in c0.items() if v["batch_extended_v2_admissible"]],
    }

    OUT_JSON.parent.mkdir(parents=True, exist_ok=True)
    OUT_JSON.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    print(f"Wrote {OUT_JSON}")


if __name__ == "__main__":
    main()
