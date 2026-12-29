"""Isolate the two ordered sections around the physical reader fork."""

from shared import BARE
from build_inventory import patch, extend
from merge.build_census import build, edit, after, append
from build_reader import example

BOUNDARY = BARE.with_name("reader_boundary")


def instrument(src):
    patch.WT = src.parents[1]
    patch.main()
    extend(patch.WT)
    path = src / "parquet.rs"
    after(
        path,
        "    parts: usize,\n) -> Result<StringColumn, String> {",
        """
    let active = crate::distill_hook::sched_active();
    let t0 = if active {crate::distill_hook::now_ns()} else {0};""",
    )
    line = "    let parts: Vec<Result<Vec<ArrayRef>, String>> = match ranges {"
    edit(
        path,
        line,
        "    let t1 = if active {crate::distill_hook::now_ns()} else {0};\n" + line,
    )
    line = "    // The error reported is the first in row order, as one reader would have met it"
    edit(
        path,
        line,
        "    let t2 = if active {crate::distill_hook::now_ns()} else {0};\n" + line,
    )
    line = "    Ok(StringColumn { arrays })"
    edit(
        path,
        line,
        "    if active {crate::distill_hook::ordered(t1-t0,crate::distill_hook::now_ns()-t2);}\n"
        + line,
    )
    hook = src / "distill_hook.rs"
    append(
        hook,
        """
static PLAN: AtomicU64 = AtomicU64::new(0);
static FINISH: AtomicU64 = AtomicU64::new(0);
pub fn ordered(before: u64, after: u64) {
    assert_eq!(PLAN.swap(before, Ordering::Relaxed),0);
    assert_eq!(FINISH.swap(after, Ordering::Relaxed),0);
}""",
    )
    after(
        hook,
        'writeln!(hdr, "sched 1").unwrap();',
        """
    writeln!(hdr, "meta plan {}", PLAN.load(Ordering::Relaxed)).unwrap();
    writeln!(hdr, "meta finish {}", FINISH.load(Ordering::Relaxed)).unwrap();""",
    )


if __name__ == "__main__":
    build(instrument, BOUNDARY.name, example, markers=True)
