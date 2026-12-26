//! The schemas of rows as interned states: each distinct subtree a row's schema holds is
//! stored once, and the rows' trees share them. A row's state is what its own builder
//! holds after `add_object` (schemas made only from values, so without keywords, and
//! with only the object, list and scalar strategies), built as the lexer reads the row's
//! text (`tape::read`), without a token tape or a node per value.
//!
//! `add_object` of a value on a node gives the node joined with the value's own state
//! (`join`): properties and strategies in the order they are first seen, `required`
//! intersected, `integer` widened to `number`. That join is memoised, and joining a state
//! with itself is the state, so the items of a long list cost one lookup each.
//!
//! Merging rows into the inference builder (`SchemaNode::absorb_interned`) reads these
//! states, as `absorb` reads the rows' builders. Absorbing a state into a node again,
//! after anything else, leaves the node as it is, so a node skips the states it has
//! absorbed (known by their schema hash, which covers all `absorb` reads): a subtree the
//! rows repeat at a node is merged there once.

use crate::tape::{read, unescape, Invalid, Sink};
use rustc_hash::FxHashMap;

/// A state: a node's strategies.
pub(crate) type StateId = u32;
/// A property name.
pub(crate) type KeyId = u32;
/// A row's state and schema hash, or `None` for a row inference skips.
pub(crate) type RowState = Option<(StateId, u64)>;

/// A strategy of a row's node, as `add_object` creates it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Strat {
    /// An object, by its interned properties and `required`
    Object(u32),
    /// A list, by its items' state
    List(StateId),
    Null,
    Boolean,
    /// A number, `number` once a float was seen (else `integer`)
    Number(bool),
    String,
}

impl Strat {
    fn same_kind(self, other: Strat) -> bool {
        std::mem::discriminant(&self) == std::mem::discriminant(&other)
    }
}

/// An object's properties, in the order first seen, and the indices of those every object
/// held (`required`), ascending.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Obj {
    pub(crate) props: Box<[(KeyId, StateId)]>,
    pub(crate) required: Box<[u32]>,
}

/// Something these states do not reproduce exactly: the rows take the usual path.
pub(crate) struct Unsupported;

/// The empty state: a node no value was added to (the items of an empty list).
const EMPTY: StateId = 0;
const NULL: StateId = 1;
const BOOLEAN: StateId = 2;
const INTEGER: StateId = 3;
const FLOAT: StateId = 4;
const STRING: StateId = 5;

/// The length from which `ListStrategy::add_object` merges a list's items in parallel.
const LONG_LIST: usize = 10;

/// The states of some rows, each distinct one stored once.
pub(crate) struct RowStates {
    keys: Vec<Box<str>>,
    key_ids: FxHashMap<Box<str>, KeyId>,
    states: Vec<Box<[Strat]>>,
    state_ids: FxHashMap<Box<[Strat]>, StateId>,
    objs: Vec<Obj>,
    obj_ids: FxHashMap<Obj, u32>,
    /// The state of an object as a row holds it (every property required), by its
    /// properties: found again without building its `Obj`
    row_objects: FxHashMap<Box<[(KeyId, StateId)]>, StateId>,
    /// The state of a list, by its items' state
    lists: FxHashMap<StateId, StateId>,
    joins: FxHashMap<(StateId, StateId), StateId>,
    /// Each state's schema hash, once computed (`hash`)
    hashes: Vec<Option<u64>>,
    /// Whether each state's tree holds a node of both an object and a list, once found
    mixed: Vec<Option<bool>>,
    key_hashes: Vec<u64>,
    /// Scratch: an object's members while it is read
    members: Vec<(KeyId, StateId)>,
    /// The previous row's keys and objects (row objects' states), by their position in it:
    /// a row shaped as the one before finds them by comparing rather than by hash
    last_keys: Vec<KeyId>,
    last_objects: Vec<StateId>,
    /// The position in the row of the next key and of the next object to end
    key_at: usize,
    object_at: usize,
    /// Key positions of wide objects read before, cleared, for the next to reuse
    position_maps: Vec<FxHashMap<KeyId, usize>>,
}

impl RowStates {
    pub(crate) fn new() -> Self {
        let mut states = RowStates {
            keys: Vec::new(),
            key_ids: FxHashMap::default(),
            states: Vec::new(),
            state_ids: FxHashMap::default(),
            objs: Vec::new(),
            obj_ids: FxHashMap::default(),
            row_objects: FxHashMap::default(),
            lists: FxHashMap::default(),
            joins: FxHashMap::default(),
            hashes: Vec::new(),
            mixed: Vec::new(),
            key_hashes: Vec::new(),
            members: Vec::new(),
            last_keys: Vec::new(),
            last_objects: Vec::new(),
            key_at: 0,
            object_at: 0,
            position_maps: Vec::new(),
        };
        for strats in [
            &[][..],
            &[Strat::Null],
            &[Strat::Boolean],
            &[Strat::Number(false)],
            &[Strat::Number(true)],
            &[Strat::String],
        ] {
            states.state(strats);
        }
        states
    }

    pub(crate) fn strats(&self, state: StateId) -> &[Strat] {
        &self.states[state as usize]
    }

    pub(crate) fn obj(&self, obj: u32) -> &Obj {
        &self.objs[obj as usize]
    }

    pub(crate) fn key(&self, key: KeyId) -> &str {
        &self.keys[key as usize]
    }

    /// The state's identity among all the rows' blocks: its schema hash. `absorb` reads
    /// no more of a node than that hash does (its strategies in schema order, an object's
    /// properties in order and its `required`), so states that hash equal absorb alike.
    pub(crate) fn identity(&self, state: StateId) -> u64 {
        self.hashes[state as usize].expect("a row's states are hashed")
    }

    fn state(&mut self, strats: &[Strat]) -> StateId {
        if let Some(&id) = self.state_ids.get(strats) {
            return id;
        }
        let id = self.states.len() as StateId;
        self.states.push(strats.into());
        self.hashes.push(None);
        self.mixed.push(None);
        self.state_ids.insert(strats.into(), id);
        id
    }

    fn object(&mut self, obj: Obj) -> StateId {
        let id = match self.obj_ids.get(&obj) {
            Some(&id) => id,
            None => {
                let id = self.objs.len() as u32;
                self.objs.push(obj.clone());
                self.obj_ids.insert(obj, id);
                id
            }
        };
        self.state(&[Strat::Object(id)])
    }

