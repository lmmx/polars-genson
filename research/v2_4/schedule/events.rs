//! Independent window, group and task clock. Linux x86-64 only.
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering::Relaxed};
use std::sync::OnceLock;
use std::time::Instant;

pub static SERIAL_CHECK: AtomicBool = AtomicBool::new(false);
pub static CAPTURE: AtomicU8 = AtomicU8::new(0);

pub fn now() -> u64 {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    EPOCH.get_or_init(Instant::now).elapsed().as_nanos() as u64
}

#[repr(C)]
struct Timespec {
    sec: i64,
    nsec: i64,
}
extern "C" {
    fn clock_gettime(clock: i32, ts: *mut Timespec) -> i32;
}

fn cpu(clock: i32) -> u64 {
    let mut ts = Timespec { sec: 0, nsec: 0 };
    // SAFETY: On Linux x86-64, timespec has two signed, 64-bit fields.
    assert_eq!(unsafe { clock_gettime(clock, &mut ts) }, 0);
    (ts.sec * 1_000_000_000 + ts.nsec) as u64
}

pub fn process_cpu() -> u64 {
    cpu(2)
}

// stage or task, first item, count, wall start/end, thread CPU start/end.
// Thread identity is the enclosing vector index from ThreadPool::broadcast.
type Event = (&'static str, usize, usize, u64, u64, u64, u64);

thread_local! {
    static LOG: RefCell<Vec<Event>> = const { RefCell::new(Vec::new()) };
}

pub fn reserve(capacity: usize) {
    LOG.with(|log| log.borrow_mut().reserve(capacity));
}

pub fn take() -> Vec<Event> {
    LOG.with(|log| log.take())
}

pub fn begin() -> Option<(u64, u64)> {
    match CAPTURE.load(Relaxed) {
        0 => None,
        1 => Some((now(), 0)),
        _ => Some((now(), cpu(3))),
    }
}

pub fn finish(start: Option<(u64, u64)>, stage: &'static str, first: usize, count: usize) {
    if let Some((a, c)) = start {
        let d = if CAPTURE.load(Relaxed) == 2 {
            cpu(3)
        } else {
            0
        };
        let b = now();
        LOG.with(|log| {
            log.borrow_mut().push((stage, first, count, a, b, c, d));
        });
    }
}
