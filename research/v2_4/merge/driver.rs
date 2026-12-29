//! Read the same inference slice as distill_driver, once, without timing it.
use genson_core::extract::{extract_invariants_rows, Extracted, Scan};
use genson_core::parquet::read_string_column_arrays;
use genson_core::{infer_json_schema_from_strings, shape, SchemaInferenceConfig};
use serde_json::json;
use std::collections::HashSet;
use std::io::BufRead;

// INSERT SHARED HELPERS

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let (cmd, path, col, mode) = (&args[1], &args[2], &args[3], &args[4]);
    let limit: usize = args[5].parse().unwrap();
    let rows = if cmd == "infer" {
        load_rows(path, col, limit)
    } else {
        read_string_column_arrays(path, col)
            .unwrap()
            .rows()
            .into_iter()
            .take(limit)
            .map(|v| v.expect("nullable pipeline not covered").to_string())
            .collect()
    };
    let bytes: usize = rows.iter().map(String::len).sum();
    shape::put("rows", json!(rows.len()));
    shape::put("bytes", json!(bytes));
    shape::put("threads", json!(rayon::current_num_threads()));
    if cmd == "pipe" {
        shape::put("route", json!("known"));
        shape::put("input_rows", json!(0));
    } else {
        let raw_rows: Vec<_> = rows.iter().map(|r| Some(r.as_str())).collect();
        let slim: Option<Extracted> = if cmd == "cold_pipe" && mode.contains("claims") {
            // INSERT INVARIANTS
            Some(Extracted::from(
                extract_invariants_rows(&raw_rows, &invariants, Scan::Keyed).unwrap(),
            ))
        } else {
            None
        };
        let input: Vec<_> = match &slim {
            Some(e) => e.rows.iter().filter_map(Option::as_deref).collect(),
            None => raw_rows.into_iter().flatten().collect(),
        };
        let cfg = config_for(mode);
        shape::put("input_rows", json!(input.len()));
        let schema = rayon::ThreadPoolBuilder::new()
            .build()
            .unwrap()
            .install(|| infer_json_schema_from_strings(&input, cfg).unwrap().schema);
        let hash = xxhash_rust::xxh64::xxh64(schema.to_string().as_bytes(), 0);
        shape::put("schema_hash", json!(format!("{hash:016x}")));
        shape::put("output_nodes", json!(shape::value_nodes(&schema)));
    }
    println!("{}", shape::report());
}
