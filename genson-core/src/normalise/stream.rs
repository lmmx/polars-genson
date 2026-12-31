//! Rows decoded into Arrow as their text is read, with no token tape between: one pass over
//! a row, guided by the plan, appends each value to its column as it is lexed. The other
//! typed decoder ([`ArrowPlan`]) reads a row into a tape first and walks that.
//!
//! The arrays and pruned values are [`ArrowPlan`]'s. What this pass does not decode exactly
//! as it does (a pruned value, a key given twice, invalid text, a value coerced to its
//! field's type, or in strict mode a row that does not fit) stops it part way through the
//! row. What the row had appended is then taken back (`Column::truncate`), the row is
//! decoded by way of the tape into the same columns, and the next row is streamed again. So
//! a row left to the tape costs the part of it that was streamed and the undoing of that,
//! not its batch.
//!
//! Rows are streamed while that pays ([`Tally`]): where most are left to the tape, nearly
//! all go straight to it.

use super::plan::{Plan, Record};
use super::typed::{append_str, finish_rows, push_offset, ArrowPlan, Column, Decoder, Promoted};
use super::{MapEncoding, NormaliseConfig, NormalisePlan, PrunedValue};
use crate::extract::scan::{plain_prefix, HEX};
use crate::routes::{self, Route};
use crate::tape::{unescape, unescape_into, MAX_DEPTH};
use arrow::array::StructArray;
use arrow::datatypes::{DataType, Fields};
use rustc_hash::{FxHashMap, FxHashSet};
use serde_json::{Number, Value};
use std::borrow::Cow;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// A [`NormalisePlan`]'s typed decoder: by way of a token tape, or streamed. Both give the
/// same arrays and pruned values, or both `None`.
pub enum TypedPlan<'p> {
    Tape(Box<ArrowPlan<'p>>),
    Streamed(Box<StreamPlan<'p>>),
}

impl NormalisePlan<'_> {
    /// [`Self::to_arrow_strict`] (if `strict`) or [`Self::to_arrow`], streamed if `streamed`.
    pub fn to_typed(&self, fields: &Fields, strict: bool, streamed: bool) -> Option<TypedPlan<'_>> {
        Some(match (streamed, strict) {
            (true, _) => TypedPlan::Streamed(Box::new(self.compile_stream(fields, strict)?)),
            (false, true) => TypedPlan::Tape(Box::new(self.to_arrow_strict(fields)?)),
            (false, false) => TypedPlan::Tape(Box::new(self.to_arrow(fields)?)),
        })
    }
}

impl TypedPlan<'_> {
    /// See [`ArrowPlan::normalise`].
    pub fn normalise(
        &self,
        rows: &[Option<&str>],
        first_row: usize,
    ) -> Option<(StructArray, Vec<PrunedValue>)> {
        match self {
            TypedPlan::Tape(plan) => {
                routes::count(Route::Taped);
                plan.normalise(rows, first_row)
            }
            TypedPlan::Streamed(plan) => plan.normalise(rows, first_row),
        }
    }

    /// How the rows were decoded so far, if they are streamed.
    pub fn stream_stats(&self) -> Option<StreamStats> {
        match self {
            TypedPlan::Tape(_) => None,
            TypedPlan::Streamed(plan) => Some(plan.stats()),
        }
    }
}

/// Why the streaming of a row stopped. The tape decides what becomes of the row, whichever
/// it was (a row that seems not to fit can yet have the member given again, and fit).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Abort {
    /// Text `serde_json` rejects
    SyntaxError,
    /// A value that does not fit the schema strictly
    Misfit,
    /// A value only the tape decodes: one pruned, repeated or coerced
    Fallback,
    /// More than a column holds, or a value in an empty union
    Unsupported,
}

