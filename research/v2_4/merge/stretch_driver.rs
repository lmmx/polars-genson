use genson_core::parquet::read_string_column_arrays;
use genson_core::{infer_json_schema_from_strings, stretch, SchemaInferenceConfig};
use std::collections::HashSet;
use std::io::BufRead;

// INSERT SHARED HELPERS

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let input = load_rows(&args[1], &args[2], usize::MAX);
    let cfg = config_for(&args[3]);
    let runs: usize = args[4].parse().unwrap();
    let pool = rayon::ThreadPoolBuilder::new().build().unwrap();
    let mut hashes = HashSet::new();
    let mut samples = Vec::new();
    let mut overhead = Vec::new();
    for mode in 1..=2 {
        stretch::set_mode(mode);
        overhead.push(pool.broadcast(|_| stretch::overhead()));
    }
    for i in 0..runs {
        for j in 0..3 {
            let mode = (i + j) % 3;
            stretch::set_mode(mode as u64);
            let schema = pool.install(|| {
                infer_json_schema_from_strings(&input, cfg.clone())
                    .unwrap()
                    .schema
            });
            let totals = stretch::take();
            let workers = pool.broadcast(|_| stretch::worker());
            hashes.insert(xxhash_rust::xxh64::xxh64(schema.to_string().as_bytes(), 0));
            assert!(totals[0] >= totals[1] && totals[0] > 0);
            samples.push((mode, totals, workers));
        }
    }
    assert_eq!(hashes.len(), 1);
    let schema = format!("{:016x}", hashes.iter().next().unwrap());
    println!(
        "{}",
        serde_json::json!({"schema_hash":schema,"overhead":overhead,"samples":samples})
    );
}
