//! Standalone VM hardware probe (ZERO genson-core dependency).
//!
//! Measures this VM's actual physical parameters independently of any workload:
//!   1. Effective clock frequency (GHz) via dependent serial integer adds
//!   2. Random pointer-chase latency curve (4 KiB -> 64 MiB) at 1, 2, 4 busy cores
//!   3. Rayon barrier & chunk dispatch latency (B = 1..64) + streaming BW contention
//!   4. Fresh-page minor fault cost (ns/minflt) and mimalloc purge cost (ns/MB)

use rayon::prelude::*;
use std::hint::black_box;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;

#[repr(C)]
struct Rusage {
    ru_utime: [i64; 2],
    ru_stime: [i64; 2],
    ru_maxrss: i64,
    ru_ixrss: i64,
    ru_idrss: i64,
    ru_isrss: i64,
    ru_minflt: i64,
    ru_majflt: i64,
    _rest: [i64; 8],
}

extern "C" {
    fn getrusage(who: i32, usage: *mut Rusage) -> i32;
}

fn rusage() -> (f64, f64, i64) {
    let mut r: Rusage = unsafe { std::mem::zeroed() };
    unsafe { getrusage(0, &mut r) };
    let t = |tv: [i64; 2]| tv[0] as f64 + tv[1] as f64 / 1e6;
    (t(r.ru_utime), t(r.ru_stime), r.ru_minflt)
}

fn median(mut xs: Vec<f64>) -> f64 {
    xs.sort_by(|a, b| a.total_cmp(b));
    let n = xs.len();
    if n == 0 {
        0.0
    } else if n % 2 == 1 {
        xs[n / 2]
    } else {
        0.5 * (xs[n / 2 - 1] + xs[n / 2])
    }
}

/// Measure effective clock frequency via serial dependent integer adds (1 cycle/add).
pub fn probe_ghz() -> f64 {
    #[cfg(target_arch = "x86_64")]
    {
        let iters: u64 = 10_000_000;
        let ops_per_iter: u64 = 16;
        let mut samples = Vec::new();
        for _ in 0..7 {
            let mut x: u64 = 1;
            let mut n: u64 = iters;
            let t0 = Instant::now();
            unsafe {
                std::arch::asm!(
                    "2:",
                    "add {x}, 1",
                    "add {x}, 1",
                    "add {x}, 1",
                    "add {x}, 1",
                    "add {x}, 1",
                    "add {x}, 1",
                    "add {x}, 1",
                    "add {x}, 1",
                    "add {x}, 1",
                    "add {x}, 1",
                    "add {x}, 1",
                    "add {x}, 1",
                    "add {x}, 1",
                    "add {x}, 1",
                    "add {x}, 1",
                    "add {x}, 1",
                    "dec {n}",
                    "jnz 2b",
                    x = inout(reg) x,
                    n = inout(reg) n,
                    options(nomem, nostack),
                );
            }
            let dt = t0.elapsed().as_secs_f64();
            let _ = n;
            black_box(x);
            samples.push(((iters * ops_per_iter) as f64) / dt / 1e9);
        }
        return median(samples);
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let iters: u64 = 100_000_000;
        let mut samples = Vec::new();
        for _ in 0..5 {
            let mut x: u64 = 1;
            let t0 = Instant::now();
            for _ in 0..iters {
                x = black_box(x.wrapping_add(1));
            }
            let dt = t0.elapsed().as_secs_f64();
            black_box(x);
            samples.push((iters as f64) / dt / 1e9);
        }
        median(samples)
    }
}

/// Build a single cyclic random permutation of 64-byte cache-line indices (Sattolo's algorithm).
fn make_chase_ring(bytes: usize, seed: u64) -> Vec<usize> {
    let lines = (bytes / 64).max(2);
    let mut perm: Vec<usize> = (0..lines).collect();
    let mut s = seed;
    let mut next_u64 = || {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        s
    };
    for i in (1..lines).rev() {
        let j = (next_u64() as usize) % i;
        perm.swap(i, j);
    }
    // 8 usize slots per 64-byte line (64B stride)
    let mut buf = vec![0usize; lines * 8];
    for i in 0..lines {
        buf[i * 8] = perm[i] * 8;
    }
    buf
}

