//! Disposable, count-only instrumentation for a single call on shipped 7b97888.
//! Each child Rayon job inherits the identity of its outermost property job.
//! Nested work is charged once, including when it migrates to another worker.
use crate::genson_rs::interned::{RowState, RowStates, StateId, Strat};
use serde_json::{json, Value};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};

static RECORD: OnceLock<Mutex<serde_json::Map<String, Value>>> = OnceLock::new();

pub fn put(field: &str, v: Value) {
    let mut out = RECORD.get_or_init(Default::default).lock().unwrap();
    assert!(out.insert(field.into(), v).is_none());
}

macro_rules! counters {
    ($($name:ident),+ $(,)?) => {
        #[allow(non_camel_case_types)]
        #[derive(Copy, Clone)]
        pub(crate) enum Event { $($name),+ }
        const NAMES: &[&str] = &[$(stringify!($name)),+];
    };
}

counters![
    row_tasks,
    force_tasks,
    absorbed,
    skipped,
    fresh,
    direct,
    objects,
    fresh_objects,
    properties,
    intersect,
    aliases,
    builder_nodes,
    property_batches,
    property_tasks,
];

type Bank = [AtomicUsize; NAMES.len()];
static COUNTS: Bank = [const { AtomicUsize::new(0) }; NAMES.len()];
static PARALLEL: Bank = [const { AtomicUsize::new(0) }; NAMES.len()];
pub(crate) static ACTIVE: AtomicBool = AtomicBool::new(false);

type Weight = Arc<AtomicUsize>;
thread_local! {
    static OWNER: RefCell<Option<Weight>> = const { RefCell::new(None) };
}
static OUTER: Mutex<Vec<Vec<Weight>>> = Mutex::new(Vec::new());

pub(crate) fn add(key: Event, count: usize) {
    if ACTIVE.load(Relaxed) {
        COUNTS[key as usize].fetch_add(count, Relaxed);
        OWNER.with_borrow(|parent| {
            if let Some(owner) = parent {
                PARALLEL[key as usize].fetch_add(count, Relaxed);
                if matches!(key, Event::absorbed) {
                    owner.fetch_add(count, Relaxed);
                }
            }
        });
    }
}

pub(crate) fn fork(n: usize) -> Vec<Weight> {
    add(Event::property_batches, 1);
    if let Some(parent) = OWNER.with_borrow(Clone::clone) {
        return vec![parent; n];
    }
    let group: Vec<Weight> = (0..n).map(|_| Arc::default()).collect();
    if ACTIVE.load(Relaxed) {
        OUTER.lock().unwrap().push(group.clone());
    }
    group
}

pub(crate) fn task(owner: &Weight, f: impl FnOnce()) {
    let saved = OWNER.replace(Some(owner.clone()));
    add(Event::property_tasks, 1);
    f();
    OWNER.set(saved);
}

// Expanded schema size before forcing. Count a shared child once per incoming
// edge because unintern() expands the aliases before the forced-map rewrite.
fn expanded(rows: &RowStates, state: StateId, memo: &mut HashMap<StateId, usize>) -> usize {
    if let Some(&n) = memo.get(&state) {
        return n;
    }
    let mut n = 1;
    for s in rows.strats(state) {
        match *s {
            Strat::List(child) => n += expanded(rows, child, memo),
            Strat::Object(id) => {
                for &(_, child) in rows.obj(id).props.iter() {
                    n += expanded(rows, child, memo);
                }
            }
            _ => {}
        }
    }
    memo.insert(state, n);
    n
}