    /// The state of an object a row holds, of these properties, all of them required.
    fn row_object(&mut self, first: usize) -> StateId {
        let at = self.object_at;
        self.object_at += 1;
        // The previous row's object here, if it has these properties
        if let Some(&state) = self.last_objects.get(at) {
            let [Strat::Object(obj)] = *self.strats(state) else {
                unreachable!("a row object's state is its object")
            };
            if *self.objs[obj as usize].props == self.members[first..] {
                #[cfg(feature = "cost-counters")]
                crate::cost_counters::inc(&crate::cost_counters::ids::row_obj_pos_hit);
                self.members.truncate(first);
                return state;
            }
        }
        let state = self.new_row_object(first);
        match self.last_objects.get_mut(at) {
            Some(last) => *last = state,
            None => self.last_objects.push(state),
        }
        state
    }

    fn new_row_object(&mut self, first: usize) -> StateId {
        if let Some(&state) = self.row_objects.get(&self.members[first..]) {
            #[cfg(feature = "cost-counters")]
            crate::cost_counters::inc(&crate::cost_counters::ids::row_obj_hash_hit);
            self.members.truncate(first);
            return state;
        }
        #[cfg(feature = "cost-counters")]
        crate::cost_counters::inc(&crate::cost_counters::ids::row_obj_new);
        let props: Box<[(KeyId, StateId)]> = self.members[first..].into();
        self.members.truncate(first);
        let required = (0..props.len() as u32).collect();
        let state = self.object(Obj {
            props: props.clone(),
            required,
        });
        self.row_objects.insert(props, state);
        state
    }

    /// The id of a row's next key: the previous row's key at its position, if it is the
    /// same text.
    #[inline]
    fn row_key(&mut self, key: &str) -> KeyId {
        let at = self.key_at;
        self.key_at += 1;
        if let Some(&last) = self.last_keys.get(at) {
            if *self.keys[last as usize] == *key {
                #[cfg(feature = "cost-counters")]
                crate::cost_counters::inc(&crate::cost_counters::ids::row_key_pos_hit);
                return last;
            }
        }
        let id = self.key_id(key);
        match self.last_keys.get_mut(at) {
            Some(last) => *last = id,
            None => self.last_keys.push(id),
        }
        id
    }

    fn key_id(&mut self, key: &str) -> KeyId {
        if let Some(&id) = self.key_ids.get(key) {
            #[cfg(feature = "cost-counters")]
            crate::cost_counters::inc(&crate::cost_counters::ids::row_key_hash_hit);
            return id;
        }
        #[cfg(feature = "cost-counters")]
        crate::cost_counters::inc(&crate::cost_counters::ids::row_key_insert_new);
        let id = self.keys.len() as KeyId;
        self.keys.push(key.into());
        self.key_hashes
            .push(xxhash_rust::xxh64::xxh64(key.as_bytes(), 0));
        self.key_ids.insert(key.into(), id);
        id
    }

    /// The state of a node that had `a`'s values added and then `b`'s: `add_object` of
    /// `b`'s values on `a`.
    fn join(&mut self, a: StateId, b: StateId) -> StateId {
        if a == b || b == EMPTY {
            #[cfg(feature = "cost-counters")]
            crate::cost_counters::inc(&crate::cost_counters::ids::list_join_eq);
            return a;
        }
        if a == EMPTY {
            #[cfg(feature = "cost-counters")]
            crate::cost_counters::inc(&crate::cost_counters::ids::list_join_eq);
            return b;
        }
        if let Some(&joined) = self.joins.get(&(a, b)) {
            #[cfg(feature = "cost-counters")]
            crate::cost_counters::inc(&crate::cost_counters::ids::list_join_memo_hit);
            return joined;
        }
        #[cfg(feature = "cost-counters")]
        crate::cost_counters::inc(&crate::cost_counters::ids::list_join_compute);
        let mut strats: Vec<Strat> = self.strats(a).to_vec();
        for i in 0..self.strats(b).len() {
            let other = self.strats(b)[i];
            match strats.iter().position(|s| s.same_kind(other)) {
                Some(at) => strats[at] = self.join_strat(strats[at], other),
                None => strats.push(other),
            }
        }
        let joined = self.state(&strats);
        self.joins.insert((a, b), joined);
        joined
    }

    fn join_strat(&mut self, a: Strat, b: Strat) -> Strat {
        match (a, b) {
            (Strat::Object(a), Strat::Object(b)) if a != b => {
                let (oa, ob) = (&self.objs[a as usize], &self.objs[b as usize]);
                let mut props = oa.props.to_vec();
                let b_props = ob.props.clone();
                // Where each of `b`'s properties is in `props`, if it is: `required` is where
                // every object of both held the key
                let at: Vec<Option<usize>> = if props.len() > 16 {
                    let index: FxHashMap<KeyId, usize> = props
                        .iter()
                        .enumerate()
                        .map(|(i, &(k, _))| (k, i))
                        .collect();
                    b_props.iter().map(|(k, _)| index.get(k).copied()).collect()
                } else {
                    b_props
                        .iter()
                        .map(|&(key, _)| props.iter().position(|&(k, _)| k == key))
                        .collect()
                };
                let mut required_in_b = vec![false; props.len()];
                for &i in ob.required.iter() {
                    if let Some(p) = at[i as usize] {
                        required_in_b[p] = true;
                    }
                }
                let required: Box<[u32]> = oa
                    .required
                    .iter()
                    .copied()
                    .filter(|&i| required_in_b[i as usize])
                    .collect();
                for (i, &(key, state)) in b_props.iter().enumerate() {
                    match at[i] {
                        Some(p) => props[p].1 = self.join(props[p].1, state),
                        None => props.push((key, state)),
                    }
                }
                let obj = Obj {
                    props: props.into(),
                    required,
                };
                let id = match self.obj_ids.get(&obj) {
                    Some(&id) => id,
                    None => {
                        let id = self.objs.len() as u32;
                        self.objs.push(obj.clone());
                        self.obj_ids.insert(obj, id);
                        id
                    }
                };
                Strat::Object(id)
            }
            (Strat::List(a), Strat::List(b)) => Strat::List(self.join(a, b)),
            (Strat::Number(a), Strat::Number(b)) => Strat::Number(a || b),
            (a, _) => a,
        }
    }

