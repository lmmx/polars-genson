//! CLI for the disposable schedule probe. The builder appends the frozen config_for.
use genson_core::schedule24 as obs;
use genson_core::{infer_json_schema_from_strings, SchemaInferenceConfig};
use obs::{now, process_cpu};
use rayon::prelude::*;
use rayon::{ThreadPool, ThreadPoolBuilder};
use serde_json::json;
use std::collections::HashSet;
use std::hint::black_box;
use std::sync::atomic::Ordering::Relaxed;

fn dispatch(pool: &ThreadPool) -> [u64; 2] {
    let a = now();
    let (b, c) = pool.install(|| (now(), now()));
    [b - a, now() - c]
}

fn launch(pool: &ThreadPool, runs: usize, build_ns: u64) {
    let first = dispatch(pool);
    let mut back_to_back = Vec::new();
    let mut parked = Vec::new();
    for _ in 0..runs {
        back_to_back.push(dispatch(pool));
        // Controlled idle between two installs so worker wake-up is measured
        // separately from pool construction and the first dispatch.
        std::thread::sleep(std::time::Duration::from_millis(5));
        parked.push(dispatch(pool));
    }
    println!(
        "{}",
        json!({"build":build_ns, "first":first, "warm":back_to_back, "parked":parked})
    );
}

fn wave(n: usize, work_ns: u64) -> serde_json::Value {
    let mut load = vec![0; rayon::current_num_threads()];
    let mut arrivals = vec![u64::MAX; load.len()];
    let t = now();
    let mut tasks: Vec<_> = (0..n)
        .into_par_iter()
        .map(|i| {
            let a = now();
            while now() - a < black_box(work_ns) {
                std::hint::spin_loop();
            }
            black_box((rayon::current_thread_index().unwrap(), a - t, now() - t, i))
        })
        .collect();
    let elapsed = now() - t;
    // collect returns input order. Thieves can execute out of that order.
    tasks.sort_unstable_by_key(|&(_, a, _, _)| a);
    let mut last = 0;
    let mut ends = vec![0; load.len()];
    let mut gaps = 0;
    for (w, a, b, _) in tasks {
        load[w] += b - a;
        if ends[w] != 0 {
            gaps += a.checked_sub(ends[w]).expect("overlapping task clocks");
        }
        ends[w] = b;
        arrivals[w] = arrivals[w].min(a);
        last = last.max(b);
    }
    arrivals.retain(|&a| a != u64::MAX);
    arrivals.sort_unstable();
    json!([
        n,
        work_ns,
        elapsed,
        elapsed - last,
        load.iter().sum::<u64>(),
        load.iter().max().unwrap(),
        arrivals,
        gaps
    ])
}

fn primitives(pool: &ThreadPool, runs: usize) {
    let counts = [0, 1, 2, 3, 4, 6, 8, 12, 16, 32, 64, 100];
    let costs = [0, 500, 5_000, 25_000];
    let waves = pool.install(|| {
        let mut out = Vec::new();
        for r in 0..runs + 1 {
            for i in 0..counts.len() {
                for j in 0..costs.len() {
                    // Balanced cyclic order. Warm-up round excluded from output.
                    let n = counts[(i + r) % counts.len()];
                    let work_ns = costs[(i + j + r) % costs.len()];
                    let row = wave(n, work_ns);
                    if r != 0 {
                        out.push(row);
                    }
                }
            }
        }
        out
    });
    println!("{}", json!(waves));
}

fn infer(pool: &ThreadPool, runs: usize, args: &[String]) {
    let rows: Vec<_> = std::fs::read_to_string(&args[4])
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect();
    let mut cfg = config_for(&args[5]);
    cfg.max_builders = Some(args[6].parse().unwrap());
    obs::SERIAL_CHECK.store(args[7].parse().unwrap(), Relaxed);
    let clock = args[8].parse().unwrap();
    assert!(clock == 1 || clock == 2);
    pool.broadcast(|_| obs::reserve(2 * rows.len() + 128));
    let mut walls = Vec::new();
    let mut hash = None;
    for r in 0..runs {
        obs::CAPTURE.store(if r + 1 == runs { clock } else { 0 }, Relaxed);
        let cpu = process_cpu();
        let a = now();
        let (b, c, result) = pool.install(|| {
            let b = now();
            let out = infer_json_schema_from_strings(&rows, cfg.clone()).expect("infer");
            (b, now(), out)
        });
        let d = now();
        let cpu = process_cpu() - cpu;
        let h = format!(
            "{:016x}",
            xxhash_rust::xxh64::xxh64(result.schema.to_string().as_bytes(), 0)
        );
        if let Some(previous) = &hash {
            assert_eq!(previous, &h);
        }
        hash = Some(h);
        walls.push([a, b, c, d, cpu]);
    }
    obs::CAPTURE.store(0, Relaxed);
    let events = pool.broadcast(|_| obs::take());
    println!(
        "{}",
        json!({"hash":hash.unwrap(), "walls":walls, "events":events})
    );
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let p: usize = args[1].parse().unwrap();
    let runs: usize = args[3].parse().unwrap();
    assert!(matches!(p, 1 | 2 | 4) && runs > 0);
    let a = now();
    let pool = ThreadPoolBuilder::new().num_threads(p).build().unwrap();
    let build_ns = now() - a;
    match args[2].as_str() {
        "dispatch" => launch(&pool, runs, build_ns),
        "primitives" => primitives(&pool, runs),
        "infer" => infer(&pool, runs, &args),
        _ => panic!(
            "schedule24 P dispatch|primitives|infer N [NDJSON MODE BUILDERS SERIAL_CHECK CLOCK]"
        ),
    }
}
