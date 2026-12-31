"""Rows inferred in place, as they are by default, give the same results through each call
that infers a schema as rows inferred one by one (`GENSON_IN_PLACE=0`)."""

import json

import polars as pl
import polars_genson
import pytest
from polars_genson import _polars_genson

ROWS = [
    json.dumps(
        {
            "id": i,
            "labels": {
                k: {"language": k, "value": f"{k}{i}"}
                for k in ("en", "fr", "de")[i % 3 :]
            },
            "tags": [None, [], ["a"], [{"x": i / 2}]][i % 4],
        }
    )
    for i in range(40)
]
OPTIONS = [
    {},
    {"map_threshold": 0, "unify_maps": True, "wrap_root": "row"},
    {"force_field_types": {"labels": "map"}},
]


def results(path, out, options):
    df = pl.read_parquet(path)
    written = out / "out.parquet"
    polars_genson.normalise_from_parquet(
        path, column="row", output_path=written, ndjson=True, typed=True, **options
    )
    return [
        df.genson.infer_json_schema("row", ndjson=True, **options),
        df.genson.infer_json_schema("row", ndjson=True, avro=True, **options),
        df.genson.infer_polars_schema("row", ndjson=True, **options),
        df.genson.normalise_json("row", ndjson=True, **options).to_dicts(),
        polars_genson.infer_from_parquet(
            path, column="row", ndjson=True, avro=True, **options
        ),
        written.read_bytes(),
    ]


@pytest.mark.parametrize("options", OPTIONS)
def test_same_results_in_place(tmp_path, monkeypatch, options):
    path = tmp_path / "in.parquet"
    pl.DataFrame({"row": ROWS}).write_parquet(path)
    monkeypatch.setenv("GENSON_IN_PLACE", "0")
    one_by_one = results(path, tmp_path, options)
    monkeypatch.delenv("GENSON_IN_PLACE")
    assert [json.dumps(r, default=str) for r in results(path, tmp_path, options)] == [
        json.dumps(r, default=str) for r in one_by_one
    ]


def test_debug_still_counts_distinct_schemas(tmp_path, monkeypatch, capfd):
    path = tmp_path / "in.parquet"
    pl.DataFrame({"row": ['{"a": 1}', '{"b": 1}'] * 10}).write_parquet(path)
    monkeypatch.delenv("GENSON_IN_PLACE", raising=False)
    polars_genson.infer_from_parquet(path, column="row", ndjson=True, debug=True)
    assert "Processed 2 JSON object(s)" in capfd.readouterr().err


@pytest.mark.parametrize(
    ("setting", "in_place"),
    [(None, True), ("0", False), ("false", False), ("", True), ("1", True)],
)
def test_only_the_switch_infers_one_by_one(
    tmp_path, monkeypatch, capfd, setting, in_place
):
    """Rows are inferred in place unless that is switched off."""
    path = tmp_path / "rows.parquet"
    pl.DataFrame({"row": ROWS}).write_parquet(path)
    monkeypatch.delenv("GENSON_IN_PLACE", raising=False)
    if setting is not None:
        monkeypatch.setenv("GENSON_IN_PLACE", setting)
    polars_genson.infer_from_parquet(path, column="row", ndjson=True, profile=True)
    captured = capfd.readouterr()
    assert ("Reading rows in place" in captured.out + captured.err) == in_place


CALLS = {
    "infer_json_schema": lambda df, _: df.genson.infer_json_schema("row", ndjson=True),
    "infer_polars_schema": lambda df, _: df.genson.infer_polars_schema(
        "row", ndjson=True
    ),
    "normalise_json": lambda df, _: df.genson.normalise_json("row", ndjson=True),
    "normalise_json as text": lambda df, _: df.genson.normalise_json(
        "row", ndjson=True, decode=False
    ),
    "infer_from_parquet": lambda _, path: polars_genson.infer_from_parquet(
        path, column="row", ndjson=True
    ),
    "normalise_from_parquet": lambda _, path: polars_genson.normalise_from_parquet(
        path, column="row", output_path=path.with_name("o.parquet"), ndjson=True
    ),
    "normalise_from_parquet typed": lambda _, path: (
        polars_genson.normalise_from_parquet(
            path,
            column="row",
            output_path=path.with_name("o.parquet"),
            ndjson=True,
            typed=True,
        )
    ),
}


@pytest.mark.parametrize("name", CALLS)
def test_every_call_infers_in_place(tmp_path, monkeypatch, name):
    """No call infers these rows one by one, which would give the same and take longer."""
    monkeypatch.undo()  # (without the rows read the other way as well)
    monkeypatch.delenv("GENSON_IN_PLACE", raising=False)
    monkeypatch.delenv("GENSON_STREAM_DECODE", raising=False)
    path = tmp_path / "rows.parquet"
    df = pl.DataFrame({"row": ROWS})
    df.write_parquet(path)
    _polars_genson._routes_taken()
    CALLS[name](df, path)
    taken = {route for route, _ in _polars_genson._routes_taken()}
    assert "in_place" in taken
    assert "by_row" not in taken
    if name in ("normalise_json", "normalise_from_parquet typed"):
        assert "streamed" in taken
