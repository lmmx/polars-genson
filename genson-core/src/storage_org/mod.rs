//! Cross-stage storage organisations for Genson's end-to-end cold pipeline
//! (schema inference + typed normalisation -> Arrow `StructArray` + Avro schema JSON).
//!
//! Strictly gated behind `--features storage-org` (`default = []`). Leaves all default
//! runtime behavior, `record_avro.rs`, `interned.rs`, `dag.rs`, and `Cargo.lock` untouched.

pub mod direct_pipe;
pub mod dyn_col;
pub mod shared_tape;
pub mod spec_decode;

use crate::normalise::{prune_schema, MapEncoding, NormaliseConfig, NormalisePlan, PrunedValue};
use crate::parquet::{avro_record_fields, values_to_struct_array};
use crate::schema::core::SchemaInferenceConfig;
use crate::schema::{infer_json_schema_from_strings, infer_to_rewritten_dag};
use arrow::array::StructArray;
use arrow::datatypes::Fields;
use direct_pipe::{
    compile_from_dag, decode_chunk_direct, materialize_avro_value_for_fallback,
};
use rayon::prelude::*;
use serde_json::Value;
use std::collections::HashSet;

/// Competing cross-stage storage organisations evaluated in this investigation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StorageOrg {
    /// Org 0a: Shipped `master@ae35c7a` default (`RowStates -> SchemaBuilder -> Dag -> Value
    /// -> Avro Value -> Clone -> NormalisePlan -> ArrowPlan(Tape)`).
    BaselineTape,
    /// Org 0b: Strongest shipped opt-in baseline (`master@ae35c7a` + `#335` `StreamPlan`,
    /// plus `#337` `record-avro` when compiled with `--features record-avro`).
    BaselineStream,
    /// Org 1: `DirectPipeIR` — zero-`Value` direct compilation from rewritten `Dag` to
    /// `(avro_schema_json, Arrow Fields, DirectRecord)` + direct zero-tape streaming decode.
    DirectPipeIr,
    /// Org 2: `SpecInferDecode` — prefix-seeded speculative single-pass verified infer+decode
    /// with `absent_mask` `required` tracking (SE-2/SE-3) and SE-4 global threshold check.
    SpecInferDecode,
    /// Org 3: `DynColOnePass` — single-pass schema-evolving columnar builder (`DynNode`) per
    /// parallel block with late zero-copy cross-block reconciliation (SE-6/SE-8) and per-block
    /// fallback (SE-1/SE-5/SE-9).
    DynColOnePass,
    /// Org 4 (REJECTED CONTROL): `SharedTape` — lex once into retained flat `Vec<Tok>` per
    /// block shared between S1 inference and S4 decode.
    SharedTape,
}

impl StorageOrg {
    pub fn name(self) -> &'static str {
        match self {
            StorageOrg::BaselineTape => "org0a_base_tape",
            StorageOrg::BaselineStream => "org0b_base_stream",
            StorageOrg::DirectPipeIr => "org1_direct_pipe_ir",
            StorageOrg::SpecInferDecode => "org2_spec_infer_decode",
            StorageOrg::DynColOnePass => "org3_dyn_col_one_pass",
            StorageOrg::SharedTape => "org4_shared_tape_rej",
        }
    }
}

/// Diagnostic execution counters for verifying work elimination and fallback behavior.
#[derive(Clone, Debug, Default)]
pub struct OrgStats {
    pub blocks_total: usize,
    pub blocks_fast: usize,
    pub blocks_fallback: usize,
    pub direct_schema_admitted: bool,
    pub spec_aborted: bool,
    pub lex_passes_est: f64,
}

/// Unified observable output of Genson's end-to-end cold pipeline (`infer + typed normalise`).
pub struct ColdPipeOutput {
    pub avro_schema_json: String,
    pub fields: Fields,
    pub batches: Vec<StructArray>,
    pub pruned: Vec<PrunedValue>,
    pub stats: OrgStats,
}

/// Execute the full cold pipeline (`infer + normalise -> Arrow StructArray + Avro JSON`)
/// under the chosen storage organisation.
pub fn run_cold_pipe(
    rows: &[Option<&str>],
    infer_cfg: &SchemaInferenceConfig,
    norm_cfg: &NormaliseConfig,
    prune: &HashSet<String>,
    org: StorageOrg,
) -> Result<ColdPipeOutput, String> {
    match org {
        StorageOrg::BaselineTape => run_baseline(rows, infer_cfg, norm_cfg, prune, false),
        StorageOrg::BaselineStream => run_baseline(rows, infer_cfg, norm_cfg, prune, true),
        StorageOrg::DirectPipeIr => run_direct_pipe(rows, infer_cfg, norm_cfg, prune),
        StorageOrg::SpecInferDecode => {
            spec_decode::run_spec_infer_decode(rows, infer_cfg, norm_cfg, prune)
        }
        StorageOrg::DynColOnePass => {
            dyn_col::run_dyn_col_one_pass(rows, infer_cfg, norm_cfg, prune)
        }
        StorageOrg::SharedTape => shared_tape::run_shared_tape(rows, infer_cfg, norm_cfg, prune),
    }
}

