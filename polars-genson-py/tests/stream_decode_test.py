"""Rows are streamed into Arrow, in place of the token tape that GENSON_STREAM_DECODE=0 uses.

It changes how fast, not what: the output, the pruned table, the lookup and the errors are
those of the tape, whichever rows are left to it.
"""

import json
import re

import polars as pl
import pyarrow as pa
import pyarrow.parquet as pq
import pytest
from polars_genson import normalise_from_parquet


def statement(k: int, **extra) -> dict:
    """A statement as Wikidata's claims hold them, `extra` in its mainsnak."""
    snak = {
        "property": f"P{k % 7}",
        "datavalue": {"id": f"Q{k}", "labels": {"en": f"item {k}"}},
        "latitude": 1.5 if k % 2 else 2,
        **extra,
    }
    return {
        "mainsnak": snak,
        "rank": "normal",
        "qualifiers": {"P9": [{"property": "P9", "note": 'caf\u00e9 "q"'}]}
        if k % 3
        else {},
        "references": [] if k % 5 else [{"hash": f"h{k}"}],
    }


CLEAN = [
    json.dumps(
        {f"P{k % 7}": [statement(k)], "P8": [statement(k + 1)]}, ensure_ascii=k % 2 == 0
    )
    for k in range(200)
]
# Rows the streaming decoder leaves to the tape (or that fit no schema of the clean rows)
ROWS = {
    "clean": CLEAN[0],
    "null": None,
    "empty": "{}",
    "key given again": CLEAN[1][:-1] + ',"P8":[]}',
    "pruned": json.dumps(
        {"P1": [statement(1), statement(2, error="no such property")]}
    ),
    "pruned to nothing": json.dumps({"P1": [statement(1, error="no such property")]}),
    "field the rest lack": json.dumps({"P1": [statement(1, extra="new")]}),
    "scalar for a record": json.dumps({"P1": [{**statement(1), "mainsnak": "P450"}]}),
    "another type": json.dumps({"P1": [{**statement(1), "rank": 7}]}),
    "cut short": CLEAN[3][:-1],
}
KW = dict(
    column="claims",
    output_path=None,
    output_format="arrow",
    output_column="claims",
    wrap_root="claims",
    ndjson=True,
    map_threshold=0,
    unify_maps=True,
    force_field_types={"mainsnak": "record"},
    force_scalar_promotion={"mainsnak", "latitude"},
    map_encoding="kv",
    typed=True,
    keep_columns=["id"],
    extract_invariants={"labels": "id"},
    prune={"error", "mainsnak__string"},
    profile=True,
)


def outcome(tmp_path, capfd, monkeypatch, rows, streamed, **kw):
    """Everything a call gives: its table, the files beside it, or its error."""
    if streamed:
        monkeypatch.delenv("GENSON_STREAM_DECODE", raising=False)
    else:
        monkeypatch.setenv("GENSON_STREAM_DECODE", "0")
    source = tmp_path / "in.parquet"
    ids = [f"Q{i}" for i in range(len(rows))]
    pl.DataFrame(
        {"id": ids, "claims": rows}, schema={"id": pl.String, "claims": pl.String}
    ).write_parquet(source)
    lookup, pruned = tmp_path / "lookup.parquet", tmp_path / "pruned.parquet"
    for f in (lookup, pruned):
        f.unlink(missing_ok=True)
    options = {**KW, "lookup_output_path": lookup, "prune_output_path": pruned, **kw}
    try:
        table = pa.table(normalise_from_parquet(source, **options))
    except (ValueError, RuntimeError) as e:
        # (inference, in parallel, names whichever row it cannot read first)
        table = re.sub(r"at index \d+", "at an index", f"{type(e).__name__}: {e}")
    files = [pq.read_table(f) if f.exists() else None for f in (lookup, pruned)]
    return (table, *files), capfd.readouterr().err


@pytest.mark.parametrize("known", [False, True], ids=["inferred", "avro_schema"])
@pytest.mark.parametrize("name", ROWS)
@pytest.mark.parametrize("at", ["first", "last", "every 20th", "all"])
def test_streamed_rows_are_the_tape_s(tmp_path, capfd, monkeypatch, name, at, known):
    """One kind of row among clean ones, wherever it is, with and without a known schema."""
    kw = {}
    if known:
        (table, *_), _ = outcome(tmp_path, capfd, monkeypatch, CLEAN, streamed=False)
        kw["avro_schema"] = table.schema.metadata[b"genson_avro_schema"].decode()
    rows = list(CLEAN)
    for i in {
        "first": [0],
        "last": [199],
        "every 20th": range(0, 200, 20),
        "all": range(200),
    }[at]:
        rows[i] = ROWS[name]
    taped, log = outcome(tmp_path, capfd, monkeypatch, rows, streamed=False, **kw)
    assert "streamed" not in log
    streamed, log = outcome(tmp_path, capfd, monkeypatch, rows, streamed=True, **kw)
    assert streamed == taped
    if not isinstance(taped[0], str):
        assert streamed[0].schema.equals(taped[0].schema, check_metadata=True)
        assert (at == "all" and name == "null") or "[profile] streamed" in log


def test_pruned_values_keep_their_rows(tmp_path, capfd, monkeypatch):
    """A pruned row's values are given with that row's id, the rows about it streamed."""
    rows = list(CLEAN)
    rows[57] = ROWS["pruned"]
    (_, _, pruned), log = outcome(tmp_path, capfd, monkeypatch, rows, streamed=True)
    assert pruned["id"].to_pylist() == ["Q57"]
    assert "in 1 rows" in log


@pytest.mark.parametrize(
    "value", ['{"en":"a","fr":"b"}', '{"en":"a","en":"b"}', '{"en":5}', "{", None]
)
def test_normalise_json_decoded(monkeypatch, value):
    """`normalise_json(decode=True)`, whose rows the typed decoder decodes too."""
    df = pl.DataFrame({"labels": ['{"en":"x"}'] * 30 + [value] + ['{"de":"y"}'] * 30})
    decoded = []
    for streamed in "01":
        monkeypatch.setenv("GENSON_STREAM_DECODE", streamed)
        try:
            decoded.append(
                df.genson.normalise_json(
                    "labels",
                    ndjson=True,
                    wrap_root="labels",
                    map_threshold=0,
                    decode=True,
                )
            )
        except Exception as e:  # noqa: BLE001 (the same error, whatever it is)
            decoded.append(f"{type(e).__name__}: {e}")
    if isinstance(decoded[0], str):
        assert decoded[0] == decoded[1]
    else:
        assert decoded[0].schema == decoded[1].schema
        assert decoded[0].equals(decoded[1])
