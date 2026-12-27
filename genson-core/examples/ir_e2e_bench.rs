//! Matched end-to-end inference benchmark and full-corpus exact parity harness comparing:
//!   - `baseline_master`   (unmodified shipped `infer_json_schema_from_strings`)
//!   - `S1_in_place_ref`   (matched reference of `9feb4328`'s `S1_in_place_summary`)
//!   - `DirectSlot_L1_only` (frozen `DirectSlotIR` Layer-1 + unmodified Layer-2 `OnDag`)
//!   - `DirectSlot_L1_L2Q`  (frozen `DirectSlotIR` Layer-1 + proved Layer-2 Field-Independent Quotient)
//!
//! Usage:
//!   ir_e2e_bench <arm> <path> <col> <mode> [--limit N] [--threads T] [--runs R] [--no-avro]

use genson_core::exact_ir::consumer::infer_exact_ir;
use genson_core::parquet::{avro_record_fields, read_string_column_arrays};
use genson_core::{SchemaInferenceConfig, SchemaInferenceResult};
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::io::BufRead;
use std::time::Instant;

fn read_user_ms_and_rss_kb() -> (f64, u64) {
    let mut user_ms = 0.0;
    if let Ok(stat) = std::fs::read_to_string("/proc/self/stat") {
        if let Some(after) = stat.rsplit_once(')').map(|(_, s)| s) {
            let fields: Vec<&str> = after.split_whitespace().collect();
            if let Some(utime) = fields.get(11).and_then(|s| s.parse::<f64>().ok()) {
                user_ms = utime * 10.0;
            }
        }
    }
    let mut hwm_kb = 0u64;
    if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
        for line in status.lines() {
            if let Some(rest) = line.strip_prefix("VmHWM:") {
                if let Some(kb) = rest.split_whitespace().next().and_then(|s| s.parse::<u64>().ok())
                {
                    hwm_kb = kb;
                    break;
                }
            }
        }
    }
    (user_ms, hwm_kb)
}

fn load_rows(path: &str, col: &str, limit: Option<usize>) -> Vec<String> {
    if path.ends_with(".parquet") {
        let sc = read_string_column_arrays(path, col).expect("read parquet string col");
        let iter = sc.rows().into_iter().flatten().map(str::to_string);
        match limit {
            Some(lim) => iter.take(lim).collect(),
            None => iter.collect(),
        }
    } else {
        let f = std::fs::File::open(path).expect("open ndjson");
        let rdr = std::io::BufReader::new(f);
        let mut out = Vec::new();
        for line in rdr.lines() {
            if limit.is_some_and(|lim| out.len() >= lim) {
                break;
            }
            let l = line.expect("read line");
            if !l.trim().is_empty() {
                out.push(l);
            }
        }
        out
    }
}

fn config_for(mode: &str, avro: bool) -> SchemaInferenceConfig {
    let set = |xs: &[&str]| -> HashSet<String> { xs.iter().map(|s| s.to_string()).collect() };
    let mut cfg = SchemaInferenceConfig::default();
    cfg.avro = avro;
    cfg.delimiter = Some(b'\n');
    match mode {
        "claims_infer" => {
            cfg.map_threshold = 0;
            cfg.unify_maps = true;
            cfg.force_field_types = HashMap::from([("mainsnak".into(), "record".into())]);
            cfg.force_scalar_promotion =
                set(&["mainsnak", "datavalue", "precision", "latitude", "longitude"]);
            cfg.no_unify = set(&["qualifiers"]);
            cfg.wrap_root = Some("claims".into());
            cfg.max_builders = Some(100);
        }
        "map_labels" => {
            cfg.map_threshold = 0;
            cfg.wrap_root = Some("labels".into());
        }
        "map_descriptions" => {
            cfg.map_threshold = 0;
            cfg.wrap_root = Some("descriptions".into());
        }
        "map_aliases" => {
            cfg.map_threshold = 0;
            cfg.wrap_root = Some("aliases".into());
        }
        "sitelinks_unforced" => {
            cfg.map_threshold = 0;
            cfg.unify_maps = true;
            cfg.wrap_root = Some("sitelinks".into());
        }
        "sitelinks_forced" => {
            cfg.wrap_root = Some("sitelinks".into());
            cfg.force_field_types = HashMap::from([("sitelinks".into(), "map".into())]);
            cfg.max_builders = Some(100);
        }
        "default_ndjson" => {}
        other => panic!("unknown mode: {other}"),
    }
    cfg
}

fn median(mut xs: Vec<f64>) -> f64 {
    xs.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let n = xs.len();
    if n == 0 {
        0.0
    } else if n % 2 == 1 {
        xs[n / 2]
    } else {
        0.5 * (xs[n / 2 - 1] + xs[n / 2])
    }
}

