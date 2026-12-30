//! Org 4 (`SharedTape` — PRICED & REJECTED CONTROL): lexes every row ONCE into a retained
//! flat `Vec<Tok>` token slab per parallel block, runs Layer-1 schema inference over the
//! retained tokens (zero second lex), compiles the schema via `DirectPipeIR`, and decodes
//! into Arrow columns from the SAME retained tokens before dropping the slab.
//!
//! Preserved as an empirical control verifying our storage-effects & CFAR prediction that
//! retaining full-corpus token slabs blows up peak live heap (`+12 bytes/tok`) while still
//! paying full S1 walk + full S4 tape walk.

use super::direct_pipe::{
    compile_from_dag, materialize_avro_value_for_fallback, push_offset_checked, push_str_builder,
    DirectCol, DirectNode, DirectRecord, FallbackDecoder, StreamBail,
};
use super::{run_direct_pipe, ColdPipeOutput, OrgStats};
use crate::dag::{kw, Dag, Id};
use crate::normalise::{MapEncoding, NormaliseConfig};
use crate::schema::core::SchemaInferenceConfig;
use crate::schema::rewrite_dag_root;
use crate::tape::{lex, unescape, unescape_into, Tok};
use arrow::array::StructArray;
use arrow::datatypes::DataType;
use rayon::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet};
use serde_json::Number;
use std::borrow::Cow;
use std::collections::HashSet;

/// Compact Layer-1 schema summary node built by walking a block's retained `Vec<Tok>`.
#[derive(Clone, Debug)]
struct TapeSchemaNode {
    saw_null: bool,
    saw_bool: bool,
    saw_int: bool,
    saw_float: bool,
    saw_string: bool,
    list_items: Option<Box<TapeSchemaNode>>,
    obj: Option<TapeObjSchema>,
}

#[derive(Clone, Debug)]
struct TapeObjSchema {
    props: Vec<(Box<str>, TapeSchemaNode)>,
    index: Option<FxHashMap<Box<str>, usize>>,
    req: Vec<bool>,
    count: usize,
}

impl TapeSchemaNode {
    fn new() -> Self {
        Self {
            saw_null: false,
            saw_bool: false,
            saw_int: false,
            saw_float: false,
            saw_string: false,
            list_items: None,
            obj: None,
        }
    }

    fn is_single_simple(&self) -> bool {
        let mut kinds = 0u8;
        if self.saw_bool {
            kinds += 1;
        }
        if self.saw_int || self.saw_float {
            kinds += 1;
        }
        if self.saw_string {
            kinds += 1;
        }
        if self.list_items.is_some() {
            kinds += 1;
        }
        if self.obj.is_some() {
            kinds += 1;
        }
        kinds <= 1
    }

    fn merge_from(&mut self, other: TapeSchemaNode) {
        self.saw_null |= other.saw_null;
        self.saw_bool |= other.saw_bool;
        self.saw_int |= other.saw_int;
        self.saw_float |= other.saw_float;
        self.saw_string |= other.saw_string;
        if let Some(o_items) = other.list_items {
            match &mut self.list_items {
                Some(my_items) => my_items.merge_from(*o_items),
                None => self.list_items = Some(o_items),
            }
        }
        if let Some(o_obj) = other.obj {
            match &mut self.obj {
                None => self.obj = Some(o_obj),
                Some(my_obj) => {
                    let mut present_in_other = vec![false; my_obj.props.len()];
                    for (idx_o, (k, v)) in o_obj.props.into_iter().enumerate() {
                        let o_req = o_obj.req[idx_o];
                        let found = if let Some(ref map) = my_obj.index {
                            map.get(k.as_ref()).copied()
                        } else {
                            my_obj.props.iter().position(|(mk, _)| mk == &k)
                        };
                        match found {
                            Some(pos) => {
                                present_in_other[pos] = true;
                                my_obj.req[pos] &= o_req;
                                my_obj.props[pos].1.merge_from(v);
                            }
                            None => {
                                let new_pos = my_obj.props.len();
                                if let Some(ref mut map) = my_obj.index {
                                    map.insert(k.clone(), new_pos);
                                }
                                my_obj.props.push((k, v));
                                my_obj.req.push(false);
                                if my_obj.index.is_none() && my_obj.props.len() > 8 {
                                    my_obj.index = Some(
                                        my_obj
                                            .props
                                            .iter()
                                            .enumerate()
                                            .map(|(i, (nm, _))| (nm.clone(), i))
                                            .collect(),
                                    );
                                }
                            }
                        }
                    }
                    for (i, was_present) in present_in_other.into_iter().enumerate() {
                        if !was_present {
                            my_obj.req[i] = false;
                        }
                    }
                    my_obj.count += o_obj.count;
                }
            }
        }
    }

