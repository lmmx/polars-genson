//! `infer_json_schema_from_strings` for the crate's unit tests, as `tests/common` gives it to
//! the integration tests: each call also checks the rows read once against the usual route.

#[cfg(all(feature = "avro", feature = "parquet"))]
use crate as lib;

#[cfg(all(feature = "avro", feature = "parquet"))]
#[path = "both_routes.rs"]
pub mod both_routes;

#[cfg(not(all(feature = "avro", feature = "parquet")))]
pub use crate::infer_json_schema_from_strings;
#[cfg(all(feature = "avro", feature = "parquet"))]
pub use both_routes::infer_json_schema_from_strings;

/// The tests whose rows are not read once, and how they are read instead.
#[cfg(all(feature = "avro", feature = "parquet"))]
const FALLBACKS: &[(&str, &[both_routes::Taken])] = {
    use both_routes::Taken::*;
    &[
        ("test_empty_input", &[NoOutput]),
        ("test_empty_list_beside_a_record", &[InferredFirst]),
        (
            "test_empty_list_beside_scalars_decodes_their_values",
            &[InferredFirst],
        ),
        ("test_force_scalar_promotion", &[Once, NotCovered]),
        (
            "test_force_scalar_promotion_nested_in_maps",
            &[InferredFirst, NotCovered],
        ),
        (
            "test_force_scalar_promotion_with_unify_maps",
            &[InferredFirst, NotCovered],
        ),
        ("test_invalid_json_variants", &[NoOutput]),
        ("test_invalid_ndjson_line", &[NoOutput]),
        (
            "test_key_missing_from_an_empty_object_is_not_required",
            &[Once, InferredFirst],
        ),
        ("test_mixed_valid_and_empty_strings", &[InferredFirst]),
        ("test_ndjson_parsing", &[InferredFirst]),
        (
            "test_normalise_to_json_matches_the_value_path",
            &[Once, InferredFirst, NoOutput],
        ),
        (
            "test_plan_matches_the_schema_reading_path",
            &[Once, InferredFirst],
        ),
        (
            "test_pruned_values_are_the_input_at_their_paths",
            &[Once, InferredFirst],
        ),
        (
            "test_rows_with_one_record_name_for_two_shapes_normalise",
            &[InferredFirst],
        ),
        (
            "test_scalar_unification_ndjson_mixed_nullable_formats",
            &[InferredFirst],
        ),
        (
            "test_scalar_vs_mixed_type_object_unification",
            &[InferredFirst],
        ),
        ("test_schema_config_variations", &[InferredFirst]),
        ("test_schema_inference_nested_anyof", &[InferredFirst]),
        ("test_schema_inference_root_anyof", &[InferredFirst]),
        (
            "test_typed_decode_matches_the_value_path",
            &[Once, InferredFirst, NoOutput],
        ),
        (
            "test_unify_maps_with_empty_objects",
            &[InferredFirst, NotCovered],
        ),
        (
            "test_union_of_an_array_and_other_branches_keeps_their_values",
            &[InferredFirst],
        ),
        (
            "test_union_of_an_array_and_other_kinds_holds_every_value",
            &[InferredFirst],
        ),
        ("test_very_long_invalid_json", &[NoOutput]),
        (
            "test_wrap_root_ndjson_matches_wrapping_by_hand",
            &[InferredFirst],
        ),
        ("test_wrap_scalars_in_map_of_records", &[InferredFirst]),
    ]
};