    /// The state of a row's builder, and its schema hash, or `None` for a row inference
    /// skips (nothing but whitespace). `Unsupported` where the usual path might read the
    /// row differently: a row with more than one line or that is not an object (without
    /// `wrap_root`), text `serde_json` rejects as a `Value`, numbers simd-json rejects, and
    /// a long list whose items hold a node of both an object and a list.
    pub(crate) fn row(
        &mut self,
        row: &str,
        ndjson: bool,
        wrap_root: Option<&str>,
    ) -> Result<RowState, Unsupported> {
        if row.trim().is_empty() {
            return Ok(None);
        }
        let text = if ndjson {
            // Each line is a document of its own there
            if row.contains('\n') {
                return Err(Unsupported);
            }
            row.trim()
        } else {
            row
        };
        // Text the lexer accepts is an object where it opens with a brace
        let is_object = text.trim_start().starts_with('{');
        match wrap_root {
            None if !is_object => return Err(Unsupported),
            // Without a delimiter the usual path splits the text where its braces close, a
            // brace in the wrapping key counted too
            Some(field) if !ndjson && field.contains(['{', '}']) => return Err(Unsupported),
            _ => {}
        }
        if !ndjson && !read_whole(text, wrap_root.is_some()) {
            return Err(Unsupported);
        }
        (self.key_at, self.object_at) = (0, 0);
        let mut state = read(text, &mut States { states: self, text }).map_err(|_| Unsupported)?;
        if let Some(field) = wrap_root {
            let key = self.key_id(field);
            state = self.object(Obj {
                props: Box::new([(key, state)]),
                required: Box::new([0]),
            });
        }
        Ok(Some((state, self.hash(state))))
    }

    /// Whether a node of the state's tree holds both an object and a list.
    fn mixed(&mut self, state: StateId) -> bool {
        if let Some(mixed) = self.mixed[state as usize] {
            return mixed;
        }
        let strats = self.strats(state).to_vec();
        let mut mixed = strats.iter().any(|s| matches!(s, Strat::Object(_)))
            && strats.iter().any(|s| matches!(s, Strat::List(_)));
        for s in strats {
            if mixed {
                break;
            }
            mixed = match s {
                Strat::Object(o) => {
                    let props = self.objs[o as usize].props.clone();
                    props.iter().any(|&(_, child)| self.mixed(child))
                }
                Strat::List(items) => self.mixed(items),
                _ => false,
            };
        }
        self.mixed[state as usize] = Some(mixed);
        mixed
    }

    /// The state's schema hash: equal for states whose schemas `hash_schema` hashes equal
    /// (the strategies without more than a type in sorted order, after the others in
    /// theirs; an object's properties in order, with their states' hashes, and its sorted
    /// `required`), computed once per state from its parts' hashes.
    pub(crate) fn hash(&mut self, state: StateId) -> u64 {
        if let Some(h) = self.hashes[state as usize] {
            return h;
        }
        #[cfg(feature = "cost-counters")]
        crate::cost_counters::inc(&crate::cost_counters::ids::state_hash_node);
        let strats = self.strats(state).to_vec();
        let mut parts: Vec<u64> = vec![0x4e4f4445];
        let mut bare: Vec<&'static str> = Vec::new();
        for s in strats {
            match s {
                Strat::Object(o) if !self.objs[o as usize].props.is_empty() => {
                    let h = self.hash_obj(o);
                    parts.push(h);
                }
                Strat::List(items) => {
                    let h = self.hash(items);
                    parts.extend([0x4c495354, h]);
                }
                s => bare.push(bare_type(s)),
            }
        }
        bare.sort_unstable();
        parts.push(0x42415245);
        parts.extend(
            bare.iter()
                .map(|t| xxhash_rust::xxh64::xxh64(t.as_bytes(), 1)),
        );
        let h = hash_words(&parts);
        self.hashes[state as usize] = Some(h);
        h
    }

    fn hash_obj(&mut self, o: u32) -> u64 {
        let obj = self.objs[o as usize].clone();
        let mut parts: Vec<u64> = vec![0x4f424a, obj.props.len() as u64];
        for &(key, state) in obj.props.iter() {
            parts.push(self.key_hashes[key as usize]);
            parts.push(self.hash(state));
        }
        let mut required: Vec<&str> = obj
            .required
            .iter()
            .map(|&i| self.key(obj.props[i as usize].0))
            .collect();
        #[cfg(feature = "cost-counters")]
        {
            crate::cost_counters::add(&crate::cost_counters::ids::required_sort_key, required.len() as u64);
            crate::cost_counters::add(&crate::cost_counters::ids::state_hash_obj_req_rehash, required.len() as u64);
        }
        required.sort_unstable();
        parts.push(required.len() as u64);
        parts.extend(
            required
                .iter()
                .map(|k| xxhash_rust::xxh64::xxh64(k.as_bytes(), 0)),
        );
        hash_words(&parts)
    }

    /// The strategies in the order `SchemaNode::schema_order` gives them: those with more
    /// than a type as they stand, then the bare ones by their type's name.
    pub(crate) fn schema_order(&self, strats: &[Strat]) -> Vec<Strat> {
        let (mut bare, mut ordered): (Vec<Strat>, Vec<Strat>) =
            strats.iter().partition(|s| self.is_bare(**s));
        bare.sort_by_key(|s| bare_type(*s));
        ordered.extend(bare);
        ordered
    }

    /// Whether the strategy's schema is nothing but its type.
    pub(crate) fn is_bare(&self, s: Strat) -> bool {
        match s {
            Strat::Object(o) => self.objs[o as usize].props.is_empty(),
            Strat::List(_) => false,
            _ => true,
        }
    }
}

/// The type a bare strategy's schema gives.
fn bare_type(s: Strat) -> &'static str {
    match s {
        Strat::Object(_) => "object",
        Strat::List(_) => "array",
        Strat::Null => "null",
        Strat::Boolean => "boolean",
        Strat::Number(false) => "integer",
        Strat::Number(true) => "number",
        Strat::String => "string",
    }
}

fn hash_words(words: &[u64]) -> u64 {
    let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
    xxhash_rust::xxh64::xxh64(&bytes, 0x9e37_79b9)
}

