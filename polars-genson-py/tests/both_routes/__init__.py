"""Reading a test's rows both ways (see ``conftest.py``)."""

import inspect
import os
import re
import tempfile
from contextlib import contextmanager
from pathlib import Path

import orjson
import polars as pl
import polars_genson
from polars_genson import _polars_genson as rust

ENOUGH_ROWS = 96
# Fewer rows than this are always inferred one by one
FEWEST_IN_PLACE = 10

# The tests with rows read otherwise than inferred in place and streamed into columns, and what
# they take: "by_row" where each row is inferred on its own (a field forced to be a map),
# "taped" where some are decoded by way of tokens (a repeated key, a value of another type, a
# pruned one), "by_value" where a batch is decoded by way of `Value`s, and "no_output" where
# there is no typed output. Those starting "call_" are of the typed output that the test itself
# asked for, from its rows as they are.
FALLBACKS: dict[str, set[str]] = {
    "array_handling_test.py::test_empty_arrays": {"by_row", "taped"},
    "array_handling_test.py::test_ignore_outer_array_false": {"by_row", "taped"},
    "array_handling_test.py::test_ignore_outer_array_true": {"by_row", "taped"},
    "array_handling_test.py::test_mixed_json_formats": {"by_row", "taped"},
    "array_handling_test.py::test_ndjson_format": {"by_row", "taped"},
    "arrow_output_test.py::test_refused": {"by_row"},
    "arrow_output_test.py::test_requested_schema_not_a_schema": {"by_row"},
    "arrow_output_test.py::test_requested_schema_of_other_data": {"by_row"},
    "arrow_output_test.py::test_requested_schema_of_the_same_data": {"by_row"},
    "arrow_output_test.py::test_stream_holds_the_parquet_output": {"by_row"},
    "arrow_output_test.py::test_stream_is_read_once": {"by_row"},
    "avro_schema_parquet_test.py::test_a_schema_not_fitting_the_target_is_not_used": {
        "by_row"
    },
    "avro_schema_parquet_test.py::test_a_wider_schema_decodes_the_same_rows": {
        "by_row"
    },
    "avro_schema_parquet_test.py::test_extracted_rows_decode_as_inferred": {
        "by_row",
        "taped",
    },
    "avro_schema_parquet_test.py::test_invalid_schema_raises": {"by_row"},
    "avro_schema_parquet_test.py::test_rows_that_do_not_fit_are_inferred": {"by_row"},
    "avro_schema_parquet_test.py::test_the_inferred_schema_decodes_without_inference": {
        "by_row"
    },
    "avro_schema_test.py::test_a_wider_schema_gives_the_same_rows": {"by_row"},
    "avro_schema_test.py::test_fields_the_rows_lack_are_null": {"by_row"},
    "avro_schema_test.py::test_given_the_inferred_schema_the_same": {"by_row"},
    "avro_schema_test.py::test_inference_options_do_not_apply": {"by_row"},
    "avro_schema_test.py::test_inferred_schema_is_the_one_given": {"by_row"},
    "avro_schema_test.py::test_invalid_schema_raises": {"by_row"},
    "core_test.py::test_invalid_json": {"no_output"},
    "core_test.py::test_invalid_ndjson_format": {"no_output"},
    "core_test.py::test_quoted_brace_does_not_hide_extra_documents": {
        "by_row",
        "taped",
        "no_output",
    },
    "decode_dtype_test.py::test_cases_inferred_dtype": {"taped"},
    "decode_dtype_test.py::test_cases_leaf_changed": {"taped"},
    "decode_dtype_test.py::test_cases_reshaped_dtype": {"taped"},
    "decode_dtype_test.py::test_random_rows": {"taped", "call_taped"},
    "decode_dtype_test.py::test_sitelinks": {"by_row", "call_by_row"},
    "decode_dtype_test.py::test_sitelinks_leaf_changed": {"by_row", "call_by_row"},
    "decode_typed_test.py::test_cases": {"taped"},
    "decode_typed_test.py::test_random_rows": {"taped", "call_taped"},
    "earlier_faults_test.py::test_a_forced_field_named_as_a_schema_keyword": {
        "by_row",
        "call_by_row",
    },
    "field_order_test.py::test_field_order_with_arrays": {"by_row", "taped"},
    "forced_map_soundness_test.py::test_forced_maps_keep_every_value": {
        "by_row",
        "taped",
    },
    "forced_map_soundness_test.py::test_known_gaps_keep_every_value": {
        "by_row",
        "taped",
    },
    "in_place_test.py::test_same_results_in_place": {"by_row", "call_by_row"},
    "many_rows_test.py::test_a_schema_the_rows_do_not_fit": {"call_taped"},
    "many_rows_test.py::test_pruned_fields_are_set_apart": {"call_taped"},
    "map_max_required_keys_test.py::test_force_override_takes_precedence": {"by_row"},
    "map_record_test.py::test_force_field_types_override": {"by_row"},
    "normalise_test.py::test_forced_map_keeps_value_type": {"by_row"},
    "normalise_test.py::test_normalise_object_or_array": {"taped"},
    "normalise_test.py::test_normalise_scalar_to_map_kv": {"taped"},
    "normalise_test.py::test_normalise_scalar_to_map_mapping": {"taped"},
    "normalise_test.py::test_normalise_string_or_array": {"taped"},
    "normalise_test.py::test_normalise_string_or_array_rev": {"taped"},
    "stream_decode_test.py::test_normalise_json_decoded": {
        "taped",
        "no_output",
        "call_by_row",
        "call_taped",
    },
    "stream_decode_test.py::test_pruned_values_keep_their_rows": {"call_taped"},
    "stream_decode_test.py::test_streamed_rows_are_the_tape_s": {
        "taped",
        "no_output",
        "call_taped",
    },
    "target_schema_test.py::test_a_field_the_target_lacks_is_rejected_and_nothing_written": {
        "by_row"
    },
    "target_schema_test.py::test_map_targets_are_laid_out_as_polars_writes_them": {
        "by_row"
    },
    "target_schema_test.py::test_metadata_keeps_the_inferred_schema": {"by_row"},
    "target_schema_test.py::test_schema_check_none_drops_fields_the_target_lacks": {
        "by_row"
    },
    "target_schema_test.py::test_schema_check_strict_rejects_missing_fields": {
        "by_row"
    },
    "target_schema_test.py::test_schema_needs_typed_output": {"by_row"},
    "target_schema_test.py::test_target_schema_file_is_laid_out_as_polars_writes_it": {
        "by_row"
    },
    "target_schema_test.py::test_target_schema_struct_column": {"by_row"},
    "target_schema_test.py::test_target_schema_unnested_equals_polars_conformance": {
        "by_row"
    },
    "unify_maps_test.py::test_wrap_scalars_promotes_scalar_to_map": {"taped"},
    "unify_maps_test.py::test_wrap_scalars_promotes_scalar_to_map_normalisation": {
        "taped"
    },
}

