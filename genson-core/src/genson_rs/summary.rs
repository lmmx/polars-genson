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
//! Keys that no other row has (a map from ids, say) would each bring the tree a copy of the
//! record they hold. So what a new key holds is stored once however many hold the same
//! (`Summary::share`), and copied only when it is to change (`Summary::own`).

use crate::dag::{kw, Dag, Id, Sym};
use crate::genson_rs::interned::{number_kind, row_text, Unsupported, INTEGER, LONG_LIST};
use crate::tape::{read, unescape, Invalid, Sink};
use rayon::prelude::*;
use rustc_hash::{FxBuildHasher, FxHashMap, FxHasher};
use std::hash::{Hash, Hasher};

/// A property name, by its index in `Summary::keys`.
type KeyId = u32;
type NodeId = u32;
type ObjectId = u32;

/// No object, or no items.
const NONE: u32 = u32::MAX;
const ROOT: NodeId = 0;
/// What a node holds besides scalars: an object, and the node of a list's items.
type Parts = (ObjectId, NodeId);
const NOTHING: Parts = (NONE, NONE);
/// The number of properties beyond which an object's are found by hash.
const WIDE: usize = 16;
/// How many rows may be found to hold just what a node shares before it is given its own copy,
/// to read more of them straight into.
const SAME: u8 = 8;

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
    /// Whether `object` and `items`, and all they hold, may be other nodes' too
    /// (`Summary::share`): they are copied before they are changed (`Summary::own`)
    shared: bool,
    /// How many rows held just what it shares (`Summary::revisit`)
    same: u8,
    object: ObjectId,
    /// The node of its lists' items
    items: NodeId,
    /// The last row to put an object here, and a list
    object_row: u32,
    list_row: u32,
    /// The row that put the first of them here
    born: u32,
}

/// Every object seen at one position.
struct Object {
    /// The properties, in the order first seen
    props: Vec<Prop>,
    /// Where each key is in `props`, once one was looked for among more than `WIDE`
    index: Option<Box<FxHashMap<KeyId, u32>>>,
    /// How many objects were seen
    count: u64,
}

#[derive(Clone, Copy)]
struct Prop {
    key: KeyId,
    node: NodeId,
    /// How many objects held the property, counting from the first and stopping at one that
    /// did not: it is required if they all did (`Object::count`)
    run: u64,
}

impl Object {
    /// The position of a key's property.
    fn position(&mut self, key: KeyId) -> Option<usize> {
        if self.props.len() <= WIDE {
            return self.props.iter().position(|p| p.key == key);
        }
        let index = self.index.get_or_insert_with(|| index_of(&self.props));
        index.get(&key).map(|&at| at as usize)
    }

    fn push(&mut self, key: KeyId, node: NodeId) {
        if let Some(index) = &mut self.index {
            index.insert(key, self.props.len() as u32);
        }
        self.props.push(Prop { key, node, run: 0 });
    }
}

fn index_of(props: &[Prop]) -> Box<FxHashMap<KeyId, u32>> {
    Box::new(props.iter().map(|p| p.key).zip(0..).collect())
}

/// The tree of some rows.
pub(crate) struct Summary {
    keys: ordermap::OrderSet<Box<str>, FxBuildHasher>,
    nodes: Vec<Node>,
    objects: Vec<Object>,
    /// The rows read, those inference skips left out
    rows: u32,
    shared: Shared,
}

/// The parts of a tree that its nodes share.
#[derive(Default)]
struct Shared {
    /// An object and a list's items' node by the hash of what they hold
    known: FxHashMap<u64, Parts>,
    /// The number of nodes and of objects when the last was added
    ends: Mark,
    /// Emptied lists of properties, to be used again
    spare: Vec<Vec<Prop>>,
}

/// The number of nodes and of objects at some time: those added since come after.
#[derive(Clone, Copy, Default)]
struct Mark {
    nodes: usize,
    objects: usize,
}

/// The id of the next of `len` things: a tree too large for its ids panics, which inference
/// catches, rather than giving two things the same one.
fn next_id(len: usize) -> u32 {
    u32::try_from(len)
        .ok()
        .filter(|&id| id != NONE)
        .expect("fewer than 2^32 - 1 parts of a summary")
}