    /// Convert a simple merged `TapeSchemaNode` to `Dag`. Returns `None` if multi-type union
    /// requires exact `SchemaBuilder` fallback.
    fn to_dag(&self, dag: &mut Dag) -> Option<Id> {
        if !self.is_single_simple() {
            return None;
        }
        let type_sym = if self.obj.is_some() {
            kw::OBJECT
        } else if self.list_items.is_some() {
            kw::ARRAY
        } else if self.saw_string {
            kw::STRING
        } else if self.saw_float {
            kw::NUMBER
        } else if self.saw_int {
            kw::INTEGER
        } else if self.saw_bool {
            kw::BOOLEAN
        } else {
            kw::NULL
        };
        let type_id = if self.saw_null && type_sym != kw::NULL {
            let n = dag.string(kw::NULL);
            let t = dag.string(type_sym);
            dag.array(&[n, t])
        } else {
            dag.string(type_sym)
        };
        let wrap_anyof_null = |dag: &mut Dag, inner: Id, saw_null: bool| -> Id {
            if saw_null {
                let nt = dag.string(kw::NULL);
                let null_schema = dag.object(&[(kw::TYPE, nt)]);
                let branches = dag.array(&[inner, null_schema]);
                dag.object(&[(kw::ANY_OF, branches)])
            } else {
                inner
            }
        };
        if let Some(ref obj) = self.obj {
            if obj.props.is_empty() {
                return Some(dag.object(&[(kw::TYPE, type_id)]));
            }
            let obj_t = dag.string(kw::OBJECT);
            let mut prop_entries = Vec::with_capacity(obj.props.len());
            let mut req_names: Vec<&str> = Vec::new();
            for (i, (k, child)) in obj.props.iter().enumerate() {
                let cid = child.to_dag(dag)?;
                let sym = dag.sym(k);
                prop_entries.push((sym, cid));
                if obj.req[i] {
                    req_names.push(k);
                }
            }
            let props_id = dag.object(&prop_entries);
            let mut entries = vec![(kw::TYPE, obj_t), (kw::PROPERTIES, props_id)];
            if !req_names.is_empty() {
                req_names.sort_unstable();
                let req_ids: Vec<Id> = req_names.into_iter().map(|s| dag.str(s)).collect();
                let req_id = dag.array(&req_ids);
                entries.push((kw::REQUIRED, req_id));
            }
            let rec = dag.object(&entries);
            return Some(wrap_anyof_null(dag, rec, self.saw_null));
        }
        if let Some(ref items) = self.list_items {
            let arr_t = dag.string(kw::ARRAY);
            let items_id = if !items.saw_null
                && !items.saw_bool
                && !items.saw_int
                && !items.saw_float
                && !items.saw_string
                && items.list_items.is_none()
                && items.obj.is_none()
            {
                dag.object(&[])
            } else {
                items.to_dag(dag)?
            };
            let arr = dag.object(&[(kw::TYPE, arr_t), (kw::ITEMS, items_id)]);
            return Some(wrap_anyof_null(dag, arr, self.saw_null));
        }
        Some(dag.object(&[(kw::TYPE, type_id)]))
    }
}

