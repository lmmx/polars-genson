//! Org 2 (`SpecInferDecode`): prefix-seeded speculative single-pass infer+decode with
//! exact schema-absorption verification, per-record `absent_mask`/`saw_null_mask` tracking
//! (SE-2, SE-3), global `map_max_required_keys` threshold checking (SE-4), duplicate-key
//! abort (SE-5), and atomic early-abort fallback to Org 1 (`DirectPipeIR`).

use super::direct_pipe::{
    compile_from_dag, emit_avro_json_disambiguated, emit_avro_json_from_direct,
    push_offset_checked, push_str_builder, DirectCol, DirectNode, DirectRecord, FastScanner,
    StreamBail,
};
use super::{run_direct_pipe, ColdPipeOutput, OrgStats};
use crate::normalise::{MapEncoding, NormaliseConfig};
use crate::schema::core::SchemaInferenceConfig;
use crate::schema::infer_to_rewritten_dag;
use crate::tape::{unescape_into, MAX_DEPTH};
use arrow::array::StructArray;
use arrow::datatypes::DataType;
use rayon::prelude::*;
use rustc_hash::FxHashSet;
use std::borrow::Cow;
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

/// Flattened table of record nodes in `DirectRecord` (for O(1) bitmask indexing during decode).
struct SpecMeta {
    /// For each record node ID: `(near_map_threshold, max_req, words)`
    records: Vec<SpecRecInfo>,
}

#[derive(Clone, Copy)]
struct SpecRecInfo {
    /// True iff `fields.len() >= map_threshold && !(is_root && no_root_map)`.
    may_be_map: bool,
    /// True iff dropping `required` count to `<= max_req` could flip this Record to a Map (SE-4).
    near_map_threshold: bool,
    max_req: usize,
    /// Initial required bitmask word count (`field_count.div_ceil(64)`).
    words: usize,
}

fn assign_record_ids(
    rec: &DirectRecord,
    is_root: bool,
    cfg: &SchemaInferenceConfig,
    out_infos: &mut Vec<SpecRecInfo>,
    out_rec_ids: &mut Vec<Vec<Option<usize>>>,
) -> usize {
    let my_id = out_infos.len();
    let may_be_map = rec.fields.len() >= cfg.map_threshold && !(is_root && cfg.no_root_map);
    let (near_map_threshold, max_req) = match (may_be_map, cfg.map_max_required_keys) {
        (true, Some(max)) => (true, max),
        _ => (false, 0),
    };
    out_infos.push(SpecRecInfo {
        may_be_map,
        near_map_threshold,
        max_req,
        words: rec.fields.len().div_ceil(64),
    });
    out_rec_ids.push(vec![None; rec.fields.len()]);

    fn walk_node(
        node: &DirectNode,
        cfg: &SchemaInferenceConfig,
        out_infos: &mut Vec<SpecRecInfo>,
        out_rec_ids: &mut Vec<Vec<Option<usize>>>,
    ) -> Option<usize> {
        match node {
            DirectNode::Record { record, .. } => {
                Some(assign_record_ids(record, false, cfg, out_infos, out_rec_ids))
            }
            DirectNode::Array { items, .. } => walk_node(items, cfg, out_infos, out_rec_ids),
            DirectNode::Map { values, .. } => walk_node(values, cfg, out_infos, out_rec_ids),
            _ => None,
        }
    }

    for (i, f) in rec.fields.iter().enumerate() {
        let cid = walk_node(&f.node, cfg, out_infos, out_rec_ids);
        out_rec_ids[my_id][i] = cid;
    }
    my_id
}

struct BlockTrack {
    absent: Vec<Vec<u64>>,
    saw_null: Vec<Vec<u64>>,
}

impl BlockTrack {
    fn new(meta: &SpecMeta) -> Self {
        let absent = meta.records.iter().map(|r| vec![0u64; r.words]).collect();
        let saw_null = meta.records.iter().map(|r| vec![0u64; r.words]).collect();
        Self { absent, saw_null }
    }

    fn merge_from(&mut self, other: &BlockTrack) {
        for (dst, src) in self.absent.iter_mut().zip(other.absent.iter()) {
            for (d, s) in dst.iter_mut().zip(src.iter()) {
                *d |= *s;
            }
        }
        for (dst, src) in self.saw_null.iter_mut().zip(other.saw_null.iter()) {
            for (d, s) in dst.iter_mut().zip(src.iter()) {
                *d |= *s;
            }
        }
    }

