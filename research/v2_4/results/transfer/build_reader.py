"""Control-only intervention. Vary the number of ranges independently of P."""

import shutil
from shared import BARE
from build_inventory import patch, extend
from merge.build_census import build, edit, after, append

INTERVENTION = BARE.with_name("reader_intervention")


def alter(src):
    patch.WT = src.parents[1]
    patch.main()
    extend(patch.WT)
    parquet = src / "parquet.rs"
    edit(
        parquet,
        "let ranges = split_rows(metadata.metadata(), leaf, parts);",
        """let want: usize = std::env::var("READER_CONTROL").unwrap().parse().unwrap();
    assert!(want > 0 && want <= 16 && parts > 0);
    let ranges = split_rows(metadata.metadata(), leaf, want);""",
    )
    after(
        parquet,
        "let read = |rows: Option<Range<usize>>| -> Result<Vec<ArrayRef>, String> {",
        """        let active = crate::distill_hook::sched_active();
        let t0 = if active {crate::distill_hook::now_ns()} else {0};""",
    )
    edit(
        parquet,
        "        reader\n            .map(|batch| {",
        """        let t1 = if active {crate::distill_hook::now_ns()} else {0};
        let output = reader
            .map(|batch| {""",
    )
    edit(
        parquet,
        "            .collect()\n    };\n    let parts: Vec<Result<Vec<ArrayRef>, String>>",
        """            .collect();
        if active {crate::distill_hook::account(t1-t0,crate::distill_hook::now_ns()-t1);}
        output
    };
    let parts: Vec<Result<Vec<ArrayRef>, String>>""",
    )
    hook = src / "distill_hook.rs"
    append(
        hook,
        """
static PREP_NS: AtomicU64 = AtomicU64::new(0);
static BODY_NS: AtomicU64 = AtomicU64::new(0);
static ACTUAL: AtomicU64 = AtomicU64::new(0);
pub fn account(prep: u64, body: u64) {
    PREP_NS.fetch_add(prep, Ordering::Relaxed);
    BODY_NS.fetch_add(body, Ordering::Relaxed);
    ACTUAL.fetch_add(1, Ordering::Relaxed);
}""",
    )
    after(
        hook,
        'writeln!(hdr, "sched 1").unwrap();',
        """
    writeln!(hdr, "meta prep {}", PREP_NS.load(Ordering::Relaxed)).unwrap();
    writeln!(hdr, "meta body {}", BODY_NS.load(Ordering::Relaxed)).unwrap();
    writeln!(hdr, "meta readers {}", ACTUAL.load(Ordering::Relaxed)).unwrap();""",
    )


def example(path):
    shutil.copyfile(path.with_name("inventory_driver.rs"), path)


if __name__ == "__main__":
    build(alter, INTERVENTION.name, example, markers=True)
