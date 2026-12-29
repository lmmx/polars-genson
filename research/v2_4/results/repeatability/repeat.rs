//! AA1 compares the same operation on independently loaded copies of one file.
//! The builder appends load_rows, on_the_pool and config_for verbatim.
use genson_core::parquet::read_string_column_arrays;
use genson_core::{infer_json_schema_from_strings, SchemaInferenceConfig};
use serde_json::json;
use std::collections::HashSet;
use std::io::BufRead;
use std::sync::atomic::Ordering::Relaxed;

#[cfg(feature = "cfar-repeat")]
#[allow(dead_code)]
#[path = "aa_obs.rs"]
mod obs;
#[cfg(feature = "cfar-traced")]
use genson_core::schedule24 as obs;

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let p: usize = args[1].parse().unwrap();
    let copies: usize = args[3].parse().unwrap();
    let traced = cfg!(feature = "cfar-traced");
    assert!(matches!(p, 1 | 2 | 4) && matches!(copies, 1 | 2));
    assert!(!obs::SERIAL_CHECK.load(Relaxed));
    let inputs: Vec<_> = (0..copies)
        .map(|_| load_rows(&args[2], "item", usize::MAX))
        .collect();
    assert!(inputs.iter().all(|v| v == &inputs[0]));
    let sizes = (
        inputs[0].len(),
        inputs[0].iter().map(String::len).sum::<usize>(),
    );
    let cfg = config_for("default_ndjson");
    let mut pools = Vec::new();
    for order in &args[4..] {
        let record = rayon::ThreadPoolBuilder::new()
            .num_threads(p)
            .build_scoped(
                |thread| thread.run(),
                |pool| {
                    assert_eq!(pool.current_num_threads(), p);
                    let workers = pool.broadcast(|ctx| {
                        if traced {
                            obs::reserve((6 + 4 * p) * order.len());
                        }
                        (ctx.index(), format!("{:?}", std::thread::current().id()))
                    });
                    let mut calls = Vec::with_capacity(order.len());
                    if traced {
                        obs::CAPTURE.store(2, Relaxed);
                    }
                    for slot in order.bytes() {
                        let index = usize::from(slot - b'0');
                        let data = &inputs[index];
                        let cpu_start = obs::process_cpu();
                        let start = obs::now();
                        let result = pool.install(|| {
                            on_the_pool(|| {
                                infer_json_schema_from_strings(data, cfg.clone()).expect("repeat")
                            })
                        });
                        let end = obs::now();
                        let cpu = obs::process_cpu() - cpu_start;
                        let hash =
                            xxhash_rust::xxh64::xxh64(result.schema.to_string().as_bytes(), 0);
                        calls.push((index, start, end, cpu, format!("{hash:016x}")));
                    }
                    obs::CAPTURE.store(0, Relaxed);
                    let clocks = if traced {
                        pool.broadcast(|_| obs::take())
                    } else {
                        Vec::new()
                    };
                    (workers, calls, clocks)
                },
            )
            .unwrap();
        // build_scoped joins the retiring workers before the next pool.
        pools.push(record);
    }
    println!(
        "{}",
        json!({
            "pid":std::process::id(), "threads":p, "copies":copies,
            "sizes":sizes, "traced":traced, "pools":pools
        })
    );
}
