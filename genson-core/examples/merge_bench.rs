//! Constructor-first lower-bound ladder (`L0..L4`) and merge-reduction benchmark harness.
//!
//! Strictly opt-in (`--features merge-research,avro,parquet`). Zero `unsafe`.
//!
//! Usage:
//!   merge_bench ctor  <arm> <path> <col> <mode> [--limit N] [--threads T] [--runs R]
//!   merge_bench infer <arm> <path> <col> <mode> [--limit N] [--threads T] [--runs R] [--no-avro] [--hash]

use genson_core::genson_rs::merge_research::{run_ctor_arm, run_infer_arm};
use genson_core::parquet::read_string_column_arrays;
use genson_core::SchemaInferenceConfig;
use serde_json::json;
use std::collections::HashSet;
use std::io::BufRead;
use std::time::Instant;

fn read_user_ms_and_rss_kb() -> (f64, u64) {
    let mut user_ms = 0.0;
    if let Ok(stat) = std::fs::read_to_string("/proc/self/stat") {
        // Skip past the closing ')' of comm field in case it contains spaces.
        if let Some(after) = stat.rsplit_once(')').map(|(_, s)| s) {
            let fields: Vec<&str> = after.split_whitespace().collect();
            // After ')', state is fields[0], utime is field 14 overall -> fields[11].
            if let Some(utime) = fields.get(11).and_then(|s| s.parse::<f64>().ok()) {
                // Linux standard USER_HZ = 100.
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
        let sc = read_string_column_arrays(path, col).expect("read string col");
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

fn mode_params(mode: &str) -> (bool, Option<&'static str>) {
    match mode {
        "claims_infer" => (true, Some("claims")),
        "map_labels" => (true, Some("labels")),
        "map_descriptions" => (true, Some("descriptions")),
        "map_aliases" => (true, Some("aliases")),
        "sitelinks_forced" => (true, Some("sitelinks")),
        "default_ndjson" => (true, None),
        other => panic!("unknown mode: {other}"),
    }
}

fn config_for(mode: &str, avro: bool) -> SchemaInferenceConfig {
    let set = |xs: &[&str]| -> HashSet<String> { xs.iter().map(|s| s.to_string()).collect() };
    let mut cfg = SchemaInferenceConfig::default();
    cfg.avro = avro;
    match mode {
        "claims_infer" => {
            cfg.delimiter = Some(b'\n');
            cfg.map_threshold = 0;
            cfg.unify_maps = true;
            cfg.force_field_types = [("mainsnak".into(), "record".into())].into();
            cfg.force_scalar_promotion =
                set(&["mainsnak", "datavalue", "precision", "latitude", "longitude"]);
            cfg.no_unify = set(&["qualifiers"]);
            cfg.wrap_root = Some("claims".into());
            cfg.max_builders = Some(100);
        }
        "map_labels" => {
            cfg.delimiter = Some(b'\n');
            cfg.map_threshold = 0;
            cfg.wrap_root = Some("labels".into());
        }
        "map_descriptions" => {
            cfg.delimiter = Some(b'\n');
            cfg.map_threshold = 0;
            cfg.wrap_root = Some("descriptions".into());
        }
        "map_aliases" => {
            cfg.delimiter = Some(b'\n');
            cfg.map_threshold = 0;
            cfg.wrap_root = Some("aliases".into());
        }
        "sitelinks_forced" => {
            cfg.delimiter = Some(b'\n');
            cfg.wrap_root = Some("sitelinks".into());
            cfg.force_field_types = [("sitelinks".into(), "map".into())].into();
            cfg.max_builders = Some(100);
        }
        "default_ndjson" => {
            cfg.delimiter = Some(b'\n');
        }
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
fn ctor_window(
    arm: &str,
    rows: &[String],
    ndjson: bool,
    wrap_root: Option<&str>,
    threads: usize,
) -> (usize, usize, u64) {
    #[cfg(feature = "alloc-stats")]
    return genson_core::phase::record_stage("ctor", || {
        run_ctor_arm(arm, rows, ndjson, wrap_root, threads)
    });
    #[cfg(not(feature = "alloc-stats"))]
    run_ctor_arm(arm, rows, ndjson, wrap_root, threads)
}

#[inline(never)]
fn infer_window(
    arm: &str,
    rows: &[String],
    cfg: SchemaInferenceConfig,
    threads: usize,
) -> Result<genson_core::SchemaInferenceResult, String> {
    run_infer_arm(arm, rows, cfg, threads)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 6 {
        eprintln!("usage: merge_bench <ctor|infer> <arm> <path> <col> <mode> [--limit N] [--threads T] [--runs R] [--no-avro] [--hash]");
        std::process::exit(2);
    }
    let cmd = args[1].as_str();
    let arm = args[2].as_str();
    let path = args[3].as_str();
    let col = args[4].as_str();
    let mode = args[5].as_str();
    let mut limit: Option<usize> = None;
    let mut threads: usize = 1;
    let mut runs: usize = 1;
    let mut avro = true;
    let mut want_hash = false;
    let mut i = 6;
    while i < args.len() {
        match args[i].as_str() {
            "--limit" => {
                limit = Some(args[i + 1].parse().expect("limit"));
                i += 2;
            }
            "--threads" => {
                threads = args[i + 1].parse().expect("threads");
                i += 2;
            }
            "--runs" => {
                runs = args[i + 1].parse().expect("runs");
                i += 2;
            }
            "--no-avro" => {
                avro = false;
                i += 1;
            }
            "--hash" => {
                want_hash = true;
                i += 1;
            }
            other => panic!("unknown arg: {other}"),
        }
    }

    if cmd == "infer" {
        let _ = rayon::ThreadPoolBuilder::new()
            .num_threads(threads.max(1))
            .build_global();
    }
    let rows = load_rows(path, col, limit);
    let total_bytes: u64 = rows.iter().map(|s| s.len() as u64).sum();

    match cmd {
        "ctor" => {
            let (ndjson, wrap_root) = mode_params(mode);
            let mut wall_runs = Vec::with_capacity(runs);
            let mut user_runs = Vec::with_capacity(runs);
            let mut last = (0usize, 0usize, 0u64);
            #[cfg(feature = "alloc-stats")]
            let mut last_alloc = (0u64, 0u64, 0u64);
            for _ in 0..runs {
                #[cfg(feature = "alloc-stats")]
                let _ = genson_core::phase::take_stats();
                let (u0, _) = read_user_ms_and_rss_kb();
                let t0 = Instant::now();
                last = ctor_window(arm, &rows, ndjson, wrap_root, threads);
                let wall_ms = t0.elapsed().as_secs_f64() * 1000.0;
                let (u1, _) = read_user_ms_and_rss_kb();
                wall_runs.push((wall_ms * 1000.0).round() / 1000.0);
                user_runs.push(((u1 - u0) * 1000.0).round() / 1000.0);
                #[cfg(feature = "alloc-stats")]
                {
                    let st = genson_core::phase::take_stats();
                    if let Some(s) = st.last() {
                        last_alloc = (s.allocations, s.bytes, s.peak_live);
                    }
                }
            }
            let (_, hwm_kb) = read_user_ms_and_rss_kb();
            #[allow(unused_mut)]
            let mut obj = json!({
                "cmd": "ctor",
                "arm": arm,
                "path": path,
                "col": col,
                "mode": mode,
                "rows": rows.len(),
                "bytes": total_bytes,
                "threads": threads,
                "runs": runs,
                "ok": last.0,
                "aux": last.1,
                "hash_acc": last.2,
                "wall_ms_runs": wall_runs,
                "wall_ms_median": (median(wall_runs.clone()) * 1000.0).round() / 1000.0,
                "user_ms_runs": user_runs,
                "user_ms_median": (median(user_runs.clone()) * 1000.0).round() / 1000.0,
                "vm_hwm_kb": hwm_kb,
            });
            #[cfg(feature = "alloc-stats")]
            {
                obj["allocs"] = json!(last_alloc.0);
                obj["alloc_bytes"] = json!(last_alloc.1);
                obj["peak_live"] = json!(last_alloc.2);
            }
            println!("{obj}");
        }
        "infer" => {
            let cfg = config_for(mode, avro);
            let mut wall_runs = Vec::with_capacity(runs);
            let mut user_runs = Vec::with_capacity(runs);
            let mut schema_hash = String::new();
            let mut schema_len = 0usize;
            let mut processed_count = 0usize;
            #[cfg(feature = "alloc-stats")]
            let mut stage_stats_json = serde_json::Value::Null;

            for r in 0..runs {
                #[cfg(feature = "alloc-stats")]
                let _ = genson_core::phase::take_stats();
                let (u0, _) = read_user_ms_and_rss_kb();
                let t0 = Instant::now();
                let res = infer_window(arm, &rows, cfg.clone(), threads).expect("infer ok");
                let wall_ms = t0.elapsed().as_secs_f64() * 1000.0;
                let (u1, _) = read_user_ms_and_rss_kb();
                wall_runs.push((wall_ms * 1000.0).round() / 1000.0);
                user_runs.push(((u1 - u0) * 1000.0).round() / 1000.0);
                processed_count = res.processed_count;
                if want_hash && r == runs - 1 {
                    let s = serde_json::to_string(&res.schema).expect("serialize schema");
                    schema_len = s.len();
                    schema_hash = format!("{:016x}", xxhash_rust::xxh64::xxh64(s.as_bytes(), 0));
                }
                #[cfg(feature = "alloc-stats")]
                if r == runs - 1 {
                    let st = genson_core::phase::take_stats();
                    let arr: Vec<serde_json::Value> = st
                        .iter()
                        .map(|s| {
                            json!({
                                "stage": s.stage,
                                "allocs": s.allocations,
                                "bytes": s.bytes,
                                "peak_live": s.peak_live,
                            })
                        })
                        .collect();
                    stage_stats_json = json!(arr);
                }
            }
            let (_, hwm_kb) = read_user_ms_and_rss_kb();
            #[allow(unused_mut)]
            let mut obj = json!({
                "cmd": "infer",
                "arm": arm,
                "path": path,
                "col": col,
                "mode": mode,
                "avro": avro,
                "rows": rows.len(),
                "bytes": total_bytes,
                "threads": threads,
                "runs": runs,
                "processed_count": processed_count,
                "wall_ms_runs": wall_runs,
                "wall_ms_median": (median(wall_runs.clone()) * 1000.0).round() / 1000.0,
                "user_ms_runs": user_runs,
                "user_ms_median": (median(user_runs.clone()) * 1000.0).round() / 1000.0,
                "vm_hwm_kb": hwm_kb,
            });
            if want_hash {
                obj["schema_hash"] = json!(schema_hash);
                obj["schema_bytes"] = json!(schema_len);
            }
            #[cfg(feature = "alloc-stats")]
            {
                let total_allocs: u64 = stage_stats_json
                    .as_array()
                    .map(|xs| xs.iter().map(|x| x["allocs"].as_u64().unwrap_or(0)).sum())
                    .unwrap_or(0);
                let total_bytes: u64 = stage_stats_json
                    .as_array()
                    .map(|xs| xs.iter().map(|x| x["bytes"].as_u64().unwrap_or(0)).sum())
                    .unwrap_or(0);
                let peak_live: u64 = stage_stats_json
                    .as_array()
                    .map(|xs| {
                        xs.iter()
                            .map(|x| x["peak_live"].as_u64().unwrap_or(0))
                            .max()
                            .unwrap_or(0)
                    })
                    .unwrap_or(0);
                obj["total_allocs"] = json!(total_allocs);
                obj["total_alloc_bytes"] = json!(total_bytes);
                obj["peak_live_bytes"] = json!(peak_live);
                obj["stages"] = stage_stats_json;
            }
            println!("{obj}");
        }
        other => panic!("unknown cmd: {other}"),
    }
}
