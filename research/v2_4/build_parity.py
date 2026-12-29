"""Emit full Arrow streams from an isolated parity build of the bare harness."""

import os
import shutil
import subprocess
from pathlib import Path
from tempfile import TemporaryDirectory

from common import HERE, check
from bare import STUB, patch

DUMP = """
                    if let Some(path) = std::env::var_os("CFAR_IPC") {
                        use arrow::datatypes::{Schema, Field};
                        use arrow::ipc::writer::StreamWriter;
                        use arrow::record_batch::RecordBatch;
                        let field = Field::new("value", conformed[0].data_type().clone(), true);
                        let schema = std::sync::Arc::new(Schema::new(vec![field]));
                        let mut stream = StreamWriter::try_new(
                            std::fs::File::create_new(path).unwrap(), schema.as_ref()).unwrap();
                        for c in &conformed {
                            let batch = RecordBatch::try_new(schema.clone(), vec![c.clone()]).unwrap();
                            stream.write(&batch).unwrap();
                        }
                        stream.finish().unwrap();
                    }
"""


def main():
    target = Path(os.environ.get("CARGO_TARGET_DIR", HERE / "target")).resolve()
    target.mkdir(parents=True, exist_ok=True)
    with TemporaryDirectory(dir=target) as tmp:
        wt = Path(tmp) / "release"
        subprocess.run(
            ["git", "worktree", "add", "--detach", wt, patch.BASE_COMMIT],
            cwd=HERE,
            check=True,
        )
        try:
            core = wt / "genson-core"
            shutil.copy2(patch.RECORDER_DIR / "kernel_trace.rs", core / "examples")
            src = (patch.RECORDER_DIR / "distill_driver.rs").read_text()
            marker = "if do_hash && is_last {"
            check(src.count(marker) == 2, "parity windows")
            (core / "examples/full_parity.rs").write_text(
                src.replace("use genson_core::distill_hook as dh;", STUB).replace(
                    marker, marker + DUMP
                )
            )
            manifest = core / "Cargo.toml"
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
                    manifest,
                    "--example",
                    "full_parity",
                    "--features",
                    "avro,parquet,cfar-bare",
                    "--target-dir",
                    target,
                ],
                check=True,
            )
        finally:
            subprocess.run(
                ["git", "worktree", "remove", "--force", wt], cwd=HERE, check=True
            )


if __name__ == "__main__":
    main()
