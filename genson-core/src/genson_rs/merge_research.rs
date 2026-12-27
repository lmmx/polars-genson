//! Research-only constructors for the `L0..L4` constructor-first lower-bound ladder.
//!
//! Strictly gated behind `--features merge-research`; zero impact on default or
//! `in-place-summary` builds. Zero `unsafe`.

use crate::genson_rs::interned::{number_kind, read_whole, RowStates, Strat};
use crate::genson_rs::summary::{
    bench_ctor_in_place_summary, infer_per_row_tree_to_dag, infer_summary_to_dag, FlatKeys, KeyId,
    NodeId, SummaryArena, BIT_BOOL, BIT_FLOAT, BIT_INT, BIT_NULL, BIT_STR,
};
use crate::schema::{finalize_research_dag, infer_baseline_bypass, SchemaInferenceConfig, SchemaInferenceResult};
use crate::tape::{read, unescape, Invalid, Sink};
use rayon::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet};
use std::hash::Hasher;
use std::hint::black_box;

/// L0: `tape::read` -> `NoopSink` (anti-DCE token/byte accumulator, 0 heap allocs).
struct NoopSink {
    tokens: u64,
    checksum: u64,
}

impl Sink for NoopSink {
    type Value = ();
    type List = ();
    type Object = ();
    #[inline]
    fn null(&mut self) {
        self.tokens += 1;
        self.checksum = self.checksum.wrapping_add(1);
    }
    #[inline]
    fn boolean(&mut self, v: bool) {
        self.tokens += 1;
        self.checksum = self.checksum.wrapping_add(2 + u64::from(v));
    }
    #[inline]
    fn string(&mut self, s: u32, e: u32, _: bool) {
        self.tokens += 1;
        self.checksum = self.checksum.wrapping_add(u64::from(e - s));
    }
    #[inline]
    fn number(&mut self, s: u32, e: u32, short: bool) -> Result<(), Invalid> {
        self.tokens += 1;
        self.checksum = self
            .checksum
            .wrapping_add(u64::from(e - s) + u64::from(short));
        Ok(())
    }
    #[inline]
    fn open_list(&mut self) {
        self.tokens += 1;
    }
    #[inline]
    fn item(&mut self, _: &mut (), _: ()) {}
    #[inline]
    fn close_list(&mut self, _: (), len: u32) -> Result<(), Invalid> {
        self.checksum = self.checksum.wrapping_add(u64::from(len));
        Ok(())
    }
    #[inline]
    fn open_object(&mut self) {
        self.tokens += 1;
    }
    #[inline]
    fn key(&mut self, _: &mut (), s: u32, e: u32, _: bool) {
        self.tokens += 1;
        self.checksum = self.checksum.wrapping_add(u64::from(e - s));
    }
    #[inline]
    fn member(&mut self, _: &mut (), _: ()) {}
    #[inline]
    fn close_object(&mut self, _: (), len: u32, _: bool) {
        self.checksum = self.checksum.wrapping_add(u64::from(len));
    }
}

/// L1: `tape::read` -> `FlatKeyInternSink` (semantic lower bound: discovers & interns exact keys).
struct FlatKeyInternSink<'a, 't> {
    keys: &'a mut FlatKeys,
    text: &'t str,
    tokens: u64,
    key_acc: u64,
}

impl Sink for FlatKeyInternSink<'_, '_> {
    type Value = ();
    type List = ();
    type Object = ();
    #[inline]
    fn null(&mut self) {
        self.tokens += 1;
    }
    #[inline]
    fn boolean(&mut self, _: bool) {
        self.tokens += 1;
    }
    #[inline]
    fn string(&mut self, _: u32, _: u32, _: bool) {
        self.tokens += 1;
    }
    #[inline]
    fn number(&mut self, _: u32, _: u32, _: bool) -> Result<(), Invalid> {
        self.tokens += 1;
        Ok(())
    }
    #[inline]
    fn open_list(&mut self) {
        self.tokens += 1;
    }
    #[inline]
    fn item(&mut self, _: &mut (), _: ()) {}
    #[inline]
    fn close_list(&mut self, _: (), _: u32) -> Result<(), Invalid> {
        Ok(())
    }
    #[inline]
    fn open_object(&mut self) {
        self.tokens += 1;
    }
    #[inline]
    fn key(&mut self, _: &mut (), start: u32, end: u32, escaped: bool) {
        let text = &self.text[start as usize..end as usize];
        let kid = if escaped {
            self.keys.row_key(&unescape(text))
        } else {
            self.keys.row_key(text)
        };
        self.key_acc = self.key_acc.wrapping_add(u64::from(kid));
        self.tokens += 1;
    }
    #[inline]
    fn member(&mut self, _: &mut (), _: ()) {}
    #[inline]
    fn close_object(&mut self, _: (), _: u32, _: bool) {}
}

