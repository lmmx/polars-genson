//! v2.2 Standalone Controlled Hardware Probes (ZERO genson-core dependency).
//!
//! Peer 1 (Core & Branch probes):
//!   - Effective clock (`eff_ghz`), ALU-4wide, serial dependency chain, L1 load+ALU
//!   - Identical-binary conditional branch loop (`probe_cond_loop`) driven by:
//!     always_taken, prng50, prng12, periodic8, periodic16, periodic32, short_loop_var, correlated12
//!   - Identical-binary indirect 8-way jump-table loop (`probe_ind_loop`) driven by:
//!     ind_const, ind_prng8, ind_fsm8, ind_fsm16
//!   - Supports `--only KERNEL --iters N` for exact matched Callgrind `--branch-sim=yes` runs!
//!
//! Peer 3 (Cache, TLB/EPT, MLP, Minor-Fault & MiMalloc Purge probes):
//!   - 2 MiB THP (`MADV_HUGEPAGE`) vs 4 KiB (`MADV_NOHUGEPAGE`) random pointer chase at 1T/2T/4T
//!   - Multi-chain MLP & bandwidth probe (k = 1, 2, 4, 8, 10) at L2 (128 KiB), L3 (8 MiB THP), DRAM (96 MiB THP)
//!   - Separated 4 KiB vs 2 MiB THP minor-fault cost at 1T/2T/4T
//!   - MiMalloc churn x alloc-size (64B, 1KB, 64KB, 1MB) x threads (1T/2T/4T) under current purge policy
//!
//! Peer 2 & 4 (Rayon Startup/Barrier/Dispatch Floor probe):
//!   - Fine-grained Rayon dispatch + barrier latency across threads (1,2,4) x chunks (1,4,8,16,32) x work_us

use crate::probe::probe_ghz;
use rayon::prelude::*;
use std::hint::black_box;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;

// Linux x86_64 mmap/madvise constants
const PROT_READ: i32 = 1;
const PROT_WRITE: i32 = 2;
const MAP_PRIVATE: i32 = 0x02;
const MAP_ANONYMOUS: i32 = 0x20;
const MADV_HUGEPAGE: i32 = 14;
const MADV_NOHUGEPAGE: i32 = 15;
const MAP_FAILED: *mut u8 = usize::MAX as *mut u8;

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
    fn mmap(
        addr: *mut u8,
        length: usize,
        prot: i32,
        flags: i32,
        fd: i32,
        offset: isize,
    ) -> *mut u8;
    fn munmap(addr: *mut u8, length: usize) -> i32;
    fn madvise(addr: *mut u8, length: usize, advice: i32) -> i32;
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

// ============================================================================
// Peer 1: Core Execution & Branch Microbenchmark Kernels
// ============================================================================

/// 4 independent register dependency chains (Haswell 4-wide ALU ceiling).
#[inline(never)]
#[no_mangle]
pub extern "C" fn probe_ipc_alu4(iters: u64) -> u64 {
    let mut a: u64 = 1;
    let mut b: u64 = 3;
    let mut c: u64 = 5;
    let mut d: u64 = 7;
    let mut n = iters;
    #[cfg(target_arch = "x86_64")]
    unsafe {
        std::arch::asm!(
            "2:",
            "add {a}, 1",
            "add {b}, 3",
            "add {c}, 5",
            "add {d}, 7",
            "xor {a}, {b}",
            "add {c}, {d}",
            "add {b}, 11",
            "add {d}, 13",
            "dec {n}",
            "jnz 2b",
            a = inout(reg) a,
            b = inout(reg) b,
            c = inout(reg) c,
            d = inout(reg) d,
            n = inout(reg) n,
            options(nomem, nostack),
        );
    }
    let _ = n;
    a ^ b ^ c ^ d
}

/// Serial register dependency chain (1x imul + 1x add = 4 cyc/iter latency chain on Haswell).
#[inline(never)]
#[no_mangle]
pub extern "C" fn probe_ipc_dep_chain(iters: u64) -> u64 {
    let mut x: u64 = 0x1234_5678_9abc_def1;
    let mut n = iters;
    #[cfg(target_arch = "x86_64")]
    unsafe {
        std::arch::asm!(
            "2:",
            "imul {x}, {x}, 33",
            "add {x}, 7",
            "dec {n}",
            "jnz 2b",
            x = inout(reg) x,
            n = inout(reg) n,
            options(nomem, nostack),
        );
    }
    let _ = n;
    x
}

/// L1-resident sequential load + ALU reduction (16 KiB buffer, 4 u64 loads/iter).
#[inline(never)]
#[no_mangle]
pub extern "C" fn probe_ipc_l1_load_alu(ptr: *const u64, mask: u64, iters: u64) -> u64 {
    let mut acc: u64 = 0;
    let mut idx: u64 = 0;
    let mut n = iters;
    #[cfg(target_arch = "x86_64")]
    unsafe {
        std::arch::asm!(
            "2:",
            "mov {t0}, [{p} + {idx}*8]",
            "mov {t1}, [{p} + {idx}*8 + 8]",
            "add {acc}, {t0}",
            "xor {acc}, {t1}",
            "add {idx}, 2",
            "and {idx}, {mask}",
            "dec {n}",
            "jnz 2b",
            p = in(reg) ptr,
            mask = in(reg) mask,
            idx = inout(reg) idx,
            acc = inout(reg) acc,
            n = inout(reg) n,
            t0 = out(reg) _,
            t1 = out(reg) _,
            options(nostack, readonly),
        );
    }
    let _ = (idx, n);
    acc
}