/// Detect any forced `"map"` field whose values are not strictly uniform plain non-null scalars
/// (since `Org 0a` runs `merge_forced_rows` per row before merging, which can differ from
/// post-merge `rewrite_dag_root` on nullable containers or mixed `Int+Float` / Record maps).
fn has_forced_map_ambiguity(node: &TapeSchemaNode, infer_cfg: &SchemaInferenceConfig) -> bool {
    fn plain_non_null_scalar_tag(n: &TapeSchemaNode) -> u8 {
        if n.saw_null || n.list_items.is_some() || n.obj.is_some() {
            return 0;
        }
        match (n.saw_bool, n.saw_int, n.saw_float, n.saw_string) {
            (true, false, false, false) => 1,
            (false, true, false, false) => 2,
            (false, false, true, false) => 3,
            (false, false, false, true) => 4,
            _ => 0,
        }
    }
    if let Some(ref items) = node.list_items {
        if has_forced_map_ambiguity(items, infer_cfg) {
            return true;
        }
    }
    if let Some(ref obj) = node.obj {
        for (k, child) in &obj.props {
            if infer_cfg
                .force_field_types
                .get(k.as_ref())
                .map(String::as_str)
                == Some("map")
            {
                if child.saw_null {
                    return true;
                }
                let Some(ref mobj) = child.obj else {
                    return true;
                };
                if mobj.props.is_empty() {
                    return true;
                }
                let first_tag = plain_non_null_scalar_tag(&mobj.props[0].1);
                if first_tag == 0
                    || mobj.props.iter().any(|(mk, v)| {
                        plain_non_null_scalar_tag(v) != first_tag
                            || infer_cfg.force_field_types.contains_key(mk.as_ref())
                            || infer_cfg.force_parent_field_types.contains_key(mk.as_ref())
                            || infer_cfg.no_unify.contains(mk.as_ref())
                    })
                {
                    return true;
                }
            } else if has_forced_map_ambiguity(child, infer_cfg) {
                return true;
            }
        }
    }
    false
}

fn ingest_tok_into_schema(
    row: &str,
    toks: &[Tok],
    idx: usize,
    node: &mut TapeSchemaNode,
    key_buf: &mut String,
) -> Option<usize> {
    match toks[idx] {
        Tok::Null => {
            node.saw_null = true;
            Some(idx + 1)
        }
        Tok::Bool(_) => {
            node.saw_bool = true;
            Some(idx + 1)
        }
        Tok::Str(_, _, _) => {
            node.saw_string = true;
            Some(idx + 1)
        }
        Tok::Num(s, e) => {
            let txt = &row[s as usize..e as usize];
            if txt == "-0" {
                return None;
            }
            if txt.parse::<i64>().is_ok() {
                node.saw_int = true;
            } else {
                node.saw_float = true;
            }
            Some(idx + 1)
        }
        Tok::Arr { len, next } => {
            let items = node
                .list_items
                .get_or_insert_with(|| Box::new(TapeSchemaNode::new()));
            let mut cur = idx + 1;
            for _ in 0..len {
                cur = ingest_tok_into_schema(row, toks, cur, items, key_buf)?;
            }
            Some(next as usize)
        }
        Tok::Obj { len, next, .. } => {
            let obj = node.obj.get_or_insert_with(|| TapeObjSchema {
                props: Vec::new(),
                index: None,
                req: Vec::new(),
                count: 0,
            });
            let is_first = obj.count == 0;
            let mut seen = if is_first {
                Vec::new()
            } else {
                vec![false; obj.props.len()]
            };
            let mut cur = idx + 1;
            for _ in 0..len {
                let Tok::Str(ks, ke, kesc) = toks[cur] else {
                    return None;
                };
                let raw_k = &row[ks as usize..ke as usize];
                let key_str: &str = if kesc {
                    key_buf.clear();
                    unescape_into(raw_k, key_buf);
                    key_buf.as_str()
                } else {
                    raw_k
                };
                let pos = if let Some(ref map) = obj.index {
                    map.get(key_str).copied()
                } else {
                    obj.props.iter().position(|(k, _)| k.as_ref() == key_str)
                };
                let slot = match pos {
                    Some(p) => {
                        if !is_first && p < seen.len() {
                            seen[p] = true;
                        }
                        p
                    }
                    None => {
                        let p = obj.props.len();
                        let owned: Box<str> = key_str.into();
                        if let Some(ref mut map) = obj.index {
                            map.insert(owned.clone(), p);
                        }
                        obj.props.push((owned, TapeSchemaNode::new()));
                        obj.req.push(is_first);
                        if obj.index.is_none() && obj.props.len() > 8 {
                            obj.index = Some(
                                obj.props
                                    .iter()
                                    .enumerate()
                                    .map(|(i, (nm, _))| (nm.clone(), i))
                                    .collect(),
                            );
                        }
                        p
                    }
                };
                cur = ingest_tok_into_schema(row, toks, cur + 1, &mut obj.props[slot].1, key_buf)?;
            }
            if !is_first {
                for (i, was_seen) in seen.into_iter().enumerate() {
                    if !was_seen {
                        obj.req[i] = false;
                    }
                }
            }
            obj.count += 1;
            Some(next as usize)
        }
    }
}