TYPED = rust.normalise_json_typed
USUAL = {"in_place", "streamed"}
FROM_PARQUET = rust.normalise_from_parquet
OPTIONS = set(inspect.signature(polars_genson._normalise_kwargs).parameters)


def outcome(call):
    """What a call gives, or the error it raises.

    Which of several bad rows the error names is left out: threads race to find one first.
    """
    try:
        return call(), None
    except Exception as e:  # noqa: BLE001
        return None, (type(e), re.sub(r" at index \d+: .*", "", str(e), flags=re.S))


SWITCHES = ("GENSON_IN_PLACE", "GENSON_STREAM_DECODE")


@contextmanager
def switches(setting: str | None):
    """The ways of reading rows that are on by default switched off ("0"), or as they come."""
    before = {k: os.environ.pop(k) for k in SWITCHES if k in os.environ}
    if setting is not None:
        os.environ.update(dict.fromkeys(SWITCHES, setting))
    try:
        yield
    finally:
        for k in SWITCHES:
            os.environ.pop(k, None)
        os.environ.update(before)


def one_by_one(call):
    """The call's outcome with rows inferred one by one and decoded by way of tokens."""
    with switches("0"):
        rust._routes_taken()
        result = outcome(call)
        taken = {route for route, _ in rust._routes_taken()}
    assert not taken & {"in_place", "streamed"}, taken
    return result


def called(call, rows: int):
    """The outcome of typed output a test asked for, and how its rows were read."""
    rust._routes_taken()
    result, error = outcome(call)
    taken = {route for route, _ in rust._routes_taken()} - USUAL
    known = error is None and rows >= FEWEST_IN_PLACE
    return result, error, {f"call_{route}" for route in taken} if known else set()


def same_typed(once, usual):
    """The same Series and exact Avro schema, or both none."""
    assert (once is None) == (usual is None)
    if once is not None:
        assert once[1] == usual[1], "Avro schema"
        assert once[0].dtype == usual[0].dtype
        assert once[0].equals(usual[0], null_equal=True)