    #[inline(always)]
    fn mark_absent(&mut self, rec_id: usize, idx: usize) {
        self.absent[rec_id][idx / 64] |= 1u64 << (idx % 64);
    }

    #[inline(always)]
    fn mark_null(&mut self, rec_id: usize, idx: usize) {
        self.saw_null[rec_id][idx / 64] |= 1u64 << (idx % 64);
    }
}

/// Apply merged `(absent, saw_null)` masks back onto `DirectRecord` (SE-2, SE-3) and verify
/// global `map_max_required_keys` (SE-4) and child-schema equalization (audit B2) across all
/// blocks. Returns `Some(subtree_schema_changed)` if valid, or `None` if a Record could flip
/// to a Map (requiring fallback to S2 rewrite).
fn apply_tracks_and_check_se4_inner(
    rec: &mut DirectRecord,
    rec_id: usize,
    meta: &SpecMeta,
    rec_ids: &[Vec<Option<usize>>],
    track: &BlockTrack,
    infer_cfg: &SchemaInferenceConfig,
) -> Option<bool> {
    let mut req_count = 0usize;
    let mut my_req_changed = false;
    let mut child_schema_changed = false;
    for (i, f) in rec.fields.iter_mut().enumerate() {
        let wi = i / 64;
        let bit = 1u64 << (i % 64);
        if (track.absent[rec_id][wi] & bit) != 0 && f.required {
            f.required = false;
            my_req_changed = true;
        }
        if (track.saw_null[rec_id][wi] & bit) != 0 {
            if infer_cfg
                .force_field_types
                .get(f.name.as_ref())
                .map(String::as_str)
                == Some("map")
            {
                // Audit R3-B2a: forced map + explicit null strips anyOf in OnDag -> abort!
                return None;
            }
            f.node.set_explicit_null();
            if !f.explicit_null {
                f.explicit_null = true;
                child_schema_changed = true;
            }
        }
        if f.required {
            req_count += 1;
        }
        if let Some(cid) = rec_ids[rec_id][i] {
            let sub_changed =
                apply_node_tracks(&mut f.node, cid, meta, rec_ids, track, infer_cfg)?;
            child_schema_changed |= sub_changed;
        }
    }
    let info = meta.records[rec_id];
    if info.near_map_threshold && req_count <= info.max_req {
        return None; // SE-4: Record flipped to Map!
    }
    if info.may_be_map && child_schema_changed {
        // Audit B2 / R2-B2: a child property's schema changed (requiredness or explicit nullability),
        // which could make previously distinct property schemas `dag.same` and trigger Record -> Map!
        return None;
    }
    Some(my_req_changed || child_schema_changed)
}

fn apply_tracks_and_check_se4(
    rec: &mut DirectRecord,
    rec_id: usize,
    meta: &SpecMeta,
    rec_ids: &[Vec<Option<usize>>],
    track: &BlockTrack,
    infer_cfg: &SchemaInferenceConfig,
) -> bool {
    apply_tracks_and_check_se4_inner(rec, rec_id, meta, rec_ids, track, infer_cfg).is_some()
}

fn apply_node_tracks(
    node: &mut DirectNode,
    cid: usize,
    meta: &SpecMeta,
    rec_ids: &[Vec<Option<usize>>],
    track: &BlockTrack,
    infer_cfg: &SchemaInferenceConfig,
) -> Option<bool> {
    match node {
        DirectNode::Record { record, .. } => {
            apply_tracks_and_check_se4_inner(record, cid, meta, rec_ids, track, infer_cfg)
        }
        DirectNode::Array { items, .. } => {
            apply_node_tracks(items, cid, meta, rec_ids, track, infer_cfg)
        }
        DirectNode::Map { values, .. } => {
            let changed = apply_node_tracks(values, cid, meta, rec_ids, track, infer_cfg)?;
            if changed {
                // Schema drift inside a Map's value Record can invalidate OnDag::same homogeneity
                // or alter unify_record_schemas field ordering -> abort to exact S2 fallback!
                return None;
            }
            Some(false)
        }
        _ => Some(false),
    }
}

