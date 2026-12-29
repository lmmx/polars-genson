"""Compile the schedule probe in a disposable tree, pinned to the same release as T4."""

import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parents[1] / "v2_3"))
from build import edit, patch


def inject(tree):
    core = tree / "genson-core"
    src = core / "src"
    edit(core / "Cargo.toml", "[features]", "[features]\ncfar-schedule = []")
    shutil.copyfile(HERE / "events.rs", src / "schedule24.rs")
    with (src / "lib.rs").open("a") as out:
        out.write("\npub mod schedule24;\n")
    edit(
        src / "phase.rs",
        "                let result = f();",
        """                let t = crate::schedule24::begin();
                let result = f();
                crate::schedule24::finish(t, stringify!($name), 0, 0);""",
    )
    schema = src / "schema.rs"
    edit(
        schema,
        """            .par_chunks(block_len)
            .map(|rows| {
                let mut states = RowStates::new();
                let rows = rows""",
        """            .par_chunks(block_len)
            .enumerate()
            .map(|(i, block)| {
                let t = crate::schedule24::begin();
                let mut states = RowStates::new();
                let rows = block""",
    )
    edit(
        schema,
        "                Some((states, rows))",
        """                crate::schedule24::finish(t, "parse", i, block.len());
                Some((states, rows))""",
    )
    edit(
        schema,
        """        let mut forced: Vec<(Option<SchemaBuilder>, u64)> =
            distinct[new.clone()].par_iter().map(force).collect();""",
        """        let group = crate::schedule24::begin();
        let mut forced: Vec<(Option<SchemaBuilder>, u64)> =
            distinct[new.clone()].par_iter().enumerate().map(|(i,item)| {
                let t = crate::schedule24::begin();
                let value = force(item);
                crate::schedule24::finish(t, "force", new.start + i, 1);
                value
            }).collect();
        crate::schedule24::finish(group, "fork", new.start, new.len());""",
    )
    # Disposable control. Suppress just the two nested parallel equality scans.
    path = src / "schema/map_inference.rs"
    for left, pred in [
        ("values.collect::<Vec<_>>()", "|v| *v == first"),
        ("views", "|view| view.eq(&first)"),
    ]:
        edit(
            path,
            f"{left}.par_iter().all({pred})",
            f"""(if crate::schedule24::SERIAL_CHECK.load(std::sync::atomic::Ordering::Relaxed) {{
                {left}.iter().all({pred})
            }} else {{
                {left}.par_iter().all({pred})
            }})""",
        )
    frozen = (patch.RECORDER_DIR / "distill_driver.rs").read_text()
    cfg = frozen[
        frozen.index("fn config_for(") : frozen.index("fn fields_to_polars_spec(")
    ]
    (core / "examples/schedule24.rs").write_text(
        (HERE / "probe.rs").read_text() + "\n" + cfg
    )


def build(retire=False, wake=False):
    target = Path(os.environ.get("CARGO_TARGET_DIR", HERE / "target")).resolve()
    target.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=target) as tmp:
        tree = Path(tmp) / "release"
        subprocess.run(
            ["git", "worktree", "add", "--detach", tree, patch.BASE_COMMIT],
            cwd=HERE,
            check=True,
        )
        try:
            name = "retire" if retire else "schedule"
            if wake:
                name = "wake"
                shutil.copyfile(
                    HERE / "wake.rs", tree / "genson-core/examples/wake24.rs"
                )
                edit(
                    tree / "genson-core/Cargo.toml",
                    "[features]",
                    "[features]\ncfar-wake = []",
                )
            else:
                inject(tree)
            if retire:
                from build_retire import add_retire_events

                add_retire_events(tree / "genson-core")
            subprocess.run(
                [
                    "cargo",
                    "build",
                    "--release",
                    "--locked",
                    "--example",
                    name + "24",
                    "--target-dir",
                    target,
                    "--manifest-path",
                    tree / "genson-core/Cargo.toml",
                    "--features",
                    "avro,parquet,cfar-" + name,
                ],
                check=True,
            )
        finally:
            subprocess.run(
                ["git", "worktree", "remove", "--force", tree], cwd=HERE, check=True
            )


if __name__ == "__main__":
    build(wake="--wake" in sys.argv)
