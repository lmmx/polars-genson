//! Schema inference and typed normalisation in one read of the rows.
//!
//! The usual route reads each row twice: once to infer the Avro schema, once to decode the
//! row into Arrow against it. Here each batch of rows is read once, into columns that take
//! their types from the values as they come (`columns`). The batches' schemas are then
//! merged and rewritten as inference would, and each batch's columns fitted to the result:
//! fields reordered, missing ones filled with nulls, integers widened to floats. A batch
//! that cannot be fitted (a record that turns out to be a map) is decoded from its text,
//! against the schema already inferred. Where any batch cannot be read into columns at all (a
//! union, a repeated key), all the rows are inferred and then decoded.
//!
//! The schema and the values are those of the usual route. Where that is not certain,
//! `infer_and_decode` returns `None` and the caller takes the usual route.

mod columns;
mod direct;

use crate::normalise::{MapEncoding, NormaliseConfig, NormalisePlan};
use crate::schema::core::SchemaInferenceConfig;
use crate::schema::{in_place_chosen, infer_to_rewritten_dag};
use arrow::array::StructArray;
use arrow::datatypes::Fields;
use direct::{
    compile_from_dag, decode_chunk_direct, materialize_avro_value_for_fallback, FallbackDecoder,
};
use rayon::prelude::*;
use std::collections::HashSet;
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
    /// How many of the batches were read a second time to decode them
    pub reread: usize,
    /// Whether the schema came from the usual inference, not from the columns
    pub inferred_first: bool,
}

/// How rows were read. The result is the same by each, so tests that mean to cover reading
/// once check the route as well.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    /// Inferred and decoded in one read of every row
    OneRead,
    /// Inferred from the columns, with some or all batches then decoded from their text
    Reread,
    /// The columns given up: inferred the usual way, then decoded
    InferredFirst,
}

impl Decoded {
    /// How the rows were read
    pub fn route(&self) -> Route {
        match (self.inferred_first, self.reread) {
            (true, _) => Route::InferredFirst,
            (false, 0) => Route::OneRead,
            _ => Route::Reread,
        }
    }
}

/// Whether `infer_and_decode` takes on these rows and options.
pub fn covers(
    rows: &[Option<&str>],
    infer_cfg: &SchemaInferenceConfig,
    norm_cfg: &NormaliseConfig,
) -> bool {
    infer_cfg.avro
        && !in_place_chosen()
        && !infer_cfg.debug
        && infer_cfg.max_builders.is_none()
        && infer_cfg.force_scalar_promotion.is_empty()
        && infer_cfg.wrap_root == norm_cfg.wrap_root
        && matches!(infer_cfg.delimiter, None | Some(b'\n'))
        && !norm_cfg.coerce_string
        && norm_cfg.map_encoding != MapEncoding::Entries
        && rows.iter().flatten().any(|s| !s.trim().is_empty())
}

/// Infer the rows' Avro schema and normalise them against it, reading each row once where
/// the data allows.
///
/// `None` where the options are not covered (or `GENSON_IN_PLACE` asks for another reader),
/// or the rows fail to be read: the caller then infers and normalises separately, which gives
/// the result or raises the error.
pub fn infer_and_decode(
    rows: &[Option<&str>],
    infer_cfg: &SchemaInferenceConfig,
    norm_cfg: &NormaliseConfig,
) -> Option<Decoded> {
    if !covers(rows, infer_cfg, norm_cfg) {
        return None;
    }
    catch_unwind(AssertUnwindSafe(|| {
        columns::read_once(rows, infer_cfg, norm_cfg)
    }))
    .ok()?
    .ok()
}

/// Bytes in the first row from which one batch is tried alone before the rest: a batch of
/// such rows that has to be given up is costly in time and memory, on every thread at once.
const GIANT_ROW_BYTES: usize = 32 * 1024;

/// Infer the schema first, then decode the rows against it, without building either schema
/// as a `Value`: for rows `columns` cannot read in one go.
fn infer_then_decode(
    rows: &[Option<&str>],
    infer_cfg: &SchemaInferenceConfig,
    norm_cfg: &NormaliseConfig,
) -> Result<Decoded, String> {
    infer_then_decode_with(rows, infer_cfg, norm_cfg, true)
}

