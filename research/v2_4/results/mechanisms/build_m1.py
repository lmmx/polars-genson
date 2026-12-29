"""Build the 4 disposable M1 control binaries in temporary worktrees of pinned 7b97888.

Binaries built into $CARGO_TARGET_DIR/release/examples/:
  1. m1_bare      : unpatched genson-core (MiMalloc), zero library hooks
  2. m1_sync_bare : single-lever synchronous drop(builder) instead of rayon::spawn
  3. m1_sysalloc  : single-lever std::alloc::System instead of MiMalloc
  4. m1_traced    : unified diagnostic hooks + runtime CAPTURE, SYNC_DROP, DROP_MODE
"""

import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
SCHEDULE = HERE.parents[1] / "schedule"
sys.path.insert(0, str(SCHEDULE))
from build_probe import edit, patch  # noqa: E402


def apply_sync_drop(src: Path, runtime_flag: bool):
    schema = src / "schema.rs"
    old = "            rayon::spawn(move || drop(builder));"
    if runtime_flag:
        new = """            if crate::m1_obs::SYNC_DROP.load(std::sync::atomic::Ordering::Relaxed) {
                drop(builder);
            } else {
                rayon::spawn(move || drop(builder));
            }"""
    else:
        new = "            drop(builder);"
    text = schema.read_text()
    assert text.count(old) == 2, f"expected 2 rayon::spawn sites, found {text.count(old)}"
    schema.write_text(text.replace(old, new))


def apply_sysalloc(src: Path):
    mod = src / "genson_rs" / "mod.rs"
    edit(
        mod,
        """#[cfg(not(feature = "alloc-stats"))]
#[global_allocator]
static GLOBAL: MiMalloc = MiMalloc;""",
        """#[cfg(not(feature = "alloc-stats"))]
#[global_allocator]
static GLOBAL: std::alloc::System = std::alloc::System;""",
    )


def apply_m1_traced(tree: Path):
    core = tree / "genson-core"
    src = core / "src"
    shutil.copyfile(HERE / "m1_obs.rs", src / "m1_obs.rs")
    with (src / "lib.rs").open("a") as out:
        out.write("\npub mod m1_obs;\n")

    # Stage markers (same 6 enclosing stages as schedule/build_probe.py)
    edit(
        src / "phase.rs",
        "                let result = f();",
        """                let t = crate::m1_obs::begin();
                let result = f();
                crate::m1_obs::finish(t, stringify!($name), 0, 0);""",
    )

    # Per-task parse markers + owner tracking for matched-barrier DROP_MODE 1/2
    schema = src / "schema.rs"
    edit(
        schema,
        """    let blocks: Vec<(RowStates, Vec<RowState>)> = crate::phase::rows(|| {
        json_strings
            .par_chunks(block_len)
            .map(|rows| {
                let mut states = RowStates::new();
                let rows = rows
                    .iter()
                    .map(|row| states.row(row.as_ref(), ndjson, config.wrap_root.as_deref()))
                    .collect::<Result<Vec<_>, _>>()
                    .ok()?;
                Some((states, rows))
            })
            .collect::<Option<_>>()
    })?;""",
        """    let tagged: Vec<((RowStates, Vec<RowState>), usize)> = crate::phase::rows(|| {
        json_strings
            .par_chunks(block_len)
            .enumerate()
            .map(|(i, block)| {
                let t = crate::m1_obs::begin();
                let mut states = RowStates::new();
                let rows = block
                    .iter()
                    .map(|row| states.row(row.as_ref(), ndjson, config.wrap_root.as_deref()))
                    .collect::<Result<Vec<_>, _>>()
                    .ok()?;
                let owner = rayon::current_thread_index().unwrap_or(0);
                crate::m1_obs::finish(t, "parse", i, block.len());
                Some(((states, rows), owner))
            })
            .collect::<Option<_>>()
    })?;
    let (blocks, owners): (Vec<(RowStates, Vec<RowState>)>, Vec<usize>) =
        tagged.into_iter().unzip();""",
    )

    # Matched-barrier DROP_MODE after merge (0 = unmodified serial drop, 1 = local_bcast, 2 = remote_bcast)
    edit(
        schema,
        """    crate::phase::merge(|| builder.add_interned_row_chunks(chunks, config.schema_uri.as_deref()));
    profile!(config, "Interned merge took {:?}", t_merge.elapsed());
    Some(processed_count)""",
        """    crate::phase::merge(|| builder.add_interned_row_chunks(chunks, config.schema_uri.as_deref()));
    let dm = crate::m1_obs::DROP_MODE.load(std::sync::atomic::Ordering::Relaxed);
    if dm != 0 {
        let p = rayon::current_num_threads();
        let mut buckets: Vec<Vec<(RowStates, Vec<RowState>)>> =
            (0..p).map(|_| Vec::new()).collect();
        for (blk, owner) in blocks.into_iter().zip(owners.into_iter()) {
            let target = if dm == 1 { owner % p } else { (owner + 1) % p };
            buckets[target].push(blk);
        }
        let slots: Vec<std::sync::Mutex<Option<Vec<(RowStates, Vec<RowState>)>>>> =
            buckets.into_iter().map(|v| std::sync::Mutex::new(Some(v))).collect();
        rayon::broadcast(|ctx| {
            let mine = slots[ctx.index()].lock().unwrap().take();
            drop(mine);
        });
    }
    profile!(config, "Interned merge took {:?}", t_merge.elapsed());
    Some(processed_count)""",
    )

    # Runtime SYNC_DROP toggle for rayon::spawn(drop(builder))
    apply_sync_drop(src, runtime_flag=True)