/// Check whether a `DirectRecord` contains any `DirectNode::Map` whose prefix value schema
/// could absorb a narrower/heterogeneous late key without aborting (audits SE-9 / R3-B2b).
/// Mirrors `Org 3`'s strict admissibility: only plain non-null scalars or fixed flat non-null
/// all-required scalar Records (`!unify_maps`) are safe to speculate as Maps.
fn has_unsafe_map_values(node: &DirectNode, infer_cfg: &SchemaInferenceConfig) -> bool {
    fn is_plain_non_null_scalar(n: &DirectNode) -> bool {
        matches!(
            n,
            DirectNode::String { optional: false }
                | DirectNode::Int { optional: false }
                | DirectNode::Float { optional: false }
                | DirectNode::Boolean { optional: false }
        )
    }
    match node {
        DirectNode::Map { values, .. } => {
            if is_plain_non_null_scalar(values.as_ref()) {
                false
            } else if !infer_cfg.unify_maps {
                match values.as_ref() {
                    DirectNode::Record {
                        record,
                        optional: false,
                        null_second: false,
                    } => {
                        record.fields.is_empty()
                            || record.fields.len() > 64
                            || !record.fields.iter().all(|f| {
                                f.required
                                    && !f.explicit_null
                                    && is_plain_non_null_scalar(&f.node)
                                    && !infer_cfg.force_field_types.contains_key(f.name.as_ref())
                                    && !infer_cfg
                                        .force_parent_field_types
                                        .contains_key(f.name.as_ref())
                                    && !infer_cfg.no_unify.contains(f.name.as_ref())
                            })
                    }
                    _ => true,
                }
            } else {
                true
            }
        }
        DirectNode::Array { items, .. } => has_unsafe_map_values(items, infer_cfg),
        DirectNode::Record { record, .. } => record
            .fields
            .iter()
            .any(|f| has_unsafe_map_values(&f.node, infer_cfg)),
        _ => false,
    }
}

/// Check whether a `DirectNode` has any `empty_items` array (nullable-empty-array `core.rs:289` guard).
fn has_empty_array(node: &DirectNode) -> bool {
    match node {
        DirectNode::Array {
            empty_items: true, ..
        } => true,
        DirectNode::Array { items, .. } => has_empty_array(items),
        DirectNode::Map { values, .. } => has_empty_array(values),
        DirectNode::Record { record, .. } => record.fields.iter().any(|f| has_empty_array(&f.node)),
        _ => false,
    }
}

