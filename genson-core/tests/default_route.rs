//! `infer_json_schema_only` reads rows in place where that covers them. (A test binary of its
//! own, as the counts of the ways taken are the process's.)
use genson_core::routes::{take, Route};
use genson_core::{infer_json_schema_only, SchemaInferenceConfig};

#[test]
fn rows_are_inferred_in_place_by_default() {
    let rows: Vec<String> = (0..40)
        .map(|i| format!(r#"{{"id":{i},"labels":{{"Q{i}":{{"v":"x"}}}}}}"#))
        .collect();
    let config = SchemaInferenceConfig {
        map_threshold: 0,
        ..Default::default()
    };
    infer_json_schema_only(&rows, config.clone()).unwrap();
    assert_eq!(take(), [(Route::InPlace, 1)]);
    // A field forced to be a map is what it leaves to the other way
    let forced = SchemaInferenceConfig {
        force_field_types: [("labels".to_string(), "map".to_string())].into(),
        ..config
    };
    infer_json_schema_only(&rows, forced).unwrap();
    assert_eq!(take(), [(Route::ByRow, 1)]);
}
