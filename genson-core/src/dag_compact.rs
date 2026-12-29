//! Representation R1 (`dag-compact`): lazy-sized tagged-immediate flat DAG with
//! lean metadata, 64-bit order-independent structural equivalence hashes,
//! shadow-term-free `same()`, and 8-byte prefix-keyed symbol ordering.
//!
//! Zero `unsafe` code; preserves `record_avro.rs` compatibility untouched.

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

/// Top-2-bit tag masks for immediate IDs (arena IDs occupy `0..TAG_MASK_LIMIT`).
const TAG_MASK: u32 = 0xC000_0000;
const PAYLOAD_MASK: u32 = 0x3FFF_FFFF;
const ARENA_TAG: u32 = 0x0000_0000;
const STR_TAG: u32 = 0x4000_0000;
const IMM_TAG: u32 = 0x8000_0000;

/// Maximum arena `Id` or `Sym` payload (fits in 30 bits).
const MAX_PAYLOAD: usize = 0x3FFF_FFFE;

/// Fixed immediate IDs (`IMM_TAG | code`).
const ID_NULL: Id = IMM_TAG | 0;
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

/// `TermMeta::flags` bit masks (lean: no dead Avro-only fields).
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

/// Static precomputed `TermMeta` for immediate constants.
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

/// A value as read from a `Dag`.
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
        8 => if b == b"required" { Some(kw::REQUIRED) } else { None },
        9 => if b == b"namespace" { Some(kw::NAMESPACE) } else { None },
        10 => if b == b"properties" { Some(kw::PROPERTIES) } else { None },
        17 => if b == b"patternProperties" { Some(kw::PATTERN_PROPERTIES) } else { None },
        20 => if b == b"additionalProperties" { Some(kw::ADDITIONAL_PROPERTIES) } else { None },
        _ => None,
    }
}

/// First 8 bytes of `s`, zero-padded on the right, as big-endian `u64`.
/// Theorem (PO-3.2): `prefix(a) < prefix(b) ==> a < b` for all UTF-8 slices including NULs.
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
const fn mix_kv(k: Sym, vh: u64) -> u64 {
    splitmix64(((k as u64).wrapping_mul(0x517c_c1b7_2722_0a95)) ^ vh)
}

#[inline(always)]
const fn canon_hash_str(sym: Sym) -> u64 {
    splitmix64(0x4000_0000_0000_0000u64 ^ (sym as u64))
}

#[inline(always)]
const fn canon_hash_arr2(a: u64, b: u64) -> u64 {
    let mut h = splitmix64(0x5000_0000_0000_0002u64);
    h = splitmix64(h ^ a);
    splitmix64(h ^ b)
}

#[inline(always)]
const fn canon_hash_obj1(k: Sym, vh: u64) -> u64 {
    let sum = mix_kv(k, vh);
    splitmix64(0x6000_0000_0000_0001u64 ^ sum)
}