/// L3: Arena-packed `FlatRowStates` eliminating per-key `Box<str>`, per-obj `Box<[...]>`,
/// and per-state `Box<[Strat]>` heap allocations during row state hash-consing.
type StateId = u32;
type StratTag = u64;

const ST_EMPTY: StateId = 0;
const ST_NULL: StateId = 1;
const ST_BOOL: StateId = 2;
const ST_INT: StateId = 3;
const ST_STR: StateId = 5;

#[inline]
fn strat_kind(s: StratTag) -> u64 {
    s >> 60
}
#[inline]
fn strat_obj(oid: u32) -> StratTag {
    (1u64 << 60) | u64::from(oid)
}
#[inline]
fn strat_list(sid: StateId) -> StratTag {
    (2u64 << 60) | u64::from(sid)
}
const TAG_NULL: StratTag = 3u64 << 60;
const TAG_BOOL: StratTag = 4u64 << 60;
const TAG_INT: StratTag = 5u64 << 60;
const TAG_FLOAT: StratTag = 6u64 << 60;
const TAG_STR: StratTag = 7u64 << 60;

struct FlatRowStates {
    keys: FlatKeys,
    // Packed strategy slices
    strat_data: Vec<StratTag>,
    state_rng: Vec<(u32, u32)>,
    state_buckets: FxHashMap<u64, Vec<StateId>>,
    // Packed object props & required slices
    prop_data: Vec<(KeyId, StateId)>,
    req_data: Vec<u32>,
    obj_rng: Vec<(u32, u32, u32, u32)>, // (p_start, p_len, r_start, r_len)
    row_obj_map: FxHashMap<u64, Vec<StateId>>,
    obj_map: FxHashMap<u64, Vec<u32>>,
    lists: FxHashMap<StateId, StateId>,
    joins: FxHashMap<(StateId, StateId), StateId>,
    // Scratch & positional caches
    members: Vec<(KeyId, StateId)>,
    last_objects: Vec<StateId>,
    object_at: usize,
    position_maps: Vec<FxHashMap<KeyId, usize>>,
    // Hashes (computed without Obj::clone or Vec<u8>)
    hashes: Vec<u64>,
    has_hash: Vec<bool>,
}

fn hash_u64s(words: &[u64]) -> u64 {
    let mut h = rustc_hash::FxHasher::default();
    for &w in words {
        h.write_u64(w);
    }
    std::hash::Hasher::finish(&h)
}

fn hash_props(props: &[(KeyId, StateId)]) -> u64 {
    let mut h = rustc_hash::FxHasher::default();
    h.write_usize(props.len());
    for &(k, s) in props {
        h.write_u64((u64::from(k) << 32) | u64::from(s));
    }
    std::hash::Hasher::finish(&h)
}

impl FlatRowStates {
    fn new() -> Self {
        let mut s = FlatRowStates {
            keys: FlatKeys::new(),
            strat_data: Vec::with_capacity(128),
            state_rng: Vec::with_capacity(64),
            state_buckets: FxHashMap::default(),
            prop_data: Vec::with_capacity(512),
            req_data: Vec::with_capacity(256),
            obj_rng: Vec::with_capacity(64),
            row_obj_map: FxHashMap::default(),
            obj_map: FxHashMap::default(),
            lists: FxHashMap::default(),
            joins: FxHashMap::default(),
            members: Vec::with_capacity(64),
            last_objects: Vec::new(),
            object_at: 0,
            position_maps: Vec::new(),
            hashes: Vec::with_capacity(64),
            has_hash: Vec::with_capacity(64),
        };
        for slice in [
            &[][..],
            &[TAG_NULL],
            &[TAG_BOOL],
            &[TAG_INT],
            &[TAG_FLOAT],
            &[TAG_STR],
        ] {
            s.intern_state(slice);
        }
        s
    }