/// Guaranteed real conditional branch loop (NO cmov!) driven by `preds[i & mask]`.
/// `preds` sits in L1d (16 KiB = 16384 bytes) so memory latency is constant L1 hit (~4-5 cyc).
/// Identical machine code for every predictability pattern!
#[inline(never)]
#[no_mangle]
pub extern "C" fn probe_cond_loop(ptr: *const u8, mask: u64, iters: u64) -> u64 {
    let mut acc: u64 = 1;
    let mut idx: u64 = 0;
    let mut n = iters;
    #[cfg(target_arch = "x86_64")]
    unsafe {
        std::arch::asm!(
            "2:",
            "movzx {b:e}, byte ptr [{p} + {idx}]",
            "test {b:e}, {b:e}",
            "jz 3f",
            "add {acc}, 3",
            "xor {acc}, {idx}",
            "jmp 4f",
            "3:",
            "add {acc}, 7",
            "add {acc}, {idx}",
            "4:",
            "inc {idx}",
            "and {idx}, {mask}",
            "dec {n}",
            "jnz 2b",
            p = in(reg) ptr,
            mask = in(reg) mask,
            idx = inout(reg) idx,
            acc = inout(reg) acc,
            n = inout(reg) n,
            b = out(reg) _,
            options(nostack, readonly),
        );
    }
    let _ = (idx, n);
    acc
}

/// Guaranteed real 8-way indirect jump-table dispatch (NO branchless table!) driven by `targets[i & mask] & 7`.
/// Mirrors `Decoder::put` / token-dispatch switch tables.
#[inline(never)]
#[no_mangle]
pub extern "C" fn probe_ind_loop(ptr: *const u8, mask: u64, iters: u64) -> u64 {
    let mut acc: u64 = 1;
    let mut idx: u64 = 0;
    let mut n = iters;
    #[cfg(target_arch = "x86_64")]
    unsafe {
        std::arch::asm!(
            "lea {tbl}, [rip + 90f]",
            "2:",
            "movzx {b:e}, byte ptr [{p} + {idx}]",
            "and {b:e}, 7",
            "movsxd {off}, dword ptr [{tbl} + {b}*4]",
            "add {off}, {tbl}",
            "jmp {off}",
            ".p2align 4",
            "90:",
            ".long 20f - 90b",
            ".long 21f - 90b",
            ".long 22f - 90b",
            ".long 23f - 90b",
            ".long 24f - 90b",
            ".long 25f - 90b",
            ".long 26f - 90b",
            ".long 27f - 90b",
            "20:",
            "add {acc}, 1",
            "jmp 30f",
            "21:",
            "add {acc}, 3",
            "jmp 30f",
            "22:",
            "add {acc}, 5",
            "jmp 30f",
            "23:",
            "add {acc}, 7",
            "jmp 30f",
            "24:",
            "xor {acc}, 11",
            "jmp 30f",
            "25:",
            "add {acc}, 13",
            "jmp 30f",
            "26:",
            "xor {acc}, 17",
            "jmp 30f",
            "27:",
            "add {acc}, 19",
            "30:",
            "inc {idx}",
            "and {idx}, {mask}",
            "dec {n}",
            "jnz 2b",
            p = in(reg) ptr,
            mask = in(reg) mask,
            idx = inout(reg) idx,
            acc = inout(reg) acc,
            n = inout(reg) n,
            b = out(reg) _,
            tbl = out(reg) _,
            off = out(reg) _,
            options(nostack, readonly),
        );
    }
    let _ = (idx, n);
    acc
}

/// Variable-length short inner loop mimicking JSON string/number/key scanning (`Lexer::string`).
/// Outer loop iterates over lengths in `lens[i & mask]` (mean length ~6.0).
#[inline(never)]
#[no_mangle]
pub extern "C" fn probe_short_loop_scan(lens: *const u8, mask: u64, outer_iters: u64) -> u64 {
    let mut acc: u64 = 1;
    let mut idx: u64 = 0;
    let mut n = outer_iters;
    #[cfg(target_arch = "x86_64")]
    unsafe {
        std::arch::asm!(
            "2:",
            "movzx {k:e}, byte ptr [{p} + {idx}]",
            "test {k:e}, {k:e}",
            "jz 4f",
            "3:",
            "add {acc}, {k}",
            "dec {k:e}",
            "jnz 3b",
            "4:",
            "inc {idx}",
            "and {idx}, {mask}",
            "dec {n}",
            "jnz 2b",
            p = in(reg) lens,
            mask = in(reg) mask,
            idx = inout(reg) idx,
            acc = inout(reg) acc,
            n = inout(reg) n,
            k = out(reg) _,
            options(nostack, readonly),
        );
    }
    let _ = (idx, n);
    acc
}

fn build_cond_pattern(name: &str, len: usize) -> Vec<u8> {
    let mut v = vec![0u8; len];
    let mut s: u64 = 0x517c_c1b7_2722_0a95;
    let mut next_u64 = || {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        s
    };
    match name {
        "always_taken" => v.fill(1),
        "prng50" => {
            for x in &mut v {
                *x = (next_u64() & 1) as u8;
            }
        }
        "prng12" => {
            for x in &mut v {
                *x = if (next_u64() & 7) == 0 { 1 } else { 0 };
            }
        }
        "prng25" => {
            for x in &mut v {
                *x = if (next_u64() & 3) == 0 { 1 } else { 0 };
            }
        }
        "periodic8" => {
            let pat = [1, 0, 1, 1, 0, 0, 1, 0];
            for (i, x) in v.iter_mut().enumerate() {
                *x = pat[i % pat.len()];
            }
        }
        "periodic16" => {
            let pat = [1, 0, 1, 1, 0, 1, 0, 0, 1, 1, 1, 0, 0, 1, 0, 0];
            for (i, x) in v.iter_mut().enumerate() {
                *x = pat[i % pat.len()];
            }
        }
        "periodic32" => {
            let pat = [
                1, 0, 1, 1, 0, 1, 0, 0, 1, 1, 1, 0, 0, 1, 0, 0,
                0, 1, 1, 0, 1, 0, 1, 1, 0, 0, 1, 1, 0, 1, 1, 0,
            ];
            for (i, x) in v.iter_mut().enumerate() {
                *x = pat[i % pat.len()];
            }
        }
        "correlated12" => {
            // Every 12th branch copies a PRNG bit from 12 iterations earlier (TAGE learns lag-12 correlation;
            // Callgrind's short-history 2-bit counter aliases).
            let mut base = vec![0u8; 12];
            for b in &mut base {
                *b = (next_u64() & 1) as u8;
            }
            for i in 0..len {
                if (i % 24) < 12 {
                    v[i] = (next_u64() & 1) as u8;
                } else {
                    v[i] = v[i - 12];
                }
            }
        }
        _ => panic!("unknown cond pattern {name}"),
    }
    v
}

