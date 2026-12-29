"""Build the two M2 paired A/B binaries (m2_pair_bare, m2_pair_sync_bare) from pinned 7b97888."""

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
from build_m1 import apply_sync_drop  # noqa: E402


def build():
    target = Path(os.environ["CARGO_TARGET_DIR"]).resolve()
    target.mkdir(parents=True, exist_ok=True)
    orig = (patch.RECORDER_DIR / "distill_driver.rs").read_text()
    shared = orig[orig.index("fn load_rows(") : orig.index("fn fields_to_polars_spec(")]

    for name, sync in (("m2_pair_bare", False), ("m2_pair_sync_bare", True)):
        print(f"=== Building {name} ===", flush=True)
        with tempfile.TemporaryDirectory(dir=target) as folder:
            tree = Path(folder) / "release"
            subprocess.run(
                ["git", "worktree", "add", "--detach", tree, patch.BASE_COMMIT],
                cwd=HERE,
                check=True,
            )
            try:
                core = tree / "genson-core"
                examples = core / "examples"
                manifest = core / "Cargo.toml"
                edit(manifest, "[features]", "[features]\ncfar-m2-pair = []")
                shutil.copyfile(HERE / "m1_obs.rs", examples / "m1_obs.rs")
                if sync:
                    apply_sync_drop(core / "src", runtime_flag=False)
                (examples / f"{name}.rs").write_text(
                    (HERE / "m2_pair_driver.rs").read_text() + "\n" + shared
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
                        "avro,parquet,cfar-m2-pair",
                    ],
                    check=True,
                )
            finally:
                subprocess.run(
                    ["git", "worktree", "remove", "--force", tree],
                    cwd=HERE,
                    check=True,
                )


if __name__ == "__main__":
    build()