    #[inline]
    fn strats(&self, sid: StateId) -> &[StratTag] {
        let (st, ln) = self.state_rng[sid as usize];
        &self.strat_data[st as usize..(st + ln) as usize]
    }

    #[inline]
    fn obj_props(&self, oid: u32) -> &[(KeyId, StateId)] {
        let (ps, pl, _, _) = self.obj_rng[oid as usize];
        &self.prop_data[ps as usize..(ps + pl) as usize]
    }

    fn intern_state(&mut self, strats: &[StratTag]) -> StateId {
        let h = hash_u64s(strats);
        if let Some(bucket) = self.state_buckets.get(&h) {
            for &id in bucket {
                if self.strats(id) == strats {
                    return id;
                }
            }
        }
        let id = self.state_rng.len() as StateId;
        let st = self.strat_data.len() as u32;
        self.strat_data.extend_from_slice(strats);
        self.state_rng.push((st, strats.len() as u32));
        self.hashes.push(0);
        self.has_hash.push(false);
        self.state_buckets.entry(h).or_default().push(id);
        id
    }

    fn intern_row_object(&mut self, first: usize) -> StateId {
        let at = self.object_at;
        self.object_at += 1;
        let slice = &self.members[first..];
        if let Some(&last_st) = self.last_objects.get(at) {
            let tag = self.strats(last_st)[0];
            let oid = tag as u32;
            if self.obj_props(oid) == slice {
                self.members.truncate(first);
                return last_st;
            }
        }
        let h = hash_props(slice);
        let found = self.row_obj_map.get(&h).and_then(|bucket| {
            bucket.iter().copied().find(|&st| {
                let oid = self.strats(st)[0] as u32;
                self.obj_props(oid) == slice
            })
        });
        let st = match found {
            Some(st) => {
                self.members.truncate(first);
                st
            }
            None => {
                let oid = self.obj_rng.len() as u32;
                let ps = self.prop_data.len() as u32;
                let pl = self.members.len() - first;
                self.prop_data.extend_from_slice(&self.members[first..]);
                self.members.truncate(first);
                let rs = self.req_data.len() as u32;
                for i in 0..pl as u32 {
                    self.req_data.push(i);
                }
                self.obj_rng.push((ps, pl as u32, rs, pl as u32));
                let st = self.intern_state(&[strat_obj(oid)]);
                self.row_obj_map.entry(h).or_default().push(st);
                self.obj_map.entry(h).or_default().push(oid);
                st
            }
        };
        match self.last_objects.get_mut(at) {
            Some(slot) => *slot = st,
            None => self.last_objects.push(st),
        }
        st
    }

    fn join(&mut self, a: StateId, b: StateId) -> StateId {
        if a == b || b == ST_EMPTY {
            return a;
        }
        if a == ST_EMPTY {
            return b;
        }
        if let Some(&j) = self.joins.get(&(a, b)) {
            return j;
        }
        let mut out: Vec<StratTag> = self.strats(a).to_vec();
        let b_len = self.strats(b).len();
        for i in 0..b_len {
            let other = self.strats(b)[i];
            let k = strat_kind(other);
            match out.iter().position(|&s| strat_kind(s) == k) {
                Some(at) => out[at] = self.join_strat(out[at], other),
                None => out.push(other),
            }
        }
        let j = self.intern_state(&out);
        self.joins.insert((a, b), j);
        j
    }

