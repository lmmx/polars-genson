"""Reading a test's rows by both typed routes (see ``conftest.py``)."""

import inspect
import os
import re
import tempfile
from pathlib import Path

import orjson
import polars as pl
import polars_genson
from polars_genson import _polars_genson as rust

ENOUGH_ROWS = 96

# The tests with rows that are not read once, and the routes that they take: "inferred_first"
# where the columns are given up (a union, a repeated key, a map of differing values),
# "not_covered" where an option is not, and "no_output" where neither route has any.
FALLBACKS: dict[str, set[str]] = {
    "array_handling_test.py::test_empty_arrays": {"inferred_first"},
    "array_handling_test.py::test_ignore_outer_array_false": {"inferred_first"},
    "array_handling_test.py::test_ignore_outer_array_true": {"inferred_first"},
    "array_handling_test.py::test_mixed_json_formats": {"inferred_first"},
    "array_handling_test.py::test_ndjson_format": {"inferred_first"},
    "arrow_output_test.py::test_refused": {"inferred_first"},
    "arrow_output_test.py::test_requested_schema_not_a_schema": {"inferred_first"},
    "arrow_output_test.py::test_requested_schema_of_other_data": {"inferred_first"},
    "arrow_output_test.py::test_requested_schema_of_the_same_data": {"inferred_first"},
    "arrow_output_test.py::test_stream_holds_the_parquet_output": {"inferred_first"},
    "arrow_output_test.py::test_stream_is_read_once": {"inferred_first"},
    "avro_schema_parquet_test.py::test_a_schema_not_fitting_the_target_is_not_used": {
        "inferred_first"
    },
    "avro_schema_parquet_test.py::test_a_wider_schema_decodes_the_same_rows": {
        "inferred_first"
    },
    "avro_schema_parquet_test.py::test_extracted_rows_decode_as_inferred": {
        "inferred_first"
    },
    "avro_schema_parquet_test.py::test_invalid_schema_raises": {"inferred_first"},
    "avro_schema_parquet_test.py::test_rows_that_do_not_fit_are_inferred": {
        "inferred_first"
    },
    "avro_schema_parquet_test.py::test_the_inferred_schema_decodes_without_inference": {
        "inferred_first"
    },
    "avro_schema_test.py::test_a_wider_schema_gives_the_same_rows": {"inferred_first"},
    "avro_schema_test.py::test_fields_the_rows_lack_are_null": {"inferred_first"},
    "avro_schema_test.py::test_given_the_inferred_schema_the_same": {"inferred_first"},
    "avro_schema_test.py::test_inference_options_do_not_apply": {
        "one_read",
        "inferred_first",
    },
    "avro_schema_test.py::test_inferred_schema_is_the_one_given": {"inferred_first"},
    "avro_schema_test.py::test_invalid_schema_raises": {"inferred_first"},
    "core_test.py::test_invalid_json": {"no_output"},
    "core_test.py::test_invalid_ndjson_format": {"no_output"},
    "core_test.py::test_quoted_brace_does_not_hide_extra_documents": {
        "inferred_first",
        "no_output",
    },
    "decode_dtype_test.py::test_cases_inferred_dtype": {
        "one_read",
        "inferred_first",
        "not_covered",
    },
    "decode_dtype_test.py::test_cases_leaf_changed": {
        "one_read",
        "inferred_first",
        "not_covered",
    },
    "decode_dtype_test.py::test_cases_reshaped_dtype": {
        "one_read",
        "inferred_first",
        "not_covered",
    },
    "decode_dtype_test.py::test_claims_fixture": {"inferred_first", "not_covered"},
    "decode_dtype_test.py::test_random_rows": {"one_read", "inferred_first"},
    "decode_dtype_test.py::test_sitelinks": {"inferred_first", "not_covered"},
    "decode_dtype_test.py::test_sitelinks_leaf_changed": {
        "inferred_first",
        "not_covered",
    },
    "decode_typed_test.py::test_cases": {"one_read", "inferred_first", "not_covered"},
    "decode_typed_test.py::test_claims_fixture": {"inferred_first", "not_covered"},
    "decode_typed_test.py::test_random_rows": {"one_read", "inferred_first"},
    "field_order_test.py::test_field_order_with_arrays": {"inferred_first"},
    "forced_map_soundness_test.py::test_forced_maps_keep_every_value": {
        "inferred_first"
    },
    "forced_map_soundness_test.py::test_known_gaps_keep_every_value": {
        "inferred_first"
    },
    "in_place_test.py::test_debug_still_counts_distinct_schemas": {
        "one_read",
        "not_covered",
    },
    "in_place_test.py::test_only_the_switch_reads_in_place": {
        "inferred_first",
        "not_covered",
    },
    "in_place_test.py::test_same_results_in_place": {"inferred_first", "not_covered"},
    "map_dtype_test.py::test_nested_maps": {"inferred_first"},
    "no_unify_test.py::test_infer_json_schema_method_matches_the_expression": {
        "inferred_first"
    },
    "no_unify_test.py::test_infer_polars_schema_honours_no_unify": {"inferred_first"},
    "no_unify_test.py::test_no_unify_keeps_the_record": {"inferred_first"},
    "no_unify_test.py::test_normalise_json_honours_no_unify": {"inferred_first"},
    "normalise_test.py::test_force_scalar_promotion": {"one_read", "not_covered"},
    "normalise_test.py::test_normalise_map_currently_expands_to_struct": {
        "inferred_first"
    },
    "normalise_test.py::test_normalise_object_or_array": {"inferred_first"},
    "normalise_test.py::test_normalise_record_expands_to_struct": {"inferred_first"},
    "normalise_test.py::test_normalise_scalar_to_map_kv": {"inferred_first"},
    "normalise_test.py::test_normalise_scalar_to_map_mapping": {"inferred_first"},
    "normalise_test.py::test_normalise_string_or_array": {"inferred_first"},
    "normalise_test.py::test_normalise_string_or_array_rev": {"inferred_first"},
    "normalise_test.py::test_normalise_union_coercion": {
        "inferred_first",
        "not_covered",
    },
    "normalise_test.py::test_scalar_object_union_keeps_scalar_by_default": {
        "inferred_first"
    },
    "normalise_test.py::test_string_coercion_disabled_by_default": {"inferred_first"},
    "normalise_test.py::test_string_coercion_enabled": {
        "inferred_first",
        "not_covered",
    },
    "one_read_faults_test.py::test_a_record_of_maps_is_not_a_map_of_maps": {
        "inferred_first"
    },
    "one_read_faults_test.py::test_like_fields_first_seen_late_keep_their_values": {
        "inferred_first"
    },
    "one_read_faults_test.py::test_metadata_of_a_unified_map_is_as_before": {
        "inferred_first"
    },
    "parquet_round_trip_test.py::test_normalize_writes_metadata": {"inferred_first"},
    "parquet_round_trip_test.py::test_roundtrip_normalize_and_decode": {
        "inferred_first"
    },
    "parquet_test.py::test_infer_from_parquet": {"inferred_first"},
    "parquet_test.py::test_infer_from_parquet_avro_mode": {"inferred_first"},
    "parquet_test.py::test_infer_from_parquet_to_file": {"inferred_first"},
    "parquet_test.py::test_infer_from_parquet_with_debug": {"inferred_first"},
    "parquet_test.py::test_normalise_from_parquet": {"inferred_first"},
    "parquet_test.py::test_normalise_from_parquet_different_encodings": {
        "inferred_first"
    },
    "parquet_test.py::test_normalise_from_parquet_empty_as_null": {"inferred_first"},
    "parquet_test.py::test_normalise_from_parquet_keeps_null_rows_and_columns": {
        "inferred_first"
    },
    "parquet_test.py::test_normalise_from_parquet_typed_matches_json_decode": {
        "inferred_first"
    },
    "parquet_test.py::test_normalise_parquet_custom_output_column": {"inferred_first"},
    "parquet_test.py::test_normalise_parquet_in_place": {"inferred_first"},
    "prune_test.py::test_prune_claims_bad_snaks": {"inferred_first", "not_covered"},
    "prune_test.py::test_prune_output": {"inferred_first", "not_covered"},
    "prune_test.py::test_prune_requires_output_path": {"inferred_first", "not_covered"},
    "prune_test.py::test_prune_schema": {"inferred_first", "not_covered"},
    "prune_test.py::test_without_prune_bad_snaks_kept": {
        "inferred_first",
        "not_covered",
    },
    "stream_decode_test.py::test_normalise_json_decoded": {
        "one_read",
        "inferred_first",
        "not_covered",
        "no_output",
    },
    "stream_decode_test.py::test_pruned_values_keep_their_rows": {
        "inferred_first",
        "not_covered",
    },
    "stream_decode_test.py::test_streamed_rows_are_the_tape_s": {
        "inferred_first",
        "not_covered",
        "no_output",
    },
    "target_schema_test.py::test_a_field_the_target_lacks_is_rejected_and_nothing_written": {
        "inferred_first"
    },
    "target_schema_test.py::test_metadata_keeps_the_inferred_schema": {
        "inferred_first"
    },
    "target_schema_test.py::test_schema_check_none_drops_fields_the_target_lacks": {
        "inferred_first"
    },
    "target_schema_test.py::test_schema_check_strict_rejects_missing_fields": {
        "inferred_first"
    },
    "target_schema_test.py::test_schema_needs_typed_output": {"inferred_first"},
    "target_schema_test.py::test_target_schema_file_is_laid_out_as_polars_writes_it": {
        "inferred_first"
    },
    "target_schema_test.py::test_target_schema_struct_column": {"inferred_first"},
    "target_schema_test.py::test_target_schema_unnested_equals_polars_conformance": {
        "inferred_first"
    },
    "unify_maps_test.py::test_unify_maps_creates_unified_map": {"inferred_first"},
    "unify_maps_test.py::test_unify_maps_normalisation": {"inferred_first"},
    "unify_maps_test.py::test_unify_maps_with_scalar_promotion": {"inferred_first"},
    "unify_maps_test.py::test_wrap_scalars_promotes_scalar_to_map": {"inferred_first"},
    "unify_maps_test.py::test_wrap_scalars_promotes_scalar_to_map_normalisation": {
        "inferred_first"
    },
    "unify_maps_test.py::test_wrap_scalars_promotes_scalar_to_record": {
        "inferred_first"
    },
    "unify_maps_test.py::test_wrap_scalars_promotes_scalar_to_record_normalisation": {
        "inferred_first"
    },
    "union_reorder_test.py::test_union_reordering_gives_stable_schema": {
        "inferred_first"
    },
}

