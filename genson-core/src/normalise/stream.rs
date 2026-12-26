//! Experimental M5 single-pass schema-guided lexer -> typed Arrow `Sink` (isolated, opt-in
//! via feature `m5-stream`).
//!
//! This module is intentionally isolated from production `ArrowPlan` (`typed.rs`) and default
//! features so it can be discriminated cleanly with matched controls:
//! - C0 (`bench_lex_noop_sink`): `tape::read` into a zero-alloc token-counting `NoopSink`.
//! - C1 (`bench_lex_vec_tape`): `tape::lex` into a reused `Vec<Tok>` tape.
//! - C2 (`StreamPlan::normalise_noop`): exact same generic `StreamDecoder` driving a
//!   matched `NoopColSink` (checksummed length counters, no Arrow builder allocation/writes).
//! - C5a (`StreamPlan::normalise_reparse`): `StreamDecoder<ArrowColSink, true>` re-parsing
//!   integers from raw text to isolate `strict_num_reparse` cleanly.
//! - C6 / C7 (`StreamPlan::normalise_with_stats`): `StreamDecoder<ArrowColSink, false>`
//!   driving stock `typed::Column` Arrow builders in one pass without `Vec<Tok>`.
//!
//! Semantics match `ArrowPlan` (`typed.rs`) and `NormalisePlan` (`plan.rs`) exactly:
//! any row or construct outside the streaming fast path (pruned non-null values, duplicate
//! keys, syntax errors under `wrap_root`, non-strict coercions, overflows, or rare multi-match
//! promoted scalars) aborts and delegates to the precompiled `fallback: ArrowPlan`.

use super::plan::{Plan, Record};
use super::typed::{append_str, push_offset, ArrowPlan, Column, Promoted};
use super::{MapEncoding, NormaliseConfig, NormalisePlan, PrunedValue};
use crate::extract::scan::{plain_prefix, HEX};
use crate::tape::{unescape, unescape_into, Invalid, Sink, Tok};
use arrow::array::StructArray;
use arrow::datatypes::{DataType, Fields};
use rustc_hash::{FxHashMap, FxHashSet};
use serde_json::{Number, Value};
use std::borrow::Cow;
use std::hint::black_box;

/// Exact `serde_json` recursion limit (`tape.rs:12`).
const MAX_DEPTH: usize = 127;

// ---------------------------------------------------------------------------
// C0 & C1 controls: pure lexing with NoopSink vs Vec<Tok> tape
// ---------------------------------------------------------------------------

struct NoopSink(u64);

impl Sink for NoopSink {
    type Value = ();
    type List = ();
    type Object = ();

    #[inline(always)]
    fn null(&mut self) {
        self.0 += 1;
    }

    #[inline(always)]
    fn boolean(&mut self, _: bool) {
        self.0 += 1;
    }

    #[inline(always)]
    fn string(&mut self, _: u32, _: u32, _: bool) {
        self.0 += 1;
    }

    #[inline(always)]
    fn number(&mut self, _: u32, _: u32, _: bool) -> Result<(), Invalid> {
        self.0 += 1;
        Ok(())
    }

    #[inline(always)]
    fn open_list(&mut self) {}

    #[inline(always)]
    fn item(&mut self, _: &mut (), _: ()) {}

    #[inline(always)]
    fn close_list(&mut self, _: (), _: u32) -> Result<(), Invalid> {
        // Count the container token itself (matches Vec<Tok>::len()).
        self.0 += 1;
        Ok(())
    }

    #[inline(always)]
    fn open_object(&mut self) {}

    #[inline(always)]
    fn key(&mut self, _: &mut (), _: u32, _: u32, _: bool) {
        self.0 += 1;
    }

    #[inline(always)]
    fn member(&mut self, _: &mut (), _: ()) {}

    #[inline(always)]
    fn close_object(&mut self, _: (), _: u32, _: bool) {
        // Count the container token itself (matches Vec<Tok>::len()).
        self.0 += 1;
    }
}

/// Control C0: lex and validate every row with `tape::read` into a zero-alloc `NoopSink`.
#[doc(hidden)]
pub fn bench_lex_noop_sink(rows: &[Option<&str>]) -> u64 {
    let mut total = 0u64;
    for row in rows.iter().flatten() {
        let mut sink = NoopSink(0);
        if crate::tape::read(row, &mut sink).is_ok() {
            total = total.wrapping_add(sink.0);
        }
    }
    black_box(total)
}

/// Control C1: lex and validate every row with `tape::lex` into a reused `Vec<Tok>` tape.
#[doc(hidden)]
pub fn bench_lex_vec_tape(rows: &[Option<&str>]) -> u64 {
    let mut total = 0u64;
    let mut toks: Vec<Tok> = Vec::new();
    for row in rows.iter().flatten() {
        if crate::tape::lex(row, &mut toks).is_ok() {
            total = total.wrapping_add(toks.len() as u64);
        }
    }
    black_box(total)
}

// ---------------------------------------------------------------------------
// Stats & abort reasons
// ---------------------------------------------------------------------------

/// Diagnostic counts emitted by `StreamPlan::normalise_with_stats`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StreamStats {
    pub rows: usize,
    pub fast_rows: usize,
    pub fell_back: bool,
    pub abort_kind: Option<&'static str>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Abort {
    /// Text failed `serde_json`'s syntax/depth/range rules.
    SyntaxError,
    /// Strict-mode schema mismatch (unknown field, wrong type, non-nullable null, etc.).
    Misfit,
    /// Valid case delegated to `ArrowPlan` (non-null prune, duplicate key, non-strict coercion, etc.).
    Fallback,
    /// Arrow limit overflow (`i32::MAX` string bytes / offsets) or `Never` empty union.
    Unsupported,
}

impl Abort {
    fn as_str(self) -> &'static str {
        match self {
            Abort::SyntaxError => "syntax_error",
            Abort::Misfit => "misfit",
            Abort::Fallback => "fallback",
            Abort::Unsupported => "unsupported",
        }
    }
}

// ---------------------------------------------------------------------------
// Compiled stream schema (flattens Nullable onto Record / Never)
// ---------------------------------------------------------------------------

enum StreamNode<'p> {
    String,
    Int,
    Double,
    Boolean,
    Record {
        record: Box<StreamRecord<'p>>,
        nullable: bool,
    },
    Array(Box<StreamNode<'p>>),
    Map(Box<StreamNode<'p>>),
    NullOnly,
    Never {
        nullable: bool,
    },
    Passthrough,
}

struct StreamRecord<'p> {
    fields: Vec<StreamField<'p>>,
    pruning: Vec<(&'p str, Promoted)>,
    has_int_field: bool,
    slots: FxHashMap<&'p str, u32>,
    names: Vec<&'p str>,
    /// Bitmask of field slots `< 64` whose node is non-nullable `Record` or `Never`.
    required_record_mask: u64,
    /// Field slots `>= 64` whose node is non-nullable `Record` or `Never`.
    required_record_hi: Vec<usize>,
    /// Field indices with `promoted != Promoted::No`.
    promoted_fields: Vec<(usize, Promoted)>,
    /// Whether this record itself or any descendant can prune.
    has_pruning: bool,
}

struct StreamField<'p> {
    node: StreamNode<'p>,
}

impl<'p> StreamNode<'p> {
    #[inline(always)]
    fn null_is_null(&self) -> bool {
        !matches!(
            self,
            StreamNode::Record {
                nullable: false,
                ..
            } | StreamNode::Never { nullable: false }
        )
    }

    #[inline(always)]
    fn can_prune(&self) -> bool {
        match self {
            StreamNode::Record { record, .. } => record.has_pruning,
            StreamNode::Array(inner) | StreamNode::Map(inner) => inner.can_prune(),
            _ => false,
        }
    }

    fn new(plan: &'p Plan<'_>, data_type: &DataType, encoding: MapEncoding) -> Option<Self> {
        Some(match (plan, data_type) {
            (Plan::String, DataType::Utf8) => StreamNode::String,
            (Plan::Int, DataType::Int64) => StreamNode::Int,
            (Plan::Double, DataType::Float64) => StreamNode::Double,
            (Plan::Boolean, DataType::Boolean) => StreamNode::Boolean,
            (Plan::Passthrough, DataType::Null) => StreamNode::Passthrough,
            (Plan::Record(record), DataType::Struct(fields)) => StreamNode::Record {
                record: Box::new(StreamRecord::new(record, fields, encoding)?),
                nullable: false,
            },
            (Plan::Array(items), DataType::List(field)) if field.is_nullable() => {
                StreamNode::Array(Box::new(StreamNode::new(
                    items,
                    field.data_type(),
                    encoding,
                )?))
            }
            (Plan::Map(values), DataType::List(field))
                if encoding == MapEncoding::KeyValueEntries =>
            {
                StreamNode::Map(Box::new(Self::entry(values, field.data_type(), encoding)?))
            }
            (Plan::Map(values), DataType::Map(field, false))
                if encoding == MapEncoding::Mapping =>
            {
                StreamNode::Map(Box::new(Self::entry(values, field.data_type(), encoding)?))
            }
            (Plan::Nullable(Some(branch)), data_type) => {
                match StreamNode::new(branch, data_type, encoding)? {
                    StreamNode::Record { record, .. } => StreamNode::Record {
                        record,
                        nullable: true,
                    },
                    StreamNode::Never { .. } => StreamNode::Never { nullable: true },
                    other => other,
                }
            }
            (Plan::Nullable(None), DataType::Null) => StreamNode::NullOnly,
            (Plan::Union(first), data_type) => match first.first() {
                Some(first) => StreamNode::new(first, data_type, encoding)?,
                None if data_type == &DataType::Null => StreamNode::Never { nullable: false },
                None => return None,
            },
            _ => return None,
        })
    }

    fn entry(values: &'p Plan<'_>, entry: &DataType, encoding: MapEncoding) -> Option<Self> {
        let DataType::Struct(entry) = entry else {
            return None;
        };
        match &entry.iter().collect::<Vec<_>>()[..] {
            [key, value]
                if key.name() == "key"
                    && key.data_type() == &DataType::Utf8
                    && value.name() == "value"
                    && value.is_nullable() =>
            {
                StreamNode::new(values, value.data_type(), encoding)
            }
            _ => None,
        }
    }
}

impl<'p> StreamRecord<'p> {
    fn new(record: &'p Record<'_>, fields: &Fields, encoding: MapEncoding) -> Option<Self> {
        let plan_fields = record.fields.as_deref().unwrap_or(&[]);
        if plan_fields.len() != fields.len() {
            return None;
        }
        let mut compiled = Vec::with_capacity(fields.len());
        let mut required_record_mask = 0u64;
        let mut required_record_hi = Vec::new();
        let mut promoted_fields = Vec::new();
        let mut has_child_pruning = false;
        for (k, (plan_field, field)) in plan_fields.iter().zip(fields.iter()).enumerate() {
            if plan_field.name != field.name() || !field.is_nullable() {
                return None;
            }
            let promoted = Promoted::of(plan_field.name);
            if promoted != Promoted::No {
                promoted_fields.push((k, promoted));
            }
            let node = StreamNode::new(&plan_field.plan, field.data_type(), encoding)?;
            if !node.null_is_null() {
                if k < 64 {
                    required_record_mask |= 1u64 << k;
                } else {
                    required_record_hi.push(k);
                }
            }
            has_child_pruning |= node.can_prune();
            compiled.push(StreamField { node });
        }
        let mut pruning: Vec<(&str, Promoted)> = Vec::new();
        for &name in &record.pruning {
            if !pruning.iter().any(|(n, _)| *n == name) {
                pruning.push((name, Promoted::of(name)));
            }
        }
        let names: Vec<&str> = plan_fields
            .iter()
            .map(|f| f.name.as_str())
            .chain(pruning.iter().map(|(n, _)| *n))
            .collect();
        let mut slots = FxHashMap::default();
        for (slot, name) in names.iter().enumerate() {
            if slots.insert(*name, slot as u32).is_some() {
                return None;
            }
        }
        let has_pruning = !pruning.is_empty() || has_child_pruning;
        Some(StreamRecord {
            fields: compiled,
            pruning,
            has_int_field: record.has_int_field,
            slots,
            names,
            required_record_mask,
            required_record_hi,
            promoted_fields,
            has_pruning,
        })
    }
}

