//! Compare fixed work with elapsed durations on the same indexed collect.
use rayon::prelude::*;
use serde_json::json;
use std::hint::black_box;
use std::time::Instant;

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

#[repr(C)]
struct Timespec {
    s: i64,
    ns: i64,
}

extern "C" {
    fn clock_gettime(clock: i32, out: *mut Timespec) -> i32;
}

fn cpu() -> u64 {
    let mut ts = Timespec { s: 0, ns: 0 };
    // SAFETY: Linux x86-64 CLOCK_THREAD_CPUTIME_ID with a writable timespec.
    assert_eq!(unsafe { clock_gettime(3, &mut ts) }, 0);
    (ts.s * 1_000_000_000 + ts.ns) as u64
}

#[inline(never)]
fn scan() -> u64 {
    let line = black_box("9102,16158,743,20839,55902,8309,781,60230,841,36017,810,997");
    line.split(',').map(|s| s.parse::<u64>().unwrap()).sum()
}

// (thread, first, end, cpu, count, sum)
type Task = (usize, u64, u64, u64, u64, u64);

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let p: usize = args[1].parse().unwrap();
    let rep: usize = args[2].parse().unwrap();
    assert!([1, 2, 4].contains(&p) && rep < 12);
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(p)
        .build()
        .unwrap();
    let epoch = Instant::now();
    let clock = || epoch.elapsed().as_nanos() as u64;
    let wave = |count: u64, quarter: bool, rate: u64| {
        // One warm install. The idle opportunity and caller dispatch are external.
        let ready = clock();
        while clock() - ready < 128_000 {
            std::hint::spin_loop();
        }
        let start = clock();
        let (host, enter, end, work) = pool.install(|| {
            let host = rayon::current_thread_index().unwrap();
            let enter = clock();
            let work: Vec<Task> = (0..4 * p)
                .into_par_iter()
                .map(|i| {
                    let n = if quarter && i + 1 == 4 * p {
                        count / 4
                    } else {
                        count
                    };
                    let worker = rayon::current_thread_index().unwrap();
                    let a = clock();
                    let ca = cpu();
                    let mut total = 0_u64;
                    let mut done = 0_u64;
                    if rate == 0 {
                        for _ in 0..n {
                            total += scan();
                        }
                        done = n;
                    } else {
                        let target = n * rate;
                        while clock() - a < target || done == 0 {
                            total += scan();
                            done += 1;
                        }
                    }
                    let cost = cpu() - ca;
                    let b = clock();
                    (worker, a - enter, b - enter, cost, done, total)
                })
                .collect();
            (host, enter, clock(), work)
        });
        let finish = clock();
        json!([
            count,
            quarter,
            rate,
            host,
            enter - start,
            end - enter,
            finish - end,
            work
        ])
    };
    // Estimate a matched duration on the same warmed pool using a fixed work pilot.
    let pilots: Vec<_> = (0..7).map(|_| wave(2048, false, 0)).collect();
    let mut elapsed: Vec<u64> = pilots
        .iter()
        .skip(2)
        .flat_map(|v| {
            v[7].as_array()
                .unwrap()
                .iter()
                .map(|t| t[2].as_u64().unwrap() - t[1].as_u64().unwrap())
        })
        .collect();
    elapsed.sort_unstable();
    let rate = (elapsed[elapsed.len() / 2] + 1024) / 2048;
    assert!(rate > 0);
    let mut jobs = Vec::new();
    for n in [32, 128, 512, 2048, 8192, 32768] {
        for last in [false, true] {
            jobs.push((n, last));
        }
    }
    let mut seed = rep / 2 + 1031;
    for j in (1..jobs.len()).rev() {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        jobs.swap(j, seed % (j + 1));
    }
    let mut rows = vec![];
    for (i, (n, last)) in jobs.into_iter().enumerate() {
        let order = if (rep + i) % 2 == 0 {
            [0, rate]
        } else {
            [rate, 0]
        };
        for r in order {
            rows.push(wave(n, last, r));
        }
    }
    println!(
        "{}",
        json!({"p":p,"rep":rep,"pilots":pilots,"rate":rate,"rows":rows})
    );
}