    fn join_strat(&mut self, a: StratTag, b: StratTag) -> StratTag {
        let ka = strat_kind(a);
        if ka == 1 && a != b {
            let oa = a as u32;
            let ob = b as u32;
            let (pa, pla, ra, rla) = self.obj_rng[oa as usize];
            let (pb, plb, rb, rlb) = self.obj_rng[ob as usize];
            let mut props: Vec<(KeyId, StateId)> =
                self.prop_data[pa as usize..(pa + pla) as usize].to_vec();
            let b_props: Vec<(KeyId, StateId)> =
                self.prop_data[pb as usize..(pb + plb) as usize].to_vec();
            let b_req: Vec<u32> = self.req_data[rb as usize..(rb + rlb) as usize].to_vec();
            let a_req: Vec<u32> = self.req_data[ra as usize..(ra + rla) as usize].to_vec();
            let mut req_in_b = vec![false; props.len()];
            let mut at_map: Vec<Option<usize>> = Vec::with_capacity(b_props.len());
            if props.len() > 16 {
                let idx: FxHashMap<KeyId, usize> = props
                    .iter()
                    .enumerate()
                    .map(|(i, &(k, _))| (k, i))
                    .collect();
                for &(k, _) in &b_props {
                    at_map.push(idx.get(&k).copied());
                }
            } else {
                for &(k, _) in &b_props {
                    at_map.push(props.iter().position(|&(pk, _)| pk == k));
                }
            }
            for ri in b_req {
                if let Some(p) = at_map[ri as usize] {
                    req_in_b[p] = true;
                }
            }
            let req: Vec<u32> = a_req
                .into_iter()
                .filter(|&i| req_in_b[i as usize])
                .collect();
            for (i, (k, st)) in b_props.into_iter().enumerate() {
                match at_map[i] {
                    Some(p) => props[p].1 = self.join(props[p].1, st),
                    None => props.push((k, st)),
                }
            }
            let h = hash_props(&props);
            let oid = self
                .obj_map
                .get(&h)
                .and_then(|bucket| {
                    bucket.iter().copied().find(|&id| {
                        let (_, _, rs, rl) = self.obj_rng[id as usize];
                        self.obj_props(id) == props.as_slice()
                            && &self.req_data[rs as usize..(rs + rl) as usize] == req.as_slice()
                    })
                })
                .unwrap_or_else(|| {
                    let id = self.obj_rng.len() as u32;
                    let ps = self.prop_data.len() as u32;
                    let pl = props.len() as u32;
                    self.prop_data.extend_from_slice(&props);
                    let rs = self.req_data.len() as u32;
                    let rl = req.len() as u32;
                    self.req_data.extend_from_slice(&req);
                    self.obj_rng.push((ps, pl, rs, rl));
                    self.obj_map.entry(h).or_default().push(id);
                    id
                });
            strat_obj(oid)
        } else if ka == 2 {
            strat_list(self.join(a as u32, b as u32))
        } else if ka == 6 || ka == 5 {
            if ka == 6 || strat_kind(b) == 6 {
                TAG_FLOAT
            } else {
                TAG_INT
            }
        } else {
            a
        }
    }

    fn state_hash(&mut self, sid: StateId) -> u64 {
        if self.has_hash[sid as usize] {
            return self.hashes[sid as usize];
        }
        let mut h = rustc_hash::FxHasher::default();
        let (st, ln) = self.state_rng[sid as usize];
        let mut bare_mask: u8 = 0;
        for idx in st as usize..(st + ln) as usize {
            let tag = self.strat_data[idx];
            match strat_kind(tag) {
                1 => {
                    let oid = tag as u32;
                    let (ps, pl, rs, rl) = self.obj_rng[oid as usize];
                    if pl == 0 {
                        bare_mask |= 1 << 4;
                    } else {
                        h.write_u8(b'O');
                        h.write_u32(pl);
                        for p in ps as usize..(ps + pl) as usize {
                            let (k, cs) = self.prop_data[p];
                            let kh = self.keys.key_hash(k);
                            let ch = self.state_hash(cs);
                            h.write_u64(kh);
                            h.write_u64(ch);
                        }
                        h.write_u32(rl);
                        for r in rs as usize..(rs + rl) as usize {
                            let ri = self.req_data[r];
                            let kh = self.keys.key_hash(self.prop_data[ps as usize + ri as usize].0);
                            h.write_u64(kh);
                        }
                    }
                }
                2 => {
                    let ch = self.state_hash(tag as u32);
                    h.write_u8(b'L');
                    h.write_u64(ch);
                }
                k => bare_mask |= 1 << (k.min(7) as u8),
            }
        }
        h.write_u8(bare_mask);
        let out = std::hash::Hasher::finish(&h);
        self.hashes[sid as usize] = out;
        self.has_hash[sid as usize] = true;
        out
    }

    fn row(&mut self, row: &str, ndjson: bool, wrap_root: Option<&str>) -> Option<(StateId, u64)> {
        if row.trim().is_empty() {
            return None;
        }
        let text = if ndjson {
            if row.contains('\n') {
                return None;
            }
            row.trim()
        } else {
            row
        };
        if wrap_root.is_none() && !text.trim_start().starts_with('{') {
            return None;
        }
        if !ndjson && !read_whole(text, wrap_root.is_some()) {
            return None;
        }
        self.keys.reset_row_cursor();
        self.object_at = 0;
        let mut st = read(
            text,
            &mut FlatStatesSink {
                states: self,
                text,
            },
        )
        .ok()?;
        if let Some(f) = wrap_root {
            let k = self.keys.intern(f);
            self.members.push((k, st));
            st = self.intern_row_object(self.members.len() - 1);
        }
        let h = self.state_hash(st);
        Some((st, h))
    }
}