/// Shipped baseline (`Org 0a` tape / `Org 0b` stream), matching `polars-genson-py/src/parquet_io.rs`.
fn run_baseline(
    rows: &[Option<&str>],
    infer_cfg: &SchemaInferenceConfig,
    norm_cfg: &NormaliseConfig,
    prune: &HashSet<String>,
    streamed: bool,
) -> Result<ColdPipeOutput, String> {
    let mut cfg = infer_cfg.clone();
    cfg.avro = true;
    let present: Vec<&str> = rows.iter().flatten().copied().collect();
    let inferred = infer_json_schema_from_strings(&present, cfg)?;
    drop(present);
    let schema = inferred.schema;

    let mut out_schema = schema.clone();
    prune_schema(&mut out_schema, prune);
    let avro_schema_json = serde_json::to_string(&out_schema).map_err(|e| e.to_string())?;
    let native_map = norm_cfg.map_encoding == MapEncoding::Mapping;
    let fields = avro_record_fields(&out_schema, native_map)?;

    let plan = NormalisePlan::new(&schema, norm_cfg, prune);
    let typed_plan = plan.to_typed(&fields, false, streamed);

    let batch_rows = rows
        .len()
        .div_ceil(rayon::current_num_threads() * 4)
        .max(1);

    let res: Result<Vec<(StructArray, Vec<PrunedValue>)>, String> = rows
        .par_chunks(batch_rows)
        .enumerate()
        .map(|(b, chunk)| {
            if let Some((arr, pr)) = typed_plan
                .as_ref()
                .and_then(|p| p.normalise(chunk, b * batch_rows))
            {
                return Ok((arr, pr));
            }
            let mut vals = Vec::with_capacity(chunk.len());
            let mut pr_all = Vec::new();
            for (i, s) in chunk.iter().enumerate() {
                let Some(s) = s else {
                    vals.push(Value::Null);
                    continue;
                };
                let v = serde_json::from_str(s).unwrap_or(Value::Null);
                let (norm, mut pr) = plan.normalise(v);
                for p in &mut pr {
                    p.row = b * batch_rows + i;
                }
                pr_all.extend(pr);
                vals.push(norm);
            }
            values_to_struct_array(&vals, &fields).map(|a| (a, pr_all))
        })
        .collect();
    let (batches, pr_nested): (Vec<_>, Vec<_>) = res?.into_iter().unzip();
    let nb = batches.len();
    Ok(ColdPipeOutput {
        avro_schema_json,
        fields,
        batches,
        pruned: pr_nested.into_iter().flatten().collect(),
        stats: OrgStats {
            blocks_total: nb,
            blocks_fast: nb,
            blocks_fallback: 0,
            direct_schema_admitted: false,
            spec_aborted: false,
            lex_passes_est: 2.0,
        },
    })
}

/// Giant-row byte threshold above which single-row scouting avoids concurrent multi-thread
/// giant-row bail spikes and wasted full-corpus decode attempts.
pub(crate) const GIANT_ROW_BYTES: usize = 32 * 1024;

/// Org 1 (`DirectPipeIR`): Stage 1 standard inference -> rewritten `Dag` -> zero-`Value`
/// direct compilation (`compile_from_dag`) -> direct zero-tape streaming decode.
pub(crate) fn run_direct_pipe(
    rows: &[Option<&str>],
    infer_cfg: &SchemaInferenceConfig,
    norm_cfg: &NormaliseConfig,
    prune: &HashSet<String>,
) -> Result<ColdPipeOutput, String> {
    run_direct_pipe_with_mode(rows, infer_cfg, norm_cfg, prune, true)
}

