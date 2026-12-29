//! Flat-arena typed-metadata hash-consed DAG (`compile-typed-dag` — Candidate C1).
//!
//! Preserves the exact semantics and `pub(crate)` interface of `crate::dag::Dag`, while:
//! - storing all terms in one contiguous `Vec<u32>` pool (`0` per-term `Box<[u32]>` allocs),
//! - storing all symbol strings in one contiguous `String` arena (`0` per-symbol `Box<str>` allocs),
//! - using safe open-addressed power-of-2 hash tables (`FxHasher`) for terms and symbols,
//! - eliminating unused `FxHashMap<Sym, Id>` indexes on `properties` objects (`7,539 -> 0`),
//! - precomputing O(1) `TermMeta` flags at intern time (`base_type`, `nullable_inner`,
//!   `CONTAINS_ANYOF`, `IS_CANONICAL`, `NEEDS_REORDER`, `SUBTREE_EXOTIC`, `EXCEEDS_AVROTIZE_DEPTH`),
//! - fusing `reorder_unions` into `to_value_reordered`.

use rustc_hash::FxHashMap;
use serde_json::{Map, Number, Value};
use std::hash::Hasher;

// IDs reserve u32::MAX for UNSET. Fail before mutating the arena.
// The public inference panic boundary translates capacity failures to Err.
#[inline]
pub(crate) fn arena_id(index: usize) -> u32 {
    assert!(index < UNSET as usize, "schema arena exhausted");
    index as u32
}

#[inline]
fn span_end(start: usize, len: usize) -> u32 {
    start
        .checked_add(len)
        .and_then(|n| n.try_into().ok())
        .expect("schema span overflow")
}

#[test]
fn arena_limits() {
    let max = u32::MAX as usize;
    assert_eq!(arena_id(max - 1), u32::MAX - 1);
    assert!(std::panic::catch_unwind(|| arena_id(max)).is_err());
    assert_eq!(span_end(max - 1, 1), u32::MAX);
    assert!(std::panic::catch_unwind(|| span_end(max, 1)).is_err());
}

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

/// `TermMeta::flags` bit masks.
pub(crate) const F_IS_CANONICAL: u32 = 1 << 0;
pub(crate) const F_CONTAINS_ANYOF: u32 = 1 << 1;
pub(crate) const F_IS_EMPTY_OBJ: u32 = 1 << 2;
pub(crate) const F_IS_NULL_SCHEMA: u32 = 1 << 3;
pub(crate) const F_IS_RECORD: u32 = 1 << 4;
pub(crate) const F_IS_MAP: u32 = 1 << 5;
pub(crate) const F_IS_EMPTY_RECORD: u32 = 1 << 6;
pub(crate) const F_IS_SCALAR: u32 = 1 << 7;
pub(crate) const F_IS_ARRAY: u32 = 1 << 8;
pub(crate) const F_IS_NULLABLE_WRAPPER: u32 = 1 << 9;
pub(crate) const F_TYPE_ARR_HAS_NULL: u32 = 1 << 10;
pub(crate) const F_ARR_NEEDS_REORDER: u32 = 1 << 11;
pub(crate) const F_NEEDS_REORDER: u32 = 1 << 12;
pub(crate) const F_SUBTREE_EXOTIC: u32 = 1 << 13;
pub(crate) const F_VALUES_EXOTIC: u32 = 1 << 14;
pub(crate) const F_EXCEEDS_AVROTIZE_DEPTH: u32 = 1 << 15;
pub(crate) const F_VALUES_DEPTH_EXCEEDED: u32 = 1 << 16;