fn build_ind_pattern(name: &str, len: usize) -> Vec<u8> {
    let mut v = vec![0u8; len];
    let mut s: u64 = 0x9e37_79b9_7f4a_7c15;
    let mut next_u64 = || {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        s
    };
    match name {
        "ind_const" => v.fill(0),
        "ind_prng8" => {
            for x in &mut v {
                *x = (next_u64() & 7) as u8;
            }
        }
        "ind_fsm8" => {
            // Deterministic 8-state token transition cycle (like JSON { K S K N K O K E })
            let pat = [0, 3, 1, 6, 2, 5, 4, 7];
            for (i, x) in v.iter_mut().enumerate() {
                *x = pat[i % pat.len()];
            }
        }
        "ind_fsm16" => {
            // 16-step non-trivial JSON-like state-machine sequence (repeats targets with context-dependent successor!)
            let pat = [0, 1, 2, 1, 3, 1, 4, 5, 0, 1, 6, 1, 7, 1, 2, 5];
            for (i, x) in v.iter_mut().enumerate() {
                *x = pat[i % pat.len()];
            }
        }
        _ => panic!("unknown ind pattern {name}"),
    }
    v
}

fn build_short_loop_lens(name: &str, len: usize) -> Vec<u8> {
    let mut v = vec![0u8; len];
    let mut s: u64 = 0xdead_beef_cafe_babe;
    let mut next_u64 = || {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        s
    };
    match name {
        "loop_fixed6" => v.fill(6),
        "loop_periodic8" => {
            let pat = [4, 7, 3, 9, 5, 11, 2, 7]; // mean 6.0
            for (i, x) in v.iter_mut().enumerate() {
                *x = pat[i % pat.len()];
            }
        }
        "loop_prng_2_10" => {
            for x in &mut v {
                *x = 2 + (next_u64() % 9) as u8; // uniform [2..10], mean 6.0
            }
        }
        _ => panic!("unknown loop pattern {name}"),
    }
    v
}

pub fn run_core_branch_probe(out_json: Option<&Path>, only: Option<&str>, iters_override: Option<u64>) {
    let fast_trace = only.is_some() && iters_override.is_some();
    let ghz = if fast_trace { 2.5012 } else { probe_ghz() };
    if fast_trace {
        let msg = format!("\nDSTL_PIE_REF probe_cond_loop:{:#x}\n", probe_cond_loop as *const () as usize);
        let _ = std::io::Write::write_all(&mut std::io::stderr(), msg.as_bytes());
    }
    let buf_len: usize = 16384; // 16 KiB -> fits completely in 32 KiB L1d
    let mask = (buf_len - 1) as u64;
    let l1_u64: Vec<u64> = (0..2048).map(|i| i as u64 * 7 + 1).collect(); // 16 KiB
    let l1_mask: u64 = 2048 - 2;

    let default_iters: u64 = 10_000_000;
    let iters = iters_override.unwrap_or(default_iters);
    let reps = if fast_trace { 1 } else { 7 };

    let all_kernels = [
        "ipc_alu4",
        "ipc_dep_chain",
        "ipc_l1_load_alu",
        "br_always_taken",
        "br_prng50",
        "br_prng25",
        "br_prng12",
        "br_periodic8",
        "br_periodic16",
        "br_periodic32",
        "br_correlated12",
        "ind_const",
        "ind_prng8",
        "ind_fsm8",
        "ind_fsm16",
        "loop_fixed6",
        "loop_periodic8",
        "loop_prng_2_10",
    ];

    let mut rows = Vec::new();
    let mut cyc_map = std::collections::BTreeMap::<String, f64>::new();

    for &k in &all_kernels {
        if let Some(target) = only {
            if k != target {
                continue;
            }
        }
        let mut samples_ns = Vec::new();
        let mut actual_iters = iters;
        match k {
            "ipc_alu4" => {
                for _ in 0..reps {
                    let t0 = Instant::now();
                    black_box(probe_ipc_alu4(iters));
                    samples_ns.push(t0.elapsed().as_nanos() as f64);
                }
            }
            "ipc_dep_chain" => {
                for _ in 0..reps {
                    let t0 = Instant::now();
                    black_box(probe_ipc_dep_chain(iters));
                    samples_ns.push(t0.elapsed().as_nanos() as f64);
                }
            }
            "ipc_l1_load_alu" => {
                for _ in 0..reps {
                    let t0 = Instant::now();
                    black_box(probe_ipc_l1_load_alu(l1_u64.as_ptr(), l1_mask, iters));
                    samples_ns.push(t0.elapsed().as_nanos() as f64);
                }
            }
            name if name.starts_with("br_") => {
                let pat = build_cond_pattern(&name[3..], buf_len);
                for _ in 0..reps {
                    let t0 = Instant::now();
                    black_box(probe_cond_loop(pat.as_ptr(), mask, iters));
                    samples_ns.push(t0.elapsed().as_nanos() as f64);
                }
            }
            name if name.starts_with("ind_") => {
                let pat = build_ind_pattern(name, buf_len);
                for _ in 0..reps {
                    let t0 = Instant::now();
                    black_box(probe_ind_loop(pat.as_ptr(), mask, iters));
                    samples_ns.push(t0.elapsed().as_nanos() as f64);
                }
            }
            name if name.starts_with("loop_") => {
                actual_iters = (iters / 4).max(10_000);
                let pat = build_short_loop_lens(name, buf_len);
                for _ in 0..reps {
                    let t0 = Instant::now();
                    black_box(probe_short_loop_scan(pat.as_ptr(), mask, actual_iters));
                    samples_ns.push(t0.elapsed().as_nanos() as f64);
                }
            }
            _ => unreachable!(),
        }
        let med_ns = median(samples_ns);
        let ns_per_iter = med_ns / actual_iters as f64;
        let cyc_per_iter = ns_per_iter * ghz;
        cyc_map.insert(k.to_string(), cyc_per_iter);
        eprintln!("[core-branch] {k:18}: {ns_per_iter:7.3} ns/iter  ({cyc_per_iter:6.2} cyc/iter @ {ghz:.4} GHz)");
        rows.push(format!(
            "{{\"kernel\":\"{k}\",\"iters\":{actual_iters},\"wall_ns\":{med_ns:.1},\"ns_per_iter\":{ns_per_iter:.4},\"cyc_per_iter\":{cyc_per_iter:.3}}}"
        ));
    }

    // Derived physical branch penalties if full suite ran
    let cond_pen = match (cyc_map.get("br_always_taken"), cyc_map.get("br_prng50")) {
        (Some(&base), Some(&p50)) => (p50 - base) / 0.5,
        _ => 0.0,
    };
    let ind_pen = match (cyc_map.get("ind_const"), cyc_map.get("ind_prng8")) {
        (Some(&base), Some(&p8)) => (p8 - base) / 0.875,
        _ => 0.0,
    };
    if cond_pen > 0.0 || ind_pen > 0.0 {
        eprintln!("[core-branch] DERIVED Haswell penalties: cond_mispredict_cyc={cond_pen:.2}, ind_mispredict_cyc={ind_pen:.2}");
    }

    let j = format!(
        "{{\n  \"eff_ghz\": {ghz:.4},\n  \"derived\": {{\n    \"cond_mispredict_cyc\": {cond_pen:.3},\n    \"ind_mispredict_cyc\": {ind_pen:.3}\n  }},\n  \"kernels\": [\n    {}\n  ]\n}}\n",
        rows.join(",\n    ")
    );
    if let Some(p) = out_json {
        if let Some(par) = p.parent() {
            std::fs::create_dir_all(par).unwrap();
        }
        std::fs::write(p, &j).unwrap();
        eprintln!("[core-branch] wrote {}", p.display());
    } else {
        print!("{j}");
    }
}