/// Experimental streaming Arrow decoder compiled from a [`NormalisePlan`].
pub struct StreamPlan<'p> {
    root: StreamRecord<'p>,
    root_type: DataType,
    cfg: &'p NormaliseConfig,
    strict: bool,
    wrap_slot: Option<usize>,
    plan_can_prune: bool,
    /// Precompiled stock `ArrowPlan` used when a row triggers fallback.
    fallback: ArrowPlan<'p>,
}

impl NormalisePlan<'_> {
    /// Compile an experimental streaming Arrow decoder (non-strict).
    #[doc(hidden)]
    pub fn to_arrow_stream(&self, fields: &Fields) -> Option<StreamPlan<'_>> {
        self.compile_stream(fields, false)
    }

    /// Compile an experimental strict streaming Arrow decoder.
    #[doc(hidden)]
    pub fn to_arrow_stream_strict(&self, fields: &Fields) -> Option<StreamPlan<'_>> {
        self.compile_stream(fields, true)
    }

    fn compile_stream(&self, fields: &Fields, strict: bool) -> Option<StreamPlan<'_>> {
        let root_type = DataType::Struct(fields.clone());
        if !matches!(self.root, Plan::Record(_))
            || (strict && self.has_union)
            || fields.is_empty()
            || self.cfg.map_encoding == MapEncoding::Entries
        {
            return None;
        }
        // Always include stock ArrowPlan compilation in constructor cost so fallback is ready.
        let fallback = if strict {
            self.to_arrow_strict(fields)?
        } else {
            self.to_arrow(fields)?
        };
        let Plan::Record(root_rec) = &self.root else {
            unreachable!()
        };
        let DataType::Struct(root_fields) = &root_type else {
            unreachable!()
        };
        let root = StreamRecord::new(root_rec, root_fields, self.cfg.map_encoding)?;
        let wrap_slot = self
            .cfg
            .wrap_root
            .as_deref()
            .and_then(|name| root.slots.get(name).copied().map(|s| s as usize));
        let plan_can_prune = root.has_pruning;
        Some(StreamPlan {
            root,
            root_type,
            cfg: self.cfg,
            strict,
            wrap_slot,
            plan_can_prune,
            fallback,
        })
    }
}

// ---------------------------------------------------------------------------
// Matched consumer abstraction: ArrowColSink (real Arrow) vs NoopColSink (C2)
// ---------------------------------------------------------------------------

trait ColSink: Sized {
    fn new_for(data_type: &DataType) -> Result<Self, Abort>;
    fn len(&self) -> usize;
    fn append_null(&mut self);
    fn pad(&mut self, rows: usize);
    fn push_str_plain(&mut self, s: &str) -> Result<(), Abort>;
    fn push_str_escaped(&mut self, raw: &str) -> Result<(), Abort>;
    fn push_i64_opt(&mut self, v: Option<i64>);
    fn push_f64_opt(&mut self, v: Option<f64>);
    fn push_bool_opt(&mut self, v: Option<bool>);
    fn push_passthrough_null(&mut self);
    fn struct_children_mut(&mut self) -> (&mut [Self], usize);
    fn struct_close_non_null(&mut self);
    fn list_items_mut(&mut self) -> &mut Self;
    fn list_close_null(&mut self);
    fn list_close_non_null(&mut self, kept: usize) -> Result<(), Abort>;
    fn map_push_key_plain(&mut self, s: &str) -> Result<(), Abort>;
    fn map_push_key_escaped(&mut self, raw: &str) -> Result<(), Abort>;
    fn map_values_mut(&mut self) -> &mut Self;
    fn map_entry_close_non_null(&mut self);
    fn map_close_null(&mut self);
    fn map_close_non_null(&mut self, kept: usize) -> Result<(), Abort>;
}

impl ColSink for Column {
    #[inline(always)]
    fn new_for(data_type: &DataType) -> Result<Self, Abort> {
        Column::new(data_type).map_err(|_| Abort::Unsupported)
    }

    #[inline(always)]
    fn len(&self) -> usize {
        Column::len(self)
    }

    #[inline(always)]
    fn append_null(&mut self) {
        Column::append_null(self);
    }

    #[inline(always)]
    fn pad(&mut self, rows: usize) {
        Column::pad(self, rows);
    }

    #[inline(always)]
    fn push_str_plain(&mut self, s: &str) -> Result<(), Abort> {
        let Column::Utf8(b) = self else {
            return Err(Abort::Unsupported);
        };
        append_str(b, s).map_err(|_| Abort::Unsupported)
    }

    #[inline(always)]
    fn push_str_escaped(&mut self, raw: &str) -> Result<(), Abort> {
        let Column::Utf8(b) = self else {
            return Err(Abort::Unsupported);
        };
        if b.values_slice().len() + raw.len() > i32::MAX as usize {
            return Err(Abort::Unsupported);
        }
        unescape_into(raw, b);
        b.append_value("");
        Ok(())
    }

    #[inline(always)]
    fn push_i64_opt(&mut self, v: Option<i64>) {
        let Column::Int(b) = self else {
            unreachable!("int column")
        };
        b.append_option(v);
    }

    #[inline(always)]
    fn push_f64_opt(&mut self, v: Option<f64>) {
        let Column::Float(b) = self else {
            unreachable!("float column")
        };
        b.append_option(v);
    }

    #[inline(always)]
    fn push_bool_opt(&mut self, v: Option<bool>) {
        let Column::Bool(b) = self else {
            unreachable!("bool column")
        };
        b.append_option(v);
    }

    #[inline(always)]
    fn push_passthrough_null(&mut self) {
        let Column::Null(n) = self else {
            unreachable!("null column")
        };
        *n += 1;
    }

    #[inline(always)]
    fn struct_children_mut(&mut self) -> (&mut [Self], usize) {
        let Column::Struct { len, children, .. } = self else {
            unreachable!("struct column")
        };
        (children, *len)
    }

    #[inline(always)]
    fn struct_close_non_null(&mut self) {
        let Column::Struct { valid, len, .. } = self else {
            unreachable!("struct column")
        };
        valid.append_non_null();
        *len += 1;
    }

    #[inline(always)]
    fn list_items_mut(&mut self) -> &mut Self {
        let Column::List { items, .. } = self else {
            unreachable!("list column")
        };
        items
    }

    #[inline(always)]
    fn list_close_null(&mut self) {
        let Column::List { offsets, valid, .. } = self else {
            unreachable!("list column")
        };
        offsets.push(*offsets.last().unwrap());
        valid.append_null();
    }

    #[inline(always)]
    fn list_close_non_null(&mut self, kept: usize) -> Result<(), Abort> {
        let Column::List { offsets, valid, .. } = self else {
            unreachable!("list column")
        };
        push_offset(offsets, kept).map_err(|_| Abort::Unsupported)?;
        valid.append_non_null();
        Ok(())
    }

    #[inline(always)]
    fn map_push_key_plain(&mut self, s: &str) -> Result<(), Abort> {
        let keys = match self {
            Column::List { items, .. } => match &mut **items {
                Column::Struct { children, .. } => match &mut children[..] {
                    [Column::Utf8(keys), _] => keys,
                    _ => return Err(Abort::Unsupported),
                },
                _ => return Err(Abort::Unsupported),
            },
            Column::Map { keys, .. } => keys,
            _ => return Err(Abort::Unsupported),
        };
        append_str(keys, s).map_err(|_| Abort::Unsupported)
    }

    #[inline(always)]
    fn map_push_key_escaped(&mut self, raw: &str) -> Result<(), Abort> {
        let keys = match self {
            Column::List { items, .. } => match &mut **items {
                Column::Struct { children, .. } => match &mut children[..] {
                    [Column::Utf8(keys), _] => keys,
                    _ => return Err(Abort::Unsupported),
                },
                _ => return Err(Abort::Unsupported),
            },
            Column::Map { keys, .. } => keys,
            _ => return Err(Abort::Unsupported),
        };
        if keys.values_slice().len() + raw.len() > i32::MAX as usize {
            return Err(Abort::Unsupported);
        }
        unescape_into(raw, keys);
        keys.append_value("");
        Ok(())
    }

    #[inline(always)]
    fn map_values_mut(&mut self) -> &mut Self {
        match self {
            Column::List { items, .. } => match &mut **items {
                Column::Struct { children, .. } => match &mut children[..] {
                    [_, value_col] => value_col,
                    _ => unreachable!("map kv struct"),
                },
                _ => unreachable!("map kv items"),
            },
            Column::Map { values, .. } => values,
            _ => unreachable!("map column"),
        }
    }

    #[inline(always)]
    fn map_entry_close_non_null(&mut self) {
        if let Column::List { items, .. } = self {
            if let Column::Struct { valid, len, .. } = &mut **items {
                valid.append_non_null();
                *len += 1;
            }
        }
    }

    #[inline(always)]
    fn map_close_null(&mut self) {
        match self {
            Column::List { offsets, valid, .. } | Column::Map { offsets, valid, .. } => {
                offsets.push(*offsets.last().unwrap());
                valid.append_null();
            }
            _ => unreachable!("map column"),
        }
    }

    #[inline(always)]
    fn map_close_non_null(&mut self, kept: usize) -> Result<(), Abort> {
        match self {
            Column::List { offsets, valid, .. } | Column::Map { offsets, valid, .. } => {
                push_offset(offsets, kept).map_err(|_| Abort::Unsupported)?;
                valid.append_non_null();
                Ok(())
            }
            _ => unreachable!("map column"),
        }
    }
}

/// Matched no-op consumer (Control C2): mirrors the exact schema tree with lightweight
/// length counters and a per-node checksum accumulator so LLVM cannot dead-code-eliminate
/// parsing, slot matching, numeric parsing, or string boundary inspection.
enum NoopColSink {
    Leaf {
        len: usize,
        acc: u64,
    },
    List {
        len: usize,
        acc: u64,
        items: Box<NoopColSink>,
    },
    Struct {
        len: usize,
        acc: u64,
        children: Vec<NoopColSink>,
    },
    Map {
        len: usize,
        acc: u64,
        values: Box<NoopColSink>,
    },
}

impl NoopColSink {
    fn fold_acc(&self) -> u64 {
        match self {
            NoopColSink::Leaf { len, acc } => acc.wrapping_add(*len as u64),
            NoopColSink::List { len, acc, items } => acc
                .wrapping_add(*len as u64)
                .wrapping_add(items.fold_acc().rotate_left(7)),
            NoopColSink::Struct { len, acc, children } => {
                let mut h = acc.wrapping_add(*len as u64);
                for c in children {
                    h = h.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ c.fold_acc();
                }
                h
            }
            NoopColSink::Map { len, acc, values } => acc
                .wrapping_add(*len as u64)
                .wrapping_add(values.fold_acc().rotate_left(13)),
        }
    }

    #[inline(always)]
    fn mix_str(acc: &mut u64, s: &str) {
        let b = s.as_bytes();
        let edge = if b.is_empty() {
            0u64
        } else {
            (u64::from(b[0]) << 8) | u64::from(b[b.len() - 1])
        };
        *acc = acc
            .wrapping_mul(0x9e37_79b9_7f4a_7c15)
            .wrapping_add((b.len() as u64) ^ edge);
    }
}

impl ColSink for NoopColSink {
    fn new_for(data_type: &DataType) -> Result<Self, Abort> {
        Ok(match data_type {
            DataType::Utf8 | DataType::Int64 | DataType::Float64 | DataType::Boolean
            | DataType::Null => NoopColSink::Leaf { len: 0, acc: 0 },
            DataType::List(field) => NoopColSink::List {
                len: 0,
                acc: 0,
                items: Box::new(NoopColSink::new_for(field.data_type())?),
            },
            DataType::Struct(fields) => NoopColSink::Struct {
                len: 0,
                acc: 0,
                children: fields
                    .iter()
                    .map(|f| NoopColSink::new_for(f.data_type()))
                    .collect::<Result<_, _>>()?,
            },
            DataType::Map(field, false) => {
                let DataType::Struct(entry) = field.data_type() else {
                    return Err(Abort::Unsupported);
                };
                let [_, value] = &entry.iter().collect::<Vec<_>>()[..] else {
                    return Err(Abort::Unsupported);
                };
                NoopColSink::Map {
                    len: 0,
                    acc: 0,
                    values: Box::new(NoopColSink::new_for(value.data_type())?),
                }
            }
            _ => return Err(Abort::Unsupported),
        })
    }

