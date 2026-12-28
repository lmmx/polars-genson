"""Build the same workload harness against untouched 7b97888 core sources."""

import os
import shutil
import subprocess
import tempfile
from pathlib import Path

from build import HERE, patch

STUB = """
mod dh {
    pub fn mark_enter(_: &str) {}
    pub fn mark_exit(_: &str) {}
    pub fn mark_win_enter() {}
    pub fn mark_win_exit() {}
    pub fn sched_active() -> bool { false }
    pub fn now_ns() -> u64 { unreachable!() }
    pub fn start_sched() { unreachable!() }
    pub fn stop_and_write_sched(_: &std::path::Path, _: usize, _: &[(&str, &str)]) { unreachable!() }
    pub fn marks_spec() -> String { unreachable!() }
    pub fn record_stage_span(_: &str, _: u64, _: u64, _: u64) { unreachable!() }
    pub fn record_task(_: &str, _: u32, _: u64, _: u64, _: u64) { unreachable!() }
}
"""


if __name__ == "__main__":
    target = Path(os.environ.get("CARGO_TARGET_DIR", HERE / "target")).resolve()
    target.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=target) as tmp:
        wt = Path(tmp) / "release"
        subprocess.run(
            ["git", "worktree", "add", "--detach", wt, patch.BASE_COMMIT], cwd=HERE, check=True
        )
        try:
            examples = wt / "genson-core/examples"
            shutil.copy2(patch.RECORDER_DIR / "kernel_trace.rs", examples)
            src = (patch.RECORDER_DIR / "distill_driver.rs").read_text()
            (examples / "bare_driver.rs").write_text(
                src.replace("use genson_core::distill_hook as dh;", STUB)
            )
            # Distinct Cargo unit fingerprints even with a shared target directory.
            manifest = wt / "genson-core/Cargo.toml"
            manifest.write_text(
                manifest.read_text().replace("[features]", "[features]\ncfar-bare = []")
            )
            subprocess.run(
                [
                    "cargo",
                    "build",
                    "--locked",
                    "--release",
                    "--manifest-path",
                    wt / "genson-core/Cargo.toml",
                    "--example",
                    "bare_driver",
                    "--features",
                    "avro,parquet,cfar-bare",
                    "--target-dir",
                    target,
                ],
                check=True,
            )
        finally:
            subprocess.run(["git", "worktree", "remove", "--force", wt], cwd=HERE, check=True)
