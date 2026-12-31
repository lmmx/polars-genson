# tests/earlier_faults_test.py
"""Faults that other ways of reading rows once had before release, each with rows that show it.

The expected values are written out here, not taken from another way of reading. Every test's
rows are also compared between the ways, exact Avro schema included (see ``conftest.py``).
Those of the faults not seen from Python, or of memory, are in genson-core's tests
(``both_ways_parity.rs``, ``peak_memory.rs``).
"""

import json

import polars as pl
from polars_genson import normalise_from_parquet, read_parquet_metadata


def decoded(tmp_path, rows: list[str], **kw) -> tuple[pl.DataFrame, dict]:
    """The rows' typed Parquet output, and the Avro schema in its metadata."""
    source, out = tmp_path / "rows.parquet", tmp_path / "out.parquet"
    pl.DataFrame({"j": rows}).write_parquet(source)
    normalise_from_parquet(source, "j", out, typed=True, unnest=True, **kw)
    return pl.read_parquet(out), json.loads(
        read_parquet_metadata(out)["genson_avro_schema"]
    )


def avro_type(schema: dict, *path: str):
    """The type of the field at a path of record fields and map values ("*")."""
    for step in path:
        if isinstance(schema, list):
            schema = next(b for b in schema if isinstance(b, dict))
        if step == "*":
            schema = schema["values"]
        else:
            schema = next(f["type"] for f in schema["fields"] if f["name"] == step)
    return schema


def test_like_fields_first_seen_late_keep_their_values(tmp_path):
    """Two text fields first seen beside a union came out as nulls, one typed Boolean."""
    rows = []
    for i in range(1000):
        user = {"id": 1, "first": f"a{i}", "last": f"b{i}"} if i >= 900 else {"id": 1}
        rows.append(
            json.dumps({"id": i, "user": user, "q": "x" if i >= 900 and i % 2 else 1})
        )
    out, _ = decoded(tmp_path, rows)
    user = out["user"].struct.unnest()
    assert user.schema == {"id": pl.Int64, "first": pl.String, "last": pl.String}
    late = range(900, 1000)
    assert user["first"].to_list() == [None] * 900 + [f"a{i}" for i in late]
    assert user["last"].to_list() == [None] * 900 + [f"b{i}" for i in late]


def test_a_record_of_maps_is_not_a_map_of_maps(tmp_path):
    """An object of 22 maps, all of different keys, is a record."""
    rows = [
        json.dumps(
            {
                "id": i,
                "x": {f"k{a}": {f"w{a}_{b}": b for b in range(22)} for a in range(22)},
            }
        )
        for i in range(40)
    ]
    out, schema = decoded(tmp_path, rows)
    assert isinstance(out.schema["x"], pl.Struct)
    assert len(out.schema["x"].fields) == 22
    assert avro_type(schema, "x")["type"] == "record"


def test_a_forced_field_named_as_a_schema_keyword(tmp_path):
    """Every other map became a map of maps, its values each in a record of one field."""
    rows = [
        json.dumps({"id": i, "m": {f"k{(i * 7 + j) % 60}": j for j in range(3)}})
        for i in range(40)
    ]
    _, schema = decoded(
        tmp_path, rows, force_field_types={"additionalProperties": "map"}
    )
    assert avro_type(schema, "m", "*") == "int"


def test_metadata_of_a_unified_map_is_as_before(tmp_path):
    """Only the metadata was wrong: a list that is never missing was written as nullable."""
    rows = []
    for i in range(200):
        a = {f"m{j}": {"c": [7, None]} for j in range(25)}
        if i == 150:
            a["m0"] = {"c": None}
        if i == 160:
            a["m1"] = {"c": [None], "b": 8}
        if i == 5:
            a["m3"] = {"c": []}
        rows.append(json.dumps({"id": i, "a": a}))
    _, schema = decoded(tmp_path, rows, unify_maps=True)
    assert avro_type(schema, "a", "*", "c") == {
        "type": "array",
        "items": ["null", "int"],
    }