def build_one(target: Path, shared: str, name: str):
    with tempfile.TemporaryDirectory(dir=target) as folder:
        tree = Path(folder) / "release"
        subprocess.run(
            ["git", "worktree", "add", "--detach", tree, patch.BASE_COMMIT],
            cwd=HERE,
            check=True,
        )
        try:
            core = tree / "genson-core"
            src = core / "src"
            examples = core / "examples"
            manifest = core / "Cargo.toml"
            edit(
                manifest,
                "[features]",
                "[features]\ncfar-m1-bare = []\ncfar-m1-traced = []",
            )
            features = ["avro", "parquet"]
            if name == "m1_bare":
                shutil.copyfile(HERE / "m1_obs.rs", examples / "m1_obs.rs")
                features.append("cfar-m1-bare")
            elif name == "m1_sync_bare":
                shutil.copyfile(HERE / "m1_obs.rs", examples / "m1_obs.rs")
                apply_sync_drop(src, runtime_flag=False)
                features.append("cfar-m1-bare")
            elif name == "m1_sysalloc":
                shutil.copyfile(HERE / "m1_obs.rs", examples / "m1_obs.rs")
                apply_sysalloc(src)
                features.append("cfar-m1-bare")
            elif name == "m1_traced":
                apply_m1_traced(tree)
                features.append("cfar-m1-traced")
            else:
                raise ValueError(name)

            (examples / f"{name}.rs").write_text(
                (HERE / "m1_driver.rs").read_text() + "\n" + shared
            )
            subprocess.run(
                [
                    "cargo",
                    "build",
                    "--locked",
                    "--release",
                    "--example",
                    name,
                    "--target-dir",
                    target,
                    "--manifest-path",
                    manifest,
                    "--features",
                    ",".join(features),
                ],
                check=True,
            )
        finally:
            subprocess.run(
                ["git", "worktree", "remove", "--force", tree],
                cwd=HERE,
                check=True,
            )


def build():
    target = Path(os.environ["CARGO_TARGET_DIR"]).resolve()
    target.mkdir(parents=True, exist_ok=True)
    orig = (patch.RECORDER_DIR / "distill_driver.rs").read_text()
    shared = orig[orig.index("fn load_rows(") : orig.index("fn fields_to_polars_spec(")]
    for name in ("m1_bare", "m1_sync_bare", "m1_sysalloc", "m1_traced"):
        print(f"=== Building {name} ===", flush=True)
        build_one(target, shared, name)


if __name__ == "__main__":
    build()
