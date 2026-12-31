//! Many rows read into one tree, in place: a value adds what it is to the node at its
//! position as the lexer reads it (`tape::read`), so a row makes no tree of its own and
//! nothing is merged but the trees of the blocks of rows that threads read side by side.
//!
//! The tree holds what `SchemaNode` holds after absorbing each row's schema in turn (rows
//! hold no schema keywords, so only objects, lists and scalars): properties in the order
//! first seen, those `required` the ones every object at that position held, `integer`
//! widened to `number`. It does not know the rows apart, so it cannot say how many had
//! distinct schemas (`SchemaInferenceResult::processed_count`): only the callers that want
//! the schema alone read rows this way (`infer_json_schema_only`).
//!
//! What a row's own tree would settle within that row is settled here by noting the last
//! row to put a list and an object at each node:
//! - a row's bare objects (`{}`) come after its lists in the order its strategies are
//!   absorbed, wherever in the row they stood (`SchemaNode::schema_order`);
//! - a long list that puts a list at a node where the row has put an object, or the reverse,
//!   is refused: at least whenever `RowStates` refuses it.
//!
//! A key's value is not given nodes of its own until the key has come back a few times: until
//! then its property holds the value's interned state (`RowStates`), which all the keys with
//! values of that shape share, so a map from ids, whose keys are ever new, does not fill the
//! tree with copies of one record. A state is what a row's value adds to a node, so its nodes
//! can be made later as if the value had been read into them (`Summary::put`).
//!
//! Rows that fill the tree with copies all the same are refused too (`Summary::repeats`), for
//! speed and memory.

use crate::dag::{kw, Dag, Id, Sym};
use crate::genson_rs::interned::{
    self, number_kind, row_text, RowStates, StateId, States, Strat, Unsupported, EMPTY, INTEGER,
    LONG_LIST,
};
use crate::tape::{read, unescape, Invalid, Sink};
use rayon::prelude::*;
use rustc_hash::{FxBuildHasher, FxHashMap, FxHashSet, FxHasher};
use std::hash::{Hash, Hasher};

/// A property name, by its index in `Summary::keys`.
type KeyId = u32;
type NodeId = u32;
type ObjectId = u32;

/// No object, or no items.
const NONE: u32 = u32::MAX;
const ROOT: NodeId = 0;
/// The number of properties beyond which an object's are found by hash.
const WIDE: usize = 16;

/// The number of nodes at which a tree is first looked at for copies (`Summary::repeats`).
const SMALL: usize = 4096;
/// How many times over a tree may hold its distinct parts. Wikidata's claims hold them up to 7
/// times, records of 10 or more fields under new keys more than 10.
const COPIES: usize = 8;

/// Set in a property's `node` where it has no nodes yet: the rest is its index in
/// `Summary::shared`.
const SHARED: u32 = 1 << 31;
/// How many values of one shape a property holds as a state before it is given nodes, which
/// further values are read into faster.
const RECURS: u32 = 8;
/// The number of states from which their sharing is judged, and how many values must share each
/// on average for new keys' values to go on being read as states.
const JUDGED: usize = 1024;
const SHARERS: usize = 4;

/// The scalars a node has held, a bit each, with the type each is, in the sorted order
/// that a list of types is written in (an empty object's, `object`, before `string`).
const BOOLEAN: u8 = 1;
const INTEGERS: u8 = 1 << 1;
const NULL: u8 = 1 << 2;
const FLOAT: u8 = 1 << 3;
const BARE_OBJECT: u8 = 1 << 4;
const STRING: u8 = 1 << 5;
const TYPES: [(u8, Sym); 6] = [
    (BOOLEAN, kw::BOOLEAN),
    (INTEGERS, kw::INTEGER),
    (NULL, kw::NULL),
    (FLOAT, kw::NUMBER),
    (BARE_OBJECT, kw::OBJECT),
    (STRING, kw::STRING),
];

/// Whether a node of both an object and a list held the list first.
#[derive(Clone, Copy, PartialEq)]
enum First {
    Object,
    List,
    /// The list, unless the row that put both here goes on to give the object a property
    ListIfBare,
}

/// Every value seen at one position.
#[derive(Clone, Copy)]
struct Node {
    scalars: u8,
    first: First,
    object: ObjectId,
    /// The node of its lists' items
    items: NodeId,
    /// The last row to put an object here, and a list
    object_row: u32,
    list_row: u32,
}