/// Run Org 2 (`SpecInferDecode`): prefix-seeded single-pass verified infer+decode.
pub(crate) fn run_spec_infer_decode(
    rows: &[Option<&str>],
    infer_cfg: &SchemaInferenceConfig,
    norm_cfg: &NormaliseConfig,
    prune: &HashSet<String>,
) -> Result<ColdPipeOutput, String> {
    let native_map = norm_cfg.map_encoding == MapEncoding::Mapping;

    // Eligibility guard: only speculate when corpus is large enough and options are sound
    let eligible = rows.len() >= 48
        && !infer_cfg.debug
        && infer_cfg.wrap_root == norm_cfg.wrap_root
        && matches!(infer_cfg.delimiter, None | Some(b'\n'))
        && norm_cfg.map_encoding != MapEncoding::Entries
        && infer_cfg.force_parent_field_types.is_empty()
        && infer_cfg.force_scalar_promotion.is_empty()
        && infer_cfg.no_unify.is_empty()
        && !norm_cfg.coerce_string
        && prune.is_empty();

    if !eligible {
        return run_direct_pipe(rows, infer_cfg, norm_cfg, prune);
    }

    // Collect tiny prefix (first 16 non-empty rows)
    let prefix_k = 16usize;
    let mut prefix: Vec<&str> = Vec::with_capacity(prefix_k);
    for s in rows.iter().flatten() {
        if !s.trim().is_empty() {
            prefix.push(s);
            if prefix.len() == prefix_k {
                break;
            }
        }
    }
    if prefix.is_empty() {
        return run_direct_pipe(rows, infer_cfg, norm_cfg, prune);
    }

    // Infer prefix schema using sequential/interned DAG
    let mut prefix_cfg = infer_cfg.clone();
    prefix_cfg.avro = true;
    let Ok((prefix_dag, prefix_root, _)) = infer_to_rewritten_dag(&prefix, &prefix_cfg) else {
        return run_direct_pipe(rows, infer_cfg, norm_cfg, prune);
    };
    let compiled = compile_from_dag(&prefix_dag, prefix_root, prune, native_map)?;
    drop(prefix_dag);

    // Require direct admission, non-empty fields, no unify_maps record risk (SE-9), no empty arrays
    let root_node_check = DirectNode::Record {
        record: Box::new(compiled.root.clone()),
        optional: false,
        null_second: false,
    };
    if !compiled.direct_admitted
        || compiled.fields.is_empty()
        || compiled.root.has_pruning
        || has_unsafe_map_values(&root_node_check, infer_cfg)
        || has_empty_array(&root_node_check)
    {
        let mut out = run_direct_pipe(rows, infer_cfg, norm_cfg, prune)?;
        out.stats.spec_aborted = true;
        return Ok(out);
    }

    let mut infos = Vec::new();
    let mut rec_ids = Vec::new();
    let root_rec_id = assign_record_ids(&compiled.root, true, infer_cfg, &mut infos, &mut rec_ids);
    let meta = SpecMeta { records: infos };

    let wrap_slot = match &norm_cfg.wrap_root {
        Some(name) => match compiled.root.find_slot(name, 0) {
            Some(s) => Some(s),
            None => {
                let mut out = run_direct_pipe(rows, infer_cfg, norm_cfg, prune)?;
                out.stats.spec_aborted = true;
                return Ok(out);
            }
        },
        None => None,
    };

    let ndjson = infer_cfg.delimiter == Some(b'\n');
    let batch_rows = rows
        .len()
        .div_ceil(rayon::current_num_threads() * 4)
        .max(1);
    let aborted = AtomicBool::new(false);
    let root_dt = DataType::Struct(compiled.fields.clone());

    let block_results: Option<Vec<(StructArray, BlockTrack)>> = rows
        .par_chunks(batch_rows)
        .map(|chunk| {
            let mut col = DirectCol::new(&root_dt)?;
            let mut track = BlockTrack::new(&meta);
            let mut key_buf = String::new();
            let mut map_keys: Vec<Cow<'_, str>> = Vec::new();
            let mut map_seen: Vec<FxHashSet<Cow<'_, str>>> = Vec::new();
            for (r_idx, opt_row) in chunk.iter().enumerate() {
                if (r_idx & 15) == 0 && aborted.load(Relaxed) {
                    return None;
                }
                let Some(raw) = opt_row else {
                    col.append_nulls(1);
                    continue;
                };
                if raw.trim().is_empty() {
                    // Blank string skipped by inference -> bail to exact path for parity
                    aborted.store(true, Relaxed);
                    return None;
                }
                if ndjson && raw.contains('\n') {
                    aborted.store(true, Relaxed);
                    return None;
                }
                let mut sc = FastScanner::new(raw);
                sc.ws();
                let res = if let Some(slot) = wrap_slot {
                    let DirectCol::Struct {
                        valid,
                        len,
                        children,
                        ..
                    } = &mut col
                    else {
                        aborted.store(true, Relaxed);
                        return None;
                    };
                    let target_row = *len;
                    children[slot].pad(target_row);
                    let r = spec_value(
                        &mut sc,
                        &compiled.root.fields[slot].node,
                        rec_ids[root_rec_id][slot],
                        &mut children[slot],
                        infer_cfg,
                        norm_cfg,
                        &rec_ids,
                        &mut track,
                        0,
                        &mut key_buf,
                        &mut map_keys,
                        &mut map_seen,
                        0,
                        false,
                    )
                    .and_then(|saw_null| {
                        if saw_null {
                            track.mark_null(root_rec_id, slot);
                        }
                        sc.end()
                    });
                    if r.is_ok() {
                        valid.append_non_null();
                        *len += 1;
                    }
                    r
                } else if sc.peek() == Some(b'{') {
                    spec_record(
                        &mut sc,
                        &compiled.root,
                        root_rec_id,
                        &mut col,
                        infer_cfg,
                        norm_cfg,
                        &rec_ids,
                        &mut track,
                        0,
                        &mut key_buf,
                        &mut map_keys,
                        &mut map_seen,
                        0,
                        false,
                    )
                    .and_then(|_| sc.end())
                } else {
                    Err(StreamBail)
                };
                if res.is_err() {
                    aborted.store(true, Relaxed);
                    return None;
                }
            }
            if aborted.load(Relaxed) {
                return None;
            }
            let arr = col.finish_struct_root().ok()?;
            Some((arr, track))
        })
        .collect();

    if let Some(results) = block_results {
        let mut merged_track = BlockTrack::new(&meta);
        let mut batches = Vec::with_capacity(results.len());
        for (arr, tr) in results {
            merged_track.merge_from(&tr);
            batches.push(arr);
        }
        let mut final_root = compiled.root;
        if apply_tracks_and_check_se4(
            &mut final_root,
            root_rec_id,
            &meta,
            &rec_ids,
            &merged_track,
            infer_cfg,
        ) {
            let (avro_json, coll) = emit_avro_json_from_direct(&final_root);
            let avro_schema_json = if coll {
                emit_avro_json_disambiguated(&final_root)
            } else {
                avro_json
            };
            let block_count = batches.len();
            return Ok(ColdPipeOutput {
                avro_schema_json,
                fields: compiled.fields,
                batches,
                pruned: Vec::new(),
                stats: OrgStats {
                    blocks_total: block_count,
                    blocks_fast: block_count,
                    blocks_fallback: 0,
                    direct_schema_admitted: true,
                    spec_aborted: false,
                    lex_passes_est: 1.0 + (prefix.len() as f64 / rows.len().max(1) as f64),
                },
            });
        }
    }

    // Speculation aborted or SE-4 threshold crossed: drop partial state and fall back cleanly
    let mut out = run_direct_pipe(rows, infer_cfg, norm_cfg, prune)?;
    out.stats.spec_aborted = true;
    out.stats.lex_passes_est += 1.0;
    Ok(out)
}