/// `infer_then_decode`, going straight to the fallback decoder unless `try_direct_decode`.
fn infer_then_decode_with(
    rows: &[Option<&str>],
    infer_cfg: &SchemaInferenceConfig,
    norm_cfg: &NormaliseConfig,
    try_direct_decode: bool,
) -> Result<Decoded, String> {
    let present: Vec<&str> = rows.iter().flatten().copied().collect();
    let (mut dag, rewritten_root) = infer_to_rewritten_dag(&present, infer_cfg)?;
    drop(present);

    let no_prune = HashSet::new();
    let native_map = norm_cfg.map_encoding == MapEncoding::Mapping;
    let compiled = compile_from_dag(&mut dag, rewritten_root, native_map)?;

    let batch_rows = rows.len().div_ceil(rayon::current_num_threads() * 4).max(1);

    let first_non_empty_len = rows
        .iter()
        .flatten()
        .find(|s| !s.trim().is_empty())
        .map_or(0, |s| s.len());

    if try_direct_decode && compiled.direct_admitted && !compiled.fields.is_empty() {
        // Giant rows: try one batch alone, so that a schema the direct decoder gives up on
        // everywhere does not cost an attempt, and its memory, on every thread
        let scout_first = first_non_empty_len >= GIANT_ROW_BYTES && rows.len() > batch_rows;
        let fast_res_opt: Option<Vec<(Option<StructArray>, usize)>> = if scout_first {
            let chunk0 = &rows[..batch_rows];
            match decode_chunk_direct(&compiled.root, &compiled.fields, norm_cfg, chunk0) {
                Some(arr0) => {
                    let mut rest: Vec<(Option<StructArray>, usize)> = rows[batch_rows..]
                        .par_chunks(batch_rows)
                        .enumerate()
                        .map(|(b, chunk)| {
                            (
                                decode_chunk_direct(
                                    &compiled.root,
                                    &compiled.fields,
                                    norm_cfg,
                                    chunk,
                                ),
                                b + 1,
                            )
                        })
                        .collect();
                    let mut all = Vec::with_capacity(rest.len() + 1);
                    all.push((Some(arr0), 0));
                    all.append(&mut rest);
                    Some(all)
                }
                None => None,
            }
        } else {
            Some(
                rows.par_chunks(batch_rows)
                    .enumerate()
                    .map(|(b, chunk)| {
                        (
                            decode_chunk_direct(&compiled.root, &compiled.fields, norm_cfg, chunk),
                            b,
                        )
                    })
                    .collect(),
            )
        };

        if let Some(fast_res) = fast_res_opt {
            let need_fb = fast_res.iter().any(|(a, _)| a.is_none());
            if !need_fb {
                drop(dag);
                let batches: Vec<StructArray> =
                    fast_res.into_iter().filter_map(|(arr, _)| arr).collect();
                return Ok(Decoded {
                    avro_schema_json: compiled.avro_schema_json,
                    fields: compiled.fields,
                    reread: batches.len(),
                    inferred_first: true,
                    batches,
                });
            }

            let fallback_avro_val =
                materialize_avro_value_for_fallback(Some((&mut dag, rewritten_root)), &compiled);
            let fallback_plan = NormalisePlan::new(&fallback_avro_val, norm_cfg, &no_prune);
            let fb_decoder = FallbackDecoder::new(&fallback_plan, &compiled.fields);
            drop(dag);

            let batches: Vec<StructArray> = fast_res
                .into_par_iter()
                .map(|(arr, b)| match arr {
                    Some(arr) => Ok(arr),
                    None => {
                        let start = b * batch_rows;
                        let end = (start + batch_rows).min(rows.len());
                        fb_decoder.decode_chunk(&rows[start..end])
                    }
                })
                .collect::<Result<_, String>>()?;
            return Ok(Decoded {
                avro_schema_json: compiled.avro_schema_json,
                fields: compiled.fields,
                reread: batches.len(),
                inferred_first: true,
                batches,
            });
        }
    }

    // The direct decoder does not cover the schema, or gave up on the batch tried alone
    let avro_val = materialize_avro_value_for_fallback(Some((&mut dag, rewritten_root)), &compiled);
    drop(dag);
    let plan = NormalisePlan::new(&avro_val, norm_cfg, &no_prune);
    let fb_decoder = FallbackDecoder::new(&plan, &compiled.fields);
    let batches: Vec<StructArray> = rows
        .par_chunks(batch_rows)
        .map(|chunk| fb_decoder.decode_chunk(chunk))
        .collect::<Result<_, String>>()?;
    Ok(Decoded {
        avro_schema_json: compiled.avro_schema_json,
        fields: compiled.fields,
        reread: batches.len(),
        inferred_first: true,
        batches,
    })
}
