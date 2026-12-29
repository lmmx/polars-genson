"""Add a conditional execution order to the pinned disposable bare harness."""

import os
import shutil
import subprocess
import sys
from pathlib import Path
from tempfile import TemporaryDirectory

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parents[2] / "v2_3"))
from bare import STUB, patch
from build import edit


def build():
    target = Path(os.environ["CARGO_TARGET_DIR"]).resolve()
    with TemporaryDirectory(dir=target) as tmp:
        tree = Path(tmp) / "release"
        subprocess.run(
            ["git", "worktree", "add", "--detach", tree, patch.BASE_COMMIT],
            cwd=HERE,
            check=True,
        )
        try:
            core = tree / "genson-core"
            examples = core / "examples"
            shutil.copyfile(
                patch.RECORDER_DIR / "kernel_trace.rs", examples / "kernel_trace.rs"
            )
            h = examples / "matched27.rs"
            h.write_text(
                (patch.RECORDER_DIR / "distill_driver.rs").read_text()
                + "\n"
                + (HERE / "pair.rs").read_text()
            )
            edit(h, "use genson_core::distill_hook as dh;", STUB)
            edit(
                h,
                '        Some("infer") => run_infer(&args),',
                '        Some("matched") => run_matched(&args),\n        Some("infer") => run_infer(&args),',
            )
            edit(core / "Cargo.toml", "[features]", "[features]\ncfar-pair = []")
            subprocess.run(
                [
                    "cargo",
                    "build",
                    "--locked",
                    "--release",
                    "--manifest-path",
                    core / "Cargo.toml",
                    "--example",
                    "matched27",
                    "--features",
                    "avro,parquet,cfar-pair",
                    "--target-dir",
                    target,
                ],
                check=True,
            )
        finally:
            subprocess.run(
                ["git", "worktree", "remove", "--force", tree], cwd=HERE, check=True
            )


if __name__ == "__main__":
    build()