// ============================================================================
// Peer 3 & Peer 2/4: Memory Hierarchy (THP vs 4KB), MLP/BW, Faults, Purge, Rayon
// ============================================================================

struct MmapBuf {
    ptr: *mut u8,
    len: usize,
}

unsafe impl Send for MmapBuf {}
unsafe impl Sync for MmapBuf {}

impl MmapBuf {
    fn alloc(bytes: usize, hugepage: bool) -> Self {
        // Align up to 2 MiB for clean THP eligibility
        let align = 2 << 20;
        let len = bytes.max(4096).div_ceil(align) * align;
        let ptr = unsafe {
            mmap(
                std::ptr::null_mut(),
                len,
                PROT_READ | PROT_WRITE,
                MAP_PRIVATE | MAP_ANONYMOUS,
                -1,
                0,
            )
        };
        assert!(ptr != MAP_FAILED, "mmap failed for {len} bytes");
        let advice = if hugepage { MADV_HUGEPAGE } else { MADV_NOHUGEPAGE };
        unsafe {
            let _ = madvise(ptr, len, advice);
        }
        Self { ptr, len }
    }
    fn as_usize_slice_mut(&mut self, n: usize) -> &mut [usize] {
        unsafe { std::slice::from_raw_parts_mut(self.ptr as *mut usize, n) }
    }
    fn as_usize_slice(&self, n: usize) -> &[usize] {
        unsafe { std::slice::from_raw_parts(self.ptr as *const usize, n) }
    }
    fn as_u8_slice_mut(&mut self, n: usize) -> &mut [u8] {
        unsafe { std::slice::from_raw_parts_mut(self.ptr, n) }
    }
}

impl Drop for MmapBuf {
    fn drop(&mut self) {
        unsafe {
            munmap(self.ptr, self.len);
        }
    }
}

fn make_mmap_chase_ring(bytes: usize, seed: u64, hugepage: bool) -> (MmapBuf, usize) {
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
    let mut mb = MmapBuf::alloc(lines * 64, hugepage);
    let sl = mb.as_usize_slice_mut(lines * 8);
    // Zero-init first so OS allocates physical pages cleanly (THP or 4K)
    for x in sl.iter_mut() {
        *x = 0;
    }
    for i in 0..lines {
        sl[i * 8] = perm[i] * 8;
    }
    (mb, lines * 8)
}