    #[inline(always)]
    fn len(&self) -> usize {
        match self {
            NoopColSink::Leaf { len, .. }
            | NoopColSink::List { len, .. }
            | NoopColSink::Struct { len, .. }
            | NoopColSink::Map { len, .. } => *len,
        }
    }

    #[inline(always)]
    fn append_null(&mut self) {
        match self {
            NoopColSink::Leaf { len, acc }
            | NoopColSink::List { len, acc, .. }
            | NoopColSink::Struct { len, acc, .. }
            | NoopColSink::Map { len, acc, .. } => {
                *len += 1;
                *acc = acc.wrapping_add(1);
            }
        }
    }

    #[inline(always)]
    fn pad(&mut self, rows: usize) {
        let missing = rows - self.len();
        if missing > 0 {
            match self {
                NoopColSink::Leaf { len, acc }
                | NoopColSink::List { len, acc, .. }
                | NoopColSink::Struct { len, acc, .. }
                | NoopColSink::Map { len, acc, .. } => {
                    *len += missing;
                    *acc = acc.wrapping_add(missing as u64);
                }
            }
        }
    }

    #[inline(always)]
    fn push_str_plain(&mut self, s: &str) -> Result<(), Abort> {
        let NoopColSink::Leaf { len, acc } = self else {
            return Err(Abort::Unsupported);
        };
        *len += 1;
        Self::mix_str(acc, s);
        Ok(())
    }

    #[inline(always)]
    fn push_str_escaped(&mut self, raw: &str) -> Result<(), Abort> {
        struct HashWrite(u64);
        impl std::fmt::Write for HashWrite {
            #[inline(always)]
            fn write_str(&mut self, s: &str) -> std::fmt::Result {
                NoopColSink::mix_str(&mut self.0, s);
                Ok(())
            }
            #[inline(always)]
            fn write_char(&mut self, c: char) -> std::fmt::Result {
                self.0 = self.0.wrapping_mul(0x9e37_79b9_7f4a_7c15).wrapping_add(u64::from(c));
                Ok(())
            }
        }
        let NoopColSink::Leaf { len, acc } = self else {
            return Err(Abort::Unsupported);
        };
        *len += 1;
        let mut w = HashWrite(*acc);
        unescape_into(raw, &mut w);
        *acc = w.0;
        Ok(())
    }

    #[inline(always)]
    fn push_i64_opt(&mut self, v: Option<i64>) {
        let NoopColSink::Leaf { len, acc } = self else {
            unreachable!()
        };
        *len += 1;
        *acc = acc.wrapping_add(v.map_or(1, |x| x as u64 ^ 0x55aa));
    }

    #[inline(always)]
    fn push_f64_opt(&mut self, v: Option<f64>) {
        let NoopColSink::Leaf { len, acc } = self else {
            unreachable!()
        };
        *len += 1;
        *acc = acc.wrapping_add(v.map_or(1, |x| x.to_bits() ^ 0xaa55));
    }

    #[inline(always)]
    fn push_bool_opt(&mut self, v: Option<bool>) {
        let NoopColSink::Leaf { len, acc } = self else {
            unreachable!()
        };
        *len += 1;
        *acc = acc.wrapping_add(v.map_or(1, |x| if x { 3 } else { 2 }));
    }

    #[inline(always)]
    fn push_passthrough_null(&mut self) {
        self.append_null();
    }

    #[inline(always)]
    fn struct_children_mut(&mut self) -> (&mut [Self], usize) {
        let NoopColSink::Struct { len, children, .. } = self else {
            unreachable!()
        };
        (children, *len)
    }

    #[inline(always)]
    fn struct_close_non_null(&mut self) {
        let NoopColSink::Struct { len, acc, .. } = self else {
            unreachable!()
        };
        *len += 1;
        *acc = acc.wrapping_add(0x11);
    }

    #[inline(always)]
    fn list_items_mut(&mut self) -> &mut Self {
        let NoopColSink::List { items, .. } = self else {
            unreachable!()
        };
        items
    }

    #[inline(always)]
    fn list_close_null(&mut self) {
        let NoopColSink::List { len, acc, .. } = self else {
            unreachable!()
        };
        *len += 1;
        *acc = acc.wrapping_add(1);
    }

    #[inline(always)]
    fn list_close_non_null(&mut self, kept: usize) -> Result<(), Abort> {
        let NoopColSink::List { len, acc, .. } = self else {
            unreachable!()
        };
        *len += 1;
        *acc = acc.wrapping_add(kept as u64 + 7);
        Ok(())
    }

    #[inline(always)]
    fn map_push_key_plain(&mut self, s: &str) -> Result<(), Abort> {
        match self {
            NoopColSink::List { items, acc, .. } => {
                if let NoopColSink::Struct { acc: ia, .. } = &mut **items {
                    Self::mix_str(ia, s);
                } else {
                    Self::mix_str(acc, s);
                }
            }
            NoopColSink::Map { acc, .. } => Self::mix_str(acc, s),
            _ => unreachable!(),
        }
        Ok(())
    }

    #[inline(always)]
    fn map_push_key_escaped(&mut self, raw: &str) -> Result<(), Abort> {
        struct HashWrite(u64);
        impl std::fmt::Write for HashWrite {
            #[inline(always)]
            fn write_str(&mut self, s: &str) -> std::fmt::Result {
                NoopColSink::mix_str(&mut self.0, s);
                Ok(())
            }
            #[inline(always)]
            fn write_char(&mut self, c: char) -> std::fmt::Result {
                self.0 = self.0.wrapping_mul(0x9e37_79b9_7f4a_7c15).wrapping_add(u64::from(c));
                Ok(())
            }
        }
        let target = match self {
            NoopColSink::List { items, acc, .. } => {
                if let NoopColSink::Struct { acc: ia, .. } = &mut **items {
                    ia
                } else {
                    acc
                }
            }
            NoopColSink::Map { acc, .. } => acc,
            _ => unreachable!(),
        };
        let mut w = HashWrite(*target);
        unescape_into(raw, &mut w);
        *target = w.0;
        Ok(())
    }

    #[inline(always)]
    fn map_values_mut(&mut self) -> &mut Self {
        match self {
            NoopColSink::List { items, .. } => match &mut **items {
                NoopColSink::Struct { children, .. } => &mut children[1],
                _ => unreachable!(),
            },
            NoopColSink::Map { values, .. } => values,
            _ => unreachable!(),
        }
    }

    #[inline(always)]
    fn map_entry_close_non_null(&mut self) {
        if let NoopColSink::List { items, .. } = self {
            if let NoopColSink::Struct { len, .. } = &mut **items {
                *len += 1;
            }
        }
    }

    #[inline(always)]
    fn map_close_null(&mut self) {
        match self {
            NoopColSink::List { len, acc, .. } | NoopColSink::Map { len, acc, .. } => {
                *len += 1;
                *acc = acc.wrapping_add(1);
            }
            _ => unreachable!(),
        }
    }

    #[inline(always)]
    fn map_close_non_null(&mut self, kept: usize) -> Result<(), Abort> {
        match self {
            NoopColSink::List { len, acc, .. } | NoopColSink::Map { len, acc, .. } => {
                *len += 1;
                *acc = acc.wrapping_add(kept as u64 + 13);
                Ok(())
            }
            _ => unreachable!(),
        }
    }
}

// ---------------------------------------------------------------------------
// Single-pass fused number value
// ---------------------------------------------------------------------------

enum ParsedNum {
    /// Exact integer fitting in `i64` with `whole <= 18` digits and NOT `-0`.
    ShortInt(i64),
    /// `-0`, `>= 19` digits, fractional `.`, or exponent `e`/`E`.
    Other(Number),
}

impl ParsedNum {
    #[inline(always)]
    fn is_i64(&self) -> bool {
        match self {
            ParsedNum::ShortInt(_) => true,
            ParsedNum::Other(n) => n.is_i64(),
        }
    }

    #[inline(always)]
    fn as_i64(&self) -> Option<i64> {
        match self {
            ParsedNum::ShortInt(v) => Some(*v),
            ParsedNum::Other(n) => n.as_i64(),
        }
    }

    #[inline(always)]
    fn is_u64(&self) -> bool {
        match self {
            ParsedNum::ShortInt(v) => *v >= 0,
            ParsedNum::Other(n) => n.is_u64(),
        }
    }

    #[inline(always)]
    fn is_f64(&self) -> bool {
        match self {
            ParsedNum::ShortInt(_) => false,
            ParsedNum::Other(n) => n.is_f64(),
        }
    }

    #[inline(always)]
    fn as_f64(&self) -> Option<f64> {
        match self {
            ParsedNum::ShortInt(v) => Some(*v as f64),
            ParsedNum::Other(n) => n.as_f64(),
        }
    }
}

// ---------------------------------------------------------------------------
// Single-pass schema-guided streaming decoder
// ---------------------------------------------------------------------------

struct StreamDecoder<'a, 'r, S, const REPARSE_NUM: bool> {
    cfg: &'a NormaliseConfig,
    strict: bool,
    b: &'r [u8],
    row: &'r str,
    i: usize,
    strings: u64,
    /// Reusable buffer for unescaping object keys (never borrowed across recursive calls).
    key_buf: String,
    /// Stack-framed map keys for duplicate detection on nested maps (`<= 16` entries).
    map_keys: Vec<Cow<'r, str>>,
    /// Depth-indexed hash sets for duplicate detection on wide maps (`> 16` entries).
    map_seen_sets: Vec<FxHashSet<Cow<'r, str>>>,
    map_depth: usize,
    _sink: std::marker::PhantomData<S>,
}

impl<'a, 'r, S: ColSink, const REPARSE_NUM: bool> StreamDecoder<'a, 'r, S, REPARSE_NUM> {
    fn new(cfg: &'a NormaliseConfig, strict: bool) -> Self {
        Self {
            cfg,
            strict,
            b: &[],
            row: "",
            i: 0,
            strings: 0,
            key_buf: String::new(),
            map_keys: Vec::new(),
            map_seen_sets: Vec::new(),
            map_depth: 0,
            _sink: std::marker::PhantomData,
        }
    }

    #[inline(always)]
    fn reset_row(&mut self, row: &'r str) {
        self.b = row.as_bytes();
        self.row = row;
        self.i = 0;
        self.map_keys.clear();
        self.map_depth = 0;
    }

    #[inline(always)]
    fn peek(&self) -> Option<u8> {
        self.b.get(self.i).copied()
    }

    #[inline(always)]
    fn ws(&mut self) {
        while let Some(b' ' | b'\n' | b'\t' | b'\r') = self.peek() {
            self.i += 1;
        }
    }

    #[inline(always)]
    fn expect(&mut self, c: u8) -> Result<(), Abort> {
        if self.peek() == Some(c) {
            self.i += 1;
            Ok(())
        } else {
            Err(Abort::SyntaxError)
        }
    }

    #[inline(always)]
    fn literal(&mut self, word: &[u8]) -> Result<(), Abort> {
        if self.b[self.i..].starts_with(word) {
            self.i += word.len();
            Ok(())
        } else {
            Err(Abort::SyntaxError)
        }
    }

    #[inline]
    fn hex4(&mut self) -> Result<u16, Abort> {
        let d = self.b.get(self.i..self.i + 4).ok_or(Abort::SyntaxError)?;
        let [a, b, c, e] = [d[0], d[1], d[2], d[3]].map(|x| HEX[x as usize]);
        if (a | b | c | e) & 0xF0 != 0 {
            return Err(Abort::SyntaxError);
        }
        self.i += 4;
        Ok(u16::from(a) << 12 | u16::from(b) << 8 | u16::from(c) << 4 | u16::from(e))
    }