/// A number's state: an integer that fits an `i64` is one, any other number a float (an
/// integer above `i64::MAX` too, as no Avro `long` or Arrow `Int64` holds it). simd-json
/// rejects a negative integer below `i64::MIN`, and floats near the end of `f64`'s range.
/// Whether the usual path, without a delimiter, reads `text` (one object, inside the
/// wrapping object's braces when `wrapped`) as one document. It splits the text after each
/// `}` that brings its count of braces, those inside strings too, back to zero, and reads
/// each piece apart: no `}` before the end may do so.
fn read_whole(text: &str, wrapped: bool) -> bool {
    #[cfg(feature = "cost-counters")]
    crate::cost_counters::add(&crate::cost_counters::ids::read_whole_byte, text.len() as u64);
    let text = text.trim_end().as_bytes();
    let mut depth = i32::from(wrapped);
    for i in memchr::memchr2_iter(b'{', b'}', text) {
        if text[i] == b'{' {
            depth += 1;
        } else {
            depth -= 1;
            // The wrapping object's own `}` comes after the text
            if depth == 0 && (wrapped || i + 1 < text.len()) {
                return false;
            }
        }
    }
    true
}

fn number_kind(text: &str) -> Result<StateId, Unsupported> {
    let integer = !text.contains(['.', 'e', 'E']);
    if integer {
        if text.starts_with('-') {
            return text
                .parse::<i64>()
                .map(|_| INTEGER)
                .map_err(|_| Unsupported);
        }
        return Ok(if text.parse::<i64>().is_ok() {
            INTEGER
        } else {
            FLOAT
        });
    }
    match text.parse::<f64>() {
        Ok(f) if f.abs() < 1e308 => Ok(FLOAT),
        _ => Err(Unsupported),
    }
}

/// Interning as the lexer reads a row (`tape::read`): each value's state, found as
/// `RowStates::row` once found it from the row's tape. A refusal (`Invalid`) is a row these
/// states do not reproduce: a number simd-json rejects, a long list of mixed items.
struct States<'r, 't> {
    states: &'r mut RowStates,
    text: &'t str,
}

/// An object while its members are read: where its members start among the scratch ones,
/// the positions of its keys once it has many (a wide object's keys are found again by
/// hash, a narrow one's in turn), and the key of the member being read.
struct OpenObject {
    first: usize,
    positions: Option<FxHashMap<KeyId, usize>>,
    key: KeyId,
}

/// The number of members from which an object's keys are found again by hash.
const WIDE: usize = 16;

impl Sink for States<'_, '_> {
    type Value = StateId;
    /// The items' state so far
    type List = StateId;
    type Object = OpenObject;

    #[inline]
    fn null(&mut self) -> StateId {
        NULL
    }

    #[inline]
    fn boolean(&mut self, _: bool) -> StateId {
        BOOLEAN
    }

    #[inline]
    fn string(&mut self, _: u32, _: u32, _: bool) -> StateId {
        STRING
    }

    #[inline]
    fn number(&mut self, start: u32, end: u32, short_integer: bool) -> Result<StateId, Invalid> {
        if short_integer {
            return Ok(INTEGER);
        }
        number_kind(&self.text[start as usize..end as usize]).map_err(|_| Invalid)
    }

    #[inline]
    fn open_list(&mut self) -> StateId {
        EMPTY
    }

    #[inline]
    fn item(&mut self, items: &mut StateId, item: StateId) {
        *items = self.states.join(*items, item);
    }

    #[inline]
    fn close_list(&mut self, items: StateId, len: u32) -> Result<StateId, Invalid> {
        let states = &mut *self.states;
        // `ListStrategy::add_object` merges the items of a list this long in parallel
        // pieces by `absorb`, which puts a piece's bare objects after its lists: where a
        // node of the items holds both, the order depends on where rayon split
        if len as usize >= LONG_LIST && states.mixed(items) {
            return Err(Invalid);
        }
        Ok(match states.lists.get(&items) {
            Some(&state) => state,
            None => {
                let state = states.state(&[Strat::List(items)]);
                states.lists.insert(items, state);
                state
            }
        })
    }

    #[inline]
    fn open_object(&mut self) -> OpenObject {
        OpenObject {
            first: self.states.members.len(),
            positions: None,
            key: 0,
        }
    }

    #[inline]
    fn key(&mut self, object: &mut OpenObject, start: u32, end: u32, escaped: bool) {
        let text = &self.text[start as usize..end as usize];
        object.key = if escaped {
            self.states.row_key(&unescape(text))
        } else {
            self.states.row_key(text)
        };
    }

    #[inline]
    fn member(&mut self, object: &mut OpenObject, value: StateId) {
        let states = &mut *self.states;
        let (first, key) = (object.first, object.key);
        let members = states.members.len() - first;
        if object.positions.is_none() && members == WIDE {
            #[cfg(feature = "cost-counters")]
            crate::cost_counters::inc(&crate::cost_counters::ids::prop_wide_map_activate);
            let positions = states.members[first..]
                .iter()
                .enumerate()
                .map(|(at, &(k, _))| (k, first + at));
            // A key given again is the first one's position
            let mut map = states.position_maps.pop().unwrap_or_default();
            for (k, at) in positions {
                #[cfg(feature = "cost-counters")]
                crate::cost_counters::inc(&crate::cost_counters::ids::prop_wide_map_insert);
                map.entry(k).or_insert(at);
            }
            object.positions = Some(map);
        }
        // A key given again adds its value to the same property
        let seen = match &mut object.positions {
            Some(positions) => {
                #[cfg(feature = "cost-counters")]
                crate::cost_counters::inc(&crate::cost_counters::ids::prop_wide_map_insert);
                let next = states.members.len();
                match positions.entry(key) {
                    std::collections::hash_map::Entry::Occupied(at) => Some(*at.get()),
                    std::collections::hash_map::Entry::Vacant(slot) => {
                        slot.insert(next);
                        None
                    }
                }
            }
            None => {
                #[cfg(feature = "cost-counters")]
                crate::cost_counters::add(&crate::cost_counters::ids::prop_linear_probe, members as u64);
                states.members[first..]
                    .iter()
                    .position(|&(k, _)| k == key)
                    .map(|at| first + at)
            }
        };
        match seen {
            Some(at) => states.members[at].1 = states.join(states.members[at].1, value),
            None => states.members.push((key, value)),
        }
    }

    #[inline]
    fn close_object(&mut self, object: OpenObject, _: u32, _: bool) -> StateId {
        if let Some(mut map) = object.positions {
            map.clear();
            self.states.position_maps.push(map);
        }
        self.states.row_object(object.first)
    }
}