fn chase_k_chains_ns_per_hop(buf: &[usize], k: usize, total_hops: usize) -> f64 {
    let lines = buf.len() / 8;
    let mut idxs = [0usize; 10];
    let k = k.clamp(1, 10);
    for j in 0..k {
        idxs[j] = ((j * lines / k) % lines) * 8;
    }
    // Warm up
    for _ in 0..(total_hops / k).min(lines) {
        for j in 0..k {
            idxs[j] = unsafe { *buf.get_unchecked(idxs[j]) };
        }
    }
    let iters = (total_hops / k).max(1);
    let t0 = Instant::now();
    match k {
        1 => {
            let mut a = idxs[0];
            for _ in 0..iters {
                a = unsafe { *buf.get_unchecked(a) };
            }
            black_box(a);
        }
        2 => {
            let (mut a, mut b) = (idxs[0], idxs[1]);
            for _ in 0..iters {
                a = unsafe { *buf.get_unchecked(a) };
                b = unsafe { *buf.get_unchecked(b) };
            }
            black_box(a ^ b);
        }
        4 => {
            let (mut a, mut b, mut c, mut d) = (idxs[0], idxs[1], idxs[2], idxs[3]);
            for _ in 0..iters {
                a = unsafe { *buf.get_unchecked(a) };
                b = unsafe { *buf.get_unchecked(b) };
                c = unsafe { *buf.get_unchecked(c) };
                d = unsafe { *buf.get_unchecked(d) };
            }
            black_box(a ^ b ^ c ^ d);
        }
        8 => {
            let (mut a, mut b, mut c, mut d) = (idxs[0], idxs[1], idxs[2], idxs[3]);
            let (mut e, mut f, mut g, mut h) = (idxs[4], idxs[5], idxs[6], idxs[7]);
            for _ in 0..iters {
                a = unsafe { *buf.get_unchecked(a) };
                b = unsafe { *buf.get_unchecked(b) };
                c = unsafe { *buf.get_unchecked(c) };
                d = unsafe { *buf.get_unchecked(d) };
                e = unsafe { *buf.get_unchecked(e) };
                f = unsafe { *buf.get_unchecked(f) };
                g = unsafe { *buf.get_unchecked(g) };
                h = unsafe { *buf.get_unchecked(h) };
            }
            black_box(a ^ b ^ c ^ d ^ e ^ f ^ g ^ h);
        }
        10 => {
            let (mut a, mut b, mut c, mut d, mut e) = (idxs[0], idxs[1], idxs[2], idxs[3], idxs[4]);
            let (mut f, mut g, mut h, mut i, mut j) = (idxs[5], idxs[6], idxs[7], idxs[8], idxs[9]);
            for _ in 0..iters {
                a = unsafe { *buf.get_unchecked(a) };
                b = unsafe { *buf.get_unchecked(b) };
                c = unsafe { *buf.get_unchecked(c) };
                d = unsafe { *buf.get_unchecked(d) };
                e = unsafe { *buf.get_unchecked(e) };
                f = unsafe { *buf.get_unchecked(f) };
                g = unsafe { *buf.get_unchecked(g) };
                h = unsafe { *buf.get_unchecked(h) };
                i = unsafe { *buf.get_unchecked(i) };
                j = unsafe { *buf.get_unchecked(j) };
            }
            black_box(a ^ b ^ c ^ d ^ e ^ f ^ g ^ h ^ i ^ j);
        }
        _ => unreachable!(),
    }
    let dt = t0.elapsed().as_nanos() as f64;
    dt / (iters * k) as f64
}