/// How the bytes of a plan's rows were decoded, over all its batches.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StreamStats {
    /// Bytes of the rows streamed whole
    pub streamed: u64,
    /// Bytes streamed of rows then left to the tape, and the cost of undoing them as bytes
    /// (`Column::truncate`): the work done in vain
    pub wasted: u64,
    /// Bytes of the rows decoded by way of the tape
    pub taped: u64,
    /// Rows whose streaming stopped part way
    pub aborts: u64,
}

impl StreamStats {
    /// Rows left to the tape before the share of them is judged
    const FREE_ABORTS: u64 = 4;

    /// Whether to stream the next row. A byte streamed saves a little under half of what the
    /// tape costs, and a byte streamed in vain costs a little over half, so streaming pays
    /// while the bytes wasted are fewer than those streamed. It goes on while they are at
    /// most half; past that, for one byte in 64 of those the tape decodes, to find whether
    /// the rows have changed.
    fn pays(&self) -> bool {
        self.aborts < Self::FREE_ABORTS || self.wasted <= self.streamed / 2 + self.taped / 64
    }

    fn add(&mut self, other: StreamStats) {
        self.streamed += other.streamed;
        self.wasted += other.wasted;
        self.taped += other.taped;
        self.aborts += other.aborts;
    }
}

/// A plan's [`StreamStats`], shared by the batches decoded at once: rows that do not stream
/// are found once for them all, however few rows a batch has.
#[derive(Default)]
struct Tally {
    streamed: AtomicU64,
    wasted: AtomicU64,
    taped: AtomicU64,
    aborts: AtomicU64,
}

impl Tally {
    fn load(&self) -> StreamStats {
        StreamStats {
            streamed: self.streamed.load(Relaxed),
            wasted: self.wasted.load(Relaxed),
            taped: self.taped.load(Relaxed),
            aborts: self.aborts.load(Relaxed),
        }
    }

    /// `batch`'s counts since it last gave them, added to the plan's.
    fn give(&self, batch: &mut StreamStats) {
        let batch = std::mem::take(batch);
        self.streamed.fetch_add(batch.streamed, Relaxed);
        self.wasted.fetch_add(batch.wasted, Relaxed);
        self.taped.fetch_add(batch.taped, Relaxed);
        self.aborts.fetch_add(batch.aborts, Relaxed);
    }
}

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

/// [`NormalisePlan`] compiled for streaming its rows into Arrow (see the module docs).
pub struct StreamPlan<'p> {
    root: StreamRecord<'p>,
    root_type: DataType,
    cfg: &'p NormaliseConfig,
    strict: bool,
    wrap_slot: Option<usize>,
    /// The rows not streamed are decoded by this
    tape: ArrowPlan<'p>,
    tally: Tally,
}

impl NormalisePlan<'_> {
    /// [`Self::to_arrow`], its rows streamed.
    pub fn to_arrow_stream(&self, fields: &Fields) -> Option<StreamPlan<'_>> {
        self.compile_stream(fields, false)
    }

    /// [`Self::to_arrow_strict`], its rows streamed.
    pub fn to_arrow_stream_strict(&self, fields: &Fields) -> Option<StreamPlan<'_>> {
        self.compile_stream(fields, true)
    }

    fn compile_stream(&self, fields: &Fields, strict: bool) -> Option<StreamPlan<'_>> {
        // (which checks that the plan and the fields can be decoded at all)
        let tape = if strict {
            self.to_arrow_strict(fields)?
        } else {
            self.to_arrow(fields)?
        };
        let root_type = DataType::Struct(fields.clone());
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
            .and_then(|name| root.slots.get(name).copied().map(|s| s as usize))
            // (a pruned field has a slot too, after the fields')
            .filter(|&slot| slot < root.fields.len());
        Some(StreamPlan {
            root,
            root_type,
            cfg: self.cfg,
            strict,
            wrap_slot,
            tape,
            tally: Tally::default(),
        })
    }
}