impl Summary {
    fn new() -> Self {
        let mut summary = Summary {
            keys: Default::default(),
            nodes: Vec::new(),
            objects: Vec::new(),
            rows: 0,
            shared: Shared::default(),
        };
        summary.node();
        summary
    }

    /// The summary of the rows, blocks of them read on their own threads and merged in
    /// order. `None` for rows that hold nothing, that might be read differently on the usual
    /// paths (`RowStates::row`).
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
            }
            Some(merged)
        })
    }

    fn node(&mut self) -> NodeId {
        let id = next_id(self.nodes.len());
        self.nodes.push(Node {
            scalars: 0,
            first: First::Object,
            shared: false,
            same: 0,
            object: NONE,
            items: NONE,
            object_row: 0,
            list_row: 0,
            born: 0,
        });
        id
    }

    /// The node's object, added if it has none.
    fn object_at(&mut self, node: NodeId) -> ObjectId {
        let found = &mut self.nodes[node as usize].object;
        if *found == NONE {
            *found = next_id(self.objects.len());
            let props = self.spare_props();
            self.objects.push(Object {
                props,
                index: None,
                count: 0,
            });
        }
        self.nodes[node as usize].object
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
            like: NONE,
            mixed: 0,
        };
        if let Some(field) = wrap_root {
            let mut wrapper = reading.open_object();
            reading.member_key(&mut wrapper, field);
        }
        read(text, &mut reading).map_err(|_| Unsupported)
    }

    fn mark(&self) -> Mark {
        Mark {
            nodes: self.nodes.len(),
            objects: self.objects.len(),
        }
    }

    /// Share what `node` holds, all of it added since `from`, with the nodes that hold the
    /// same: if any do, what was added is dropped. `like` is one that is likely to.
    fn share(&mut self, node: NodeId, from: Mark, like: NodeId) {
        let Node { object, items, .. } = self.nodes[node as usize];
        let parts = (object, items);
        let like = self.nodes.get(like as usize).filter(|like| like.shared);
        let like = like.map(|like| (like.object, like.items));
        let mut hash = 0;
        let known = like
            .filter(|&l| self.same_parts(parts, l, None))
            .or_else(|| {
                let mut hasher = FxHasher::default();
                self.hash_parts(parts, &mut hasher);
                hash = hasher.finish();
                let known = self.shared.known.get(&hash).copied();
                known.filter(|&known| self.same_parts(parts, known, None))
            });
        let at = &mut self.nodes[node as usize];
        at.shared = true;
        if let Some((object, items)) = known {
            (at.object, at.items) = (object, items);
            self.forget(from);
        } else {
            // (Of different parts of one hash, the last is the one found)
            self.shared.known.insert(hash, parts);
            self.shared.ends = self.mark();
        }
    }

    /// Drop the nodes and objects added since `from`, which nothing else holds, unless some
    /// of them have been shared.
    fn forget(&mut self, from: Mark) {
        if self.shared.ends.nodes <= from.nodes && self.shared.ends.objects <= from.objects {
            self.nodes.truncate(from.nodes);
            for mut object in self.objects.drain(from.objects..) {
                object.props.clear();
                self.shared.spare.push(object.props);
            }
        }
    }

    /// Hash parts by what they hold, as `same_parts` compares them, but for what is shared in
    /// turn: the same is then mostly the same parts.
    fn hash_parts(&self, (object, items): Parts, hash: &mut FxHasher) {
        (object != NONE, items != NONE).hash(hash);
        if items != NONE {
            self.hash_node(items, hash);
        }
        if object != NONE {
            for prop in &self.objects[object as usize].props {
                prop.key.hash(hash);
                self.hash_node(prop.node, hash);
            }
        }
    }

    fn hash_node(&self, node: NodeId, hash: &mut FxHasher) {
        let node = &self.nodes[node as usize];
        node.scalars.hash(hash);
        let parts = (node.object, node.items);
        if node.shared {
            parts.hash(hash);
        } else if parts != NOTHING {
            self.hash_parts(parts, hash);
        }
    }

    /// Whether these parts are the same as those of another tree, or of this one: of objects,
    /// whether each property was in all of those seen, however many they were.
    fn same_parts(&self, a: Parts, b: Parts, of: Option<&Absorbed>) -> bool {
        if of.is_none() && a == b {
            return true;
        }
        (a.0 == NONE) == (b.0 == NONE)
            && (a.1 == NONE) == (b.1 == NONE)
            && (a.1 == NONE || self.same(a.1, b.1, of))
            && (a.0 == NONE || self.same_object(a.0, b.0, of))
    }

    fn same_object(&self, a: ObjectId, b: ObjectId, of: Option<&Absorbed>) -> bool {
        let other = of.map_or(self, |of| of.tree);
        let key = |key: KeyId| of.map_or(key, |of| of.keys[key as usize]);
        let (a, b) = (&self.objects[a as usize], &other.objects[b as usize]);
        a.props.len() == b.props.len()
            && a.props.iter().zip(&b.props).all(|(p, q)| {
                p.key == key(q.key)
                    && (p.run == a.count) == (q.run == b.count)
                    && self.same(p.node, q.node, of)
            })
    }

    fn same(&self, a: NodeId, b: NodeId, of: Option<&Absorbed>) -> bool {
        let other = of.map_or(self, |of| of.tree);
        let (a, b) = (&self.nodes[a as usize], &other.nodes[b as usize]);
        a.scalars == b.scalars
            && a.first == b.first
            && self.same_parts((a.object, a.items), (b.object, b.items), of)
    }

    /// Give a node its own copy of what it shares, to change: what that holds in turn stays
    /// shared.
    #[inline]
    fn own(&mut self, node: NodeId) {
        if self.nodes[node as usize].shared {
            self.copy_shared(node);
        }
    }

    #[cold]
    fn copy_shared(&mut self, node: NodeId) {
        let at = &mut self.nodes[node as usize];
        at.shared = false;
        // Each row that put anything here put all of it
        let (object, items) = (at.object, at.items);
        let rows = (at.object_row.max(at.list_row), at.born);
        if items != NONE {
            let copy = self.copy_node(items, rows);
            self.nodes[node as usize].items = copy;
        }
        if object != NONE {
            let mut props = self.spare_props();
            for at in 0..self.objects[object as usize].props.len() {
                let mut prop = self.objects[object as usize].props[at];
                prop.node = self.copy_node(prop.node, rows);
                props.push(prop);
            }
            let copy = next_id(self.objects.len());
            self.objects.push(Object {
                index: None,
                props,
                count: self.objects[object as usize].count,
            });
            self.nodes[node as usize].object = copy;
        }
    }

    fn copy_node(&mut self, node: NodeId, (row, born): (u32, u32)) -> NodeId {
        let copy = next_id(self.nodes.len());
        let node = self.nodes[node as usize];
        self.nodes.push(Node {
            shared: node.object != NONE || node.items != NONE,
            same: 0,
            object_row: if node.object == NONE { 0 } else { row },
            list_row: if node.items == NONE { 0 } else { row },
            born,
            ..node
        });
        copy
    }

    fn spare_props(&mut self) -> Vec<Prop> {
        self.shared.spare.pop().unwrap_or_default()
    }

    /// Add to `into` what its value in one more row is, read into the node `value` since
    /// `from`: mostly the same, which changes nothing.
    fn revisit(&mut self, into: NodeId, value: NodeId, from: Mark) {
        let (a, b) = (self.nodes[into as usize], self.nodes[value as usize]);
        if a.shared && self.same_parts((a.object, a.items), (b.object, b.items), None) {
            let at = &mut self.nodes[into as usize];
            at.same += 1;
            at.scalars |= b.scalars;
            at.object_row = at.object_row.max(b.object_row);
            at.list_row = at.list_row.max(b.list_row);
            self.forget(from);
        } else if (b.object, b.items) == NOTHING {
            self.nodes[into as usize].scalars |= b.scalars;
            self.forget(from);
        } else {
            self.graft(into, value);
        }
    }

    /// Move what the node `from` of this tree holds to the node `into`, whose rows came
    /// before.
    fn graft(&mut self, into: NodeId, from: NodeId) {
        let value = self.nodes[from as usize];
        let at = &mut self.nodes[into as usize];
        at.scalars |= value.scalars;
        at.object_row = at.object_row.max(value.object_row);
        at.list_row = at.list_row.max(value.list_row);
        let (own, new) = ((at.object, at.items), (value.object, value.items));
        if new == NOTHING {
            return;
        }
        if own == NOTHING {
            (at.object, at.items) = new;
            (at.first, at.shared, at.born) = (value.first, value.shared, value.born);
            return;
        }
        if at.shared && value.shared && self.same_parts(own, new, None) {
            return;
        }
        self.own(into);
        self.own(from);
        let Node { object, items, .. } = self.nodes[from as usize];
        let at = &mut self.nodes[into as usize];
        if at.object == NONE || at.items == NONE {
            // What the rows before put here comes first
            at.first = if at.object == NONE {
                First::List
            } else {
                First::Object
            };
        }
        let (own_object, own_items) = (at.object, at.items);
        if own_items == NONE {
            at.items = items;
        } else if items != NONE {
            self.graft(own_items, items);
        }
        if own_object == NONE {
            self.nodes[into as usize].object = object;
        } else if object != NONE {
            self.graft_object(own_object, object);
        }
    }

    fn graft_object(&mut self, into: ObjectId, from: ObjectId) {
        let count = self.objects[into as usize].count;
        let from_count = self.objects[from as usize].count;
        let mut next = 0;
        for prop in std::mem::take(&mut self.objects[from as usize].props) {
            let object = &mut self.objects[into as usize];
            let at = match object.props.get(next) {
                Some(p) if p.key == prop.key => Some(next),
                _ => object.position(prop.key),
            };
            let Some(at) = at else {
                object.push(prop.key, prop.node);
                next = object.props.len();
                continue;
            };
            next = at + 1;
            let own = &mut object.props[at];
            if own.run == count && prop.run == from_count {
                own.run = count + from_count;
            }
            let node = own.node;
            self.graft(node, prop.node);
        }
        self.objects[into as usize].count = count + from_count;
    }

    /// Add the tree of the rows that follow this one's.
    fn absorb(&mut self, other: &Summary) {
        let other = &Absorbed {
            keys: other.keys.iter().map(|key| self.key(key)).collect(),
            tree: other,
        };
        self.absorb_node(ROOT, other, ROOT, &mut FxHashMap::default());
    }

    /// Add `other`'s node `from` to the node `into`. `added` has the parts here that the parts
    /// `other` shares became.
    fn absorb_node(&mut self, into: NodeId, other: &Absorbed, from: NodeId, added: &mut Added) {
        let node = other.tree.nodes[from as usize];
        self.nodes[into as usize].scalars |= node.scalars;
        let parts = (node.object, node.items);
        if parts == NOTHING {
            return;
        }
        let at = &mut self.nodes[into as usize];
        let own = (at.object, at.items);
        if node.shared && (own == NOTHING || at.shared) {
            let known = added.get(&parts).copied();
            if let (NOTHING, Some(known)) = (own, known) {
                (at.object, at.items) = known;
                (at.first, at.shared) = (node.first, true);
                return;
            }
            let same = match known {
                Some(known) => self.same_parts(own, known, None),
                None => self.same_parts(own, parts, Some(other)),
            };
            if same {
                added.insert(parts, own);
                return;
            }
        }
        self.own(into);
        let from = self.mark();
        self.absorb_parts(into, other, &node, added);
        if node.shared && own == NOTHING {
            self.share(into, from, NONE);
            let Node { object, items, .. } = self.nodes[into as usize];
            added.insert(parts, (object, items));
        }
    }

    fn absorb_parts(&mut self, into: NodeId, other: &Absorbed, node: &Node, added: &mut Added) {
        let list_first = node.first != First::Object;
        if node.items != NONE && list_first {
            let items = self.items_at(into, First::Object);
            self.absorb_node(items, other, node.items, added);
        }
        if node.object != NONE {
            let object = self.object_at(into);
            self.absorb_object(object, other, node.object, added);
        }
        if node.items != NONE && !list_first {
            let items = self.items_at(into, First::Object);
            self.absorb_node(items, other, node.items, added);
        }
    }

    fn absorb_object(
        &mut self,
        into: ObjectId,
        other: &Absorbed,
        from: ObjectId,
        added: &mut Added,
    ) {
        let from = &other.tree.objects[from as usize];
        let count = self.objects[into as usize].count;
        let mut next = 0;
        for prop in &from.props {
            let key = other.keys[prop.key as usize];
            let at = self.property(into, next, key);
            next = at + 1;
            let own = &mut self.objects[into as usize].props[at];
            if own.run == count && prop.run == from.count {
                own.run = count + from.count;
            }
            let node = own.node;
            self.absorb_node(node, other, prop.node, added);
        }
        self.objects[into as usize].count = count + from.count;
    }

    /// The position of an object's property, looked for first at `next`, and added at the
    /// end if the object has none of that key.
    fn property(&mut self, object: ObjectId, next: usize, key: KeyId) -> usize {
        let props = &mut self.objects[object as usize];
        if props.props.get(next).is_some_and(|p| p.key == key) {
            return next;
        }
        props.position(key).unwrap_or_else(|| {
            let node = self.node();
            let object = &mut self.objects[object as usize];
            object.push(key, node);
            object.props.len() - 1
        })
    }

    /// The tree's schema, as `SchemaNode::to_dag` writes it.
    pub(crate) fn to_dag(&self, dag: &mut Dag) -> Id {
        let keys: Vec<Sym> = self.keys.iter().map(|key| dag.sym(key)).collect();
        self.write(ROOT, &keys, dag, &mut Written::default())
    }

    fn write(&self, node: NodeId, keys: &[Sym], dag: &mut Dag, written: &mut Written) -> Id {
        let node = self.nodes[node as usize];
        let mut types = node.scalars;
        if types & FLOAT != 0 {
            types &= !INTEGERS;
        }
        let known = |known: bool| node.shared && known;
        let object = if node.object == NONE {
            None
        } else if known(written.objects.contains_key(&node.object)) {
            written.objects[&node.object]
        } else {
            let object = &self.objects[node.object as usize];
            let object = self.write_object(object, keys, dag, written);
            if node.shared {
                written.objects.insert(node.object, object);
            }
            object
        };
        if node.object != NONE && object.is_none() {
            types |= BARE_OBJECT;
        }
        let list = (node.items != NONE).then(|| {
            let items = match written.items.get(&node.items) {
                Some(&items) if node.shared => items,
                _ => self.write(node.items, keys, dag, written),
            };
            if node.shared {
                written.items.insert(node.items, items);
            }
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
        let branches = match node.first {
            First::Object => [object, list, bare],
            First::List | First::ListIfBare => [list, object, bare],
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

    /// An object's schema, or `None` for one never seen to hold a key (just its type).
    fn write_object(
        &self,
        object: &Object,
        keys: &[Sym],
        dag: &mut Dag,
        written: &mut Written,
    ) -> Option<Id> {
        if object.props.is_empty() {
            return None;
        }
        let start = dag.entries.len();
        for prop in &object.props {
            let schema = self.write(prop.node, keys, dag, written);
            dag.entries.push((keys[prop.key as usize], schema));
        }
        #[cfg(feature = "dag-typed-ir")]
        return Some(Self::write_record(object, start, keys, dag));
        #[cfg(not(feature = "dag-typed-ir"))]
        Some(Self::write_generic(object, start, keys, dag))
    }

    /// The schema of an object whose properties' are `dag.entries` from `start`.
    #[cfg(not(feature = "dag-typed-ir"))]
    fn write_generic(object: &Object, start: usize, keys: &[Sym], dag: &mut Dag) -> Id {
        let properties = dag.object_from(start);
        let start = dag.items.len();
        for prop in object.props.iter().filter(|p| p.run == object.count) {
            let name = dag.string(keys[prop.key as usize]);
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

    /// `write_generic` as a record of the typed DAG, as `ObjectStrategy::to_dag` writes one, its
    /// keywords in the order properties, required, type.
    #[cfg(feature = "dag-typed-ir")]
    fn write_record(object: &Object, start: usize, keys: &[Sym], dag: &mut Dag) -> Id {
        use crate::dag::{REQ_ALL_SORTED, REQ_MASK64_SORTED, REQ_NONE, REQ_SLICE_SORTED};
        const ORDER: u8 = 1;
        let is_required = |p: &&Prop| p.run == object.count;
        let props = &object.props;
        let required = props.iter().filter(is_required).count();
        let (kind, a, b) = if required == 0 {
            (REQ_NONE, 0, 0)
        } else if required == props.len() {
            (REQ_ALL_SORTED, 0, 0)
        } else if props.len() <= 64 {
            let mask = (props.iter().enumerate())
                .filter(|(_, p)| is_required(p))
                .fold(0u64, |mask, (i, _)| mask | 1 << i);
            (REQ_MASK64_SORTED, mask as u32, (mask >> 32) as u32)
        } else {
            let from = dag.rec_req_scratch.len();
            (dag.rec_req_scratch).extend(
                props
                    .iter()
                    .filter(is_required)
                    .map(|p| keys[p.key as usize]),
            );
            (REQ_SLICE_SORTED, from as u32, required as u32)
        };
        dag.intern_record_from_entries(start, kind, a, b, ORDER, false)
    }
}

/// A tree being added to another, with its keys' ids there.
struct Absorbed<'a> {
    tree: &'a Summary,
    keys: Vec<KeyId>,
}

type Added = FxHashMap<Parts, Parts>;

/// The schemas written of the parts that nodes share.
#[derive(Default)]
struct Written {
    objects: FxHashMap<ObjectId, Option<Id>>,
    items: FxHashMap<NodeId, Id>,
}

/// A row being read into the summary.
struct Reading<'s, 't> {
    summary: &'s mut Summary,
    text: &'t str,
    row: u32,
    /// The node of the next value
    target: NodeId,
    /// If that is new, a node that is likely to hold the same
    like: NodeId,
    /// How many times this row put a list where it had put an object, or an object where it
    /// had put a list
    mixed: u32,
}

/// A list while its items are read: their node, and `Reading::mixed` when it opened.
struct OpenList {
    items: NodeId,
    mixed: u32,
}

/// An object while its members are read: the node it is at, and where in its properties the
/// next key is likely to be (after the last one read, objects at one position mostly
/// holding their keys in one order).
struct OpenObject {
    node: NodeId,
    object: ObjectId,
    next: usize,
    /// The member being read, if what it holds is to be shared
    new: Option<New>,
    /// While a new object has had the same keys as another, that object
    like: ObjectId,
}

/// A value being read into a node of its own.
struct New {
    node: NodeId,
    from: Mark,
    /// The node that is likely to hold the same, or that it is to be added to
    like: NodeId,
    revisit: bool,
}

impl Reading<'_, '_> {
    #[inline]
    fn scalar(&mut self, bit: u8) {
        self.summary.nodes[self.target as usize].scalars |= bit;
    }

    #[inline]
    fn member_key(&mut self, open: &mut OpenObject, key: &str) {
        let summary = &mut *self.summary;
        let props = &summary.objects[open.object as usize].props;
        let expected = props
            .get(open.next)
            .is_some_and(|p| *summary.keys[p.key as usize] == *key);
        let at = if expected {
            open.next
        } else {
            self.other_key(open, key)
        };
        let summary = &mut *self.summary;
        open.next = at + 1;
        let object = &mut summary.objects[open.object as usize];
        let prop = &mut object.props[at];
        if prop.run + 1 == object.count {
            prop.run = object.count;
        }
        let node = prop.node;
        self.target = node;
        let at = &summary.nodes[node as usize];
        // An object of many keys may be a map, whose values are mostly alike. (One this row
        // has put here is changed as it is)
        if at.shared
            && at.same < SAME
            && object.props.len() > WIDE
            && at.object_row.max(at.list_row) != self.row
        {
            self.revisit(open, node);
        }
    }
}

impl Reading<'_, '_> {
    /// Read the next value apart from what the node it is of shares.
    fn revisit(&mut self, open: &mut OpenObject, node: NodeId) {
        let from = self.summary.mark();
        self.target = self.summary.node();
        self.like = node;
        open.new = Some(New {
            node: self.target,
            from,
            like: node,
            revisit: true,
        });
    }

    /// The position of a key's property that is not the one likely to be next, added if the
    /// object has none.
    fn other_key(&mut self, open: &mut OpenObject, key: &str) -> usize {
        let summary = &mut *self.summary;
        let len = summary.objects[open.object as usize].props.len();
        let like = (summary.objects.get(open.like as usize)).and_then(|like| like.props.get(len));
        let like = like
            .filter(|p| *summary.keys[p.key as usize] == *key)
            .copied();
        let at = match like {
            // The keys so far are the other object's, so this is not one of them
            Some(like) => {
                let node = summary.node();
                summary.objects[open.object as usize].push(like.key, node);
                self.like = like.node;
                len
            }
            None => {
                open.like = NONE;
                let key = summary.key(key);
                let at = summary.property(open.object, open.next, key);
                if at == len {
                    let props = &summary.objects[open.object as usize].props;
                    self.like = if len > 0 { props[len - 1].node } else { NONE };
                }
                at
            }
        };
        if at == len {
            open.new = Some(New {
                node: summary.objects[open.object as usize].props[at].node,
                from: summary.mark(),
                like: self.like,
                revisit: false,
            });
        }
        let node = &mut summary.nodes[open.node as usize];
        if len == 0 && node.first == First::ListIfBare {
            node.first = if node.born == self.row {
                First::Object
            } else {
                First::List
            };
        }
        at
    }
}

impl Sink for Reading<'_, '_> {
    type Value = ();
    type List = OpenList;
    type Object = OpenObject;

    #[inline]
    fn null(&mut self) {
        self.scalar(NULL);
    }

    #[inline]
    fn boolean(&mut self, _: bool) {
        self.scalar(BOOLEAN);
    }

    #[inline]
    fn string(&mut self, _: u32, _: u32, _: bool) {
        self.scalar(STRING);
    }

    #[inline]
    fn number(&mut self, start: u32, end: u32, short_integer: bool) -> Result<(), Invalid> {
        let integer = short_integer
            || number_kind(&self.text[start as usize..end as usize]).map_err(|_| Invalid)?
                == INTEGER;
        self.scalar(if integer { INTEGERS } else { FLOAT });
        Ok(())
    }

    #[inline]
    fn open_list(&mut self) -> OpenList {
        let summary = &mut *self.summary;
        summary.own(self.target);
        let mixed = self.mixed;
        let node = &mut summary.nodes[self.target as usize];
        node.list_row = self.row;
        self.mixed += u32::from(node.object_row == self.row);
        let mut items = node.items;
        if items == NONE {
            if node.object == NONE {
                node.born = self.row;
            }
            // An object only this row has put here, and still bare, comes after the list
            let object = summary.objects.get(node.object as usize);
            let bare = node.born == self.row && object.is_some_and(|o| o.props.is_empty());
            let first = if bare {
                First::ListIfBare
            } else {
                First::Object
            };
            items = summary.items_at(self.target, first);
            self.like = (summary.nodes.get(self.like as usize)).map_or(NONE, |like| like.items);
        }
        self.target = items;
        OpenList { items, mixed }
    }

    #[inline]
    fn item(&mut self, list: &mut OpenList, _: ()) {
        self.target = list.items;
    }

    #[inline]
    fn close_list(&mut self, list: OpenList, len: u32) -> Result<(), Invalid> {
        // As `RowStates` refuses it: the order the usual path gives depends on the threads
        if len as usize >= LONG_LIST && self.mixed != list.mixed {
            return Err(Invalid);
        }
        Ok(())
    }

    #[inline]
    fn open_object(&mut self) -> OpenObject {
        let node = self.target;
        self.summary.own(node);
        let at = &mut self.summary.nodes[node as usize];
        if (at.object, at.items) == NOTHING {
            at.born = self.row;
        }
        let object = self.summary.object_at(node);
        let like = match self.summary.objects[object as usize].props.is_empty() {
            true => (self.summary.nodes.get(self.like as usize)).map_or(NONE, |like| like.object),
            false => NONE,
        };
        self.summary.objects[object as usize].count += 1;
        let at = &mut self.summary.nodes[node as usize];
        at.object_row = self.row;
        self.mixed += u32::from(at.list_row == self.row);
        OpenObject {
            node,
            object,
            next: 0,
            new: None,
            like,
        }
    }

    #[inline]
    fn key(&mut self, object: &mut OpenObject, start: u32, end: u32, escaped: bool) {
        let text = &self.text[start as usize..end as usize];
        if escaped {
            self.member_key(object, &unescape(text));
        } else {
            self.member_key(object, text);
        }
    }

    #[inline]
    fn member(&mut self, open: &mut OpenObject, _: ()) {
        let Some(new) = open.new.take() else {
            return;
        };
        let node = &self.summary.nodes[new.node as usize];
        if new.revisit {
            self.summary.revisit(new.like, new.node, new.from);
        } else if (node.object, node.items) != NOTHING {
            self.summary.share(new.node, new.from, new.like);
        }
    }

    #[inline]
    fn close_object(&mut self, _: OpenObject, _: u32, _: bool) {}
}
