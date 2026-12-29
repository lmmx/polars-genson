//! M2 paired A/B harness (unpatched 7b97888 core or single-lever sync drop).
//! Supports loading 1 or 2 distinct Parquet files (A and B) plus optional fixed-work canary.
//! The builder appends load_rows, on_the_pool, and config_for verbatim from distill_driver.rs.

use genson_core::parquet::read_string_column_arrays;
use genson_core::{infer_json_schema_from_strings, SchemaInferenceConfig};
use rayon::prelude::*;
use serde::Deserialize;
use serde_json::json;
use std::collections::HashSet;
use std::hint::black_box;
use std::io::BufRead;

#[allow(dead_code)]
#[path = "m1_obs.rs"]
mod obs;

#[derive(Deserialize)]
struct Spec {
    p: usize,
    files: Vec<String>, // 0 (solo canary), 1 (single file), or 2 ([file_a, file_b])
    canary_iters: u64,
    /// Each pool is a list of calls: [kind, spin_us, prewake]
    /// kind: 0 = files[0], 1 = files[1] (or files[0] if len==1), 2 = zero-alloc canary
    pools: Vec<Vec<[u64; 3]>>,
}

#[inline(never)]
fn scan_once() -> u64 {
    let line = black_box("9102,16158,743,20839,55902,8309,781,60230,841,36017,810,997");
    line.split(',').map(|s| s.parse::<u64>().unwrap()).sum()
}

#[inline(never)]
fn run_canary(p: usize, iters: u64) -> u64 {
    let total: u64 = (0..4 * p)
        .into_par_iter()
        .map(|_| {
            let mut acc = 0u64;
            for _ in 0..iters {
                acc = acc.wrapping_add(scan_once());
            }
            acc
        })
        .sum();
    black_box(total)
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let spec: Spec = serde_json::from_str(&args[1]).expect("valid json spec");
    let p = spec.p;
    assert!(matches!(p, 1 | 2 | 3 | 4));
    assert!(spec.files.len() <= 2);

    let inputs: Vec<Vec<String>> = spec
        .files
        .iter()
        .map(|f| load_rows(f, "item", usize::MAX))
        .collect();
    let sizes: Vec<(usize, usize)> = inputs
        .iter()
        .map(|v| (v.len(), v.iter().map(String::len).sum::<usize>()))
        .collect();
    let cfg = config_for("default_ndjson");
    let mut pools_out = Vec::with_capacity(spec.pools.len());

    for cmds in &spec.pools {
        let sched_before = obs::proc_schedstat();
        let steal_before = obs::proc_steal_ticks();
        let record = rayon::ThreadPoolBuilder::new()
            .num_threads(p)
            .build_scoped(
                |thread| thread.run(),
                |pool| {
                    assert_eq!(pool.current_num_threads(), p);
                    let w_before = pool.broadcast(|ctx| {
                        (
                            ctx.index(),
                            format!("{:?}", std::thread::current().id()),
                            obs::thread_rusage(),
                        )
                    });
                    let mut calls = Vec::with_capacity(cmds.len());
                    for &[kind, spin_us, prewake] in cmds {
                        if spin_us > 0 {
                            let t0 = obs::now();
                            let target = spin_us * 1_000;
                            while obs::now() - t0 < target {
                                std::hint::spin_loop();
                            }
                        }
                        if prewake != 0 {
                            pool.broadcast(|_| {
                                black_box(0usize);
                            });
                        }
                        let cpu_start = obs::process_cpu();
                        let start = obs::now();
                        if kind == 2 {
                            let sum = pool.install(|| run_canary(p, spec.canary_iters));
                            let end = obs::now();
                            let cpu = obs::process_cpu() - cpu_start;
                            calls.push((kind, start, end, cpu, format!("{sum:016x}")));
                        } else {
                            let idx = if kind == 1 && inputs.len() == 2 { 1 } else { 0 };
                            let data = &inputs[idx];
                            let result = pool.install(|| {
                                on_the_pool(|| {
                                    infer_json_schema_from_strings(data, cfg.clone())
                                        .expect("m2 infer")
                                })
                            });
                            let end = obs::now();
                            let cpu = obs::process_cpu() - cpu_start;
                            let h = xxhash_rust::xxh64::xxh64(
                                result.schema.to_string().as_bytes(),
                                0,
                            );
                            calls.push((kind, start, end, cpu, format!("{h:016x}")));
                        }
                    }
                    let w_after = pool.broadcast(|ctx| (ctx.index(), obs::thread_rusage()));
                    let mut workers_meta = Vec::with_capacity(p);
                    for (b, a) in w_before.into_iter().zip(w_after.into_iter()) {
                        assert_eq!(b.0, a.0);
                        let delta_ru = [
                            a.1[0] - b.2[0],
                            a.1[1] - b.2[1],
                            a.1[2] - b.2[2],
                            a.1[3] - b.2[3],
                            a.1[4] - b.2[4],
                        ];
                        workers_meta.push(json!({"idx": b.0, "tid": b.1, "rusage_delta": delta_ru}));
                    }
                    (workers_meta, calls)
                },
            )
            .unwrap();
        let sched_after = obs::proc_schedstat();
        let steal_after = obs::proc_steal_ticks();
        pools_out.push(json!({
            "schedstat_delta": [
                sched_after[0].saturating_sub(sched_before[0]),
                sched_after[1].saturating_sub(sched_before[1]),
                sched_after[2].saturating_sub(sched_before[2]),
            ],
            "steal_ticks_delta": steal_after.saturating_sub(steal_before),
            "workers": record.0,
            "calls": record.1,
        }));
    }

    println!(
        "{}",
        json!({
            "pid": std::process::id(),
            "threads": p,
            "sizes": sizes,
            "canary_iters": spec.canary_iters,
            "pools": pools_out,
        })
    );
}