#[cfg(feature = "m1-early-map")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EarlyMapPolicy {
    StrictNonEmpty,
    AllowEmptyObjects,
}

#[cfg(feature = "m1-early-map")]
impl EarlyMapPolicy {
    pub(crate) fn from_env() -> Self {
        match std::env::var("GENSON_M1_POLICY").as_deref() {
            Ok("strict") | Ok("strictNonEmpty") => EarlyMapPolicy::StrictNonEmpty,
            _ => EarlyMapPolicy::AllowEmptyObjects,
        }
    }
}

#[cfg(feature = "m1-early-map")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EarlyMapVal {
    Unseen,
    EmptyObj,
    /// `state` is strictly one of `{BOOLEAN, INTEGER, FLOAT, STRING}`.
    Homogeneous(StateId),
    Rejected,
}

#[cfg(feature = "m1-early-map")]
impl EarlyMapVal {
    #[inline]
    pub(crate) fn combine(self, other: Self) -> Self {
        match (self, other) {
            (EarlyMapVal::Unseen, b) => b,
            (a, EarlyMapVal::Unseen) => a,
            (EarlyMapVal::Rejected, _) | (_, EarlyMapVal::Rejected) => EarlyMapVal::Rejected,
            (EarlyMapVal::EmptyObj, EarlyMapVal::EmptyObj) => EarlyMapVal::EmptyObj,
            (EarlyMapVal::EmptyObj, EarlyMapVal::Homogeneous(t))
            | (EarlyMapVal::Homogeneous(t), EarlyMapVal::EmptyObj) => EarlyMapVal::Homogeneous(t),
            (EarlyMapVal::Homogeneous(t1), EarlyMapVal::Homogeneous(t2)) => {
                if t1 == t2 {
                    EarlyMapVal::Homogeneous(t1)
                } else {
                    EarlyMapVal::Rejected
                }
            }
        }
    }
}

/// Zero-alloc `Sink` for `m1-early-map` Case A (`wrap_root = Some(w)` forced `"map"`).
/// Relies on `tape::Lexer::string()` validating UTF-8, escapes, control chars, and
/// surrogates before calling `Sink::key`, so admitted map keys skip `unescape()`.
#[cfg(feature = "m1-early-map")]
struct EarlyMapSink<'t> {
    text: &'t str,
    policy: EarlyMapPolicy,
    depth: usize,
    val: EarlyMapVal,
    aborted: bool,
    #[cfg(feature = "cost-counters")]
    entries: u64,
}

#[cfg(feature = "m1-early-map")]
impl Sink for EarlyMapSink<'_> {
    type Value = ();
    type List = ();
    type Object = ();

    #[inline]
    fn null(&mut self) {
        self.aborted = true;
    }

    #[inline]
    fn boolean(&mut self, _: bool) {
        if self.depth != 1 || self.aborted {
            self.aborted = true;
            return;
        }
        self.val = self.val.combine(EarlyMapVal::Homogeneous(BOOLEAN));
        if self.val == EarlyMapVal::Rejected {
            self.aborted = true;
        }
    }

    #[inline]
    fn string(&mut self, _: u32, _: u32, _: bool) {
        if self.depth != 1 || self.aborted {
            self.aborted = true;
            return;
        }
        self.val = self.val.combine(EarlyMapVal::Homogeneous(STRING));
        if self.val == EarlyMapVal::Rejected {
            self.aborted = true;
        }
    }

    #[inline]
    fn number(&mut self, start: u32, end: u32, short_integer: bool) -> Result<(), Invalid> {
        if self.depth != 1 || self.aborted {
            self.aborted = true;
            return Err(Invalid);
        }
        let tag = if short_integer {
            INTEGER
        } else {
            number_kind(&self.text[start as usize..end as usize]).map_err(|_| Invalid)?
        };
        self.val = self.val.combine(EarlyMapVal::Homogeneous(tag));
        if self.val == EarlyMapVal::Rejected {
            self.aborted = true;
            return Err(Invalid);
        }
        Ok(())
    }

    #[inline]
    fn open_list(&mut self) {
        self.aborted = true;
    }

    #[inline]
    fn item(&mut self, _: &mut (), _: ()) {
        self.aborted = true;
    }

    #[inline]
    fn close_list(&mut self, _: (), _: u32) -> Result<(), Invalid> {
        Err(Invalid)
    }

    #[inline]
    fn open_object(&mut self) {
        self.depth += 1;
        if self.depth > 1 {
            self.aborted = true;
        }
    }

    #[inline]
    fn key(&mut self, _: &mut (), _: u32, _: u32, _: bool) {
        // UTF-8/escape/surrogate validation already ran in Lexer::string().
        #[cfg(feature = "cost-counters")]
        {
            self.entries += 1;
        }
    }

    #[inline]
    fn member(&mut self, _: &mut (), _: ()) {}

    #[inline]
    fn close_object(&mut self, _: (), len: u32, _: bool) {
        if self.depth == 1 && len == 0 {
            if self.policy == EarlyMapPolicy::StrictNonEmpty {
                self.aborted = true;
            } else {
                self.val = self.val.combine(EarlyMapVal::EmptyObj);
            }
        }
        self.depth -= 1;
    }
}

#[cfg(feature = "m1-early-map")]
pub(crate) fn scan_early_map_wrapped_row(
    row: &str,
    ndjson: bool,
    wrap_root: &str,
    policy: EarlyMapPolicy,
) -> Result<Option<EarlyMapVal>, Unsupported> {
    if row.trim().is_empty() {
        return Ok(None);
    }
    let text = if ndjson {
        if row.contains('\n') {
            return Err(Unsupported);
        }
        row.trim()
    } else {
        row
    };
    if !ndjson && wrap_root.contains(['{', '}']) {
        return Err(Unsupported);
    }
    if !ndjson && !read_whole(text, true) {
        return Err(Unsupported);
    }
    if !text.trim_start().starts_with('{') {
        return Err(Unsupported);
    }
    let mut sink = EarlyMapSink {
        text,
        policy,
        depth: 0,
        val: EarlyMapVal::Unseen,
        aborted: false,
        #[cfg(feature = "cost-counters")]
        entries: 0,
    };
    read(text, &mut sink).map_err(|_| Unsupported)?;
    #[cfg(feature = "cost-counters")]
    {
        crate::cost_counters::add(&crate::cost_counters::ids::m1_admit_entry, sink.entries);
        crate::cost_counters::inc(&crate::cost_counters::ids::m1_admit_obj);
    }
    if sink.aborted {
        return Err(Unsupported);
    }
    match sink.val {
        EarlyMapVal::EmptyObj | EarlyMapVal::Homogeneous(_) => Ok(Some(sink.val)),
        _ => Err(Unsupported),
    }
}

