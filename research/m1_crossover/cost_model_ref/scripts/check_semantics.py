#!/usr/bin/env python3
"""Pin the exact executable semantics boundary of polars-genson master (7b97888).

Tests and hashes:
- JSON Schema & Avro Schema exact bytes (key/keyword order preserved)
- Field order, required sets, null vs absent, null struct vs struct of nulls
- empty_as_null=True vs False
- Duplicate keys (first position, last value) & escaped keys (\\u0061 == a)
- Mixed scalars / records / lists & numeric boundaries (i64::MAX, u64::MAX, i64::MIN, 1e308)
- Forced maps, forced parent records, no_unify
- prune recording & order
- extract_invariants ordering & invariance-violation error
- Invalid JSON inputs (bad syntax, trailing tokens, depth 128, lone surrogate, control char, empty)

Usage:
  check_semantics.py --write <out.json>   # capture oracle baseline
  check_semantics.py --verify <in.json>   # assert exact match against pinned oracle
"""

from __future__ import annotations

import argparse
import hashlib
import json
import sys
import tempfile
from pathlib import Path

import polars as pl
import polars_genson as pg


def h(obj: object) -> str:
    if isinstance(obj, bytes):
        data = obj
    elif isinstance(obj, str):
        data = obj.encode("utf-8")
    else:
        data = json.dumps(obj, sort_keys=False, separators=(",", ":")).encode("utf-8")
    return hashlib.sha256(data).hexdigest()[:16]


