//! One inference of one input, shipped or in place, in a fresh process: prints a JSON
//! object of its wall and CPU time, the process's peak RSS, a hash of the schema and (with
//! `alloc-stats`) each stage's allocations. Copied to `genson-core/examples/` to be built.
//!
//! Usage: `[GENSON_IN_PLACE=1] RAYON_NUM_THREADS=N in_place_bench <file> <column> <mode>`
//! where `<file>` is Parquet, or NDJSON (its column then ignored), and `<mode>` is
//! `claims`, `forced:<field>`, `map:<field>`, `default` or `json` (no delimiter).
use genson_core::{infer_json_schema_only, SchemaInferenceConfig};

fn config(mode: &str) -> SchemaInferenceConfig {
    let set = |names: &[&str]| names.iter().map(|s| s.to_string()).collect();
    let base = SchemaInferenceConfig {
        delimiter: (mode != "json").then_some(b'\n'),
        avro: true,
        ..Default::default()
    };
    match mode.split_once(':') {
        // wikidata-pq's options: claims (process.normalise_claims_direct), and the maps of
        // labels, descriptions and aliases (process.normalise_map_direct)
        None if mode == "claims" => SchemaInferenceConfig {
            schema_uri: None,
            map_threshold: 0,
            unify_maps: true,
            force_field_types: [("mainsnak".to_string(), "record".to_string())].into(),
            force_scalar_promotion: set(&[
                "mainsnak", "datavalue", "precision", "latitude", "longitude",
            ]),
            no_unify: set(&["qualifiers"]),
            wrap_root: Some("claims".to_string()),
            max_builders: Some(100),
            ..base
        },
        Some(("map", field)) => SchemaInferenceConfig {
            schema_uri: None,
            map_threshold: 0,
            wrap_root: Some(field.to_string()),
            ..base
        },
        Some(("forced", field)) => SchemaInferenceConfig {
            schema_uri: None,
            force_field_types: [(field.to_string(), "map".to_string())].into(),
            wrap_root: Some(field.to_string()),
            ..base
        },
        _ => base,
    }
}

/// CPU seconds and peak RSS in KB.
fn rusage() -> (f64, i64) {
    let mut ru: [i64; 18] = [0; 18];
    extern "C" {
        fn getrusage(who: i32, usage: *mut [i64; 18]) -> i32;
    }
    unsafe { getrusage(0, &mut ru) };
    ((ru[0] + ru[2]) as f64 + (ru[1] + ru[3]) as f64 / 1e6, ru[4])
}

#[inline(never)]
fn measured<R>(f: impl FnOnce() -> R) -> R {
    f()
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (path, column, mode) = (&args[1], &args[2], &args[3]);
    let (arrays, text);
    let rows: Vec<&str> = if path.ends_with(".parquet") {
        arrays = genson_core::parquet::read_string_column_arrays(path, column).unwrap();
        arrays.rows().into_iter().flatten().collect()
    } else {
        text = std::fs::read_to_string(path).unwrap();
        text.lines().collect()
    };
    let config = config(mode);
    // The pool's one worker does all the work where there is one thread, so that callgrind
    // collects the whole of `measured`
    let pool = rayon::ThreadPoolBuilder::new().build().unwrap();
    pool.install(|| rayon::join(|| (), || ()));
    let (_, before) = rusage();
    #[cfg(feature = "alloc-stats")]
    genson_core::phase::take_stats();
    let (cpu, _) = rusage();
    let t = std::time::Instant::now();
    let schema = pool.install(|| measured(|| infer_json_schema_only(&rows, config)));
    let wall = t.elapsed().as_secs_f64();
    let (after, rss) = rusage();
    let schema = schema.map_or_else(|e| format!("error: {e}"), |s| s.to_string());
    #[cfg(feature = "alloc-stats")]
    let stages = genson_core::phase::take_stats()
        .iter()
        .map(|s| format!("[\"{}\",{},{},{}]", s.stage, s.allocations, s.bytes, s.peak_live))
        .collect::<Vec<_>>()
        .join(",");
    #[cfg(not(feature = "alloc-stats"))]
    let stages = "";
    println!(
        "{{\"rows\":{},\"wall\":{wall:.6},\"cpu\":{:.6},\"rss_before_kb\":{before},\"rss_kb\":{rss},\"schema\":\"{:016x}\",\"schema_bytes\":{},\"stages\":[{stages}]}}",
        rows.len(),
        after - cpu,
        xxhash_rust::xxh64::xxh64(schema.as_bytes(), 0),
        schema.len(),
    );
}