/// Every object seen at one position.
struct Object {
    /// The properties, in the order first seen
    props: Vec<Prop>,
    /// Where each key is in `props`, once there are more than `WIDE`
    index: Option<Box<FxHashMap<KeyId, u32>>>,
    /// How many objects were seen
    count: u64,
    /// The row that held the first
    born: u32,
}

struct Prop {
    key: KeyId,
    /// Its values' node, or with `SHARED` their state
    node: NodeId,
    /// How many objects held the property, counting from the first and stopping at one that
    /// did not: it is required if they all did (`Object::count`)
    run: u64,
}

/// The values of a property that has no nodes yet, all of one state.
struct Shared {
    state: StateId,
    /// The rows that held the first and the last
    born: u32,
    last: u32,
    /// How many there were
    seen: u32,
}

impl Object {
    /// The position of a key's property.
    fn position(&self, key: KeyId) -> Option<usize> {
        match &self.index {
            Some(index) => index.get(&key).map(|&at| at as usize),
            None => self.props.iter().position(|p| p.key == key),
        }
    }

    fn push(&mut self, key: KeyId, node: NodeId) {
        let at = self.props.len();
        self.props.push(Prop { key, node, run: 0 });
        match &mut self.index {
            Some(index) => {
                index.insert(key, at as u32);
            }
            None if at >= WIDE => {
                let keys = self.props.iter().map(|p| p.key);
                self.index = Some(Box::new(keys.zip(0..).collect()));
            }
            None => {}
        }
    }
}

/// The tree of some rows.
pub(crate) struct Summary {
    keys: ordermap::OrderSet<Box<str>, FxBuildHasher>,
    nodes: Vec<Node>,
    objects: Vec<Object>,
    shared: Vec<Shared>,
    /// The states of the values in `shared`, and the key here of each of their keys
    states: RowStates,
    state_keys: Vec<KeyId>,
    /// The values read as states, and whether new keys' are to be
    stated: usize,
    sharing: bool,
    /// The rows read, those inference skips left out
    rows: u32,
    /// The number of nodes when last looked at for copies
    looked_at: usize,
}

/// The id of the next of `len` things: a tree too large for its ids panics, which inference
/// catches, rather than giving two things the same one.
fn next_id(len: usize) -> u32 {
    u32::try_from(len)
        .ok()
        .filter(|&id| id < SHARED)
        .expect("fewer than 2^31 parts of a summary")
}

impl Summary {
    fn new() -> Self {
        let mut summary = Summary {
            keys: Default::default(),
            nodes: Vec::new(),
            objects: Vec::new(),
            shared: Vec::new(),
            states: RowStates::new(),
            state_keys: Vec::new(),
            stated: 0,
            sharing: true,
            rows: 0,
            looked_at: 0,
        };
        summary.node();
        summary
    }

    /// The summary of the rows, blocks of them read on their own threads and merged in
    /// order. `None` for rows that hold nothing, that might be read differently on the usual
    /// paths (`RowStates::row`), or whose tree is mostly copies (`Summary::repeats`).
    pub(crate) fn of_rows<S: AsRef<str> + Sync>(
        rows: &[S],
        ndjson: bool,
        wrap_root: Option<&str>,
    ) -> Option<Summary> {
        let block_len = rows.len().div_ceil(rayon::current_num_threads() * 4).max(1);
        let blocks: Vec<Summary> = crate::phase::rows(|| {
            rows.par_chunks(block_len)
                .map(|rows| {
                    let mut summary = Summary::new();
                    rows.iter()
                        .try_for_each(|row| summary.add_row(row.as_ref(), ndjson, wrap_root))
                        .ok()?;
                    Some(summary)
                })
                .collect::<Option<_>>()
        })?;
        crate::phase::merge(|| {
            let mut blocks = blocks.into_iter().filter(|block| block.rows > 0);
            let mut merged = blocks.next()?;
            for block in blocks {
                merged.absorb(&block);
                // Many threads' blocks can each be too small to have been looked at
                if merged.repeats() {
                    return None;
                }
            }
            Some(merged)
        })
    }

    fn node(&mut self) -> NodeId {
        let id = next_id(self.nodes.len());
        self.nodes.push(Node {
            scalars: 0,
            first: First::Object,
            object: NONE,
            items: NONE,
            object_row: 0,
            list_row: 0,
        });
        id
    }

