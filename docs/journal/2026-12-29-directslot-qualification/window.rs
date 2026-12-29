use genson_core::parquet::{avro_record_fields, read_string_column_arrays};
use genson_core::{
    infer_json_schema_from_strings, infer_json_schema_only, schema, SchemaInferenceConfig,
};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    io::BufRead,
    time::Instant,
};

// INPUT_HELPERS

fn digest(text: &str) -> String {
    format!("{:016x}", xxhash_rust::xxh64::xxh64(text.as_bytes(), 0))
}

fn arrows(value: &Value) -> String {
    let repr = |native| {
        avro_record_fields(value, native)
            .map(|f| format!("{f:?}"))
            .unwrap_or_else(|e| format!("ERR:{e}"))
    };
    format!("{}|{}", repr(false), repr(true))
}

#[inline(never)]
fn infer_window(rows: &[String], cfg: SchemaInferenceConfig) -> (Value, bool, [f64; 4]) {
    let start = Instant::now();
    let result = infer_json_schema_only(rows, cfg).expect("inference");
    let returned = start.elapsed().as_secs_f64() * 1000.;
    let (fast, work, drain) = schema::drain();
    let full = start.elapsed().as_secs_f64() * 1000.;
    (result, fast, [returned, full, work, drain])
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let threads: usize = args[4].parse().unwrap();
    let action = &args[5];
    assert_eq!(std::env::var("GENSON_IN_PLACE").as_deref(), Ok("1"));
    assert!(std::env::var_os("GENSON_PARALLEL").is_none());
    let limit = args.get(6).map(|n| n.parse().unwrap());
    let rows = load_rows(&args[1], &args[2], 0, limit);
    let bytes: usize = rows.iter().map(String::len).sum();
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build()
        .unwrap();
    pool.install(|| {
        schema::drain();
        let cfg = config_for(&args[3], true);
        if action == "check" {
            let mut hashes = Vec::new();
            let mut route = Vec::new();
            for avro in [false, true] {
                let options = config_for(&args[3], avro);
                let (got, fast, _) = infer_window(&rows, options.clone());
                let counted = infer_json_schema_from_strings(&rows, options).unwrap();
                schema::drain();
                assert_eq!(
                    got.to_string(),
                    counted.schema.to_string(),
                    "schema differs"
                );
                hashes.push(digest(&got.to_string()));
                route.push(fast);
                if avro {
                    for native in [false, true] {
                        assert_eq!(
                            avro_record_fields(&got, native),
                            avro_record_fields(&counted.schema, native)
                        );
                    }
                    hashes.push(digest(&arrows(&got)));
                }
            }
            println!(
                "{}",
                json!({"rows":rows.len(),"bytes":bytes,"hashes":hashes,"route":route})
            );
            return;
        }
        let runs = if action == "wall" { 3 } else { 1 };
        if runs > 1 {
            drop(infer_window(&rows, cfg.clone()));
        }
        let mut samples = Vec::with_capacity(runs);
        let mut hash = String::new();
        let mut arrow = String::new();
        for idx in 0..runs {
            let options = cfg.clone();
            #[cfg(feature = "alloc-stats")]
            let (a, b, _) = genson_core::phase::lifetime(true);
            let (v, fast, m) = infer_window(&rows, options);
            #[cfg(feature = "alloc-stats")]
            let allocation = {
                let (z, y, p) = genson_core::phase::lifetime(false);
                (z - a, y - b, p)
            };
            #[cfg(not(feature = "alloc-stats"))]
            let allocation = (0, 0, 0);
            samples.push((fast, m, allocation));
            if idx + 1 == runs {
                hash = digest(&v.to_string());
                arrow = digest(&arrows(&v));
            }
        }
        let status = std::fs::read_to_string("/proc/self/status").unwrap();
        let hwm = status.lines().find(|l| l.starts_with("VmHWM:")).unwrap();
        let kb: f64 = hwm.split_whitespace().nth(1).unwrap().parse().unwrap();
        println!(
            "{}",
            json!({"rows":rows.len(),"bytes":bytes,"samples":samples,
            "rss":kb/1024., "hashes":[hash,arrow]})
        );
    });
}