    fn escape(&mut self) -> Result<(), Abort> {
        let Some(c) = self.peek() else {
            return Err(Abort::SyntaxError);
        };
        self.i += 1;
        match c {
            b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't' => Ok(()),
            b'u' => match self.hex4()? {
                0xD800..=0xDBFF => {
                    self.expect(b'\\')?;
                    self.expect(b'u')?;
                    match self.hex4()? {
                        0xDC00..=0xDFFF => Ok(()),
                        _ => Err(Abort::SyntaxError),
                    }
                }
                0xDC00..=0xDFFF => Err(Abort::SyntaxError),
                _ => Ok(()),
            },
            _ => Err(Abort::SyntaxError),
        }
    }

    /// Scan a JSON string literal, returning `(start, end, escaped)` inside its quotes.
    #[inline]
    fn scan_string(&mut self) -> Result<(usize, usize, bool), Abort> {
        self.expect(b'"')?;
        let start = self.i;
        let mut escaped = false;
        loop {
            self.i += plain_prefix(&self.b[self.i..]);
            match self.peek() {
                Some(b'"') => {
                    let end = self.i;
                    self.i += 1;
                    return Ok((start, end, escaped));
                }
                Some(b'\\') => {
                    escaped = true;
                    while let Some(&[b'\\', b'u', d0, d1, d2, d3]) = self.b.get(self.i..self.i + 6)
                    {
                        let [a, b, c, e] = [d0, d1, d2, d3].map(|x| HEX[x as usize]);
                        let code = u16::from(a) << 12
                            | u16::from(b) << 8
                            | u16::from(c) << 4
                            | u16::from(e);
                        if (a | b | c | e) & 0xF0 != 0 || (0xD800..=0xDFFF).contains(&code) {
                            break;
                        }
                        self.i += 6;
                    }
                    if self.peek() == Some(b'\\') {
                        self.i += 1;
                        self.escape()?;
                    }
                }
                _ => return Err(Abort::SyntaxError),
            }
        }
    }

    /// Scan and validate a JSON number, fusing short-integer accumulation when `!REPARSE_NUM`.
    #[inline]
    fn scan_number(&mut self) -> Result<ParsedNum, Abort> {
        let start = self.i;
        let negative = if self.peek() == Some(b'-') {
            self.i += 1;
            true
        } else {
            false
        };
        let mut acc = 0i64;
        let whole = match self.peek() {
            Some(b'0') => {
                self.i += 1;
                1usize
            }
            Some(d @ b'1'..=b'9') => {
                self.i += 1;
                if !REPARSE_NUM {
                    acc = i64::from(d - b'0');
                }
                let from = self.i;
                while let Some(d @ b'0'..=b'9') = self.peek() {
                    self.i += 1;
                    if !REPARSE_NUM && self.i - from < 18 {
                        acc = acc.wrapping_mul(10).wrapping_add(i64::from(d - b'0'));
                    }
                }
                1 + (self.i - from)
            }
            _ => return Err(Abort::SyntaxError),
        };
        let mut plain = true;
        let mut integer = true;
        if self.peek() == Some(b'.') {
            integer = false;
            self.i += 1;
            let from = self.i;
            while let Some(b'0'..=b'9') = self.peek() {
                self.i += 1;
            }
            if self.i == from {
                return Err(Abort::SyntaxError);
            }
        }
        if let Some(b'e' | b'E') = self.peek() {
            plain = false;
            integer = false;
            self.i += 1;
            if let Some(b'+' | b'-') = self.peek() {
                self.i += 1;
            }
            let from = self.i;
            while let Some(b'0'..=b'9') = self.peek() {
                self.i += 1;
            }
            if self.i == from {
                return Err(Abort::SyntaxError);
            }
        }
        let text = &self.row[start..self.i];
        if !plain || self.i - start > 300 {
            let v: Value = serde_json::from_str(text).map_err(|_| Abort::SyntaxError)?;
            let Value::Number(n) = v else {
                return Err(Abort::SyntaxError);
            };
            return Ok(ParsedNum::Other(n));
        }
        if REPARSE_NUM {
            // Control C5a: intentionally mirror stock `strict_fits` double parse + `Number` parse.
            let _check: Number = text.parse().map_err(|_| Abort::SyntaxError)?;
            let n: Number = text.parse().map_err(|_| Abort::SyntaxError)?;
            return Ok(ParsedNum::Other(n));
        }
        if integer && whole <= 18 && !(negative && acc == 0) {
            let val = if negative { -acc } else { acc };
            return Ok(ParsedNum::ShortInt(val));
        }
        let n: Number = text.parse().map_err(|_| Abort::SyntaxError)?;
        Ok(ParsedNum::Other(n))
    }

    /// Validate and skip an arbitrary JSON value without decoding it.
    fn skip_value(&mut self, depth: usize) -> Result<(), Abort> {
        match self.peek() {
            Some(b'{') => {
                if depth + 1 > MAX_DEPTH {
                    return Err(Abort::SyntaxError);
                }
                self.i += 1;
                self.ws();
                if self.peek() == Some(b'}') {
                    self.i += 1;
                    return Ok(());
                }
                loop {
                    self.ws();
                    self.scan_string()?;
                    self.ws();
                    self.expect(b':')?;
                    self.ws();
                    self.skip_value(depth + 1)?;
                    self.ws();
                    match self.peek() {
                        Some(b',') => self.i += 1,
                        Some(b'}') => {
                            self.i += 1;
                            return Ok(());
                        }
                        _ => return Err(Abort::SyntaxError),
                    }
                }
            }
            Some(b'[') => {
                if depth + 1 > MAX_DEPTH {
                    return Err(Abort::SyntaxError);
                }
                self.i += 1;
                self.ws();
                if self.peek() == Some(b']') {
                    self.i += 1;
                    return Ok(());
                }
                loop {
                    self.ws();
                    self.skip_value(depth + 1)?;
                    self.ws();
                    match self.peek() {
                        Some(b',') => self.i += 1,
                        Some(b']') => {
                            self.i += 1;
                            return Ok(());
                        }
                        _ => return Err(Abort::SyntaxError),
                    }
                }
            }
            Some(b'"') => {
                self.scan_string()?;
                Ok(())
            }
            Some(b't') => self.literal(b"true"),
            Some(b'f') => self.literal(b"false"),
            Some(b'n') => self.literal(b"null"),
            Some(b'-' | b'0'..=b'9') => {
                self.scan_number()?;
                Ok(())
            }
            _ => Err(Abort::SyntaxError),
        }
    }

    fn parse_null_record(&mut self, record: &StreamRecord<'_>, col: &mut S) -> Result<(), Abort> {
        let (children, row) = col.struct_children_mut();
        for (field, child) in record.fields.iter().zip(children.iter_mut()) {
            if field.node.null_is_null() {
                continue;
            }
            child.pad(row);
            match &field.node {
                StreamNode::Record {
                    record: sub,
                    nullable: false,
                } => self.parse_null_record(sub, child)?,
                StreamNode::Never { nullable: false } => return Err(Abort::Unsupported),
                _ => unreachable!(),
            }
        }
        self.strings += record.fields.len() as u64;
        col.struct_close_non_null();
        Ok(())
    }

    fn parse_root_wrapped(
        &mut self,
        root: &StreamRecord<'_>,
        wrap_slot: Option<usize>,
        col: &mut S,
    ) -> Result<(), Abort> {
        let (children, row) = col.struct_children_mut();
        match wrap_slot {
            Some(slot) => {
                let field = &root.fields[slot];
                let child = &mut children[slot];
                child.pad(row);
                // Stream raw row directly at depth 0 (synthetic wrapper adds no JSON nesting).
                self.ws();
                self.parse_value(&field.node, child, 0)?;
                self.ws();
                if self.i != self.b.len() {
                    return Err(Abort::SyntaxError);
                }
            }
            None => {
                // `wrap_root` names a field not in the output record (either unknown or pruned).
                if self.strict {
                    return Err(Abort::Misfit);
                }
                if root.pruning.iter().any(|(n, _)| {
                    self.cfg
                        .wrap_root
                        .as_deref()
                        .is_some_and(|w| w == *n)
                }) {
                    return Err(Abort::Fallback);
                }
                // Validate the row text even though the wrapped field is dropped.
                self.ws();
                self.skip_value(0)?;
                self.ws();
                if self.i != self.b.len() {
                    return Err(Abort::SyntaxError);
                }
            }
        }
        // Check any other non-nullable Record / Never fields (always absent in wrapped root).
        if root.required_record_mask != 0 || !root.required_record_hi.is_empty() {
            let wrap_bit = wrap_slot
                .filter(|&s| s < 64)
                .map_or(0u64, |s| 1u64 << s);
            let missing_lo = root.required_record_mask & !wrap_bit;
            if missing_lo != 0 {
                if self.strict {
                    return Err(Abort::Misfit);
                }
                let mut m = missing_lo;
                while m != 0 {
                    let k = m.trailing_zeros() as usize;
                    m &= m - 1;
                    self.fill_missing_required(&root.fields[k].node, &mut children[k], row)?;
                }
            }
            for &k in &root.required_record_hi {
                if Some(k) != wrap_slot {
                    if self.strict {
                        return Err(Abort::Misfit);
                    }
                    self.fill_missing_required(&root.fields[k].node, &mut children[k], row)?;
                }
            }
        }
        self.strings += root.fields.len() as u64;
        col.struct_close_non_null();
        Ok(())
    }

    fn fill_missing_required(
        &mut self,
        node: &StreamNode<'_>,
        child: &mut S,
        row: usize,
    ) -> Result<(), Abort> {
        child.pad(row);
        match node {
            StreamNode::Record {
                record: sub,
                nullable: false,
            } => self.parse_null_record(sub, child),
            StreamNode::Never { nullable: false } => Err(Abort::Unsupported),
            _ => unreachable!(),
        }
    }

