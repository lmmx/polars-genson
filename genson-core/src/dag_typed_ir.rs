//! Representation R2 (`dag-typed-ir`): split typed-IR record DAG.
//!
//! Record schemas (`{"type": "object" | ["null", "object"], "properties": {...}, "required"?: [...]}`)
//! live in a dedicated first-class typed record arena (`REC_TAG | rec_idx`) with deferred
//! `required` sorting (`AllSorted`, `Mask64Sorted`, `SliceSorted`, `Explicit`, `Empty`, `None`)
//! and O(1) nullability twins sharing property/required storage.
//!
//! Exotic JSON terms (arrays, maps, `anyOf`, objects with `$schema`/`patternProperties`/custom
//! extra keywords, numbers) live in the compact generic arena (`ARENA_TAG`). Strings and common
//! scalar/empty schemas use zero-allocation immediate tagged IDs (`STR_TAG`, `IMM_TAG`).
//!
//! Zero `unsafe` code; preserves untouched `record_avro.rs` via surviving-root materialization.

use rustc_hash::FxHashMap;
use serde_json::{Map, Number, Value};
use std::cmp::Ordering;
use std::hash::Hasher;

/// A value in a `Dag`.
pub(crate) type Id = u32;
/// A string in a `Dag`: an object's key or a string value.
pub(crate) type Sym = u32;

const NULL: u32 = 0;
const FALSE: u32 = 1;
const TRUE: u32 = 2;
const NUMBER: u32 = 3;
const STRING: u32 = 4;
const ARRAY: u32 = 5;
const OBJECT: u32 = 6;

/// Sentinel for unset `Id` / `Sym` / bucket slots.
pub(crate) const UNSET: u32 = u32::MAX;

/// Top-2-bit tag masks across the 4 ID spaces:
/// - `0x0000_0000` (`ARENA_TAG`): generic/exotic flat arena term
/// - `0x4000_0000` (`STR_TAG`): immediate string (`STR_TAG | sym`)
/// - `0x8000_0000` (`IMM_TAG`): immediate constants & standard typed/nullable scalars
/// - `0xC000_0000` (`REC_TAG`): first-class typed `RecordTerm` (`REC_TAG | rec_idx`)
const TAG_MASK: u32 = 0xC000_0000;
const PAYLOAD_MASK: u32 = 0x3FFF_FFFF;
const ARENA_TAG: u32 = 0x0000_0000;
const STR_TAG: u32 = 0x4000_0000;
const IMM_TAG: u32 = 0x8000_0000;
const REC_TAG: u32 = 0xC000_0000;

/// Maximum payload fitting in 30 bits while keeping `UNSET = u32::MAX` disjoint from `REC_TAG`.
const MAX_PAYLOAD: usize = 0x3FFF_FFFE;

/// Fixed immediate IDs (`IMM_TAG | code`), `null` being code 0.
const ID_NULL: Id = IMM_TAG;
const ID_FALSE: Id = IMM_TAG | 1;
const ID_TRUE: Id = IMM_TAG | 2;
const ID_EMPTY_OBJ: Id = IMM_TAG | 3;
const ID_EMPTY_ARR: Id = IMM_TAG | 4;

/// `TYPED_BASE + i` for `i in 0..7` = `{"type": kw::NULL + i}`.
const TYPED_BASE: Id = IMM_TAG | 16;
/// `NULLABLE_ARR_BASE + i` for `i in 0..6` = `["null", kw::OBJECT + i]`.
const NULLABLE_ARR_BASE: Id = IMM_TAG | 32;
/// `NULLABLE_TYPED_BASE + i` for `i in 0..6` = `{"type": ["null", kw::OBJECT + i]}`.
const NULLABLE_TYPED_BASE: Id = IMM_TAG | 48;

/// Static slices backing immediate `Term::Object` and `Term::Array` views (zero heap alloc).
static STATIC_TYPED_OBJS: [[u32; 2]; 7] = [
    [kw::TYPE, STR_TAG | kw::NULL],
    [kw::TYPE, STR_TAG | kw::OBJECT],
    [kw::TYPE, STR_TAG | kw::ARRAY],
    [kw::TYPE, STR_TAG | kw::STRING],
    [kw::TYPE, STR_TAG | kw::NUMBER],
    [kw::TYPE, STR_TAG | kw::INTEGER],
    [kw::TYPE, STR_TAG | kw::BOOLEAN],
];

static STATIC_NULLABLE_ARRS: [[Id; 2]; 6] = [
    [STR_TAG | kw::NULL, STR_TAG | kw::OBJECT],
    [STR_TAG | kw::NULL, STR_TAG | kw::ARRAY],
    [STR_TAG | kw::NULL, STR_TAG | kw::STRING],
    [STR_TAG | kw::NULL, STR_TAG | kw::NUMBER],
    [STR_TAG | kw::NULL, STR_TAG | kw::INTEGER],
    [STR_TAG | kw::NULL, STR_TAG | kw::BOOLEAN],
];

static STATIC_NULLABLE_TYPED_OBJS: [[u32; 2]; 6] = [
    [kw::TYPE, NULLABLE_ARR_BASE],
    [kw::TYPE, NULLABLE_ARR_BASE + 1],
    [kw::TYPE, NULLABLE_ARR_BASE + 2],
    [kw::TYPE, NULLABLE_ARR_BASE + 3],
    [kw::TYPE, NULLABLE_ARR_BASE + 4],
    [kw::TYPE, NULLABLE_ARR_BASE + 5],
];

/// `RecordTerm::req_kind` discriminants.
pub(crate) const REQ_NONE: u8 = 0;
pub(crate) const REQ_EMPTY: u8 = 1;
pub(crate) const REQ_ALL_SORTED: u8 = 2;
pub(crate) const REQ_MASK64_SORTED: u8 = 3;
pub(crate) const REQ_SLICE_SORTED: u8 = 4;
pub(crate) const REQ_EXPLICIT: u8 = 5;

/// `RecordTerm::flags` bits.
const REC_F_NULLABLE: u16 = 1 << 0;
const REC_F_CONTAINS_ANYOF: u16 = 1 << 1;
const REC_F_NEEDS_REORDER: u16 = 1 << 2;

/// First-class typed record node (24 bytes).
///
/// Key ordering (`key_order`):
/// - `0`: `[type, properties, required?]`
/// - `1`: `[properties, required?, type]`
/// - `2`: `[properties, type, required?]`
#[derive(Clone, Copy)]
pub(crate) struct RecordTerm {
    pub(crate) props_start: u32,
    pub(crate) props_len: u32,
    pub(crate) req_a: u32,
    pub(crate) req_b: u32,
    pub(crate) req_kind: u8,
    pub(crate) key_order: u8,
    pub(crate) flags: u16,
}

impl RecordTerm {
    #[inline(always)]
    pub(crate) fn is_nullable(self) -> bool {
        (self.flags & REC_F_NULLABLE) != 0
    }

    #[inline(always)]
    pub(crate) fn has_required(self) -> bool {
        self.req_kind != REQ_NONE
    }

    #[inline(always)]
    pub(crate) fn req_len(self) -> usize {
        match self.req_kind {
            REQ_NONE | REQ_EMPTY => 0,
            REQ_ALL_SORTED => self.props_len as usize,
            REQ_MASK64_SORTED => (self.req_a.count_ones() + self.req_b.count_ones()) as usize,
            REQ_SLICE_SORTED | REQ_EXPLICIT => self.req_b as usize,
            _ => 0,
        }
    }
}

#[inline]
pub(crate) fn arena_id(index: usize) -> u32 {
    assert!(index <= MAX_PAYLOAD, "schema arena exhausted");
    index as u32
}

#[inline]
fn span_end(start: usize, len: usize) -> u32 {
    start
        .checked_add(len)
        .and_then(|n| n.try_into().ok())
        .expect("schema span overflow")
}

/// `TermMeta::flags` bit masks.
pub(crate) const F_CONTAINS_ANYOF: u16 = 1 << 0;
pub(crate) const F_IS_EMPTY_OBJ: u16 = 1 << 1;
pub(crate) const F_IS_NULL_SCHEMA: u16 = 1 << 2;
pub(crate) const F_IS_RECORD: u16 = 1 << 3;
pub(crate) const F_IS_MAP: u16 = 1 << 4;
pub(crate) const F_IS_EMPTY_RECORD: u16 = 1 << 5;
pub(crate) const F_IS_SCALAR: u16 = 1 << 6;
pub(crate) const F_IS_ARRAY: u16 = 1 << 7;
pub(crate) const F_IS_NULLABLE_WRAPPER: u16 = 1 << 8;
pub(crate) const F_ARR_NEEDS_REORDER: u16 = 1 << 9;
pub(crate) const F_NEEDS_REORDER: u16 = 1 << 10;
pub(crate) const F_PLAIN_SCALAR_OBJ: u16 = 1 << 11;

/// Compact immutable metadata per arena term (32 bytes).
#[derive(Clone, Copy)]
pub(crate) struct TermMeta {
    pub(crate) tag: u8,
    pub(crate) _pad: u8,
    pub(crate) flags: u16,
    pub(crate) base_type_sym: Sym,
    pub(crate) type_id: Id,
    pub(crate) props_id: Id,
    pub(crate) req_id: Id,
    pub(crate) items_id: Id,
    pub(crate) add_props_id: Id,
    pub(crate) any_of_id: Id,
    pub(crate) nullable_inner: Id,
}

impl TermMeta {
    #[inline(always)]
    pub(crate) fn contains_anyof(self) -> bool {
        (self.flags & F_CONTAINS_ANYOF) != 0
    }
    #[inline(always)]
    pub(crate) fn is_null_schema(self) -> bool {
        (self.flags & F_IS_NULL_SCHEMA) != 0
    }
    #[inline(always)]
    pub(crate) fn is_record(self) -> bool {
        (self.flags & F_IS_RECORD) != 0
    }
    #[inline(always)]
    pub(crate) fn is_map(self) -> bool {
        (self.flags & F_IS_MAP) != 0
    }
    #[inline(always)]
    pub(crate) fn is_empty_record(self) -> bool {
        (self.flags & F_IS_EMPTY_RECORD) != 0
    }
    #[inline(always)]
    pub(crate) fn is_scalar_direct(self) -> bool {
        (self.flags & F_IS_SCALAR) != 0
    }
    #[inline(always)]
    pub(crate) fn is_array_direct(self) -> bool {
        (self.flags & F_IS_ARRAY) != 0
    }
    #[inline(always)]
    pub(crate) fn is_nullable_wrapper(self) -> bool {
        (self.flags & F_IS_NULLABLE_WRAPPER) != 0
    }
    #[inline(always)]
    pub(crate) fn needs_reorder(self) -> bool {
        (self.flags & F_NEEDS_REORDER) != 0
    }
    #[inline(always)]
    pub(crate) fn is_plain_scalar_obj(self) -> bool {
        (self.flags & F_PLAIN_SCALAR_OBJ) != 0
    }
}

const fn imm_meta_base(tag: u8, flags: u16) -> TermMeta {
    TermMeta {
        tag,
        _pad: 0,
        flags,
        base_type_sym: UNSET,
        type_id: UNSET,
        props_id: UNSET,
        req_id: UNSET,
        items_id: UNSET,
        add_props_id: UNSET,
        any_of_id: UNSET,
        nullable_inner: UNSET,
    }
}

const META_NULL: TermMeta = imm_meta_base(NULL as u8, 0);
const META_FALSE: TermMeta = imm_meta_base(FALSE as u8, 0);
const META_TRUE: TermMeta = imm_meta_base(TRUE as u8, 0);
const META_EMPTY_OBJ: TermMeta = imm_meta_base(OBJECT as u8, F_IS_EMPTY_OBJ);
const META_EMPTY_ARR: TermMeta = imm_meta_base(ARRAY as u8, 0);
const META_STR: TermMeta = imm_meta_base(STRING as u8, 0);

const fn typed_meta(idx: u32) -> TermMeta {
    let sym = kw::NULL + idx;
    let flags = match sym {
        kw::NULL => F_IS_NULL_SCHEMA | F_PLAIN_SCALAR_OBJ,
        kw::OBJECT => F_IS_EMPTY_RECORD,
        kw::ARRAY => F_IS_ARRAY | F_PLAIN_SCALAR_OBJ,
        kw::STRING | kw::NUMBER | kw::INTEGER | kw::BOOLEAN => F_IS_SCALAR | F_PLAIN_SCALAR_OBJ,
        _ => 0,
    };
    TermMeta {
        tag: OBJECT as u8,
        _pad: 0,
        flags,
        base_type_sym: sym,
        type_id: STR_TAG | sym,
        props_id: UNSET,
        req_id: UNSET,
        items_id: UNSET,
        add_props_id: UNSET,
        any_of_id: UNSET,
        nullable_inner: UNSET,
    }
}

static STATIC_TYPED_META: [TermMeta; 7] = [
    typed_meta(0),
    typed_meta(1),
    typed_meta(2),
    typed_meta(3),
    typed_meta(4),
    typed_meta(5),
    typed_meta(6),
];

const fn nullable_arr_meta(idx: u32) -> TermMeta {
    let sym = kw::OBJECT + idx;
    TermMeta {
        tag: ARRAY as u8,
        _pad: 0,
        flags: F_IS_NULLABLE_WRAPPER,
        base_type_sym: UNSET,
        type_id: UNSET,
        props_id: UNSET,
        req_id: UNSET,
        items_id: UNSET,
        add_props_id: UNSET,
        any_of_id: UNSET,
        nullable_inner: STR_TAG | sym,
    }
}

static STATIC_NULLABLE_ARR_META: [TermMeta; 6] = [
    nullable_arr_meta(0),
    nullable_arr_meta(1),
    nullable_arr_meta(2),
    nullable_arr_meta(3),
    nullable_arr_meta(4),
    nullable_arr_meta(5),
];

const fn nullable_typed_meta(idx: u32) -> TermMeta {
    let sym = kw::OBJECT + idx;
    let flags = match sym {
        kw::OBJECT => F_IS_EMPTY_RECORD,
        kw::ARRAY => F_IS_ARRAY | F_PLAIN_SCALAR_OBJ,
        kw::STRING | kw::NUMBER | kw::INTEGER | kw::BOOLEAN => F_IS_SCALAR | F_PLAIN_SCALAR_OBJ,
        _ => 0,
    };
    TermMeta {
        tag: OBJECT as u8,
        _pad: 0,
        flags,
        base_type_sym: sym,
        type_id: NULLABLE_ARR_BASE + idx,
        props_id: UNSET,
        req_id: UNSET,
        items_id: UNSET,
        add_props_id: UNSET,
        any_of_id: UNSET,
        nullable_inner: STR_TAG | sym,
    }
}

static STATIC_NULLABLE_TYPED_META: [TermMeta; 6] = [
    nullable_typed_meta(0),
    nullable_typed_meta(1),
    nullable_typed_meta(2),
    nullable_typed_meta(3),
    nullable_typed_meta(4),
    nullable_typed_meta(5),
];