struct FlatStatesSink<'a, 't> {
    states: &'a mut FlatRowStates,
    text: &'t str,
}

struct FlatOpenObj {
    first: usize,
    positions: Option<FxHashMap<KeyId, usize>>,
    key: KeyId,
}

impl Sink for FlatStatesSink<'_, '_> {
    type Value = StateId;
    type List = StateId;
    type Object = FlatOpenObj;

    #[inline]
    fn null(&mut self) -> StateId {
        ST_NULL
    }
    #[inline]
    fn boolean(&mut self, _: bool) -> StateId {
        ST_BOOL
    }
    #[inline]
    fn string(&mut self, _: u32, _: u32, _: bool) -> StateId {
        ST_STR
    }
    #[inline]
    fn number(&mut self, s: u32, e: u32, short: bool) -> Result<StateId, Invalid> {
        if short {
            return Ok(ST_INT);
        }
        number_kind(&self.text[s as usize..e as usize]).map_err(|_| Invalid)
    }
    #[inline]
    fn open_list(&mut self) -> StateId {
        ST_EMPTY
    }
    #[inline]
    fn item(&mut self, items: &mut StateId, item: StateId) {
        *items = self.states.join(*items, item);
    }
    #[inline]
    fn close_list(&mut self, items: StateId, _: u32) -> Result<StateId, Invalid> {
        Ok(match self.states.lists.get(&items) {
            Some(&st) => st,
            None => {
                let st = self.states.intern_state(&[strat_list(items)]);
                self.states.lists.insert(items, st);
                st
            }
        })
    }
    #[inline]
    fn open_object(&mut self) -> FlatOpenObj {
        FlatOpenObj {
            first: self.states.members.len(),
            positions: None,
            key: 0,
        }
    }
    #[inline]
    fn key(&mut self, obj: &mut FlatOpenObj, s: u32, e: u32, escaped: bool) {
        let text = &self.text[s as usize..e as usize];
        obj.key = if escaped {
            self.states.keys.row_key(&unescape(text))
        } else {
            self.states.keys.row_key(text)
        };
    }
    #[inline]
    fn member(&mut self, obj: &mut FlatOpenObj, value: StateId) {
        let st = &mut *self.states;
        let (first, key) = (obj.first, obj.key);
        let members = st.members.len() - first;
        if obj.positions.is_none() && members == 16 {
            let mut map = st.position_maps.pop().unwrap_or_default();
            for (at, &(k, _)) in st.members[first..].iter().enumerate() {
                map.entry(k).or_insert(first + at);
            }
            obj.positions = Some(map);
        }
        let seen = match &mut obj.positions {
            Some(positions) => {
                let next = st.members.len();
                match positions.entry(key) {
                    std::collections::hash_map::Entry::Occupied(at) => Some(*at.get()),
                    std::collections::hash_map::Entry::Vacant(slot) => {
                        slot.insert(next);
                        None
                    }
                }
            }
            None => st.members[first..]
                .iter()
                .position(|&(k, _)| k == key)
                .map(|at| first + at),
        };
        match seen {
            Some(at) => st.members[at].1 = st.join(st.members[at].1, value),
            None => st.members.push((key, value)),
        }
    }
    #[inline]
    fn close_object(&mut self, obj: FlatOpenObj, _: u32, _: bool) -> StateId {
        if let Some(mut map) = obj.positions {
            map.clear();
            self.states.position_maps.push(map);
        }
        self.states.intern_row_object(obj.first)
    }
}

