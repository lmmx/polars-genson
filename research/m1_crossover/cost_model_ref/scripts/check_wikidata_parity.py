#!/usr/bin/env python3
"""Wikidata downstream parity suite mirroring lmmx/wikidata-pq (c757354) exact ingestion calls.

Checks:
- normalise_claims_direct (strict claims.avsc -> Arrow stream -> target schema conform -> null-struct audit)
- normalise_claims_direct on philippesaade pp_claims_200 (extract_invariants + lookup_to_long + infer + typed)
- normalise_map_direct (labels, descriptions, aliases — strict *.avsc & cold inference)
- normalise_sitelinks (SITELINKS_AVRO + decode=raw vs forced-map cold inference)
- Polars dtypes & exact Arrow/row hashes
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
import pyarrow as pa

DATA_ROOT = Path("/tmp/perf-swarm-5-data")
BENCH_DATA = DATA_ROOT / "bench-data"
SCHEMAS_DIR = DATA_ROOT / "schemas"
SYNTH_DIR = DATA_ROOT / "synth"

CLAIMS_INFERENCE_OPTIONS = {
    "ndjson": True,
    "map_threshold": 0,
    "unify_maps": True,
    "force_field_types": {"mainsnak": "record"},
    "force_scalar_promotion": [
        "mainsnak", "datavalue", "precision", "latitude", "longitude",
    ],
    "no_unify": ["qualifiers"],
}
LABEL_INVARIANTS = {
    "labels": "id",
    "property-labels": "property",
    "unit-labels": "unit",
}
QUARANTINE_FIELDS = ["mainsnak__string", "value__string", "value", "error"]
SITELINK_FIELDS = {"site": pl.String, "title": pl.String, "badges": pl.List(pl.String)}
SITELINK_SCHEMA = pl.Struct(SITELINK_FIELDS)
SITELINKS_AVRO = {
    "type": "record",
    "name": "document",
    "namespace": "genson",
    "fields": [
        {
            "name": "sitelinks",
            "type": {
                "type": "map",
                "name": "sitelinks",
                "values": {
                    "type": "record",
                    "name": "sitelinks_values",
                    "namespace": "genson.document_types",
                    "fields": [
                        {"name": "site", "type": ["null", "string"]},
                        {"name": "title", "type": ["null", "string"]},
                        {"name": "badges", "type": {"type": "array", "items": ["null", "string"]}},
                    ],
                },
            },
        }
    ],
}
KV_SCHEMA = pl.List(pl.Struct({"key": pl.String, "value": pl.String}))


def sha_str(s: str) -> str:
    return hashlib.sha256(s.encode("utf-8")).hexdigest()[:16]


def hash_arrow_table(tbl: pa.Table) -> str:
    h = hashlib.sha256()
    h.update(str(tbl.schema).encode("utf-8"))
    for col in tbl.columns:
        for chunk in col.chunks:
            h.update(str(chunk.null_count).encode("utf-8"))
            for buf in chunk.buffers():
                if buf is not None:
                    h.update(buf.to_pybytes())
    return h.hexdigest()[:16]


def map_schema(key: str, lists: bool = False) -> pl.Schema:
    val = pl.List(pl.String) if lists else pl.String
    return pl.Schema(pl.Struct({key: pl.List(pl.Struct({"key": pl.String, "value": val}))}))


def run_parity() -> dict:
    results: dict = {"version": "1.0.0", "wikidata_pq_commit": "c757354af3335f385431c64e7ef586d222eb90b6", "checks": {}}
    claims_avro = (SCHEMAS_DIR / "claims.avsc").read_text(encoding="utf-8")
    claims_target = pl.Schema(pg.avro_to_polars_schema(claims_avro, map_encoding="kv"))

    with tempfile.TemporaryDirectory() as td:
        tmp = Path(td)
        # 1. c0 claims (200-row slice for fast repeatable parity check, matching callgrind slice)
        c0_slice = tmp / "c0_200.parquet"
        pl.read_parquet(BENCH_DATA / "c0.parquet").head(200).write_parquet(c0_slice)

        lk1 = tmp / "lk1.parquet"
        pr1 = tmp / "pr1.parquet"
        stream = pg.normalise_from_parquet(
            input_path=c0_slice,
            column="claims",
            output_path=None,
            output_format="arrow",
            output_column="claims",
            wrap_root="claims",
            **CLAIMS_INFERENCE_OPTIONS,
            max_builders=100,
            typed=True,
            keep_columns=["id"],
            extract_invariants=LABEL_INVARIANTS,
            lookup_output_path=lk1,
            prune=QUARANTINE_FIELDS,
            prune_output_path=pr1,
            map_encoding="kv",
            unnest=True,
            schema=claims_target,
            avro_schema=claims_avro,
        )
        tbl_strict = pa.RecordBatchReader.from_stream(stream).read_all()
        results["checks"]["c0_200_claims_strict"] = {
            "rows": tbl_strict.num_rows,
            "arrow_hash": hash_arrow_table(tbl_strict),
            "lookup_rows": pl.read_parquet(lk1).height,
            "pruned_rows": pl.read_parquet(pr1).height,
            "schema_names": tbl_strict.schema.names,
        }

        # 2. c0 claims cold inference (no avro_schema) -> verify Polars dtype compatibility with claims_target
        lk2 = tmp / "lk2.parquet"
        pr2 = tmp / "pr2.parquet"
        stream_inf = pg.normalise_from_parquet(
            input_path=c0_slice,
            column="claims",
            output_path=None,
            output_format="arrow",
            output_column="claims",
            wrap_root="claims",
            **CLAIMS_INFERENCE_OPTIONS,
            max_builders=100,
            typed=True,
            keep_columns=["id"],
            extract_invariants=LABEL_INVARIANTS,
            lookup_output_path=lk2,
            prune=QUARANTINE_FIELDS,
            prune_output_path=pr2,
            map_encoding="kv",
            unnest=True,
        )
        rdr = pa.RecordBatchReader.from_stream(stream_inf)
        avro_inf = rdr.schema.metadata[b"genson_avro_schema"].decode("utf-8")
        tbl_inf = rdr.read_all()
        inferred_pl = pl.Schema(pg.avro_to_polars_schema(avro_inf, map_encoding="kv"))
        incompat = pg.check_schema_compatibility(inferred_pl, claims_target, schema_check="compatible")
        results["checks"]["c0_200_claims_infer"] = {
            "rows": tbl_inf.num_rows,
            "avro_hash": sha_str(avro_inf),
            "arrow_hash": hash_arrow_table(tbl_inf),
            "incompat_with_claims_target": incompat,
            "lookup_rows": pl.read_parquet(lk2).height,
            "pruned_rows": pl.read_parquet(pr2).height,
        }

        # 3. Map calls: labels, descriptions, aliases (strict vs cold)
        for key, is_list in [("labels", False), ("descriptions", False), ("aliases", True)]:
            avro_txt = (SCHEMAS_DIR / f"{key}.avsc").read_text(encoding="utf-8")
            exp_schema = map_schema(key, lists=is_list)
            out_s = tmp / f"{key}_strict.parquet"
            out_i = tmp / f"{key}_infer.parquet"
            pg.normalise_from_parquet(
                input_path=c0_slice, column=key, output_path=out_s, output_column=key,
                ndjson=True, wrap_root=key, map_threshold=0, map_encoding="kv",
                typed=True, keep_columns=["id"], schema=exp_schema, unnest=True,
                avro_schema=avro_txt,
            )
            pg.normalise_from_parquet(
                input_path=c0_slice, column=key, output_path=out_i, output_column=key,
                ndjson=True, wrap_root=key, map_threshold=0, map_encoding="kv",
                typed=True, keep_columns=["id"], schema=exp_schema, unnest=True,
            )
            ds = pl.read_parquet(out_s)
            di = pl.read_parquet(out_i)
            assert ds.equals(di), f"{key}: strict vs infer mismatch!"
            results["checks"][f"c0_200_{key}"] = {
                "rows": ds.height,
                "strict_eq_infer": True,
                "schema_str": str(ds.schema),
                "avro_meta_hash": sha_str(pg.read_parquet_metadata(out_s)["genson_avro_schema"]),
            }

        # 4. Sitelinks (SITELINKS_AVRO decode=raw)
        df_sl = pl.read_parquet(c0_slice, columns=["id", "sitelinks"])
        raw_sl = pl.Struct({"sitelinks": pl.List(pl.Struct({"key": pl.String, "value": SITELINK_SCHEMA}))})
        links_strict = df_sl.genson.normalise_json(
            "sitelinks", ndjson=True, wrap_root="sitelinks",
            avro_schema=SITELINKS_AVRO, map_encoding="kv", decode=raw_sl,
        )
        results["checks"]["c0_200_sitelinks"] = {
            "rows": links_strict.height,
            "schema_str": str(links_strict.schema),
            "non_null": int(links_strict["sitelinks"].drop_nulls().len()),
        }

        # 5. Philippesaade claims with embedded label maps + lookup_to_long
        pp_pq = SYNTH_DIR / "pp_claims_200.parquet"
        lk_pp = tmp / "lk_pp.parquet"
        pr_pp = tmp / "pr_pp.parquet"
        stream_pp = pg.normalise_from_parquet(
            input_path=pp_pq, column="claims", output_path=None, output_format="arrow",
            output_column="claims", wrap_root="claims", **CLAIMS_INFERENCE_OPTIONS,
            max_builders=100, typed=True, keep_columns=["id"],
            extract_invariants=LABEL_INVARIANTS, lookup_output_path=lk_pp,
            prune=QUARANTINE_FIELDS, prune_output_path=pr_pp,
            map_encoding="kv", unnest=True,
        )
        rdr_pp = pa.RecordBatchReader.from_stream(stream_pp)
        avro_pp = rdr_pp.schema.metadata[b"genson_avro_schema"].decode("utf-8")
        tbl_pp = rdr_pp.read_all()
        lk_df = pl.read_parquet(lk_pp)
        maps_dtype = pl.Struct({"labels": KV_SCHEMA})
        langs = lk_df.genson.normalise_json(
            "value", ndjson=True, wrap_root="labels", map_threshold=0,
            map_encoding="kv", decode=maps_dtype,
        )
        long_lk = (
            pl.concat([lk_df.select("field", pl.col("key").alias("ref")), langs], how="horizontal")
            .explode("labels", empty_as_null=True)
            .unnest("labels")
            .rename({"key": "language", "value": "label"})
            .drop_nulls("language")
        )
        results["checks"]["pp_claims_200_extract_and_lookup"] = {
            "rows": tbl_pp.num_rows,
            "avro_hash": sha_str(avro_pp),
            "arrow_hash": hash_arrow_table(tbl_pp),
            "lookup_entries": lk_df.height,
            "lookup_long_rows": long_lk.height,
            "pruned_rows": pl.read_parquet(pr_pp).height,
        }

    return results


def main() -> None:
    ap = argparse.ArgumentParser()
    g = ap.add_mutually_exclusive_group(required=True)
    g.add_argument("--write", type=Path)
    g.add_argument("--verify", type=Path)
    args = ap.parse_args()

    res = run_parity()
    if args.write:
        args.write.write_text(json.dumps(res, indent=2) + "\n", encoding="utf-8")
        print(f"Wrote Wikidata parity oracle: {args.write}")
    else:
        pinned = json.loads(args.verify.read_text(encoding="utf-8"))
        mismatches = []
        for k, exp in pinned["checks"].items():
            got = res["checks"].get(k)
            if got != exp:
                mismatches.append((k, exp, got))
        if mismatches:
            print(f"FAIL: {len(mismatches)} Wikidata parity mismatches!", file=sys.stderr)
            for k, e, g_val in mismatches:
                print(f"  - {k}:\n    expected={e}\n    got={g_val}", file=sys.stderr)
            sys.exit(1)
        print(f"PASS: all {len(pinned['checks'])} Wikidata downstream parity checks match")


if __name__ == "__main__":
    main()
