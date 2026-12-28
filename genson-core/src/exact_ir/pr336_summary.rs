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
//! Rows that fill the tree with copies of the same few parts are refused too
//! (`Summary::repeats`), for speed and memory.

use crate::dag::{kw, Dag, Id, Sym};
use crate::exact_ir::{classify_long_number, read_whole_doc};

/// Verbatim PR #336 (`9a0a8cbad05e988830b93863c5721ac46cc26af3`) helpers from `interned.rs`.
pub(crate) struct Unsupported;
const INTEGER: u32 = 3;
const FLOAT_STATE: u32 = 4;
const LONG_LIST: usize = 10;

fn row_text<'r>(
    row: &'r str,
    ndjson: bool,
    wrap_root: Option<&str>,
) -> Result<Option<&'r str>, Unsupported> {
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
    let is_object = text.trim_start().starts_with('{');
    match wrap_root {
        None if !is_object => return Err(Unsupported),
        Some(field) if !ndjson && field.contains(['{', '}']) => return Err(Unsupported),
        _ => {}
    }
    if !ndjson && !read_whole_doc(text, wrap_root.is_some()) {
        return Err(Unsupported);
    }
    Ok(Some(text))
}

fn number_kind(text: &str) -> Result<u32, Unsupported> {
    match classify_long_number(text) {
        Ok(false) => Ok(INTEGER),
        Ok(true) => Ok(FLOAT_STATE),
        Err(()) => Err(Unsupported),
    }
}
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
    node: NodeId,
    /// How many objects held the property, counting from the first and stopping at one that
    /// did not: it is required if they all did (`Object::count`)
    run: u64,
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
            mixed: 0,
        };
        if let Some(field) = wrap_root {
            let mut wrapper = reading.open_object();
            reading.member_key(&mut wrapper, field);
        }
        read(text, &mut reading).map_err(|_| Unsupported)?;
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
                    (prop.key, shapes[prop.node as usize - from]).hash(&mut shape);
                }
            }
            inside += parts;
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
        let keys: Vec<KeyId> = other.keys.iter().map(|key| self.key(key)).collect();
        self.absorb_node(ROOT, other, ROOT, &keys);
    }

    /// Add `other`'s node `from` to the node `into`, `other`'s keys being `keys` here.
    fn absorb_node(&mut self, into: NodeId, other: &Summary, from: NodeId, keys: &[KeyId]) {
        let node = other.nodes[from as usize];
        self.nodes[into as usize].scalars |= node.scalars;
        let list_first = node.first != First::Object;
        if node.items != NONE && list_first {
            let items = self.items_at(into, First::Object);
            self.absorb_node(items, other, node.items, keys);
        }
        if node.object != NONE {
            let object = self.object_at(into, 0);
            self.absorb_object(object, other, &other.objects[node.object as usize], keys);
        }
        if node.items != NONE && !list_first {
            let items = self.items_at(into, First::Object);
            self.absorb_node(items, other, node.items, keys);
        }
    }

    fn absorb_object(&mut self, into: ObjectId, other: &Summary, from: &Object, keys: &[KeyId]) {
        let count = self.objects[into as usize].count;
        let mut next = 0;
        for prop in &from.props {
            let key = keys[prop.key as usize];
            let at = self.property(into, next, key);
            next = at + 1;
            let own = &mut self.objects[into as usize].props[at];
            if own.run == count && prop.run == from.count {
                own.run = count + from.count;
            }
            let node = own.node;
            self.absorb_node(node, other, prop.node, keys);
        }
        self.objects[into as usize].count = count + from.count;
    }

    /// The position of an object's property, looked for first at `next`, and added at the
    /// end if the object has none of that key.
    fn property(&mut self, object: ObjectId, next: usize, key: KeyId) -> usize {
        let props = &self.objects[object as usize];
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
        self.write(ROOT, &keys, dag)
    }

    fn write(&self, node: NodeId, keys: &[Sym], dag: &mut Dag) -> Id {
        let node = self.nodes[node as usize];
        let mut types = node.scalars;
        if types & FLOAT != 0 {
            types &= !INTEGERS;
        }
        let object = (node.object != NONE)
            .then(|| self.write_object(&self.objects[node.object as usize], keys, dag))
            .flatten();
        if node.object != NONE && object.is_none() {
            types |= BARE_OBJECT;
        }
        let list = (node.items != NONE).then(|| {
            let items = self.write(node.items, keys, dag);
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
    fn write_object(&self, object: &Object, keys: &[Sym], dag: &mut Dag) -> Option<Id> {
        if object.props.is_empty() {
            return None;
        }
        let start = dag.entries.len();
        for prop in &object.props {
            let schema = self.write(prop.node, keys, dag);
            dag.entries.push((keys[prop.key as usize], schema));
        }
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
        Some(dag.object_from(start))
    }
}

/// A row being read into the summary.
struct Reading<'s, 't> {
    summary: &'s mut Summary,
    text: &'t str,
    row: u32,
    /// The node of the next value
    target: NodeId,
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
            let bare = props.is_empty();
            let key = summary.key(key);
            let at = summary.property(open.object, open.next, key);
            let node = &mut summary.nodes[open.node as usize];
            if bare && node.first == First::ListIfBare {
                let born = summary.objects[open.object as usize].born;
                node.first = if born == self.row {
                    First::Object
                } else {
                    First::List
                };
            }
            at
        };
        open.next = at + 1;
        let object = &mut summary.objects[open.object as usize];
        let prop = &mut object.props[at];
        if prop.run + 1 == object.count {
            prop.run = object.count;
        }
        self.target = prop.node;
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
        let mixed = self.mixed;
        let node = &mut summary.nodes[self.target as usize];
        node.list_row = self.row;
        self.mixed += u32::from(node.object_row == self.row);
        let mut items = node.items;
        if items == NONE {
            // An object only this row has put here, and still bare, comes after the list
            let bare = summary
                .objects
                .get(node.object as usize)
                .is_some_and(|o| o.born == self.row && o.props.is_empty());
            let first = if bare {
                First::ListIfBare
            } else {
                First::Object
            };
            items = summary.items_at(self.target, first);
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
        let object = self.summary.object_at(node, self.row);
        self.summary.objects[object as usize].count += 1;
        let at = &mut self.summary.nodes[node as usize];
        at.object_row = self.row;
        self.mixed += u32::from(at.list_row == self.row);
        OpenObject {
            node,
            object,
            next: 0,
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
    fn member(&mut self, _: &mut OpenObject, _: ()) {}

    #[inline]
    fn close_object(&mut self, _: OpenObject, _: u32, _: bool) {}
}


/// Diagnostic stats for PR #336 `Summary` qualification (does not alter hot paths).
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct SummaryStats {
    pub blocks: usize,
    pub rows_ms: f64,
    pub merge_ms: f64,
    pub nodes: usize,
    pub objects: usize,
    pub props: usize,
    pub keys: usize,
}

impl Summary {
    pub(crate) fn stats_snapshot(&self, blocks: usize, rows_ms: f64, merge_ms: f64) -> SummaryStats {
        SummaryStats {
            blocks,
            rows_ms,
            merge_ms,
            nodes: self.nodes.len(),
            objects: self.objects.len(),
            props: self.objects.iter().map(|o| o.props.len()).sum(),
            keys: self.keys.len(),
        }
    }

    /// Identical to `Summary::of_rows`, plus wall-clock phase timing for `rows` and `merge`.
    pub(crate) fn of_rows_timed<S: AsRef<str> + Sync>(
        rows: &[S],
        ndjson: bool,
        wrap_root: Option<&str>,
    ) -> Option<(Summary, SummaryStats)> {
        let block_len = rows.len().div_ceil(rayon::current_num_threads() * 4).max(1);
        let t_rows = std::time::Instant::now();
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
        let rows_ms = t_rows.elapsed().as_secs_f64() * 1000.0;
        let num_blocks = blocks.len();
        let t_merge = std::time::Instant::now();
        let merged = crate::phase::merge(|| {
            let mut blocks = blocks.into_iter().filter(|block| block.rows > 0);
            let mut merged = blocks.next()?;
            for block in blocks {
                merged.absorb(&block);
            }
            Some(merged)
        })?;
        let merge_ms = t_merge.elapsed().as_secs_f64() * 1000.0;
        let st = merged.stats_snapshot(num_blocks, rows_ms, merge_ms);
        Some((merged, st))
    }

    /// Separate comparator for PR #336 current head (`43610e9329c902dcc310bcc578c5e960a3cf8623`,
    /// commit `5a2aacb`), identical to frozen `9a0a8cb` except checking `merged.repeats()` after
    /// each block merge. Kept strictly separate from frozen `of_rows_timed` (`9a0a8cb`).
    pub(crate) fn of_rows_timed_head_43610e9<S: AsRef<str> + Sync>(
        rows: &[S],
        ndjson: bool,
        wrap_root: Option<&str>,
    ) -> Option<(Summary, SummaryStats)> {
        let block_len = rows.len().div_ceil(rayon::current_num_threads() * 4).max(1);
        let t_rows = std::time::Instant::now();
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
        let rows_ms = t_rows.elapsed().as_secs_f64() * 1000.0;
        let num_blocks = blocks.len();
        let t_merge = std::time::Instant::now();
        let merged = crate::phase::merge(|| {
            let mut blocks = blocks.into_iter().filter(|block| block.rows > 0);
            let mut merged = blocks.next()?;
            for block in blocks {
                merged.absorb(&block);
                // Commit 5a2aacb: Many threads' blocks can each be too small to have been looked at
                if merged.repeats() {
                    return None;
                }
            }
            Some(merged)
        })?;
        let merge_ms = t_merge.elapsed().as_secs_f64() * 1000.0;
        let st = merged.stats_snapshot(num_blocks, rows_ms, merge_ms);
        Some((merged, st))
    }
}