TYPED = rust.normalise_json_typed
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


def usually(call):
    """The call's outcome with the rows inferred and then decoded."""
    rust._typed_usual_route_only(True)
    try:
        return outcome(call)
    finally:
        rust._typed_usual_route_only(False)


def same_typed(once, usual):
    """The same Series and exact Avro schema, or both none."""
    assert (once is None) == (usual is None)
    if once is not None:
        assert once[1] == usual[1], "Avro schema"
        assert once[0].dtype == usual[0].dtype
        assert once[0].equals(usual[0], null_equal=True)


def shadow(series: pl.Series, options: dict, routes: set[str]):
    """Decode a column's rows by both routes, repeated, and record how they were read."""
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
    taken = decode_both(rows, options)
    routes |= taken
    if taken == {"not_covered"}:
        # The same rows without what is not covered, so that they are read once all the same
        rows = rows.filter(rows.str.strip_chars() != "")
        covered = options | dict(
            force_scalar_promotion=None, coerce_strings=False, max_builders=None
        )
        switches = ("GENSON_STREAM_DECODE", "GENSON_IN_PLACE")
        set_by_test = {k: os.environ.pop(k) for k in switches if k in os.environ}
        try:
            routes |= decode_both(rows, covered)
        finally:
            os.environ.update(set_by_test)