struct BlockTape {
    /// Flat token slab across ALL rows in the block — stays LIVE across S1 -> S2 -> S3 -> S4!
    toks: Vec<Tok>,
    /// Start/end range in `toks` per row (None for null/invalid/empty row).
    ranges: Vec<Option<(usize, usize)>>,
    schema: TapeSchemaNode,
    ok: bool,
}

/// Run Org 4 (`SharedTape` — rejected control): lex once into retained flat `Vec<Tok>` per block,
/// infer from tape, compile via `DirectPipeIR`, decode from the SAME retained tape!
pub(crate) fn run_shared_tape(
    rows: &[Option<&str>],
    infer_cfg: &SchemaInferenceConfig,
    norm_cfg: &NormaliseConfig,
    prune: &HashSet<String>,
) -> Result<ColdPipeOutput, String> {
    let native_map = norm_cfg.map_encoding == MapEncoding::Mapping;
    if infer_cfg.debug
        || !rows.iter().any(|r| r.is_some())
        || infer_cfg.wrap_root != norm_cfg.wrap_root
        || norm_cfg.map_encoding == MapEncoding::Entries
        || !matches!(infer_cfg.delimiter, None | Some(b'\n'))
        || !prune.is_empty()
    {
        return run_direct_pipe(rows, infer_cfg, norm_cfg, prune);
    }

    let ndjson = infer_cfg.delimiter == Some(b'\n');
    let batch_rows = rows
        .len()
        .div_ceil(rayon::current_num_threads() * 4)
        .max(1);

    // PASS 1 (Stage 1): Lex ONCE into retained `BlockTape.toks` AND infer block schema from tape!
    let blocks: Vec<BlockTape> = rows
        .par_chunks(batch_rows)
        .map(|chunk| {
            let est_bytes: usize = chunk.iter().flatten().map(|s| s.len()).sum();
            let mut slab = Vec::with_capacity(est_bytes / 8);
            let mut ranges = Vec::with_capacity(chunk.len());
            let mut row_toks = Vec::new();
            let mut schema = TapeSchemaNode::new();
            let mut key_buf = String::new();
            let mut ok = true;

            for opt_row in chunk {
                let Some(raw) = opt_row else {
                    ranges.push(None);
                    continue;
                };
                if raw.trim().is_empty() || (ndjson && raw.contains('\n')) {
                    ok = false;
                    ranges.push(None);
                    continue;
                }
                if lex(raw, &mut row_toks).is_err() {
                    ok = false;
                    ranges.push(None);
                    continue;
                }
                let start = slab.len();
                slab.extend_from_slice(&row_toks);
                let end = slab.len();
                ranges.push(Some((start, end)));

                if ok {
                    let target = if let Some(ref field) = infer_cfg.wrap_root {
                        let obj = schema.obj.get_or_insert_with(|| TapeObjSchema {
                            props: vec![(field.as_str().into(), TapeSchemaNode::new())],
                            index: None,
                            req: vec![true],
                            count: 0,
                        });
                        obj.count += 1;
                        &mut obj.props[0].1
                    } else {
                        if !matches!(slab[start], Tok::Obj { .. }) {
                            ok = false;
                            continue;
                        }
                        &mut schema
                    };
                    if ingest_tok_into_schema(raw, &slab[start..end], 0, target, &mut key_buf)
                        .is_none()
                    {
                        ok = false;
                    }
                }
            }
            BlockTape {
                toks: slab,
                ranges,
                schema,
                ok,
            }
        })
        .collect();

    if !blocks.iter().all(|b| b.ok) {
        drop(blocks);
        return run_direct_pipe(rows, infer_cfg, norm_cfg, prune);
    }

    // Merge block schemas into Dag (while `blocks` token slabs STAY LIVE in memory!)
    let mut merged = TapeSchemaNode::new();
    for b in &blocks {
        merged.merge_from(b.schema.clone());
    }
    if infer_cfg.force_field_types.values().any(|t| t == "map")
        && has_forced_map_ambiguity(&merged, infer_cfg)
    {
        drop(blocks);
        return run_direct_pipe(rows, infer_cfg, norm_cfg, prune);
    }
    let mut dag = Dag::new();
    let Some(raw_root) = merged.to_dag(&mut dag) else {
        drop(blocks);
        return run_direct_pipe(rows, infer_cfg, norm_cfg, prune);
    };
    let (mut dag, rewritten_root) = rewrite_dag_root(dag, raw_root, infer_cfg);
    let compiled = compile_from_dag(&mut dag, rewritten_root, prune, native_map)?;

    if !compiled.direct_admitted || compiled.fields.is_empty() {
        let avro_val =
            materialize_avro_value_for_fallback(Some((&mut dag, rewritten_root)), &compiled);
        drop(dag);
        drop(blocks);
        let plan = crate::normalise::NormalisePlan::new(&avro_val, norm_cfg, prune);
        let fb_decoder = FallbackDecoder::new(&plan, &compiled.fields, true);
        let res: Result<Vec<_>, String> = rows
            .par_chunks(batch_rows)
            .enumerate()
            .map(|(b, chunk)| fb_decoder.decode_chunk(chunk, b * batch_rows))
            .collect();
        let (batches, pr): (Vec<_>, Vec<_>) = res?.into_iter().unzip();
        let nb = batches.len();
        return Ok(ColdPipeOutput {
            avro_schema_json: compiled.avro_schema_json,
            fields: compiled.fields,
            batches,
            pruned: pr.into_iter().flatten().collect(),
            stats: OrgStats {
                blocks_total: nb,
                blocks_fast: 0,
                blocks_fallback: nb,
                direct_schema_admitted: false,
                spec_aborted: false,
                lex_passes_est: 2.0,
            },
        });
    }

    // PASS 2 (Stage 4): Decode directly from the RETAINED `blocks[b].toks` (zero second lex!)
    let root_dt = DataType::Struct(compiled.fields.clone());
    let wrap_slot = norm_cfg
        .wrap_root
        .as_deref()
        .and_then(|name| compiled.root.find_slot(name, 0));

    let decoded_blocks: Vec<(Option<StructArray>, usize)> = blocks
        .into_par_iter()
        .zip(rows.par_chunks(batch_rows))
        .enumerate()
        .map(|(b_idx, (bt, chunk))| {
            let mut col = match DirectCol::new(&root_dt) {
                Some(c) => c,
                None => return (None, b_idx),
            };
            let mut key_buf = String::new();
            let mut map_keys: Vec<Cow<'_, str>> = Vec::new();
            let mut map_seen: Vec<FxHashSet<Cow<'_, str>>> = Vec::new();
            for (row_opt, range_opt) in chunk.iter().zip(bt.ranges.iter()) {
                let (Some(raw), Some(&(s, e))) = (row_opt, range_opt.as_ref()) else {
                    col.append_nulls(1);
                    continue;
                };
                let toks = &bt.toks[s..e];
                let ok = if let Some(slot) = wrap_slot {
                    let DirectCol::Struct {
                        valid,
                        len,
                        children,
                        ..
                    } = &mut col
                    else {
                        return (None, b_idx);
                    };
                    let target_row = *len;
                    children[slot].pad(target_row);
                    let r = decode_tok_value(
                        raw,
                        toks,
                        0,
                        &compiled.root.fields[slot].node,
                        &mut children[slot],
                        norm_cfg,
                        &mut key_buf,
                        &mut map_keys,
                        &mut map_seen,
                        0,
                    );
                    if r.is_ok() {
                        valid.append_non_null();
                        *len += 1;
                    }
                    r.is_ok()
                } else {
                    decode_tok_record(
                        raw,
                        toks,
                        0,
                        &compiled.root,
                        &mut col,
                        norm_cfg,
                        &mut key_buf,
                        &mut map_keys,
                        &mut map_seen,
                        0,
                    )
                    .is_ok()
                };
                if !ok {
                    return (None, b_idx);
                }
            }
            (col.finish_struct_root().ok(), b_idx)
        })
        .collect();

    let need_fb = decoded_blocks.iter().any(|(a, _)| a.is_none());
    let fallback_avro_val = need_fb
        .then(|| materialize_avro_value_for_fallback(Some((&mut dag, rewritten_root)), &compiled));
    let fallback_plan = fallback_avro_val
        .as_ref()
        .map(|avro_val| crate::normalise::NormalisePlan::new(avro_val, norm_cfg, prune));
    let fb_decoder = fallback_plan
        .as_ref()
        .map(|plan| FallbackDecoder::new(plan, &compiled.fields, true));
    drop(dag);

    let mut batches = Vec::with_capacity(decoded_blocks.len());
    let mut all_pruned = Vec::new();
    let mut fast_cnt = 0usize;
    let mut fb_cnt = 0usize;
    for (arr_opt, b_idx) in decoded_blocks {
        if let Some(arr) = arr_opt {
            fast_cnt += 1;
            batches.push(arr);
        } else {
            fb_cnt += 1;
            let start = b_idx * batch_rows;
            let end = (start + batch_rows).min(rows.len());
            let (arr, pr) = fb_decoder
                .as_ref()
                .unwrap()
                .decode_chunk(&rows[start..end], start)?;
            batches.push(arr);
            all_pruned.extend(pr);
        }
    }

    Ok(ColdPipeOutput {
        avro_schema_json: compiled.avro_schema_json,
        fields: compiled.fields,
        batches,
        pruned: all_pruned,
        stats: OrgStats {
            blocks_total: fast_cnt + fb_cnt,
            blocks_fast: fast_cnt,
            blocks_fallback: fb_cnt,
            direct_schema_admitted: true,
            spec_aborted: false,
            lex_passes_est: 1.0 + (fb_cnt as f64 / (fast_cnt + fb_cnt).max(1) as f64),
        },
    })
}