pub fn run_mem_alloc_probe(out_json: &Path) {
    let ghz = probe_ghz();
    eprintln!("[mem-alloc-v2.2] effective clock: {ghz:.4} GHz");

    // 1. Separated 2 MiB THP vs 4 KiB random pointer chase across 1T, 2T, 4T
    let sizes_kb: &[usize] = &[
        16, 32, 64, 128, 256, 512, 1024, 2048, 4096, 8192, 16384, 32768, 65536, 98304,
    ];
    let mut chase_rows = Vec::new();
    for &huge in &[true, false] {
        let page_mode = if huge { "thp_2m" } else { "page_4k" };
        for &kb in sizes_kb {
            // Skip 98304 KiB for 4K to keep runtime crisp (65536 KiB already saturates DRAM+EPT)
            if !huge && kb > 65536 {
                continue;
            }
            let bytes = kb * 1024;
            let steps = if kb <= 512 {
                600_000
            } else if kb <= 16384 {
                300_000
            } else {
                200_000
            };
            let (main_mb, main_len) = make_mmap_chase_ring(bytes, 0xCAFE_0001 ^ kb as u64, huge);
            for &cores in &[1usize, 2, 4] {
                let stop = Arc::new(AtomicBool::new(false));
                let bg: Vec<(MmapBuf, usize)> = (1..cores)
                    .map(|c| {
                        make_mmap_chase_ring(
                            bytes,
                            0xDEAD_0001 ^ (c as u64 * 31) ^ (kb as u64 * 17),
                            huge,
                        )
                    })
                    .collect();
                let handles: Vec<_> = bg
                    .into_iter()
                    .map(|(mb, slen)| {
                        let st = stop.clone();
                        std::thread::spawn(move || {
                            let sl = mb.as_usize_slice(slen);
                            let mut idx = 0usize;
                            while !st.load(Ordering::Relaxed) {
                                for _ in 0..4096 {
                                    idx = unsafe { *sl.get_unchecked(idx) };
                                }
                            }
                            black_box(idx)
                        })
                    })
                    .collect();
                let sl = main_mb.as_usize_slice(main_len);
                let mut vals = Vec::new();
                for _ in 0..3 {
                    vals.push(chase_k_chains_ns_per_hop(sl, 1, steps));
                }
                stop.store(true, Ordering::Relaxed);
                for h in handles {
                    let _ = h.join();
                }
                let ns = median(vals);
                chase_rows.push(format!(
                    "{{\"mode\":\"{page_mode}\",\"kb\":{kb},\"cores\":{cores},\"ns\":{ns:.3},\"cycles\":{:.2}}}",
                    ns * ghz
                ));
            }
        }
        eprintln!("[mem-alloc-v2.2] chase {page_mode} complete");
    }

    // 2. Multi-chain MLP & Bandwidth probe (k = 1, 2, 4, 8, 10) at L2 (128 KiB), L3 (8 MiB THP), DRAM (96 MiB THP)
    let mut mlp_rows = Vec::new();
    for &(label, kb) in &[("L2_128K", 128usize), ("L3_8M_THP", 8192usize), ("DRAM_96M_THP", 98304usize)] {
        let bytes = kb * 1024;
        let steps = if kb <= 128 { 800_000 } else { 400_000 };
        let (main_mb, main_len) = make_mmap_chase_ring(bytes, 0xBEEF_1001 ^ kb as u64, true);
        for &cores in &[1usize, 2, 4] {
            for &k in &[1usize, 2, 4, 8, 10] {
                let stop = Arc::new(AtomicBool::new(false));
                let bg: Vec<(MmapBuf, usize)> = (1..cores)
                    .map(|c| make_mmap_chase_ring(bytes, 0xFACE_0001 ^ (c as u64 * 19) ^ kb as u64, true))
                    .collect();
                let handles: Vec<_> = bg
                    .into_iter()
                    .map(|(mb, slen)| {
                        let st = stop.clone();
                        std::thread::spawn(move || {
                            let sl = mb.as_usize_slice(slen);
                            let mut idx = 0usize;
                            while !st.load(Ordering::Relaxed) {
                                // Match foreground MLP load k on background cores too
                                let mut a = idx;
                                let mut b = (idx + 64) % slen;
                                let mut c = (idx + 128) % slen;
                                let mut d = (idx + 192) % slen;
                                for _ in 0..2048 {
                                    a = unsafe { *sl.get_unchecked(a) };
                                    if k >= 2 { b = unsafe { *sl.get_unchecked(b) }; }
                                    if k >= 4 {
                                        c = unsafe { *sl.get_unchecked(c) };
                                        d = unsafe { *sl.get_unchecked(d) };
                                    }
                                }
                                idx = a ^ (b & 0) ^ (c & 0) ^ (d & 0);
                            }
                            black_box(idx)
                        })
                    })
                    .collect();
                let sl = main_mb.as_usize_slice(main_len);
                let mut vals = Vec::new();
                for _ in 0..3 {
                    vals.push(chase_k_chains_ns_per_hop(sl, k, steps));
                }
                stop.store(true, Ordering::Relaxed);
                for h in handles {
                    let _ = h.join();
                }
                let ns_per_hop = median(vals);
                let gb_s_per_core = 64.0 / ns_per_hop;
                mlp_rows.push(format!(
                    "{{\"level\":\"{label}\",\"kb\":{kb},\"cores\":{cores},\"chains\":{k},\"ns_per_hop\":{ns_per_hop:.3},\"cyc_per_hop\":{:.2},\"gb_s_core\":{gb_s_per_core:.3},\"gb_s_agg\":{:.3}}}",
                    ns_per_hop * ghz,
                    gb_s_per_core * cores as f64
                ));
            }
        }
    }
    eprintln!("[mem-alloc-v2.2] MLP & bandwidth probe complete");

    // 3. Separated 4 KiB vs 2 MiB THP minor-fault probe at 1T, 2T, 4T
    let mut fault_rows = Vec::new();
    for &huge in &[false, true] {
        let page_mode = if huge { "thp_2m" } else { "page_4k" };
        let stride = if huge { 2 << 20 } else { 4096 };
        for &th in &[1usize, 2, 4] {
            let pool = rayon::ThreadPoolBuilder::new().num_threads(th).build().unwrap();
            let mb_total = 64usize;
            let bytes_per = (mb_total * 1024 * 1024) / th;
            let mut wall_samples = Vec::new();
            let mut sys_samples = Vec::new();
            let mut flt_samples = Vec::new();
            for _ in 0..5 {
                let mut bufs: Vec<MmapBuf> = (0..th).map(|_| MmapBuf::alloc(bytes_per, huge)).collect();
                let (_, s0, f0) = rusage();
                let t0 = Instant::now();
                pool.install(|| {
                    bufs.par_iter_mut().for_each(|b| {
                        let sl = b.as_u8_slice_mut(bytes_per);
                        let mut i = 0;
                        while i < sl.len() {
                            sl[i] = 1;
                            i += stride;
                        }
                        black_box(sl.as_ptr());
                    });
                });
                let wall_ns = t0.elapsed().as_nanos() as f64;
                let (_, s1, f1) = rusage();
                let drop_t0 = Instant::now();
                drop(bufs);
                let _ = drop_t0.elapsed();
                wall_samples.push(wall_ns);
                sys_samples.push((s1 - s0) * 1e9);
                flt_samples.push((f1 - f0).max(1) as f64);
            }
            let w_med = median(wall_samples);
            let s_med = median(sys_samples);
            let f_med = median(flt_samples);
            fault_rows.push(format!(
                "{{\"mode\":\"{page_mode}\",\"mb\":{mb_total},\"threads\":{th},\"minflt\":{f_med:.1},\"wall_us\":{:.1},\"sys_us\":{:.1},\"wall_us_per_flt\":{:.3},\"wall_us_per_mb\":{:.2}}}",
                w_med / 1e3,
                s_med / 1e3,
                w_med / 1e3 / f_med,
                w_med / 1e3 / mb_total as f64,
            ));
        }
    }
    eprintln!("[mem-alloc-v2.2] 4K vs THP fault probe complete");

    // 4. Rayon startup/dispatch/barrier floor sweep (work_us = 0, 50, 250)
    let mut rayon_rows = Vec::new();
    for &th in &[1usize, 2, 4] {
        let pool = rayon::ThreadPoolBuilder::new().num_threads(th).build().unwrap();
        pool.install(|| (0..th).into_par_iter().for_each(|i| { black_box(i); }));
        for &chunks in &[1usize, 4, 8, 16, 32] {
            let mut vals = Vec::new();
            for _ in 0..15 {
                let t0 = Instant::now();
                let s: u64 = pool.install(|| {
                    (0..chunks).into_par_iter().map(|c| black_box(c as u64 + 1)).sum()
                });
                black_box(s);
                vals.push(t0.elapsed().as_nanos() as f64);
            }
            let ns = median(vals);
            rayon_rows.push(format!(
                "{{\"threads\":{th},\"chunks\":{chunks},\"barrier_us\":{:.3}}}",
                ns / 1e3
            ));
        }
    }
    eprintln!("[mem-alloc-v2.2] Rayon barrier floor probe complete");

    if let Some(p) = out_json.parent() {
        std::fs::create_dir_all(p).unwrap();
    }
    let j = format!(
        "{{\n  \"eff_ghz\": {ghz:.4},\n  \"chase\": [\n    {}\n  ],\n  \"mlp_bw\": [\n    {}\n  ],\n  \"faults\": [\n    {}\n  ],\n  \"rayon_floor\": [\n    {}\n  ]\n}}\n",
        chase_rows.join(",\n    "),
        mlp_rows.join(",\n    "),
        fault_rows.join(",\n    "),
        rayon_rows.join(",\n    "),
    );
    std::fs::write(out_json, j).unwrap();
    eprintln!("[mem-alloc-v2.2] wrote {}", out_json.display());
}

