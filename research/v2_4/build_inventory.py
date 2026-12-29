"""Extend the disposable recorder, keeping the original examples intact."""

import os
from pathlib import Path
import subprocess
import tempfile

from common import HERE, PRIOR, check
from build import patch, edit, instrument


def extend(tree):
    instrument(tree)
    core = tree / "genson-core"
    edit(core / "Cargo.toml", "[features]", "[features]\ncfar-inventory = []")
    hook = core / "src/distill_hook.rs"
    with hook.open("a") as out:
        out.write("""
static READ_PARTS: AtomicU64 = AtomicU64::new(u64::MAX);
pub fn plan(parts: u64) {
    if sched_active() { READ_PARTS.store(parts, Ordering::Relaxed); }
}
""")
    edit(
        hook,
        'writeln!(hdr, "sched 1").unwrap();',
        """writeln!(hdr, "sched 1").unwrap();
    writeln!(hdr, "meta read_parts {}", READ_PARTS.load(Ordering::Relaxed)).unwrap();""",
    )
    line = "let ranges = split_rows(metadata.metadata(), leaf, parts);"
    edit(
        core / "src/parquet.rs",
        line,
        line
        + """
    crate::distill_hook::plan(ranges.as_ref().map_or(0, |r| r.len()) as u64);""",
    )
    main = (core / "examples/distill_driver.rs").read_text()
    # The native span and instruction window must both end before raw_refs.
    # Keep an independent read-only counter window for the original physical
    # encoding. Limiting decode to a row does not limit the earlier read.
    start = 'dh::mark_exit("parquet_read");'
    end = 'if sa { dh::record_stage_span("parquet_read", tp0, dh::now_ns(), bytes_seen as u64); }'
    check(main.count(start) == main.count(end) == 2, "read boundaries")
    main = main.replace(end, "").replace(
        start,
        start
        + "\n                "
        + end.replace("bytes_seen as u64", "sc.len() as u64"),
    )
    (core / "examples/inventory_driver.rs").write_text(main)


def main():
    target = Path(os.environ.get("CARGO_TARGET_DIR", HERE / "target")).resolve()
    target.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=target) as tmp:
        patch.WT = Path(tmp) / "release"
        patch.main()
        try:
            extend(patch.WT)
            obj = Path(tmp) / "markers.o"
            subprocess.run(
                ["cc", "-O2", "-c", PRIOR / "markers.c", "-o", obj], check=True
            )
            subprocess.run(
                [
                    "cargo",
                    "rustc",
                    "--locked",
                    "--release",
                    "--manifest-path",
                    patch.WT / "genson-core/Cargo.toml",
                    "--example",
                    "inventory_driver",
                    "--features",
                    "avro,parquet,cfar-inventory",
                    "--target-dir",
                    target,
                    "--",
                    "-C",
                    "strip=none",
                    "-C",
                    f"link-arg={obj}",
                ],
                check=True,
            )
        finally:
            subprocess.run(
                ["git", "worktree", "remove", "--force", patch.WT], cwd=HERE, check=True
            )


if __name__ == "__main__":
    main()
