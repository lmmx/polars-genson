//! M1 unified development control harness.
//! The builder appends load_rows, on_the_pool, and config_for verbatim from distill_driver.rs.

use genson_core::parquet::read_string_column_arrays;
use genson_core::{infer_json_schema_from_strings, SchemaInferenceConfig};
use rayon::prelude::*;
use serde::Deserialize;
use serde_json::json;
use std::collections::HashSet;
use std::hint::black_box;
use std::io::BufRead;
use std::sync::atomic::Ordering::Relaxed;

#[cfg(not(feature = "cfar-m1-traced"))]
#[allow(dead_code)]
#[path = "m1_obs.rs"]
mod obs;

#[cfg(feature = "cfar-m1-traced")]
use genson_core::m1_obs as obs;

#[derive(Deserialize)]
struct Spec {
    p: usize,
    file: String,
    copies: usize,
    canary_iters: u64,
    direct_1t: bool,
    pin_mode: String,
    /// Each pool is a list of calls: [kind, spin_us, prewake, capture, sync_drop, drop_mode]
    /// kind: 0 = genson inputs[0], 1 = genson inputs[copies-1], 2 = zero-alloc canary
    pools: Vec<Vec<[u64; 6]>>,
}

#[inline(never)]
fn scan_once() -> u64 {
    let line = black_box("9102,16158,743,20839,55902,8309,781,60230,841,36017,810,997");
    line.split(',').map(|s| s.parse::<u64>().unwrap()).sum()
}

#[inline(never)]
fn run_canary(p: usize, iters: u64) -> u64 {
    let outer = obs::begin();
    let total: u64 = (0..4 * p)
        .into_par_iter()
        .map(|i| {
            let t = obs::begin();
            let mut acc = 0u64;
            for _ in 0..iters {
                acc = acc.wrapping_add(scan_once());
            }
            obs::finish(t, "canary_task", i, iters as usize);
            acc
        })
        .sum();
    obs::finish(outer, "canary_rows", 0, 4 * p);
    black_box(total)
}

