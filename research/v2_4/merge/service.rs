//! Timing and Callgrind cuts on a different build from shape.rs.
//! A single worker makes nested outermost intervals directly additive.
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::time::Instant;

extern "C" {
    fn cfar_boundary(name: *const u8, len: usize);
}

fn mark(name: &str) {
    // SAFETY: markers.c immediately copies name.len() bytes and retains no pointers.
    unsafe { cfar_boundary(name.as_ptr(), name.len()) };
}

static ACTIVE: AtomicBool = AtomicBool::new(false);
static NESTED: AtomicBool = AtomicBool::new(false);
static GROUP_NS: AtomicU64 = AtomicU64::new(0);
static GROUPS: AtomicU64 = AtomicU64::new(0);
static TOTAL_NS: AtomicU64 = AtomicU64::new(0);

pub(crate) fn begin() -> Instant {
    assert_eq!(rayon::current_num_threads(), 1);
    GROUP_NS.store(0, Relaxed);
    GROUPS.store(0, Relaxed);
    ACTIVE.store(true, Relaxed);
    mark("");
    Instant::now()
}

pub(crate) fn group(f: impl FnOnce()) {
    if !ACTIVE.load(Relaxed) || NESTED.swap(true, Relaxed) {
        f();
        return;
    }
    mark("serial");
    let start = Instant::now();
    f();
    let elapsed = start.elapsed();
    mark("property");
    GROUP_NS.fetch_add(elapsed.as_nanos() as u64, Relaxed);
    GROUPS.fetch_add(1, Relaxed);
    NESTED.store(false, Relaxed);
}

pub(crate) fn end(start: Instant) {
    TOTAL_NS.store(start.elapsed().as_nanos() as u64, Relaxed);
    mark("end");
    mark("");
    ACTIVE.store(false, Relaxed);
}

pub fn sample() -> [u64; 3] {
    [
        TOTAL_NS.swap(0, Relaxed),
        GROUP_NS.load(Relaxed),
        GROUPS.load(Relaxed),
    ]
}
