// Copy to genson-core/examples/ in a disposable checkout of 27dd714.
// cargo run --locked -p genson-core --example record_replay --features record-avro < cases.jsonl
#![allow(dead_code)]
#[path = "../src/dag.rs"]
mod dag;
#[path = "../src/schema/record_avro.rs"]
mod record_avro;
#[path = "../src/value.rs"]
mod value;

use genson_core::{schema::reorder_unions, SchemaInferenceResult};
use serde_json::Value;
use std::io::BufRead;

fn main() {
    let mut hits = 0;
    let mut declines = 0;
    for (i, line) in std::io::stdin().lock().lines().enumerate() {
        let line = line.unwrap();
        let (expected, mut schema): (bool, Value) = serde_json::from_str(&line).unwrap();
        let mut dag = dag::Dag::new();
        let root = dag.intern_value(&schema);
        let result = record_avro::compile(&dag, root);
        assert_eq!(expected, result.is_some(), "admission on line {}", i + 1);
        let Some(avro) = result else {
            declines += 1;
            continue;
        };
        reorder_unions(&mut schema);
        let reference = SchemaInferenceResult { schema, processed_count: 1 }
            .to_avro_schema("genson", Some(""), Some(""), false);
        assert_eq!(avro.to_string(), reference.to_string(), "Avro on line {}", i + 1);
        hits += 1;
    }
    assert_eq!((hits, declines), (3002, 18));
    println!("{hits} matching ordered Avro outputs, {declines} expected declines");
}
