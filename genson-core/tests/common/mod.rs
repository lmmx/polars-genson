//! `infer_json_schema_from_strings` for the integration tests. With the features typed output
//! needs, each call also checks the rows read once against the usual route, and how they were
//! read (see `src/tests/both_routes.rs`). Without them there is only the one route.

#[cfg(all(feature = "avro", feature = "parquet"))]
use super::FALLBACKS;
#[cfg(all(feature = "avro", feature = "parquet"))]
use genson_core as lib;

#[cfg(all(feature = "avro", feature = "parquet"))]
#[path = "../../src/tests/both_routes.rs"]
pub mod both_routes;

#[cfg(all(feature = "avro", feature = "parquet"))]
pub use both_routes::infer_json_schema_from_strings;
#[cfg(not(all(feature = "avro", feature = "parquet")))]
pub use genson_core::infer_json_schema_from_strings;
