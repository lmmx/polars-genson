use pyo3::prelude::*;

mod arrow_stream;
mod expressions;
mod parquet_io;
mod schema;
mod typed;

use parquet_io::{
    infer_from_parquet, normalise_from_parquet, read_parquet_metadata, schema_incompatibilities,
    write_parquet,
};
use schema::{json_to_schema, schema_to_json};
use typed::normalise_json_typed;

#[pyfunction]
fn avro_to_polars_fields(schema_json: String, debug: bool) -> PyResult<Vec<(String, String)>> {
    use polars_jsonschema_bridge::{schema_to_polars_fields, SchemaFormat};

    let schema: serde_json::Value = serde_json::from_str(&schema_json)
        .map_err(|e| pyo3::exceptions::PyValueError::new_err(format!("Invalid JSON: {}", e)))?;

    let fields = schema_to_polars_fields(&schema, SchemaFormat::Avro, debug).map_err(|e| {
        pyo3::exceptions::PyRuntimeError::new_err(format!("Conversion failed: {}", e))
    })?;

    Ok(fields)
}

/// How rows were read since the last call, with how many times each way was taken (see
/// `genson_core::routes`). For the package's tests: not part of its interface.
#[pyfunction]
fn _routes_taken() -> Vec<(&'static str, usize)> {
    let taken = genson_core::routes::take();
    taken.into_iter().map(|(r, n)| (r.name(), n)).collect()
}

#[pymodule]
fn _polars_genson(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add("__version__", env!("CARGO_PKG_VERSION"))?;
    m.add_class::<arrow_stream::ArrowStream>()?;
    m.add_function(wrap_pyfunction!(json_to_schema, m)?)?;
    m.add_function(wrap_pyfunction!(schema_to_json, m)?)?;
    m.add_function(wrap_pyfunction!(infer_from_parquet, m)?)?;
    m.add_function(wrap_pyfunction!(normalise_from_parquet, m)?)?;
    m.add_function(wrap_pyfunction!(read_parquet_metadata, m)?)?;
    m.add_function(wrap_pyfunction!(write_parquet, m)?)?;
    m.add_function(wrap_pyfunction!(schema_incompatibilities, m)?)?;
    m.add_function(wrap_pyfunction!(avro_to_polars_fields, m)?)?;
    m.add_function(wrap_pyfunction!(normalise_json_typed, m)?)?;
    m.add_function(wrap_pyfunction!(_routes_taken, m)?)?;
    Ok(())
}

// Note: We don't set up a PolarsAllocator here because genson_rs already
// defines a global allocator, and Rust only allows one global allocator per binary.
// The existing allocator from genson_rs is sufficient for our needs.
