//! Schema inference and typed normalisation in one read of the rows.
//!
//! The usual route reads each row twice: once to infer the Avro schema, once to decode the
//! row into Arrow against it. Here each batch of rows is read once, into columns that take
//! their types from the values as they come (`columns`). The batches' schemas are then
//! merged and written as inference would, and each batch's columns fitted to the result:
//! fields reordered, missing ones filled with nulls, integers widened to floats.
//!
//! The schema and the values are those of the usual route. Only rows of records are read so.
//! Where an object could be a map (it has `map_threshold` keys or more, or a type is forced),
//! or a batch cannot be read into columns (a union, a repeated key), `infer_and_decode`
//! returns `None` and the caller takes the usual route for all the rows. Which objects are
//! maps, and what their values unify to, is thus left to inference alone.

mod columns;
mod direct;

use crate::normalise::{MapEncoding, NormaliseConfig};
use crate::schema::core::SchemaInferenceConfig;
use crate::schema::in_place_chosen;
use arrow::array::StructArray;
use arrow::datatypes::Fields;
use std::panic::{catch_unwind, AssertUnwindSafe};

/// Rows normalised into Arrow, with the Avro schema inferred from them.
#[derive(Debug)]
pub struct Decoded {
    /// The Avro schema, as JSON text
    pub avro_schema_json: String,
    /// The Arrow fields of that schema
    pub fields: Fields,
    /// The rows, in order, a null row as a null struct
    pub batches: Vec<StructArray>,
}

/// Bytes in the first row from which one batch is tried alone before the rest: a batch of
/// such rows that has to be given up is costly in time and memory, on every thread at once.
const GIANT_ROW_BYTES: usize = 32 * 1024;

/// Infer the rows' Avro schema and normalise them against it, reading each row once.
///
/// `None` where the options or the rows are not covered (see the module), or
/// `GENSON_IN_PLACE` asks for another reader: the caller then infers and normalises
/// separately, which gives the result or raises the error.
pub fn infer_and_decode(
    rows: &[Option<&str>],
    infer_cfg: &SchemaInferenceConfig,
    norm_cfg: &NormaliseConfig,
) -> Option<Decoded> {
    let covered = infer_cfg.avro
        && !in_place_chosen()
        && !infer_cfg.debug
        && infer_cfg.max_builders.is_none()
        && infer_cfg.force_field_types.is_empty()
        && infer_cfg.force_parent_field_types.is_empty()
        && infer_cfg.force_scalar_promotion.is_empty()
        && infer_cfg.wrap_root == norm_cfg.wrap_root
        && matches!(infer_cfg.delimiter, None | Some(b'\n'))
        && !norm_cfg.coerce_string
        && norm_cfg.map_encoding != MapEncoding::Entries
        && rows.iter().flatten().any(|s| !s.trim().is_empty());
    if !covered {
        return None;
    }
    catch_unwind(AssertUnwindSafe(|| {
        columns::read_once(rows, infer_cfg, norm_cfg)
    }))
    .ok()?
}