def decode_both(rows: pl.Series, options: dict) -> set[str]:
    """The route rows took, having checked their output against the usual route's."""
    kwargs = orjson.dumps(
        polars_genson._normalise_kwargs(**DEFAULTS | options)
    ).decode()
    usual, usual_error = usually(lambda: TYPED(rows, kwargs))
    rust._typed_routes_taken()
    once, error = outcome(lambda: TYPED(rows, kwargs))
    taken = {route for route, _ in rust._typed_routes_taken()}
    assert error == usual_error
    same_typed(once, usual)
    return {"no_output"} if usual is None else taken


DEFAULTS = {
    name: p.default
    for name, p in inspect.signature(
        polars_genson.GensonNamespace.normalise_json
    ).parameters.items()
    if name in OPTIONS
}


def install(monkeypatch) -> set[str]:
    """Have the package's calls checked against both routes. Gives the set of routes taken."""
    routes: set[str] = set()

    def typed(series, kwargs_json):
        usual, usual_error = usually(lambda: TYPED(series, kwargs_json))
        once, error = outcome(lambda: TYPED(series, kwargs_json))
        assert error == usual_error
        same_typed(once, usual)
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
                result, error = way(lambda: FROM_PARQUET(**kwargs | paths))
                if result is not None:
                    result = pl.DataFrame(result)
                files = {
                    o: (
                        pl.read_parquet(p),
                        polars_genson.read_parquet_metadata(p),
                    )
                    for o, p in paths.items()
                    if os.path.exists(p)
                }
                return result, error, files

            usual, usual_error, usual_files = run(usually, "usual")
            once, error, files = run(outcome, "once")
        assert error == usual_error
        assert files.keys() == usual_files.keys()
        frames = [(once, usual)] if once is not None else []
        for name, (frame, metadata) in files.items():
            frames.append((frame, usual_files[name][0]))
            assert metadata == usual_files[name][1], f"metadata of {name}"
        for frame, usual_frame in frames:
            assert frame.schema == usual_frame.schema
            assert frame.equals(usual_frame)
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
    """Fail a test whose rows took another route than those expected of it."""
    name = f"{node.path.name}::{node.originalname}"
    if out := os.environ.get("GENSON_SHOW_ROUTES"):
        with open(out, "a") as f:
            f.write(f"{name} {' '.join(sorted(routes))}\n")
        return
    unexpected = routes - FALLBACKS.get(name, {"one_read"})
    assert not unexpected, (
        f"{name}: rows were {unexpected}: if that is meant, name the test in FALLBACKS"
    )