/// A value as read from a `Dag` (for generic arena & immediate terms).
#[derive(Clone, Copy)]
pub(crate) enum Term<'a> {
    Null,
    Bool(bool),
    Number(&'a Number),
    String(Sym),
    Array(&'a [Id]),
    Object(Obj<'a>),
}

/// An object's entries, in order.
#[derive(Clone, Copy)]
pub(crate) struct Obj<'a>(&'a [u32]);

impl<'a> Obj<'a> {
    #[inline(always)]
    pub(crate) fn len(self) -> usize {
        self.0.len() / 2
    }

    #[inline(always)]
    pub(crate) fn is_empty(self) -> bool {
        self.0.is_empty()
    }

    #[inline(always)]
    pub(crate) fn iter(self) -> impl Iterator<Item = (Sym, Id)> + 'a {
        self.0
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| (pair[0], pair[1]))
    }

    #[inline(always)]
    pub(crate) fn keys(self) -> impl Iterator<Item = Sym> + 'a {
        self.0.as_chunks::<2>().0.iter().map(|pair| pair[0])
    }

    #[inline(always)]
    pub(crate) fn values(self) -> impl Iterator<Item = Id> + 'a {
        self.0.as_chunks::<2>().0.iter().map(|pair| pair[1])
    }

    #[inline(always)]
    pub(crate) fn first(self) -> Option<(Sym, Id)> {
        self.iter().next()
    }

    pub(crate) fn to_vec(self) -> Vec<(Sym, Id)> {
        self.iter().collect()
    }
}

/// Zero-copy view over a record's properties (either first-class `RecordTerm` or generic `Obj`).
#[derive(Clone, Copy)]
pub(crate) enum PropsView<'a> {
    Rec(&'a [(Sym, Id)]),
    Obj(Obj<'a>),
}

impl<'a> PropsView<'a> {
    #[allow(dead_code)]
    #[inline(always)]
    pub(crate) fn len(self) -> usize {
        match self {
            PropsView::Rec(s) => s.len(),
            PropsView::Obj(o) => o.len(),
        }
    }

    #[inline(always)]
    pub(crate) fn for_each(self, mut f: impl FnMut(Sym, Id)) {
        match self {
            PropsView::Rec(s) => {
                for &(k, v) in s {
                    f(k, v);
                }
            }
            PropsView::Obj(o) => {
                for (k, v) in o.iter() {
                    f(k, v);
                }
            }
        }
    }

    #[inline(always)]
    pub(crate) fn for_each_indexed(self, mut f: impl FnMut(usize, Sym, Id)) {
        match self {
            PropsView::Rec(s) => {
                for (i, &(k, v)) in s.iter().enumerate() {
                    f(i, k, v);
                }
            }
            PropsView::Obj(o) => {
                for (i, (k, v)) in o.iter().enumerate() {
                    f(i, k, v);
                }
            }
        }
    }

    #[allow(dead_code)]
    pub(crate) fn to_vec(self) -> Vec<(Sym, Id)> {
        match self {
            PropsView::Rec(s) => s.to_vec(),
            PropsView::Obj(o) => o.to_vec(),
        }
    }
}

/// The keywords and type names schemas are read by, assigned fixed IDs `0..18` without heap work.
pub(crate) mod kw {
    use super::Sym;
    pub(crate) const TYPE: Sym = 0;
    pub(crate) const PROPERTIES: Sym = 1;
    pub(crate) const REQUIRED: Sym = 2;
    pub(crate) const ITEMS: Sym = 3;
    pub(crate) const ANY_OF: Sym = 4;
    pub(crate) const ADDITIONAL_PROPERTIES: Sym = 5;
    pub(crate) const PATTERN_PROPERTIES: Sym = 6;
    pub(crate) const SCHEMA: Sym = 7;
    pub(crate) const NAMESPACE: Sym = 8;
    pub(crate) const NAME: Sym = 9;
    pub(crate) const NULL: Sym = 10;
    pub(crate) const OBJECT: Sym = 11;
    pub(crate) const ARRAY: Sym = 12;
    pub(crate) const STRING: Sym = 13;
    pub(crate) const NUMBER: Sym = 14;
    pub(crate) const INTEGER: Sym = 15;
    pub(crate) const BOOLEAN: Sym = 16;
    pub(crate) const EMPTY: Sym = 17;
    pub(crate) const COUNT: usize = 18;
    pub(crate) const WORDS: [&str; 18] = [
        "type",
        "properties",
        "required",
        "items",
        "anyOf",
        "additionalProperties",
        "patternProperties",
        "$schema",
        "namespace",
        "name",
        "null",
        "object",
        "array",
        "string",
        "number",
        "integer",
        "boolean",
        "",
    ];
}

#[inline(always)]
fn kw_lookup(s: &str) -> Option<Sym> {
    let b = s.as_bytes();
    match b.len() {
        0 => Some(kw::EMPTY),
        4 => match b {
            b"type" => Some(kw::TYPE),
            b"null" => Some(kw::NULL),
            b"name" => Some(kw::NAME),
            _ => None,
        },
        5 => match b {
            b"items" => Some(kw::ITEMS),
            b"anyOf" => Some(kw::ANY_OF),
            b"array" => Some(kw::ARRAY),
            _ => None,
        },
        6 => match b {
            b"object" => Some(kw::OBJECT),
            b"string" => Some(kw::STRING),
            b"number" => Some(kw::NUMBER),
            _ => None,
        },
        7 => match b {
            b"integer" => Some(kw::INTEGER),
            b"boolean" => Some(kw::BOOLEAN),
            b"$schema" => Some(kw::SCHEMA),
            _ => None,
        },
        8 => {
            if b == b"required" {
                Some(kw::REQUIRED)
            } else {
                None
            }
        }
        9 => {
            if b == b"namespace" {
                Some(kw::NAMESPACE)
            } else {
                None
            }
        }
        10 => {
            if b == b"properties" {
                Some(kw::PROPERTIES)
            } else {
                None
            }
        }
        17 => {
            if b == b"patternProperties" {
                Some(kw::PATTERN_PROPERTIES)
            } else {
                None
            }
        }
        20 => {
            if b == b"additionalProperties" {
                Some(kw::ADDITIONAL_PROPERTIES)
            } else {
                None
            }
        }
        _ => None,
    }
}

/// First 8 bytes of `s`, zero-padded on the right, as big-endian `u64` (PO-3.2).
#[inline(always)]
pub(crate) const fn bytes_prefix_u64(b: &[u8]) -> u64 {
    let mut buf = [0u8; 8];
    let n = if b.len() < 8 { b.len() } else { 8 };
    let mut i = 0;
    while i < n {
        buf[i] = b[i];
        i += 1;
    }
    u64::from_be_bytes(buf)
}

static KW_PREFIXES: [u64; 18] = [
    bytes_prefix_u64(b"type"),
    bytes_prefix_u64(b"properties"),
    bytes_prefix_u64(b"required"),
    bytes_prefix_u64(b"items"),
    bytes_prefix_u64(b"anyOf"),
    bytes_prefix_u64(b"additionalProperties"),
    bytes_prefix_u64(b"patternProperties"),
    bytes_prefix_u64(b"$schema"),
    bytes_prefix_u64(b"namespace"),
    bytes_prefix_u64(b"name"),
    bytes_prefix_u64(b"null"),
    bytes_prefix_u64(b"object"),
    bytes_prefix_u64(b"array"),
    bytes_prefix_u64(b"string"),
    bytes_prefix_u64(b"number"),
    bytes_prefix_u64(b"integer"),
    bytes_prefix_u64(b"boolean"),
    bytes_prefix_u64(b""),
];

#[inline(always)]
const fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

#[inline(always)]
const fn non_zero_hash(h: u64) -> u64 {
    if h == 0 {
        1
    } else {
        h
    }
}

#[inline(always)]
const fn mix_kv(k: Sym, vh: u64) -> u64 {
    splitmix64(((k as u64).wrapping_mul(0x517c_c1b7_2722_0a95)) ^ vh)
}

#[inline(always)]
const fn canon_hash_str(sym: Sym) -> u64 {
    non_zero_hash(splitmix64(0x4000_0000_0000_0000u64 ^ (sym as u64)))
}

/// Commutative multiset hash for all-string arrays (so `RecordTerm` with deferred `required`
/// sort and generic arena `ARRAY` of strings always produce identical `canon_hash`, PO-2).
#[inline(always)]
const fn canon_hash_str_arr_finish(len: usize, sym_hash_sum: u64) -> u64 {
    non_zero_hash(splitmix64(
        (0x5100_0000_0000_0000u64 ^ (len as u64)) ^ sym_hash_sum,
    ))
}

#[inline(always)]
const fn canon_hash_str_arr2(a: Sym, b: Sym) -> u64 {
    canon_hash_str_arr_finish(2, canon_hash_str(a).wrapping_add(canon_hash_str(b)))
}

#[inline(always)]
const fn canon_hash_obj1(k: Sym, vh: u64) -> u64 {
    let sum = mix_kv(k, vh);
    non_zero_hash(splitmix64(0x6000_0000_0000_0001u64 ^ sum))
}

const HASH_NULL: u64 = non_zero_hash(splitmix64(0x1000_0000_0000_0000));
const HASH_FALSE: u64 = non_zero_hash(splitmix64(0x1000_0000_0000_0001));
const HASH_TRUE: u64 = non_zero_hash(splitmix64(0x1000_0000_0000_0002));
const HASH_EMPTY_OBJ: u64 = non_zero_hash(splitmix64(0x6000_0000_0000_0000));
const HASH_EMPTY_ARR: u64 = canon_hash_str_arr_finish(0, 0);

static STATIC_TYPED_HASH: [u64; 7] = [
    canon_hash_obj1(kw::TYPE, canon_hash_str(kw::NULL)),
    canon_hash_obj1(kw::TYPE, canon_hash_str(kw::OBJECT)),
    canon_hash_obj1(kw::TYPE, canon_hash_str(kw::ARRAY)),
    canon_hash_obj1(kw::TYPE, canon_hash_str(kw::STRING)),
    canon_hash_obj1(kw::TYPE, canon_hash_str(kw::NUMBER)),
    canon_hash_obj1(kw::TYPE, canon_hash_str(kw::INTEGER)),
    canon_hash_obj1(kw::TYPE, canon_hash_str(kw::BOOLEAN)),
];

static STATIC_NULLABLE_ARR_HASH: [u64; 6] = [
    canon_hash_str_arr2(kw::NULL, kw::OBJECT),
    canon_hash_str_arr2(kw::NULL, kw::ARRAY),
    canon_hash_str_arr2(kw::NULL, kw::STRING),
    canon_hash_str_arr2(kw::NULL, kw::NUMBER),
    canon_hash_str_arr2(kw::NULL, kw::INTEGER),
    canon_hash_str_arr2(kw::NULL, kw::BOOLEAN),
];

static STATIC_NULLABLE_TYPED_HASH: [u64; 6] = [
    canon_hash_obj1(kw::TYPE, STATIC_NULLABLE_ARR_HASH[0]),
    canon_hash_obj1(kw::TYPE, STATIC_NULLABLE_ARR_HASH[1]),
    canon_hash_obj1(kw::TYPE, STATIC_NULLABLE_ARR_HASH[2]),
    canon_hash_obj1(kw::TYPE, STATIC_NULLABLE_ARR_HASH[3]),
    canon_hash_obj1(kw::TYPE, STATIC_NULLABLE_ARR_HASH[4]),
    canon_hash_obj1(kw::TYPE, STATIC_NULLABLE_ARR_HASH[5]),
];

#[inline(always)]
fn bytes_prefix_u64_fast(b: &[u8]) -> u64 {
    match b.len() {
        0 => 0,
        1 => (b[0] as u64) << 56,
        2 => ((b[0] as u64) << 56) | ((b[1] as u64) << 48),
        3 => ((b[0] as u64) << 56) | ((b[1] as u64) << 48) | ((b[2] as u64) << 40),
        4 => (u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as u64) << 32,
        5 => ((u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as u64) << 32) | ((b[4] as u64) << 24),
        6 => {
            ((u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as u64) << 32)
                | ((u16::from_be_bytes([b[4], b[5]]) as u64) << 16)
        }
        7 => {
            ((u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as u64) << 32)
                | ((u16::from_be_bytes([b[4], b[5]]) as u64) << 16)
                | ((b[6] as u64) << 8)
        }
        _ => u64::from_be_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]),
    }
}

#[inline(always)]
fn hash_bytes32(bytes: &[u8]) -> u32 {
    let mut h = rustc_hash::FxHasher::default();
    h.write(bytes);
    let v = h.finish();
    (v ^ (v >> 32)) as u32
}

#[inline(always)]
fn hash_sym32(b: &[u8], prefix: u64) -> u32 {
    if b.len() <= 8 {
        let h = splitmix64(prefix.swap_bytes() ^ (b.len() as u64));
        (h ^ (h >> 32)) as u32
    } else {
        hash_bytes32(b)
    }
}

#[inline(always)]
fn hash_u32_slice32(slice: &[u32]) -> u32 {
    let mut h = rustc_hash::FxHasher::default();
    for &w in slice {
        h.write_u32(w);
    }
    let v = h.finish();
    (v ^ (v >> 32)) as u32
}

#[inline(always)]
fn hash_record32(
    key_order: u8,
    nullable: bool,
    req_kind: u8,
    props: &[(Sym, Id)],
    req_a: u32,
    req_b: u32,
    req_slice: &[Sym],
) -> u32 {
    let mut h = rustc_hash::FxHasher::default();
    h.write_u32(
        (key_order as u32)
            | ((nullable as u32) << 8)
            | ((req_kind as u32) << 16)
            | ((props.len() as u32) << 20),
    );
    for &(k, v) in props {
        h.write_u64(((k as u64) << 32) | (v as u64));
    }
    match req_kind {
        REQ_MASK64_SORTED => {
            h.write_u32(req_a);
            h.write_u32(req_b);
        }
        REQ_SLICE_SORTED | REQ_EXPLICIT => {
            h.write_usize(req_slice.len());
            for &s in req_slice {
                h.write_u32(s);
            }
        }
        _ => {}
    }
    let v = h.finish();
    (v ^ (v >> 32)) as u32
}

#[inline(always)]
fn type_str_rank(s: &str) -> usize {
    crate::schema::type_string_rank(s)
}

#[inline(always)]
fn is_scalar_sym(sym: Sym) -> bool {
    matches!(sym, kw::STRING | kw::NUMBER | kw::INTEGER | kw::BOOLEAN)
}

#[inline(always)]
fn is_std_type_sym(sym: Sym) -> bool {
    (kw::NULL..=kw::BOOLEAN).contains(&sym)
}

/// Split typed-IR DAG (`R2`: `dag-typed-ir`).
/// Starts with ZERO heap allocations (`Dag::new()` allocates 0 bytes).
pub(crate) struct Dag {
    // --- Generic / exotic arena (`ARENA_TAG`) ---
    term_pool: Vec<u32>,
    term_spans: Vec<(u32, u32)>,
    term_buckets: Vec<(u32, u32)>,
    meta: Vec<TermMeta>,
    canon_hashes: Vec<u64>,

    // --- First-class typed record arena (`REC_TAG`) ---
    recs: Vec<RecordTerm>,
    rec_props: Vec<(Sym, Id)>,
    rec_reqs: Vec<Sym>,
    rec_buckets: Vec<(u32, u32)>,
    rec_canon_hashes: Vec<u64>,
    /// Opposite-nullability twin `Id` per record (`UNSET` if not yet requested).
    rec_pair_id: Vec<Id>,