/// Immutable metadata computed once per interned term.
#[derive(Clone, Copy)]
pub(crate) struct TermMeta {
    pub(crate) tag: u8,
    pub(crate) max_non_rec_depth: u8,
    pub(crate) max_val_depth: u8,
    pub(crate) _pad: u8,
    pub(crate) flags: u32,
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
    pub(crate) fn is_canonical(self) -> bool {
        (self.flags & F_IS_CANONICAL) != 0
    }
    #[inline(always)]
    pub(crate) fn contains_anyof(self) -> bool {
        (self.flags & F_CONTAINS_ANYOF) != 0
    }
    #[inline(always)]
    pub(crate) fn is_empty_obj(self) -> bool {
        (self.flags & F_IS_EMPTY_OBJ) != 0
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
    pub(crate) fn can_direct_avro(self) -> bool {
        self.tag == OBJECT as u8
            && (self.flags & (F_SUBTREE_EXOTIC | F_EXCEEDS_AVROTIZE_DEPTH)) == 0
    }
}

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
    pub(crate) fn raw(self) -> &'a [u32] {
        self.0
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

/// The keywords and type names schemas are read by, interned first by every `Dag`.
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
fn hash_bytes(bytes: &[u8]) -> u64 {
    let mut h = rustc_hash::FxHasher::default();
    h.write(bytes);
    h.finish()
}

#[inline(always)]
fn hash_u32_slice(slice: &[u32]) -> u64 {
    let mut h = rustc_hash::FxHasher::default();
    for &w in slice {
        h.write_u32(w);
    }
    h.finish()
}

#[inline(always)]
fn type_str_rank(s: &str) -> usize {
    crate::schema::type_string_rank(s)
}

#[inline(always)]
fn is_std_type_sym(sym: Sym) -> bool {
    matches!(
        sym,
        kw::NULL | kw::OBJECT | kw::ARRAY | kw::STRING | kw::NUMBER | kw::INTEGER | kw::BOOLEAN
    )
}

#[inline(always)]
fn is_scalar_sym(sym: Sym) -> bool {
    matches!(sym, kw::STRING | kw::NUMBER | kw::INTEGER | kw::BOOLEAN)
}

/// Hash-consed JSON values stored in flat arenas with intern-time `TermMeta`.
pub(crate) struct Dag {
    /// Flat term arena: all `[tag, payload...]` slices back-to-back.
    term_pool: Vec<u32>,
    /// `(start, end)` into `term_pool` for each `Id`.
    term_spans: Vec<(u32, u32)>,
    /// Open-addressed power-of-2 table mapping term slice hash -> `Id` (`UNSET` = empty).
    term_buckets: Vec<u32>,
    /// Packed immutable metadata per `Id`.
    meta: Vec<TermMeta>,
    /// Flat string arena: all interned strings back-to-back.
    sym_buf: String,
    // avrotize resolves definition pointers even in Avro field names.
    #[cfg(feature = "compile-direct-avro")]
    pub(crate) has_definition_pointer: bool,
    /// `(start, end)` into `sym_buf` for each `Sym`.
    sym_spans: Vec<(u32, u32)>,
    /// Open-addressed power-of-2 table mapping string hash -> `Sym` (`UNSET` = empty).
    sym_buckets: Vec<u32>,
    numbers: Vec<Number>,
    number_ids: FxHashMap<String, u32>,
    /// Each value with its objects' keys sorted (`UNSET` where not yet computed).
    canonical: Vec<Id>,
    /// Each symbol's string value, and `{"type": <symbol>}` (`UNSET` where not yet made).
    strings: Vec<Id>,
    typed: Vec<Id>,
    /// Pre-interned `dag.string(kw::NULL)` for fast checks.
    str_null_id: Id,
    /// Pre-interned `{}` empty object `Id`.
    empty_obj_id: Id,
    /// The entries of the objects being built, innermost last (`object_from`).
    pub(crate) entries: Vec<(Sym, Id)>,
    /// The items of the arrays being built, innermost last (`array_from`).
    pub(crate) items: Vec<Id>,
    scratch: Vec<u32>,
    /// Reusable buffer for sorting `(Sym, Id)` entries in `canonical`.
    canon_scratch: Vec<(Sym, Id)>,
}

impl Default for Dag {
    fn default() -> Self {
        Self::new()
    }
}

impl Dag {
    pub(crate) fn new() -> Self {
        let mut dag = Dag {
            term_pool: Vec::with_capacity(2048),
            term_spans: Vec::with_capacity(256),
            term_buckets: vec![UNSET; 512],
            meta: Vec::with_capacity(256),
            sym_buf: String::with_capacity(1024),
            #[cfg(feature = "compile-direct-avro")]
            has_definition_pointer: false,
            sym_spans: Vec::with_capacity(64),
            sym_buckets: vec![UNSET; 128],
            numbers: Vec::new(),
            number_ids: FxHashMap::default(),
            canonical: Vec::with_capacity(256),
            strings: Vec::with_capacity(64),
            typed: Vec::with_capacity(24),
            str_null_id: UNSET,
            empty_obj_id: UNSET,
            entries: Vec::with_capacity(64),
            items: Vec::with_capacity(64),
            scratch: Vec::with_capacity(64),
            canon_scratch: Vec::with_capacity(32),
        };
        for word in kw::WORDS {
            dag.sym(word);
        }
        // Pre-intern `string(kw::NULL)` first so `str_null_id` is valid for all later terms.
        dag.str_null_id = dag.string(kw::NULL);
        // Pre-intern `{}` and standard keyword strings + typed objects.
        dag.empty_obj_id = dag.object(&[]);
        for s in [
            kw::OBJECT,
            kw::ARRAY,
            kw::STRING,
            kw::NUMBER,
            kw::INTEGER,
            kw::BOOLEAN,
            kw::EMPTY,
        ] {
            dag.string(s);
        }
        for s in [
            kw::NULL,
            kw::OBJECT,
            kw::ARRAY,
            kw::STRING,
            kw::NUMBER,
            kw::INTEGER,
            kw::BOOLEAN,
        ] {
            dag.typed(s);
        }
        dag
    }