/// Standalone MiMalloc churn x size-class x threads sweep (run twice: MIMALLOC_PURGE_DELAY=-1 vs unset).
pub fn run_purge_sweep_probe(out_json: &Path) {
    let purge_mode = if std::env::var("MIMALLOC_PURGE_DELAY").as_deref() == Ok("-1") {
        "off"
    } else {
        "default"
    };
    let mut rows = Vec::new();
    // 1. Thread-local small/medium fast churn (256B, 16KB) + 2. Cross-thread returned buffer waves (64KB, 1MB)
    // Cross-thread return + >15ms dwell mirrors parallel decode -> serial drop where mimalloc's 10ms purge fires!
    for &(label, sz, total_mb, cross_thread) in &[
        ("256B_local", 256usize, 64usize, false),
        ("16KB_local", 16384usize, 128usize, false),
        ("64KB_xthread", 65536usize, 256usize, true),
        ("1MB_xthread", 1 << 20, 256usize, true),
    ] {
        for &th in &[1usize, 2, 4] {
            let pool = rayon::ThreadPoolBuilder::new().num_threads(th).build().unwrap();
            let count_per_thread = ((total_mb * 1024 * 1024) / sz / th).max(1);
            let mut wall_s = Vec::new();
            let mut sys_s = Vec::new();
            let mut flt_s = Vec::new();
            for r in 0..6 {
                if cross_thread && r > 0 {
                    // Dwell >15ms so mimalloc's default 10ms purge delay expires on freed segments!
                    std::thread::sleep(std::time::Duration::from_millis(20));
                    // Trigger one tiny alloc so mimalloc executes pending delayed purges outside or inside timed window
                    let _ = black_box(Vec::<u8>::with_capacity(4096));
                }
                let (_, s0, f0) = rusage();
                let t0 = Instant::now();
                if cross_thread {
                    // Parallel workers allocate & touch `total_mb`, return Vecs to main thread, main thread drops serially!
                    let chunks: Vec<Vec<Vec<u8>>> = pool.install(|| {
                        (0..th)
                            .into_par_iter()
                            .map(|tid| {
                                let mut live = Vec::with_capacity(count_per_thread);
                                for i in 0..count_per_thread {
                                    let mut v = Vec::<u8>::with_capacity(sz);
                                    unsafe { v.set_len(sz); }
                                    let mut off = 0;
                                    while off < sz {
                                        v[off] = ((i ^ tid ^ r) & 0xff) as u8;
                                        off += 4096;
                                    }
                                    live.push(v);
                                }
                                live
                            })
                            .collect()
                    });
                    black_box(&chunks);
                    drop(chunks);
                } else {
                    pool.install(|| {
                        (0..th).into_par_iter().for_each(|tid| {
                            let waves = 4usize;
                            let per_wave = (count_per_thread / waves).max(1);
                            let mut acc = 0u64;
                            for w in 0..waves {
                                let mut live: Vec<Vec<u8>> = Vec::with_capacity(per_wave);
                                for i in 0..per_wave {
                                    let mut v = Vec::<u8>::with_capacity(sz);
                                    unsafe { v.set_len(sz); }
                                    let mut off = 0;
                                    while off < sz {
                                        v[off] = ((i ^ tid ^ w) & 0xff) as u8;
                                        off += 4096;
                                    }
                                    v[sz - 1] = (i & 0xff) as u8;
                                    live.push(v);
                                }
                                for v in &live {
                                    acc = acc.wrapping_add(v[0] as u64);
                                }
                                drop(live);
                            }
                            black_box(acc);
                        });
                    });
                }
                let dt = t0.elapsed().as_secs_f64() * 1e3;
                let (_, s1, f1) = rusage();
                if r > 0 {
                    wall_s.push(dt);
                    sys_s.push((s1 - s0) * 1e3);
                    flt_s.push((f1 - f0).max(0) as f64);
                }
            }
            let wm = median(wall_s);
            let sm = median(sys_s);
            let fm = median(flt_s);
            let actual_mb = (count_per_thread * th * sz) as f64 / (1024.0 * 1024.0);
            eprintln!(
                "[purge-sweep {purge_mode:7}] {label:12} {actual_mb:5.0}MB {th}T: wall={wm:7.2}ms sys={sm:6.2}ms minflt={fm:7.0} ({:.1} us/MB)",
                wm * 1e3 / actual_mb
            );
            rows.push(format!(
                "{{\"purge_mode\":\"{purge_mode}\",\"size_class\":\"{label}\",\"alloc_bytes\":{sz},\"cross_thread\":{cross_thread},\"churn_mb\":{actual_mb:.1},\"threads\":{th},\"wall_ms\":{wm:.3},\"sys_ms\":{sm:.3},\"minflt\":{fm:.1},\"wall_us_per_mb\":{:.2}}}",
                wm * 1e3 / actual_mb
            ));
        }
    }
    if let Some(p) = out_json.parent() {
        std::fs::create_dir_all(p).unwrap();
    }
    let j = format!(
        "{{\n  \"purge_mode\": \"{purge_mode}\",\n  \"cases\": [\n    {}\n  ]\n}}\n",
        rows.join(",\n    ")
    );
    std::fs::write(out_json, j).unwrap();
    eprintln!("[purge-sweep] wrote {}", out_json.display());
}

// ============================================================================
// Peer 1: Independent Front-End Taken-Branch Bubble Probe (LSD vs DSB)
// ============================================================================

#[inline(never)]
fn probe_fe_blocks<const NOPS: usize, const BLOCKS: usize>(iters: u64) -> u64 {
    let mut n = iters;
    #[cfg(target_arch = "x86_64")]
    unsafe {
        std::arch::asm!(
            ".p2align 4",
            "2:",
            ".rept {blocks}",
            ".rept {nops}",
            "nop",
            ".endr",
            "jmp 7f",
            "7:",
            ".endr",
            "dec {n}",
            "jnz 2b",
            blocks = const BLOCKS,
            nops = const NOPS,
            n = inout(reg) n,
            options(nomem, nostack),
        );
    }
    n
}

