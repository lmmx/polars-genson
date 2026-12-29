"""Add one independent scanner example in a disposable release worktree."""

import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parents[2] / "v2_3"))
from build import patch


def build():
    target = Path(os.environ["CARGO_TARGET_DIR"]).resolve()
    target.mkdir(exist_ok=True, parents=True)
    with tempfile.TemporaryDirectory(dir=target) as tmp:
        tree = Path(tmp) / "release"
        subprocess.run(
            ["git", "worktree", "add", "--detach", tree, patch.BASE_COMMIT],
            cwd=HERE,
            check=True,
        )
        try:
            core = tree / "genson-core"
            shutil.copyfile(HERE / "scan.rs", core / "examples/scan27.rs")
            subprocess.run(
                [
                    "cargo",
                    "build",
                    "--release",
                    "--locked",
                    "--example",
                    "scan27",
                    "--target-dir",
                    target,
                    "--manifest-path",
                    core / "Cargo.toml",
                    "--features",
                    "avro,parquet",
                ],
                check=True,
            )
        finally:
            subprocess.run(
                ["git", "worktree", "remove", "--force", tree], cwd=HERE, check=True
            )


if __name__ == "__main__":
    build()
