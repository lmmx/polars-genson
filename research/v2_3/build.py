"""Build a disposable recorder from the original release, never the checkout."""

import os
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "distillate" / "recorder"))
import patch


def edit(path, old, new):
    src = path.read_text()
    if src.count(old) != 1:
        raise ValueError(f"expected exactly one {old!r} in {path}")
    path.write_text(src.replace(old, new))


def instrument(tree):
    src = tree / "genson-core/src"
    hook = src / "distill_hook.rs"
    with hook.open("a") as out:
        out.write("""
extern "C" { fn cfar_boundary(stage: *const u8, len: usize); }
fn boundary(stage: &str) {
    // SAFETY: synchronous call copies exactly len bytes from this live slice.
    unsafe { cfar_boundary(stage.as_ptr(), stage.len()) };
}
static ENTER: AtomicU64 = AtomicU64::new(0);
static EXIT: AtomicU64 = AtomicU64::new(0);
""")
    edit(
        hook,
        "pub fn mark_win_enter() {",
        """pub fn mark_win_enter() {
    if sched_active() { ENTER.store(now_ns(), Ordering::Relaxed); }
    boundary("");""",
    )
    edit(
        hook,
        "pub fn mark_win_exit() {",
        """pub fn mark_win_exit() {
    boundary("end");
    boundary("");
    if sched_active() { EXIT.store(now_ns(), Ordering::Relaxed); }""",
    )
    edit(
        hook,
        "pub fn mark_enter(name: &str) {",
        """pub fn mark_enter(name: &str) {
    boundary("glue");""",
    )
    edit(
        hook,
        "pub fn mark_exit(_name: &str) {",
        """pub fn mark_exit(name: &str) {
    boundary(name);""",
    )
    edit(
        hook,
        'writeln!(hdr, "sched 1").unwrap();',
        """writeln!(hdr, "sched 1").unwrap();
    writeln!(hdr, "meta enter_ns {}", ENTER.load(Ordering::Relaxed)).unwrap();
    writeln!(hdr, "meta exit_ns {}", EXIT.load(Ordering::Relaxed)).unwrap();""",
    )
    edit(hook, ".unwrap_or(0) as u8", '.expect("unknown stage") as u8')

    # Include ordered dedup and the chunk vector in the same serial merge.
    schema = src / "schema.rs"
    edit(
        schema,
        "    let chunk_size = config.max_builders.unwrap_or(json_strings.len()).max(1);",
        """    let processed_count = crate::phase::merge(|| {
    let chunk_size = config.max_builders.unwrap_or(json_strings.len()).max(1);""",
    )
    edit(
        schema,
        "    crate::phase::merge(|| builder.add_interned_row_chunks(chunks, config.schema_uri.as_deref()));",
        """    builder.add_interned_row_chunks(chunks, config.schema_uri.as_deref());
    processed_count
    });""",
    )
    extract = src / "extract.rs"
    edit(
        extract,
        """        .par_chunks(chunk)
        .map(|rows| {""",
        """        .par_chunks(chunk)
        .enumerate()
        .map(|(tid, rows)| {
            let active = crate::distill_hook::sched_active();
            let start = if active { crate::distill_hook::now_ns() } else { 0 };""",
    )
    edit(
        extract,
        "            Ok((slim, lookup, unscanned))",
        """            if active {
                let end = crate::distill_hook::now_ns();
                let bytes = rows.iter().flatten().map(|s| s.as_ref().len() as u64).sum();
                crate::distill_hook::record_task("extract", tid as u32, start, end, bytes);
            }
            Ok((slim, lookup, unscanned))""",
    )


def main():
    # patch.main resets existing worktrees. Only ever give it a new path.
    target = Path(os.environ.get("CARGO_TARGET_DIR", HERE / "target")).resolve()
    target.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=target) as tmp:
        patch.WT = Path(tmp) / "release"
        patch.main()
        try:
            instrument(patch.WT)
            obj = Path(tmp) / "markers.o"
            subprocess.run(["cc", "-O2", "-c", HERE / "markers.c", "-o", obj], check=True)
            subprocess.run(
                [
                    "cargo",
                    "rustc",
                    "--locked",
                    "--release",
                    "--manifest-path",
                    patch.WT / "genson-core/Cargo.toml",
                    "--example",
                    "distill_driver",
                    "--features",
                    "avro,parquet",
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
            subprocess.run(["git", "worktree", "remove", "--force", patch.WT], cwd=HERE, check=True)


if __name__ == "__main__":
    main()
