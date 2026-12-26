#!/usr/bin/env python3
"""Prepare exact Parquet callgrind slices & synthetic Avro schemas outside git.

Outputs under /tmp/perf-swarm-5-data/:
  - schemas/sitelinks.avsc
  - schemas/syn_narrow.avsc
  - schemas/syn_wide.avsc
  - schemas/pp_claims.avsc
  - cg_slices/<corpus_name>.parquet  (exact head(cg_rows) for every pipe corpus)
"""

from __future__ import annotations

import json
import sys
from pathlib import Path

import polars as pl

CAMPAIGN_DIR = Path(__file__).resolve().parent.parent
MANIFEST = json.loads((CAMPAIGN_DIR / "corpora_manifest.json").read_text())
DATA_ROOT = Path("/tmp/perf-swarm-5-data")
SCHEMAS_DIR = DATA_ROOT / "schemas"
CG_SLICES_DIR = DATA_ROOT / "cg_slices"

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


def main() -> None:
    SCHEMAS_DIR.mkdir(parents=True, exist_ok=True)
    CG_SLICES_DIR.mkdir(parents=True, exist_ok=True)

    # 1. Write sitelinks.avsc
    (SCHEMAS_DIR / "sitelinks.avsc").write_text(json.dumps(SITELINKS_AVRO, indent=2) + "\n")
    print("Wrote sitelinks.avsc")

    # 2. Infer synthetic & pp_claims Avro schemas if polars_genson is installed
    try:
        import polars_genson  # noqa: F401
        has_pg = True
    except ImportError:
        has_pg = False
        print("WARN: polars_genson not installed yet; skipping inferred .avsc files", file=sys.stderr)

    if has_pg:
        for out_name, pq_path, col, opts in [
            (
                "syn_narrow.avsc",
                DATA_ROOT / "synth/cal_syn_narrow_ndjson.parquet",
                "row",
                {"ndjson": True, "avro": True, "max_builders": 100},
            ),
            (
                "syn_wide.avsc",
                DATA_ROOT / "synth/cal_syn_wide_record.parquet",
                "row",
                {"ndjson": True, "avro": True, "max_builders": 100},
            ),
            (
                "pp_claims.avsc",
                DATA_ROOT / "synth/pp_claims_200.parquet",
                "claims",
                {
                    "ndjson": True,
                    "avro": True,
                    "map_threshold": 0,
                    "unify_maps": True,
                    "force_field_types": {"mainsnak": "record"},
                    "force_scalar_promotion": [
                        "mainsnak", "datavalue", "precision", "latitude", "longitude",
                    ],
                    "no_unify": ["qualifiers"],
                    "wrap_root": "claims",
                    "max_builders": 100,
                },
            ),
        ]:
            df = pl.read_parquet(pq_path)
            if out_name == "pp_claims.avsc":
                # Extract invariants first so the schema matches the slimmed rows fed to decode
                import tempfile
                import polars_genson as pg
                with tempfile.TemporaryDirectory() as td:
                    lk = Path(td) / "lk.parquet"
                    out_p = Path(td) / "out.parquet"
                    pr_p = Path(td) / "pr.parquet"
                    pg_opts = {k: v for k, v in opts.items() if k != "avro"}
                    stream = pg.normalise_from_parquet(
                        input_path=pq_path, column=col, output_path=None, output_format="arrow",
                        output_column="claims", typed=True, keep_columns=["id"],
                        extract_invariants={"labels": "id", "property-labels": "property", "unit-labels": "unit"},
                        lookup_output_path=lk,
                        prune=["mainsnak__string", "value__string", "value", "error"],
                        prune_output_path=pr_p,
                        map_encoding="kv", unnest=True, **pg_opts,
                    )
                    import pyarrow as pa
                    rdr = pa.RecordBatchReader.from_stream(stream)
                    schema = json.loads(rdr.schema.metadata[b"genson_avro_schema"].decode("utf-8"))
            else:
                schema = df.genson.infer_json_schema(col, **opts)
            (SCHEMAS_DIR / out_name).write_text(json.dumps(schema, indent=2) + "\n")
            print(f"Wrote {out_name}")

    # 3. Write exact head(callgrind_rows) Parquet slices for all pipe-eligible corpora
    # Note: manifest keys cover calibration + heldout
    slice_specs = []
    for split in ("calibration", "heldout"):
        for name, entry in MANIFEST[split].items():
            pq = entry.get("parquet_path")
            if pq and Path(pq).exists():
                slice_specs.append((name, pq, entry["callgrind_rows"]))
    # Also write canonical helper slices used by pipe calibration workloads
    extra_slices = [
        ("cal_wd_c0_claims_strict", str(DATA_ROOT / "bench-data/c0.parquet"), 200),
        ("cal_wd_c0_claims_nonstrict", str(DATA_ROOT / "bench-data/c0.parquet"), 200),
        ("cal_wd_c0_labels_pipe", str(DATA_ROOT / "bench-data/c0.parquet"), 1000),
        ("cal_wd_c0_aliases_pipe", str(DATA_ROOT / "bench-data/c0.parquet"), 1000),
        ("cal_wd_c0_sitelinks_pipe", str(DATA_ROOT / "bench-data/c0.parquet"), 500),
        ("cal_wd_pp_claims_pipe", str(DATA_ROOT / "synth/pp_claims_200.parquet"), 3),
        ("cal_syn_narrow_pipe", str(DATA_ROOT / "synth/cal_syn_narrow_ndjson.parquet"), 10000),
        ("cal_syn_wide_pipe", str(DATA_ROOT / "synth/cal_syn_wide_record.parquet"), 500),
        ("ho_wd_s30_claims", str(DATA_ROOT / "bench-data/s30.parquet"), 200),
        ("ho_wd_r50_desc_pipe", str(DATA_ROOT / "bench-data/r50.parquet"), 1000),
    ]
    seen = set()
    for name, pq, n in slice_specs + extra_slices:
        if name in seen:
            continue
        seen.add(name)
        out_pq = CG_SLICES_DIR / f"{name}.parquet"
        pl.read_parquet(pq).head(n).write_parquet(out_pq)
    print(f"Wrote {len(seen)} exact Parquet slices to {CG_SLICES_DIR}")


if __name__ == "__main__":
    main()
