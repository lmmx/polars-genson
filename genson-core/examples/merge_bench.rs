//! Constructor-first lower-bound ladder (`L0..L4`) and merge-reduction benchmark harness.
//!
//! Strictly opt-in (`--features merge-research,avro,parquet`). Zero `unsafe`.
//!
//! Usage:
//!   merge_bench ctor <arm> <path> <col> <mode> [--limit N] [--threads T] [--runs R]
//!
//! Arms for `ctor`:
//!   L0_lex_noop | L1_lex_key_intern | L2_ctor_in_place_summary
//!   L3_ctor_flat_rowstates | L4_ctor_shipped_rowstates

use genson_core::genson_rs::merge_research::run_ctor_arm;
use genson_core::parquet::read_string_column_arrays;
use serde_json::json;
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

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 6 {
        eprintln!("usage: merge_bench ctor <arm> <path> <col> <mode> [--limit N] [--threads T] [--runs R]");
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
            other => panic!("unknown arg: {other}"),
        }
    }

    let rows = load_rows(path, col, limit);
    let total_bytes: u64 = rows.iter().map(|s| s.len() as u64).sum();
    let (ndjson, wrap_root) = mode_params(mode);

    match cmd {
        "ctor" => {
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
        other => panic!("unknown cmd: {other}"),
    }
}