#[inline(never)]
fn infer_window(
    arm: &str,
    rows: &[String],
    cfg: SchemaInferenceConfig,
    threads: usize,
) -> SchemaInferenceResult {
    infer_exact_ir(rows, cfg, arm, threads).expect("inference succeeded")
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 5 {
        eprintln!(
            "usage: {} <arm> <path> <col> <mode> [--limit N] [--threads T] [--runs R] [--no-avro]",
            args[0]
        );
        std::process::exit(2);
    }
    let arm = &args[1];
    let path = &args[2];
    let col = &args[3];
    let mode = &args[4];
    let mut limit = None;
    let mut threads = 1usize;
    let mut runs = 1usize;
    let mut avro = true;
    let mut i = 5;
    while i < args.len() {
        match args[i].as_str() {
            "--limit" => {
                i += 1;
                limit = Some(args[i].parse().expect("limit"));
            }
            "--threads" => {
                i += 1;
                threads = args[i].parse().expect("threads");
            }
            "--runs" => {
                i += 1;
                runs = args[i].parse().expect("runs");
            }
            "--no-avro" => {
                avro = false;
            }
            other => panic!("unknown arg: {other}"),
        }
        i += 1;
    }

    let rows = load_rows(path, col, limit);
    let total_bytes: usize = rows.iter().map(|r| r.len()).sum();
    let cfg = config_for(mode, avro);

    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads.max(1))
        .build()
        .expect("build rayon pool");

    let (
        wall_ms,
        user_ms,
        schema_hash,
        arrow_hash,
        schema_bytes,
        stage_map,
        total_allocs,
        total_alloc_bytes,
        peak_live_bytes,
    ) = pool.install(|| {
        if runs > 1 {
            let _ = infer_window(arm, &rows, cfg.clone(), 0);
        }

        let mut wall_ms = Vec::with_capacity(runs);
        let mut user_ms = Vec::with_capacity(runs);
        let mut schema_hash = String::new();
        let mut arrow_hash = String::new();
        let mut schema_bytes = 0usize;
        #[cfg(feature = "alloc-stats")]
        let mut stage_map: serde_json::Map<String, serde_json::Value> = serde_json::Map::new();
        #[cfg(feature = "alloc-stats")]
        let mut total_allocs = 0u64;
        #[cfg(feature = "alloc-stats")]
        let mut total_alloc_bytes = 0u64;
        #[cfg(feature = "alloc-stats")]
        let mut peak_live_bytes = 0u64;
        #[cfg(not(feature = "alloc-stats"))]
        let (stage_map, total_allocs, total_alloc_bytes, peak_live_bytes) =
            (serde_json::Map::new(), 0u64, 0u64, 0u64);

        for r in 0..runs {
            #[cfg(feature = "alloc-stats")]
            let _ = genson_core::phase::take_stats();

            let (u0, _) = read_user_ms_and_rss_kb();
            let t0 = Instant::now();
            let res = infer_window(arm, &rows, cfg.clone(), 0);
            let dt_ms = t0.elapsed().as_secs_f64() * 1000.0;
            let (u1, _) = read_user_ms_and_rss_kb();

            #[cfg(feature = "alloc-stats")]
            if r == 0 {
                for st in genson_core::phase::take_stats() {
                    total_allocs += st.allocations;
                    total_alloc_bytes += st.bytes;
                    peak_live_bytes = peak_live_bytes.max(st.peak_live);
                    let entry = stage_map
                        .entry(st.stage.to_string())
                        .or_insert_with(|| json!({"allocs": 0u64, "bytes": 0u64}));
                    let prev_a = entry["allocs"].as_u64().unwrap_or(0);
                    let prev_b = entry["bytes"].as_u64().unwrap_or(0);
                    *entry =
                        json!({"allocs": prev_a + st.allocations, "bytes": prev_b + st.bytes});
                }
            }

            wall_ms.push(dt_ms);
            user_ms.push((u1 - u0).max(0.0));
            if r + 1 == runs {
                let s = serde_json::to_string(&res.schema).unwrap();
                schema_bytes = s.len();
                schema_hash = format!("{:016x}", xxhash_rust::xxh64::xxh64(s.as_bytes(), 0));
                if avro {
                    let af = avro_record_fields(&res.schema, false)
                        .map(|f| format!("{f:?}"))
                        .unwrap_or_else(|e| format!("ERR:{e}"));
                    let at = avro_record_fields(&res.schema, true)
                        .map(|f| format!("{f:?}"))
                        .unwrap_or_else(|e| format!("ERR:{e}"));
                    let combined = format!("{af}|{at}");
                    arrow_hash =
                        format!("{:016x}", xxhash_rust::xxh64::xxh64(combined.as_bytes(), 0));
                }
            }
        }
        (
            wall_ms,
            user_ms,
            schema_hash,
            arrow_hash,
            schema_bytes,
            stage_map,
            total_allocs,
            total_alloc_bytes,
            peak_live_bytes,
        )
    });

    let (_, hwm_kb) = read_user_ms_and_rss_kb();
    let out = json!({
        "arm": arm,
        "mode": mode,
        "avro": avro,
        "rows": rows.len(),
        "bytes": total_bytes,
        "threads": threads,
        "runs": runs,
        "median_wall_ms": (median(wall_ms.clone()) * 1000.0).round() / 1000.0,
        "min_wall_ms": (wall_ms.iter().copied().fold(f64::INFINITY, f64::min) * 1000.0).round() / 1000.0,
        "median_user_ms": (median(user_ms) * 1000.0).round() / 1000.0,
        "peak_rss_mb": ((hwm_kb as f64) / 1024.0 * 100.0).round() / 100.0,
        "total_allocs": total_allocs,
        "total_alloc_mb": ((total_alloc_bytes as f64) / 1_048_576.0 * 1000.0).round() / 1000.0,
        "peak_live_mb": ((peak_live_bytes as f64) / 1_048_576.0 * 1000.0).round() / 1000.0,
        "stages": stage_map,
        "schema_bytes": schema_bytes,
        "schema_hash": schema_hash,
        "arrow_hash": arrow_hash,
    });
    println!("{}", serde_json::to_string(&out).unwrap());
}