def run_suite() -> dict:
    out: dict = {"version": "1.0.0", "baseline_commit": "7b97888a734f96d6ccd568a9b6c2d59821e59be3", "cases": {}}

    def rec(name: str, val: object) -> None:
        out["cases"][name] = val

    # 1. Field & keyword order preservation
    df_order = pl.DataFrame({"j": ['{"z":1,"a":"x","m":true}', '{"a":"y","b":2,"z":3}']})
    s_order = df_order.genson.infer_json_schema("j", ndjson=True)
    rec("field_keyword_order", {
        "schema": s_order,
        "hash": h(s_order),
        "top_keys": list(s_order.keys()),
        "prop_keys": list(s_order["properties"].keys()),
        "required": s_order.get("required"),
    })

    # 2. Null vs absence & empty_as_null
    df_null = pl.DataFrame({"j": ['{"a":{"x":1},"b":[]}', '{"a":null,"b":[1]}', '{}']})
    s_null = df_null.genson.infer_json_schema("j", ndjson=True, avro=True)
    n_true = df_null.genson.normalise_json("j", ndjson=True, empty_as_null=True, decode=False).to_list()
    n_false = df_null.genson.normalise_json("j", ndjson=True, empty_as_null=False, decode=False).to_list()
    n_typed_t = df_null.genson.normalise_json("j", ndjson=True, empty_as_null=True, decode=True).to_dicts()
    n_typed_f = df_null.genson.normalise_json("j", ndjson=True, empty_as_null=False, decode=True).to_dicts()
    rec("null_and_empty", {
        "avro_hash": h(s_null),
        "norm_text_empty_null": n_true,
        "norm_text_empty_keep": n_false,
        "norm_typed_empty_null": n_typed_t,
        "norm_typed_empty_keep": n_typed_f,
    })

    # 3. Duplicate keys (first position, last value) & escaped keys
    df_dup = pl.DataFrame({"j": ['{"a":1,"b":"x","a":"last"}', '{"\\u0061":2,"b":"y"}']})
    s_dup = df_dup.genson.infer_json_schema("j", ndjson=True)
    n_dup = df_dup.genson.normalise_json("j", ndjson=True, decode=False).to_list()
    rec("dup_and_escaped_keys", {
        "schema_hash": h(s_dup),
        "prop_keys": list(s_dup["properties"].keys()),
        "norm_text": n_dup,
    })

    # 4. Mixed scalars / records / lists & numeric boundaries
    i64_max = (1 << 63) - 1
    i64_min = -(1 << 63)
    u64_max = (1 << 64) - 1
    df_mix = pl.DataFrame({
        "j": [
            f'{{"n":{i64_max},"m":1,"p":{{"k":1}}}}',
            f'{{"n":{u64_max},"m":"str","p":42}}',
            f'{{"n":{i64_min},"m":true,"p":[1,"a"]}}',
            '{"n":1.5,"m":null,"p":{}}',
        ]
    })
    s_mix = df_mix.genson.infer_json_schema("j", ndjson=True, avro=True)
    n_mix = df_mix.genson.normalise_json("j", ndjson=True, decode=False).to_list()
    rec("mixed_and_numeric_bounds", {
        "avro_hash": h(s_mix),
        "norm_text": n_mix,
    })

    # 5. Forced maps, forced parent records, no_unify
    df_force = pl.DataFrame({
        "j": [
            '{"m":{"k1":{"a":1},"k2":{"a":2,"b":"x"}},"q":{"P1":{"v":1},"P2":{"v":"s"}}}',
            '{"m":{"k3":{"a":3}},"q":{"P1":{"v":2},"P3":{"w":true}}}',
        ]
    })
    s_force = df_force.genson.infer_json_schema(
        "j", ndjson=True, map_threshold=0, unify_maps=True,
        force_field_types={"m": "map"}, no_unify={"q"}, avro=True,
    )
    rec("forced_and_no_unify", {"avro_hash": h(s_force), "avro": s_force})

    # 6. extract_invariants ordering & non-invariance error, plus prune
    with tempfile.TemporaryDirectory() as td:
        p = Path(td) / "ext.parquet"
        out_p = Path(td) / "out.parquet"
        lk_p = Path(td) / "lookup.parquet"
        pr_p = Path(td) / "pruned.parquet"
        pl.DataFrame({
            "id": ["Q1", "Q2"],
            "c": [
                '{"items":[{"id":"E1","labels":{"en":"one"},"val":1},{"id":"E2","bad":true}]}',
                '{"items":[{"id":"E1","labels":{"en":"one"},"val":2}]}',
            ],
        }).write_parquet(p)
        pg.normalise_from_parquet(
            p, column="c", output_path=out_p, ndjson=True, typed=True,
            keep_columns=["id"],
            extract_invariants={"labels": "id"}, lookup_output_path=lk_p,
            prune=["bad"], prune_output_path=pr_p,
        )
        lk = pl.read_parquet(lk_p).to_dicts()
        pr = pl.read_parquet(pr_p).to_dicts()
        res_rows = pl.read_parquet(out_p).to_dicts()
        rec("extract_and_prune", {
            "lookup": lk,
            "pruned_count": len(pr),
            "pruned_paths": [r["path"] for r in pr],
            "rows_hash": h(str(res_rows)),
        })

        # Invariance violation must raise ValueError
        p_bad = Path(td) / "ext_bad.parquet"
        pl.DataFrame({
            "c": [
                '{"id":"E1","labels":{"en":"one"}}',
                '{"id":"E1","labels":{"en":"TWO"}}',
            ]
        }).write_parquet(p_bad)
        err_msg = None
        try:
            pg.normalise_from_parquet(
                p_bad, column="c", output_path=out_p, ndjson=True, typed=True,
                extract_invariants={"labels": "id"}, lookup_output_path=lk_p,
            )
        except Exception as e:
            err_msg = f"{type(e).__name__}: {e}"
        rec("extract_non_invariant_error", {"error": err_msg})

    # 7. Invalid JSON input error signatures
    invalid_cases = {
        "empty_input": [],
        "bad_syntax": ['{bad json}'],
        "trailing_tokens": ['{"a":1} trailing'],
        "depth_128": ["[" * 128 + "]" * 128],
        "lone_surrogate": ['{"a":"\\uD800"}'],
        "control_char": ['{"a":"raw\x01ctrl"}'],
    }
    inv_out = {}
    for cname, rows in invalid_cases.items():
        try:
            if not rows:
                df = pl.DataFrame({"j": pl.Series([], dtype=pl.String)})
            else:
                df = pl.DataFrame({"j": rows})
            df.genson.infer_json_schema("j", ndjson=True)
            inv_out[cname] = {"ok": True}
        except Exception as e:
            inv_out[cname] = {"ok": False, "exc": type(e).__name__, "msg_prefix": str(e)[:80]}
    rec("invalid_inputs", inv_out)

    # 8. Invalid JSON row in normalise_json: cold inference errors; explicit schema emits null
    df_inv_norm = pl.DataFrame({"j": ['{"a":1}', '{broken', '{"a":2}']})
    cold_err = None
    try:
        df_inv_norm.genson.normalise_json("j", ndjson=True, decode=False)
    except Exception as e:
        cold_err = f"{type(e).__name__}: {str(e)[:80]}"
    s_a = {"type": "record", "name": "document", "namespace": "genson", "fields": [{"name": "a", "type": ["null", "long"]}]}
    rec("invalid_norm_row", {
        "cold_error": cold_err,
        "text_with_schema": df_inv_norm.genson.normalise_json("j", ndjson=True, avro_schema=s_a, decode=False).to_list(),
        "typed_with_schema": df_inv_norm.genson.normalise_json("j", ndjson=True, avro_schema=s_a, decode=True).to_dicts(),
    })

    # 9. Parallel vs fallback consistency (braces inside strings with delimiter=None)
    df_brace = pl.DataFrame({"j": [f'{{"msg":"{{a:{i}}}","x":{i}}}' for i in range(25)]})
    s_brace_nd = df_brace.genson.infer_json_schema("j", ndjson=True)
    s_brace_nodelim = df_brace.genson.infer_json_schema("j", ndjson=False)
    rec("brace_in_string_no_delim", {
        "ndjson_hash": h(s_brace_nd),
        "nodelim_hash": h(s_brace_nodelim),
    })

    return out


def main() -> None:
    ap = argparse.ArgumentParser()
    g = ap.add_mutually_exclusive_group(required=True)
    g.add_argument("--write", type=Path)
    g.add_argument("--verify", type=Path)
    args = ap.parse_args()

    res = run_suite()
    if args.write:
        args.write.write_text(json.dumps(res, indent=2) + "\n", encoding="utf-8")
        print(f"Wrote semantics oracle: {args.write} ({len(res['cases'])} cases)")
    else:
        pinned = json.loads(args.verify.read_text(encoding="utf-8"))
        mismatches = []
        for k, expected in pinned["cases"].items():
            got = res["cases"].get(k)
            if got != expected:
                mismatches.append((k, expected, got))
        if mismatches:
            print(f"FAIL: {len(mismatches)} semantic mismatches!", file=sys.stderr)
            for k, e, g_val in mismatches:
                print(f"  - {k}:\n    expected={e}\n    got={g_val}", file=sys.stderr)
            sys.exit(1)
        print(f"PASS: all {len(pinned['cases'])} semantic boundary cases match {args.verify}")


if __name__ == "__main__":
    main()
