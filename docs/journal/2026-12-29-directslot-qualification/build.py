"""Build matched disposable probes for the two immutable revisions, from repo root."""

import os
from pathlib import Path
import shutil
import subprocess
import sys

S1 = "43610e9329c902dcc310bcc578c5e960a3cf8623"
L1 = "28400ee2314474b82be7bc607ce72c06212f94ac"
IR = "c033a83072bc3988013b69c4d5ecc243172501ac"
CODE = "c794551d4c54b9da58cde74e8719993f6ea32fd1"
HERE = Path(__file__).resolve().parent


def git(*args):
    return subprocess.check_output(["git", *args])


def prepare(base, sha):
    root = base / sha[:8]
    root.mkdir()
    files = [
        "Cargo.lock",
        "Cargo.toml",
        "genson-core",
        "polars-jsonschema-bridge",
        "genson-cli",
        "polars-genson-py",
        "vendor",
    ]
    subprocess.run(["tar", "-x", "-C", root], input=git("archive", sha, *files), check=True)
    consumer = git("show", f"{IR}:genson-core/src/exact_ir/consumer.rs").decode()
    tracker = consumer[
        consumer.index("#[derive(Default)]\nstruct DropTracker") : consumer.index(
            "fn finalize_dag_pipeline("
        )
    ]
    # Clear work for the next call after all scheduled drops have completed.
    tracker = tracker.replace("let st = self.state", "let mut st = self.state")
    tracker = tracker.replace("return (st.1,", "return (std::mem::take(&mut st.1),")
    src = root / "genson-core/src"
    schema = src / "schema.rs"
    text = schema.read_text()
    assert text.count("rayon::spawn(move || drop(builder));") == 2
    text = text.replace("rayon::spawn(move || drop(builder));", "tracker().spawn_drop(builder);")
    text = text.replace("rayon::spawn(move || drop(summary));", "tracker().spawn_drop(summary);")
    dispatch = "if let Some(schema) = infer_in_place(json_strings, &config) {"
    assert text.count(dispatch) == 1
    text = text.replace(dispatch, dispatch + "\n            FAST.store(true, Relaxed);")
    text = text.replace(
        "            drop(summary);",
        """
            let before = std::time::Instant::now();
            drop(summary);
            tracker().state.lock().unwrap().1 += before.elapsed().as_secs_f64() * 1000.;""",
    )
    schema.write_text(
        text
        + tracker
        + """
use std::sync::atomic::Ordering::Relaxed;
static FAST: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
fn tracker() -> &'static std::sync::Arc<DropTracker> {
    static T: std::sync::OnceLock<std::sync::Arc<DropTracker>> = std::sync::OnceLock::new();
    T.get_or_init(Default::default)
}
pub fn drain() -> (bool, f64, f64) {
    let (work, drain) = tracker().drain();
    (FAST.swap(false, Relaxed), work, drain)
}
"""
    )
    phase = src / "phase.rs"
    text = phase.read_text().replace("pub use stats::{", "pub use stats::{lifetime,")
    text = text.replace("PEAK.store(LIVE.load(Relaxed), Relaxed);", "")
    phase.write_text(
        text.replace(
            "    pub(super) fn enter()",
            """
    pub fn lifetime(start: bool) -> (u64, u64, u64) {
        if start { PEAK.store(LIVE.load(Relaxed), Relaxed); }
        (ALLOCS.load(Relaxed), BYTES.load(Relaxed), PEAK.load(Relaxed))
    }
    pub(super) fn enter()""",
        )
    )
    original = git("show", f"{IR}:genson-core/examples/ir_e2e_bench.rs").decode()
    functions = original[original.index("fn load_rows") : original.index("fn percentile")]
    driver = (HERE / "window.rs").read_text().replace("// INPUT_HELPERS", functions)
    (src / "bin").mkdir(exist_ok=True)
    (src / "bin/l1_window.rs").write_text(driver)
    # Distinct package fingerprints with shared dependencies.
    manifest = root / "genson-core/Cargo.toml"
    manifest.write_text(
        manifest.read_text().replace("alloc-stats = []", f"alloc-stats = []\nprobe{sha[:8]} = []")
    )
    return root


if __name__ == "__main__":
    base = Path(sys.argv[1]).resolve()
    git("diff", "--exit-code", CODE, L1, "--", "genson-core", "Cargo.toml", "Cargo.lock")
    trees = {sha: prepare(base, sha) for sha in (S1, L1)}
    for kind in ("plain", "alloc"):
        for sha, root in trees.items():
            flags = "avro,parquet,probe" + sha[:8] + (",alloc-stats" if kind == "alloc" else "")
            subprocess.run(
                [
                    "cargo",
                    "build",
                    "--locked",
                    "--release",
                    "-p",
                    "genson-core",
                    "--bin",
                    "l1_window",
                    "--features",
                    flags,
                ],
                env=dict(
                    os.environ, CARGO_TARGET_DIR=str(base / "target"), CARGO_PROFILE_RELEASE_STRIP="none"
                ),
                cwd=root,
                check=True,
            )
            exe = base / f"{kind}-{sha[:8]}"
            shutil.copy2(base / "target/release/l1_window", exe)
            print("READY", exe, flush=True)