    #[inline]
    fn parse_value(
        &mut self,
        node: &StreamNode<'_>,
        col: &mut S,
        depth: usize,
    ) -> Result<(), Abort> {
        match self.peek() {
            Some(b'n') => {
                self.literal(b"null")?;
                match node {
                    StreamNode::Record {
                        record,
                        nullable: false,
                    } => {
                        if self.strict {
                            return Err(Abort::Misfit);
                        }
                        self.parse_null_record(record, col)
                    }
                    StreamNode::Never { nullable: false } => Err(Abort::Unsupported),
                    StreamNode::Passthrough => {
                        col.push_passthrough_null();
                        Ok(())
                    }
                    _ => {
                        col.append_null();
                        Ok(())
                    }
                }
            }
            Some(b'{') => match node {
                StreamNode::Record { record, .. } => self.parse_record(record, col, depth),
                StreamNode::Map(values) => self.parse_map(values, col, depth),
                StreamNode::String if !self.strict => Err(Abort::Fallback),
                StreamNode::Int if !self.strict => {
                    self.skip_value(depth)?;
                    col.push_i64_opt(None);
                    Ok(())
                }
                StreamNode::Double if !self.strict => {
                    self.skip_value(depth)?;
                    col.push_f64_opt(None);
                    Ok(())
                }
                StreamNode::Boolean if !self.strict => {
                    self.skip_value(depth)?;
                    col.push_bool_opt(None);
                    Ok(())
                }
                StreamNode::NullOnly if !self.strict => {
                    self.skip_value(depth)?;
                    col.append_null();
                    Ok(())
                }
                StreamNode::Array(_) if !self.strict => Err(Abort::Fallback),
                StreamNode::Never { .. } | StreamNode::Passthrough => Err(Abort::Unsupported),
                _ => Err(Abort::Misfit),
            },
            Some(b'[') => match node {
                StreamNode::Array(items) => self.parse_array(items, col, depth),
                StreamNode::String | StreamNode::Map(_) if !self.strict => Err(Abort::Fallback),
                StreamNode::Int if !self.strict => {
                    self.skip_value(depth)?;
                    col.push_i64_opt(None);
                    Ok(())
                }
                StreamNode::Double if !self.strict => {
                    self.skip_value(depth)?;
                    col.push_f64_opt(None);
                    Ok(())
                }
                StreamNode::Boolean if !self.strict => {
                    self.skip_value(depth)?;
                    col.push_bool_opt(None);
                    Ok(())
                }
                StreamNode::NullOnly if !self.strict => {
                    self.skip_value(depth)?;
                    col.append_null();
                    Ok(())
                }
                StreamNode::Record { record, .. } if !self.strict => {
                    // Array in place of record: matches no promoted field, becomes struct-of-nulls.
                    self.skip_value(depth)?;
                    self.parse_null_record(record, col)
                }
                StreamNode::Never { .. } | StreamNode::Passthrough => Err(Abort::Unsupported),
                _ => Err(Abort::Misfit),
            },
            Some(b'"') => match node {
                StreamNode::String => {
                    let (s, e, escaped) = self.scan_string()?;
                    let text = &self.row[s..e];
                    if escaped {
                        col.push_str_escaped(text)?;
                    } else {
                        col.push_str_plain(text)?;
                    }
                    self.strings += 1;
                    Ok(())
                }
                StreamNode::Int if !self.strict => {
                    let (s, e, escaped) = self.scan_string()?;
                    if self.cfg.coerce_string {
                        let v = if escaped {
                            unescape(&self.row[s..e]).parse::<i64>().ok()
                        } else {
                            self.row[s..e].parse::<i64>().ok()
                        };
                        col.push_i64_opt(v);
                    } else {
                        col.push_i64_opt(None);
                    }
                    Ok(())
                }
                StreamNode::Double if !self.strict => {
                    let (s, e, escaped) = self.scan_string()?;
                    if self.cfg.coerce_string {
                        let v = if escaped {
                            unescape(&self.row[s..e])
                                .parse::<f64>()
                                .ok()
                                .filter(|f| f.is_finite())
                        } else {
                            self.row[s..e].parse::<f64>().ok().filter(|f| f.is_finite())
                        };
                        col.push_f64_opt(v);
                    } else {
                        col.push_f64_opt(None);
                    }
                    Ok(())
                }
                StreamNode::Boolean if !self.strict => {
                    let (s, e, escaped) = self.scan_string()?;
                    if self.cfg.coerce_string {
                        let txt: Cow<'r, str> = if escaped {
                            Cow::Owned(unescape(&self.row[s..e]))
                        } else {
                            Cow::Borrowed(&self.row[s..e])
                        };
                        let v = match &*txt {
                            "true" | "1" => Some(true),
                            "false" | "0" => Some(false),
                            _ => None,
                        };
                        col.push_bool_opt(v);
                    } else {
                        col.push_bool_opt(None);
                    }
                    Ok(())
                }
                StreamNode::NullOnly if !self.strict => {
                    self.scan_string()?;
                    col.append_null();
                    Ok(())
                }
                StreamNode::Record { record, .. } => {
                    let (s, e, escaped) = self.scan_string()?;
                    self.parse_promoted_string(record, col, s, e, escaped)
                }
                StreamNode::Array(_) | StreamNode::Map(_) if !self.strict => Err(Abort::Fallback),
                StreamNode::Never { .. } | StreamNode::Passthrough => Err(Abort::Unsupported),
                _ => Err(Abort::Misfit),
            },
            Some(b't') => {
                self.literal(b"true")?;
                self.parse_bool_value(node, col, true)
            }
            Some(b'f') => {
                self.literal(b"false")?;
                self.parse_bool_value(node, col, false)
            }
            Some(b'-' | b'0'..=b'9') => {
                let n = self.scan_number()?;
                self.parse_num_value(node, col, n)
            }
            _ => Err(Abort::SyntaxError),
        }
    }

    #[inline]
    fn parse_bool_value(
        &mut self,
        node: &StreamNode<'_>,
        col: &mut S,
        val: bool,
    ) -> Result<(), Abort> {
        match node {
            StreamNode::Boolean => {
                col.push_bool_opt(Some(val));
                Ok(())
            }
            StreamNode::Record { record, .. } => self.parse_promoted_bool(record, col, val),
            StreamNode::String | StreamNode::Array(_) | StreamNode::Map(_) if !self.strict => {
                Err(Abort::Fallback)
            }
            StreamNode::Int if !self.strict => {
                col.push_i64_opt(None);
                Ok(())
            }
            StreamNode::Double if !self.strict => {
                col.push_f64_opt(None);
                Ok(())
            }
            StreamNode::NullOnly if !self.strict => {
                col.append_null();
                Ok(())
            }
            StreamNode::Never { .. } | StreamNode::Passthrough => Err(Abort::Unsupported),
            _ => Err(Abort::Misfit),
        }
    }

    #[inline]
    fn parse_num_value(
        &mut self,
        node: &StreamNode<'_>,
        col: &mut S,
        n: ParsedNum,
    ) -> Result<(), Abort> {
        match node {
            StreamNode::Int => {
                if self.strict && !n.is_i64() {
                    return Err(Abort::Misfit);
                }
                col.push_i64_opt(n.as_i64());
                Ok(())
            }
            StreamNode::Double => {
                col.push_f64_opt(n.as_f64());
                Ok(())
            }
            StreamNode::Record { record, .. } => self.parse_promoted_num(record, col, n),
            StreamNode::String | StreamNode::Array(_) | StreamNode::Map(_) if !self.strict => {
                Err(Abort::Fallback)
            }
            StreamNode::Boolean if !self.strict => {
                col.push_bool_opt(None);
                Ok(())
            }
            StreamNode::NullOnly if !self.strict => {
                col.append_null();
                Ok(())
            }
            StreamNode::Never { .. } | StreamNode::Passthrough => Err(Abort::Unsupported),
            _ => Err(Abort::Misfit),
        }
    }

    fn parse_promoted_string(
        &mut self,
        record: &StreamRecord<'_>,
        col: &mut S,
        s: usize,
        e: usize,
        escaped: bool,
    ) -> Result<(), Abort> {
        if record.pruning.iter().any(|&(_, p)| p == Promoted::String) {
            return Err(Abort::Fallback);
        }
        let mut matched: Option<usize> = None;
        let mut match_count = 0usize;
        for &(k, p) in &record.promoted_fields {
            if p == Promoted::String {
                matched = Some(k);
                match_count += 1;
            }
        }
        if match_count > 1 {
            return Err(Abort::Fallback);
        }
        if self.strict && match_count == 0 {
            return Err(Abort::Misfit);
        }
        let (children, row) = col.struct_children_mut();
        if let Some(k) = matched {
            let field = &record.fields[k];
            if field.node.can_prune() {
                return Err(Abort::Fallback);
            }
            let child = &mut children[k];
            child.pad(row);
            match &field.node {
                StreamNode::String => {
                    let text = &self.row[s..e];
                    if escaped {
                        child.push_str_escaped(text)?;
                    } else {
                        child.push_str_plain(text)?;
                    }
                    self.strings += 1;
                }
                StreamNode::Int if !self.strict => {
                    let v = if self.cfg.coerce_string {
                        if escaped {
                            unescape(&self.row[s..e]).parse::<i64>().ok()
                        } else {
                            self.row[s..e].parse::<i64>().ok()
                        }
                    } else {
                        None
                    };
                    child.push_i64_opt(v);
                }
                StreamNode::Double if !self.strict => {
                    let v = if self.cfg.coerce_string {
                        if escaped {
                            unescape(&self.row[s..e])
                                .parse::<f64>()
                                .ok()
                                .filter(|f| f.is_finite())
                        } else {
                            self.row[s..e].parse::<f64>().ok().filter(|f| f.is_finite())
                        }
                    } else {
                        None
                    };
                    child.push_f64_opt(v);
                }
                StreamNode::Boolean if !self.strict => {
                    let v = if self.cfg.coerce_string {
                        let txt: Cow<'r, str> = if escaped {
                            Cow::Owned(unescape(&self.row[s..e]))
                        } else {
                            Cow::Borrowed(&self.row[s..e])
                        };
                        match &*txt {
                            "true" | "1" => Some(true),
                            "false" | "0" => Some(false),
                            _ => None,
                        }
                    } else {
                        None
                    };
                    child.push_bool_opt(v);
                }
                StreamNode::NullOnly if !self.strict => child.append_null(),
                StreamNode::Record { .. } | StreamNode::Array(_) | StreamNode::Map(_) => {
                    return Err(Abort::Fallback);
                }
                StreamNode::Never { .. } | StreamNode::Passthrough => {
                    return Err(Abort::Unsupported);
                }
                _ => return Err(Abort::Misfit),
            }
        }
        self.finish_promoted_record(record, children, row, matched)?;
        col.struct_close_non_null();
        Ok(())
    }

    fn parse_promoted_bool(
        &mut self,
        record: &StreamRecord<'_>,
        col: &mut S,
        val: bool,
    ) -> Result<(), Abort> {
        if record.pruning.iter().any(|&(_, p)| p == Promoted::Boolean) {
            return Err(Abort::Fallback);
        }
        let mut matched: Option<usize> = None;
        let mut match_count = 0usize;
        for &(k, p) in &record.promoted_fields {
            if p == Promoted::Boolean {
                matched = Some(k);
                match_count += 1;
            }
        }
        if match_count > 1 {
            return Err(Abort::Fallback);
        }
        if self.strict && match_count == 0 {
            return Err(Abort::Misfit);
        }
        let (children, row) = col.struct_children_mut();
        if let Some(k) = matched {
            let field = &record.fields[k];
            if field.node.can_prune() {
                return Err(Abort::Fallback);
            }
            let child = &mut children[k];
            child.pad(row);
            self.parse_bool_value(&field.node, child, val)?;
        }
        self.finish_promoted_record(record, children, row, matched)?;
        col.struct_close_non_null();
        Ok(())
    }

    fn parse_promoted_num(
        &mut self,
        record: &StreamRecord<'_>,
        col: &mut S,
        n: ParsedNum,
    ) -> Result<(), Abort> {
        let num_matches = |p: Promoted| match p {
            Promoted::Int => n.is_i64() || n.is_u64(),
            Promoted::Float => n.is_f64() || !record.has_int_field,
            _ => false,
        };
        if record.pruning.iter().any(|&(_, p)| num_matches(p)) {
            return Err(Abort::Fallback);
        }
        let mut matched: Option<usize> = None;
        let mut match_count = 0usize;
        for &(k, p) in &record.promoted_fields {
            if num_matches(p) {
                matched = Some(k);
                match_count += 1;
            }
        }
        if match_count > 1 {
            return Err(Abort::Fallback);
        }
        if self.strict && match_count == 0 {
            return Err(Abort::Misfit);
        }
        let (children, row) = col.struct_children_mut();
        if let Some(k) = matched {
            let field = &record.fields[k];
            if field.node.can_prune() {
                return Err(Abort::Fallback);
            }
            let child = &mut children[k];
            child.pad(row);
            match &field.node {
                StreamNode::Int => {
                    if self.strict && !n.is_i64() {
                        return Err(Abort::Misfit);
                    }
                    child.push_i64_opt(n.as_i64());
                }
                StreamNode::Double => child.push_f64_opt(n.as_f64()),
                _ => return Err(Abort::Fallback),
            }
        }
        self.finish_promoted_record(record, children, row, matched)?;
        col.struct_close_non_null();
        Ok(())
    }

    fn finish_promoted_record(
        &mut self,
        record: &StreamRecord<'_>,
        children: &mut [S],
        row: usize,
        matched: Option<usize>,
    ) -> Result<(), Abort> {
        let matched_bit = matched.filter(|&k| k < 64).map_or(0u64, |k| 1u64 << k);
        let missing_lo = record.required_record_mask & !matched_bit;
        if missing_lo != 0 {
            if self.strict {
                return Err(Abort::Misfit);
            }
            let mut m = missing_lo;
            while m != 0 {
                let k = m.trailing_zeros() as usize;
                m &= m - 1;
                self.fill_missing_required(&record.fields[k].node, &mut children[k], row)?;
            }
        }
        for &k in &record.required_record_hi {
            if Some(k) != matched {
                if self.strict {
                    return Err(Abort::Misfit);
                }
                self.fill_missing_required(&record.fields[k].node, &mut children[k], row)?;
            }
        }
        self.strings += record.fields.len() as u64;
        Ok(())
    }

    #[inline]
    fn parse_record(
        &mut self,
        record: &StreamRecord<'_>,
        col: &mut S,
        depth: usize,
    ) -> Result<(), Abort> {
        if depth + 1 > MAX_DEPTH {
            return Err(Abort::SyntaxError);
        }
        self.i += 1; // consume '{'
        self.ws();
        let (children, row) = col.struct_children_mut();
        let n_fields = record.fields.len();
        let wide = record.names.len() > 64;
        let mut seen_mask = 0u64;
        let mut seen_words: Vec<u64> = if wide {
            vec![0u64; record.names.len().div_ceil(64)]
        } else {
            Vec::new()
        };
        if self.peek() == Some(b'}') {
            self.i += 1;
        } else {
            let mut next = 0usize;
            loop {
                self.ws();
                let (ks, ke, kesc) = self.scan_string()?;
                let slot = if !kesc {
                    let key = &self.row[ks..ke];
                    match record.names.get(next) {
                        Some(&name) if name == key => Some(next),
                        _ => record.slots.get(key).map(|&s| s as usize),
                    }
                } else {
                    self.key_buf.clear();
                    unescape_into(&self.row[ks..ke], &mut self.key_buf);
                    let key = self.key_buf.as_str();
                    match record.names.get(next) {
                        Some(&name) if name == key => Some(next),
                        _ => record.slots.get(key).map(|&s| s as usize),
                    }
                };
                self.ws();
                self.expect(b':')?;
                self.ws();
                match slot {
                    Some(s) => {
                        if !wide {
                            let bit = 1u64 << s;
                            if (seen_mask & bit) != 0 {
                                return Err(Abort::Fallback);
                            }
                            seen_mask |= bit;
                        } else {
                            let word = &mut seen_words[s / 64];
                            let bit = 1u64 << (s % 64);
                            if (*word & bit) != 0 {
                                return Err(Abort::Fallback);
                            }
                            *word |= bit;
                        }
                        if s < n_fields {
                            let field = &record.fields[s];
                            let child = &mut children[s];
                            child.pad(row);
                            self.parse_value(&field.node, child, depth + 1)?;
                        } else {
                            // Pruning slot: null does not prune; any non-null value falls back.
                            if self.peek() == Some(b'n') {
                                self.literal(b"null")?;
                            } else {
                                return Err(Abort::Fallback);
                            }
                        }
                        next = s + 1;
                    }
                    None if self.strict => return Err(Abort::Misfit),
                    None => self.skip_value(depth + 1)?,
                }
                self.ws();
                match self.peek() {
                    Some(b',') => self.i += 1,
                    Some(b'}') => {
                        self.i += 1;
                        break;
                    }
                    _ => return Err(Abort::SyntaxError),
                }
            }
        }
        // Verify / fill missing non-nullable Record or Never fields.
        let missing_lo = record.required_record_mask & !if wide { seen_words[0] } else { seen_mask };
        if missing_lo != 0 {
            if self.strict {
                return Err(Abort::Misfit);
            }
            let mut m = missing_lo;
            while m != 0 {
                let k = m.trailing_zeros() as usize;
                m &= m - 1;
                self.fill_missing_required(&record.fields[k].node, &mut children[k], row)?;
            }
        }
        if !record.required_record_hi.is_empty() {
            for &k in &record.required_record_hi {
                let seen = (seen_words[k / 64] & (1u64 << (k % 64))) != 0;
                if !seen {
                    if self.strict {
                        return Err(Abort::Misfit);
                    }
                    self.fill_missing_required(&record.fields[k].node, &mut children[k], row)?;
                }
            }
        }
        self.strings += n_fields as u64;
        col.struct_close_non_null();
        Ok(())
    }

    #[inline]
    fn parse_array(
        &mut self,
        items: &StreamNode<'_>,
        col: &mut S,
        depth: usize,
    ) -> Result<(), Abort> {
        if depth + 1 > MAX_DEPTH {
            return Err(Abort::SyntaxError);
        }
        self.i += 1; // consume '['
        self.ws();
        if self.peek() == Some(b']') {
            self.i += 1;
            if self.cfg.empty_as_null {
                col.list_close_null();
            } else {
                col.list_close_non_null(0)?;
            }
            return Ok(());
        }
        let item_col = col.list_items_mut();
        let mut kept = 0usize;
        loop {
            self.ws();
            self.parse_value(items, item_col, depth + 1)?;
            kept += 1;
            self.ws();
            match self.peek() {
                Some(b',') => self.i += 1,
                Some(b']') => {
                    self.i += 1;
                    break;
                }
                _ => return Err(Abort::SyntaxError),
            }
        }
        col.list_close_non_null(kept)
    }

    #[inline]
    fn parse_map(
        &mut self,
        values: &StreamNode<'_>,
        col: &mut S,
        depth: usize,
    ) -> Result<(), Abort> {
        if depth + 1 > MAX_DEPTH {
            return Err(Abort::SyntaxError);
        }
        self.i += 1; // consume '{'
        self.ws();
        if self.peek() == Some(b'}') {
            self.i += 1;
            if self.cfg.empty_as_null {
                col.map_close_null();
            } else {
                col.map_close_non_null(0)?;
            }
            return Ok(());
        }
        let entry_strings = if self.cfg.map_encoding == MapEncoding::KeyValueEntries {
            3u64
        } else {
            1u64
        };
        let map_depth = self.map_depth;
        self.map_depth += 1;
        let first = self.map_keys.len();
        let mut use_set = false;
        let mut kept = 0usize;
        loop {
            self.ws();
            let (ks, ke, kesc) = self.scan_string()?;
            let raw_key = &self.row[ks..ke];
            let key: Cow<'r, str> = if kesc {
                Cow::Owned(unescape(raw_key))
            } else {
                Cow::Borrowed(raw_key)
            };
            // Nested-map safe duplicate-key detection.
            let count = self.map_keys.len() - first;
            if !use_set {
                if count < 16 {
                    if self.map_keys[first..].iter().any(|k| *k == key) {
                        return Err(Abort::Fallback);
                    }
                    self.map_keys.push(key.clone());
                } else {
                    if self.map_seen_sets.len() <= map_depth {
                        self.map_seen_sets.resize_with(map_depth + 1, FxHashSet::default);
                    }
                    let set = &mut self.map_seen_sets[map_depth];
                    set.clear();
                    for k in self.map_keys.drain(first..) {
                        set.insert(k);
                    }
                    if !set.insert(key.clone()) {
                        return Err(Abort::Fallback);
                    }
                    use_set = true;
                }
            } else if !self.map_seen_sets[map_depth].insert(key.clone()) {
                return Err(Abort::Fallback);
            }
            self.ws();
            self.expect(b':')?;
            self.ws();
            let value_col = col.map_values_mut();
            self.parse_value(values, value_col, depth + 1)?;
            if kesc {
                col.map_push_key_escaped(raw_key)?;
            } else {
                col.map_push_key_plain(raw_key)?;
            }
            col.map_entry_close_non_null();
            self.strings += entry_strings;
            kept += 1;
            self.ws();
            match self.peek() {
                Some(b',') => self.i += 1,
                Some(b'}') => {
                    self.i += 1;
                    break;
                }
                _ => return Err(Abort::SyntaxError),
            }
        }
        self.map_keys.truncate(first);
        self.map_depth = map_depth;
        col.map_close_non_null(kept)
    }
}