    #[inline(always)]
    pub(crate) fn num_terms(&self) -> usize {
        self.term_spans.len()
    }

    #[inline(always)]
    pub(crate) fn meta(&self, id: Id) -> TermMeta {
        self.meta[id as usize]
    }

    #[inline(always)]
    pub(crate) fn empty_object(&self) -> Id {
        self.empty_obj_id
    }

    #[inline(always)]
    pub(crate) fn str_null(&self) -> Id {
        self.str_null_id
    }

    #[inline(always)]
    fn term_slice(&self, id: Id) -> &[u32] {
        let (s, e) = self.term_spans[id as usize];
        &self.term_pool[s as usize..e as usize]
    }

    fn grow_sym_buckets(&mut self) {
        let new_cap = self.sym_buckets.len() * 2;
        let mask = new_cap - 1;
        let mut buckets = vec![UNSET; new_cap];
        for (sym, &(s, e)) in self.sym_spans.iter().enumerate() {
            let h = hash_bytes(&self.sym_buf.as_bytes()[s as usize..e as usize]);
            let mut slot = (h as usize) & mask;
            while buckets[slot] != UNSET {
                slot = (slot + 1) & mask;
            }
            buckets[slot] = sym as Sym;
        }
        self.sym_buckets = buckets;
    }

    /// The symbol of a string.
    #[inline]
    pub(crate) fn sym(&mut self, s: &str) -> Sym {
        if self.sym_spans.len() * 2 >= self.sym_buckets.len() {
            self.grow_sym_buckets();
        }
        let mask = self.sym_buckets.len() - 1;
        let h = hash_bytes(s.as_bytes());
        let mut slot = (h as usize) & mask;
        loop {
            let existing = self.sym_buckets[slot];
            if existing == UNSET {
                let sym = arena_id(self.sym_spans.len());
                #[cfg(feature = "compile-direct-avro")]
                if s.starts_with("#/$defs/") || s.starts_with("#/definitions/") {
                    self.has_definition_pointer = true;
                }
                let start = self.sym_buf.len();
                let end = span_end(start, s.len());
                let start = start as u32; // start <= checked end
                self.sym_buf.push_str(s);
                self.sym_spans.push((start, end));
                self.sym_buckets[slot] = sym;
                return sym;
            }
            let (st, en) = self.sym_spans[existing as usize];
            if &self.sym_buf.as_bytes()[st as usize..en as usize] == s.as_bytes() {
                return existing;
            }
            slot = (slot + 1) & mask;
        }
    }

    /// The string of a symbol.
    #[inline(always)]
    pub(crate) fn name(&self, sym: Sym) -> &str {
        let (s, e) = self.sym_spans[sym as usize];
        &self.sym_buf[s as usize..e as usize]
    }

    /// Exact mirror of `crate::schema::type_rank` for a DAG term `id`.
    #[inline]
    pub(crate) fn dag_type_rank(&self, id: Id) -> usize {
        let ts = self.term_slice(id);
        match ts[0] {
            STRING => type_str_rank(self.name(ts[1])),
            OBJECT => {
                let m = self.meta[id as usize];
                if m.type_id != UNSET {
                    let tts = self.term_slice(m.type_id);
                    if tts[0] == STRING {
                        return type_str_rank(self.name(tts[1]));
                    }
                }
                100
            }
            _ => 100,
        }
    }

    #[inline]
    pub(crate) fn obj_slice(&self, id: Id) -> Option<&[u32]> {
        let ts = self.term_slice(id);
        if ts[0] == OBJECT {
            Some(&ts[1..])
        } else {
            None
        }
    }

    fn grow_term_buckets(&mut self) {
        let new_cap = self.term_buckets.len() * 2;
        let mask = new_cap - 1;
        let mut buckets = vec![UNSET; new_cap];
        for (id, &(s, e)) in self.term_spans.iter().enumerate() {
            let h = hash_u32_slice(&self.term_pool[s as usize..e as usize]);
            let mut slot = (h as usize) & mask;
            while buckets[slot] != UNSET {
                slot = (slot + 1) & mask;
            }
            buckets[slot] = id as Id;
        }
        self.term_buckets = buckets;
    }