/// Returns `Ok(true)` if the JSON value was `null`, `Ok(false)` if non-null and strictly absorbed,
/// or `Err(StreamBail)` if the value widens the schema or requires fallback.
#[allow(clippy::too_many_arguments)]
fn spec_value<'r>(
    sc: &mut FastScanner<'r>,
    node: &DirectNode,
    child_rec_id: Option<usize>,
    col: &mut DirectCol,
    infer_cfg: &SchemaInferenceConfig,
    cfg: &NormaliseConfig,
    rec_ids: &[Vec<Option<usize>>],
    track: &mut BlockTrack,
    depth: usize,
    key_buf: &mut String,
    map_keys: &mut Vec<Cow<'r, str>>,
    map_seen: &mut Vec<FxHashSet<Cow<'r, str>>>,
    map_depth: usize,
    in_map: bool,
) -> Result<bool, StreamBail> {
    if depth > MAX_DEPTH {
        return Err(StreamBail);
    }
    match sc.peek() {
        Some(b'n') => {
            sc.literal(b"null")?;
            // SE-3: Even if `node` was previously non-nullable Record, appending a null struct
            // is exact once we mark `saw_null` (prior rows were all valid=true!).
            // For `Array { empty_items: true }`, bail so `core.rs:289` stays exact!
            if matches!(node, DirectNode::Array { empty_items: true, .. }) {
                return Err(StreamBail);
            }
            col.append_nulls(1);
            Ok(true)
        }
        Some(b'"') => {
            let DirectNode::String { .. } = node else {
                return Err(StreamBail);
            };
            let DirectCol::Utf8(b) = col else {
                return Err(StreamBail);
            };
            let (s, e, esc) = sc.scan_string()?;
            push_str_builder(b, &sc.row[s..e], esc)?;
            Ok(false)
        }
        Some(b't') => {
            let DirectNode::Boolean { .. } = node else {
                return Err(StreamBail);
            };
            let DirectCol::Bool(b) = col else {
                return Err(StreamBail);
            };
            sc.literal(b"true")?;
            b.append_value(true);
            Ok(false)
        }
        Some(b'f') => {
            let DirectNode::Boolean { .. } = node else {
                return Err(StreamBail);
            };
            let DirectCol::Bool(b) = col else {
                return Err(StreamBail);
            };
            sc.literal(b"false")?;
            b.append_value(false);
            Ok(false)
        }
        Some(b'-' | b'0'..=b'9') => {
            let num_start = sc.i;
            let n = sc.scan_number()?;
            // Guard `-0`: genson_rs::interned classifies `-0` as INTEGER while serde_json parses
            // it as f64(-0.0), so bail for exact parity (audits B4a / R3-B2c).
            if sc.i - num_start == 2 && &sc.row[num_start..sc.i] == "-0" {
                return Err(StreamBail);
            }
            match node {
                DirectNode::Int { .. } => {
                    if !n.is_i64() {
                        return Err(StreamBail); // widens Int -> Float!
                    }
                    let DirectCol::Int(b) = col else {
                        return Err(StreamBail);
                    };
                    b.append_value(n.as_i64().unwrap());
                    Ok(false)
                }
                DirectNode::Float { .. } => {
                    if in_map && n.is_i64() {
                        // Int inside a Map<Float> breaks OnDag::same / map_value_schema!
                        return Err(StreamBail);
                    }
                    let DirectCol::Float(b) = col else {
                        return Err(StreamBail);
                    };
                    let f = n.as_f64().ok_or(StreamBail)?;
                    b.append_value(f);
                    Ok(false)
                }
                _ => Err(StreamBail),
            }
        }
        Some(b'[') => {
            let DirectNode::Array { items, .. } = node else {
                return Err(StreamBail);
            };
            let DirectCol::List {
                offsets,
                valid,
                items: item_col,
                ..
            } = col
            else {
                return Err(StreamBail);
            };
            sc.i += 1;
            sc.ws();
            if sc.peek() == Some(b']') {
                sc.i += 1;
                if cfg.empty_as_null {
                    offsets.push(*offsets.last().unwrap());
                    valid.append_null();
                } else {
                    push_offset_checked(offsets, 0)?;
                    valid.append_non_null();
                }
                return Ok(false);
            }
            let mut count = 0usize;
            loop {
                sc.ws();
                let item_was_null = spec_value(
                    sc,
                    items,
                    child_rec_id,
                    item_col,
                    infer_cfg,
                    cfg,
                    rec_ids,
                    track,
                    depth + 1,
                    key_buf,
                    map_keys,
                    map_seen,
                    map_depth,
                    in_map,
                )?;
                // Array item becoming nullable when previously non-nullable widens item type!
                if item_was_null && !items.is_optional() {
                    return Err(StreamBail);
                }
                count += 1;
                sc.ws();
                match sc.peek() {
                    Some(b',') => sc.i += 1,
                    Some(b']') => {
                        sc.i += 1;
                        break;
                    }
                    _ => return Err(StreamBail),
                }
            }
            push_offset_checked(offsets, count)?;
            valid.append_non_null();
            Ok(false)
        }
        Some(b'{') => match node {
            DirectNode::Record { record, .. } => {
                let cid = child_rec_id.ok_or(StreamBail)?;
                spec_record(
                    sc,
                    record,
                    cid,
                    col,
                    infer_cfg,
                    cfg,
                    rec_ids,
                    track,
                    depth,
                    key_buf,
                    map_keys,
                    map_seen,
                    map_depth,
                    in_map,
                )?;
                Ok(false)
            }
            DirectNode::Map { values, .. } => {
                spec_map(
                    sc,
                    values,
                    child_rec_id,
                    col,
                    infer_cfg,
                    cfg,
                    rec_ids,
                    track,
                    depth,
                    key_buf,
                    map_keys,
                    map_seen,
                    map_depth,
                )?;
                Ok(false)
            }
            _ => Err(StreamBail),
        },
        _ => Err(StreamBail),
    }
}