    // --- Dynamic symbol table (`sym >= kw::COUNT`) ---
    sym_buf: String,
    sym_spans: Vec<(u32, u32)>,
    sym_prefixes: Vec<u64>,
    sym_buckets: Vec<(u32, u32)>,
    sym_dot_bits: Vec<u64>,

    // --- Rare numeric literals ---
    numbers: Vec<Number>,
    number_canon: Vec<u32>,
    number_ids: FxHashMap<String, u32>,

    // --- Exact structural equivalence memo cache (`same_slow`) ---
    same_cache: FxHashMap<(Id, Id), bool>,

    // --- Stack-framed construction & comparison scratches ---
    pub(crate) entries: Vec<(Sym, Id)>,
    pub(crate) items: Vec<Id>,
    pub(crate) rec_req_scratch: Vec<Sym>,
    scratch: Vec<u32>,
    cmp_a: Vec<(Sym, Id)>,
    cmp_b: Vec<(Sym, Id)>,
    cmp_req_a: Vec<Sym>,
    cmp_req_b: Vec<Sym>,
}

impl Default for Dag {
    fn default() -> Self {
        Self::new()
    }
}

impl Dag {
    /// Zero-allocation constructor.
    pub(crate) fn new() -> Self {
        Dag {
            term_pool: Vec::new(),
            term_spans: Vec::new(),
            term_buckets: Vec::new(),
            meta: Vec::new(),
            canon_hashes: Vec::new(),
            recs: Vec::new(),
            rec_props: Vec::new(),
            rec_reqs: Vec::new(),
            rec_buckets: Vec::new(),
            rec_canon_hashes: Vec::new(),
            rec_pair_id: Vec::new(),
            sym_buf: String::new(),
            sym_spans: Vec::new(),
            sym_prefixes: Vec::new(),
            sym_buckets: Vec::new(),
            sym_dot_bits: Vec::new(),
            numbers: Vec::new(),
            number_canon: Vec::new(),
            number_ids: FxHashMap::default(),
            same_cache: FxHashMap::default(),
            entries: Vec::new(),
            items: Vec::new(),
            rec_req_scratch: Vec::new(),
            scratch: Vec::new(),
            cmp_a: Vec::new(),
            cmp_b: Vec::new(),
            cmp_req_a: Vec::new(),
            cmp_req_b: Vec::new(),
        }
    }

    #[inline(always)]
    pub(crate) fn num_syms(&self) -> usize {
        kw::COUNT + self.sym_spans.len()
    }

    #[inline(always)]
    pub(crate) fn sym_has_dot(&self, sym: Sym) -> bool {
        if self.sym_dot_bits.is_empty() || (sym as usize) < kw::COUNT {
            return false;
        }
        let idx = (sym as usize) - kw::COUNT;
        let word = idx >> 6;
        word < self.sym_dot_bits.len() && ((self.sym_dot_bits[word] >> (idx & 63)) & 1) != 0
    }

    #[inline(always)]
    pub(crate) fn empty_object(&self) -> Id {
        ID_EMPTY_OBJ
    }

    #[inline(always)]
    pub(crate) fn is_empty_object(&self, id: Id) -> bool {
        id == ID_EMPTY_OBJ
    }

    #[inline(always)]
    pub(crate) fn str_null(&self) -> Id {
        STR_TAG | kw::NULL
    }

    #[inline(always)]
    pub(crate) fn is_arena_id(id: Id) -> bool {
        (id & TAG_MASK) == ARENA_TAG
    }

    #[inline(always)]
    pub(crate) fn unwrap_nullable_arr_imm(id: Id) -> Id {
        let off = id.wrapping_sub(NULLABLE_ARR_BASE);
        if off < 6 {
            STR_TAG | (kw::OBJECT + off)
        } else {
            id
        }
    }

    #[inline(always)]
    pub(crate) fn is_rec_id(id: Id) -> bool {
        (id & TAG_MASK) == REC_TAG
    }

    #[inline(always)]
    pub(crate) fn is_object(&self, id: Id) -> bool {
        match id & TAG_MASK {
            REC_TAG => true,
            ARENA_TAG => self.meta[id as usize].tag == OBJECT as u8,
            IMM_TAG => {
                id == ID_EMPTY_OBJ
                    || (TYPED_BASE..TYPED_BASE + 7).contains(&id)
                    || (NULLABLE_TYPED_BASE..NULLABLE_TYPED_BASE + 6).contains(&id)
            }
            _ => false,
        }
    }

    #[inline(always)]
    pub(crate) fn rec_is_nullable(&self, id: Id) -> bool {
        debug_assert!(Self::is_rec_id(id));
        (self.recs[(id & PAYLOAD_MASK) as usize].flags & REC_F_NULLABLE) != 0
    }

    #[inline(always)]
    pub(crate) fn is_record_fast(&self, id: Id) -> bool {
        Self::is_rec_id(id) || (Self::is_arena_id(id) && self.meta[id as usize].is_record())
    }

    #[inline(always)]
    pub(crate) fn is_map_fast(&self, id: Id) -> bool {
        Self::is_arena_id(id) && self.meta[id as usize].is_map()
    }

    #[inline(always)]
    pub(crate) fn is_empty_record_fast(&self, id: Id) -> bool {
        id == (TYPED_BASE + 1)
            || id == NULLABLE_TYPED_BASE
            || (Self::is_arena_id(id) && self.meta[id as usize].is_empty_record())
    }

    #[inline(always)]
    pub(crate) fn is_null_schema_fast(&self, id: Id) -> bool {
        id == TYPED_BASE || (Self::is_arena_id(id) && self.meta[id as usize].is_null_schema())
    }

    #[inline(always)]
    pub(crate) fn is_scalar_direct_fast(&self, id: Id) -> bool {
        match id & TAG_MASK {
            IMM_TAG => {
                (TYPED_BASE + 3..TYPED_BASE + 7).contains(&id)
                    || (NULLABLE_TYPED_BASE + 2..NULLABLE_TYPED_BASE + 6).contains(&id)
            }
            ARENA_TAG => self.meta[id as usize].is_scalar_direct(),
            _ => false,
        }
    }

    #[inline(always)]
    pub(crate) fn is_array_direct_fast(&self, id: Id) -> bool {
        match id & TAG_MASK {
            IMM_TAG => id == (TYPED_BASE + 2) || id == (NULLABLE_TYPED_BASE + 1),
            ARENA_TAG => self.meta[id as usize].is_array_direct(),
            _ => false,
        }
    }

    #[inline(always)]
    pub(crate) fn contains_anyof_fast(&self, id: Id) -> bool {
        match id & TAG_MASK {
            REC_TAG => (self.recs[(id & PAYLOAD_MASK) as usize].flags & REC_F_CONTAINS_ANYOF) != 0,
            ARENA_TAG => self.meta[id as usize].contains_anyof(),
            _ => false,
        }
    }

    #[inline(always)]
    pub(crate) fn nullable_type_fast(&self, id: Id) -> Option<Id> {
        match id & TAG_MASK {
            REC_TAG => {
                if (self.recs[(id & PAYLOAD_MASK) as usize].flags & REC_F_NULLABLE) != 0 {
                    Some(STR_TAG | kw::OBJECT)
                } else {
                    None
                }
            }
            IMM_TAG => {
                if (NULLABLE_TYPED_BASE..NULLABLE_TYPED_BASE + 6).contains(&id) {
                    Some(STR_TAG | (kw::OBJECT + (id - NULLABLE_TYPED_BASE)))
                } else {
                    None
                }
            }
            ARENA_TAG => {
                let m = self.meta[id as usize];
                (m.tag == OBJECT as u8 && m.nullable_inner != UNSET).then_some(m.nullable_inner)
            }
            _ => None,
        }
    }

    #[inline(always)]
    pub(crate) fn base_type_fast(&self, id: Id) -> Option<Sym> {
        match id & TAG_MASK {
            REC_TAG => Some(kw::OBJECT),
            IMM_TAG => {
                if (TYPED_BASE..TYPED_BASE + 7).contains(&id) {
                    Some(kw::NULL + (id - TYPED_BASE))
                } else if (NULLABLE_TYPED_BASE..NULLABLE_TYPED_BASE + 6).contains(&id) {
                    Some(kw::OBJECT + (id - NULLABLE_TYPED_BASE))
                } else {
                    None
                }
            }
            ARENA_TAG => {
                let b = self.meta[id as usize].base_type_sym;
                (b != UNSET).then_some(b)
            }
            _ => None,
        }
    }

    /// O(1) `non_null` for immediate IDs (`STR_TAG` / `IMM_TAG`); returns `None` for arena & record IDs.
    #[inline(always)]
    pub(crate) fn try_non_null_imm(id: Id) -> Option<Id> {
        let tag = id & TAG_MASK;
        if tag == ARENA_TAG || tag == REC_TAG {
            return None;
        }
        if (NULLABLE_TYPED_BASE..NULLABLE_TYPED_BASE + 6).contains(&id) {
            return Some(TYPED_BASE + 1 + (id - NULLABLE_TYPED_BASE));
        }
        if (NULLABLE_ARR_BASE..NULLABLE_ARR_BASE + 6).contains(&id) {
            return Some(STR_TAG | (kw::OBJECT + (id - NULLABLE_ARR_BASE)));
        }
        Some(id)
    }

    /// O(1) `make_nullable` for immediate typed/nullable IDs; returns `None` otherwise.
    #[inline(always)]
    pub(crate) fn try_make_nullable_imm(id: Id) -> Option<Id> {
        if (TYPED_BASE..TYPED_BASE + 7).contains(&id) {
            let idx = id - TYPED_BASE;
            return Some(if idx == 0 {
                id
            } else {
                NULLABLE_TYPED_BASE + (idx - 1)
            });
        }
        if (NULLABLE_TYPED_BASE..NULLABLE_TYPED_BASE + 6).contains(&id) {
            return Some(id);
        }
        None
    }

    /// O(1) `non_null` for first-class `RecordTerm`s (zero property/required copying!).
    #[inline(always)]
    pub(crate) fn try_non_null_record(&mut self, id: Id) -> Option<Id> {
        if !Self::is_rec_id(id) {
            return None;
        }
        let idx = (id & PAYLOAD_MASK) as usize;
        let r = self.recs[idx];
        if !r.is_nullable() {
            return Some(id);
        }
        let cached = self.rec_pair_id[idx];
        if cached != UNSET {
            return Some(cached);
        }
        Some(self.rec_make_twin_slow(id, idx, r, false))
    }

    /// O(1) `make_nullable` for first-class `RecordTerm`s (zero property/required copying!).
    #[inline(always)]
    pub(crate) fn try_make_nullable_record(&mut self, id: Id) -> Option<Id> {
        if !Self::is_rec_id(id) {
            return None;
        }
        let idx = (id & PAYLOAD_MASK) as usize;
        let r = self.recs[idx];
        if r.is_nullable() {
            return Some(id);
        }
        let cached = self.rec_pair_id[idx];
        if cached != UNSET {
            return Some(cached);
        }
        Some(self.rec_make_twin_slow(id, idx, r, true))
    }

    #[cold]
    fn rec_make_twin_slow(&mut self, id: Id, idx: usize, r: RecordTerm, nullable: bool) -> Id {
        let base_flags = (r.flags & !REC_F_NULLABLE) | if nullable { REC_F_NULLABLE } else { 0 };
        let twin = self.intern_record_shared(
            r.props_start,
            r.props_len,
            r.req_kind,
            r.req_a,
            r.req_b,
            r.key_order,
            base_flags,
        );
        self.rec_pair_id[idx] = twin;
        self.rec_pair_id[(twin & PAYLOAD_MASK) as usize] = id;
        twin
    }

    /// O(1) strip `required` from a `RecordTerm` (used by `try_scalar_promotion`).
    pub(crate) fn without_required_record(&mut self, id: Id) -> Id {
        debug_assert!(Self::is_rec_id(id));
        let r = self.recs[(id & PAYLOAD_MASK) as usize];
        if r.req_kind == REQ_NONE {
            return id;
        }
        self.intern_record_shared(
            r.props_start,
            r.props_len,
            REQ_NONE,
            0,
            0,
            r.key_order,
            r.flags,
        )
    }

    #[inline(always)]
    pub(crate) fn record_term(&self, id: Id) -> RecordTerm {
        debug_assert!(Self::is_rec_id(id));
        self.recs[(id & PAYLOAD_MASK) as usize]
    }

    #[inline(always)]
    pub(crate) fn rec_props_slice(&self, id: Id) -> &[(Sym, Id)] {
        let r = self.record_term(id);
        let s = r.props_start as usize;
        &self.rec_props[s..s + r.props_len as usize]
    }

    #[inline(always)]
    pub(crate) fn record_req_len(&self, id: Id) -> usize {
        self.record_term(id).req_len()
    }