#[allow(clippy::too_many_arguments)]
fn decode_tok_value<'r>(
    row: &'r str,
    toks: &[Tok],
    idx: usize,
    node: &DirectNode,
    col: &mut DirectCol,
    cfg: &NormaliseConfig,
    key_buf: &mut String,
    map_keys: &mut Vec<Cow<'r, str>>,
    map_seen: &mut Vec<FxHashSet<Cow<'r, str>>>,
    map_depth: usize,
) -> Result<usize, StreamBail> {
    match toks[idx] {
        Tok::Null => {
            if !node.null_is_null() {
                return Err(StreamBail);
            }
            col.append_nulls(1);
            Ok(idx + 1)
        }
        Tok::Bool(v) => match node {
            DirectNode::Boolean { .. } => {
                let DirectCol::Bool(b) = col else {
                    return Err(StreamBail);
                };
                b.append_value(v);
                Ok(idx + 1)
            }
            DirectNode::NullOnly { .. } => {
                col.append_nulls(1);
                Ok(idx + 1)
            }
            _ => Err(StreamBail),
        },
        Tok::Str(s, e, esc) => match node {
            DirectNode::String { .. } => {
                let DirectCol::Utf8(b) = col else {
                    return Err(StreamBail);
                };
                push_str_builder(b, &row[s as usize..e as usize], esc)?;
                Ok(idx + 1)
            }
            DirectNode::NullOnly { .. } => {
                col.append_nulls(1);
                Ok(idx + 1)
            }
            _ => Err(StreamBail),
        },
        Tok::Num(s, e) => {
            let txt = &row[s as usize..e as usize];
            match node {
                DirectNode::Int { .. } => {
                    let DirectCol::Int(b) = col else {
                        return Err(StreamBail);
                    };
                    b.append_option(txt.parse::<i64>().ok());
                    Ok(idx + 1)
                }
                DirectNode::Float { .. } => {
                    let DirectCol::Float(b) = col else {
                        return Err(StreamBail);
                    };
                    let n: Number = serde_json::from_str(txt).map_err(|_| StreamBail)?;
                    b.append_option(n.as_f64());
                    Ok(idx + 1)
                }
                DirectNode::NullOnly { .. } => {
                    col.append_nulls(1);
                    Ok(idx + 1)
                }
                _ => Err(StreamBail),
            }
        }
        Tok::Arr { len, next } => {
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
            if len == 0 {
                if cfg.empty_as_null {
                    offsets.push(*offsets.last().unwrap());
                    valid.append_null();
                } else {
                    push_offset_checked(offsets, 0)?;
                    valid.append_non_null();
                }
                return Ok(next as usize);
            }
            let mut cur = idx + 1;
            for _ in 0..len {
                cur = decode_tok_value(
                    row, toks, cur, items, item_col, cfg, key_buf, map_keys, map_seen, map_depth,
                )?;
            }
            push_offset_checked(offsets, len as usize)?;
            valid.append_non_null();
            Ok(next as usize)
        }
        Tok::Obj { next, .. } => match node {
            DirectNode::Record { record, .. } => decode_tok_record(
                row, toks, idx, record, col, cfg, key_buf, map_keys, map_seen, map_depth,
            ),
            DirectNode::Map { values, .. } => decode_tok_map(
                row, toks, idx, values, col, cfg, key_buf, map_keys, map_seen, map_depth,
            ),
            DirectNode::NullOnly { .. } => {
                col.append_nulls(1);
                Ok(next as usize)
            }
            _ => Err(StreamBail),
        },
    }
}