// ---------------------------------------------------------------------------
// StreamPlan execution entrypoints
// ---------------------------------------------------------------------------

impl StreamPlan<'_> {
    #[inline]
    fn run_rows<S: ColSink, const REPARSE_NUM: bool>(
        &self,
        rows: &[Option<&str>],
    ) -> Result<(S, usize, u64), (Abort, usize)> {
        let mut col = S::new_for(&self.root_type).map_err(|e| (e, 0))?;
        let mut d = StreamDecoder::<S, REPARSE_NUM>::new(self.cfg, self.strict);
        let wrapped = self.cfg.wrap_root.is_some();
        let mut fast_rows = 0usize;
        for (idx, row) in rows.iter().enumerate() {
            let Some(row) = row else {
                col.append_null();
                fast_rows += 1;
                continue;
            };
            d.reset_row(row);
            let res = if wrapped {
                d.parse_root_wrapped(&self.root, self.wrap_slot, &mut col)
            } else {
                d.ws();
                let r = match d.peek() {
                    Some(b'{') => d.parse_record(&self.root, &mut col, 0),
                    Some(b'n') => {
                        d.literal(b"null").and_then(|()| {
                            if self.strict {
                                Err(Abort::Misfit)
                            } else {
                                d.parse_null_record(&self.root, &mut col)
                            }
                        })
                    }
                    Some(b'"') => {
                        d.scan_string()
                            .and_then(|(s, e, esc)| d.parse_promoted_string(&self.root, &mut col, s, e, esc))
                    }
                    Some(b't') => d.literal(b"true").and_then(|()| d.parse_promoted_bool(&self.root, &mut col, true)),
                    Some(b'f') => d.literal(b"false").and_then(|()| d.parse_promoted_bool(&self.root, &mut col, false)),
                    Some(b'-' | b'0'..=b'9') => {
                        d.scan_number().and_then(|n| d.parse_promoted_num(&self.root, &mut col, n))
                    }
                    Some(b'[') => {
                        if self.strict {
                            Err(Abort::Misfit)
                        } else {
                            d.skip_value(0)
                                .and_then(|()| d.parse_null_record(&self.root, &mut col))
                        }
                    }
                    _ => Err(Abort::SyntaxError),
                };
                if r.is_ok() {
                    d.ws();
                    if d.i != d.b.len() {
                        Err(Abort::SyntaxError)
                    } else {
                        Ok(())
                    }
                } else {
                    r
                }
            };
            if let Err(abort) = res {
                return Err((abort, fast_rows));
            }
            let _ = idx;
            fast_rows += 1;
        }
        Ok((col, fast_rows, d.strings))
    }

    fn finish_or_fallback(
        &self,
        rows: &[Option<&str>],
        first_row: usize,
        res: Result<(Column, usize, u64), (Abort, usize)>,
    ) -> (Option<(StructArray, Vec<PrunedValue>)>, StreamStats) {
        let n_rows = rows.len();
        match res {
            Ok((col, fast_rows, strings)) => {
                let stats = StreamStats {
                    rows: n_rows,
                    fast_rows,
                    fell_back: false,
                    abort_kind: None,
                };
                if strings >= u64::from(u32::MAX) / 2 {
                    return (None, StreamStats { abort_kind: Some("strings_overflow"), ..stats });
                }
                let Ok(arr) = col.finish() else {
                    return (None, StreamStats { abort_kind: Some("arrow_finish"), ..stats });
                };
                let Some(struct_arr) = arr.as_any().downcast_ref::<StructArray>() else {
                    return (None, StreamStats { abort_kind: Some("downcast"), ..stats });
                };
                (Some((struct_arr.clone(), Vec::new())), stats)
            }
            Err((abort, fast_rows)) => {
                // Any abort (including Misfit, which may precede a duplicate-key overwrite
                // as in `{"v__float":false,"v__float":1.5}` or a syntax error under wrap_root)
                // delegates to the precompiled stock ArrowPlan for 100% exact parity.
                let out = self.fallback.normalise(rows, first_row);
                (
                    out,
                    StreamStats {
                        rows: n_rows,
                        fast_rows,
                        fell_back: true,
                        abort_kind: Some(abort.as_str()),
                    },
                )
            }
        }
    }

    /// Normalise `rows` straight into a `StructArray`, matching `ArrowPlan::normalise`.
    #[doc(hidden)]
    pub fn normalise(
        &self,
        rows: &[Option<&str>],
        first_row: usize,
    ) -> Option<(StructArray, Vec<PrunedValue>)> {
        self.normalise_with_stats(rows, first_row).0
    }

    /// Normalise `rows` with diagnostic stats (fast rows, fallback flag, abort kind).
    #[doc(hidden)]
    pub fn normalise_with_stats(
        &self,
        rows: &[Option<&str>],
        first_row: usize,
    ) -> (Option<(StructArray, Vec<PrunedValue>)>, StreamStats) {
        let res = self.run_rows::<Column, false>(rows);
        self.finish_or_fallback(rows, first_row, res)
    }

    /// Control C5a: exact same streaming engine, intentionally re-parsing integers twice.
    #[doc(hidden)]
    pub fn normalise_reparse(
        &self,
        rows: &[Option<&str>],
        first_row: usize,
    ) -> (Option<(StructArray, Vec<PrunedValue>)>, StreamStats) {
        let res = self.run_rows::<Column, true>(rows);
        self.finish_or_fallback(rows, first_row, res)
    }

    /// Control C2: exact same generic `StreamDecoder` driving matched `NoopColSink`.
    #[doc(hidden)]
    pub fn normalise_noop(&self, rows: &[Option<&str>]) -> Option<u64> {
        match self.run_rows::<NoopColSink, false>(rows) {
            Ok((sink, _, strings)) => {
                if strings >= u64::from(u32::MAX) / 2 {
                    return None;
                }
                Some(black_box(sink.fold_acc().wrapping_add(strings)))
            }
            Err((Abort::Misfit, _)) if self.cfg.wrap_root.is_none() && !self.plan_can_prune => None,
            Err((Abort::SyntaxError, _)) if self.strict && self.cfg.wrap_root.is_none() => None,
            Err(_) => None,
        }
    }
}