    /// The node's object, added (first seen in `row`) if it has none.
    fn object_at(&mut self, node: NodeId, row: u32) -> ObjectId {
        let found = &mut self.nodes[node as usize].object;
        if *found == NONE {
            *found = next_id(self.objects.len());
            self.objects.push(Object {
                props: Vec::new(),
                index: None,
                count: 0,
                born: row,
            });
        }
        *found
    }

    /// The node of the node's lists' items, added if it has none.
    fn items_at(&mut self, node: NodeId, first: First) -> NodeId {
        let Node { items, object, .. } = self.nodes[node as usize];
        if items != NONE {
            return items;
        }
        let items = self.node();
        let node = &mut self.nodes[node as usize];
        node.items = items;
        node.first = if object == NONE { First::List } else { first };
        items
    }

    fn key(&mut self, key: &str) -> KeyId {
        let at = match self.keys.get_index_of(key) {
            Some(at) => at,
            None => self.keys.insert_full(key.into()).0,
        };
        next_id(at)
    }

    fn add_row(
        &mut self,
        row: &str,
        ndjson: bool,
        wrap_root: Option<&str>,
    ) -> Result<(), Unsupported> {
        let Some(text) = row_text(row, ndjson, wrap_root)? else {
            return Ok(());
        };
        self.rows += 1;
        let mut reading = Reading {
            row: self.rows,
            summary: self,
            text,
            target: ROOT,
            stating: false,
            mixed: 0,
        };
        let mut wrapper = wrap_root.map(|field| {
            let mut open = reading.open_node_object();
            reading.member_key(&mut open, field);
            open
        });
        let value = read(text, &mut reading).map_err(|_| Unsupported)?;
        if let Some(open) = &mut wrapper {
            reading.end_member(open, value);
        }
        if self.repeats() {
            return Err(Unsupported);
        }
        Ok(())
    }

    /// Whether the nodes added since the last look, taken each time the tree has doubled, are
    /// mostly copies: nodes with the same scalars, items and properties as others. Keys that
    /// no other row has (a map from ids, say) each bring a copy of the record they hold, which
    /// `RowStates` stores once, and compares faster than this builds it.
    fn repeats(&mut self) -> bool {
        let from = self.looked_at;
        if self.nodes.len() < SMALL.max(from * 2) {
            return false;
        }
        self.looked_at = self.nodes.len();
        let added = &self.nodes[from..];
        let mut shapes = vec![0; added.len()];
        let mut distinct = FxHashSet::default();
        // The size of the distinct nodes, and how many nodes are inside others added
        let (mut size, mut inside) = (0, 0);
        // A node comes before those inside it
        for (at, node) in added.iter().enumerate().rev() {
            let mut shape = FxHasher::default();
            let mut parts = 0;
            node.scalars.hash(&mut shape);
            if node.items != NONE {
                parts += 1;
                shapes[node.items as usize - from].hash(&mut shape);
            }
            if node.object != NONE {
                for prop in &self.objects[node.object as usize].props {
                    parts += 1;
                    if prop.node & SHARED != 0 {
                        let state = self.shared[(prop.node ^ SHARED) as usize].state;
                        (prop.key, NONE, state).hash(&mut shape);
                        continue;
                    }
                    inside += 1;
                    (prop.key, shapes[prop.node as usize - from]).hash(&mut shape);
                }
            }
            inside += usize::from(node.items != NONE);
            shapes[at] = shape.finish();
            if distinct.insert(shapes[at]) {
                size += 1 + parts;
            }
        }
        // A node inside one that was there before is a new key of it, or its first list
        size += added.len() - inside;
        added.len() > size * COPIES
    }

    /// Add the tree of the rows that follow this one's.
    fn absorb(&mut self, other: &Summary) {
        let mut from = Absorbed {
            keys: other.keys.iter().map(|key| self.key(key)).collect(),
            states: FxHashMap::default(),
            other,
        };
        self.absorb_node(ROOT, &mut from, ROOT);
    }

    /// Add `other`'s node `from` to the node `into`.
    fn absorb_node(&mut self, into: NodeId, other: &mut Absorbed, from: NodeId) {
        let node = other.other.nodes[from as usize];
        self.nodes[into as usize].scalars |= node.scalars;
        let list_first = node.first != First::Object;
        if node.items != NONE && list_first {
            let items = self.items_at(into, First::Object);
            self.absorb_node(items, other, node.items);
        }
        if node.object != NONE {
            let object = self.object_at(into, 0);
            self.absorb_object(object, other, node.object);
        }
        if node.items != NONE && !list_first {
            let items = self.items_at(into, First::Object);
            self.absorb_node(items, other, node.items);
        }
    }