#[allow(clippy::too_many_arguments)]
fn decode_tok_record<'r>(
    row: &'r str,
    toks: &[Tok],
    idx: usize,
    record: &DirectRecord,
    col: &mut DirectCol,
    cfg: &NormaliseConfig,
    key_buf: &mut String,
    map_keys: &mut Vec<Cow<'r, str>>,
    map_seen: &mut Vec<FxHashSet<Cow<'r, str>>>,
    map_depth: usize,
) -> Result<usize, StreamBail> {
    let Tok::Obj { len: mlen, next, .. } = toks[idx] else {
        return Err(StreamBail);
    };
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
    let mut seen_lo = 0u64;
    let mut seen_hi: Vec<u64> = if record.fields.len() > 64 {
        vec![0u64; (record.fields.len() - 64).div_ceil(64)]
    } else {
        Vec::new()
    };
    let mut hint = 0usize;
    let mut cur = idx + 1;
    for _ in 0..mlen {
        let Tok::Str(ks, ke, kesc) = toks[cur] else {
            return Err(StreamBail);
        };
        let raw_k = &row[ks as usize..ke as usize];
        let key: &str = if kesc {
            key_buf.clear();
            unescape_into(raw_k, key_buf);
            key_buf.as_str()
        } else {
            raw_k
        };
        if let Some(slot) = record.find_slot(key, hint) {
            hint = slot + 1;
            if slot < 64 {
                let bit = 1u64 << slot;
                if seen_lo & bit != 0 {
                    return Err(StreamBail);
                }
                seen_lo |= bit;
            } else {
                let wi = (slot - 64) / 64;
                let bit = 1u64 << ((slot - 64) % 64);
                if seen_hi[wi] & bit != 0 {
                    return Err(StreamBail);
                }
                seen_hi[wi] |= bit;
            }
            children[slot].pad(target_row);
            cur = decode_tok_value(
                row,
                toks,
                cur + 1,
                &record.fields[slot].node,
                &mut children[slot],
                cfg,
                key_buf,
                map_keys,
                map_seen,
                map_depth,
            )?;
        } else {
            cur = skip_tok(toks, cur + 1);
        }
    }
    if record.has_non_nullable_record_child {
        for (i, f) in record.fields.iter().enumerate() {
            if !f.node.null_is_null() {
                let present = if i < 64 {
                    (seen_lo & (1u64 << i)) != 0
                } else {
                    (seen_hi[(i - 64) / 64] & (1u64 << ((i - 64) % 64))) != 0
                };
                if !present {
                    return Err(StreamBail);
                }
            }
        }
    }
    valid.append_non_null();
    *len += 1;
    Ok(next as usize)
}