#[allow(clippy::too_many_arguments)]
fn spec_record<'r>(
    sc: &mut FastScanner<'r>,
    record: &DirectRecord,
    rec_id: usize,
    col: &mut DirectCol,
    infer_cfg: &SchemaInferenceConfig,
    cfg: &NormaliseConfig,
    rec_ids: &[Vec<Option<usize>>],
    track: &mut BlockTrack,
    depth: usize,
    key_buf: &mut String,
    map_keys: &mut Vec<Cow<'r, str>>,
    map_seen: &mut Vec<FxHashSet<Cow<'r, str>>>,
    map_depth: usize,
    in_map: bool,
) -> Result<(), StreamBail> {
    if depth + 1 > MAX_DEPTH {
        return Err(StreamBail);
    }
    let DirectCol::Struct {
        valid,
        len,
        children,
        ..
    } = col
    else {
        return Err(StreamBail);
    };
    let target_row = *len;
    let nfields = record.fields.len();
    sc.i += 1;
    sc.ws();
    if sc.peek() == Some(b'}') {
        sc.i += 1;
        // All fields absent in this object!
        for i in 0..nfields {
            track.mark_absent(rec_id, i);
        }
        valid.append_non_null();
        *len += 1;
        return Ok(());
    }

    let mut seen_lo: u64 = 0;
    let mut seen_hi: Vec<u64> = if nfields > 64 {
        vec![0u64; (nfields - 64).div_ceil(64)]
    } else {
        Vec::new()
    };
    let mut hint = 0usize;
    loop {
        sc.ws();
        let (ks, ke, kesc) = sc.scan_string()?;
        let key: &str = if kesc {
            key_buf.clear();
            unescape_into(&sc.row[ks..ke], key_buf);
            key_buf.as_str()
        } else {
            &sc.row[ks..ke]
        };
        // Unknown key widens Record schema -> immediate abort!
        let idx = record.find_slot(key, hint).ok_or(StreamBail)?;
        hint = idx + 1;
        if idx < 64 {
            let bit = 1u64 << idx;
            if seen_lo & bit != 0 {
                return Err(StreamBail); // duplicate key (SE-5)
            }
            seen_lo |= bit;
        } else {
            let wi = (idx - 64) / 64;
            let bit = 1u64 << ((idx - 64) % 64);
            if seen_hi[wi] & bit != 0 {
                return Err(StreamBail);
            }
            seen_hi[wi] |= bit;
        }
        sc.ws();
        sc.expect(b':')?;
        sc.ws();
        children[idx].pad(target_row);
        let was_null = spec_value(
            sc,
            &record.fields[idx].node,
            rec_ids[rec_id][idx],
            &mut children[idx],
            infer_cfg,
            cfg,
            rec_ids,
            track,
            depth + 1,
            key_buf,
            map_keys,
            map_seen,
            map_depth,
            in_map,
        )?;
        if was_null {
            track.mark_null(rec_id, idx);
        }
        sc.ws();
        match sc.peek() {
            Some(b',') => sc.i += 1,
            Some(b'}') => {
                sc.i += 1;
                break;
            }
            _ => return Err(StreamBail),
        }
    }

    // Record absent fields in O(words) bit operations! (SE-2)
    if nfields <= 64 {
        let full_mask = if nfields == 64 {
            u64::MAX
        } else {
            (1u64 << nfields) - 1
        };
        track.absent[rec_id][0] |= (!seen_lo) & full_mask;
    } else {
        track.absent[rec_id][0] |= !seen_lo;
        for (wi, &word) in seen_hi.iter().enumerate() {
            let rem = nfields - 64 - wi * 64;
            let mask = if rem >= 64 {
                u64::MAX
            } else {
                (1u64 << rem) - 1
            };
            track.absent[rec_id][wi + 1] |= (!word) & mask;
        }
    }

    valid.append_non_null();
    *len += 1;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn spec_map<'r>(
    sc: &mut FastScanner<'r>,
    values_node: &DirectNode,
    child_rec_id: Option<usize>,
    col: &mut DirectCol,
    infer_cfg: &SchemaInferenceConfig,
    cfg: &NormaliseConfig,
    rec_ids: &[Vec<Option<usize>>],
    track: &mut BlockTrack,
    depth: usize,
    key_buf: &mut String,
    map_keys: &mut Vec<Cow<'r, str>>,
    map_seen: &mut Vec<FxHashSet<Cow<'r, str>>>,
    map_depth: usize,
) -> Result<(), StreamBail> {
    if depth + 1 > MAX_DEPTH {
        return Err(StreamBail);
    }
    sc.i += 1;
    sc.ws();
    if sc.peek() == Some(b'}') {
        sc.i += 1;
        match col {
            DirectCol::List { offsets, valid, .. } | DirectCol::Map { offsets, valid, .. } => {
                if cfg.empty_as_null {
                    offsets.push(*offsets.last().unwrap());
                    valid.append_null();
                } else {
                    push_offset_checked(offsets, 0)?;
                    valid.append_non_null();
                }
                return Ok(());
            }
            _ => return Err(StreamBail),
        }
    }

    let check_force = !infer_cfg.force_field_types.is_empty();
    let check_parent_force = !infer_cfg.force_parent_field_types.is_empty();
    let check_no_unify = !infer_cfg.no_unify.is_empty();
    let keys_start = map_keys.len();
    let mut using_set = false;
    let mut count = 0usize;
    loop {
        sc.ws();
        let (ks, ke, kesc) = sc.scan_string()?;
        let raw_k = &sc.row[ks..ke];
        let k_cow: Cow<'r, str> = if kesc {
            let mut s = String::with_capacity(raw_k.len());
            unescape_into(raw_k, &mut s);
            Cow::Owned(s)
        } else {
            Cow::Borrowed(raw_k)
        };
        if (check_force && infer_cfg.force_field_types.contains_key(k_cow.as_ref()))
            || (check_parent_force
                && infer_cfg
                    .force_parent_field_types
                    .contains_key(k_cow.as_ref()))
            || (check_no_unify && infer_cfg.no_unify.contains(k_cow.as_ref()))
        {
            map_keys.truncate(keys_start);
            return Err(StreamBail);
        }
        if using_set {
            if !map_seen[map_depth].insert(k_cow.clone()) {
                map_keys.truncate(keys_start);
                return Err(StreamBail);
            }
        } else if count < 16 {
            if map_keys[keys_start..].iter().any(|prev| *prev == k_cow) {
                map_keys.truncate(keys_start);
                return Err(StreamBail);
            }
            map_keys.push(k_cow.clone());
        } else {
            if map_seen.len() <= map_depth {
                map_seen.resize_with(map_depth + 1, FxHashSet::default);
            }
            let set = &mut map_seen[map_depth];
            set.clear();
            for prev in map_keys.drain(keys_start..) {
                set.insert(prev);
            }
            using_set = true;
            if !set.insert(k_cow.clone()) {
                map_keys.truncate(keys_start);
                return Err(StreamBail);
            }
        }

        sc.ws();
        sc.expect(b':')?;
        sc.ws();

        let val_was_null = match col {
            DirectCol::Map { keys, values, .. } => {
                push_str_builder(keys, raw_k, kesc)?;
                spec_value(
                    sc,
                    values_node,
                    child_rec_id,
                    values,
                    infer_cfg,
                    cfg,
                    rec_ids,
                    track,
                    depth + 1,
                    key_buf,
                    map_keys,
                    map_seen,
                    map_depth + 1,
                    true,
                )?
            }
            DirectCol::List { items, .. } => {
                let DirectCol::Struct {
                    valid: entry_valid,
                    len: entry_len,
                    children,
                    ..
                } = items.as_mut()
                else {
                    map_keys.truncate(keys_start);
                    return Err(StreamBail);
                };
                let [DirectCol::Utf8(keys), val_col] = &mut children[..] else {
                    map_keys.truncate(keys_start);
                    return Err(StreamBail);
                };
                push_str_builder(keys, raw_k, kesc)?;
                let wn = spec_value(
                    sc,
                    values_node,
                    child_rec_id,
                    val_col,
                    infer_cfg,
                    cfg,
                    rec_ids,
                    track,
                    depth + 1,
                    key_buf,
                    map_keys,
                    map_seen,
                    map_depth + 1,
                    true,
                )?;
                entry_valid.append_non_null();
                *entry_len += 1;
                wn
            }
            _ => {
                map_keys.truncate(keys_start);
                return Err(StreamBail);
            }
        };
        if val_was_null && !values_node.is_optional() {
            map_keys.truncate(keys_start);
            return Err(StreamBail);
        }
        count += 1;
        sc.ws();
        match sc.peek() {
            Some(b',') => sc.i += 1,
            Some(b'}') => {
                sc.i += 1;
                break;
            }
            _ => {
                map_keys.truncate(keys_start);
                return Err(StreamBail);
            }
        }
    }
    map_keys.truncate(keys_start);
    match col {
        DirectCol::List { offsets, valid, .. } | DirectCol::Map { offsets, valid, .. } => {
            push_offset_checked(offsets, count)?;
            valid.append_non_null();
            Ok(())
        }
        _ => Err(StreamBail),
    }
}