pub(crate) fn rows(blocks: &[(RowStates, Vec<RowState>)], chunk_size: usize, forced: bool) {
    put("route", json!(if forced { "forced" } else { "interned" }));
    let mut hashes = HashSet::new();
    let mut inspected = 0;
    let mut growth = Vec::new();
    let mut groups: Vec<Vec<usize>> = Vec::new();
    let mut index: usize = 0;
    let mut inventory = Vec::new();
    for (states, block) in blocks {
        let mut memo = HashMap::new();
        inventory.push(states.inventory(block.len()));
        for row in block {
            if index.is_multiple_of(chunk_size) {
                groups.push(Vec::new());
            }
            index += 1;
            if let Some((state, hash)) = row {
                inspected += 1;
                if hashes.insert(*hash) {
                    groups
                        .last_mut()
                        .unwrap()
                        .push(expanded(states, *state, &mut memo));
                }
            }
            if index.is_power_of_two() {
                growth.push([index, hashes.len()]);
            }
        }
    }
    if !index.is_power_of_two() {
        growth.push([index, hashes.len()]);
    }
    put("growth", json!(growth));
    put("blocks", json!(inventory));
    put("hashed", json!(inspected));
    put("distinct", json!(hashes.len()));
    put("expanded", json!(groups.iter().flatten().sum::<usize>()));
    put("chunk_size", json!(chunk_size));
    put(
        "chunk_distinct",
        json!(groups.iter().map(Vec::len).collect::<Vec<_>>()),
    );
    if forced {
        put("force_groups", json!(groups));
    }
}

#[derive(Default, serde::Serialize)]
pub(crate) struct Accumulator {
    pub nodes: usize,
    pub max_depth: usize,
    pub states: usize,
    pub objects: usize,
    pub lists: usize,
    pub properties: usize,
    pub aliases: usize,
    pub required: usize,
    pub max_width: usize,
    pub strategies: usize,
}

pub(crate) fn finish(builder: &mut crate::genson_rs::SchemaBuilder, processed: usize) {
    ACTIVE.store(false, Relaxed);
    let mut shape = Accumulator::default();
    builder.root_node_mut().inventory(&mut shape, 0);
    put("accumulator", json!(shape));
    put("processed", json!(processed));
}

pub fn value_nodes(v: &Value) -> usize {
    1 + match v {
        Value::Object(obj) => obj.values().map(value_nodes).sum::<usize>(),
        Value::Array(arr) => arr.iter().map(value_nodes).sum(),
        _ => 0,
    }
}

pub(crate) static DAG_GET: AtomicUsize = AtomicUsize::new(0);
pub(crate) static DAG_TERM: AtomicUsize = AtomicUsize::new(0);
pub(crate) static DAG_WORDS: AtomicUsize = AtomicUsize::new(0);
pub(crate) static DAG_INTERN: AtomicUsize = AtomicUsize::new(0);
pub(crate) static REWRITTEN: AtomicUsize = AtomicUsize::new(0);

pub(crate) fn dag_snapshot(name: &str) {
    put(
        name,
        json!({
            "get": DAG_GET.swap(0, Relaxed), "term": DAG_TERM.swap(0, Relaxed),
            "intern": DAG_INTERN.swap(0, Relaxed), "words": DAG_WORDS.swap(0, Relaxed),
            "rewritten": REWRITTEN.swap(0, Relaxed)
        }),
    );
}

fn values(bank: &Bank) -> Value {
    Value::Object(
        NAMES
            .iter()
            .zip(bank)
            .map(|(&k, v)| (k.into(), json!(v.load(Relaxed))))
            .collect(),
    )
}

pub fn report() -> Value {
    let groups: Vec<Vec<usize>> = OUTER
        .lock()
        .unwrap()
        .iter()
        .map(|v| v.iter().map(|w| w.load(Relaxed)).collect())
        .collect();
    put("property_groups", json!(groups));
    put("merge", values(&COUNTS));
    put("parallel", values(&PARALLEL));
    let mut out = RECORD.get().unwrap().lock().unwrap().clone();
    let admitted = match out["route"].as_str().unwrap() {
        "interned" | "forced" => out["processed"].as_u64().unwrap(),
        _ => 0,
    };
    out.insert("admitted".into(), json!(admitted));
    out.entry("force_groups").or_insert(json!([]));
    Value::Object(out)
}