#[inline(always)]
fn skip_tok(toks: &[Tok], idx: usize) -> usize {
    match toks[idx] {
        Tok::Arr { next, .. } | Tok::Obj { next, .. } => next as usize,
        _ => idx + 1,
    }
}

#[allow(clippy::too_many_arguments)]
fn decode_tok_map<'r>(
    row: &'r str,
    toks: &[Tok],
    idx: usize,
    values_node: &DirectNode,
    col: &mut DirectCol,
    cfg: &NormaliseConfig,
    key_buf: &mut String,
    map_keys: &mut Vec<Cow<'r, str>>,
    map_seen: &mut Vec<FxHashSet<Cow<'r, str>>>,
    map_depth: usize,
) -> Result<usize, StreamBail> {
    let Tok::Obj { len: mlen, next, .. } = toks[idx] else {
        return Err(StreamBail);
    };
    if mlen == 0 {
        match col {
            DirectCol::List { offsets, valid, .. } | DirectCol::Map { offsets, valid, .. } => {
                if cfg.empty_as_null {
                    offsets.push(*offsets.last().unwrap());
                    valid.append_null();
                } else {
                    push_offset_checked(offsets, 0)?;
                    valid.append_non_null();
                }
                return Ok(next as usize);
            }
            _ => return Err(StreamBail),
        }
    }
    let keys_start = map_keys.len();
    let mut using_set = false;
    let mut cur = idx + 1;
    for count in 0..mlen as usize {
        let Tok::Str(ks, ke, kesc) = toks[cur] else {
            map_keys.truncate(keys_start);
            return Err(StreamBail);
        };
        let raw_k = &row[ks as usize..ke as usize];
        let k_cow: Cow<'r, str> = if kesc {
            Cow::Owned(unescape(raw_k))
        } else {
            Cow::Borrowed(raw_k)
        };
        if using_set {
            if !map_seen[map_depth].insert(k_cow.clone()) {
                map_keys.truncate(keys_start);
                return Err(StreamBail);
            }
        } else if count < 16 {
            if map_keys[keys_start..].contains(&k_cow) {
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
            for p in map_keys.drain(keys_start..) {
                set.insert(p);
            }
            using_set = true;
            if !set.insert(k_cow.clone()) {
                return Err(StreamBail);
            }
        }
        cur = match col {
            DirectCol::Map { keys, values, .. } => {
                push_str_builder(keys, raw_k, kesc)?;
                decode_tok_value(
                    row,
                    toks,
                    cur + 1,
                    values_node,
                    values,
                    cfg,
                    key_buf,
                    map_keys,
                    map_seen,
                    map_depth + 1,
                )?
            }
            DirectCol::List { items, .. } => {
                let DirectCol::Struct {
                    valid: ev,
                    len: el,
                    children,
                    ..
                } = items.as_mut()
                else {
                    map_keys.truncate(keys_start);
                    return Err(StreamBail);
                };
                let [DirectCol::Utf8(keys), vc] = &mut children[..] else {
                    map_keys.truncate(keys_start);
                    return Err(StreamBail);
                };
                push_str_builder(keys, raw_k, kesc)?;
                let nxt = decode_tok_value(
                    row,
                    toks,
                    cur + 1,
                    values_node,
                    vc,
                    cfg,
                    key_buf,
                    map_keys,
                    map_seen,
                    map_depth + 1,
                )?;
                ev.append_non_null();
                *el += 1;
                nxt
            }
            _ => {
                map_keys.truncate(keys_start);
                return Err(StreamBail);
            }
        };
    }
    map_keys.truncate(keys_start);
    match col {
        DirectCol::List { offsets, valid, .. } | DirectCol::Map { offsets, valid, .. } => {
            push_offset_checked(offsets, mlen as usize)?;
            valid.append_non_null();
            Ok(next as usize)
        }
        _ => Err(StreamBail),
    }
}