def shadow(series: pl.Series, options: dict, routes: set[str]):
    """Decode a column's rows both ways, repeated, and record how they were read."""
    if series.dtype != pl.String or not len(series):
        return
    rows = series
    if len(rows) < ENOUGH_ROWS:
        rows = pl.concat([series] * -(-ENOUGH_ROWS // len(series)))
    options = {k: v for k, v in options.items() if k in OPTIONS and k != "avro_schema"}
    if options.get("wrap_root") is True:
        options["wrap_root"] = series.name
    options["wrap_root"] = options.get("wrap_root") or None
    if options.get("map_encoding") not in ("mapping", "kv"):
        options["map_encoding"] = "mapping"
    options["profile"] = False
    routes |= decode_both(rows, options)
    if "map" in (options.get("force_field_types") or {}).values():
        # With no map forced, so that they are inferred in place all the same
        routes |= decode_both(rows, options | {"force_field_types": None})


def decode_both(rows: pl.Series, options: dict) -> set[str]:
    """How rows are read by default, having checked the output against the other way's."""
    kwargs = orjson.dumps(
        polars_genson._normalise_kwargs(**DEFAULTS | options)
    ).decode()
    other, other_error = one_by_one(lambda: TYPED(rows, kwargs))
    with switches(None):
        rust._routes_taken()
        result, error = outcome(lambda: TYPED(rows, kwargs))
        taken = {route for route, _ in rust._routes_taken()}
    assert error == other_error
    same_typed(result, other)
    return {"no_output"} if other is None else taken


DEFAULTS = {
    name: p.default
    for name, p in inspect.signature(
        polars_genson.GensonNamespace.normalise_json
    ).parameters.items()
    if name in OPTIONS
}


def install(monkeypatch) -> set[str]:
    """Have the package's calls checked both ways. Gives the set of routes taken."""
    routes: set[str] = set()

    def typed(series, kwargs_json):
        other, other_error = one_by_one(lambda: TYPED(series, kwargs_json))
        result, error, taken = called(lambda: TYPED(series, kwargs_json), len(series))
        routes.update(taken)
        assert error == other_error
        same_typed(result, other)
        return TYPED(series, kwargs_json)

    def from_parquet(**kwargs):
        column = pl.read_parquet(kwargs["input_path"])
        if kwargs["column"] in column:
            shadow(column[kwargs["column"]], kwargs, routes)
        if not kwargs["typed"]:
            return FROM_PARQUET(**kwargs)
        with tempfile.TemporaryDirectory() as tmp:
            outputs = ["output_path", "lookup_output_path", "prune_output_path"]
            given = [name for name in outputs if kwargs[name]]

            def run(way, name):
                paths = {o: str(Path(tmp) / f"{name}_{o}") for o in given}
                result, error, *taken = way(lambda: FROM_PARQUET(**kwargs | paths))
                routes.update(*taken)
                if result is not None:
                    result = pl.DataFrame(result)
                files = {
                    o: Path(p).read_bytes()
                    for o, p in paths.items()
                    if os.path.exists(p)
                }
                return result, error, files

            other, other_error, other_files = run(one_by_one, "other")
            result, error, files = run(
                lambda call: called(call, len(column)), "default"
            )
        assert error == other_error
        # Byte for byte, metadata and all
        assert files == other_files
        if other is not None:
            assert result.schema == other.schema
            assert result.equals(other)
        return FROM_PARQUET(**kwargs)

    def infer_parquet(*args, **kwargs):
        given = inspect.signature(INFER_PARQUET).bind(*args, **kwargs).arguments
        column = pl.read_parquet(given["input_path"])
        if given["column"] in column:
            shadow(column[given["column"]], given, routes)
        return INFER_PARQUET(*args, **kwargs)

    INFER_PARQUET = rust.infer_from_parquet
    monkeypatch.setattr(polars_genson, "_rust_normalise_json_typed", typed)
    monkeypatch.setattr(polars_genson, "_rust_normalise_from_parquet", from_parquet)
    monkeypatch.setattr(polars_genson, "_rust_infer_from_parquet", infer_parquet)

    namespace = polars_genson.GensonNamespace
    for name in ("infer_json_schema", "infer_polars_schema", "normalise_json"):
        method = getattr(namespace, name)

        def checked(self, column, *args, _method=method, **kwargs):
            if column in self._df.columns:
                shadow(self._df[column], kwargs, routes)
            return _method(self, column, *args, **kwargs)

        monkeypatch.setattr(namespace, name, checked)
    return routes


def check(node, routes: set[str]):
    """Fail a test whose rows were read in a way not expected of it."""
    name = f"{node.path.name}::{node.originalname}"
    if out := os.environ.get("GENSON_SHOW_ROUTES"):
        with open(out, "a") as f:
            f.write(f"{name} {' '.join(sorted(routes - USUAL))}\n")
        return
    unexpected = routes - USUAL - FALLBACKS.get(name, set())
    assert not unexpected, (
        f"{name}: rows were {unexpected}: if that is meant, name the test in FALLBACKS"
    )
