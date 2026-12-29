// A single public call, with no library edits, route flags, clock, drop
// instrumentation or allocation tracking. Only reader self costs are compared.
use genson_core::{infer_json_schema_only, SchemaInferenceConfig};
use std::{env, fs};

fn main() {
    let args: Vec<_> = env::args().collect();
    assert_eq!(args.len(), 3);
    assert_eq!(env::var("GENSON_IN_PLACE").as_deref(), Ok("1"));
    assert!(env::var_os("GENSON_PARALLEL").is_none());
    assert!(env::var_os("GENSON_STREAM_DECODE").is_none());
    let limit: usize = args[2].parse().unwrap();
    let text = fs::read_to_string(&args[1]).unwrap();
    let rows = text
        .lines()
        .take(limit)
        .map(str::to_owned)
        .collect::<Vec<_>>();
    assert_eq!(rows.len(), limit);
    let cfg = SchemaInferenceConfig {
        delimiter: Some(b'\n'),
        avro: true,
        ..Default::default()
    };
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .build()
        .unwrap();
    let v = pool.install(|| infer_json_schema_only(&rows, cfg)).unwrap();
    let digest = xxhash_rust::xxh64::xxh64(v.to_string().as_bytes(), 0);
    let bytes = rows.iter().map(|r| r.len()).sum::<usize>();
    println!("{limit} {bytes} {digest:016x}");
}
