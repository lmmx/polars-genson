//! `infer_json_schema_from_strings` for the crate's unit tests, as `tests/common` gives it to
//! the integration tests: each call also checks the rows read the other ways.

#[cfg(all(feature = "avro", feature = "parquet"))]
use crate as lib;

#[cfg(all(feature = "avro", feature = "parquet"))]
#[path = "both_routes.rs"]
pub mod both_routes;

#[cfg(not(all(feature = "avro", feature = "parquet")))]
pub use crate::infer_json_schema_from_strings;
#[cfg(all(feature = "avro", feature = "parquet"))]
pub use both_routes::infer_json_schema_from_strings;

/// The tests with rows not inferred in place or not all streamed, and what those take.
#[cfg(all(feature = "avro", feature = "parquet"))]
const FALLBACKS: &[(&str, &[both_routes::Taken])] = {
    use both_routes::Taken::*;
    &[
        ("test_empty_input", &[Rejected, NotTyped]),
        ("test_empty_list_beside_a_record", &[Taped]),
        (
            "test_empty_list_beside_scalars_decodes_their_values",
            &[Taped],
        ),
        ("test_invalid_json_variants", &[Rejected, NotTyped]),
        ("test_invalid_ndjson_line", &[Rejected, NotTyped]),
        (
            "test_key_missing_from_an_empty_object_is_not_required",
            &[ByRow, Taped],
        ),
        ("test_mixed_valid_and_empty_strings", &[Taped]),
        ("test_ndjson_parsing", &[ByRow, Taped]),
        (
            "test_normalise_to_json_matches_the_value_path",
            &[ByRow, Rejected, Taped, NotTyped],
        ),
        ("test_plan_matches_the_schema_reading_path", &[Taped]),
        ("test_pruned_values_are_the_input_at_their_paths", &[Taped]),
        (
            "test_rows_with_one_record_name_for_two_shapes_normalise",
            &[Taped],
        ),
        (
            "test_scalar_unification_ndjson_mixed_nullable_formats",
            &[ByRow, Taped],
        ),
        ("test_schema_config_variations", &[ByRow, Taped]),
        (
            "test_typed_decode_matches_the_value_path",
            &[ByRow, Rejected, Taped, NotTyped],
        ),
        (
            "test_union_of_an_array_and_other_branches_keeps_their_values",
            &[Taped],
        ),
        (
            "test_union_of_an_array_and_other_kinds_holds_every_value",
            &[Taped],
        ),
        ("test_very_long_invalid_json", &[Rejected, NotTyped]),
        (
            "test_wrap_root_ndjson_matches_wrapping_by_hand",
            &[ByRow, Taped],
        ),
    ]
};
