//! Isolated constructor-first pricing harness for `L0`, `L1`, `L2_s1`, `L4_rowstates`,
//! and candidate exact IR constructors `C1`..`C5`.
//!
//! Usage:
//!   ir_ctor_ladder <arm> <path> <col> <wrap_or_none> [--limit N] [--threads T] [--runs R] [--count]

use genson_core::exact_ir::constructors::{run_isolated_ctor, CtorPrimitives};
use genson_core::parquet::read_string_column_arrays;
use serde_json::json;
use std::io::BufRead;
use std::time::Instant;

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
    wrap: Option<&str>,
    threads: usize,
    count: bool,
) -> CtorPrimitives {
    run_isolated_ctor(arm, rows, true, wrap, threads, count)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 5 {
        eprintln!(
            "usage: {} <arm> <path> <col> <wrap_or_none> [--limit N] [--threads T] [--runs R] [--count]",
            args[0]
        );
        std::process::exit(2);
    }
    let arm = &args[1];
    let path = &args[2];
    let col = &args[3];
    let wrap = if args[4] == "none" {
        None
    } else {
        Some(args[4].as_str())
    };
    let mut limit = None;
    let mut threads = 1usize;
    let mut runs = 1usize;
    let mut count = false;
    let mut dump_ndjson: Option<String> = None;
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
            "--count" => {
                count = true;
            }
            "--dump-ndjson" => {
                i += 1;
                dump_ndjson = Some(args[i].clone());
            }
            other => panic!("unknown arg: {other}"),
        }
        i += 1;
    }

    let rows = load_rows(path, col, limit);
    if let Some(out_path) = dump_ndjson {
        use std::io::Write;
        let mut f = std::io::BufWriter::new(std::fs::File::create(&out_path).expect("create dump"));
        for r in &rows {
            writeln!(f, "{r}").expect("write row");
        }
        return;
    }
    let total_bytes: usize = rows.iter().map(|r| r.len()).sum();

    if runs > 1 {
        // Warmup
        let _ = ctor_window(arm, &rows, wrap, threads, count);
    }

    let mut times_ms = Vec::with_capacity(runs);
    let mut last_prim = CtorPrimitives::default();
    #[cfg(feature = "alloc-stats")]
    let mut allocs_total = 0u64;
    #[cfg(feature = "alloc-stats")]
    let mut alloc_bytes = 0u64;
    #[cfg(feature = "alloc-stats")]
    let mut peak_live_bytes = 0u64;
    #[cfg(not(feature = "alloc-stats"))]
    let (allocs_total, alloc_bytes, peak_live_bytes) = (0u64, 0u64, 0u64);

    for r in 0..runs {
        #[cfg(feature = "alloc-stats")]
        let _ = genson_core::phase::take_stats();

        let t0 = Instant::now();
        let prim = ctor_window(arm, &rows, wrap, threads, count);
        let dt_ms = t0.elapsed().as_secs_f64() * 1000.0;

        #[cfg(feature = "alloc-stats")]
        if r == 0 {
            for st in genson_core::phase::take_stats() {
                allocs_total += st.allocations;
                alloc_bytes += st.bytes;
                peak_live_bytes = peak_live_bytes.max(st.peak_live);
            }
        }
        #[cfg(not(feature = "alloc-stats"))]
        let _ = r;

        times_ms.push(dt_ms);
        last_prim = prim;
    }

    let out = json!({
        "arm": arm,
        "rows": rows.len(),
        "bytes": total_bytes,
        "threads": threads,
        "runs": runs,
        "median_ms": (median(times_ms.clone()) * 1000.0).round() / 1000.0,
        "min_ms": (times_ms.iter().copied().fold(f64::INFINITY, f64::min) * 1000.0).round() / 1000.0,
        "allocs": allocs_total,
        "alloc_mb": ((alloc_bytes as f64) / 1_048_576.0 * 1000.0).round() / 1000.0,
        "peak_live_mb": ((peak_live_bytes as f64) / 1_048_576.0 * 1000.0).round() / 1000.0,
        "primitives": last_prim,
    });
    println!("{}", serde_json::to_string(&out).unwrap());
}
