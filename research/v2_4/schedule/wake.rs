//! A second, independent Rayon primitive. No input corpus or inference.
use rayon::prelude::*;
use serde_json::json;
use std::hint::black_box;
use std::time::Instant;

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

#[repr(C)]
struct Timespec {
    sec: i64,
    nsec: i64,
}
extern "C" {
    fn clock_gettime(clock: i32, ts: *mut Timespec) -> i32;
}

fn coordinator_cpu() -> u64 {
    let mut ts = Timespec { sec: 0, nsec: 0 };
    // SAFETY: CLOCK_THREAD_CPUTIME_ID and 64-bit timespec on Linux x86-64.
    assert_eq!(unsafe { clock_gettime(3, &mut ts) }, 0);
    (ts.sec * 1_000_000_000 + ts.nsec) as u64
}

#[derive(Clone, Copy)]
struct Shape {
    n: usize,
    mean: u64,
    orientation: usize,
    pause: u64,
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let p: usize = args[1].parse().unwrap();
    let seed: usize = args[2].parse().unwrap();
    let (counts, means): (&[usize], &[u64]) = match args[3].as_str() {
        "probe" => (
            &[1, 2, 3, 4, 5, 6, 8, 12, 16, 32, 64, 100],
            &[0, 1_000, 4_000, 16_000, 64_000],
        ),
        "check" => (&[7, 13, 20], &[2_000, 32_000]),
        _ => panic!("wake24 P SEED probe|check"),
    };
    let mut jobs = Vec::new();
    for &n in counts {
        for &mean in means {
            for orientation in 0..if n == 1 || mean == 0 { 1 } else { 3 } {
                for pause in [0, 64_000] {
                    jobs.push(Shape {
                        n,
                        mean,
                        orientation,
                        pause,
                    });
                }
            }
        }
    }
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(p)
        .build()
        .unwrap();
    let rows = pool.install(|| {
        let epoch = Instant::now();
        let clock = || epoch.elapsed().as_nanos() as u64;
        let mut rows = Vec::with_capacity(8 * jobs.len());
        let mut last = clock();
        let mut rng = seed + 1;
        for round in 0..8 {
            for i in (1..jobs.len()).rev() {
                rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1);
                jobs.swap(i, rng % (i + 1));
            }
            for &shape in &jobs {
                let Shape {
                    n,
                    mean,
                    orientation,
                    pause,
                } = shape;
                let width = if orientation == 0 { 0 } else { n.div_ceil(4) };
                let work = |i: usize| {
                    let j = if orientation == 2 { n - i - 1 } else { i };
                    let w = if orientation != 0 && j % 4 == 0 { 5 } else { 1 };
                    w * mean * n as u64 / (n + 4 * width) as u64
                };
                while clock() - last < pause {
                    std::hint::spin_loop();
                }
                let cpu = coordinator_cpu();
                let t = clock();
                let tasks: Vec<_> = (0..n)
                    .into_par_iter()
                    .map(|i| {
                        let body = black_box(work(i));
                        let tid = rayon::current_thread_index().unwrap();
                        let a = clock();
                        while clock() - a < body {
                            std::hint::spin_loop();
                        }
                        (tid, a - t, clock() - t)
                    })
                    .collect();
                let end = clock();
                let cpu = coordinator_cpu() - cpu;
                if round != 0 {
                    rows.push((shape, t - last, end - t, cpu, tasks));
                }
                last = end;
            }
        }
        rows
    });
    let mut out = Vec::new();
    for (s, before, span, cpu, mut tasks) in rows {
        tasks.sort_unstable_by_key(|&(_, a, _)| a);
        let mut arrivals = vec![];
        let mut ends = vec![0; p];
        let mut gap = 0_u64;
        let mut work = 0_u64;
        for (w, a, b) in tasks {
            if ends[w] == 0 {
                arrivals.push(a);
            } else {
                gap += a.checked_sub(ends[w]).expect("overlap");
            }
            ends[w] = b;
            work += b - a;
        }
        let tail = span - ends.iter().max().unwrap();
        out.push(json!([
            s.n,
            s.mean,
            s.orientation,
            s.pause,
            before,
            span,
            cpu,
            arrivals,
            gap,
            work,
            tail
        ]));
    }
    println!("{}", json!(out));
}