/// Internal variant allowing callers (e.g. `Org 3` after a proven Pass-1 bail on row 0) to
/// bypass `decode_chunk_direct` and go straight to parallel `FallbackDecoder` (`StreamPlan`).
pub(crate) fn run_direct_pipe_with_mode(
    rows: &[Option<&str>],
    infer_cfg: &SchemaInferenceConfig,
    norm_cfg: &NormaliseConfig,
    prune: &HashSet<String>,
    try_direct_decode: bool,
) -> Result<ColdPipeOutput, String> {
    let mut cfg = infer_cfg.clone();
    cfg.avro = true;
    let present: Vec<&str> = rows.iter().flatten().copied().collect();
    let (mut dag, rewritten_root, _) = infer_to_rewritten_dag(&present, &cfg)?;
    drop(present);

    let native_map = norm_cfg.map_encoding == MapEncoding::Mapping;
    let compiled = compile_from_dag(&mut dag, rewritten_root, prune, native_map)?;

    let batch_rows = rows
        .len()
        .div_ceil(rayon::current_num_threads() * 4)
        .max(1);

    let first_non_empty_len = rows
        .iter()
        .flatten()
        .find(|s| !s.trim().is_empty())
        .map_or(0, |s| s.len());

    // If directly admitted and no active pruning in schema, decode straight from `DirectRecord`!
    if try_direct_decode
        && compiled.direct_admitted
        && !compiled.fields.is_empty()
        && !compiled.root.has_pruning
    {
        // For giant rows, scout chunk 0 on 1 thread first so a schema-wide direct-decode
        // bail (e.g. scalar-promoted `{object, string}` record) never burns N concurrent giant
        // attempts or spikes 4T peak live heap.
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
                                decode_chunk_direct(&compiled.root, &compiled.fields, norm_cfg, chunk),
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
                let fast_cnt = fast_res.len();
                let batches: Vec<StructArray> = fast_res
                    .into_iter()
                    .map(|(arr_opt, _)| arr_opt.unwrap())
                    .collect();
                return Ok(ColdPipeOutput {
                    avro_schema_json: compiled.avro_schema_json,
                    fields: compiled.fields,
                    batches,
                    pruned: Vec::new(),
                    stats: OrgStats {
                        blocks_total: fast_cnt,
                        blocks_fast: fast_cnt,
                        blocks_fallback: 0,
                        direct_schema_admitted: true,
                        spec_aborted: false,
                        lex_passes_est: 2.0,
                    },
                });
            }

            let fallback_avro_val =
                materialize_avro_value_for_fallback(Some((&mut dag, rewritten_root)), &compiled);
            let fallback_plan = NormalisePlan::new(&fallback_avro_val, norm_cfg, prune);
            let fb_decoder = direct_pipe::FallbackDecoder::new(&fallback_plan, &compiled.fields, true);
            drop(dag);

            // Decode failed chunks in parallel across the Rayon pool (fixing the sequential
            // 4T fallback defect).
            let decoded: Result<Vec<(StructArray, Vec<PrunedValue>, bool)>, String> = fast_res
                .into_par_iter()
                .map(|(arr_opt, b_idx)| {
                    if let Some(arr) = arr_opt {
                        Ok((arr, Vec::new(), true))
                    } else {
                        let start = b_idx * batch_rows;
                        let end = (start + batch_rows).min(rows.len());
                        let (arr, pr) = fb_decoder.decode_chunk(&rows[start..end], start)?;
                        Ok((arr, pr, false))
                    }
                })
                .collect();

            let mut batches = Vec::new();
            let mut pruned = Vec::new();
            let mut fast_cnt = 0usize;
            let mut fb_cnt = 0usize;
            for (arr, pr, was_fast) in decoded? {
                if was_fast {
                    fast_cnt += 1;
                } else {
                    fb_cnt += 1;
                }
                batches.push(arr);
                pruned.extend(pr);
            }
            return Ok(ColdPipeOutput {
                avro_schema_json: compiled.avro_schema_json,
                fields: compiled.fields,
                batches,
                pruned,
                stats: OrgStats {
                    blocks_total: fast_cnt + fb_cnt,
                    blocks_fast: fast_cnt,
                    blocks_fallback: fb_cnt,
                    direct_schema_admitted: true,
                    spec_aborted: false,
                    lex_passes_est: 2.0,
                },
            });
        }
    }

    // Exotic schema, active pruning, or scouted direct-decode bail: compile FallbackDecoder
    // ONCE and decode all batches in parallel.
    let avro_val = materialize_avro_value_for_fallback(Some((&mut dag, rewritten_root)), &compiled);
    drop(dag);
    let plan = NormalisePlan::new(&avro_val, norm_cfg, prune);
    let fb_decoder = direct_pipe::FallbackDecoder::new(&plan, &compiled.fields, true);
    let res: Result<Vec<(StructArray, Vec<PrunedValue>)>, String> = rows
        .par_chunks(batch_rows)
        .enumerate()
        .map(|(b, chunk)| fb_decoder.decode_chunk(chunk, b * batch_rows))
        .collect();
    let (batches, pr_nested): (Vec<_>, Vec<_>) = res?.into_iter().unzip();
    let nb = batches.len();
    Ok(ColdPipeOutput {
        avro_schema_json: compiled.avro_schema_json,
        fields: compiled.fields,
        batches,
        pruned: pr_nested.into_iter().flatten().collect(),
        stats: OrgStats {
            blocks_total: nb,
            blocks_fast: 0,
            blocks_fallback: nb,
            direct_schema_admitted: compiled.direct_admitted,
            spec_aborted: false,
            lex_passes_est: 2.0,
        },
    })
}