    fn absorb_object(&mut self, into: ObjectId, other: &mut Absorbed, from: ObjectId) {
        let count = self.objects[into as usize].count;
        let from = &other.other.objects[from as usize];
        let mut next = 0;
        for prop in &from.props {
            let key = other.keys[prop.key as usize];
            let at = self.property(into, next, key);
            next = at + 1;
            let own = &mut self.objects[into as usize].props[at];
            if own.run == count && prop.run == from.count {
                own.run = count + from.count;
            }
            if prop.node & SHARED == 0 {
                let node = self.node_of(into, at);
                self.absorb_node(node, other, prop.node);
                continue;
            }
            let shared = &other.other.shared[(prop.node ^ SHARED) as usize];
            let state = (self.states).adopt(&other.other.states, shared.state, &mut other.states);
            // Rows of this state follow all of this tree's: as one more row, since a state
            // that a node holds adds nothing to it again
            self.rows += 1;
            self.settle(into, at, state, self.rows, shared.seen);
        }
        self.objects[into as usize].count = count + from.count;
    }

    /// The node of an object's property, made of the values it shares if it has none.
    fn node_of(&mut self, object: ObjectId, at: usize) -> NodeId {
        let node = self.objects[object as usize].props[at].node;
        if node & SHARED == 0 {
            return node;
        }
        let Shared {
            state, born, last, ..
        } = self.shared[(node ^ SHARED) as usize];
        let node = self.node();
        self.objects[object as usize].props[at].node = node;
        self.put(node, state, born);
        if last != born {
            self.stamp(node, state, last);
        }
        node
    }

    /// Add a value (or `times` of them) of the state `state`, in the row `row`, to an
    /// object's property. How many times it put an object and a list at one node, as
    /// `Reading::mixed` counts them: at least one if it did.
    fn settle(&mut self, object: ObjectId, at: usize, state: StateId, row: u32, times: u32) -> u32 {
        let node = self.objects[object as usize].props[at].node;
        if node & SHARED != 0 {
            let shared = &mut self.shared[(node ^ SHARED) as usize];
            if shared.seen == 0 {
                (shared.state, shared.born) = (state, row);
            }
            if shared.state == state && shared.seen < RECURS {
                shared.last = row;
                shared.seen = shared.seen.saturating_add(times);
                return u32::from(self.states.mixed(state));
            }
        }
        let node = self.node_of(object, at);
        self.put(node, state, row)
    }

    /// Add to a node what a value of the row `row` with the state `state` adds to it as it is
    /// read (`Reading`), its parts in the order a row first holds them. As `settle` counts.
    fn put(&mut self, node: NodeId, state: StateId, row: u32) -> u32 {
        let mut mixed = 0;
        for i in 0..self.states.strats(state).len() {
            let bit = match self.states.strats(state)[i] {
                Strat::Null => NULL,
                Strat::Boolean => BOOLEAN,
                Strat::Number(false) => INTEGERS,
                Strat::Number(true) => FLOAT,
                Strat::String => STRING,
                Strat::List(items) => {
                    let (into, both) = self.put_list(node, row);
                    mixed += both + self.put(into, items, row);
                    continue;
                }
                Strat::Object(obj) => {
                    let (object, both) = self.put_object(node, row);
                    mixed += both;
                    let count = self.objects[object as usize].count;
                    let len = self.states.obj(obj).props.len();
                    let (mut next, mut required) = (0, 0);
                    for i in 0..len {
                        let (key, child) = self.states.obj(obj).props[i];
                        let key = self.key_of_state(key);
                        let at = self.member_at(node, object, next, key, row);
                        next = at + 1;
                        if self.states.obj(obj).required.get(required) == Some(&(i as u32)) {
                            required += 1;
                            let prop = &mut self.objects[object as usize].props[at];
                            if prop.run + 1 == count {
                                prop.run = count;
                            }
                        }
                        mixed += self.settle(object, at, child, row, 1);
                    }
                    continue;
                }
            };
            self.nodes[node as usize].scalars |= bit;
        }
        mixed
    }