/// Run a single constructor-only ladder arm (`L0..L4`). Returns `(rows_ok, aux_count, hash_acc)`.
pub fn run_ctor_arm(
    arm: &str,
    rows: &[String],
    ndjson: bool,
    wrap_root: Option<&str>,
    threads: usize,
) -> (usize, usize, u64) {
    let run_one_chunk = |chunk: &[String]| -> (usize, usize, u64) {
        match arm {
            "L0_lex_noop" => {
                let mut sink = NoopSink {
                    tokens: 0,
                    checksum: 0,
                };
                let mut ok = 0usize;
                for r in chunk {
                    if r.trim().is_empty() {
                        continue;
                    }
                    let text = if ndjson { r.trim() } else { r.as_str() };
                    if read(text, &mut sink).is_ok() {
                        ok += 1;
                    }
                }
                (ok, sink.tokens as usize, sink.checksum)
            }
            "L1_lex_key_intern" => {
                let mut keys = FlatKeys::new();
                let mut ok = 0usize;
                let mut acc = 0u64;
                for r in chunk {
                    if r.trim().is_empty() {
                        continue;
                    }
                    let text = if ndjson { r.trim() } else { r.as_str() };
                    keys.reset_row_cursor();
                    let mut sink = FlatKeyInternSink {
                        keys: &mut keys,
                        text,
                        tokens: 0,
                        key_acc: 0,
                    };
                    if read(text, &mut sink).is_ok() {
                        ok += 1;
                        acc = acc.wrapping_add(sink.key_acc ^ sink.tokens);
                    }
                }
                (ok, keys.len(), acc)
            }
            "L2_ctor_in_place_summary" => {
                let (ok, nodes, keys) =
                    bench_ctor_in_place_summary(chunk, ndjson, wrap_root);
                (ok, nodes, keys as u64)
            }
            "L3_ctor_flat_rowstates" => {
                let mut st = FlatRowStates::new();
                let mut ok = 0usize;
                let mut acc = 0u64;
                for r in chunk {
                    if let Some((_sid, h)) = st.row(r, ndjson, wrap_root) {
                        ok += 1;
                        acc ^= h;
                    }
                }
                (ok, st.state_rng.len(), acc)
            }
            "L4_ctor_shipped_rowstates" => {
                let mut st = RowStates::new();
                let mut ok = 0usize;
                let mut acc = 0u64;
                for r in chunk {
                    if let Ok(Some((_sid, h))) = st.row(r, ndjson, wrap_root) {
                        ok += 1;
                        acc ^= h;
                    }
                }
                (ok, 0usize, acc)
            }
            other => panic!("unknown ctor arm: {other}"),
        }
    };

    if threads <= 1 {
        let block_len = rows.len().div_ceil(4).max(1);
        let out = rows
            .chunks(block_len)
            .map(run_one_chunk)
            .fold((0, 0, 0), |a, b| (a.0 + b.0, a.1 + b.1, a.2 ^ b.2));
        black_box(out);
        return out;
    }

    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build()
        .unwrap();
    pool.install(|| {
        let block_len = rows.len().div_ceil(threads * 4).max(1);
        let out = rows
            .par_chunks(block_len)
            .map(run_one_chunk)
            .reduce(|| (0, 0, 0), |a, b| (a.0 + b.0, a.1 + b.1, a.2 ^ b.2));
        black_box(out);
        out
    })
}

fn merge_flat_state_into(
    arena: &mut SummaryArena,
    nid: NodeId,
    src: &FlatRowStates,
    sid: StateId,
    key_map: &mut FxHashMap<KeyId, KeyId>,
) {
    let (st, ln) = src.state_rng[sid as usize];
    for idx in st as usize..(st + ln) as usize {
        let tag = src.strat_data[idx];
        match strat_kind(tag) {
            1 => {
                let oid = tag as u32;
                let (ps, pl, rs, rl) = src.obj_rng[oid as usize];
                let oid_dst = arena.ensure_obj_pub(nid);
                if pl == 0 {
                    arena.merge_external_obj_props(oid_dst, &[]);
                    continue;
                }
                let req_slice = &src.req_data[rs as usize..(rs + rl) as usize];
                let mut props_meta: Vec<(KeyId, bool)> = Vec::with_capacity(pl as usize);
                for i in 0..pl as usize {
                    let (sk, _) = src.prop_data[ps as usize + i];
                    let dk = *key_map.entry(sk).or_insert_with(|| {
                        arena
                            .keys
                            .intern_with_hash(src.keys.key_bytes(sk), src.keys.key_hash(sk))
                    });
                    let is_req = req_slice.binary_search(&(i as u32)).is_ok();
                    props_meta.push((dk, is_req));
                }
                let child_nids = arena.merge_external_obj_props(oid_dst, &props_meta);
                for (i, cnid) in child_nids.into_iter().enumerate() {
                    let (_, cs) = src.prop_data[ps as usize + i];
                    merge_flat_state_into(arena, cnid, src, cs, key_map);
                }
            }
            2 => {
                let arr_nid = arena.ensure_arr_pub(nid);
                merge_flat_state_into(arena, arr_nid, src, tag as u32, key_map);
            }
            3 => arena.merge_scalar_bits(nid, BIT_NULL),
            4 => arena.merge_scalar_bits(nid, BIT_BOOL),
            5 => arena.merge_scalar_bits(nid, BIT_INT),
            6 => arena.merge_scalar_bits(nid, BIT_FLOAT),
            7 => arena.merge_scalar_bits(nid, BIT_STR),
            _ => {}
        }
    }
}