    fn compute_meta(&self, slice: &[u32]) -> TermMeta {
        let tag = slice[0];
        let mut m = TermMeta {
            tag: tag as u8,
            max_non_rec_depth: 0,
            max_val_depth: 0,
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
            NULL | FALSE | TRUE | STRING => {
                m.flags = F_IS_CANONICAL;
            }
            NUMBER => {
                let idx = slice[1] as usize;
                let n = &self.numbers[idx];
                if self.numbers.iter().position(|x| x == n) == Some(idx) {
                    m.flags = F_IS_CANONICAL;
                }
            }
            ARRAY => {
                let items = &slice[1..];
                let mut is_canon = true;
                let mut contains_ao = false;
                let mut needs_reord = false;
                let mut has_null = false;
                let mut values_exotic = false;
                let mut values_depth_exc = false;
                let mut max_vd: u8 = 0;
                for &item in items {
                    let cm = self.meta[item as usize];
                    is_canon &= (cm.flags & F_IS_CANONICAL) != 0;
                    contains_ao |= (cm.flags & F_CONTAINS_ANYOF) != 0;
                    needs_reord |= (cm.flags & F_NEEDS_REORDER) != 0;
                    values_exotic |= cm.tag != OBJECT as u8 || (cm.flags & F_SUBTREE_EXOTIC) != 0;
                    values_depth_exc |= (cm.flags & F_EXCEEDS_AVROTIZE_DEPTH) != 0;
                    if cm.max_non_rec_depth > max_vd {
                        max_vd = cm.max_non_rec_depth;
                    }
                    if item == self.str_null_id {
                        has_null = true;
                    }
                }
                if is_canon {
                    m.flags |= F_IS_CANONICAL;
                }
                if contains_ao {
                    m.flags |= F_CONTAINS_ANYOF;
                }
                if needs_reord {
                    m.flags |= F_NEEDS_REORDER;
                }
                if has_null {
                    m.flags |= F_TYPE_ARR_HAS_NULL;
                }
                if values_exotic {
                    m.flags |= F_VALUES_EXOTIC;
                }
                if values_depth_exc {
                    m.flags |= F_VALUES_DEPTH_EXCEEDED | F_EXCEEDS_AVROTIZE_DEPTH;
                }
                m.max_val_depth = max_vd;
                if items.len() == 2 && self.str_null_id != UNSET {
                    if items[0] == self.str_null_id {
                        m.flags |= F_IS_NULLABLE_WRAPPER;
                        m.nullable_inner = items[1];
                    } else if items[1] == self.str_null_id {
                        m.flags |= F_IS_NULLABLE_WRAPPER;
                        m.nullable_inner = items[0];
                    }
                }
                // Check whether `reorder_unions` would mutate this array if used as a `"type"` value.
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
                // OBJECT
                let pairs = slice[1..].as_chunks::<2>().0;
                if pairs.is_empty() {
                    m.flags = F_IS_CANONICAL | F_IS_EMPTY_OBJ;
                    return m;
                }
                let mut is_canon = true;
                let mut prev_k: Option<Sym> = None;
                let mut contains_ao = false;
                let mut needs_reord = false;
                let mut values_exotic = false;
                let mut values_depth_exc = false;
                let mut max_vd: u8 = 0;
                let mut obj_exotic_kw = false;
                let mut has_non_anyof_non_schema = false;

                for &[k, v] in pairs {
                    if let Some(pk) = prev_k {
                        if k <= pk {
                            is_canon = false;
                        }
                    }
                    prev_k = Some(k);
                    let cm = self.meta[v as usize];
                    is_canon &= (cm.flags & F_IS_CANONICAL) != 0;
                    contains_ao |= (cm.flags & F_CONTAINS_ANYOF) != 0;
                    needs_reord |= (cm.flags & F_NEEDS_REORDER) != 0;
                    values_exotic |= cm.tag != OBJECT as u8 || (cm.flags & F_SUBTREE_EXOTIC) != 0;
                    values_depth_exc |= (cm.flags & F_EXCEEDS_AVROTIZE_DEPTH) != 0;
                    if cm.max_non_rec_depth > max_vd {
                        max_vd = cm.max_non_rec_depth;
                    }
                    match k {
                        kw::TYPE => {
                            if m.type_id == UNSET {
                                m.type_id = v;
                            }
                            has_non_anyof_non_schema = true;
                        }
                        kw::PROPERTIES => {
                            if m.props_id == UNSET {
                                m.props_id = v;
                            }
                            has_non_anyof_non_schema = true;
                        }
                        kw::REQUIRED => {
                            if m.req_id == UNSET {
                                m.req_id = v;
                            }
                            has_non_anyof_non_schema = true;
                        }
                        kw::ITEMS => {
                            if m.items_id == UNSET {
                                m.items_id = v;
                            }
                            has_non_anyof_non_schema = true;
                        }
                        kw::ANY_OF => {
                            if m.any_of_id == UNSET {
                                m.any_of_id = v;
                            }
                            contains_ao = true;
                        }
                        kw::ADDITIONAL_PROPERTIES => {
                            if m.add_props_id == UNSET {
                                m.add_props_id = v;
                            }
                            has_non_anyof_non_schema = true;
                        }
                        kw::SCHEMA => {}
                        _ => {
                            obj_exotic_kw = true;
                            has_non_anyof_non_schema = true;
                        }
                    }
                }

                if is_canon {
                    m.flags |= F_IS_CANONICAL;
                }
                if contains_ao {
                    m.flags |= F_CONTAINS_ANYOF;
                }
                if values_exotic {
                    m.flags |= F_VALUES_EXOTIC;
                }
                if values_depth_exc {
                    m.flags |= F_VALUES_DEPTH_EXCEEDED;
                }
                m.max_val_depth = max_vd;

                // Type analysis
                let mut type_is_arr = false;
                let mut type_is_multi_nonnull = false;
                if m.type_id != UNSET {
                    let ts = self.term_slice(m.type_id);
                    if ts[0] == STRING {
                        let sym = ts[1];
                        m.base_type_sym = sym;
                        if sym == kw::NULL {
                            m.flags |= F_IS_NULL_SCHEMA;
                        }
                        if !is_std_type_sym(sym) {
                            obj_exotic_kw = true;
                        }
                    } else if ts[0] == ARRAY {
                        type_is_arr = true;
                        let tm = self.meta[m.type_id as usize];
                        if (tm.flags & F_ARR_NEEDS_REORDER) != 0 {
                            needs_reord = true;
                        }
                        if (tm.flags & F_IS_NULLABLE_WRAPPER) != 0
                            && tm.nullable_inner != self.str_null_id
                        {
                            m.nullable_inner = tm.nullable_inner;
                            let inner_ts = self.term_slice(tm.nullable_inner);
                            if inner_ts[0] == STRING {
                                m.base_type_sym = inner_ts[1];
                            }
                        }
                        let mut non_null_cnt = 0u32;
                        for &elem in &ts[1..] {
                            let es = self.term_slice(elem);
                            if es[0] != STRING || !is_std_type_sym(es[1]) {
                                obj_exotic_kw = true;
                            } else if es[1] != kw::NULL {
                                non_null_cnt += 1;
                            }
                        }
                        if non_null_cnt == 0 {
                            obj_exotic_kw = true;
                        }
                        if non_null_cnt >= 2 {
                            type_is_multi_nonnull = true;
                        }
                    } else {
                        obj_exotic_kw = true;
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
                            let apt = self.meta[m.add_props_id as usize].tag as u32;
                            apt == OBJECT || apt == TRUE
                        };
                        let empty_props = m.props_id == UNSET
                            || (self.meta[m.props_id as usize].flags & F_IS_EMPTY_OBJ) != 0;
                        if !has_ap_val && empty_props {
                            m.flags |= F_IS_EMPTY_RECORD;
                        }
                    }
                }

                // Exact schema-position exotic check & avrotize non-record depth check
                if m.props_id != UNSET && self.meta[m.props_id as usize].tag != OBJECT as u8 {
                    obj_exotic_kw = true;
                }
                if m.props_id != UNSET && m.add_props_id != UNSET {
                    obj_exotic_kw = true;
                }
                if m.add_props_id != UNSET && self.meta[m.add_props_id as usize].tag != OBJECT as u8
                {
                    obj_exotic_kw = true;
                }
                if m.items_id != UNSET && self.meta[m.items_id as usize].tag != OBJECT as u8 {
                    obj_exotic_kw = true;
                }
                if m.req_id != UNSET {
                    let rs = self.term_slice(m.req_id);
                    if rs[0] != ARRAY || rs[1..].iter().any(|&x| self.term_slice(x)[0] != STRING) {
                        obj_exotic_kw = true;
                    }
                }
                if m.any_of_id != UNSET
                    && (self.meta[m.any_of_id as usize].tag != ARRAY as u8
                        || has_non_anyof_non_schema)
                {
                    obj_exotic_kw = true;
                }
                if m.type_id != UNSET && m.any_of_id != UNSET {
                    obj_exotic_kw = true;
                }

                let mut sub_exotic = obj_exotic_kw;
                if m.props_id != UNSET {
                    sub_exotic |= (self.meta[m.props_id as usize].flags & F_VALUES_EXOTIC) != 0;
                }
                if m.items_id != UNSET {
                    sub_exotic |= (self.meta[m.items_id as usize].flags & F_SUBTREE_EXOTIC) != 0;
                }
                if m.add_props_id != UNSET {
                    sub_exotic |=
                        (self.meta[m.add_props_id as usize].flags & F_SUBTREE_EXOTIC) != 0;
                }
                if m.any_of_id != UNSET {
                    sub_exotic |= (self.meta[m.any_of_id as usize].flags & F_VALUES_EXOTIC) != 0;
                }
                if sub_exotic {
                    m.flags |= F_SUBTREE_EXOTIC;
                }

                // Avrotize recursion_depth tracking (resets to 1 at record boundaries!)
                let mut child_depth_exc = false;
                let d: u8 = if m.props_id != UNSET && m.base_type_sym == kw::OBJECT {
                    // Record resets recursion_depth=1 for its fields; check fields didn't exceed!
                    let pm = self.meta[m.props_id as usize];
                    child_depth_exc |=
                        (pm.flags & F_VALUES_DEPTH_EXCEEDED) != 0 || pm.max_val_depth >= 35;
                    if type_is_arr { 2 } else { 1 }
                } else {
                    let mut cd: u8 = 0;
                    if m.items_id != UNSET {
                        let im = self.meta[m.items_id as usize];
                        child_depth_exc |= (im.flags & F_EXCEEDS_AVROTIZE_DEPTH) != 0;
                        cd = cd.max(im.max_non_rec_depth.saturating_add(1));
                    }
                    if m.add_props_id != UNSET {
                        let am = self.meta[m.add_props_id as usize];
                        child_depth_exc |= (am.flags & F_EXCEEDS_AVROTIZE_DEPTH) != 0;
                        cd = cd.max(am.max_non_rec_depth.saturating_add(1));
                    }
                    if m.any_of_id != UNSET {
                        let aom = self.meta[m.any_of_id as usize];
                        child_depth_exc |= (aom.flags & F_VALUES_DEPTH_EXCEEDED) != 0;
                        cd = cd.max(aom.max_val_depth.saturating_add(1));
                    }
                    if m.props_id != UNSET {
                        let pm = self.meta[m.props_id as usize];
                        child_depth_exc |=
                            (pm.flags & F_VALUES_DEPTH_EXCEEDED) != 0 || pm.max_val_depth >= 35;
                        cd = cd.max(1);
                    }
                    let extra = if type_is_multi_nonnull {
                        3u8
                    } else if type_is_arr {
                        1u8
                    } else {
                        0u8
                    };
                    cd.saturating_add(extra)
                };
                m.max_non_rec_depth = d;
                if d >= 35 || child_depth_exc {
                    m.flags |= F_EXCEEDS_AVROTIZE_DEPTH;
                }
            }
        }
        m
    }

