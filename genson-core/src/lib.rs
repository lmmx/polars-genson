#[cfg(not(panic = "unwind"))]
compile_error!("genson-core requires panic=unwind to catch genson-rs panics. Set [profile.*].panic = \"unwind\" in Cargo.toml.");

#[cfg(feature = "parquet")]
pub mod conform;
#[cfg(not(feature = "dag-typed-ir"))]
mod dag;
#[cfg(feature = "dag-typed-ir")]
mod dag_typed_ir;
#[cfg(feature = "dag-typed-ir")]
use dag_typed_ir as dag;
pub mod extract;
pub mod genson_rs;
#[cfg(feature = "avro")]
pub mod normalise;
#[cfg(all(feature = "avro", feature = "parquet"))]
pub mod one_pass;
#[cfg(feature = "parquet")]
pub mod parquet;
#[doc(hidden)]
pub mod phase;
#[cfg(test)]
#[path = "tests/routes.rs"]
mod routes;
pub mod schema;
mod tape;
mod value;

// Re-export commonly used items
pub use schema::{
    infer_json_schema_from_strings, infer_json_schema_only, DebugVerbosity, SchemaInferenceConfig,
    SchemaInferenceResult,
};

/// Helper function to infer JSON schema from a collection of JSON strings
pub fn infer_json_schema<S: AsRef<str> + Sync>(
    json_strings: &[S],
    config: Option<SchemaInferenceConfig>,
) -> Result<SchemaInferenceResult, String> {
    #[cfg(feature = "trace")]
    {
        use crustrace_mermaid::{GroupingMode, MermaidLayer};
        use tracing_subscriber::filter::LevelFilter;
        use tracing_subscriber::prelude::*;

        let mmd_layer = MermaidLayer::new()
            .with_mode(GroupingMode::MergeByName)
            .with_params_mode(crustrace_mermaid::ParamRenderMode::SingleNodeGrouped);

        tracing_subscriber::registry()
            .with(
                tracing_subscriber::fmt::layer()
                    .with_span_events(
                        tracing_subscriber::fmt::format::FmtSpan::ENTER
                            | tracing_subscriber::fmt::format::FmtSpan::EXIT,
                    )
                    .with_filter(LevelFilter::INFO),
            )
            .with(mmd_layer)
            .init();
    }

    infer_json_schema_from_strings(json_strings, config.unwrap_or_default())
}

/// Create a default schema inference configuration
pub fn default_config() -> SchemaInferenceConfig {
    SchemaInferenceConfig::default()
}