/// Appending as the lexer meets the values, where [`Column`] is appended to from the tape.
impl Column {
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
    fn list_items_mut(&mut self) -> &mut Column {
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
    fn map_values_mut(&mut self) -> &mut Column {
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

struct StreamDecoder<'a, 'r> {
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
}

impl<'a, 'r> StreamDecoder<'a, 'r> {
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

    /// One row, appended to `col` if it is streamed whole; else `col` is left with what the
    /// row had appended.
    fn row(&mut self, plan: &StreamPlan<'_>, row: &'r str, col: &mut Column) -> Result<(), Abort> {
        self.reset_row(row);
        self.ws();
        if self.cfg.wrap_root.is_some() {
            return self.parse_root_wrapped(&plan.root, plan.wrap_slot, col);
        }
        match self.peek() {
            Some(b'{') => self.parse_record(&plan.root, col, 0)?,
            // A row that is not an object is rare, and the tape's to decode
            Some(_) => return Err(Abort::Fallback),
            None => return Err(Abort::SyntaxError),
        }
        self.end()
    }

    /// Nothing but whitespace after the row's value.
    fn end(&mut self) -> Result<(), Abort> {
        self.ws();
        if self.i == self.b.len() {
            Ok(())
        } else {
            Err(Abort::SyntaxError)
        }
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

    /// Scan and validate a JSON number, reading a short integer's value as its digits go by.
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
                acc = i64::from(d - b'0');
                let from = self.i;
                while let Some(d @ b'0'..=b'9') = self.peek() {
                    self.i += 1;
                    if self.i - from < 18 {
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

    fn parse_null_record(
        &mut self,
        record: &StreamRecord<'_>,
        col: &mut Column,
    ) -> Result<(), Abort> {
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
        col: &mut Column,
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
                self.end()?;
            }
            None => {
                // `wrap_root` names a field not in the output record (either unknown or pruned).
                if self.strict {
                    return Err(Abort::Misfit);
                }
                if root
                    .pruning
                    .iter()
                    .any(|(n, _)| self.cfg.wrap_root.as_deref().is_some_and(|w| w == *n))
                {
                    return Err(Abort::Fallback);
                }
                // Validate the row text even though the wrapped field is dropped.
                self.ws();
                self.skip_value(0)?;
                self.end()?;
            }
        }
        // Check any other non-nullable Record / Never fields (always absent in wrapped root).
        if root.required_record_mask != 0 || !root.required_record_hi.is_empty() {
            let wrap_bit = wrap_slot.filter(|&s| s < 64).map_or(0u64, |s| 1u64 << s);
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
        child: &mut Column,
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
        col: &mut Column,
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
        col: &mut Column,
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
        col: &mut Column,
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
        col: &mut Column,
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
        col: &mut Column,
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
        col: &mut Column,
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
        children: &mut [Column],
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
        col: &mut Column,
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
        let missing_lo =
            record.required_record_mask & !if wide { seen_words[0] } else { seen_mask };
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
        col: &mut Column,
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
        col: &mut Column,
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
                    if self.map_keys[first..].contains(&key) {
                        return Err(Abort::Fallback);
                    }
                    self.map_keys.push(key.clone());
                } else {
                    if self.map_seen_sets.len() <= map_depth {
                        self.map_seen_sets
                            .resize_with(map_depth + 1, FxHashSet::default);
                    }
                    let set = &mut self.map_seen_sets[map_depth];
                    // Clearing takes time by capacity, so one huge map's is not kept for
                    // the small ones after it
                    if set.capacity() > 64 * set.len().max(16) {
                        *set = FxHashSet::default();
                    } else {
                        set.clear();
                    }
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

impl StreamPlan<'_> {
    /// `rows` normalised and decoded into one struct array, with the values pruned from them:
    /// what [`ArrowPlan::normalise`] gives for them, or `None` where it does.
    pub fn normalise(
        &self,
        rows: &[Option<&str>],
        first_row: usize,
    ) -> Option<(StructArray, Vec<PrunedValue>)> {
        let mut batch = StreamStats::default();
        let decoded = self.normalise_batch(rows, first_row, &mut batch);
        self.tally.give(&mut batch);
        decoded
    }

    /// How the rows given to [`Self::normalise`] so far were decoded.
    pub fn stats(&self) -> StreamStats {
        self.tally.load()
    }

    fn normalise_batch(
        &self,
        rows: &[Option<&str>],
        first_row: usize,
        batch: &mut StreamStats,
    ) -> Option<(StructArray, Vec<PrunedValue>)> {
        let mut col = Column::new(&self.root_type).ok()?;
        let mut stream = StreamDecoder::new(self.cfg, self.strict);
        let mut tape = Decoder::new(&self.tape);
        // The plan's counts, with this batch's
        let mut seen = self.tally.load();
        let (mut streamed, mut taped) = (false, false);
        for (i, row) in rows.iter().enumerate() {
            let Some(row) = row else {
                col.append_null();
                continue;
            };
            let bytes = row.len() as u64;
            let mut counts = StreamStats::default();
            if seen.pays() {
                let (at, strings) = (col.len(), stream.strings);
                if stream.row(self, row, &mut col).is_ok() {
                    counts.streamed = bytes;
                    streamed = true;
                    batch.add(counts);
                    seen.add(counts);
                    continue;
                }
                let undone = col.truncate(at);
                stream.strings = strings;
                counts.wasted = stream.i as u64 + undone;
                counts.aborts = 1;
            }
            counts.taped = bytes;
            batch.add(counts);
            if counts.aborts > 0 {
                self.tally.give(batch);
                seen = self.tally.load();
            } else {
                seen.add(counts);
            }
            taped = true;
            tape.decode_row(&self.tape, &mut col, row, first_row + i)?;
        }
        // (once a batch: a count for each row is contended)
        for (_, route) in [(streamed, Route::Streamed), (taped, Route::Taped)]
            .into_iter()
            .filter(|(taken, _)| *taken)
        {
            routes::count(route);
        }
        let array = finish_rows(col, stream.strings + tape.strings)?;
        Some((array, tape.into_pruned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::normalise::prune_schema;
    use arrow::array::{Array, ArrayData};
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
                        0 => {
                            out.push_str(&format!("\"\\u{:04x}{}\"", key.as_bytes()[0], &key[1..]))
                        }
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
            let stock_l = plan
                .to_arrow(&fields)
                .and_then(|p| p.normalise(&borrowed, 7));
            let stream_l = plan
                .to_arrow_stream(&fields)
                .map(|p| (p.normalise(&borrowed, 7), p.stats()));
            match (stock_l, stream_l) {
                (Some(s), Some((Some(m), st))) => {
                    assert_same_buffers(&m.0.to_data(), &s.0.to_data());
                    assert_eq!(m, s, "loose mismatch case={case} rows={rows:?} schema={}", inferred.schema);
                    loose_ok += 1;
                    if st.aborts == 0 {
                        fast_loose += 1;
                    }
                }
                (None, Some((None, _))) | (None, None) => {}
                (a, b) => panic!("loose option mismatch case={case}: stock={a:?} stream={b:?}\nrows={rows:?}\nschema={}", inferred.schema),
            }

            // Strict parity
            let stock_s = plan
                .to_arrow_strict(&fields)
                .and_then(|p| p.normalise(&borrowed, 7));
            let stream_s = plan
                .to_arrow_stream_strict(&fields)
                .map(|p| (p.normalise(&borrowed, 7), p.stats()));
            match (stock_s, stream_s) {
                (Some(s), Some((Some(m), st))) => {
                    assert_same_buffers(&m.0.to_data(), &s.0.to_data());
                    assert_eq!(m, s, "strict mismatch case={case} rows={rows:?} schema={}", inferred.schema);
                    strict_ok += 1;
                    if st.aborts == 0 {
                        fast_strict += 1;
                    }
                }
                (None, Some((None, _))) | (None, None) => strict_none += 1,
                (a, b) => panic!("strict option mismatch case={case}: stock={a:?} stream={b:?}\nrows={rows:?}\nschema={}", inferred.schema),
            }
        }
        eprintln!(
            "stream fuzz: loose_ok={loose_ok} (fast={fast_loose}), strict_ok={strict_ok} (fast={fast_strict}), strict_none={strict_none}"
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
        let stream_l = plan
            .to_arrow_stream(&fields)
            .and_then(|p| p.normalise(rows, 0));
        assert_eq!(stream_l, stock_l, "loose mismatch for {rows:?}");

        let stock_s = plan
            .to_arrow_strict(&fields)
            .and_then(|p| p.normalise(rows, 0));
        let stream_s = plan
            .to_arrow_stream_strict(&fields)
            .and_then(|p| p.normalise(rows, 0));
        assert_eq!(stream_s, stock_s, "strict mismatch for {rows:?}");
    }

    /// The same arrays buffer for buffer: equality alone holds where a validity buffer with
    /// no nulls stands for none, or strings no offset reaches are left behind.
    fn assert_same_buffers(a: &ArrayData, b: &ArrayData) {
        assert_eq!(a.data_type(), b.data_type());
        assert_eq!((a.len(), a.offset()), (b.len(), b.offset()));
        assert_eq!(a.nulls(), b.nulls(), "{}", a.data_type());
        assert_eq!(a.buffers(), b.buffers(), "{}", a.data_type());
        for (a, b) in a.child_data().iter().zip(b.child_data()) {
            assert_same_buffers(a, b);
        }
    }

    /// A schema with a column of every kind, and clean rows of it.
    fn every_column() -> (Value, Vec<String>) {
        let item = json!({"type": "record", "name": "item", "fields": [
            {"name": "s", "type": ["null", "string"]},
            {"name": "i", "type": ["null", "long"]},
            {"name": "f", "type": ["null", "double"]},
            {"name": "b", "type": ["null", "boolean"]},
            {"name": "n", "type": ["null"]},
            {"name": "error", "type": ["null", "string"]},
            {"name": "deep", "type": ["null", {"type": "map", "values": {"type": "array", "items": "string"}}]}
        ]});
        let schema = json!({"type": "record", "name": "document", "fields": [
            {"name": "m", "type": ["null", {"type": "map", "values": {"type": "array", "items": item}}]},
            {"name": "last", "type": ["null", "string"]}
        ]});
        let rows = (0..40)
            .map(|k| {
                let items: Vec<String> = (0..k % 5)
                    .map(|j| match (k + j) % 4 {
                        0 => format!(
                            r#"{{"s":"r{k}\u00e9","i":{j},"deep":{{"x":["a","b{k}"],"y":[]}}}}"#
                        ),
                        1 => format!(r#"{{"f":{j}.5,"b":true}}"#),
                        2 => r#"{"b":false,"n":null,"error":null}"#.to_string(),
                        _ => format!(r#"{{"s":null,"i":null,"deep":{{"z{j}":["c"]}}}}"#),
                    })
                    .collect();
                format!(
                    r#"{{"m":{{"P{k}":[{0}],"Q":[{0}]}},"last":"end{k}"}}"#,
                    items.join(",")
                )
            })
            .collect();
        (schema, rows)
    }

    #[test]
    fn test_a_row_left_to_the_tape_leaves_the_rest_streamed() {
        let (schema, clean) = every_column();
        let prune: HashSet<String> = ["error".to_string()].into();
        let mut out_schema = schema.clone();
        prune_schema(&mut out_schema, &prune);
        // Each stops the streaming with something appended to every kind of column
        let written = r#""P":[{"s":"\u0041b","i":1,"f":2.5,"b":true,"n":null,"deep":{"k":["v"]}}]"#;
        let stops = [
            format!(r#"{{"m":{{{written},"P":[]}},"last":"dup"}}"#),
            format!(r#"{{"m":{{{written}}},"last":"x","last":"y"}}"#),
            format!(r#"{{"m":{{{written},"E":[{{"s":"gone","error":"boom"}}]}},"last":"pruned"}}"#),
            format!(r#"{{"m":{{{written}}},"last":"cut"#),
            format!(r#"{{"m":{{{written},"D":[{{"deep":{{"k":["v",5]}}}}]}}}}"#),
            format!(r#"{{"m":{{{written}}},"last":5}}"#),
        ];
        for map_encoding in [MapEncoding::KeyValueEntries, MapEncoding::Mapping] {
            for empty_as_null in [true, false] {
                let cfg = NormaliseConfig {
                    map_encoding,
                    empty_as_null,
                    ..Default::default()
                };
                let native = map_encoding == MapEncoding::Mapping;
                let fields = crate::parquet::avro_record_fields(&out_schema, native).unwrap();
                let plan = NormalisePlan::new(&schema, &cfg, &prune);
                for stop in &stops {
                    // First, last, between, and two together
                    for at in [vec![0], vec![40], vec![7], vec![12, 13, 30]] {
                        let mut rows: Vec<Option<&str>> =
                            clean.iter().map(|r| Some(r.as_str())).collect();
                        for &at in &at {
                            rows.insert(at, Some(stop));
                        }
                        rows.insert(3, None);
                        let stream = plan.to_arrow_stream(&fields).unwrap();
                        let (streamed, pruned) = stream.normalise(&rows, 2).unwrap();
                        let (taped, tape_pruned) =
                            plan.to_arrow(&fields).unwrap().normalise(&rows, 2).unwrap();
                        assert_eq!(pruned, tape_pruned);
                        assert_same_buffers(&streamed.to_data(), &taped.to_data());
                        let stats = stream.stats();
                        assert_eq!(stats.aborts, at.len() as u64, "{stop}");
                        assert_eq!(stats.taped, (at.len() * stop.len()) as u64);
                        let clean_bytes: usize = clean.iter().map(String::len).sum();
                        assert_eq!(stats.streamed, clean_bytes as u64);
                    }
                }
            }
        }
    }

    #[test]
    fn test_a_pruned_wrap_root_is_the_tapes() {
        let schema = json!({"type": "record", "name": "document", "fields": [
            {"name": "a", "type": ["null", "string"]},
            {"name": "err", "type": ["null", "string"]}
        ]});
        let prune: HashSet<String> = ["err".to_string()].into();
        for name in ["err", "a", "absent"] {
            let cfg = NormaliseConfig {
                wrap_root: Some(name.into()),
                ..Default::default()
            };
            let rows = [Some(r#""boom""#), None, Some("null"), Some("5"), Some("{")];
            for row in rows {
                assert_both_match(&schema, &cfg, &prune, &[row]);
            }
            assert_both_match(&schema, &cfg, &prune, &rows);
        }
    }

    #[test]
    fn test_the_cost_of_undoing_rows_is_counted() {
        // One batch of many short rows, every other one stopped: undoing each passes over
        // the nulls of all before it
        let schema = json!({"type": "record", "name": "document", "fields": [
            {"name": "b", "type": ["null", "boolean"]},
            {"name": "s", "type": ["null", "string"]},
            {"name": "z", "type": ["null", "string"]}
        ]});
        let cfg = NormaliseConfig::default();
        let fields = crate::parquet::avro_record_fields(&schema, true).unwrap();
        let plan = NormalisePlan::new(&schema, &cfg, &HashSet::new());
        let rows: Vec<Option<&str>> = (0..100_000)
            .map(|k| {
                Some(match k % 2 {
                    0 => r#"{"b":null,"s":null,"z":"long enough to be worth streaming"}"#,
                    _ => r#"{"b":true,"s":"x","z":5}"#,
                })
            })
            .collect();
        let stream = plan.to_arrow_stream(&fields).unwrap();
        let (streamed, _) = stream.normalise(&rows, 0).unwrap();
        let (taped, _) = plan.to_arrow(&fields).unwrap().normalise(&rows, 0).unwrap();
        assert_same_buffers(&streamed.to_data(), &taped.to_data());
        let stats = stream.stats();
        assert!(stats.aborts < 10_000, "{stats:?}");
        assert!(stats.wasted <= stats.streamed / 2 + stats.taped / 64 + 10_000);
    }

    #[test]
    fn test_rows_that_do_not_stream_go_to_the_tape() {
        let (schema, clean) = every_column();
        let cfg = NormaliseConfig::default();
        let fields = crate::parquet::avro_record_fields(&schema, true).unwrap();
        let cfg = NormaliseConfig {
            map_encoding: MapEncoding::Mapping,
            ..cfg
        };
        let plan = NormalisePlan::new(&schema, &cfg, &HashSet::new());
        // Every row stopped at its very end, in batches of one
        let late: Vec<String> = (0..2000)
            .map(|k| {
                let row = &clean[k % clean.len()];
                format!(r#"{},"last":"again"}}"#, &row[..row.len() - 1])
            })
            .collect();
        let stream = plan.to_arrow_stream(&fields).unwrap();
        for (k, row) in late.iter().enumerate() {
            stream.normalise(&[Some(row)], k).unwrap();
        }
        let stats = stream.stats();
        let longest = late.iter().map(String::len).max().unwrap() as u64;
        let bytes: usize = late.iter().map(String::len).sum();
        assert_eq!((stats.streamed, stats.taped), (0, bytes as u64));
        // (undoing a row of these columns costs under 1,000)
        let row = longest + 1000;
        assert!(stats.wasted <= (StreamStats::FREE_ABORTS + 1) * row + stats.taped / 64);
        // Rows that stream again are found, and most of them streamed
        for _ in 0..200 {
            let rows: Vec<Option<&str>> = clean.iter().map(|r| Some(r.as_str())).collect();
            stream.normalise(&rows, 0).unwrap();
        }
        let later = stream.stats();
        assert!(later.streamed > 9 * (later.taped - stats.taped));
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
        assert!(plan
            .to_arrow_stream_strict(&fields)
            .unwrap()
            .normalise(&misfit, 0)
            .is_none());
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
            let fields =
                crate::parquet::avro_record_fields(&schema, map_encoding == MapEncoding::Mapping)
                    .unwrap();
            let plan = NormalisePlan::new(&schema, &cfg, &HashSet::new());
            let stream = plan.to_arrow_stream_strict(&fields).unwrap();
            let (out, st) = (stream.normalise(&[Some(&clean)], 0), stream.stats());
            assert!(out.is_some());
            assert_eq!((st.aborts, st.taped), (0, 0));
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
        let stream = plan.to_arrow_stream_strict(&fields).unwrap();
        let (out, st) = (stream.normalise(&clean, 0), stream.stats());
        assert_eq!(
            out,
            plan.to_arrow_strict(&fields).unwrap().normalise(&clean, 0)
        );
        assert_eq!((st.aborts, st.taped), (0, 0));

        // Non-null pruning field falls back with exact PrunedValue
        let bad = [Some(r#"{"items":[{"id":"1","error":"boom"}]}"#)];
        let stream = plan.to_arrow_stream_strict(&fields).unwrap();
        let (out2, st2) = (stream.normalise(&bad, 5), stream.stats());
        assert_eq!(
            out2,
            plan.to_arrow_strict(&fields).unwrap().normalise(&bad, 5)
        );
        assert_eq!(st2.aborts, 1);
        assert_eq!(out2.unwrap().1.len(), 1);
    }

    #[test]
    fn test_stream_strict_refuses_union() {
        let union_schema = json!({
            "type": "record",
            "name": "document",
            "fields": [{"name": "u", "type": ["null", "string", "long"]}]
        });
        let cfg = NormaliseConfig::default();
        let fields = crate::parquet::avro_record_fields(&union_schema, false).unwrap();
        let plan = NormalisePlan::new(&union_schema, &cfg, &HashSet::new());
        assert!(plan.to_arrow_stream_strict(&fields).is_none());
    }
}