// ---------------------------------------------------------------------------
// Exhaustive fuzz & adversarial edge-case parity tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::normalise::prune_schema;
    use serde_json::json;
    use std::collections::HashSet;

    struct Rng(u64);
    impl Rng {
        fn below(&mut self, n: u64) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0 % n
        }
    }

    fn random_text(rng: &mut Rng, depth: u32, out: &mut String) {
        let ws = |rng: &mut Rng, out: &mut String| {
            if rng.below(4) == 0 {
                out.push_str([" ", "\n", "\t", "\r", "  "][rng.below(5) as usize]);
            }
        };
        let keys = [
            "a",
            "b",
            "c",
            "id",
            "v__string",
            "v__int",
            "v__float",
            "v__boolean",
            "v",
        ];
        ws(rng, out);
        if rng.below(60) == 0 {
            out.push_str(
                [
                    "0123",
                    "-012",
                    "00",
                    "1.",
                    ".5",
                    "+1",
                    "1e",
                    "--1",
                    "nul",
                    "tru",
                    "\"\\x\"",
                    "\"\\ud800\"",
                    "\"\\udc00x\"",
                    "\"a\tb\"",
                    "[1,]",
                    "{\"a\":1,}",
                    "{\"a\" 1}",
                    "1e999",
                ][rng.below(18) as usize],
            );
            return;
        }
        let pick = if depth == 0 {
            3 + rng.below(6)
        } else {
            rng.below(9)
        };
        match pick {
            0 | 1 => {
                out.push('{');
                let n = rng.below(5);
                for i in 0..n {
                    if i > 0 {
                        out.push(',');
                    }
                    ws(rng, out);
                    let key = keys[rng.below(keys.len() as u64) as usize];
                    match rng.below(12) {
                        0 => out.push_str(&format!("\"\\u{:04x}{}\"", key.as_bytes()[0], &key[1..])),
                        _ => out.push_str(&format!("\"{key}\"")),
                    }
                    ws(rng, out);
                    out.push(':');
                    random_text(rng, depth - 1, out);
                }
                ws(rng, out);
                out.push('}');
            }
            2 => {
                out.push('[');
                let n = rng.below(4);
                for i in 0..n {
                    if i > 0 {
                        out.push(',');
                    }
                    random_text(rng, depth - 1, out);
                }
                ws(rng, out);
                out.push(']');
            }
            3 => out.push_str("null"),
            4 => out.push_str(["true", "false"][rng.below(2) as usize]),
            5 | 6 => out.push_str(
                [
                    "0",
                    "-0",
                    "12",
                    "-12",
                    "1.5",
                    "-0.0",
                    "1e2",
                    "-1.25E-3",
                    "2.5e+3",
                    "123456789012345678901234",
                    "9223372036854775807",
                    "9223372036854775808",
                    "-9223372036854775808",
                    "-9223372036854775809",
                    "18446744073709551615",
                    "18446744073709551616",
                    "999999999999999999",
                    "1000000000000000000",
                    "0.1",
                    "100",
                ][rng.below(20) as usize],
            ),
            _ => out.push_str(
                [
                    "\"s\"",
                    "\"\"",
                    "\"a\\nb\"",
                    "\"\\u00e9t\\u00e9\"",
                    "\"\\ud83d\\ude00\"",
                    "\"q\\\"q\"",
                    "\"12\"",
                    "\"-3\"",
                    "\"2.5\"",
                    "\"true\"",
                    "\"0\"",
                    "\"nan\"",
                    "\"inf\"",
                    "\"1e999\"",
                    "\"caf\u{e9}\"",
                ][rng.below(15) as usize],
            ),
        }
        ws(rng, out);
    }

    fn normalise_configs() -> Vec<NormaliseConfig> {
        let mut configs = Vec::new();
        for map_encoding in [MapEncoding::Mapping, MapEncoding::KeyValueEntries] {
            for (empty_as_null, coerce_string) in [(true, false), (false, true)] {
                for wrap_root in [None, Some("w".to_string())] {
                    configs.push(NormaliseConfig {
                        empty_as_null,
                        coerce_string,
                        map_encoding,
                        wrap_root,
                    });
                }
            }
        }
        configs
    }

    #[test]
    fn test_stream_matches_stock_arrow_fuzz() {
        use crate::{infer_json_schema_from_strings, SchemaInferenceConfig};
        let mut rng = Rng(0xd1b5_4a32_d192_ed03);
        let configs = normalise_configs();
        let prunes: [HashSet<String>; 4] = [
            HashSet::new(),
            ["v__string".to_string()].into(),
            ["a".to_string(), "v__int".to_string()].into(),
            ["b".to_string()].into(),
        ];
        let (mut loose_ok, mut strict_ok, mut strict_none, mut fast_loose, mut fast_strict) =
            (0usize, 0usize, 0usize, 0usize, 0usize);
        for case in 0..2500 {
            let wrap = case % 5 != 4;
            let mut rows: Vec<Option<String>> = Vec::new();
            for _ in 0..1 + rng.below(6) {
                let mut text = String::new();
                if !wrap && rng.below(8) != 0 {
                    text.push_str("{\"a\":");
                    random_text(&mut rng, 3, &mut text);
                    text.push_str(",\"v\":");
                    random_text(&mut rng, 3, &mut text);
                    text.push('}');
                } else {
                    random_text(&mut rng, 4, &mut text);
                }
                let text = match rng.below(14) {
                    0 => {
                        let mut half = text.len() / 2;
                        while !text.is_char_boundary(half) {
                            half -= 1;
                        }
                        text[..half].to_string()
                    }
                    1 => format!("{text} x"),
                    2 => format!("{text}\n{text}"),
                    _ => text,
                };
                rows.push(if rng.below(15) == 0 { None } else { Some(text) });
            }
            let inferred_from = match case % 7 {
                3 => &rows[..rows.len() - 1],
                _ => &rows[..],
            };
            let beside = case % 6 == 1;
            let strings: Vec<String> = inferred_from
                .iter()
                .flatten()
                .filter_map(|r| serde_json::from_str::<Value>(r).ok())
                .map(|v| match (wrap, beside) {
                    (true, true) => json!({"w": v, "a": "x"}),
                    (true, false) => json!({"w": v}),
                    (false, _) => v,
                })
                .map(|v| v.to_string())
                .collect();
            if strings.is_empty() {
                continue;
            }
            let config = SchemaInferenceConfig {
                avro: true,
                map_threshold: [20, 2, 0][case % 3],
                unify_maps: case % 2 == 0,
                wrap_scalars: case % 4 != 3,
                ..Default::default()
            };
            let Ok(inferred) = infer_json_schema_from_strings(&strings, config) else {
                continue;
            };
            if inferred.schema.get("type") != Some(&json!("record")) {
                continue;
            }
            let cfg = NormaliseConfig {
                wrap_root: wrap.then(|| "w".to_string()),
                ..configs[case % configs.len()].clone()
            };
            let prune = &prunes[case % prunes.len()];
            let mut out_schema = inferred.schema.clone();
            prune_schema(&mut out_schema, prune);
            let native = cfg.map_encoding == MapEncoding::Mapping;
            let Ok(fields) = crate::parquet::avro_record_fields(&out_schema, native) else {
                continue;
            };
            let plan = NormalisePlan::new(&inferred.schema, &cfg, prune);
            let borrowed: Vec<Option<&str>> = rows.iter().map(Option::as_deref).collect();

            // Non-strict parity
            let stock_l = plan.to_arrow(&fields).and_then(|p| p.normalise(&borrowed, 7));
            let stream_l = plan.to_arrow_stream(&fields).map(|p| p.normalise_with_stats(&borrowed, 7));
            match (stock_l, stream_l) {
                (Some(s), Some((Some(m), st))) => {
                    assert_eq!(m, s, "loose mismatch case={case} rows={rows:?} schema={}", inferred.schema);
                    loose_ok += 1;
                    if !st.fell_back {
                        fast_loose += 1;
                    }
                }
                (None, Some((None, _))) | (None, None) => {}
                (a, b) => panic!("loose option mismatch case={case}: stock={a:?} stream={b:?}\nrows={rows:?}\nschema={}", inferred.schema),
            }

            // Strict parity (including REPARSE_NUM=true)
            let stock_s = plan.to_arrow_strict(&fields).and_then(|p| p.normalise(&borrowed, 7));
            let stream_s = plan.to_arrow_stream_strict(&fields).map(|p| p.normalise_with_stats(&borrowed, 7));
            let stream_rp = plan.to_arrow_stream_strict(&fields).map(|p| p.normalise_reparse(&borrowed, 7));
            assert_eq!(
                stream_s.as_ref().map(|(o, _)| o),
                stream_rp.as_ref().map(|(o, _)| o),
                "reparse mismatch case={case}"
            );
            match (stock_s, stream_s) {
                (Some(s), Some((Some(m), st))) => {
                    assert_eq!(m, s, "strict mismatch case={case} rows={rows:?} schema={}", inferred.schema);
                    strict_ok += 1;
                    if !st.fell_back {
                        fast_strict += 1;
                    }
                }
                (None, Some((None, _))) | (None, None) => strict_none += 1,
                (a, b) => panic!("strict option mismatch case={case}: stock={a:?} stream={b:?}\nrows={rows:?}\nschema={}", inferred.schema),
            }
        }
        eprintln!(
            "m5 fuzz: loose_ok={loose_ok} (fast={fast_loose}), strict_ok={strict_ok} (fast={fast_strict}), strict_none={strict_none}"
        );
        assert!(loose_ok > 500 && fast_loose > 100);
        assert!(strict_ok > 100 && strict_none > 100);
    }

    fn assert_both_match(
        schema: &Value,
        cfg: &NormaliseConfig,
        prune: &HashSet<String>,
        rows: &[Option<&str>],
    ) {
        let mut out_schema = schema.clone();
        prune_schema(&mut out_schema, prune);
        let native = cfg.map_encoding == MapEncoding::Mapping;
        let fields = crate::parquet::avro_record_fields(&out_schema, native).unwrap();
        let plan = NormalisePlan::new(schema, cfg, prune);

        let stock_l = plan.to_arrow(&fields).and_then(|p| p.normalise(rows, 0));
        let stream_l = plan.to_arrow_stream(&fields).and_then(|p| p.normalise(rows, 0));
        assert_eq!(stream_l, stock_l, "loose mismatch for {rows:?}");

        let stock_s = plan.to_arrow_strict(&fields).and_then(|p| p.normalise(rows, 0));
        let stream_s = plan.to_arrow_stream_strict(&fields).and_then(|p| p.normalise(rows, 0));
        assert_eq!(stream_s, stock_s, "strict mismatch for {rows:?}");
    }

    #[test]
    fn test_stream_misfit_before_syntax_error_under_wrap_root() {
        let schema = json!({
            "type": "record",
            "name": "document",
            "fields": [{
                "name": "claims",
                "type": {"type": "map", "values": {"type": "array", "items": {
                    "type": "record", "name": "c",
                    "fields": [{"name": "a", "type": ["null", "string"]}]
                }}}
            }]
        });
        let cfg = NormaliseConfig {
            wrap_root: Some("claims".into()),
            map_encoding: MapEncoding::KeyValueEntries,
            ..Default::default()
        };
        let rows = [
            Some(r#"{"P1":[{"a":"ok"}]}"#),
            Some(r#"{"P31":[{"UNKNOWN":1}, BAD"#),
            Some(r#"{"P2":[{"a":123, BAD"#),
            Some(r#"{"P3":[{"a":"ok"}]}"#),
        ];
        assert_both_match(&schema, &cfg, &HashSet::new(), &rows);
        // Valid misfit still returns None strictly
        let misfit = [Some(r#"{"P31":[{"UNKNOWN":1}]}"#)];
        let fields = crate::parquet::avro_record_fields(&schema, false).unwrap();
        let plan = NormalisePlan::new(&schema, &cfg, &HashSet::new());
        assert!(plan.to_arrow_stream_strict(&fields).unwrap().normalise(&misfit, 0).is_none());
    }

    #[test]
    fn test_stream_depth_limit_wrapped_and_unwrapped() {
        let nested = |d: usize| format!("{}1{}", "[".repeat(d), "]".repeat(d));
        let (d127, d128) = (nested(127), nested(128));
        // Unwrapped
        let schema = json!({
            "type": "record",
            "name": "document",
            "fields": [{"name": "x", "type": ["null", "string"]}]
        });
        let cfg = NormaliseConfig {
            wrap_root: Some("x".into()),
            ..Default::default()
        };
        assert_both_match(&schema, &cfg, &HashSet::new(), &[Some(&d127), Some(&d128)]);
    }

    #[test]
    fn test_stream_malformed_json_edges() {
        let schema = json!({
            "type": "record",
            "name": "document",
            "fields": [
                {"name": "s", "type": ["null", "string"]},
                {"name": "i", "type": ["null", "long"]},
                {"name": "f", "type": ["null", "double"]}
            ]
        });
        let bad_rows = [
            r#"{"s":"ok","i":1,"#,
            r#"{"s":"ok"} trailing"#,
            r#"{"s":"\ud800"}"#,
            r#"{"s":"\udc00"}"#,
            "{\"s\":\"a\x01b\"}",
            "{\"s\":\"a\tb\"}",
            r#"{"i":0123}"#,
            r#"{"i":-01}"#,
            r#"{"f":1.}"#,
            r#"{"f":.5}"#,
            r#"{"f":1e}"#,
            r#"{"f":1e999}"#,
        ];
        for cfg in [
            NormaliseConfig::default(),
            NormaliseConfig {
                wrap_root: Some("s".into()),
                ..Default::default()
            },
        ] {
            for r in bad_rows {
                assert_both_match(&schema, &cfg, &HashSet::new(), &[Some(r)]);
            }
        }
    }

    #[test]
    fn test_stream_numeric_widths_and_promoted_precision() {
        let schema = json!({
            "type": "record",
            "name": "document",
            "fields": [
                {"name": "i", "type": ["null", "long"]},
                {"name": "f", "type": ["null", "double"]},
                {"name": "precision", "type": ["null", {
                    "type": "record", "name": "precision",
                    "fields": [
                        {"name": "precision__integer", "type": ["null", "long"]},
                        {"name": "precision__number", "type": ["null", "double"]}
                    ]
                }]},
                {"name": "latitude", "type": ["null", {
                    "type": "record", "name": "latitude",
                    "fields": [
                        {"name": "latitude__number", "type": ["null", "double"]}
                    ]
                }]}
            ]
        });
        let cfg = NormaliseConfig::default();
        let nums = [
            "0",
            "-0",
            "999999999999999999",
            "1000000000000000000",
            "9223372036854775807",
            "-9223372036854775808",
            "9223372036854775808",
            "-9223372036854775809",
            "18446744073709551615",
            "18446744073709551616",
            "1e2",
            "1.5",
            "-0.0",
        ];
        for n in nums {
            let r = format!(r#"{{"i":{n},"f":{n},"precision":{n},"latitude":{n}}}"#);
            assert_both_match(&schema, &cfg, &HashSet::new(), &[Some(&r)]);
        }
    }

    #[test]
    fn test_stream_nested_maps_and_wide_record_dups() {
        // Nested maps with >16 entries in both outer and inner maps + duplicates + escapes
        let mut outer = serde_json::Map::new();
        for i in 0..20 {
            let mut inner = serde_json::Map::new();
            for j in 0..20 {
                inner.insert(format!("k{j}"), json!(format!("v{i}_{j}")));
            }
            outer.insert(format!("P{i}"), Value::Object(inner));
        }
        let clean = serde_json::to_string(&Value::Object(outer)).unwrap();
        let dup_outer = r#"{"a":{"x":"1"},"b":{"y":"2"},"\u0061":{"x":"3"}}"#;
        let dup_inner = r#"{"a":{"x":"1","y":"2","\u0078":"3"}}"#;
        let schema = json!({
            "type": "record",
            "name": "document",
            "fields": [{
                "name": "m",
                "type": {"type": "map", "values": {"type": "map", "values": "string"}}
            }]
        });
        for map_encoding in [MapEncoding::KeyValueEntries, MapEncoding::Mapping] {
            let cfg = NormaliseConfig {
                wrap_root: Some("m".into()),
                map_encoding,
                ..Default::default()
            };
            assert_both_match(
                &schema,
                &cfg,
                &HashSet::new(),
                &[Some(&clean), Some(dup_outer), Some(dup_inner)],
            );
            // Clean nested >16 maps must stay on fast path (no fallback)
            let fields = crate::parquet::avro_record_fields(&schema, map_encoding == MapEncoding::Mapping).unwrap();
            let plan = NormalisePlan::new(&schema, &cfg, &HashSet::new());
            let (out, st) = plan
                .to_arrow_stream_strict(&fields)
                .unwrap()
                .normalise_with_stats(&[Some(&clean)], 0);
            assert!(out.is_some());
            assert!(!st.fell_back);
        }

        // Wide record with 70 fields (> 64): non-nullable slot 5 (< 64), nested 70-field record at slot 69, & dup key > 64
        let inner_fields: Vec<Value> = (0..70)
            .map(|i| json!({"name": format!("g{i}"), "type": ["null", "long"]}))
            .collect();
        let mut fields_json: Vec<Value> = (0..69)
            .map(|i| {
                if i == 5 {
                    json!({
                        "name": "f5",
                        "type": {"type": "record", "name": "req_lo", "fields": [{"name": "y", "type": ["null", "string"]}]}
                    })
                } else {
                    json!({"name": format!("f{i}"), "type": ["null", "long"]})
                }
            })
            .collect();
        fields_json.push(json!({
            "name": "f69",
            "type": {"type": "record", "name": "req_sub", "fields": inner_fields}
        }));
        let wide_schema = json!({"type": "record", "name": "wide", "fields": fields_json});
        let cfg = NormaliseConfig::default();
        assert_both_match(
            &wide_schema,
            &cfg,
            &HashSet::new(),
            &[
                Some(r#"{"f0":1,"f5":{"y":"lo"},"f68":2,"f69":{"g0":10,"g69":20}}"#),
                Some(r#"{"f0":1,"f68":2,"f69":{"g0":10}}"#), // missing non-nullable slot 5 (< 64) in wide record
                Some(r#"{"f0":1,"f5":{"y":"lo"},"f68":2}"#), // missing non-nullable slot 69 (>= 64)
                Some(r#"{"f5":{"y":"lo"},"f68":1,"f68":2,"f69":{"g0":10}}"#), // dup key > 64
                Some(r#"{"f5":{"y":"lo"},"f69":{"g69":1,"g69":2}}"#), // dup key inside nested wide record
                Some(r#"{"f5":{"y":"lo"},"f68":1,"f69":{"g0":10},"f68":2}"#), // outer dup after nested wide record
            ],
        );
    }

    #[test]
    fn test_stream_ce10_null_vs_absence_and_empty_as_null() {
        let schema = json!({
            "type": "record",
            "name": "document",
            "fields": [
                {"name": "req_rec", "type": {"type": "record", "name": "rr", "fields": [{"name": "x", "type": ["null", "long"]}]}},
                {"name": "opt_rec", "type": ["null", {"type": "record", "name": "or", "fields": [{"name": "x", "type": ["null", "long"]}]}]},
                {"name": "arr", "type": ["null", {"type": "array", "items": "string"}]},
                {"name": "map", "type": ["null", {"type": "map", "values": "string"}]}
            ]
        });
        for empty_as_null in [true, false] {
            let cfg = NormaliseConfig {
                empty_as_null,
                ..Default::default()
            };
            assert_both_match(
                &schema,
                &cfg,
                &HashSet::new(),
                &[
                    Some(r#"{}"#),
                    Some(r#"{"req_rec":null,"opt_rec":null,"arr":[],"map":{}}"#),
                    Some(r#"{"req_rec":{},"opt_rec":{},"arr":["a"],"map":{"k":"v"}}"#),
                ],
            );
        }
    }

    #[test]
    fn test_stream_pruning_null_fast_path_and_non_null_fallback() {
        let schema = json!({
            "type": "record",
            "name": "document",
            "fields": [{
                "name": "items",
                "type": {"type": "array", "items": {
                    "type": "record", "name": "it",
                    "fields": [
                        {"name": "id", "type": ["null", "string"]},
                        {"name": "error", "type": ["null", "string"]}
                    ]
                }}
            }]
        });
        let prune: HashSet<String> = ["error".to_string()].into();
        let cfg = NormaliseConfig::default();
        let mut out_schema = schema.clone();
        prune_schema(&mut out_schema, &prune);
        let fields = crate::parquet::avro_record_fields(&out_schema, false).unwrap();
        let plan = NormalisePlan::new(&schema, &cfg, &prune);

        // Pruning field present with null stays on fast path
        let clean = [Some(r#"{"items":[{"id":"1","error":null}]}"#)];
        let (out, st) = plan.to_arrow_stream_strict(&fields).unwrap().normalise_with_stats(&clean, 0);
        assert_eq!(out, plan.to_arrow_strict(&fields).unwrap().normalise(&clean, 0));
        assert!(!st.fell_back);

        // Non-null pruning field falls back with exact PrunedValue
        let bad = [Some(r#"{"items":[{"id":"1","error":"boom"}]}"#)];
        let (out2, st2) = plan.to_arrow_stream_strict(&fields).unwrap().normalise_with_stats(&bad, 5);
        assert_eq!(out2, plan.to_arrow_strict(&fields).unwrap().normalise(&bad, 5));
        assert!(st2.fell_back);
        assert_eq!(out2.unwrap().1.len(), 1);
    }

    #[test]
    fn test_stream_strict_refuses_union_and_noop_control() {
        let union_schema = json!({
            "type": "record",
            "name": "document",
            "fields": [{"name": "u", "type": ["null", "string", "long"]}]
        });
        let cfg = NormaliseConfig::default();
        let fields = crate::parquet::avro_record_fields(&union_schema, false).unwrap();
        let plan = NormalisePlan::new(&union_schema, &cfg, &HashSet::new());
        assert!(plan.to_arrow_stream_strict(&fields).is_none());

        let ok_schema = json!({
            "type": "record",
            "name": "document",
            "fields": [{"name": "s", "type": ["null", "string"]}]
        });
        let ok_fields = crate::parquet::avro_record_fields(&ok_schema, false).unwrap();
        let ok_plan = NormalisePlan::new(&ok_schema, &cfg, &HashSet::new());
        let sp = ok_plan.to_arrow_stream_strict(&ok_fields).unwrap();
        assert!(sp.normalise_noop(&[Some(r#"{"s":"hi"}"#)]).unwrap() > 0);
        assert!(sp.normalise_noop(&[Some(r#"{"s":123}"#)]).is_none());
        assert!(sp.normalise_noop(&[Some(r#"{"extra":1}"#)]).is_none());
    }
}
