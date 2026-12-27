"""Rows read in place (`GENSON_IN_PLACE=1`) give the same results through each call that
infers a schema."""

import json

import polars as pl
import polars_genson
import pytest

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
    monkeypatch.delenv("GENSON_IN_PLACE", raising=False)
    shipped = results(path, tmp_path, options)
    monkeypatch.setenv("GENSON_IN_PLACE", "1")
    assert [json.dumps(r, default=str) for r in results(path, tmp_path, options)] == [
        json.dumps(r, default=str) for r in shipped
    ]


def test_debug_still_counts_distinct_schemas(tmp_path, monkeypatch, capfd):
    path = tmp_path / "in.parquet"
    pl.DataFrame({"row": ['{"a": 1}', '{"b": 1}'] * 10}).write_parquet(path)
    monkeypatch.setenv("GENSON_IN_PLACE", "1")
    polars_genson.infer_from_parquet(path, column="row", ndjson=True, debug=True)
    assert "Processed 2 JSON object(s)" in capfd.readouterr().err


@pytest.mark.parametrize(
    ("setting", "in_place"),
    [(None, False), ("0", False), ("", False), ("1", True), ("true", True)],
)
def test_only_the_switch_reads_in_place(
    tmp_path, monkeypatch, capfd, setting, in_place
):
    """Rows are read in place if the switch is on, and not by default."""
    path = tmp_path / "rows.parquet"
    pl.DataFrame({"row": ROWS}).write_parquet(path)
    monkeypatch.delenv("GENSON_IN_PLACE", raising=False)
    if setting is not None:
        monkeypatch.setenv("GENSON_IN_PLACE", setting)
    polars_genson.infer_from_parquet(path, column="row", ndjson=True, profile=True)
    captured = capfd.readouterr()
    assert ("Reading rows in place" in captured.out + captured.err) == in_place