    fn intern_scratch(&mut self) -> Id {
        if self.term_spans.len() * 2 >= self.term_buckets.len() {
            self.grow_term_buckets();
        }
        let mask = self.term_buckets.len() - 1;
        let h = hash_u32_slice(&self.scratch);
        let mut slot = (h as usize) & mask;
        loop {
            let existing = self.term_buckets[slot];
            if existing == UNSET {
                let id = arena_id(self.term_spans.len());
                let meta = self.compute_meta(&self.scratch);
                let start = self.term_pool.len();
                let end = span_end(start, self.scratch.len());
                let start = start as u32; // start <= checked end
                self.term_pool.extend_from_slice(&self.scratch);
                self.term_spans.push((start, end));
                self.term_buckets[slot] = id;
                let canon_id = if meta.is_canonical() { id } else { UNSET };
                self.meta.push(meta);
                self.canonical.push(canon_id);
                return id;
            }
            let (st, en) = self.term_spans[existing as usize];
            if &self.term_pool[st as usize..en as usize] == self.scratch.as_slice() {
                return existing;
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

    pub(crate) fn null(&mut self) -> Id {
        self.intern_tagged(NULL, [])
    }

    pub(crate) fn bool(&mut self, b: bool) -> Id {
        self.intern_tagged(if b { TRUE } else { FALSE }, [])
    }

    pub(crate) fn number(&mut self, n: &Number) -> Id {
        let repr = n.to_string();
        let index = match self.number_ids.get(&repr) {
            Some(&index) => index,
            None => {
                let index = arena_id(self.numbers.len());
                self.numbers.push(n.clone());
                self.number_ids.insert(repr, index);
                index
            }
        };
        self.intern_tagged(NUMBER, [index])
    }

    #[inline]
    pub(crate) fn string(&mut self, sym: Sym) -> Id {
        if let Some(&id) = self.strings.get(sym as usize).filter(|&&id| id != UNSET) {
            return id;
        }
        let id = self.intern_tagged(STRING, [sym]);
        if self.strings.len() <= sym as usize {
            self.strings.resize(sym as usize + 1, UNSET);
        }
        self.strings[sym as usize] = id;
        id
    }

    /// `{"type": t}`
    #[inline]
    pub(crate) fn typed(&mut self, t: Sym) -> Id {
        if let Some(&id) = self.typed.get(t as usize).filter(|&&id| id != UNSET) {
            return id;
        }
        let t_id = self.string(t);
        let id = self.object(&[(kw::TYPE, t_id)]);
        if self.typed.len() <= t as usize {
            self.typed.resize(t as usize + 1, UNSET);
        }
        self.typed[t as usize] = id;
        id
    }

    /// The object of the entries pushed since `start`, which are taken off.
    pub(crate) fn object_from(&mut self, start: usize) -> Id {
        self.scratch.clear();
        self.scratch.push(OBJECT);
        for &(k, v) in &self.entries[start..] {
            self.scratch.push(k);
            self.scratch.push(v);
        }
        self.entries.truncate(start);
        self.intern_scratch()
    }

    /// The array of the items pushed since `start`, which are taken off.
    pub(crate) fn array_from(&mut self, start: usize) -> Id {
        self.scratch.clear();
        self.scratch.push(ARRAY);
        self.scratch.extend_from_slice(&self.items[start..]);
        self.items.truncate(start);
        self.intern_scratch()
    }

    /// The string items pushed since `start` sorted by their strings, as `str`s sort
    /// (UTF-8 byte order equals `str::cmp` order).
    pub(crate) fn sort_string_items(&mut self, start: usize) {
        let (pool, spans, sym_bytes, sym_spans) = (
            &self.term_pool,
            &self.term_spans,
            self.sym_buf.as_bytes(),
            &self.sym_spans,
        );
        let name = |id: Id| -> &[u8] {
            let sym = pool[spans[id as usize].0 as usize + 1];
            let (s, e) = sym_spans[sym as usize];
            &sym_bytes[s as usize..e as usize]
        };
        self.items[start..].sort_unstable_by(|&a, &b| name(a).cmp(name(b)));
    }

    pub(crate) fn str(&mut self, s: &str) -> Id {
        let sym = self.sym(s);
        self.string(sym)
    }

    pub(crate) fn array(&mut self, items: &[Id]) -> Id {
        self.scratch.clear();
        self.scratch.push(ARRAY);
        self.scratch.extend_from_slice(items);
        self.intern_scratch()
    }

    pub(crate) fn object(&mut self, entries: &[(Sym, Id)]) -> Id {
        self.scratch.clear();
        self.scratch.push(OBJECT);
        for &(k, v) in entries {
            self.scratch.push(k);
            self.scratch.push(v);
        }
        self.intern_scratch()
    }

    /// Replace (or insert) `key` with `value` on an object `Id` directly in `scratch`,
    /// avoiding any temporary `ObjBuf` heap allocation.
    pub(crate) fn with_key_direct(&mut self, schema: Id, key: Sym, value: Id) -> Id {
        let (s, e) = self.term_spans[schema as usize];
        if self.term_pool[s as usize] != OBJECT {
            return schema;
        }
        self.scratch.clear();
        self.scratch.push(OBJECT);
        let mut replaced = false;
        let mut i = s as usize + 1;
        let end = e as usize;
        while i < end {
            let k = self.term_pool[i];
            let v = self.term_pool[i + 1];
            if k == key && !replaced {
                self.scratch.push(k);
                self.scratch.push(value);
                replaced = true;
            } else {
                self.scratch.push(k);
                self.scratch.push(v);
            }
            i += 2;
        }
        if !replaced {
            self.scratch.push(key);
            self.scratch.push(value);
        }
        self.intern_scratch()
    }

    /// Remove `key` from an object `Id` directly in `scratch`, avoiding `ObjBuf`.
    pub(crate) fn without_key_direct(&mut self, schema: Id, key: Sym) -> Id {
        let (s, e) = self.term_spans[schema as usize];
        if self.term_pool[s as usize] != OBJECT {
            return schema;
        }
        self.scratch.clear();
        self.scratch.push(OBJECT);
        let mut i = s as usize + 1;
        let end = e as usize;
        let mut removed = false;
        while i < end {
            let k = self.term_pool[i];
            let v = self.term_pool[i + 1];
            if k == key && !removed {
                removed = true;
            } else {
                self.scratch.push(k);
                self.scratch.push(v);
            }
            i += 2;
        }
        if !removed {
            return schema;
        }
        self.intern_scratch()
    }

    /// The value an id names.
    #[inline(always)]
    pub(crate) fn term(&self, id: Id) -> Term<'_> {
        let term = self.term_slice(id);
        match term[0] {
            NULL => Term::Null,
            FALSE => Term::Bool(false),
            TRUE => Term::Bool(true),
            NUMBER => Term::Number(&self.numbers[term[1] as usize]),
            STRING => Term::String(term[1]),
            ARRAY => Term::Array(&term[1..]),
            _ => Term::Object(Obj(&term[1..])),
        }
    }

    #[inline(always)]
    pub(crate) fn as_object(&self, id: Id) -> Option<Obj<'_>> {
        let term = self.term_slice(id);
        if term[0] == OBJECT {
            Some(Obj(&term[1..]))
        } else {
            None
        }
    }

    #[inline(always)]
    pub(crate) fn as_array(&self, id: Id) -> Option<&[Id]> {
        let term = self.term_slice(id);
        if term[0] == ARRAY {
            Some(&term[1..])
        } else {
            None
        }
    }

    #[inline(always)]
    pub(crate) fn as_sym(&self, id: Id) -> Option<Sym> {
        let term = self.term_slice(id);
        if term[0] == STRING {
            Some(term[1])
        } else {
            None
        }
    }

    /// Whether a value is the string `sym`.
    #[inline(always)]
    pub(crate) fn is_sym(&self, id: Id, sym: Sym) -> bool {
        let term = self.term_slice(id);
        term[0] == STRING && term[1] == sym
    }

    /// An object's value for a key, O(1) via `TermMeta` for core schema keywords `0..=5`,
    /// exact linear scan for any other key (zero `FxHashMap` indexes needed).
    #[inline]
    pub(crate) fn get(&self, id: Id, key: Sym) -> Option<Id> {
        let m = self.meta[id as usize];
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
                let term = self.term_slice(id);
                term[1..]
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
            Value::Null => self.null(),
            Value::Bool(b) => self.bool(*b),
            Value::Number(n) => self.number(n),
            Value::String(s) => self.str(s),
            Value::Array(items) => {
                let start = self.items.len();
                for item in items {
                    let id = self.intern_value(item);
                    self.items.push(id);
                }
                self.array_from(start)
            }
            Value::Object(map) => {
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

    /// Fused `materialise + reorder_unions`: emits `Value` directly with multi-type arrays
    /// sorted by `type_rank` (`!(len == 2 && contains("null"))`), deleting the separate `F4` pass.
    pub(crate) fn to_value_reordered(&self, id: Id) -> Value {
        if !self.meta[id as usize].needs_reorder() {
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
                        && (self.meta[v as usize].flags & F_ARR_NEEDS_REORDER) != 0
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

    /// A value with its objects' keys sorted (and its numbers the first equal one), so
    /// that two values are equal as `Value`s when these are the same id.
    fn canonical(&mut self, id: Id) -> Id {
        let known = self.canonical[id as usize];
        if known != UNSET {
            return known;
        }
        let (s, e) = self.term_spans[id as usize];
        let tag = self.term_pool[s as usize];
        let canonical = match tag {
            NULL | FALSE | TRUE | STRING => id,
            NUMBER => {
                let n = self.numbers[self.term_pool[s as usize + 1] as usize].clone();
                let first = self.numbers.iter().position(|m| m == &n).unwrap() as u32;
                self.intern_tagged(NUMBER, [first])
            }
            ARRAY => {
                let len = (e - s - 1) as usize;
                let items_start = self.items.len();
                self.items.reserve(len);
                for idx in 0..len {
                    let item = self.term_pool[s as usize + 1 + idx];
                    let c = self.canonical(item);
                    self.items.push(c);
                }
                self.array_from(items_start)
            }
            _ => {
                // OBJECT: build canonical entries in `canon_scratch` stack frame
                let len = (e - s - 1) as usize / 2;
                let frame_start = self.canon_scratch.len();
                self.canon_scratch.reserve(len);
                for idx in 0..len {
                    let k = self.term_pool[s as usize + 1 + idx * 2];
                    let v = self.term_pool[s as usize + 2 + idx * 2];
                    let cv = self.canonical(v);
                    self.canon_scratch.push((k, cv));
                }
                self.canon_scratch[frame_start..].sort_unstable_by_key(|&(k, _)| k);
                self.scratch.clear();
                self.scratch.push(OBJECT);
                for &(k, v) in &self.canon_scratch[frame_start..] {
                    self.scratch.push(k);
                    self.scratch.push(v);
                }
                self.canon_scratch.truncate(frame_start);
                self.intern_scratch()
            }
        };
        self.canonical[id as usize] = canonical;
        self.canonical[canonical as usize] = canonical;
        canonical
    }

    /// Whether two values are equal as `Value`s are: objects whatever their keys' order.
    #[inline]
    pub(crate) fn same(&mut self, a: Id, b: Id) -> bool {
        a == b || self.canonical(a) == self.canonical(b)
    }

    #[cfg(feature = "finalise-bench")]
    pub(crate) fn stats(&self) -> (usize, usize, usize, usize) {
        let canon = self.canonical.iter().filter(|&&c| c != UNSET).count();
        (self.term_spans.len(), self.sym_spans.len(), 0, canon)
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