fn merge_shipped_state_into(
    arena: &mut SummaryArena,
    nid: NodeId,
    src: &RowStates,
    sid: StateId,
    key_map: &mut FxHashMap<u32, KeyId>,
) {
    let strats = src.strats(sid);
    let ordered = if strats.len() > 1 {
        src.schema_order(strats)
    } else {
        strats.to_vec()
    };
    for strat in ordered {
        match strat {
            Strat::Object(oid) => {
                let obj = src.obj(oid);
                let oid_dst = arena.ensure_obj_pub(nid);
                if obj.props.is_empty() {
                    arena.merge_external_obj_props(oid_dst, &[]);
                    continue;
                }
                let mut props_meta: Vec<(KeyId, bool)> = Vec::with_capacity(obj.props.len());
                for (i, &(sk, _)) in obj.props.iter().enumerate() {
                    let dk = *key_map.entry(sk).or_insert_with(|| arena.keys.intern(src.key(sk)));
                    let is_req = obj.required.binary_search(&(i as u32)).is_ok();
                    props_meta.push((dk, is_req));
                }
                let child_nids = arena.merge_external_obj_props(oid_dst, &props_meta);
                for (&(_, cs), cnid) in obj.props.iter().zip(child_nids) {
                    merge_shipped_state_into(arena, cnid, src, cs, key_map);
                }
            }
            Strat::List(items) => {
                let arr_nid = arena.ensure_arr_pub(nid);
                merge_shipped_state_into(arena, arr_nid, src, items, key_map);
            }
            Strat::Null => arena.merge_scalar_bits(nid, BIT_NULL),
            Strat::Boolean => arena.merge_scalar_bits(nid, BIT_BOOL),
            Strat::Number(false) => arena.merge_scalar_bits(nid, BIT_INT),
            Strat::Number(true) => arena.merge_scalar_bits(nid, BIT_FLOAT),
            Strat::String => arena.merge_scalar_bits(nid, BIT_STR),
        }
    }
}

