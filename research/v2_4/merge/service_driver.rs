use genson_core::parquet::read_string_column_arrays;
use genson_core::{infer_json_schema_from_strings, service, SchemaInferenceConfig};
use std::collections::HashSet;
use std::io::BufRead;

// INSERT SHARED HELPERS

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let input = load_rows(&args[1], &args[2], usize::MAX);
    let cfg = config_for(&args[3]);
    let runs: usize = args[4].parse().unwrap();
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .build()
        .unwrap();
    let mut hashes = HashSet::new();
    let mut times = Vec::new();
    for _ in 0..runs {
        let schema = pool.install(|| {
            infer_json_schema_from_strings(&input, cfg.clone())
                .unwrap()
                .schema
        });
        hashes.insert(xxhash_rust::xxh64::xxh64(schema.to_string().as_bytes(), 0));
        let sample = service::sample();
        assert!(sample[0] >= sample[1] && sample[0] > 0);
        times.push(sample);
    }
    assert_eq!(hashes.len(), 1);
    let schema = format!("{:016x}", hashes.iter().next().unwrap());
    println!(
        "{}",
        serde_json::json!({"schema_hash":schema, "measurements":times})
    );
}