fn chase_ns_per_hop(buf: &[usize], steps: usize) -> f64 {
    let mut idx = 0usize;
    // Warm up
    for _ in 0..steps.min(buf.len() / 8) {
        idx = unsafe { *buf.get_unchecked(idx) };
    }
    let t0 = Instant::now();
    for _ in 0..steps {
        idx = unsafe { *buf.get_unchecked(idx) };
    }
    let dt = t0.elapsed().as_nanos() as f64;
    black_box(idx);
    dt / steps as f64
}

pub fn run_probe_all(out_tsv: &std::path::Path, out_json: &std::path::Path) {
    let ghz = probe_ghz();
    eprintln!("[probe] effective clock: {ghz:.3} GHz");

    let mut tsv = String::from("section\tkey\tcores\tval_a\tval_b\tval_c\n");
    let _ = std::fmt::Write::write_fmt(&mut tsv, format_args!("clock\teff_ghz\t1\t{ghz:.4}\t0\t0\n"));

    // 1. Pointer-chase latency curve across working-set sizes at 1, 2, 4 busy cores
    let sizes_kb: &[usize] = &[4, 16, 32, 64, 128, 256, 512, 1024, 4096, 16384, 32768, 65536];
    let mut chase_json = Vec::new();
    for &kb in sizes_kb {
        let bytes = kb * 1024;
        let steps = if kb <= 512 { 1_000_000 } else { 400_000 };
        let main_ring = make_chase_ring(bytes, 0xCAFE_BABE ^ kb as u64);
        for &cores in &[1usize, 2, 4] {
            let stop = Arc::new(AtomicBool::new(false));
            let bg_rings: Vec<Vec<usize>> = (1..cores)
                .map(|c| make_chase_ring(bytes, 0xDEAD_BEEF ^ (c as u64) ^ (kb as u64 * 17)))
                .collect();
            let handles: Vec<_> = bg_rings
                .into_iter()
                .map(|r| {
                    let st = stop.clone();
                    std::thread::spawn(move || {
                        let mut idx = 0usize;
                        while !st.load(Ordering::Relaxed) {
                            for _ in 0..4096 {
                                idx = unsafe { *r.get_unchecked(idx) };
                            }
                        }
                        black_box(idx)
                    })
                })
                .collect();
            let mut vals = Vec::new();
            for _ in 0..3 {
                vals.push(chase_ns_per_hop(&main_ring, steps));
            }
            stop.store(true, Ordering::Relaxed);
            for h in handles {
                let _ = h.join();
            }
            let ns = median(vals);
            let _ = std::fmt::Write::write_fmt(&mut tsv, format_args!("chase\t{kb}KiB\t{cores}\t{ns:.3}\t{:.2}\t0\n", ns * ghz));
            chase_json.push(format!("{{\"kb\":{kb},\"cores\":{cores},\"ns\":{ns:.3},\"cycles\":{:.2}}}", ns * ghz));
        }
    }
    eprintln!("[probe] chase curve complete");

    // 2. Rayon barrier & chunk dispatch latency + BW contention
    let mut rayon_json = Vec::new();
    for &th in &[1usize, 2, 4] {
        let pool = rayon::ThreadPoolBuilder::new().num_threads(th).build().unwrap();
        // Warm pool
        pool.install(|| (0..th).into_par_iter().for_each(|i| { black_box(i); }));
        for &chunks in &[1usize, 2, 4, 8, 16, 32, 64] {
            for &stream_mb in &[0usize, 16] {
                let buf: Vec<u8> = vec![3u8; stream_mb * 1024 * 1024];
                let per = if chunks > 0 { buf.len() / chunks } else { 0 };
                let mut vals = Vec::new();
                for _ in 0..9 {
                    let t0 = Instant::now();
                    let acc: u64 = pool.install(|| {
                        (0..chunks)
                            .into_par_iter()
                            .map(|c| {
                                let mut x = c as u64 + 1;
                                if per > 0 {
                                    let s = c * per;
                                    let e = (s + per).min(buf.len());
                                    let mut i = s;
                                    while i < e {
                                        x ^= buf[i] as u64;
                                        i += 64;
                                    }
                                }
                                black_box(x)
                            })
                            .sum()
                    });
                    black_box(acc);
                    vals.push(t0.elapsed().as_nanos() as f64);
                }
                let ns = median(vals);
                let _ = std::fmt::Write::write_fmt(&mut tsv, format_args!("rayon\tB={chunks}_S={stream_mb}MB\t{th}\t{ns:.1}\t0\t0\n"));
                rayon_json.push(format!("{{\"threads\":{th},\"chunks\":{chunks},\"stream_mb\":{stream_mb},\"wall_ns\":{ns:.1}}}"));
            }
        }
    }
    eprintln!("[probe] rayon sweep complete");

    // 3. Fresh-page minor fault & alloc+drop cost (1T and 4T)
    let mut alloc_json = Vec::new();
    for &mb in &[16usize, 64] {
        let bytes = mb * 1024 * 1024;
        // Cold first touch inside fresh Vec<u8>
        let (_, sys0, f0) = rusage();
        let t0 = Instant::now();
        let mut v = Vec::<u8>::with_capacity(bytes);
        unsafe { v.set_len(bytes); }
        let mut i = 0usize;
        while i < bytes {
            v[i] = 1;
            i += 4096;
        }
        black_box(&v);
        let cold_wall_ns = t0.elapsed().as_nanos() as f64;
        let (_, sys1, f1) = rusage();
        let flt = (f1 - f0).max(1) as f64;
        let sys_ns = (sys1 - sys0) * 1e9;
        let drop_t0 = Instant::now();
        drop(v);
        let drop_wall_ns = drop_t0.elapsed().as_nanos() as f64;
        let _ = std::fmt::Write::write_fmt(&mut tsv, format_args!("alloc_fault\t{mb}MB\t1\t{:.1}\t{:.1}\t{flt:.0}\n", sys_ns / flt, drop_wall_ns / mb as f64));
        alloc_json.push(format!("{{\"mb\":{mb},\"minflt\":{flt:.0},\"cold_wall_ns\":{cold_wall_ns:.1},\"sys_ns_per_flt\":{:.1},\"drop_ns_per_mb\":{:.1}}}", sys_ns / flt, drop_wall_ns / mb as f64));
    }
    eprintln!("[probe] alloc/fault probe complete");

    std::fs::create_dir_all(out_tsv.parent().unwrap()).unwrap();
    std::fs::write(out_tsv, tsv).unwrap();
    let j = format!(
        "{{\n  \"eff_ghz\": {ghz:.4},\n  \"chase\": [{}],\n  \"rayon\": [{}],\n  \"alloc_fault\": [{}]\n}}\n",
        chase_json.join(","),
        rayon_json.join(","),
        alloc_json.join(","),
    );
    std::fs::write(out_json, j).unwrap();
    eprintln!("[probe] wrote {} and {}", out_tsv.display(), out_json.display());
}