fn measure_fe_block<const NOPS: usize, const BLOCKS: usize>(ghz: f64, target_ns: f64) -> (f64, f64, f64, u64) {
    let taken_per_iter = (BLOCKS + 1) as f64;
    let uops_per_iter = (BLOCKS * (NOPS + 1) + 1) as f64; // dec+jnz macro-fuses to 1 uop
    // Rough estimate ~1.2 cyc/taken + uops/4 to pick ~15ms reps
    let est_cyc = taken_per_iter * 1.0 + uops_per_iter / 4.0;
    let est_ns = est_cyc / ghz;
    let iters = ((target_ns / est_ns) as u64).max(20_000);
    // Warmup
    black_box(probe_fe_blocks::<NOPS, BLOCKS>(iters / 4));
    let mut samples = Vec::new();
    for _ in 0..7 {
        let t0 = Instant::now();
        black_box(probe_fe_blocks::<NOPS, BLOCKS>(iters));
        samples.push(t0.elapsed().as_nanos() as f64);
    }
    let med_ns = median(samples);
    let cyc_per_iter = (med_ns / iters as f64) * ghz;
    let cyc_per_taken = cyc_per_iter / taken_per_iter;
    let uops_per_taken = uops_per_iter / taken_per_iter;
    (uops_per_taken, cyc_per_taken, cyc_per_iter, iters)
}

pub fn run_fe_block_probe(out_json: &Path) {
    let ghz = probe_ghz();
    let target_ns = 15e6; // ~15 ms per rep
    let mut json_rows = Vec::new();
    let mut tsv_lines = vec!["regime\tnops\tblocks\tuops_per_iter\ttaken_per_iter\tuops_per_taken\tcyc_per_taken\tcyc_per_iter\titers".to_string()];
    let mut regime_fits = Vec::new();

    macro_rules! sweep_regime {
        ($name:expr, $blocks:expr) => {{
            let mut pts: Vec<(usize, f64, f64)> = Vec::new(); // (nops, uops_per_taken, cyc_per_taken)
            for (nops, (upt, cpt, cpi, iters)) in [
                (0usize, measure_fe_block::<0, $blocks>(ghz, target_ns)),
                (1usize, measure_fe_block::<1, $blocks>(ghz, target_ns)),
                (2usize, measure_fe_block::<2, $blocks>(ghz, target_ns)),
                (3usize, measure_fe_block::<3, $blocks>(ghz, target_ns)),
                (4usize, measure_fe_block::<4, $blocks>(ghz, target_ns)),
                (6usize, measure_fe_block::<6, $blocks>(ghz, target_ns)),
                (8usize, measure_fe_block::<8, $blocks>(ghz, target_ns)),
                (12usize, measure_fe_block::<12, $blocks>(ghz, target_ns)),
                (16usize, measure_fe_block::<16, $blocks>(ghz, target_ns)),
            ] {
                let upi = $blocks * (nops + 1) + 1;
                let tpi = $blocks + 1;
                eprintln!(
                    "[fe-block {:3}] nops={nops:2} blocks={:2} uops/t={upt:5.2} cyc/t={cpt:6.3} ({iters} iters)",
                    $name, $blocks
                );
                json_rows.push(format!(
                    "{{\"regime\":\"{}\",\"nops\":{nops},\"blocks\":{},\"uops_per_iter\":{upi},\"taken_per_iter\":{tpi},\"uops_per_taken\":{upt:.4},\"cyc_per_taken\":{cpt:.4},\"cyc_per_iter\":{cpi:.4},\"iters\":{iters}}}",
                    $name, $blocks
                ));
                tsv_lines.push(format!(
                    "{}\t{nops}\t{}\t{upi}\t{tpi}\t{upt:.4}\t{cpt:.4}\t{cpi:.4}\t{iters}",
                    $name, $blocks
                ));
                pts.push((nops, upt, cpt));
            }
            // Derive uop_width from high-N slope (N=16 minus N=8)
            let p8 = pts.iter().find(|x| x.0 == 8).unwrap();
            let p16 = pts.iter().find(|x| x.0 == 16).unwrap();
            let raw_slope = (p16.2 - p8.2) / (p16.1 - p8.1).max(1e-9);
            let raw_width = 1.0 / raw_slope.max(1e-9);
            let uop_width = raw_width.clamp(2.0, 4.5);
            // Derive taken-branch bubble from short/medium blocks N in {1, 2, 3, 4, 6}
            let bubbles: Vec<f64> = pts
                .iter()
                .filter(|x| matches!(x.0, 1 | 2 | 3 | 4 | 6))
                .map(|x| x.2 - x.1 / uop_width)
                .collect();
            let b_taken = median(bubbles).max(0.0);
            // Fit residuals across all N
            let errs: Vec<f64> = pts
                .iter()
                .map(|x| {
                    let pred = x.1 / uop_width + b_taken;
                    ((pred - x.2) / x.2 * 100.0).abs()
                })
                .collect();
            let med_err = median(errs.clone());
            let max_err = errs.iter().copied().fold(0.0f64, f64::max);
            eprintln!(
                "[fe-block {:3}] DERIVED: raw_width={raw_width:.3} uop_width={uop_width:.4} b_taken={b_taken:.4} cyc/taken (fit med={med_err:.2}% max={max_err:.2}%)",
                $name
            );
            regime_fits.push(format!(
                "\"{}\":{{\"blocks\":{},\"raw_uop_width\":{raw_width:.4},\"uop_width\":{uop_width:.4},\"b_taken_cyc\":{b_taken:.4},\"fit_median_abs_err_pct\":{med_err:.2},\"fit_max_abs_err_pct\":{max_err:.2}}}",
                $name, $blocks
            ));
        }};
    }

    sweep_regime!("lsd", 4);
    sweep_regime!("dsb", 64);

    if let Some(p) = out_json.parent() {
        std::fs::create_dir_all(p).unwrap();
    }
    let j = format!(
        "{{\n  \"eff_ghz\": {ghz:.4},\n  \"regimes\": {{{}}},\n  \"points\": [\n    {}\n  ]\n}}\n",
        regime_fits.join(", "),
        json_rows.join(",\n    "),
    );
    std::fs::write(out_json, j).unwrap();
    let tsv_path = out_json.with_extension("tsv");
    std::fs::write(&tsv_path, tsv_lines.join("\n") + "\n").unwrap();
    eprintln!("[fe-block] wrote {} and {}", out_json.display(), tsv_path.display());
}
