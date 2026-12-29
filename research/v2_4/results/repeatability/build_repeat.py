"""Build the A/A harness twice in a temporary checkout of the pinned core."""

import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
SCHEDULE = HERE.parents[1] / "schedule"
sys.path.insert(0, str(SCHEDULE))
from build_probe import edit, inject, patch


def build():
    target = Path(os.environ["CARGO_TARGET_DIR"]).resolve()
    target.mkdir(parents=True, exist_ok=True)
    orig = (patch.RECORDER_DIR / "distill_driver.rs").read_text()
    shared = orig[orig.index("fn load_rows(") : orig.index("fn fields_to_polars_spec(")]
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
            edit(
                manifest, "[features]", "[features]\ncfar-repeat = []\ncfar-traced = []"
            )
            shutil.copyfile(SCHEDULE / "events.rs", examples / "aa_obs.rs")
            for label in ("repeat", "traced"):
                features = ["avro", "parquet", "cfar-" + label]
                if label == "traced":
                    # The checked-in library is never edited. The dry clock hooks
                    # use the original parallel path (SERIAL_CHECK always false).
                    inject(tree)
                    features.append("cfar-schedule")
                binary = f"aa_{label}"
                (examples / f"{binary}.rs").write_text(
                    (HERE / "repeat.rs").read_text() + "\n" + shared
                )
                subprocess.run(
                    [
                        "cargo",
                        "build",
                        "--locked",
                        "--release",
                        "--example",
                        binary,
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


if __name__ == "__main__":
    build()