/// Build a tiny synthetic `RowStates` holding `{"<wrap_root>": {"k": <scalar>}}` or
/// `{"<wrap_root>": {}}` for exact `CE1`/Avro/`schema_uri`/`processed_count` emission.
#[cfg(feature = "m1-early-map")]
pub(crate) fn make_wrapped_proxy_states(wrap_root: &str, val: EarlyMapVal) -> (RowStates, StateId) {
    let mut states = RowStates::new();
    let root_k = states.key_id(wrap_root);
    let inner = match val {
        EarlyMapVal::EmptyObj => states.object(Obj {
            props: Box::new([]),
            required: Box::new([]),
        }),
        EarlyMapVal::Homogeneous(scalar_state) => {
            let pk = states.key_id("__m1_proxy__");
            states.object(Obj {
                props: Box::new([(pk, scalar_state)]),
                required: Box::new([0]),
            })
        }
        _ => unreachable!("only admitted EarlyMapVal builds a proxy state"),
    };
    let root = states.object(Obj {
        props: Box::new([(root_k, inner)]),
        required: Box::new([0]),
    });
    let _ = states.hash(root);
    (states, root)
}

/// `Sink` for `m1-early-map` Case B (`wrap_root = None`, outer record containing
/// depth-1 forced-map scalar fields). Emits a canonical 1-entry proxy object
/// `{"__m1_proxy__": <scalar>}` for each admitted depth-1 forced-map object, and
/// aborts cleanly to baseline on any non-admissible shape (nested forced field name,
/// duplicate root forced key, outer null/non-object, inner null/non-scalar/mixed,
/// or `{}` under `StrictNonEmpty`).
#[cfg(feature = "m1-early-map")]
struct StatesCaseB<'r, 't, 'f> {
    states: &'r mut RowStates,
    text: &'t str,
    forced_maps: &'f std::collections::HashSet<&'f str>,
    policy: EarlyMapPolicy,
    field_stats: &'r mut FxHashMap<KeyId, EarlyMapVal>,
    depth: usize,
    root_forced_seen: Vec<KeyId>,
    active_forced: Option<(KeyId, EarlyMapVal, bool)>,
    in_forced_obj_depth: Option<usize>,
    aborted: bool,
    #[cfg(feature = "cost-counters")]
    admitted_entries: u64,
    #[cfg(feature = "cost-counters")]
    admitted_objs: u64,
}

#[cfg(feature = "m1-early-map")]
enum CaseBObj {
    Normal(OpenObject),
    Forced { key_id: KeyId, val: EarlyMapVal },
}

