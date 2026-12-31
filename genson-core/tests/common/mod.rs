//! `infer_json_schema_from_strings` for the integration tests. With the features typed output
//! needs, each call also checks the rows read the other ways, and which way they went (see
//! `src/tests/both_routes.rs`). Without them it only infers.

#[cfg(all(feature = "avro", feature = "parquet"))]
use super::FALLBACKS;
#[cfg(all(feature = "avro", feature = "parquet"))]
use genson_core as lib;

#[cfg(all(feature = "avro", feature = "parquet"))]
#[path = "../../src/tests/both_routes.rs"]
pub mod both_routes;

#[cfg(all(feature = "avro", feature = "parquet"))]
#[allow(unused_imports)] // (`both_ways_parity` calls `both_routes` itself)
pub use both_routes::infer_json_schema_from_strings;
#[cfg(not(all(feature = "avro", feature = "parquet")))]
pub use genson_core::infer_json_schema_from_strings;