    /// Note that the row `row` was the last to hold a value of the state at the node, which was
    /// just made of that state alone.
    fn stamp(&mut self, node: NodeId, state: StateId, row: u32) {
        for i in 0..self.states.strats(state).len() {
            match self.states.strats(state)[i] {
                Strat::List(items) => {
                    self.nodes[node as usize].list_row = row;
                    self.stamp(self.nodes[node as usize].items, items, row);
                }
                Strat::Object(obj) => {
                    self.nodes[node as usize].object_row = row;
                    let object = self.nodes[node as usize].object as usize;
                    // The object's properties are the state's, in its order
                    for at in 0..self.states.obj(obj).props.len() {
                        let (_, state) = self.states.obj(obj).props[at];
                        let child = self.objects[object].props[at].node;
                        match child & SHARED {
                            0 => self.stamp(child, state, row),
                            _ => self.shared[(child ^ SHARED) as usize].last = row,
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// The key here of a key of `states`.
    fn key_of_state(&mut self, key: interned::KeyId) -> KeyId {
        let at = key as usize;
        if self.state_keys.len() <= at {
            self.state_keys.resize(at + 1, NONE);
        }
        if self.state_keys[at] == NONE {
            self.state_keys[at] = match self.keys.get_index_of(self.states.key(key)) {
                Some(own) => next_id(own),
                None => next_id(self.keys.insert_full(self.states.key(key).into()).0),
            };
        }
        self.state_keys[at]
    }

    /// Open a list at a node: its items' node, and whether the row had put an object there.
    #[inline]
    fn put_list(&mut self, at: NodeId, row: u32) -> (NodeId, u32) {
        let node = &mut self.nodes[at as usize];
        node.list_row = row;
        let both = u32::from(node.object_row == row);
        let mut items = node.items;
        if items == NONE {
            // An object only this row has put here, and still bare, comes after the list
            let bare = self
                .objects
                .get(node.object as usize)
                .is_some_and(|o| o.born == row && o.props.is_empty());
            let first = if bare {
                First::ListIfBare
            } else {
                First::Object
            };
            items = self.items_at(at, first);
        }
        (items, both)
    }

    /// Open an object at a node: it, and whether the row had put a list there.
    #[inline]
    fn put_object(&mut self, node: NodeId, row: u32) -> (ObjectId, u32) {
        let object = self.object_at(node, row);
        self.objects[object as usize].count += 1;
        let at = &mut self.nodes[node as usize];
        at.object_row = row;
        (object, u32::from(at.list_row == row))
    }

    /// The position of the property that the row `row` gives the node's object.
    fn member_at(
        &mut self,
        node: NodeId,
        object: ObjectId,
        next: usize,
        key: KeyId,
        row: u32,
    ) -> usize {
        let Object { props, born, .. } = &self.objects[object as usize];
        let (bare, born) = (props.is_empty(), *born);
        let at = self.property(object, next, key);
        let node = &mut self.nodes[node as usize];
        if bare && node.first == First::ListIfBare {
            node.first = if born == row {
                First::Object
            } else {
                First::List
            };
        }
        at
    }

    /// The position of an object's property, looked for first at `next`, and added at the
    /// end if the object has none of that key.
    fn property(&mut self, object: ObjectId, next: usize, key: KeyId) -> usize {
        let props = &self.objects[object as usize];
        if props.props.get(next).is_some_and(|p| p.key == key) {
            return next;
        }
        props.position(key).unwrap_or_else(|| {
            let node = if self.sharing {
                self.shared.push(Shared {
                    state: EMPTY,
                    born: 0,
                    last: 0,
                    seen: 0,
                });
                next_id(self.shared.len() - 1) | SHARED
            } else {
                self.node()
            };
            let object = &mut self.objects[object as usize];
            object.push(key, node);
            object.props.len() - 1
        })
    }

    /// The tree's schema, as `SchemaNode::to_dag` writes it.
    pub(crate) fn to_dag(&self, dag: &mut Dag) -> Id {
        let mut out = Writer {
            keys: self.keys.iter().map(|key| dag.sym(key)).collect(),
            states: vec![None; self.states.len()],
            dag,
        };
        self.write(ROOT, &mut out)
    }

    fn write(&self, node: NodeId, out: &mut Writer) -> Id {
        let node = self.nodes[node as usize];
        let object = (node.object != NONE).then(|| {
            let object = &self.objects[node.object as usize];
            let start = out.dag.entries.len();
            for prop in &object.props {
                let schema = match prop.node & SHARED {
                    0 => self.write(prop.node, out),
                    _ => self.write_state(self.shared[(prop.node ^ SHARED) as usize].state, out),
                };
                (out.dag.entries).push((out.keys[prop.key as usize], schema));
            }
            out.object(start, |i| object.props[i].run == object.count)
        });
        let items = (node.items != NONE).then(|| self.write(node.items, out));
        out.node(node.scalars, object, items, node.first != First::Object)
    }

    /// The schema of values of one state, written once.
    fn write_state(&self, state: StateId, out: &mut Writer) -> Id {
        if let Some(id) = out.states[state as usize] {
            return id;
        }
        let (mut scalars, mut object, mut items, mut list_first) = (0, None, None, false);
        for &strat in self.states.strats(state) {
            match strat {
                Strat::Null => scalars |= NULL,
                Strat::Boolean => scalars |= BOOLEAN,
                Strat::Number(false) => scalars |= INTEGERS,
                Strat::Number(true) => scalars |= FLOAT,
                Strat::String => scalars |= STRING,
                Strat::List(state) => {
                    list_first = object.is_none();
                    items = Some(self.write_state(state, out));
                }
                Strat::Object(obj) => {
                    let obj = self.states.obj(obj);
                    let start = out.dag.entries.len();
                    for &(key, child) in obj.props.iter() {
                        let schema = self.write_state(child, out);
                        let name = out.dag.sym(self.states.key(key));
                        out.dag.entries.push((name, schema));
                    }
                    object = Some(
                        out.object(start, |i| obj.required.binary_search(&(i as u32)).is_ok()),
                    );
                }
            }
        }
        let id = out.node(scalars, object, items, list_first);
        out.states[state as usize] = Some(id);
        id
    }
}

/// Another tree being added to a summary: its keys here, and those of its states found so far.
struct Absorbed<'o> {
    other: &'o Summary,
    keys: Vec<KeyId>,
    states: FxHashMap<StateId, StateId>,
}

/// A summary being written to a DAG: its keys there, and the schemas of the states written.
struct Writer<'d> {
    dag: &'d mut Dag,
    keys: Vec<Sym>,
    states: Vec<Option<Id>>,
}

impl Writer<'_> {
    /// The schema of a node of these scalars, this object (`None` in it if it never held a
    /// key) and lists of these items.
    fn node(
        &mut self,
        mut types: u8,
        object: Option<Option<Id>>,
        items: Option<Id>,
        list_first: bool,
    ) -> Id {
        let dag = &mut *self.dag;
        if types & FLOAT != 0 {
            types &= !INTEGERS;
        }
        if object == Some(None) {
            types |= BARE_OBJECT;
        }
        let object = object.flatten();
        let list = items.map(|items| {
            let array = dag.string(kw::ARRAY);
            dag.object(&[(kw::TYPE, array), (kw::ITEMS, items)])
        });
        let bare = match types.count_ones() {
            0 => None,
            1 => {
                let (_, name) = TYPES[types.trailing_zeros() as usize];
                Some(dag.typed(name))
            }
            _ => {
                let start = dag.items.len();
                for (_, name) in TYPES.iter().filter(|(bit, _)| types & bit != 0) {
                    let name = dag.string(*name);
                    dag.items.push(name);
                }
                let names = dag.array_from(start);
                Some(dag.object(&[(kw::TYPE, names)]))
            }
        };
        let branches = match list_first {
            false => [object, list, bare],
            true => [list, object, bare],
        };
        let mut written = branches.iter().flatten();
        match (written.next(), written.next()) {
            (None, _) => dag.object(&[]),
            (Some(&only), None) => only,
            _ => {
                let start = dag.items.len();
                dag.items.extend(branches.iter().flatten());
                let branches = dag.array_from(start);
                dag.object(&[(kw::ANY_OF, branches)])
            }
        }
    }

    /// The schema of an object whose properties' are `dag.entries` from `start`, or `None` for
    /// one never seen to hold a key (just its type).
    fn object(&mut self, start: usize, required: impl Fn(usize) -> bool) -> Option<Id> {
        if self.dag.entries.len() == start {
            return None;
        }
        #[cfg(feature = "dag-typed-ir")]
        return Some(self.record(start, required));
        #[cfg(not(feature = "dag-typed-ir"))]
        Some(self.generic(start, required))
    }

    #[cfg(not(feature = "dag-typed-ir"))]
    fn generic(&mut self, start: usize, required: impl Fn(usize) -> bool) -> Id {
        let dag = &mut *self.dag;
        let names: Vec<Sym> = (dag.entries[start..].iter().enumerate())
            .filter(|(i, _)| required(*i))
            .map(|(_, &(name, _))| name)
            .collect();
        let properties = dag.object_from(start);
        let start = dag.items.len();
        for name in names {
            let name = dag.string(name);
            dag.items.push(name);
        }
        let required = (dag.items.len() > start).then(|| {
            dag.sort_string_items(start);
            dag.array_from(start)
        });
        let start = dag.entries.len();
        dag.entries.push((kw::PROPERTIES, properties));
        dag.entries.extend(required.map(|r| (kw::REQUIRED, r)));
        let name = dag.string(kw::OBJECT);
        dag.entries.push((kw::TYPE, name));
        dag.object_from(start)
    }

    /// `generic` as a record of the typed DAG, as `ObjectStrategy::to_dag` writes one, its
    /// keywords in the order properties, required, type.
    #[cfg(feature = "dag-typed-ir")]
    fn record(&mut self, start: usize, is_required: impl Fn(usize) -> bool) -> Id {
        use crate::dag::{REQ_ALL_SORTED, REQ_MASK64_SORTED, REQ_NONE, REQ_SLICE_SORTED};
        const ORDER: u8 = 1;
        let dag = &mut *self.dag;
        let len = dag.entries.len() - start;
        let required = (0..len).filter(|&i| is_required(i)).count();
        let (kind, a, b) = if required == 0 {
            (REQ_NONE, 0, 0)
        } else if required == len {
            (REQ_ALL_SORTED, 0, 0)
        } else if len <= 64 {
            let mask = (0..len)
                .filter(|&i| is_required(i))
                .fold(0u64, |mask, i| mask | 1 << i);
            (REQ_MASK64_SORTED, mask as u32, (mask >> 32) as u32)
        } else {
            let from = dag.rec_req_scratch.len();
            for i in (0..len).filter(|&i| is_required(i)) {
                let name = dag.entries[start + i].0;
                dag.rec_req_scratch.push(name);
            }
            (REQ_SLICE_SORTED, from as u32, required as u32)
        };
        dag.intern_record_from_entries(start, kind, a, b, ORDER, false)
    }
}

/// A row being read into the summary.
struct Reading<'s, 't> {
    summary: &'s mut Summary,
    text: &'t str,
    row: u32,
    /// The node of the next value, if it is not read as a state
    target: NodeId,
    /// Whether the values read now are a property's that has no nodes, read as a state
    stating: bool,
    /// How many times this row put a list where it had put an object, or an object where it
    /// had put a list
    mixed: u32,
}

/// A list while its items are read: their node, and `Reading::mixed` when it opened; or their
/// state so far.
enum OpenList {
    Node { items: NodeId, mixed: u32 },
    State(StateId),
}

enum OpenObject {
    Node(NodeObject),
    State(interned::OpenObject),
}

/// An object while its members are read: the node it is at, and where in its properties the
/// next key is likely to be (after the last one read, objects at one position mostly
/// holding their keys in one order).
struct NodeObject {
    node: NodeId,
    object: ObjectId,
    next: usize,
}

impl<'t> Reading<'_, 't> {
    fn states(&mut self) -> States<'_, 't> {
        States {
            states: &mut self.summary.states,
            text: self.text,
        }
    }

    /// A scalar's state, or its bit added to the node (whose value is then no state).
    #[inline]
    fn scalar(&mut self, bit: u8, state: impl FnOnce(&mut States) -> StateId) -> StateId {
        if self.stating {
            return state(&mut self.states());
        }
        self.summary.nodes[self.target as usize].scalars |= bit;
        EMPTY
    }

    #[inline]
    fn open_node_object(&mut self) -> NodeObject {
        let node = self.target;
        let (object, mixed) = self.summary.put_object(node, self.row);
        self.mixed += mixed;
        NodeObject {
            node,
            object,
            next: 0,
        }
    }

    #[inline]
    fn member_key(&mut self, open: &mut NodeObject, key: &str) {
        let summary = &mut *self.summary;
        let props = &summary.objects[open.object as usize].props;
        let expected = props
            .get(open.next)
            .is_some_and(|p| *summary.keys[p.key as usize] == *key);
        let at = if expected {
            open.next
        } else {
            let key = summary.key(key);
            summary.member_at(open.node, open.object, open.next, key, self.row)
        };
        open.next = at + 1;
        let object = &mut summary.objects[open.object as usize];
        let prop = &mut object.props[at];
        if prop.run + 1 == object.count {
            prop.run = object.count;
        }
        self.target = prop.node;
        if prop.node & SHARED != 0 {
            self.stating = true;
            summary.states.begin();
        }
    }

    /// The member last begun ends, its value being of the state `value` if it was read as one.
    #[inline]
    fn end_member(&mut self, open: &NodeObject, value: StateId) {
        if self.stating {
            self.stating = false;
            let summary = &mut *self.summary;
            self.mixed += summary.settle(open.object, open.next - 1, value, self.row, 1);
            summary.stated += 1;
            let states = summary.states.len();
            if states >= JUDGED && states * SHARERS > summary.stated {
                summary.sharing = false;
            }
        }
    }
}

impl Sink for Reading<'_, '_> {
    /// A value's state, where it is read as one
    type Value = StateId;
    type List = OpenList;
    type Object = OpenObject;

    #[inline]
    fn null(&mut self) -> StateId {
        self.scalar(NULL, |s| s.null())
    }

    #[inline]
    fn boolean(&mut self, value: bool) -> StateId {
        self.scalar(BOOLEAN, |s| s.boolean(value))
    }

    #[inline]
    fn string(&mut self, start: u32, end: u32, escaped: bool) -> StateId {
        self.scalar(STRING, |s| s.string(start, end, escaped))
    }

    #[inline]
    fn number(&mut self, start: u32, end: u32, short_integer: bool) -> Result<StateId, Invalid> {
        if self.stating {
            return self.states().number(start, end, short_integer);
        }
        let integer = short_integer
            || number_kind(&self.text[start as usize..end as usize]).map_err(|_| Invalid)?
                == INTEGER;
        let bit = if integer { INTEGERS } else { FLOAT };
        self.summary.nodes[self.target as usize].scalars |= bit;
        Ok(EMPTY)
    }

    #[inline]
    fn open_list(&mut self) -> OpenList {
        if self.stating {
            return OpenList::State(self.states().open_list());
        }
        let mixed = self.mixed;
        let (items, both) = self.summary.put_list(self.target, self.row);
        self.mixed += both;
        self.target = items;
        OpenList::Node { items, mixed }
    }

    #[inline]
    fn item(&mut self, list: &mut OpenList, item: StateId) {
        match list {
            OpenList::Node { items, .. } => self.target = *items,
            OpenList::State(items) => self.states().item(items, item),
        }
    }

    #[inline]
    fn close_list(&mut self, list: OpenList, len: u32) -> Result<StateId, Invalid> {
        match list {
            // As `RowStates` refuses it: the order the usual path gives depends on the threads
            OpenList::Node { mixed, .. } if len as usize >= LONG_LIST && self.mixed != mixed => {
                Err(Invalid)
            }
            OpenList::Node { .. } => Ok(EMPTY),
            OpenList::State(items) => self.states().close_list(items, len),
        }
    }

    #[inline]
    fn open_object(&mut self) -> OpenObject {
        match self.stating {
            true => OpenObject::State(self.states().open_object()),
            false => OpenObject::Node(self.open_node_object()),
        }
    }

    #[inline]
    fn key(&mut self, object: &mut OpenObject, start: u32, end: u32, escaped: bool) {
        match object {
            OpenObject::State(object) => self.states().key(object, start, end, escaped),
            OpenObject::Node(object) => {
                let text = &self.text[start as usize..end as usize];
                if escaped {
                    self.member_key(object, &unescape(text));
                } else {
                    self.member_key(object, text);
                }
            }
        }
    }

    #[inline]
    fn member(&mut self, object: &mut OpenObject, value: StateId) {
        match object {
            OpenObject::State(object) => self.states().member(object, value),
            OpenObject::Node(object) => self.end_member(object, value),
        }
    }

    #[inline]
    fn close_object(&mut self, object: OpenObject, len: u32, escaped: bool) -> StateId {
        match object {
            OpenObject::State(object) => self.states().close_object(object, len, escaped),
            OpenObject::Node(_) => EMPTY,
        }
    }
}