const HASH_NULL: u64 = splitmix64(0x1000_0000_0000_0000);
const HASH_FALSE: u64 = splitmix64(0x1000_0000_0000_0001);
const HASH_TRUE: u64 = splitmix64(0x1000_0000_0000_0002);
const HASH_EMPTY_OBJ: u64 = splitmix64(0x6000_0000_0000_0000);
const HASH_EMPTY_ARR: u64 = splitmix64(0x5000_0000_0000_0000);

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
    canon_hash_arr2(canon_hash_str(kw::NULL), canon_hash_str(kw::OBJECT)),
    canon_hash_arr2(canon_hash_str(kw::NULL), canon_hash_str(kw::ARRAY)),
    canon_hash_arr2(canon_hash_str(kw::NULL), canon_hash_str(kw::STRING)),
    canon_hash_arr2(canon_hash_str(kw::NULL), canon_hash_str(kw::NUMBER)),
    canon_hash_arr2(canon_hash_str(kw::NULL), canon_hash_str(kw::INTEGER)),
    canon_hash_arr2(canon_hash_str(kw::NULL), canon_hash_str(kw::BOOLEAN)),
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
fn hash_bytes32(bytes: &[u8]) -> u32 {
    let mut h = rustc_hash::FxHasher::default();
    h.write(bytes);
    let v = h.finish();
    (v ^ (v >> 32)) as u32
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

/// Hash-consed compact JSON DAG (`R1`: `dag-compact`).
/// Starts with ZERO heap allocations (`Dag::new()` allocates 0 bytes).
pub(crate) struct Dag {
    /// Flat term arena for compound arena IDs (`0..term_spans.len()`).
    term_pool: Vec<u32>,
    /// `(start, end)` into `term_pool` for each arena `Id`.
    term_spans: Vec<(u32, u32)>,
    /// Open-addressed power-of-2 buckets storing `(hash32, id)` (`id == UNSET` => empty).
    term_buckets: Vec<(u32, u32)>,
    /// Lean metadata per arena `Id`.
    meta: Vec<TermMeta>,
    /// 64-bit order-independent structural equivalence hash per arena `Id`.
    canon_hashes: Vec<u64>,
    /// Dynamic non-keyword string arena (`sym >= kw::COUNT`).
    sym_buf: String,
    /// `(start, end)` into `sym_buf` for dynamic symbols `idx = sym - kw::COUNT`.
    sym_spans: Vec<(u32, u32)>,
    /// Cached 8-byte big-endian prefixes for dynamic symbols (`idx = sym - kw::COUNT`).
    sym_prefixes: Vec<u64>,
    /// Open-addressed power-of-2 buckets storing `(hash32, sym)` (`sym == UNSET` => empty).
    sym_buckets: Vec<(u32, u32)>,
    /// Numeric literals (rare in schemas) and their canonical first-equal index.
    numbers: Vec<Number>,
    number_canon: Vec<u32>,
    number_ids: FxHashMap<String, u32>,
    /// Memo cache for `same_slow` on rare hash-matching `a != b` pairs.
    same_cache: FxHashMap<(Id, Id), bool>,
    /// Stack-framed object entries (`object_from`).
    pub(crate) entries: Vec<(Sym, Id)>,
    /// Stack-framed array items (`array_from`).
    pub(crate) items: Vec<Id>,
    /// Reusable interning buffer.
    scratch: Vec<u32>,
    /// Reusable buffer for prefix-keyed `required` sorting in `F1`.
    pub(crate) req_sort_scratch: Vec<(u64, Sym)>,
    /// Reusable buffers for exact canonical comparison in `same_slow`.
    cmp_a: Vec<(Sym, Id)>,
    cmp_b: Vec<(Sym, Id)>,
}

impl Default for Dag {
    fn default() -> Self {
        Self::new()
    }
}

impl Dag {
    /// Zero-allocation constructor: static keywords and immediate IDs require no heap work.
    pub(crate) fn new() -> Self {
        Dag {
            term_pool: Vec::new(),
            term_spans: Vec::new(),
            term_buckets: Vec::new(),
            meta: Vec::new(),
            canon_hashes: Vec::new(),
            sym_buf: String::new(),
            sym_spans: Vec::new(),
            sym_prefixes: Vec::new(),
            sym_buckets: Vec::new(),
            numbers: Vec::new(),
            number_canon: Vec::new(),
            number_ids: FxHashMap::default(),
            same_cache: FxHashMap::default(),
            entries: Vec::new(),
            items: Vec::new(),
            scratch: Vec::new(),
            req_sort_scratch: Vec::new(),
            cmp_a: Vec::new(),
            cmp_b: Vec::new(),
        }
    }

    #[inline(always)]
    pub(crate) fn num_syms(&self) -> usize {
        kw::COUNT + self.sym_spans.len()
    }

    #[inline(always)]
    pub(crate) fn empty_object(&self) -> Id {
        ID_EMPTY_OBJ
    }

    #[inline(always)]
    pub(crate) fn str_null(&self) -> Id {
        STR_TAG | kw::NULL
    }

    #[inline(always)]
    pub(crate) fn is_arena_id(id: Id) -> bool {
        (id & TAG_MASK) == ARENA_TAG
    }

    /// O(1) `non_null` for non-arena (immediate) IDs; returns `None` for arena IDs.
    #[inline(always)]
    pub(crate) fn try_non_null_imm(id: Id) -> Option<Id> {
        if (id & TAG_MASK) == ARENA_TAG {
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

    /// O(1) `make_nullable` for non-arena standard typed/nullable immediate IDs; returns `None` otherwise.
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

    #[inline(always)]
    pub(crate) fn meta(&self, id: Id) -> TermMeta {
        match id & TAG_MASK {
            ARENA_TAG => self.meta[id as usize],
            STR_TAG => META_STR,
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

    #[inline(always)]
    pub(crate) fn canon_hash(&self, id: Id) -> u64 {
        match id & TAG_MASK {
            ARENA_TAG => self.canon_hashes[id as usize],
            STR_TAG => canon_hash_str(id & PAYLOAD_MASK),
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
        let h = hash_bytes32(b);
        let mask = self.sym_buckets.len() - 1;
        let mut slot = (h as usize) & mask;
        loop {
            let (eh, existing) = self.sym_buckets[slot];
            if existing == UNSET {
                return None;
            }
            if eh == h {
                let (st, en) = self.sym_spans[(existing as usize) - kw::COUNT];
                if &self.sym_buf.as_bytes()[st as usize..en as usize] == b {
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
        if self.sym_spans.len() * 2 >= self.sym_buckets.len() {
            self.grow_sym_buckets();
        }
        let b = s.as_bytes();
        let h = hash_bytes32(b);
        let mask = self.sym_buckets.len() - 1;
        let mut slot = (h as usize) & mask;
        loop {
            let (eh, existing) = self.sym_buckets[slot];
            if existing == UNSET {
                let sym = arena_id(kw::COUNT + self.sym_spans.len());
                let start = self.sym_buf.len();
                let end = span_end(start, b.len());
                self.sym_buf.push_str(s);
                self.sym_spans.push((start as u32, end));
                self.sym_prefixes.push(bytes_prefix_u64(b));
                self.sym_buckets[slot] = (h, sym);
                return sym;
            }
            if eh == h {
                let (st, en) = self.sym_spans[(existing as usize) - kw::COUNT];
                if &self.sym_buf.as_bytes()[st as usize..en as usize] == b {
                    return existing;
                }
            }
            slot = (slot + 1) & mask;
        }
    }

    /// The string of a symbol.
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

    /// Raw UTF-8 bytes of a symbol (no char-boundary check).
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

    /// Cached 8-byte big-endian prefix of a symbol for register-speed sorting.
    #[inline(always)]
    pub(crate) fn sym_prefix(&self, sym: Sym) -> u64 {
        let idx = sym as usize;
        if idx < kw::COUNT {
            KW_PREFIXES[idx]
        } else {
            self.sym_prefixes[idx - kw::COUNT]
        }
    }

    /// Exact tie-breaker when two symbols have equal 8-byte prefixes (PO-3.2).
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

    /// Compute lean `TermMeta` and 64-bit order-independent `canon_hash` in a single pass.
    fn compute_meta_and_hash(&self, slice: &[u32]) -> (TermMeta, u64) {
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
        let chash = match tag {
            NUMBER => {
                let first = self.number_canon[slice[1] as usize];
                splitmix64(0x3000_0000_0000_0000u64 ^ (first as u64))
            }
            ARRAY => {
                let items = &slice[1..];
                let mut contains_ao = false;
                let mut needs_reord = false;
                let mut has_null = false;
                let mut h = splitmix64(0x5000_0000_0000_0000u64 ^ (items.len() as u64));
                for &item in items {
                    h = splitmix64(h ^ self.canon_hash(item));
                    if (item & TAG_MASK) == ARENA_TAG {
                        let cf = self.meta[item as usize].flags;
                        contains_ao |= (cf & F_CONTAINS_ANYOF) != 0;
                        needs_reord |= (cf & F_NEEDS_REORDER) != 0;
                    } else if item == (STR_TAG | kw::NULL) {
                        has_null = true;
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
                h
            }
            _ => {
                // OBJECT (non-empty; empty object is immediate ID_EMPTY_OBJ)
                let pairs = slice[1..].as_chunks::<2>().0;
                let mut contains_ao = false;
                let mut needs_reord = false;
                let mut sum: u64 = 0;
                for &[k, v] in pairs {
                    sum = sum.wrapping_add(mix_kv(k, self.canon_hash(v)));
                    if (v & TAG_MASK) == ARENA_TAG {
                        let vf = self.meta[v as usize].flags;
                        contains_ao |= (vf & F_CONTAINS_ANYOF) != 0;
                        needs_reord |= (vf & F_NEEDS_REORDER) != 0;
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
                splitmix64((0x6000_0000_0000_0000u64 ^ (pairs.len() as u64)) ^ sum)
            }
        };
        (m, chash)
    }

    /// Check if `self.scratch` matches an immediate tagged ID (injective with all constructors).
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
                let (meta, chash) = self.compute_meta_and_hash(&self.scratch);
                let start = self.term_pool.len();
                let end = span_end(start, self.scratch.len());
                self.term_pool.extend_from_slice(&self.scratch);
                self.term_spans.push((start as u32, end));
                self.term_buckets[slot] = (h, id);
                self.meta.push(meta);
                self.canon_hashes.push(chash);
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
        if b { ID_TRUE } else { ID_FALSE }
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

    /// `{"type": t}`
    #[inline]
    pub(crate) fn typed(&mut self, t: Sym) -> Id {
        if is_std_type_sym(t) {
            return TYPED_BASE + (t - kw::NULL);
        }
        let t_id = STR_TAG | t;
        self.object(&[(kw::TYPE, t_id)])
    }

    /// The object of the entries pushed since `start`, which are taken off.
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

    /// The array of the items pushed since `start`, which are taken off.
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

    /// The string items pushed since `start` sorted by their strings, as `str`s sort.
    #[allow(dead_code)]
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

    /// Static entry slice for immediate object IDs (zero borrow of `self`).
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

    /// Replace `key` in-place (or append if absent) on an object `Id` directly in `scratch`.
    pub(crate) fn with_key_direct(&mut self, schema: Id, key: Sym, value: Id) -> Id {
        if key == kw::TYPE {
            if (TYPED_BASE..TYPED_BASE + 7).contains(&schema)
                || (NULLABLE_TYPED_BASE..NULLABLE_TYPED_BASE + 6).contains(&schema)
            {
                return self.object(&[(kw::TYPE, value)]);
            }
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

    /// The value an id names.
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
        match self.term(id) {
            Term::Object(obj) => Some(obj),
            _ => None,
        }
    }

    #[inline(always)]
    pub(crate) fn as_array(&self, id: Id) -> Option<&[Id]> {
        match self.term(id) {
            Term::Array(items) => Some(items),
            _ => None,
        }
    }

    #[inline(always)]
    pub(crate) fn as_sym(&self, id: Id) -> Option<Sym> {
        ((id & TAG_MASK) == STR_TAG).then_some(id & PAYLOAD_MASK)
    }

    /// Whether a value is the string `sym`.
    #[inline(always)]
    pub(crate) fn is_sym(&self, id: Id, sym: Sym) -> bool {
        id == (STR_TAG | sym)
    }

    /// An object's value for a key, as `Value::get` (none for anything but an object).
    #[inline]
    pub(crate) fn get(&self, id: Id, key: Sym) -> Option<Id> {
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

    /// The `Value` an id names (unreordered, matching `Dag::to_value`).
    pub(crate) fn to_value(&self, id: Id) -> Value {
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
                    let val = if k == kw::TYPE
                        && (self.meta(v).flags & F_ARR_NEEDS_REORDER) != 0
                    {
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
    /// Fast O(1) rejection via `canon_hash`; exact shadow-term-free comparison on match (PO-2).
    #[inline]
    pub(crate) fn same(&mut self, a: Id, b: Id) -> bool {
        if a == b {
            return true;
        }
        if self.canon_hash(a) != self.canon_hash(b) {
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

    fn same_structural(&mut self, a: Id, b: Id) -> bool {
        let ma = self.meta(a);
        let mb = self.meta(b);
        if ma.tag != mb.tag {
            return false;
        }
        match ma.tag as u32 {
            NULL | FALSE | TRUE | STRING => false, // already checked a != b, and these are unique
            NUMBER => {
                let ia = self.arena_slice(a)[1] as usize;
                let ib = self.arena_slice(b)[1] as usize;
                self.number_canon[ia] == self.number_canon[ib]
            }
            ARRAY => {
                // Both must be arena arrays (or an immediate nullable array vs arena array)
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
                // OBJECT: exact order-independent comparison using stack-framed `cmp_a`/`cmp_b`.
                // Sorting by `Sym` preserves exact multiset semantics even for duplicate keys.
                let frame_a = self.cmp_a.len();
                let frame_b = self.cmp_b.len();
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
                let len_a = self.cmp_a.len() - frame_a;
                if len_a == 1 {
                    let (ka, va) = self.cmp_a[frame_a];
                    let (kb, vb) = self.cmp_b[frame_b];
                    self.cmp_a.truncate(frame_a);
                    self.cmp_b.truncate(frame_b);
                    return ka == kb && self.same(va, vb);
                }
                self.cmp_a[frame_a..].sort_unstable_by_key(|&(k, _)| k);
                self.cmp_b[frame_b..].sort_unstable_by_key(|&(k, _)| k);
                let mut eq = true;
                for i in 0..len_a {
                    let (ka, va) = self.cmp_a[frame_a + i];
                    let (kb, vb) = self.cmp_b[frame_b + i];
                    if ka != kb || !self.same(va, vb) {
                        eq = false;
                        break;
                    }
                }
                self.cmp_a.truncate(frame_a);
                self.cmp_b.truncate(frame_b);
                eq
            }
        }
    }

    #[cfg(feature = "finalise-bench")]
    pub(crate) fn stats(&self) -> (usize, usize, usize, usize) {
        (
            self.term_spans.len(),
            self.num_syms(),
            0,
            self.same_cache.len(),
        )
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

    /// `Map::insert`: in place when the key is there, else at the end.
    pub(crate) fn insert(&mut self, key: Sym, value: Id) {
        match self.0.iter_mut().find(|(k, _)| *k == key) {
            Some(entry) => entry.1 = value,
            None => self.0.push((key, value)),
        }
    }

    /// `Map::shift_remove`.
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
    fn arena_limits_and_prefixes() {
        assert_eq!(arena_id(MAX_PAYLOAD), MAX_PAYLOAD as u32);
        assert!(std::panic::catch_unwind(|| arena_id(MAX_PAYLOAD + 1)).is_err());
        let max = u32::MAX as usize;
        assert_eq!(span_end(max - 1, 1), u32::MAX);
        assert!(std::panic::catch_unwind(|| span_end(max, 1)).is_err());

        // Prefix ordering theorem including embedded NULs and >8 byte strings
        let mut dag = Dag::new();
        let samples = [
            "", "\0", "\0a", "a", "a\0", "a\0\0", "a\0b", "aa", "abcdefgh", "abcdefghi",
            "abcdefgh\0", "type", "properties", "required", "P31", "P279", "é", "中",
        ];
        let mut syms: Vec<Sym> = samples.iter().map(|s| dag.sym(s)).collect();
        syms.sort_unstable_by(|&a, &b| {
            dag.sym_prefix(a)
                .cmp(&dag.sym_prefix(b))
                .then_with(|| dag.cmp_sym_tiebreak(a, b))
        });
        let got: Vec<&str> = syms.iter().map(|&s| dag.name(s)).collect();
        let mut expected = samples.to_vec();
        expected.sort_unstable();
        assert_eq!(got, expected);
    }

    #[test]
    fn round_trip_and_order_independent_same() {
        let mut dag = Dag::new();
        let v1 = json!({"b": [1, 2.5, -3, "x", null, true], "a": {"c": {}}, "d": []});
        let v2 = json!({"a": {"c": {}}, "d": [], "b": [1, 2.5, -3, "x", null, true]});
        let id1 = dag.intern_value(&v1);
        let id2 = dag.intern_value(&v2);
        assert_eq!(dag.to_value(id1).to_string(), v1.to_string());
        assert_ne!(id1, id2);
        assert!(dag.same(id1, id2));
        // Standard typed & nullable immediates match intern_value identically
        let s1 = dag.typed(kw::STRING);
        let s2 = dag.intern_value(&json!({"type": "string"}));
        assert_eq!(s1, s2);
        let n1 = dag.intern_value(&json!({"type": ["null", "string"]}));
        assert_eq!(n1, NULLABLE_TYPED_BASE + (kw::STRING - kw::OBJECT));
        let n2 = dag.intern_value(&json!({"type": ["null", "string"]}));
        let n3 = dag.intern_value(&json!({"type": ["string", "null"]}));
        assert!(dag.same(n1, n2));
        assert!(!dag.same(n1, n3));
    }
}