    /// Zero-copy properties view for either a `RecordTerm` or a generic arena object with `properties`.
    #[inline]
    pub(crate) fn record_props(&self, id: Id) -> Option<PropsView<'_>> {
        if Self::is_rec_id(id) {
            return Some(PropsView::Rec(self.rec_props_slice(id)));
        }
        self.get(id, kw::PROPERTIES)
            .and_then(|p| self.as_object(p))
            .map(PropsView::Obj)
    }

    /// Iterate every required `Sym` of a record (either `RecordTerm` or generic arena object)
    /// without materializing or sorting any array.
    #[inline]
    pub(crate) fn for_each_record_req(&self, id: Id, mut f: impl FnMut(Sym)) {
        if Self::is_rec_id(id) {
            let r = self.record_term(id);
            match r.req_kind {
                REQ_NONE | REQ_EMPTY => {}
                REQ_ALL_SORTED => {
                    let props = self.rec_props_slice(id);
                    for &(k, _) in props {
                        f(k);
                    }
                }
                REQ_MASK64_SORTED => {
                    let props = self.rec_props_slice(id);
                    let mut m = (r.req_a as u64) | ((r.req_b as u64) << 32);
                    while m != 0 {
                        let bit = m.trailing_zeros() as usize;
                        f(props[bit].0);
                        m &= m - 1;
                    }
                }
                REQ_SLICE_SORTED | REQ_EXPLICIT => {
                    let s = r.req_a as usize;
                    for &sym in &self.rec_reqs[s..s + r.req_b as usize] {
                        f(sym);
                    }
                }
                _ => {}
            }
            return;
        }
        if let Some(req_id) = self.get(id, kw::REQUIRED) {
            if let Some(arr) = self.as_array(req_id) {
                for &item in arr {
                    if let Some(sym) = self.as_sym(item) {
                        f(sym);
                    }
                }
            }
        }
    }

    #[inline(always)]
    pub(crate) fn meta(&self, id: Id) -> TermMeta {
        match id & TAG_MASK {
            ARENA_TAG => self.meta[id as usize],
            STR_TAG => META_STR,
            REC_TAG => {
                let r = self.recs[(id & PAYLOAD_MASK) as usize];
                let mut flags = F_IS_RECORD;
                if (r.flags & REC_F_CONTAINS_ANYOF) != 0 {
                    flags |= F_CONTAINS_ANYOF;
                }
                if (r.flags & REC_F_NEEDS_REORDER) != 0 {
                    flags |= F_NEEDS_REORDER;
                }
                let nullable = (r.flags & REC_F_NULLABLE) != 0;
                TermMeta {
                    tag: OBJECT as u8,
                    _pad: 0,
                    flags,
                    base_type_sym: kw::OBJECT,
                    type_id: if nullable {
                        NULLABLE_ARR_BASE
                    } else {
                        STR_TAG | kw::OBJECT
                    },
                    props_id: UNSET,
                    req_id: UNSET,
                    items_id: UNSET,
                    add_props_id: UNSET,
                    any_of_id: UNSET,
                    nullable_inner: if nullable {
                        STR_TAG | kw::OBJECT
                    } else {
                        UNSET
                    },
                }
            }
            _ => match id {
                ID_NULL => META_NULL,
                ID_FALSE => META_FALSE,
                ID_TRUE => META_TRUE,
                ID_EMPTY_OBJ => META_EMPTY_OBJ,
                ID_EMPTY_ARR => META_EMPTY_ARR,
                x if (TYPED_BASE..TYPED_BASE + 7).contains(&x) => {
                    STATIC_TYPED_META[(x - TYPED_BASE) as usize]
                }
                x if (NULLABLE_ARR_BASE..NULLABLE_ARR_BASE + 6).contains(&x) => {
                    STATIC_NULLABLE_ARR_META[(x - NULLABLE_ARR_BASE) as usize]
                }
                x if (NULLABLE_TYPED_BASE..NULLABLE_TYPED_BASE + 6).contains(&x) => {
                    STATIC_NULLABLE_TYPED_META[(x - NULLABLE_TYPED_BASE) as usize]
                }
                _ => unreachable!("invalid immediate id {id:#x}"),
            },
        }
    }

    /// Lazy on-demand 64-bit order-independent canonical hash (`0` = uncomputed sentinel).
    #[inline]
    pub(crate) fn canon_hash(&mut self, id: Id) -> u64 {
        match id & TAG_MASK {
            ARENA_TAG => {
                let idx = id as usize;
                if idx < self.canon_hashes.len() {
                    let h = self.canon_hashes[idx];
                    if h != 0 {
                        return h;
                    }
                }
                self.compute_arena_canon_hash(idx)
            }
            STR_TAG => canon_hash_str(id & PAYLOAD_MASK),
            REC_TAG => {
                let idx = (id & PAYLOAD_MASK) as usize;
                if idx < self.rec_canon_hashes.len() {
                    let h = self.rec_canon_hashes[idx];
                    if h != 0 {
                        return h;
                    }
                }
                self.compute_rec_canon_hash(idx)
            }
            _ => match id {
                ID_NULL => HASH_NULL,
                ID_FALSE => HASH_FALSE,
                ID_TRUE => HASH_TRUE,
                ID_EMPTY_OBJ => HASH_EMPTY_OBJ,
                ID_EMPTY_ARR => HASH_EMPTY_ARR,
                x if (TYPED_BASE..TYPED_BASE + 7).contains(&x) => {
                    STATIC_TYPED_HASH[(x - TYPED_BASE) as usize]
                }
                x if (NULLABLE_ARR_BASE..NULLABLE_ARR_BASE + 6).contains(&x) => {
                    STATIC_NULLABLE_ARR_HASH[(x - NULLABLE_ARR_BASE) as usize]
                }
                x if (NULLABLE_TYPED_BASE..NULLABLE_TYPED_BASE + 6).contains(&x) => {
                    STATIC_NULLABLE_TYPED_HASH[(x - NULLABLE_TYPED_BASE) as usize]
                }
                _ => unreachable!("invalid immediate id {id:#x}"),
            },
        }
    }

    fn compute_rec_canon_hash(&mut self, idx: usize) -> u64 {
        let r = self.recs[idx];
        let ps = r.props_start as usize;
        let pl = r.props_len as usize;
        let mut props_sum: u64 = 0;
        for i in ps..ps + pl {
            let (k, v) = self.rec_props[i];
            let vh = self.canon_hash(v);
            props_sum = props_sum.wrapping_add(mix_kv(k, vh));
        }
        let props_hash = non_zero_hash(splitmix64(
            (0x6000_0000_0000_0000u64 ^ (pl as u64)) ^ props_sum,
        ));
        let type_hash = if r.is_nullable() {
            STATIC_NULLABLE_ARR_HASH[0]
        } else {
            canon_hash_str(kw::OBJECT)
        };
        let mut outer_sum =
            mix_kv(kw::TYPE, type_hash).wrapping_add(mix_kv(kw::PROPERTIES, props_hash));
        let outer_len: u64 = if r.req_kind == REQ_NONE {
            2
        } else {
            let (req_len, req_sym_sum) = match r.req_kind {
                REQ_EMPTY => (0usize, 0u64),
                REQ_ALL_SORTED => {
                    let mut s = 0u64;
                    for &(k, _) in &self.rec_props[ps..ps + pl] {
                        s = s.wrapping_add(canon_hash_str(k));
                    }
                    (pl, s)
                }
                REQ_MASK64_SORTED => {
                    let mut m = (r.req_a as u64) | ((r.req_b as u64) << 32);
                    let mut s = 0u64;
                    let mut c = 0usize;
                    let props = &self.rec_props[ps..ps + pl];
                    while m != 0 {
                        let bit = m.trailing_zeros() as usize;
                        s = s.wrapping_add(canon_hash_str(props[bit].0));
                        c += 1;
                        m &= m - 1;
                    }
                    (c, s)
                }
                REQ_SLICE_SORTED | REQ_EXPLICIT => {
                    let rs = r.req_a as usize;
                    let rl = r.req_b as usize;
                    let mut s = 0u64;
                    for &sym in &self.rec_reqs[rs..rs + rl] {
                        s = s.wrapping_add(canon_hash_str(sym));
                    }
                    (rl, s)
                }
                _ => (0, 0),
            };
            let req_hash = canon_hash_str_arr_finish(req_len, req_sym_sum);
            outer_sum = outer_sum.wrapping_add(mix_kv(kw::REQUIRED, req_hash));
            3
        };
        let chash = non_zero_hash(splitmix64(
            (0x6000_0000_0000_0000u64 ^ outer_len) ^ outer_sum,
        ));
        if self.rec_canon_hashes.len() <= idx {
            self.rec_canon_hashes.resize(self.recs.len(), 0);
        }
        self.rec_canon_hashes[idx] = chash;
        chash
    }

    fn compute_arena_canon_hash(&mut self, idx: usize) -> u64 {
        let (st, en) = self.term_spans[idx];
        let s = st as usize;
        let e = en as usize;
        let tag = self.term_pool[s];
        let chash = match tag {
            NUMBER => {
                let first = self.number_canon[self.term_pool[s + 1] as usize];
                non_zero_hash(splitmix64(0x3000_0000_0000_0000u64 ^ (first as u64)))
            }
            ARRAY => {
                let len = e - (s + 1);
                let mut all_str = true;
                let mut str_sum: u64 = 0;
                let mut h = splitmix64(0x5000_0000_0000_0000u64 ^ (len as u64));
                for pos in (s + 1)..e {
                    let item = self.term_pool[pos];
                    let ih = self.canon_hash(item);
                    h = splitmix64(h ^ ih);
                    if (item & TAG_MASK) == STR_TAG {
                        str_sum = str_sum.wrapping_add(ih);
                    } else {
                        all_str = false;
                    }
                }
                if all_str {
                    canon_hash_str_arr_finish(len, str_sum)
                } else {
                    non_zero_hash(h)
                }
            }
            _ => {
                // OBJECT (non-empty)
                let pair_count = (e - (s + 1)) / 2;
                let mut sum: u64 = 0;
                let mut pos = s + 1;
                while pos < e {
                    let k = self.term_pool[pos];
                    let v = self.term_pool[pos + 1];
                    pos += 2;
                    let vh = self.canon_hash(v);
                    sum = sum.wrapping_add(mix_kv(k, vh));
                }
                non_zero_hash(splitmix64(
                    (0x6000_0000_0000_0000u64 ^ (pair_count as u64)) ^ sum,
                ))
            }
        };
        if self.canon_hashes.len() <= idx {
            self.canon_hashes.resize(self.term_spans.len(), 0);
        }
        self.canon_hashes[idx] = chash;
        chash
    }

    #[inline(always)]
    fn arena_slice(&self, id: Id) -> &[u32] {
        let (s, e) = self.term_spans[id as usize];
        &self.term_pool[s as usize..e as usize]
    }

    fn grow_sym_buckets(&mut self) {
        let new_cap = if self.sym_buckets.is_empty() {
            32
        } else {
            self.sym_buckets.len() * 2
        };
        let mask = new_cap - 1;
        let mut buckets = vec![(0u32, UNSET); new_cap];
        for &(h, sym) in &self.sym_buckets {
            if sym == UNSET {
                continue;
            }
            let mut slot = (h as usize) & mask;
            while buckets[slot].1 != UNSET {
                slot = (slot + 1) & mask;
            }
            buckets[slot] = (h, sym);
        }
        self.sym_buckets = buckets;
    }

    /// Look up an already-interned symbol without mutating the symbol table.
    #[inline]
    pub(crate) fn lookup_sym(&self, s: &str) -> Option<Sym> {
        if let Some(kw_sym) = kw_lookup(s) {
            return Some(kw_sym);
        }
        if self.sym_buckets.is_empty() {
            return None;
        }
        let b = s.as_bytes();
        let prefix = bytes_prefix_u64_fast(b);
        let h = hash_sym32(b, prefix);
        let mask = self.sym_buckets.len() - 1;
        let mut slot = (h as usize) & mask;
        loop {
            let (eh, existing) = self.sym_buckets[slot];
            if existing == UNSET {
                return None;
            }
            if eh == h {
                let idx = (existing as usize) - kw::COUNT;
                let (st, en) = self.sym_spans[idx];
                if (en - st) as usize == b.len()
                    && self.sym_prefixes[idx] == prefix
                    && (b.len() <= 8 || &self.sym_buf.as_bytes()[st as usize..en as usize] == b)
                {
                    return Some(existing);
                }
            }
            slot = (slot + 1) & mask;
        }
    }

    /// The symbol of a string.
    #[inline]
    pub(crate) fn sym(&mut self, s: &str) -> Sym {
        if let Some(kw_sym) = kw_lookup(s) {
            return kw_sym;
        }
        let b = s.as_bytes();
        let prefix = bytes_prefix_u64_fast(b);
        let h = hash_sym32(b, prefix);
        if !self.sym_buckets.is_empty() {
            let mask = self.sym_buckets.len() - 1;
            let mut slot = (h as usize) & mask;
            loop {
                let (eh, existing) = self.sym_buckets[slot];
                if existing == UNSET {
                    if self.sym_spans.len() * 2 >= self.sym_buckets.len() {
                        break;
                    }
                    return self.insert_sym_at(s, b, prefix, h, slot);
                }
                if eh == h {
                    let idx = (existing as usize) - kw::COUNT;
                    let (st, en) = self.sym_spans[idx];
                    if (en - st) as usize == b.len()
                        && self.sym_prefixes[idx] == prefix
                        && (b.len() <= 8 || &self.sym_buf.as_bytes()[st as usize..en as usize] == b)
                    {
                        return existing;
                    }
                }
                slot = (slot + 1) & mask;
            }
        }
        self.insert_sym_grow(s, b, prefix, h)
    }

    #[inline]
    fn insert_sym_at(&mut self, s: &str, b: &[u8], prefix: u64, h: u32, slot: usize) -> Sym {
        let dyn_idx = self.sym_spans.len();
        let sym = arena_id(kw::COUNT + dyn_idx);
        let start = self.sym_buf.len();
        let end = span_end(start, b.len());
        if b.contains(&b'.') {
            let word = dyn_idx >> 6;
            if self.sym_dot_bits.len() <= word {
                self.sym_dot_bits.resize(word + 1, 0);
            }
            self.sym_dot_bits[word] |= 1u64 << (dyn_idx & 63);
        }
        self.sym_buf.push_str(s);
        self.sym_spans.push((start as u32, end));
        self.sym_prefixes.push(prefix);
        self.sym_buckets[slot] = (h, sym);
        sym
    }

    #[cold]
    fn insert_sym_grow(&mut self, s: &str, b: &[u8], prefix: u64, h: u32) -> Sym {
        self.grow_sym_buckets();
        let mask = self.sym_buckets.len() - 1;
        let mut slot = (h as usize) & mask;
        while self.sym_buckets[slot].1 != UNSET {
            slot = (slot + 1) & mask;
        }
        self.insert_sym_at(s, b, prefix, h, slot)
    }

    #[inline(always)]
    pub(crate) fn name(&self, sym: Sym) -> &str {
        let idx = sym as usize;
        if idx < kw::COUNT {
            kw::WORDS[idx]
        } else {
            let (s, e) = self.sym_spans[idx - kw::COUNT];
            &self.sym_buf[s as usize..e as usize]
        }
    }

    #[inline(always)]
    pub(crate) fn name_bytes(&self, sym: Sym) -> &[u8] {
        let idx = sym as usize;
        if idx < kw::COUNT {
            kw::WORDS[idx].as_bytes()
        } else {
            let (s, e) = self.sym_spans[idx - kw::COUNT];
            &self.sym_buf.as_bytes()[s as usize..e as usize]
        }
    }

    #[inline(always)]
    pub(crate) fn sym_prefix(&self, sym: Sym) -> u64 {
        let idx = sym as usize;
        if idx < kw::COUNT {
            KW_PREFIXES[idx]
        } else {
            self.sym_prefixes[idx - kw::COUNT]
        }
    }

    #[inline]
    pub(crate) fn cmp_sym_tiebreak(&self, a: Sym, b: Sym) -> Ordering {
        let ab = self.name_bytes(a);
        let bb = self.name_bytes(b);
        if ab.len() <= 8 && bb.len() <= 8 {
            ab.len().cmp(&bb.len())
        } else {
            ab.cmp(bb)
        }
    }

    /// Sort a slice of `Sym`s alphabetically by their string contents using cached 8-byte prefixes.
    #[inline]
    fn sort_syms_slice(&self, syms: &mut [Sym]) {
        if syms.len() <= 1 {
            return;
        }
        syms.sort_unstable_by(|&a, &b| {
            self.sym_prefix(a)
                .cmp(&self.sym_prefix(b))
                .then_with(|| self.cmp_sym_tiebreak(a, b))
        });
    }

    /// Exact mirror of `crate::schema::type_rank` for a DAG term `id`.
    #[inline]
    pub(crate) fn dag_type_rank(&self, id: Id) -> usize {
        if let Some(sym) = self.as_sym(id) {
            return type_str_rank(self.name(sym));
        }
        let m = self.meta(id);
        if m.tag == OBJECT as u8 && m.type_id != UNSET {
            if let Some(sym) = self.as_sym(m.type_id) {
                return type_str_rank(self.name(sym));
            }
        }
        100
    }

    fn grow_term_buckets(&mut self) {
        let new_cap = if self.term_buckets.is_empty() {
            32
        } else {
            self.term_buckets.len() * 2
        };
        let mask = new_cap - 1;
        let mut buckets = vec![(0u32, UNSET); new_cap];
        for &(h, id) in &self.term_buckets {
            if id == UNSET {
                continue;
            }
            let mut slot = (h as usize) & mask;
            while buckets[slot].1 != UNSET {
                slot = (slot + 1) & mask;
            }
            buckets[slot] = (h, id);
        }
        self.term_buckets = buckets;
    }

    fn grow_rec_buckets(&mut self) {
        let new_cap = if self.rec_buckets.is_empty() {
            32
        } else {
            self.rec_buckets.len() * 2
        };
        let mask = new_cap - 1;
        let mut buckets = vec![(0u32, UNSET); new_cap];
        for &(h, idx) in &self.rec_buckets {
            if idx == UNSET {
                continue;
            }
            let mut slot = (h as usize) & mask;
            while buckets[slot].1 != UNSET {
                slot = (slot + 1) & mask;
            }
            buckets[slot] = (h, idx);
        }
        self.rec_buckets = buckets;
    }

    #[inline]
    fn compute_rec_flags(&self, props: &[(Sym, Id)], nullable: bool) -> u16 {
        let mut flags: u16 = if nullable { REC_F_NULLABLE } else { 0 };
        let mut contains_ao = false;
        let mut needs_reord = false;
        for &(_, v) in props {
            match v & TAG_MASK {
                ARENA_TAG => {
                    let vf = self.meta[v as usize].flags;
                    contains_ao |= (vf & F_CONTAINS_ANYOF) != 0;
                    needs_reord |= (vf & F_NEEDS_REORDER) != 0;
                }
                REC_TAG => {
                    let rf = self.recs[(v & PAYLOAD_MASK) as usize].flags;
                    contains_ao |= (rf & REC_F_CONTAINS_ANYOF) != 0;
                    needs_reord |= (rf & REC_F_NEEDS_REORDER) != 0;
                }
                _ => {}
            }
        }
        if contains_ao {
            flags |= REC_F_CONTAINS_ANYOF;
        }
        if needs_reord {
            flags |= REC_F_NEEDS_REORDER;
        }
        flags
    }

    /// Intern a `RecordTerm` sharing already-stored `rec_props` and `rec_reqs` slices (zero copy!).
    #[allow(clippy::too_many_arguments)]
    fn intern_record_shared(
        &mut self,
        props_start: u32,
        props_len: u32,
        req_kind: u8,
        req_a: u32,
        req_b: u32,
        key_order: u8,
        flags: u16,
    ) -> Id {
        if self.recs.len() * 2 >= self.rec_buckets.len() {
            self.grow_rec_buckets();
        }
        let nullable = (flags & REC_F_NULLABLE) != 0;
        let ps = props_start as usize;
        let pl = props_len as usize;
        let req_slice = match req_kind {
            REQ_SLICE_SORTED | REQ_EXPLICIT => {
                &self.rec_reqs[req_a as usize..(req_a + req_b) as usize]
            }
            _ => &[],
        };
        let h = hash_record32(
            key_order,
            nullable,
            req_kind,
            &self.rec_props[ps..ps + pl],
            req_a,
            req_b,
            req_slice,
        );
        let mask = self.rec_buckets.len() - 1;
        let mut slot = (h as usize) & mask;
        loop {
            let (eh, existing) = self.rec_buckets[slot];
            if existing == UNSET {
                let rec_idx = arena_id(self.recs.len());
                self.recs.push(RecordTerm {
                    props_start,
                    props_len,
                    req_a,
                    req_b,
                    req_kind,
                    key_order,
                    flags,
                });
                self.rec_pair_id.push(UNSET);
                self.rec_buckets[slot] = (h, rec_idx);
                return REC_TAG | rec_idx;
            }
            if eh == h {
                let er = self.recs[existing as usize];
                if er.key_order == key_order
                    && er.is_nullable() == nullable
                    && er.req_kind == req_kind
                    && er.props_len == props_len
                    && self.rec_props
                        [er.props_start as usize..(er.props_start + er.props_len) as usize]
                        == self.rec_props[ps..ps + pl]
                {
                    let req_eq = match req_kind {
                        REQ_MASK64_SORTED => er.req_a == req_a && er.req_b == req_b,
                        REQ_SLICE_SORTED | REQ_EXPLICIT => {
                            er.req_b == req_b
                                && &self.rec_reqs[er.req_a as usize..(er.req_a + er.req_b) as usize]
                                    == req_slice
                        }
                        _ => true,
                    };
                    if req_eq {
                        return REC_TAG | existing;
                    }
                }
            }
            slot = (slot + 1) & mask;
        }
    }

    /// Intern a `RecordTerm` from stack-framed `self.entries[entries_start..]` (and optional
    /// `self.rec_req_scratch[req_scratch_start..]` when `req_kind` is `REQ_SLICE_SORTED` or `REQ_EXPLICIT`).
    /// Pops both stack frames on return.
    pub(crate) fn intern_record_from_entries(
        &mut self,
        entries_start: usize,
        req_kind: u8,
        req_a: u32,
        req_b: u32,
        key_order: u8,
        nullable: bool,
    ) -> Id {
        let props_len = self.entries.len() - entries_start;
        if props_len == 0 {
            // Empty properties object (`{"type": "object", "properties": {}}`) stays in generic arena.
            if req_kind == REQ_SLICE_SORTED || req_kind == REQ_EXPLICIT {
                self.rec_req_scratch.truncate(req_a as usize);
            }
            let type_id = if nullable {
                NULLABLE_ARR_BASE
            } else {
                STR_TAG | kw::OBJECT
            };
            let req_arr = match req_kind {
                REQ_EMPTY => Some(ID_EMPTY_ARR),
                _ => None,
            };
            let s = self.entries.len();
            match key_order {
                0 => {
                    self.entries.push((kw::TYPE, type_id));
                    self.entries.push((kw::PROPERTIES, ID_EMPTY_OBJ));
                    if let Some(ra) = req_arr {
                        self.entries.push((kw::REQUIRED, ra));
                    }
                }
                1 => {
                    self.entries.push((kw::PROPERTIES, ID_EMPTY_OBJ));
                    if let Some(ra) = req_arr {
                        self.entries.push((kw::REQUIRED, ra));
                    }
                    self.entries.push((kw::TYPE, type_id));
                }
                _ => {
                    self.entries.push((kw::PROPERTIES, ID_EMPTY_OBJ));
                    self.entries.push((kw::TYPE, type_id));
                    if let Some(ra) = req_arr {
                        self.entries.push((kw::REQUIRED, ra));
                    }
                }
            }
            return self.object_from(s);
        }

        // Canonicalize `REQ_SLICE_SORTED` in-place before hashing/interning (rare >64-field or foreign-key F1 case).
        let req_scratch_start = if req_kind == REQ_SLICE_SORTED || req_kind == REQ_EXPLICIT {
            Some(req_a as usize)
        } else {
            None
        };
        if req_kind == REQ_SLICE_SORTED {
            let rs = req_a as usize;
            let rl = req_b as usize;
            let mut tmp = std::mem::take(&mut self.rec_req_scratch);
            self.sort_syms_slice(&mut tmp[rs..rs + rl]);
            self.rec_req_scratch = tmp;
        }

        if self.recs.len() * 2 >= self.rec_buckets.len() {
            self.grow_rec_buckets();
        }
        let props_slice = &self.entries[entries_start..];
        let req_slice = match req_scratch_start {
            Some(rs) => &self.rec_req_scratch[rs..rs + req_b as usize],
            None => &[],
        };
        let h = hash_record32(
            key_order,
            nullable,
            req_kind,
            props_slice,
            req_a,
            req_b,
            req_slice,
        );
        let mask = self.rec_buckets.len() - 1;
        let mut slot = (h as usize) & mask;
        loop {
            let (eh, existing) = self.rec_buckets[slot];
            if existing == UNSET {
                let rec_idx = arena_id(self.recs.len());
                let flags = self.compute_rec_flags(props_slice, nullable);
                let p_start = self.rec_props.len();
                let _ = span_end(p_start, props_len);
                self.rec_props
                    .extend_from_slice(&self.entries[entries_start..]);
                let (stored_req_a, stored_req_b) = match req_scratch_start {
                    Some(rs) => {
                        let r_start = self.rec_reqs.len();
                        let _ = span_end(r_start, req_b as usize);
                        self.rec_reqs
                            .extend_from_slice(&self.rec_req_scratch[rs..rs + req_b as usize]);
                        (r_start as u32, req_b)
                    }
                    None => (req_a, req_b),
                };
                self.recs.push(RecordTerm {
                    props_start: p_start as u32,
                    props_len: props_len as u32,
                    req_a: stored_req_a,
                    req_b: stored_req_b,
                    req_kind,
                    key_order,
                    flags,
                });
                self.rec_pair_id.push(UNSET);
                self.rec_buckets[slot] = (h, rec_idx);
                self.entries.truncate(entries_start);
                if let Some(rs) = req_scratch_start {
                    self.rec_req_scratch.truncate(rs);
                }
                return REC_TAG | rec_idx;
            }
            if eh == h {
                let er = self.recs[existing as usize];
                if er.key_order == key_order
                    && er.is_nullable() == nullable
                    && er.req_kind == req_kind
                    && (er.props_len as usize) == props_len
                    && &self.rec_props
                        [er.props_start as usize..(er.props_start + er.props_len) as usize]
                        == props_slice
                {
                    let req_eq = match req_kind {
                        REQ_MASK64_SORTED => er.req_a == req_a && er.req_b == req_b,
                        REQ_SLICE_SORTED | REQ_EXPLICIT => {
                            er.req_b == req_b
                                && &self.rec_reqs[er.req_a as usize..(er.req_a + er.req_b) as usize]
                                    == req_slice
                        }
                        _ => true,
                    };
                    if req_eq {
                        self.entries.truncate(entries_start);
                        if let Some(rs) = req_scratch_start {
                            self.rec_req_scratch.truncate(rs);
                        }
                        return REC_TAG | existing;
                    }
                }
            }
            slot = (slot + 1) & mask;
        }
    }

    /// Intern a unified record from `F2b` using `self.entries[props_start..]` and
    /// `self.rec_req_scratch[req_start..]` (`key_order = 0`, `nullable = false`, exact required order).
    pub(crate) fn intern_record_explicit(&mut self, props_start: usize, req_start: usize) -> Id {
        let req_len = self.rec_req_scratch.len() - req_start;
        if req_len == 0 {
            self.intern_record_from_entries(props_start, REQ_NONE, 0, 0, 0, false)
        } else {
            self.intern_record_from_entries(
                props_start,
                REQ_EXPLICIT,
                req_start as u32,
                req_len as u32,
                0,
                false,
            )
        }
    }

    /// Rebuild a `RecordTerm` whose property values changed (same property keys in same order!),
    /// reusing the exact same `req_kind`, `req_a`, `req_b`, `key_order`, and `nullable`.
    pub(crate) fn intern_record_rebuilt(&mut self, template: Id, entries_start: usize) -> Id {
        let r = self.record_term(template);
        if r.req_kind == REQ_SLICE_SORTED || r.req_kind == REQ_EXPLICIT {
            let rs = self.rec_req_scratch.len();
            let s = r.req_a as usize;
            self.rec_req_scratch
                .extend_from_slice(&self.rec_reqs[s..s + r.req_b as usize]);
            self.intern_record_from_entries(
                entries_start,
                r.req_kind,
                rs as u32,
                r.req_b,
                r.key_order,
                r.is_nullable(),
            )
        } else {
            self.intern_record_from_entries(
                entries_start,
                r.req_kind,
                r.req_a,
                r.req_b,
                r.key_order,
                r.is_nullable(),
            )
        }
    }

    /// Collect exact emitted required `Sym`s of `RecordTerm` `r` into `out` (sorting lazily if needed).
    fn collect_record_req_syms(&self, r: RecordTerm, out: &mut Vec<Sym>) {
        let start = out.len();
        match r.req_kind {
            REQ_NONE | REQ_EMPTY => {}
            REQ_ALL_SORTED => {
                let s = r.props_start as usize;
                let props = &self.rec_props[s..s + r.props_len as usize];
                out.reserve(props.len());
                for &(k, _) in props {
                    out.push(k);
                }
                self.sort_syms_slice(&mut out[start..]);
            }
            REQ_MASK64_SORTED => {
                let s = r.props_start as usize;
                let props = &self.rec_props[s..s + r.props_len as usize];
                let mut m = (r.req_a as u64) | ((r.req_b as u64) << 32);
                out.reserve(m.count_ones() as usize);
                while m != 0 {
                    let bit = m.trailing_zeros() as usize;
                    out.push(props[bit].0);
                    m &= m - 1;
                }
                self.sort_syms_slice(&mut out[start..]);
            }
            REQ_SLICE_SORTED | REQ_EXPLICIT => {
                let s = r.req_a as usize;
                out.extend_from_slice(&self.rec_reqs[s..s + r.req_b as usize]);
            }
            _ => {}
        }
    }

    /// Materialize a single `RecordTerm` shallowly into a generic arena `OBJECT` (children stay as-is).
    pub(crate) fn materialize_record_shallow(&mut self, id: Id) -> Id {
        if !Self::is_rec_id(id) {
            return id;
        }
        let r = self.record_term(id);
        let p_start = self.entries.len();
        let s = r.props_start as usize;
        self.entries
            .extend_from_slice(&self.rec_props[s..s + r.props_len as usize]);
        let props_id = self.object_from(p_start);
        let req_id = if !r.has_required() {
            None
        } else if r.req_kind == REQ_EMPTY {
            Some(ID_EMPTY_ARR)
        } else {
            let mut syms = std::mem::take(&mut self.cmp_req_a);
            let frame = syms.len();
            self.collect_record_req_syms(r, &mut syms);
            let it_start = self.items.len();
            self.items.reserve(syms.len() - frame);
            for &sym in &syms[frame..] {
                self.items.push(STR_TAG | sym);
            }
            syms.truncate(frame);
            self.cmp_req_a = syms;
            Some(self.array_from(it_start))
        };
        let type_id = if r.is_nullable() {
            NULLABLE_ARR_BASE
        } else {
            STR_TAG | kw::OBJECT
        };
        let o_start = self.entries.len();
        match r.key_order {
            0 => {
                self.entries.push((kw::TYPE, type_id));
                self.entries.push((kw::PROPERTIES, props_id));
                if let Some(rid) = req_id {
                    self.entries.push((kw::REQUIRED, rid));
                }
            }
            1 => {
                self.entries.push((kw::PROPERTIES, props_id));
                if let Some(rid) = req_id {
                    self.entries.push((kw::REQUIRED, rid));
                }
                self.entries.push((kw::TYPE, type_id));
            }
            _ => {
                self.entries.push((kw::PROPERTIES, props_id));
                self.entries.push((kw::TYPE, type_id));
                if let Some(rid) = req_id {
                    self.entries.push((kw::REQUIRED, rid));
                }
            }
        }
        self.object_from(o_start)
    }

    /// Recursively materialize only the surviving `RecordTerm`s reachable from `root`
    /// into generic arena `OBJECT`s so untouched `record_avro::compile(&dag, root)` can read them.
    #[cfg(any(feature = "record-avro", all(feature = "avro", feature = "parquet")))]
    pub(crate) fn materialize_tree_for_avro(&mut self, root: Id) -> Id {
        if self.recs.is_empty() {
            return root;
        }
        let mut memo = FxHashMap::default();
        self.materialize_tree_rec(root, &mut memo)
    }

    #[cfg(any(feature = "record-avro", all(feature = "avro", feature = "parquet")))]
    fn materialize_tree_rec(&mut self, id: Id, memo: &mut FxHashMap<Id, Id>) -> Id {
        if let Some(&known) = memo.get(&id) {
            return known;
        }
        let out = match id & TAG_MASK {
            REC_TAG => {
                let r = self.record_term(id);
                let props_len = r.props_len as usize;
                let props_start = r.props_start as usize;
                let mut pairs: Vec<(Sym, Id)> = Vec::with_capacity(props_len);
                for i in 0..props_len {
                    let (k, v) = self.rec_props[props_start + i];
                    pairs.push((k, self.materialize_tree_rec(v, memo)));
                }
                let props_id = self.object(&pairs);
                let req_id = if !r.has_required() {
                    None
                } else if r.req_kind == REQ_EMPTY {
                    Some(ID_EMPTY_ARR)
                } else {
                    let mut syms = Vec::new();
                    self.collect_record_req_syms(r, &mut syms);
                    let it_start = self.items.len();
                    for sym in syms {
                        self.items.push(STR_TAG | sym);
                    }
                    Some(self.array_from(it_start))
                };
                let type_id = if r.is_nullable() {
                    NULLABLE_ARR_BASE
                } else {
                    STR_TAG | kw::OBJECT
                };
                let o_start = self.entries.len();
                match r.key_order {
                    0 => {
                        self.entries.push((kw::TYPE, type_id));
                        self.entries.push((kw::PROPERTIES, props_id));
                        if let Some(rid) = req_id {
                            self.entries.push((kw::REQUIRED, rid));
                        }
                    }
                    1 => {
                        self.entries.push((kw::PROPERTIES, props_id));
                        if let Some(rid) = req_id {
                            self.entries.push((kw::REQUIRED, rid));
                        }
                        self.entries.push((kw::TYPE, type_id));
                    }
                    _ => {
                        self.entries.push((kw::PROPERTIES, props_id));
                        self.entries.push((kw::TYPE, type_id));
                        if let Some(rid) = req_id {
                            self.entries.push((kw::REQUIRED, rid));
                        }
                    }
                }
                self.object_from(o_start)
            }
            ARENA_TAG => {
                let (s, e) = self.term_spans[id as usize];
                let tag = self.term_pool[s as usize];
                match tag {
                    ARRAY => {
                        let items: Vec<Id> = self.term_pool[s as usize + 1..e as usize].to_vec();
                        let mut changed = false;
                        let mut out_items = Vec::with_capacity(items.len());
                        for item in items {
                            let ni = self.materialize_tree_rec(item, memo);
                            changed |= ni != item;
                            out_items.push(ni);
                        }
                        if changed {
                            self.array(&out_items)
                        } else {
                            id
                        }
                    }
                    OBJECT => {
                        let raw: Vec<u32> = self.term_pool[s as usize + 1..e as usize].to_vec();
                        let mut changed = false;
                        let mut out_entries = Vec::with_capacity(raw.len() / 2);
                        for pair in raw.as_chunks::<2>().0 {
                            let nv = self.materialize_tree_rec(pair[1], memo);
                            changed |= nv != pair[1];
                            out_entries.push((pair[0], nv));
                        }
                        if changed {
                            self.object(&out_entries)
                        } else {
                            id
                        }
                    }
                    _ => id,
                }
            }
            _ => id,
        };
        memo.insert(id, out);
        out
    }

    /// Compute lean `TermMeta` in a single pass (canonical hash is computed lazily on demand).
    fn compute_meta(&self, slice: &[u32]) -> TermMeta {
        let tag = slice[0];
        let mut m = TermMeta {
            tag: tag as u8,
            _pad: 0,
            flags: 0,
            base_type_sym: UNSET,
            type_id: UNSET,
            props_id: UNSET,
            req_id: UNSET,
            items_id: UNSET,
            add_props_id: UNSET,
            any_of_id: UNSET,
            nullable_inner: UNSET,
        };
        match tag {
            NUMBER => {}
            ARRAY => {
                let items = &slice[1..];
                let mut contains_ao = false;
                let mut needs_reord = false;
                let mut has_null = false;
                for &item in items {
                    match item & TAG_MASK {
                        STR_TAG => {
                            if item == (STR_TAG | kw::NULL) {
                                has_null = true;
                            }
                        }
                        ARENA_TAG => {
                            let cf = self.meta[item as usize].flags;
                            contains_ao |= (cf & F_CONTAINS_ANYOF) != 0;
                            needs_reord |= (cf & F_NEEDS_REORDER) != 0;
                        }
                        REC_TAG => {
                            let rf = self.recs[(item & PAYLOAD_MASK) as usize].flags;
                            contains_ao |= (rf & REC_F_CONTAINS_ANYOF) != 0;
                            needs_reord |= (rf & REC_F_NEEDS_REORDER) != 0;
                        }
                        _ => {}
                    }
                }
                if contains_ao {
                    m.flags |= F_CONTAINS_ANYOF;
                }
                if needs_reord {
                    m.flags |= F_NEEDS_REORDER;
                }
                if items.len() == 2 {
                    let sn = STR_TAG | kw::NULL;
                    if items[0] == sn {
                        m.flags |= F_IS_NULLABLE_WRAPPER;
                        m.nullable_inner = items[1];
                    } else if items[1] == sn {
                        m.flags |= F_IS_NULLABLE_WRAPPER;
                        m.nullable_inner = items[0];
                    }
                }
                if items.len() >= 2 && !(items.len() == 2 && has_null) {
                    let mut prev = self.dag_type_rank(items[0]);
                    for &item in &items[1..] {
                        let r = self.dag_type_rank(item);
                        if r < prev {
                            m.flags |= F_ARR_NEEDS_REORDER;
                            break;
                        }
                        prev = r;
                    }
                }
            }
            _ => {
                // OBJECT (non-empty)
                let pairs = slice[1..].as_chunks::<2>().0;
                let mut contains_ao = false;
                let mut needs_reord = false;
                for &[k, v] in pairs {
                    match v & TAG_MASK {
                        ARENA_TAG => {
                            let vf = self.meta[v as usize].flags;
                            contains_ao |= (vf & F_CONTAINS_ANYOF) != 0;
                            needs_reord |= (vf & F_NEEDS_REORDER) != 0;
                        }
                        REC_TAG => {
                            let rf = self.recs[(v & PAYLOAD_MASK) as usize].flags;
                            contains_ao |= (rf & REC_F_CONTAINS_ANYOF) != 0;
                            needs_reord |= (rf & REC_F_NEEDS_REORDER) != 0;
                        }
                        _ => {}
                    }
                    match k {
                        kw::TYPE => m.type_id = v,
                        kw::PROPERTIES => m.props_id = v,
                        kw::REQUIRED => m.req_id = v,
                        kw::ITEMS => m.items_id = v,
                        kw::ANY_OF => {
                            m.any_of_id = v;
                            contains_ao = true;
                        }
                        kw::ADDITIONAL_PROPERTIES => m.add_props_id = v,
                        _ => {}
                    }
                }
                if contains_ao {
                    m.flags |= F_CONTAINS_ANYOF;
                }
                if m.type_id != UNSET {
                    if let Some(sym) = self.as_sym(m.type_id) {
                        m.base_type_sym = sym;
                        if sym == kw::NULL {
                            m.flags |= F_IS_NULL_SCHEMA;
                        }
                    } else {
                        let tm = self.meta(m.type_id);
                        if tm.tag == ARRAY as u8 {
                            if (tm.flags & F_ARR_NEEDS_REORDER) != 0 {
                                needs_reord = true;
                            }
                            if (tm.flags & F_IS_NULLABLE_WRAPPER) != 0
                                && tm.nullable_inner != (STR_TAG | kw::NULL)
                            {
                                m.nullable_inner = tm.nullable_inner;
                                if let Some(sym) = self.as_sym(tm.nullable_inner) {
                                    m.base_type_sym = sym;
                                }
                            }
                        }
                    }
                }
                if needs_reord {
                    m.flags |= F_NEEDS_REORDER;
                }
                if m.base_type_sym != UNSET {
                    if is_scalar_sym(m.base_type_sym) {
                        m.flags |= F_IS_SCALAR;
                    } else if m.base_type_sym == kw::ARRAY {
                        m.flags |= F_IS_ARRAY;
                    } else if m.base_type_sym == kw::OBJECT {
                        if m.props_id != UNSET {
                            m.flags |= F_IS_RECORD;
                        }
                        if m.add_props_id != UNSET {
                            m.flags |= F_IS_MAP;
                        }
                        let has_ap_val = m.add_props_id != UNSET && {
                            let apt = self.meta(m.add_props_id).tag as u32;
                            apt == OBJECT || apt == TRUE
                        };
                        let empty_props = m.props_id == UNSET
                            || (self.meta(m.props_id).flags & F_IS_EMPTY_OBJ) != 0;
                        if !has_ap_val && empty_props {
                            m.flags |= F_IS_EMPTY_RECORD;
                        }
                    }
                    if pairs.len() == 1 && m.type_id != UNSET && m.base_type_sym != kw::OBJECT {
                        m.flags |= F_PLAIN_SCALAR_OBJ;
                    }
                }
            }
        }
        m
    }

    #[inline(always)]
    fn try_immediate_scratch(&self) -> Option<Id> {
        let s = self.scratch.as_slice();
        match s.len() {
            1 => match s[0] {
                NULL => Some(ID_NULL),
                FALSE => Some(ID_FALSE),
                TRUE => Some(ID_TRUE),
                ARRAY => Some(ID_EMPTY_ARR),
                OBJECT => Some(ID_EMPTY_OBJ),
                _ => None,
            },
            2 if s[0] == STRING => Some(STR_TAG | s[1]),
            3 if s[0] == ARRAY && s[1] == (STR_TAG | kw::NULL) => {
                if (s[2] & TAG_MASK) == STR_TAG {
                    let sym = s[2] & PAYLOAD_MASK;
                    if (kw::OBJECT..=kw::BOOLEAN).contains(&sym) {
                        return Some(NULLABLE_ARR_BASE + (sym - kw::OBJECT));
                    }
                }
                None
            }
            3 if s[0] == OBJECT && s[1] == kw::TYPE => {
                let v = s[2];
                if (v & TAG_MASK) == STR_TAG {
                    let sym = v & PAYLOAD_MASK;
                    if is_std_type_sym(sym) {
                        return Some(TYPED_BASE + (sym - kw::NULL));
                    }
                } else if (NULLABLE_ARR_BASE..NULLABLE_ARR_BASE + 6).contains(&v) {
                    return Some(NULLABLE_TYPED_BASE + (v - NULLABLE_ARR_BASE));
                }
                None
            }
            _ => None,
        }
    }

    fn intern_scratch(&mut self) -> Id {
        if let Some(imm) = self.try_immediate_scratch() {
            return imm;
        }
        if self.term_spans.len() * 2 >= self.term_buckets.len() {
            self.grow_term_buckets();
        }
        let h = hash_u32_slice32(&self.scratch);
        let mask = self.term_buckets.len() - 1;
        let mut slot = (h as usize) & mask;
        loop {
            let (eh, existing) = self.term_buckets[slot];
            if existing == UNSET {
                let id = arena_id(self.term_spans.len());
                let meta = self.compute_meta(&self.scratch);
                let start = self.term_pool.len();
                let end = span_end(start, self.scratch.len());
                self.term_pool.extend_from_slice(&self.scratch);
                self.term_spans.push((start as u32, end));
                self.term_buckets[slot] = (h, id);
                self.meta.push(meta);
                return id;
            }
            if eh == h {
                let (st, en) = self.term_spans[existing as usize];
                if &self.term_pool[st as usize..en as usize] == self.scratch.as_slice() {
                    return existing;
                }
            }
            slot = (slot + 1) & mask;
        }
    }

    fn intern_tagged(&mut self, tag: u32, payload: impl IntoIterator<Item = u32>) -> Id {
        self.scratch.clear();
        self.scratch.push(tag);
        self.scratch.extend(payload);
        self.intern_scratch()
    }

    #[allow(dead_code)]
    #[inline(always)]
    pub(crate) fn null(&mut self) -> Id {
        ID_NULL
    }

    #[inline(always)]
    pub(crate) fn bool(&mut self, b: bool) -> Id {
        if b {
            ID_TRUE
        } else {
            ID_FALSE
        }
    }

    pub(crate) fn number(&mut self, n: &Number) -> Id {
        let repr = n.to_string();
        let index = match self.number_ids.get(&repr) {
            Some(&index) => index,
            None => {
                let index = arena_id(self.numbers.len());
                let first = self
                    .numbers
                    .iter()
                    .position(|m| m == n)
                    .map_or(index, |p| p as u32);
                self.numbers.push(n.clone());
                self.number_canon.push(first);
                self.number_ids.insert(repr, index);
                index
            }
        };
        self.intern_tagged(NUMBER, [index])
    }

    #[inline(always)]
    pub(crate) fn string(&mut self, sym: Sym) -> Id {
        STR_TAG | sym
    }

    #[inline]
    pub(crate) fn typed(&mut self, t: Sym) -> Id {
        if is_std_type_sym(t) {
            return TYPED_BASE + (t - kw::NULL);
        }
        let t_id = STR_TAG | t;
        self.object(&[(kw::TYPE, t_id)])
    }

    pub(crate) fn object_from(&mut self, start: usize) -> Id {
        let slice = &self.entries[start..];
        if slice.is_empty() {
            return ID_EMPTY_OBJ;
        }
        if slice.len() == 1 && slice[0].0 == kw::TYPE {
            let v = slice[0].1;
            if (v & TAG_MASK) == STR_TAG {
                let sym = v & PAYLOAD_MASK;
                if is_std_type_sym(sym) {
                    self.entries.truncate(start);
                    return TYPED_BASE + (sym - kw::NULL);
                }
            } else if (NULLABLE_ARR_BASE..NULLABLE_ARR_BASE + 6).contains(&v) {
                self.entries.truncate(start);
                return NULLABLE_TYPED_BASE + (v - NULLABLE_ARR_BASE);
            }
        }
        self.scratch.clear();
        self.scratch.push(OBJECT);
        self.scratch.reserve(slice.len() * 2);
        for &(k, v) in slice {
            self.scratch.push(k);
            self.scratch.push(v);
        }
        self.entries.truncate(start);
        self.intern_scratch()
    }

    pub(crate) fn array_from(&mut self, start: usize) -> Id {
        let slice = &self.items[start..];
        if slice.is_empty() {
            return ID_EMPTY_ARR;
        }
        if slice.len() == 2 && slice[0] == (STR_TAG | kw::NULL) && (slice[1] & TAG_MASK) == STR_TAG
        {
            let sym = slice[1] & PAYLOAD_MASK;
            if (kw::OBJECT..=kw::BOOLEAN).contains(&sym) {
                self.items.truncate(start);
                return NULLABLE_ARR_BASE + (sym - kw::OBJECT);
            }
        }
        self.scratch.clear();
        self.scratch.push(ARRAY);
        self.scratch.extend_from_slice(slice);
        self.items.truncate(start);
        self.intern_scratch()
    }

    pub(crate) fn sort_string_items(&mut self, start: usize) {
        let slice = &mut self.items[start..];
        if slice.len() <= 1 {
            return;
        }
        let kw_p = &KW_PREFIXES;
        let dyn_p = &self.sym_prefixes;
        let sym_spans = &self.sym_spans;
        let sym_buf = self.sym_buf.as_bytes();
        let prefix = |id: Id| -> u64 {
            let sym = (id & PAYLOAD_MASK) as usize;
            if sym < kw::COUNT {
                kw_p[sym]
            } else {
                dyn_p[sym - kw::COUNT]
            }
        };
        let bytes = |id: Id| -> &[u8] {
            let sym = (id & PAYLOAD_MASK) as usize;
            if sym < kw::COUNT {
                kw::WORDS[sym].as_bytes()
            } else {
                let (s, e) = sym_spans[sym - kw::COUNT];
                &sym_buf[s as usize..e as usize]
            }
        };
        slice.sort_unstable_by(|&a, &b| {
            prefix(a)
                .cmp(&prefix(b))
                .then_with(|| bytes(a).cmp(bytes(b)))
        });
    }

    #[inline]
    pub(crate) fn str(&mut self, s: &str) -> Id {
        let sym = self.sym(s);
        STR_TAG | sym
    }

    pub(crate) fn array(&mut self, items: &[Id]) -> Id {
        if items.is_empty() {
            return ID_EMPTY_ARR;
        }
        if items.len() == 2 && items[0] == (STR_TAG | kw::NULL) && (items[1] & TAG_MASK) == STR_TAG
        {
            let sym = items[1] & PAYLOAD_MASK;
            if (kw::OBJECT..=kw::BOOLEAN).contains(&sym) {
                return NULLABLE_ARR_BASE + (sym - kw::OBJECT);
            }
        }
        self.scratch.clear();
        self.scratch.push(ARRAY);
        self.scratch.extend_from_slice(items);
        self.intern_scratch()
    }

    pub(crate) fn object(&mut self, entries: &[(Sym, Id)]) -> Id {
        if entries.is_empty() {
            return ID_EMPTY_OBJ;
        }
        if entries.len() == 1 && entries[0].0 == kw::TYPE {
            let v = entries[0].1;
            if (v & TAG_MASK) == STR_TAG {
                let sym = v & PAYLOAD_MASK;
                if is_std_type_sym(sym) {
                    return TYPED_BASE + (sym - kw::NULL);
                }
            } else if (NULLABLE_ARR_BASE..NULLABLE_ARR_BASE + 6).contains(&v) {
                return NULLABLE_TYPED_BASE + (v - NULLABLE_ARR_BASE);
            }
        }
        self.scratch.clear();
        self.scratch.push(OBJECT);
        self.scratch.reserve(entries.len() * 2);
        for &(k, v) in entries {
            self.scratch.push(k);
            self.scratch.push(v);
        }
        self.intern_scratch()
    }

    #[inline]
    fn imm_obj_slice(id: Id) -> Option<&'static [u32]> {
        match id {
            ID_EMPTY_OBJ => Some(&[]),
            x if (TYPED_BASE..TYPED_BASE + 7).contains(&x) => {
                Some(&STATIC_TYPED_OBJS[(x - TYPED_BASE) as usize])
            }
            x if (NULLABLE_TYPED_BASE..NULLABLE_TYPED_BASE + 6).contains(&x) => {
                Some(&STATIC_NULLABLE_TYPED_OBJS[(x - NULLABLE_TYPED_BASE) as usize])
            }
            _ => None,
        }
    }

    /// Replace `key` in-place (or append if absent) on an object or `RecordTerm`.
    pub(crate) fn with_key_direct(&mut self, schema: Id, key: Sym, value: Id) -> Id {
        if Self::is_rec_id(schema) {
            if key == kw::TYPE {
                if value == (STR_TAG | kw::OBJECT) {
                    return self.try_non_null_record(schema).unwrap();
                }
                if value == NULLABLE_ARR_BASE {
                    return self.try_make_nullable_record(schema).unwrap();
                }
            }
            let mat = self.materialize_record_shallow(schema);
            return self.with_key_direct(mat, key, value);
        }
        if key == kw::TYPE
            && ((TYPED_BASE..TYPED_BASE + 7).contains(&schema)
                || (NULLABLE_TYPED_BASE..NULLABLE_TYPED_BASE + 6).contains(&schema))
        {
            return self.object(&[(kw::TYPE, value)]);
        }
        if (schema & TAG_MASK) != ARENA_TAG {
            let Some(raw) = Self::imm_obj_slice(schema) else {
                return schema;
            };
            self.scratch.clear();
            self.scratch.push(OBJECT);
            let mut found = false;
            for pair in raw.as_chunks::<2>().0 {
                if pair[0] == key {
                    self.scratch.push(key);
                    self.scratch.push(value);
                    found = true;
                } else {
                    self.scratch.push(pair[0]);
                    self.scratch.push(pair[1]);
                }
            }
            if !found {
                self.scratch.push(key);
                self.scratch.push(value);
            }
            return self.intern_scratch();
        }
        let (s, e) = self.term_spans[schema as usize];
        let s = s as usize;
        let e = e as usize;
        if self.term_pool[s] != OBJECT {
            return schema;
        }
        self.scratch.clear();
        self.scratch.push(OBJECT);
        self.scratch.reserve(e - s + 2);
        let mut found = false;
        let mut i = s + 1;
        while i < e {
            let k = self.term_pool[i];
            let v = self.term_pool[i + 1];
            if k == key {
                self.scratch.push(key);
                self.scratch.push(value);
                found = true;
            } else {
                self.scratch.push(k);
                self.scratch.push(v);
            }
            i += 2;
        }
        if !found {
            self.scratch.push(key);
            self.scratch.push(value);
        }
        self.intern_scratch()
    }

    /// The value an id names (for non-`RecordTerm` IDs; callers handle `is_rec_id` explicitly).
    #[inline]
    pub(crate) fn term(&self, id: Id) -> Term<'_> {
        match id & TAG_MASK {
            ARENA_TAG => {
                let term = self.arena_slice(id);
                match term[0] {
                    NUMBER => Term::Number(&self.numbers[term[1] as usize]),
                    ARRAY => Term::Array(&term[1..]),
                    _ => Term::Object(Obj(&term[1..])),
                }
            }
            STR_TAG => Term::String(id & PAYLOAD_MASK),
            REC_TAG => unreachable!(
                "RecordTerm id {id:#x} must be handled via record helpers or materialized"
            ),
            _ => match id {
                ID_NULL => Term::Null,
                ID_FALSE => Term::Bool(false),
                ID_TRUE => Term::Bool(true),
                ID_EMPTY_OBJ => Term::Object(Obj(&[])),
                ID_EMPTY_ARR => Term::Array(&[]),
                x if (TYPED_BASE..TYPED_BASE + 7).contains(&x) => {
                    Term::Object(Obj(&STATIC_TYPED_OBJS[(x - TYPED_BASE) as usize]))
                }
                x if (NULLABLE_ARR_BASE..NULLABLE_ARR_BASE + 6).contains(&x) => {
                    Term::Array(&STATIC_NULLABLE_ARRS[(x - NULLABLE_ARR_BASE) as usize])
                }
                x if (NULLABLE_TYPED_BASE..NULLABLE_TYPED_BASE + 6).contains(&x) => Term::Object(
                    Obj(&STATIC_NULLABLE_TYPED_OBJS[(x - NULLABLE_TYPED_BASE) as usize]),
                ),
                _ => unreachable!("invalid immediate id {id:#x}"),
            },
        }
    }

    #[inline(always)]
    pub(crate) fn as_object(&self, id: Id) -> Option<Obj<'_>> {
        if Self::is_rec_id(id) {
            return None;
        }
        match self.term(id) {
            Term::Object(obj) => Some(obj),
            _ => None,
        }
    }

    #[inline(always)]
    pub(crate) fn as_array(&self, id: Id) -> Option<&[Id]> {
        if Self::is_rec_id(id) {
            return None;
        }
        match self.term(id) {
            Term::Array(items) => Some(items),
            _ => None,
        }
    }

    #[inline(always)]
    pub(crate) fn as_sym(&self, id: Id) -> Option<Sym> {
        ((id & TAG_MASK) == STR_TAG).then_some(id & PAYLOAD_MASK)
    }

    #[inline(always)]
    pub(crate) fn is_sym(&self, id: Id, sym: Sym) -> bool {
        id == (STR_TAG | sym)
    }

    /// An object's value for a key (for `RecordTerm`, only `kw::TYPE` has a direct `Id`;
    /// `PROPERTIES` and `REQUIRED` are accessed via `record_props` / `for_each_record_req`).
    #[inline]
    pub(crate) fn get(&self, id: Id, key: Sym) -> Option<Id> {
        if Self::is_rec_id(id) {
            return match key {
                kw::TYPE => {
                    let r = self.record_term(id);
                    Some(if r.is_nullable() {
                        NULLABLE_ARR_BASE
                    } else {
                        STR_TAG | kw::OBJECT
                    })
                }
                _ => None,
            };
        }
        let m = self.meta(id);
        if m.tag != OBJECT as u8 {
            return None;
        }
        match key {
            kw::TYPE => (m.type_id != UNSET).then_some(m.type_id),
            kw::PROPERTIES => (m.props_id != UNSET).then_some(m.props_id),
            kw::REQUIRED => (m.req_id != UNSET).then_some(m.req_id),
            kw::ITEMS => (m.items_id != UNSET).then_some(m.items_id),
            kw::ANY_OF => (m.any_of_id != UNSET).then_some(m.any_of_id),
            kw::ADDITIONAL_PROPERTIES => (m.add_props_id != UNSET).then_some(m.add_props_id),
            _ => {
                let obj = self.as_object(id)?;
                obj.0
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .find(|pair| pair[0] == key)
                    .map(|pair| pair[1])
            }
        }
    }

    /// A `Value` as a DAG.
    pub(crate) fn intern_value(&mut self, value: &Value) -> Id {
        match value {
            Value::Null => ID_NULL,
            Value::Bool(b) => self.bool(*b),
            Value::Number(n) => self.number(n),
            Value::String(s) => self.str(s),
            Value::Array(items) => {
                if items.is_empty() {
                    return ID_EMPTY_ARR;
                }
                let start = self.items.len();
                for item in items {
                    let id = self.intern_value(item);
                    self.items.push(id);
                }
                self.array_from(start)
            }
            Value::Object(map) => {
                if map.is_empty() {
                    return ID_EMPTY_OBJ;
                }
                let start = self.entries.len();
                for (k, v) in map {
                    let ks = self.sym(k);
                    let vid = self.intern_value(v);
                    self.entries.push((ks, vid));
                }
                self.object_from(start)
            }
        }
    }

    fn record_to_value(&self, id: Id, reordered: bool) -> Value {
        let r = self.record_term(id);
        let props_slice = self.rec_props_slice(id);
        let mut props_map = Map::with_capacity(props_slice.len());
        for &(k, v) in props_slice {
            let val = if reordered {
                self.to_value_reordered(v)
            } else {
                self.to_value(v)
            };
            props_map.insert(self.name(k).to_string(), val);
        }
        let props_val = Value::Object(props_map);
        let type_val = if r.is_nullable() {
            Value::Array(vec![
                Value::String("null".to_string()),
                Value::String("object".to_string()),
            ])
        } else {
            Value::String("object".to_string())
        };
        let req_val = if !r.has_required() {
            None
        } else if r.req_kind == REQ_EMPTY {
            Some(Value::Array(Vec::new()))
        } else {
            let mut syms = Vec::new();
            self.collect_record_req_syms(r, &mut syms);
            Some(Value::Array(
                syms.into_iter()
                    .map(|s| Value::String(self.name(s).to_string()))
                    .collect(),
            ))
        };
        let mut map = Map::with_capacity(if req_val.is_some() { 3 } else { 2 });
        match r.key_order {
            0 => {
                map.insert("type".to_string(), type_val);
                map.insert("properties".to_string(), props_val);
                if let Some(rv) = req_val {
                    map.insert("required".to_string(), rv);
                }
            }
            1 => {
                map.insert("properties".to_string(), props_val);
                if let Some(rv) = req_val {
                    map.insert("required".to_string(), rv);
                }
                map.insert("type".to_string(), type_val);
            }
            _ => {
                map.insert("properties".to_string(), props_val);
                map.insert("type".to_string(), type_val);
                if let Some(rv) = req_val {
                    map.insert("required".to_string(), rv);
                }
            }
        }
        Value::Object(map)
    }

    /// The `Value` an id names (unreordered, matching `Dag::to_value`).
    pub(crate) fn to_value(&self, id: Id) -> Value {
        if Self::is_rec_id(id) {
            return self.record_to_value(id, false);
        }
        match self.term(id) {
            Term::Null => Value::Null,
            Term::Bool(b) => Value::Bool(b),
            Term::Number(n) => Value::Number(n.clone()),
            Term::String(sym) => Value::String(self.name(sym).to_string()),
            Term::Array(items) => Value::Array(items.iter().map(|&i| self.to_value(i)).collect()),
            Term::Object(obj) => {
                let mut map = Map::with_capacity(obj.len());
                for (k, v) in obj.iter() {
                    map.insert(self.name(k).to_string(), self.to_value(v));
                }
                Value::Object(map)
            }
        }
    }

    /// Fused `materialise + reorder_unions`.
    pub(crate) fn to_value_reordered(&self, id: Id) -> Value {
        if !self.meta(id).needs_reorder() {
            return self.to_value(id);
        }
        if Self::is_rec_id(id) {
            return self.record_to_value(id, true);
        }
        match self.term(id) {
            Term::Null => Value::Null,
            Term::Bool(b) => Value::Bool(b),
            Term::Number(n) => Value::Number(n.clone()),
            Term::String(sym) => Value::String(self.name(sym).to_string()),
            Term::Array(items) => {
                Value::Array(items.iter().map(|&i| self.to_value_reordered(i)).collect())
            }
            Term::Object(obj) => {
                let mut map = Map::with_capacity(obj.len());
                for (k, v) in obj.iter() {
                    let val = if k == kw::TYPE && (self.meta(v).flags & F_ARR_NEEDS_REORDER) != 0 {
                        let items = self.as_array(v).unwrap();
                        let mut sorted: Vec<Id> = items.to_vec();
                        sorted.sort_by_key(|&item| self.dag_type_rank(item));
                        Value::Array(
                            sorted
                                .into_iter()
                                .map(|i| self.to_value_reordered(i))
                                .collect(),
                        )
                    } else {
                        self.to_value_reordered(v)
                    };
                    map.insert(self.name(k).to_string(), val);
                }
                Value::Object(map)
            }
        }
    }

    /// Whether two values are equal as `Value`s are: objects whatever their keys' order.
    #[inline]
    pub(crate) fn same(&mut self, a: Id, b: Id) -> bool {
        if a == b {
            return true;
        }
        match (a & TAG_MASK, b & TAG_MASK) {
            (REC_TAG, REC_TAG) => {
                let ra = self.recs[(a & PAYLOAD_MASK) as usize];
                let rb = self.recs[(b & PAYLOAD_MASK) as usize];
                if ra.props_len != rb.props_len
                    || ra.is_nullable() != rb.is_nullable()
                    || (ra.req_kind == REQ_NONE) != (rb.req_kind == REQ_NONE)
                    || ra.req_len() != rb.req_len()
                {
                    return false;
                }
                if ra.props_len == 1 {
                    let (ka, va) = self.rec_props[ra.props_start as usize];
                    let (kb, vb) = self.rec_props[rb.props_start as usize];
                    if ka != kb {
                        return false;
                    }
                    if ra.req_kind == REQ_NONE && rb.req_kind == REQ_NONE {
                        return self.same(va, vb);
                    }
                }
            }
            (STR_TAG, _) | (_, STR_TAG) => return false,
            (IMM_TAG, IMM_TAG) => return false,
            (REC_TAG, IMM_TAG) | (IMM_TAG, REC_TAG) => return false,
            (REC_TAG, ARENA_TAG) => {
                if !self.meta[b as usize].is_record() {
                    return false;
                }
            }
            (ARENA_TAG, REC_TAG) => {
                if !self.meta[a as usize].is_record() {
                    return false;
                }
            }
            (ARENA_TAG, ARENA_TAG) => {
                let ma = self.meta[a as usize];
                let mb = self.meta[b as usize];
                if ma.tag != mb.tag {
                    return false;
                }
                let (sa, ea) = self.term_spans[a as usize];
                let (sb, eb) = self.term_spans[b as usize];
                if (ea - sa) != (eb - sb) {
                    return false;
                }
                if ma.tag == OBJECT as u8 {
                    if ma.base_type_sym != mb.base_type_sym {
                        return false;
                    }
                    // Fast unwrap for `{"type": ..., "items": ...}` array schemas without hashing child trees.
                    if (ea - sa) == 5
                        && ma.type_id != UNSET
                        && ma.items_id != UNSET
                        && mb.type_id != UNSET
                        && mb.items_id != UNSET
                    {
                        return self.same(ma.type_id, mb.type_id)
                            && self.same(ma.items_id, mb.items_id);
                    }
                }
            }
            _ => {}
        }
        let ha = self.canon_hash(a);
        let hb = self.canon_hash(b);
        if ha != hb {
            return false;
        }
        self.same_slow(a, b)
    }

    fn same_slow(&mut self, a: Id, b: Id) -> bool {
        let key = if a < b { (a, b) } else { (b, a) };
        if let Some(&known) = self.same_cache.get(&key) {
            return known;
        }
        let eq = self.same_structural(a, b);
        self.same_cache.insert(key, eq);
        eq
    }

    /// Order-independent comparison of two `[(Sym, Id)]` slices already pushed onto `cmp_a[fa..]` / `cmp_b[fb..]`.
    fn compare_cmp_frames(&mut self, fa: usize, fb: usize) -> bool {
        let len = self.cmp_a.len() - fa;
        if len != self.cmp_b.len() - fb {
            self.cmp_a.truncate(fa);
            self.cmp_b.truncate(fb);
            return false;
        }
        if len == 0 {
            return true;
        }
        if len == 1 {
            let (ka, va) = self.cmp_a[fa];
            let (kb, vb) = self.cmp_b[fb];
            self.cmp_a.truncate(fa);
            self.cmp_b.truncate(fb);
            return ka == kb && self.same(va, vb);
        }
        // Fast path: check if keys already match in order (avoid sort!)
        let mut same_keys = true;
        for i in 0..len {
            if self.cmp_a[fa + i].0 != self.cmp_b[fb + i].0 {
                same_keys = false;
                break;
            }
        }
        if !same_keys {
            self.cmp_a[fa..].sort_unstable_by_key(|&(k, _)| k);
            self.cmp_b[fb..].sort_unstable_by_key(|&(k, _)| k);
        }
        let mut eq = true;
        for i in 0..len {
            let (ka, va) = self.cmp_a[fa + i];
            let (kb, vb) = self.cmp_b[fb + i];
            if ka != kb || !self.same(va, vb) {
                eq = false;
                break;
            }
        }
        self.cmp_a.truncate(fa);
        self.cmp_b.truncate(fb);
        eq
    }

    fn same_rec_rec(&mut self, a: Id, b: Id) -> bool {
        let ra = self.record_term(a);
        let rb = self.record_term(b);
        if ra.is_nullable() != rb.is_nullable()
            || ra.has_required() != rb.has_required()
            || ra.props_len != rb.props_len
            || ra.req_len() != rb.req_len()
        {
            return false;
        }
        let fa = self.cmp_a.len();
        let fb = self.cmp_b.len();
        {
            let rp = &self.rec_props;
            self.cmp_a.extend_from_slice(
                &rp[ra.props_start as usize..(ra.props_start + ra.props_len) as usize],
            );
            self.cmp_b.extend_from_slice(
                &rp[rb.props_start as usize..(rb.props_start + rb.props_len) as usize],
            );
        }
        if !self.compare_cmp_frames(fa, fb) {
            return false;
        }
        if !ra.has_required() || ra.req_len() == 0 {
            return true;
        }
        // Fast path: both `REQ_ALL_SORTED` on proven-equal property key sets => identical sorted required!
        if ra.req_kind == REQ_ALL_SORTED && rb.req_kind == REQ_ALL_SORTED {
            return true;
        }
        let mut req_a = std::mem::take(&mut self.cmp_req_a);
        let mut req_b = std::mem::take(&mut self.cmp_req_b);
        let rfa = req_a.len();
        let rfb = req_b.len();
        self.collect_record_req_syms(ra, &mut req_a);
        self.collect_record_req_syms(rb, &mut req_b);
        let eq = req_a[rfa..] == req_b[rfb..];
        req_a.truncate(rfa);
        req_b.truncate(rfb);
        self.cmp_req_a = req_a;
        self.cmp_req_b = req_b;
        eq
    }

    fn same_rec_obj(&mut self, rec_id: Id, obj_id: Id) -> bool {
        let r = self.record_term(rec_id);
        let expected_keys = if r.has_required() { 3 } else { 2 };
        let (type_v, props_v, req_v) = {
            let raw = if (obj_id & TAG_MASK) == ARENA_TAG {
                let (s, e) = self.term_spans[obj_id as usize];
                let sl = &self.term_pool[s as usize..e as usize];
                if sl[0] != OBJECT {
                    return false;
                }
                &sl[1..]
            } else if let Some(imm) = Self::imm_obj_slice(obj_id) {
                imm
            } else {
                return false;
            };
            if raw.len() != expected_keys * 2 {
                return false;
            }
            let (mut tv, mut pv, mut rv) = (UNSET, UNSET, UNSET);
            for pair in raw.as_chunks::<2>().0 {
                match pair[0] {
                    kw::TYPE => tv = pair[1],
                    kw::PROPERTIES => pv = pair[1],
                    kw::REQUIRED => rv = pair[1],
                    _ => return false,
                }
            }
            if tv == UNSET || pv == UNSET || (r.has_required() && rv == UNSET) {
                return false;
            }
            (tv, pv, rv)
        };
        let expected_type = if r.is_nullable() {
            NULLABLE_ARR_BASE
        } else {
            STR_TAG | kw::OBJECT
        };
        if !self.same(expected_type, type_v) {
            return false;
        }
        // Compare `properties`
        let fa = self.cmp_a.len();
        let fb = self.cmp_b.len();
        {
            let rp = &self.rec_props;
            self.cmp_a.extend_from_slice(
                &rp[r.props_start as usize..(r.props_start + r.props_len) as usize],
            );
            let obj_props = if (props_v & TAG_MASK) == ARENA_TAG {
                let (s, e) = self.term_spans[props_v as usize];
                let sl = &self.term_pool[s as usize..e as usize];
                if sl[0] != OBJECT {
                    self.cmp_a.truncate(fa);
                    return false;
                }
                &sl[1..]
            } else if let Some(imm) = Self::imm_obj_slice(props_v) {
                imm
            } else {
                self.cmp_a.truncate(fa);
                return false;
            };
            self.cmp_b
                .extend(obj_props.as_chunks::<2>().0.iter().map(|p| (p[0], p[1])));
        }
        if !self.compare_cmp_frames(fa, fb) {
            return false;
        }
        if !r.has_required() {
            return true;
        }
        // Compare exact ordered `required` string array
        let Some(arr) = self.as_array(req_v) else {
            return false;
        };
        if arr.len() != r.req_len() {
            return false;
        }
        let mut req_a = std::mem::take(&mut self.cmp_req_a);
        let rfa = req_a.len();
        self.collect_record_req_syms(r, &mut req_a);
        let eq = {
            let arr = self.as_array(req_v).unwrap();
            arr.iter()
                .zip(req_a[rfa..].iter())
                .all(|(&id, &sym)| id == (STR_TAG | sym))
        };
        req_a.truncate(rfa);
        self.cmp_req_a = req_a;
        eq
    }

    fn same_structural(&mut self, a: Id, b: Id) -> bool {
        let a_rec = Self::is_rec_id(a);
        let b_rec = Self::is_rec_id(b);
        if a_rec && b_rec {
            return self.same_rec_rec(a, b);
        }
        if a_rec {
            return self.same_rec_obj(a, b);
        }
        if b_rec {
            return self.same_rec_obj(b, a);
        }
        let ma = self.meta(a);
        let mb = self.meta(b);
        if ma.tag != mb.tag {
            return false;
        }
        match ma.tag as u32 {
            NULL | FALSE | TRUE | STRING => false,
            NUMBER => {
                let ia = self.arena_slice(a)[1] as usize;
                let ib = self.arena_slice(b)[1] as usize;
                self.number_canon[ia] == self.number_canon[ib]
            }
            ARRAY => {
                let (sa, ea, sb, eb) = match (a & TAG_MASK, b & TAG_MASK) {
                    (ARENA_TAG, ARENA_TAG) => {
                        let (sa, ea) = self.term_spans[a as usize];
                        let (sb, eb) = self.term_spans[b as usize];
                        if ea - sa != eb - sb {
                            return false;
                        }
                        (sa as usize + 1, ea as usize, sb as usize + 1, eb as usize)
                    }
                    _ => {
                        let aa = self.as_array(a).unwrap().to_vec();
                        let bb = self.as_array(b).unwrap().to_vec();
                        if aa.len() != bb.len() {
                            return false;
                        }
                        for (x, y) in aa.into_iter().zip(bb) {
                            if !self.same(x, y) {
                                return false;
                            }
                        }
                        return true;
                    }
                };
                let len = ea - sa;
                for i in 0..len {
                    let xa = self.term_pool[sa + i];
                    let xb = self.term_pool[sb + i];
                    if !self.same(xa, xb) {
                        return false;
                    }
                }
                let _ = eb;
                true
            }
            _ => {
                let fa = self.cmp_a.len();
                let fb = self.cmp_b.len();
                {
                    let pool = &self.term_pool;
                    let spans = &self.term_spans;
                    let get_raw = |id: Id| -> Option<&[u32]> {
                        if (id & TAG_MASK) == ARENA_TAG {
                            let (s, e) = spans[id as usize];
                            let sl = &pool[s as usize..e as usize];
                            (sl[0] == OBJECT).then_some(&sl[1..])
                        } else {
                            Self::imm_obj_slice(id)
                        }
                    };
                    let Some(ra) = get_raw(a) else {
                        return false;
                    };
                    let Some(rb) = get_raw(b) else {
                        return false;
                    };
                    if ra.len() != rb.len() {
                        return false;
                    }
                    self.cmp_a
                        .extend(ra.as_chunks::<2>().0.iter().map(|p| (p[0], p[1])));
                    self.cmp_b
                        .extend(rb.as_chunks::<2>().0.iter().map(|p| (p[0], p[1])));
                }
                self.compare_cmp_frames(fa, fb)
            }
        }
    }
}