/// Standalone SMT compute scaling + MiMalloc small-allocation cost probe (ZERO genson-core dependency).
pub fn run_smt_alloc_probe(out_json: &std::path::Path) {
    // 1. SMT compute scaling probe: pure register/L1 compute (4 independent xorshift/mul chains)
    let iters_per_thread: u64 = 50_000_000;
    let mut smt_walls_ns = [0.0f64; 3];
    for (idx, &th) in [1usize, 2, 4].iter().enumerate() {
        let pool = rayon::ThreadPoolBuilder::new().num_threads(th).build().unwrap();
        // Warm pool
        pool.install(|| (0..th).into_par_iter().for_each(|i| { black_box(i); }));
        let mut samples = Vec::new();
        for _ in 0..5 {
            let t0 = Instant::now();
            let sum: u64 = pool.install(|| {
                (0..th)
                    .into_par_iter()
                    .map(|tid| {
                        let mut a: u64 = 0x9e37_79b9_7f4a_7c15 ^ (tid as u64 + 1);
                        let mut b: u64 = 0xbf58_476d_1ce4_e5b9 ^ (tid as u64 + 3);
                        let mut c: u64 = 0x94d0_49bb_1331_11eb ^ (tid as u64 + 7);
                        let mut d: u64 = 0xd6e8_feb8_6659_fd93 ^ (tid as u64 + 11);
                        for _ in 0..iters_per_thread {
                            a = a.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                            b ^= b << 13; b ^= b >> 7; b ^= b << 17;
                            c = c.wrapping_mul(2862933555777941757).wrapping_add(3037000493);
                            d ^= d << 11; d ^= d >> 9; d ^= d << 19;
                        }
                        black_box(a ^ b ^ c ^ d)
                    })
                    .sum()
            });
            black_box(sum);
            samples.push(t0.elapsed().as_nanos() as f64);
        }
        smt_walls_ns[idx] = median(samples);
    }
    let smt_eff_2t = smt_walls_ns[0] / smt_walls_ns[1].max(1.0);
    let smt_eff_4t = smt_walls_ns[0] / smt_walls_ns[2].max(1.0);
    eprintln!(
        "[smt-alloc] compute: 1T={:.2}ms 2T={:.2}ms (eff={smt_eff_2t:.3}) 4T={:.2}ms (eff={smt_eff_4t:.3})",
        smt_walls_ns[0] / 1e6,
        smt_walls_ns[1] / 1e6,
        smt_walls_ns[2] / 1e6,
    );

    // 2. Standalone MiMalloc small-alloc churn probe (64B and 256B, 500k alloc+touch+drop per thread)
    let allocs_per_thread: usize = 500_000;
    let measure_alloc = |th: usize, sz: usize| -> f64 {
        let pool = rayon::ThreadPoolBuilder::new().num_threads(th).build().unwrap();
        pool.install(|| (0..th).into_par_iter().for_each(|i| { black_box(i); }));
        let mut samples = Vec::new();
        // Warm allocator pages
        for run in 0..6 {
            let t0 = Instant::now();
            pool.install(|| {
                (0..th).into_par_iter().for_each(|tid| {
                    let mut live: Vec<Vec<u8>> = Vec::with_capacity(64);
                    let mut acc = 0u64;
                    for i in 0..allocs_per_thread {
                        let mut v = Vec::<u8>::with_capacity(sz);
                        unsafe { v.set_len(sz); }
                        v[0] = (i ^ tid) as u8;
                        v[sz - 1] = i as u8;
                        live.push(v);
                        if live.len() == 64 {
                            for b in live.drain(..) {
                                acc = acc.wrapping_add(b[0] as u64);
                            }
                        }
                    }
                    for b in live.drain(..) {
                        acc = acc.wrapping_add(b[0] as u64);
                    }
                    black_box(acc);
                });
            });
            let dt = t0.elapsed().as_nanos() as f64;
            if run > 0 {
                // Wall ns per allocation *per thread* (measures amortized parallel contention cost)
                samples.push(dt / allocs_per_thread as f64);
            }
        }
        median(samples)
    };

    let ns_1t_64 = measure_alloc(1, 64);
    let ns_4t_64 = measure_alloc(4, 64);
    let ns_1t_256 = measure_alloc(1, 256);
    let ns_4t_256 = measure_alloc(4, 256);
    eprintln!(
        "[smt-alloc] mimalloc: 64B 1T={ns_1t_64:.1}ns 4T={ns_4t_64:.1}ns | 256B 1T={ns_1t_256:.1}ns 4T={ns_4t_256:.1}ns"
    );

    if let Some(p) = out_json.parent() {
        std::fs::create_dir_all(p).unwrap();
    }
    let j = format!(
        "{{\n  \"iters_per_thread\": {iters_per_thread},\n  \"allocs_per_thread\": {allocs_per_thread},\n  \"smt\": {{\n    \"wall_1t_ns\": {:.1},\n    \"wall_2t_ns\": {:.1},\n    \"wall_4t_ns\": {:.1},\n    \"smt_eff_2t\": {smt_eff_2t:.4},\n    \"smt_eff_4t\": {smt_eff_4t:.4}\n  }},\n  \"alloc\": {{\n    \"ns_per_alloc_1t_64b\": {ns_1t_64:.2},\n    \"ns_per_alloc_4t_64b\": {ns_4t_64:.2},\n    \"ns_per_alloc_1t_256b\": {ns_1t_256:.2},\n    \"ns_per_alloc_4t_256b\": {ns_4t_256:.2},\n    \"ns_per_alloc_1t_mean\": {:.2},\n    \"ns_per_alloc_4t_mean\": {:.2}\n  }}\n}}\n",
        smt_walls_ns[0],
        smt_walls_ns[1],
        smt_walls_ns[2],
        0.5 * (ns_1t_64 + ns_1t_256),
        0.5 * (ns_4t_64 + ns_4t_256),
    );
    std::fs::write(out_json, j).unwrap();
    eprintln!("[smt-alloc] wrote {}", out_json.display());
}