#[cfg(feature = "m1-early-map")]
impl Sink for StatesCaseB<'_, '_, '_> {
    type Value = StateId;
    type List = StateId;
    type Object = CaseBObj;

    #[inline]
    fn null(&mut self) -> StateId {
        if self.in_forced_obj_depth.is_some() || self.active_forced.is_some() {
            self.aborted = true;
        }
        NULL
    }

    #[inline]
    fn boolean(&mut self, _: bool) -> StateId {
        if self.in_forced_obj_depth.is_some() {
            if let Some((_, val, _)) = &mut self.active_forced {
                *val = val.combine(EarlyMapVal::Homogeneous(BOOLEAN));
                if *val == EarlyMapVal::Rejected {
                    self.aborted = true;
                }
            } else {
                self.aborted = true;
            }
        } else if self.active_forced.is_some() {
            self.aborted = true;
        }
        BOOLEAN
    }

    #[inline]
    fn string(&mut self, _: u32, _: u32, _: bool) -> StateId {
        if self.in_forced_obj_depth.is_some() {
            if let Some((_, val, _)) = &mut self.active_forced {
                *val = val.combine(EarlyMapVal::Homogeneous(STRING));
                if *val == EarlyMapVal::Rejected {
                    self.aborted = true;
                }
            } else {
                self.aborted = true;
            }
        } else if self.active_forced.is_some() {
            self.aborted = true;
        }
        STRING
    }

    #[inline]
    fn number(&mut self, start: u32, end: u32, short_integer: bool) -> Result<StateId, Invalid> {
        let tag = if short_integer {
            INTEGER
        } else {
            number_kind(&self.text[start as usize..end as usize]).map_err(|_| Invalid)?
        };
        if self.in_forced_obj_depth.is_some() {
            if let Some((_, val, _)) = &mut self.active_forced {
                *val = val.combine(EarlyMapVal::Homogeneous(tag));
                if *val == EarlyMapVal::Rejected {
                    self.aborted = true;
                    return Err(Invalid);
                }
            } else {
                self.aborted = true;
                return Err(Invalid);
            }
        } else if self.active_forced.is_some() {
            self.aborted = true;
            return Err(Invalid);
        }
        Ok(tag)
    }

    #[inline]
    fn open_list(&mut self) -> StateId {
        if self.in_forced_obj_depth.is_some() || self.active_forced.is_some() {
            self.aborted = true;
        }
        EMPTY
    }

    #[inline]
    fn item(&mut self, items: &mut StateId, item: StateId) {
        if !self.aborted {
            *items = self.states.join(*items, item);
        }
    }

    #[inline]
    fn close_list(&mut self, items: StateId, len: u32) -> Result<StateId, Invalid> {
        if self.aborted {
            return Err(Invalid);
        }
        let states = &mut *self.states;
        if len as usize >= LONG_LIST && states.mixed(items) {
            return Err(Invalid);
        }
        Ok(match states.lists.get(&items) {
            Some(&state) => state,
            None => {
                let state = states.state(&[Strat::List(items)]);
                states.lists.insert(items, state);
                state
            }
        })
    }

    #[inline]
    fn open_object(&mut self) -> CaseBObj {
        self.depth += 1;
        if self.in_forced_obj_depth.is_some() {
            // Nested object inside forced map value -> reject to baseline.
            self.aborted = true;
            return CaseBObj::Forced {
                key_id: 0,
                val: EarlyMapVal::Rejected,
            };
        }
        if self.depth == 2 {
            if let Some((key_id, _, entered)) = &mut self.active_forced {
                *entered = true;
                self.in_forced_obj_depth = Some(2);
                return CaseBObj::Forced {
                    key_id: *key_id,
                    val: EarlyMapVal::EmptyObj,
                };
            }
        }
        CaseBObj::Normal(OpenObject {
            first: self.states.members.len(),
            positions: None,
            key: 0,
        })
    }

    #[inline]
    fn key(&mut self, object: &mut CaseBObj, start: u32, end: u32, escaped: bool) {
        match object {
            CaseBObj::Forced { .. } => {
                // Skip unescape/intern on admitted forced-map entry keys.
                #[cfg(feature = "cost-counters")]
                {
                    self.admitted_entries += 1;
                }
            }
            CaseBObj::Normal(open) => {
                let text = &self.text[start as usize..end as usize];
                let unescaped;
                let key_str: &str = if escaped {
                    unescaped = unescape(text);
                    &unescaped
                } else {
                    text
                };
                let key_id = self.states.row_key(key_str);
                open.key = key_id;
                if self.forced_maps.contains(key_str) {
                    if self.depth == 1 {
                        if self.root_forced_seen.contains(&key_id) {
                            self.aborted = true;
                        } else {
                            self.root_forced_seen.push(key_id);
                            self.active_forced = Some((key_id, EarlyMapVal::Unseen, false));
                        }
                    } else {
                        // Forced-map key at depth >= 2 -> reject to baseline.
                        self.aborted = true;
                    }
                }
            }
        }
    }

    #[inline]
    fn member(&mut self, object: &mut CaseBObj, value: StateId) {
        match object {
            CaseBObj::Forced { val, .. } => {
                let scalar_val = match value {
                    BOOLEAN | INTEGER | FLOAT | STRING => EarlyMapVal::Homogeneous(value),
                    _ => EarlyMapVal::Rejected,
                };
                *val = val.combine(scalar_val);
                if *val == EarlyMapVal::Rejected {
                    self.aborted = true;
                }
            }
            CaseBObj::Normal(open) => {
                if self.depth == 1 {
                    if let Some((_, _, entered)) = self.active_forced.take() {
                        if !entered {
                            // Forced-map field value was non-object (null/scalar/array) -> reject.
                            self.aborted = true;
                        }
                    }
                }
                if self.aborted {
                    return;
                }
                let states = &mut *self.states;
                let (first, key) = (open.first, open.key);
                let members = states.members.len() - first;
                if open.positions.is_none() && members == WIDE {
                    let positions = states.members[first..]
                        .iter()
                        .enumerate()
                        .map(|(at, &(k, _))| (k, first + at));
                    let mut map = states.position_maps.pop().unwrap_or_default();
                    for (k, at) in positions {
                        map.entry(k).or_insert(at);
                    }
                    open.positions = Some(map);
                }
                let seen = match &mut open.positions {
                    Some(positions) => {
                        let next = states.members.len();
                        match positions.entry(key) {
                            std::collections::hash_map::Entry::Occupied(at) => Some(*at.get()),
                            std::collections::hash_map::Entry::Vacant(slot) => {
                                slot.insert(next);
                                None
                            }
                        }
                    }
                    None => states.members[first..]
                        .iter()
                        .position(|&(k, _)| k == key)
                        .map(|at| first + at),
                };
                match seen {
                    Some(at) => states.members[at].1 = states.join(states.members[at].1, value),
                    None => states.members.push((key, value)),
                }
            }
        }
    }

    #[inline]
    fn close_object(&mut self, object: CaseBObj, _: u32, _: bool) -> StateId {
        match object {
            CaseBObj::Forced { key_id, val } => {
                self.depth -= 1;
                if self.in_forced_obj_depth == Some(self.depth + 1) {
                    self.in_forced_obj_depth = None;
                }
                if self.aborted {
                    return EMPTY;
                }
                match val {
                    EarlyMapVal::EmptyObj => {
                        if self.policy == EarlyMapPolicy::StrictNonEmpty {
                            self.aborted = true;
                            return EMPTY;
                        }
                        let entry = self
                            .field_stats
                            .entry(key_id)
                            .or_insert(EarlyMapVal::Unseen);
                        *entry = entry.combine(EarlyMapVal::EmptyObj);
                        if *entry == EarlyMapVal::Rejected {
                            self.aborted = true;
                            return EMPTY;
                        }
                        #[cfg(feature = "cost-counters")]
                        {
                            self.admitted_objs += 1;
                        }
                        self.states.object(Obj {
                            props: Box::new([]),
                            required: Box::new([]),
                        })
                    }
                    EarlyMapVal::Homogeneous(scalar_state) => {
                        let entry = self
                            .field_stats
                            .entry(key_id)
                            .or_insert(EarlyMapVal::Unseen);
                        *entry = entry.combine(EarlyMapVal::Homogeneous(scalar_state));
                        if *entry == EarlyMapVal::Rejected {
                            self.aborted = true;
                            return EMPTY;
                        }
                        #[cfg(feature = "cost-counters")]
                        {
                            self.admitted_objs += 1;
                        }
                        let pk = self.states.key_id("__m1_proxy__");
                        self.states.object(Obj {
                            props: Box::new([(pk, scalar_state)]),
                            required: Box::new([0]),
                        })
                    }
                    _ => {
                        self.aborted = true;
                        EMPTY
                    }
                }
            }
            CaseBObj::Normal(open) => {
                self.depth -= 1;
                if let Some(mut map) = open.positions {
                    map.clear();
                    self.states.position_maps.push(map);
                }
                if self.aborted {
                    self.states.members.truncate(open.first);
                    return EMPTY;
                }
                self.states.row_object(open.first)
            }
        }
    }
}