/// An object being built, with `Map`'s insertion semantics: a key inserted again keeps its
/// place, and a key removed shifts the later ones.
#[derive(Clone, Default)]
pub(crate) struct ObjBuf(pub(crate) Vec<(Sym, Id)>);

impl ObjBuf {
    pub(crate) fn of(obj: Obj<'_>) -> Self {
        ObjBuf(obj.to_vec())
    }

    pub(crate) fn get(&self, key: Sym) -> Option<Id> {
        self.0.iter().find(|(k, _)| *k == key).map(|&(_, v)| v)
    }

    pub(crate) fn contains(&self, key: Sym) -> bool {
        self.0.iter().any(|(k, _)| *k == key)
    }

    pub(crate) fn insert(&mut self, key: Sym, value: Id) {
        match self.0.iter_mut().find(|(k, _)| *k == key) {
            Some(entry) => entry.1 = value,
            None => self.0.push((key, value)),
        }
    }

    pub(crate) fn shift_remove(&mut self, key: Sym) {
        if let Some(at) = self.0.iter().position(|(k, _)| *k == key) {
            self.0.remove(at);
        }
    }

    pub(crate) fn build(&self, dag: &mut Dag) -> Id {
        dag.object(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn record_term_equivalence_and_nullability() {
        let mut dag = Dag::new();
        let kb = dag.sym("b");
        let ka = dag.sym("a");
        let s_str = dag.typed(kw::STRING);
        let s_int = dag.typed(kw::INTEGER);

        let start = dag.entries.len();
        dag.entries.push((kb, s_str));
        dag.entries.push((ka, s_int));
        let rec = dag.intern_record_from_entries(start, REQ_ALL_SORTED, 0, 0, 1, false);
        assert!(Dag::is_rec_id(rec));

        // Exact key order preserved (`key_order = 1` => [properties, required, type])
        // and required sorted alphabetically (`["a", "b"]`) on emit!
        let v_rec = dag.to_value(rec);
        assert_eq!(
            v_rec.to_string(),
            r#"{"properties":{"b":{"type":"string"},"a":{"type":"integer"}},"required":["a","b"],"type":"object"}"#
        );

        // Generic arena object with different key order & exact required matches `same()`
        let gen = dag.intern_value(&json!({
            "type": "object",
            "properties": {"a": {"type": "integer"}, "b": {"type": "string"}},
            "required": ["a", "b"]
        }));
        let h_rec = dag.canon_hash(rec);
        let h_gen = dag.canon_hash(gen);
        assert_eq!(h_rec, h_gen);
        assert!(dag.same(rec, gen));
        assert!(dag.same(gen, rec));

        // Reversed required order must NOT match `same()` even though multiset hashes match!
        let gen_rev = dag.intern_value(&json!({
            "type": "object",
            "properties": {"a": {"type": "integer"}, "b": {"type": "string"}},
            "required": ["b", "a"]
        }));
        let h_rec2 = dag.canon_hash(rec);
        let h_rev = dag.canon_hash(gen_rev);
        assert_eq!(h_rec2, h_rev);
        assert!(!dag.same(rec, gen_rev));
        assert!(!dag.same(gen_rev, rec));

        // O(1) nullability twin round-trips identically
        let nrec = dag.try_make_nullable_record(rec).unwrap();
        assert_ne!(nrec, rec);
        assert_eq!(dag.try_non_null_record(nrec), Some(rec));
        let gen_null = dag.intern_value(&json!({
            "type": ["null", "object"],
            "properties": {"b": {"type": "string"}, "a": {"type": "integer"}},
            "required": ["a", "b"]
        }));
        assert!(dag.same(nrec, gen_null));
    }
}