fn worker_pin(pin_mode: &str, allowed: &[usize], idx: usize) -> Option<usize> {
    let n = allowed.len();
    match pin_mode {
        "none" => None,
        "same" => Some(allowed[0]),
        "split" => Some(allowed[1 % n]),
        "distinct" => Some(allowed[(idx + 1) % n]),
        "collide" => Some(allowed[1 % n]),
        "share_main" => Some(allowed[idx % n]),
        other => panic!("unknown pin_mode: {other}"),
    }
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let spec: Spec = serde_json::from_str(&args[1]).expect("valid json spec");
    let p = spec.p;
    assert!(matches!(p, 1 | 2 | 3 | 4));
    assert!(spec.copies <= 2);
    assert!(!spec.direct_1t || p == 1);

    let traced = cfg!(feature = "cfar-m1-traced");
    let allowed = obs::allowed_cpus();
    if spec.pin_mode != "none" {
        obs::set_affinity(allowed[0]);
    }

    let inputs: Vec<Vec<String>> = (0..spec.copies)
        .map(|_| load_rows(&spec.file, "item", usize::MAX))
        .collect();
    if spec.copies == 2 {
        assert_eq!(inputs[0], inputs[1]);
    }
    let sizes = if spec.copies > 0 {
        (
            inputs[0].len(),
            inputs[0].iter().map(String::len).sum::<usize>(),
        )
    } else {
        (0, 0)
    };
    let cfg = config_for("default_ndjson");
    let mut pools_out = Vec::with_capacity(spec.pools.len());

    for cmds in &spec.pools {
        let any_capture = traced && cmds.iter().any(|c| c[3] > 0);
        let pin_mode = spec.pin_mode.clone();
        let allowed_for_pool = allowed.clone();
        let sched_before = obs::proc_schedstat();
        let steal_before = obs::proc_steal_ticks();
        let main_cpu_before = obs::current_cpu();

        let record = rayon::ThreadPoolBuilder::new()
            .num_threads(p)
            .build_scoped(
                move |thread| {
                    if let Some(cpu) = worker_pin(&pin_mode, &allowed_for_pool, thread.index()) {
                        obs::set_affinity(cpu);
                    }
                    thread.run();
                },
                |pool| {
                    assert_eq!(pool.current_num_threads(), p);
                    let w_before = pool.broadcast(|ctx| {
                        if any_capture {
                            // Pre-fault physical pages before warm-ups (blocker #7)
                            obs::prefault((8 + 4 * p) * cmds.len() + 64);
                        }
                        (
                            ctx.index(),
                            format!("{:?}", std::thread::current().id()),
                            obs::current_cpu(),
                            obs::thread_rusage(),
                        )
                    });

                    let mut calls = Vec::with_capacity(cmds.len());
                    if spec.direct_1t {
                        // Single outer pool.install: zero per-call main<->worker handoff
                        pool.install(|| {
                            for &[kind, spin_us, _prewake, cap, sync_d, drop_m] in cmds {
                                if spin_us > 0 {
                                    let t0 = obs::now();
                                    let target = spin_us * 1_000;
                                    while obs::now() - t0 < target {
                                        std::hint::spin_loop();
                                    }
                                }
                                if traced {
                                    obs::SYNC_DROP.store(sync_d != 0, Relaxed);
                                    obs::DROP_MODE.store(drop_m as u8, Relaxed);
                                    obs::CAPTURE.store(cap as u8, Relaxed);
                                }
                                let cpu_start = obs::process_cpu();
                                let start = obs::now();
                                if kind == 2 {
                                    let sum = run_canary(p, spec.canary_iters);
                                    let end = obs::now();
                                    let cpu = obs::process_cpu() - cpu_start;
                                    if traced {
                                        obs::CAPTURE.store(0, Relaxed);
                                    }
                                    calls.push((kind, start, end, cpu, format!("{sum:016x}")));
                                } else {
                                    let data = &inputs[if kind == 1 && spec.copies == 2 { 1 } else { 0 }];
                                    let res = on_the_pool(|| {
                                        infer_json_schema_from_strings(data, cfg.clone())
                                            .expect("m1 infer")
                                    });
                                    let end = obs::now();
                                    let cpu = obs::process_cpu() - cpu_start;
                                    if traced {
                                        obs::CAPTURE.store(0, Relaxed);
                                    }
                                    let h = xxhash_rust::xxh64::xxh64(
                                        res.schema.to_string().as_bytes(),
                                        0,
                                    );
                                    calls.push((kind, start, end, cpu, format!("{h:016x}")));
                                }
                            }
                        });
                    } else {
                        for &[kind, spin_us, prewake, cap, sync_d, drop_m] in cmds {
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
                            if traced {
                                obs::SYNC_DROP.store(sync_d != 0, Relaxed);
                                obs::DROP_MODE.store(drop_m as u8, Relaxed);
                                obs::CAPTURE.store(cap as u8, Relaxed);
                            }
                            let cpu_start = obs::process_cpu();
                            let start = obs::now();
                            if kind == 2 {
                                let sum = pool.install(|| run_canary(p, spec.canary_iters));
                                let end = obs::now();
                                let cpu = obs::process_cpu() - cpu_start;
                                if traced {
                                    obs::CAPTURE.store(0, Relaxed);
                                }
                                calls.push((kind, start, end, cpu, format!("{sum:016x}")));
                            } else {
                                let data = &inputs[if kind == 1 && spec.copies == 2 { 1 } else { 0 }];
                                let result = pool.install(|| {
                                    on_the_pool(|| {
                                        infer_json_schema_from_strings(data, cfg.clone())
                                            .expect("m1 infer")
                                    })
                                });
                                let end = obs::now();
                                let cpu = obs::process_cpu() - cpu_start;
                                if traced {
                                    obs::CAPTURE.store(0, Relaxed);
                                }
                                let h = xxhash_rust::xxh64::xxh64(
                                    result.schema.to_string().as_bytes(),
                                    0,
                                );
                                calls.push((kind, start, end, cpu, format!("{h:016x}")));
                            }
                        }
                    }

                    obs::CAPTURE.store(0, Relaxed);
                    let w_after = pool.broadcast(|ctx| {
                        let evs = if any_capture { obs::take() } else { Vec::new() };
                        (
                            ctx.index(),
                            obs::current_cpu(),
                            obs::thread_rusage(),
                            evs,
                        )
                    });
                    let mut workers_meta = Vec::with_capacity(p);
                    let mut clocks = Vec::new();
                    for (b, a) in w_before.into_iter().zip(w_after.into_iter()) {
                        assert_eq!(b.0, a.0);
                        let delta_ru = [
                            a.2[0] - b.3[0],
                            a.2[1] - b.3[1],
                            a.2[2] - b.3[2],
                            a.2[3] - b.3[3],
                            a.2[4] - b.3[4],
                        ];
                        workers_meta.push(json!({
                            "idx": b.0,
                            "tid": b.1,
                            "cpu_before": b.2,
                            "cpu_after": a.1,
                            "rusage_delta": delta_ru,
                        }));
                        if any_capture {
                            clocks.push(a.3);
                        }
                    }
                    (workers_meta, calls, clocks)
                },
            )
            .unwrap();

        let sched_after = obs::proc_schedstat();
        let steal_after = obs::proc_steal_ticks();
        let main_cpu_after = obs::current_cpu();
        let sched_delta = [
            sched_after[0].saturating_sub(sched_before[0]),
            sched_after[1].saturating_sub(sched_before[1]),
            sched_after[2].saturating_sub(sched_before[2]),
        ];
        pools_out.push(json!({
            "main_cpu": [main_cpu_before, main_cpu_after],
            "schedstat_delta": sched_delta,
            "steal_ticks_delta": steal_after.saturating_sub(steal_before),
            "workers": record.0,
            "calls": record.1,
            "clocks": record.2,
        }));
    }

    println!(
        "{}",
        json!({
            "pid": std::process::id(),
            "threads": p,
            "copies": spec.copies,
            "canary_iters": spec.canary_iters,
            "direct_1t": spec.direct_1t,
            "pin_mode": spec.pin_mode,
            "allowed_cpus": allowed,
            "sizes": sizes,
            "traced": traced,
            "pools": pools_out,
        })
    );
}
