# tests/many_rows_test.py
"""Typed Parquet output of many rows, each option in turn: maps, ids for keys, wide records.

Each output is checked against the rows it came from, and (see ``conftest.py``) byte for byte
against rows inferred one by one and decoded by way of tokens.
"""

import json

import polars as pl
import pytest
from polars_genson import normalise_from_parquet

N = 1200


def row(i: int) -> dict:
    """A row with a map by language, one by ids never repeated, and a wide sparse record."""
    return {
        "labels": {k: f"{k}{i}" for k in ("en", "fr", "de", "ja")[: i % 5]},
        "claims": {
            f"Q{i}_{j}": {
                "rank": j,
                "at": {"lat": i / 2, "p": None},
                "refs": ["r"] * (j + 1),
            }
            for j in range(i % 4)
        },
        "wide": {
            f"f{j:03}": j for j in range(130) if (i + j) % 7 and (i, j) != (1100, 90)
        },
    }


ROWS = [row(i) for i in range(N)]
MAPS = dict(ndjson=True, map_threshold=0, force_field_types={"wide": "record"})


@pytest.fixture
def source(tmp_path):
    """The rows as a Parquet file."""
    path = tmp_path / "rows.parquet"
    ids = [f"E{i}" for i in range(N)]
    pl.DataFrame({"id": ids, "j": [json.dumps(r) for r in ROWS]}).write_parquet(path)
    return path


def as_dict(entries) -> dict:
    """A map as Polars gives it: a dict, or a list of its entries."""
    if isinstance(entries, list):
        return {e["key"]: e["value"] for e in entries}
    return entries or {}


@pytest.mark.parametrize(
    "options",
    [
        {},
        {"keep_columns": ["id"]},
        {"output_column": "out"},
        {"empty_as_null": False},
        {"map_encoding": "mapping"},
        {"wrap_root": "root"},
        {"unify_maps": True},
        {"max_builders": 100},
        {"coerce_strings": True},
        {"keep_columns": ["id"], "wrap_root": "root", "empty_as_null": False},
    ],
    ids=lambda o: "+".join(o) or "none",
)
def test_values_are_the_rows(tmp_path, source, options):
    """Every value of every row comes out where it was."""
    out = tmp_path / "out.parquet"
    normalise_from_parquet(source, "j", out, typed=True, **MAPS | options)
    df = pl.read_parquet(out)
    column = df[options.get("output_column", "j")]
    if "wrap_root" in options:
        column = column.struct.field("root")
    if "keep_columns" in options:
        assert df["id"].to_list() == [f"E{i}" for i in range(N)]
    for given, got in zip(ROWS, column.to_list(), strict=True):
        assert as_dict(got["labels"]) == given["labels"]
        claims = as_dict(got["claims"])
        assert claims.keys() == given["claims"].keys()
        for key, claim in given["claims"].items():
            assert claims[key]["rank"] == claim["rank"]
            assert claims[key]["at"]["lat"] == claim["at"]["lat"]
            assert claims[key]["refs"] == claim["refs"]
        wide = {k: v for k, v in got["wide"].items() if v is not None}
        assert wide == given["wide"]


def test_a_schema_the_rows_do_not_fit(tmp_path, source):
    """The rows are inferred again: the output is what it is without the schema."""
    out, given = tmp_path / "out.parquet", tmp_path / "given.parquet"
    normalise_from_parquet(source, "j", out, typed=True, **MAPS)
    schema = {
        "type": "record",
        "name": "document",
        "fields": [{"name": "labels", "type": {"type": "map", "values": "int"}}],
    }
    normalise_from_parquet(
        source, "j", given, typed=True, avro_schema=json.dumps(schema), **MAPS
    )
    assert given.read_bytes() == out.read_bytes()


def test_pruned_fields_are_set_apart(tmp_path, source):
    """Each pruned value is in the table of them."""
    out, pruned = tmp_path / "out.parquet", tmp_path / "pruned.parquet"
    normalise_from_parquet(
        source,
        "j",
        out,
        typed=True,
        prune={"rank"},
        prune_output_path=pruned,
        keep_columns=["id"],
        **MAPS,
    )
    claims = pl.read_parquet(out)["j"].struct.field("claims").to_list()
    assert not any(claims)  # (a record with a pruned field goes whole)
    assert len(pl.read_parquet(pruned)) == sum(len(r["claims"]) for r in ROWS)


def test_a_target_the_rows_do_not_fit_leaves_nothing_written(tmp_path, source):
    """A target that is refused is refused before writing."""
    out = tmp_path / "out.parquet"
    target = pl.Struct({"labels": pl.Int64})
    with pytest.raises(ValueError, match="does not fit the target schema"):
        normalise_from_parquet(source, "j", out, typed=True, schema=target, **MAPS)
    assert not out.exists()
