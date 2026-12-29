//! Worker-local interval unions. Nested tasks can execute while a worker
//! waits at a Rayon join. Measure that interval once on this worker, and
//! independently charge child jobs a different worker steals.
use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Instant;

#[repr(C)]
struct Timespec {
    sec: i64,
    nsec: i64,
}
extern "C" {
    fn clock_gettime(clock_id: i32, out: *mut Timespec) -> i32;
}

fn cpu_ns() -> u64 {
    let mut ts = Timespec { sec: 0, nsec: 0 };
    // SAFETY: Linux x86-64 timespec with a valid pointer. 3 is
    // CLOCK_THREAD_CPUTIME_ID. No counter setup or hardware PMU.
    assert_eq!(unsafe { clock_gettime(3, &mut ts) }, 0);
    (ts.sec * 1_000_000_000 + ts.nsec) as u64
}

static MODE: AtomicU64 = AtomicU64::new(0);
static TOTAL: AtomicU64 = AtomicU64::new(0);
static GROUP: AtomicU64 = AtomicU64::new(0);
static BATCHES: AtomicU64 = AtomicU64::new(0);

thread_local! {
    static ACTIVE: Cell<bool> = const { Cell::new(false) };
    // Elapsed, CPU, outer windows, nested callbacks.
    static WORK: Cell<[u64;4]> = const { Cell::new([0;4]) };
}

pub fn set_mode(m: u64) {
    MODE.store(m, Relaxed);
}

pub(crate) fn group(f: impl FnOnce()) {
    if ACTIVE.get() {
        f();
    } else {
        ACTIVE.set(true);
        let start = Instant::now();
        f();
        GROUP.fetch_add(start.elapsed().as_nanos() as u64, Relaxed);
        BATCHES.fetch_add(1, Relaxed);
        ACTIVE.set(false);
    }
}

pub(crate) fn task(f: impl FnOnce()) {
    let nested = ACTIVE.replace(true);
    let mode = MODE.load(Relaxed);
    if mode == 0 {
        f();
    } else if WORKER_ACTIVE.replace(true) {
        f();
        let mut w = WORK.get();
        w[3] += 1;
        WORK.set(w);
    } else {
        let cpu = if mode == 2 { cpu_ns() } else { 0 };
        let start = Instant::now();
        f();
        let elapsed = start.elapsed();
        let used = if mode == 2 { cpu_ns() - cpu } else { 0 };
        let mut w = WORK.get();
        w[0] += elapsed.as_nanos() as u64;
        w[1] += used;
        w[2] += 1;
        WORK.set(w);
        WORKER_ACTIVE.set(false);
    }
    ACTIVE.set(nested);
}

thread_local! {
    // Distinct from ACTIVE so that the coordinating worker's first task
    // inside the top-level group opens a measured interval too.
    static WORKER_ACTIVE: Cell<bool> = const { Cell::new(false) };
}

pub(crate) fn end(start: Instant) {
    TOTAL.store(start.elapsed().as_nanos() as u64, Relaxed);
}

pub fn worker() -> [u64; 4] {
    WORK.replace([0; 4])
}

pub fn overhead() -> [u64; 4] {
    for _ in 0..4096 {
        task(|| std::hint::black_box(()));
    }
    worker()
}

pub fn take() -> [u64; 3] {
    [
        TOTAL.swap(0, Relaxed),
        GROUP.swap(0, Relaxed),
        BATCHES.swap(0, Relaxed),
    ]
}
