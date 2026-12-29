//! M1 observer, runtime toggles, CPU affinity and pool-boundary OS telemetry.
//! Linux x86-64 only. Pool-boundary telemetry is never called inside timed loops.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering::Relaxed};
use std::sync::OnceLock;
use std::time::Instant;

pub static CAPTURE: AtomicU8 = AtomicU8::new(0);
pub static SYNC_DROP: AtomicBool = AtomicBool::new(false);
pub static DROP_MODE: AtomicU8 = AtomicU8::new(0);

pub fn now() -> u64 {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    EPOCH.get_or_init(Instant::now).elapsed().as_nanos() as u64
}

#[repr(C)]
struct Timespec {
    sec: i64,
    nsec: i64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct CpuSet {
    bits: [usize; 16], // 1024 CPUs on x86-64 Linux
}

#[repr(C)]
struct LinuxRusage {
    ru_utime: [i64; 2],
    ru_stime: [i64; 2],
    ru_maxrss: i64,
    ru_ixrss: i64,
    ru_idrss: i64,
    ru_isrss: i64,
    ru_minflt: i64,
    ru_majflt: i64,
    ru_nswap: i64,
    ru_inblock: i64,
    ru_oublock: i64,
    ru_msgsnd: i64,
    ru_msgrcv: i64,
    ru_nsignals: i64,
    ru_nvcsw: i64,
    ru_nivcsw: i64,
}

extern "C" {
    fn clock_gettime(clock: i32, ts: *mut Timespec) -> i32;
    fn sched_getcpu() -> i32;
    fn sched_getaffinity(pid: i32, cpusetsize: usize, mask: *mut CpuSet) -> i32;
    fn sched_setaffinity(pid: i32, cpusetsize: usize, mask: *const CpuSet) -> i32;
    fn getrusage(who: i32, usage: *mut LinuxRusage) -> i32;
}

fn cpu_clock(clock: i32) -> u64 {
    let mut ts = Timespec { sec: 0, nsec: 0 };
    assert_eq!(unsafe { clock_gettime(clock, &mut ts) }, 0);
    (ts.sec * 1_000_000_000 + ts.nsec) as u64
}

pub fn process_cpu() -> u64 {
    cpu_clock(2) // CLOCK_PROCESS_CPUTIME_ID
}

pub fn thread_cpu() -> u64 {
    cpu_clock(3) // CLOCK_THREAD_CPUTIME_ID
}

pub fn current_cpu() -> i32 {
    unsafe { sched_getcpu() }
}

pub fn allowed_cpus() -> Vec<usize> {
    let mut set = CpuSet { bits: [0; 16] };
    assert_eq!(
        unsafe { sched_getaffinity(0, std::mem::size_of::<CpuSet>(), &mut set) },
        0
    );
    let mut out = Vec::new();
    let word_bits = usize::BITS as usize;
    for (w, &val) in set.bits.iter().enumerate() {
        for b in 0..word_bits {
            if (val & (1usize << b)) != 0 {
                out.push(w * word_bits + b);
            }
        }
    }
    out
}

pub fn set_affinity(cpu: usize) {
    let mut set = CpuSet { bits: [0; 16] };
    let word_bits = usize::BITS as usize;
    set.bits[cpu / word_bits] = 1usize << (cpu % word_bits);
    assert_eq!(
        unsafe { sched_setaffinity(0, std::mem::size_of::<CpuSet>(), &set) },
        0
    );
}

/// Returns (utime_us, stime_us, minflt, nvcsw, nivcsw) for current thread.
pub fn thread_rusage() -> [i64; 5] {
    let mut r: LinuxRusage = unsafe { std::mem::zeroed() };
    assert_eq!(unsafe { getrusage(1, &mut r) }, 0); // RUSAGE_THREAD = 1 on Linux
    let u = r.ru_utime[0] * 1_000_000 + r.ru_utime[1];
    let s = r.ru_stime[0] * 1_000_000 + r.ru_stime[1];
    [u, s, r.ru_minflt, r.ru_nvcsw, r.ru_nivcsw]
}

pub fn proc_schedstat() -> [u64; 3] {
    let text = std::fs::read_to_string("/proc/self/schedstat").unwrap_or_default();
    let mut it = text
        .split_whitespace()
        .filter_map(|s| s.parse::<u64>().ok());
    [
        it.next().unwrap_or(0),
        it.next().unwrap_or(0),
        it.next().unwrap_or(0),
    ]
}

pub fn proc_steal_ticks() -> u64 {
    let text = std::fs::read_to_string("/proc/stat").unwrap_or_default();
    if let Some(line) = text.lines().next() {
        // cpu user nice system idle iowait irq softirq steal ...
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() >= 9 {
            return parts[8].parse::<u64>().unwrap_or(0);
        }
    }
    0
}

// (stage, first, count, wall_a, wall_b, cpu_a, cpu_b, cpu_id_a, cpu_id_b)
pub type Event = (&'static str, usize, usize, u64, u64, u64, u64, i32, i32);

thread_local! {
    static LOG: RefCell<Vec<Event>> = const { RefCell::new(Vec::new()) };
}

/// Reserve and explicitly pre-fault every physical page of the TLS event buffer.
pub fn prefault(capacity: usize) {
    LOG.with(|log| {
        let mut v = log.borrow_mut();
        v.clear();
        if v.capacity() < capacity {
            v.reserve(capacity);
        }
        for _ in 0..capacity {
            v.push(("", 0, 0, 0, 0, 0, 0, 0, 0));
        }
        v.clear();
    });
}

pub fn take() -> Vec<Event> {
    LOG.with(|log| log.take())
}

#[inline]
pub fn begin() -> Option<(u64, u64, i32)> {
    match CAPTURE.load(Relaxed) {
        0 => None,
        1 => Some((now(), 0, current_cpu())),
        _ => Some((now(), thread_cpu(), current_cpu())),
    }
}

#[inline]
pub fn finish(start: Option<(u64, u64, i32)>, stage: &'static str, first: usize, count: usize) {
    if let Some((a, ca, cid_a)) = start {
        let cb = if CAPTURE.load(Relaxed) == 2 {
            thread_cpu()
        } else {
            0
        };
        let cid_b = current_cpu();
        let b = now();
        LOG.with(|log| {
            log.borrow_mut()
                .push((stage, first, count, a, b, ca, cb, cid_a, cid_b));
        });
    }
}
