//! CLI for `research/distillate`: standalone VM hardware probe and streaming Lackey -> dstl 1 converter.

mod branch_trace;
mod lackey;
mod log;
mod probe;
mod probe_v2_2;

use mimalloc::MiMalloc;
use std::path::Path;

#[global_allocator]
static GLOBAL: MiMalloc = MiMalloc;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("probe") => {
            let out_tsv = args.get(2).map_or("results/probe-vm.tsv", String::as_str);
            let out_json = args.get(3).map_or("results/probe-vm.json", String::as_str);
            probe::run_probe_all(Path::new(out_tsv), Path::new(out_json));
        }
        Some("smt-alloc-probe") => {
            let out_json = args.get(2).map_or("results/probe-smt-alloc.json", String::as_str);
            probe::run_smt_alloc_probe(Path::new(out_json));
        }
        Some("core-branch-probe") => {
            let mut out: Option<String> = None;
            let mut only: Option<String> = None;
            let mut iters: Option<u64> = None;
            let mut i = 2;
            while i < args.len() {
                match args[i].as_str() {
                    "--out" => { out = Some(args[i + 1].clone()); i += 1; }
                    "--only" => { only = Some(args[i + 1].clone()); i += 1; }
                    "--iters" => { iters = Some(args[i + 1].parse().unwrap()); i += 1; }
                    other if out.is_none() && !other.starts_with("--") => { out = Some(other.to_string()); }
                    other => panic!("unknown core-branch-probe arg: {other}"),
                }
                i += 1;
            }
            probe_v2_2::run_core_branch_probe(out.as_deref().map(Path::new), only.as_deref(), iters);
        }
        Some("mem-alloc-probe") => {
            let out_json = args.get(2).map_or("research/v2_2/probes/mem_alloc_probe.json", String::as_str);
            probe_v2_2::run_mem_alloc_probe(Path::new(out_json));
        }
        Some("purge-sweep-probe") => {
            let out_json = args.get(2).map_or("research/v2_2/probes/purge_sweep.json", String::as_str);
            probe_v2_2::run_purge_sweep_probe(Path::new(out_json));
        }
        Some("fe-block-probe") => {
            let out_json = args.get(2).map_or("research/v2_2/probes/fe_block_probe.json", String::as_str);
            probe_v2_2::run_fe_block_probe(Path::new(out_json));
        }
        Some("purge-probe") => {
            // Standalone mimalloc alloc+touch+drop timing (run with MIMALLOC_PURGE_DELAY=0 vs -1)
            let mb: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(64);
            let threads: usize = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(4);
            let iters: usize = args.get(4).and_then(|s| s.parse().ok()).unwrap_or(6);
            let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap();
            let mut runs = Vec::new();
            for _ in 0..iters {
                let s0 = rusage_sys_and_flt();
                let t0 = std::time::Instant::now();
                pool.install(|| {
                    use rayon::prelude::*;
                    let per = (mb * 1024 * 1024) / (threads * 256);
                    (0..(threads * 256)).into_par_iter().for_each(|_| {
                        let mut v = vec![0u8; per];
                        let mut i = 0;
                        while i < v.len() {
                            v[i] = 1;
                            i += 4096;
                        }
                        std::hint::black_box(&v);
                        drop(v);
                    });
                });
                let wall = t0.elapsed().as_secs_f64();
                let s1 = rusage_sys_and_flt();
                runs.push(format!(
                    "{{\"wall\":{wall:.6},\"sys\":{:.6},\"minflt\":{}}}",
                    s1.0 - s0.0,
                    s1.1 - s0.1
                ));
            }
            println!("{{\"mb\":{mb},\"threads\":{threads},\"runs\":[{}]}}", runs.join(","));
        }
        Some("lackey-stdin") => {
            let mut marks = String::new();
            let mut out = String::new();
            let mut meta = String::from("genson-core 1.4.1 (7b97888) Lackey trace");
            let mut include_outer = false;
            let mut binary: Option<String> = None;
            let mut i = 2;
            while i < args.len() {
                match args[i].as_str() {
                    "--marks" => { marks = args[i + 1].clone(); i += 1; }
                    "--out" => { out = args[i + 1].clone(); i += 1; }
                    "--meta" => { meta = args[i + 1].clone(); i += 1; }
                    "--binary" => { binary = Some(args[i + 1].clone()); i += 1; }
                    "--include-outer" => include_outer = true,
                    other => panic!("unknown lackey-stdin arg: {other}"),
                }
                i += 1;
            }
            assert!(!marks.is_empty() && !out.is_empty(), "usage: distillate lackey-stdin --marks SPEC --out FILE [--meta TEXT] [--binary PATH]");
            lackey::convert_from_stdin(&marks, &meta, Path::new(&out), include_outer, binary.as_deref().map(Path::new));
        }
        Some("branch-sim") => {
            let mut binary = String::new();
            let mut sym: Option<String> = None;
            let mut i = 2;
            while i < args.len() {
                match args[i].as_str() {
                    "--binary" => { binary = args[i + 1].clone(); i += 1; }
                    "--sym" => { sym = Some(args[i + 1].clone()); i += 1; }
                    other => panic!("unknown branch-sim arg: {other}"),
                }
                i += 1;
            }
            assert!(!binary.is_empty(), "usage: distillate branch-sim --binary PATH [--sym FUNC]");
            branch_trace::run_branch_sim_stdin(Path::new(&binary), sym.as_deref());
        }
        _ => {
            eprintln!("usage: distillate probe | smt-alloc-probe | core-branch-probe | mem-alloc-probe | purge-sweep-probe | purge-probe | lackey-stdin | branch-sim");
            std::process::exit(2);
        }
    }
}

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
fn rusage_sys_and_flt() -> (f64, i64) {
    let mut r: Rusage = unsafe { std::mem::zeroed() };
    unsafe { getrusage(0, &mut r) };
    (r.ru_stime[0] as f64 + r.ru_stime[1] as f64 / 1e6, r.ru_minflt)
}