#[cfg(feature = "m1-early-map")]
impl RowStates {
    pub(crate) fn row_early_map_case_b(
        &mut self,
        row: &str,
        ndjson: bool,
        forced_maps: &std::collections::HashSet<&str>,
        policy: EarlyMapPolicy,
        field_stats: &mut FxHashMap<KeyId, EarlyMapVal>,
    ) -> Result<RowState, Unsupported> {
        if row.trim().is_empty() {
            return Ok(None);
        }
        let text = if ndjson {
            if row.contains('\n') {
                return Err(Unsupported);
            }
            row.trim()
        } else {
            row
        };
        if !text.trim_start().starts_with('{') {
            return Err(Unsupported);
        }
        if !ndjson && !read_whole(text, false) {
            return Err(Unsupported);
        }
        (self.key_at, self.object_at) = (0, 0);
        let mut sink = StatesCaseB {
            states: self,
            text,
            forced_maps,
            policy,
            field_stats,
            depth: 0,
            root_forced_seen: Vec::new(),
            active_forced: None,
            in_forced_obj_depth: None,
            aborted: false,
            #[cfg(feature = "cost-counters")]
            admitted_entries: 0,
            #[cfg(feature = "cost-counters")]
            admitted_objs: 0,
        };
        let state = read(text, &mut sink).map_err(|_| Unsupported)?;
        #[cfg(feature = "cost-counters")]
        {
            crate::cost_counters::add(
                &crate::cost_counters::ids::m1_admit_entry,
                sink.admitted_entries,
            );
            crate::cost_counters::add(
                &crate::cost_counters::ids::m1_admit_obj,
                sink.admitted_objs,
            );
        }
        if sink.aborted {
            return Err(Unsupported);
        }
        Ok(Some((state, self.hash(state))))
    }
}

#[cfg(feature = "m1-forced-dag-bypass")]
impl RowStates {
    pub(crate) fn is_null_state(state: StateId) -> bool {
        state == NULL
    }

    pub(crate) fn has_forced_key(
        &self,
        state: StateId,
        forced_keys: &std::collections::HashSet<&str>,
        memo: &mut FxHashMap<StateId, bool>,
    ) -> bool {
        if let Some(&cached) = memo.get(&state) {
            return cached;
        }
        let mut found = false;
        for &s in self.strats(state) {
            if found {
                break;
            }
            match s {
                Strat::Object(o) => {
                    let obj = self.obj(o);
                    for &(k, v) in obj.props.iter() {
                        if forced_keys.contains(self.key(k))
                            || self.has_forced_key(v, forced_keys, memo)
                        {
                            found = true;
                            break;
                        }
                    }
                }
                Strat::List(items) => {
                    found = self.has_forced_key(items, forced_keys, memo);
                }
                _ => {}
            }
        }
        memo.insert(state, found);
        found
    }

    /// Convert a `RowStates` `StateId` directly into the exact `dag::Id` that
    /// `SchemaNode::to_dag` produces, memoized per `StateId`.
    pub(crate) fn state_to_dag(
        &self,
        state: StateId,
        dag: &mut crate::dag::Dag,
        memo: &mut FxHashMap<StateId, crate::dag::Id>,
    ) -> crate::dag::Id {
        use crate::dag::kw;
        if let Some(&id) = memo.get(&state) {
            return id;
        }
        #[cfg(feature = "cost-counters")]
        crate::cost_counters::inc(&crate::cost_counters::ids::m1_dag_forced_unique_states);
        let strats = self.strats(state);
        let id = if strats.is_empty() {
            dag.object(&[])
        } else if strats.len() == 1 {
            self.strat_to_dag(strats[0], dag, memo)
        } else {
            let mut items = Vec::with_capacity(strats.len());
            let mut bare_types: Vec<&'static str> = Vec::new();
            for &s in strats {
                if self.is_bare(s) {
                    bare_types.push(bare_type(s));
                } else {
                    items.push(self.strat_to_dag(s, dag, memo));
                }
            }
            if !bare_types.is_empty() {
                bare_types.sort_unstable();
                bare_types.dedup();
                if bare_types.len() == 1 {
                    let sym = dag.sym(bare_types[0]);
                    items.push(dag.typed(sym));
                } else {
                    let ts: Vec<crate::dag::Id> =
                        bare_types.iter().map(|t| dag.str(t)).collect();
                    let arr = dag.array(&ts);
                    items.push(dag.object(&[(kw::TYPE, arr)]));
                }
            }
            if items.len() == 1 {
                items[0]
            } else {
                let any_of = dag.array(&items);
                dag.object(&[(kw::ANY_OF, any_of)])
            }
        };
        memo.insert(state, id);
        id
    }

    fn strat_to_dag(
        &self,
        strat: Strat,
        dag: &mut crate::dag::Dag,
        memo: &mut FxHashMap<StateId, crate::dag::Id>,
    ) -> crate::dag::Id {
        use crate::dag::kw;
        match strat {
            Strat::Null => dag.typed(kw::NULL),
            Strat::Boolean => dag.typed(kw::BOOLEAN),
            Strat::Number(false) => dag.typed(kw::INTEGER),
            Strat::Number(true) => dag.typed(kw::NUMBER),
            Strat::String => dag.typed(kw::STRING),
            Strat::List(items) => {
                let items_id = self.state_to_dag(items, dag, memo);
                let arr_sym = dag.string(kw::ARRAY);
                dag.object(&[(kw::TYPE, arr_sym), (kw::ITEMS, items_id)])
            }
            Strat::Object(o) => {
                let obj = self.obj(o);
                if obj.props.is_empty() {
                    return dag.typed(kw::OBJECT);
                }
                let prop_entries: Vec<(crate::dag::Sym, crate::dag::Id)> = obj
                    .props
                    .iter()
                    .map(|&(k, v)| {
                        let k_sym = dag.sym(self.key(k));
                        let v_id = self.state_to_dag(v, dag, memo);
                        (k_sym, v_id)
                    })
                    .collect();
                let props_id = dag.object(&prop_entries);
                let obj_sym = dag.string(kw::OBJECT);
                if obj.required.is_empty() {
                    dag.object(&[(kw::TYPE, obj_sym), (kw::PROPERTIES, props_id)])
                } else {
                    let mut req_names: Vec<&str> = obj
                        .required
                        .iter()
                        .map(|&i| self.key(obj.props[i as usize].0))
                        .collect();
                    req_names.sort_unstable();
                    let req_ids: Vec<crate::dag::Id> =
                        req_names.iter().map(|k| dag.str(k)).collect();
                    let req_id = dag.array(&req_ids);
                    dag.object(&[
                        (kw::TYPE, obj_sym),
                        (kw::PROPERTIES, props_id),
                        (kw::REQUIRED, req_id),
                    ])
                }
            }
        }
    }
}