/// Run an end-to-end competing inference arm on `threads`.
/// Arms: `baseline`, `S1_in_place_summary`, `S1P_in_place_par_merge`,
/// `S2_flat_rowstates_merge`, `S3_surgical_alloc_fix`, `S4a_per_row_tree_merge`.
pub fn run_infer_arm(
    arm: &str,
    rows: &[String],
    config: SchemaInferenceConfig,
    threads: usize,
) -> Result<SchemaInferenceResult, String> {
    let run = || -> Result<SchemaInferenceResult, String> {
        let ndjson = match config.delimiter {
            Some(b'\n') => true,
            None => false,
            Some(_) => return infer_baseline_bypass(rows, config),
        };
        let wrap_root = config.wrap_root.as_deref();
        let has_forced_map = config.force_field_types.values().any(|t| t == "map");
        if has_forced_map && arm != "baseline" {
            return infer_baseline_bypass(rows, config);
        }
        match arm {
            "baseline" => infer_baseline_bypass(rows, config),
            "S1_in_place_summary" => finalize_research_dag(&config, |dag, uri| {
                infer_summary_to_dag(rows, ndjson, wrap_root, uri, dag, false)
            })
            .map(Ok)
            .unwrap_or_else(|| infer_baseline_bypass(rows, config)),
            "S1P_in_place_par_merge" => finalize_research_dag(&config, |dag, uri| {
                infer_summary_to_dag(rows, ndjson, wrap_root, uri, dag, true)
            })
            .map(Ok)
            .unwrap_or_else(|| infer_baseline_bypass(rows, config)),
            "S2_flat_rowstates_merge" => {
                if !ndjson && wrap_root.is_some_and(|f| f.contains(['{', '}'])) {
                    return infer_baseline_bypass(rows, config);
                }
                finalize_research_dag(&config, |dag, uri| {
                    let block_len = rows
                        .len()
                        .div_ceil((rayon::current_num_threads() * 4).max(1))
                        .max(1);
                    let blocks: Vec<(FlatRowStates, Vec<(StateId, u64)>)> =
                        crate::phase::rows(|| {
                            rows.par_chunks(block_len)
                                .map(|chunk| {
                                    let mut st = FlatRowStates::new();
                                    let mut out = Vec::with_capacity(chunk.len());
                                    for r in chunk {
                                        if r.trim().is_empty() {
                                            continue;
                                        }
                                        let item = st.row(r, ndjson, wrap_root)?;
                                        out.push(item);
                                    }
                                    Some((st, out))
                                })
                                .collect::<Option<Vec<_>>>()
                        })?;
                    let mut arena = SummaryArena::new();
                    let mut seen_rows: FxHashSet<u64> = FxHashSet::default();
                    let mut seen_count = 0usize;
                    crate::phase::merge(|| {
                        for (st, items) in &blocks {
                            let mut key_map: FxHashMap<KeyId, KeyId> = FxHashMap::default();
                            for &(sid, h) in items {
                                if seen_rows.insert(h) {
                                    seen_count += 1;
                                    let root = arena.root;
                                    merge_flat_state_into(&mut arena, root, st, sid, &mut key_map);
                                }
                            }
                        }
                    });
                    if seen_count == 0 {
                        return None;
                    }
                    let id = crate::phase::write_schema(|| arena.to_dag(dag, uri));
                    Some((id, seen_count))
                })
                .map(Ok)
                .unwrap_or_else(|| infer_baseline_bypass(rows, config))
            }
            "S3_surgical_alloc_fix" => {
                if !ndjson && wrap_root.is_some_and(|f| f.contains(['{', '}'])) {
                    return infer_baseline_bypass(rows, config);
                }
                finalize_research_dag(&config, |dag, uri| {
                    let block_len = rows
                        .len()
                        .div_ceil((rayon::current_num_threads() * 4).max(1))
                        .max(1);
                    let blocks: Vec<(RowStates, Vec<Option<(StateId, u64)>>)> =
                        crate::phase::rows(|| {
                            rows.par_chunks(block_len)
                                .map(|chunk| {
                                    let mut st = RowStates::new();
                                    let out = chunk
                                        .iter()
                                        .map(|r| st.row(r, ndjson, wrap_root))
                                        .collect::<Result<Vec<_>, _>>()
                                        .ok()?;
                                    Some((st, out))
                                })
                                .collect::<Option<Vec<_>>>()
                        })?;
                    let mut arena = SummaryArena::new();
                    let mut seen_rows: FxHashSet<u64> = FxHashSet::default();
                    let mut seen_count = 0usize;
                    crate::phase::merge(|| {
                        for (st, items) in &blocks {
                            let mut key_map: FxHashMap<u32, KeyId> = FxHashMap::default();
                            for item in items.iter().flatten() {
                                let (sid, h) = *item;
                                if seen_rows.insert(h) {
                                    seen_count += 1;
                                    let root = arena.root;
                                    merge_shipped_state_into(&mut arena, root, st, sid, &mut key_map);
                                }
                            }
                        }
                    });
                    if seen_count == 0 {
                        return None;
                    }
                    let id = crate::phase::write_schema(|| arena.to_dag(dag, uri));
                    Some((id, seen_count))
                })
                .map(Ok)
                .unwrap_or_else(|| infer_baseline_bypass(rows, config))
            }
            "S4a_per_row_tree_merge" => finalize_research_dag(&config, |dag, uri| {
                infer_per_row_tree_to_dag(rows, ndjson, wrap_root, uri, dag)
            })
            .map(Ok)
            .unwrap_or_else(|| infer_baseline_bypass(rows, config)),
            other => Err(format!("unknown infer arm: {other}")),
        }
    };

    let want = threads.max(1);
    if rayon::current_num_threads() == want {
        return run();
    }
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(want)
        .build()
        .unwrap();
    pool.install(run)
}
