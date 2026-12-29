"""One dev-profile accounting sample per process. Requires replay.py's inputs and Linux."""

import csv
import os
from pathlib import Path
import shutil
import subprocess
import sys

from audit import CLOSURE, CODE, S1, STREAM, git


def build(base, sha):
    # Instrument disposable trees only. Keep the original release and CI configuration.
    root = base / ("smoke-" + sha[:8])
    root.mkdir()
    files = ["Cargo.lock", "Cargo.toml", "genson-core", "polars-jsonschema-bridge",
             "genson-cli", "polars-genson-py", "vendor"]
    subprocess.run(["tar", "-x", "-C", root], input=git("archive", sha, *files), check=True)
    consumer = git("show", f"{CLOSURE}:genson-core/src/exact_ir/consumer.rs").decode()
    tracker = consumer[consumer.index("#[derive(Default)]\nstruct DropTracker"):consumer.index("fn finalize_dag_pipeline(")]
    src = root / "genson-core/src"
    schema = src / "schema.rs"
    text = schema.read_text()
    assert text.count("rayon::spawn(move || drop(builder));") == 2
    text = text.replace("rayon::spawn(move || drop(builder));", "tracker().spawn_drop(builder);")
    text = text.replace("rayon::spawn(move || drop(summary));", "tracker().spawn_drop(summary);")
    text = text.replace("let summary = summary?;", "let summary = summary?; FAST.store(true, Relaxed);")
    text = text.replace("            drop(summary);", """
            let before = std::time::Instant::now();
            drop(summary);
            tracker().state.lock().unwrap().1 += before.elapsed().as_secs_f64() * 1000.;""")
    schema.write_text(text + tracker + """
use std::sync::atomic::Ordering::Relaxed;
static FAST: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
fn tracker() -> &'static std::sync::Arc<DropTracker> {
    static T: std::sync::OnceLock<std::sync::Arc<DropTracker>> = std::sync::OnceLock::new();
    T.get_or_init(Default::default)
}
pub fn drain() -> (bool, f64, f64) {
    let (work, drain) = tracker().drain();
    (FAST.load(Relaxed), work, drain)
}
""")
    # Only reset peak at the start of the call. Count allocations outside stages too.
    phase = src / "phase.rs"
    text = phase.read_text().replace("pub use stats::{", "pub use stats::{lifetime,")
    text = text.replace("PEAK.store(LIVE.load(Relaxed), Relaxed);", "")
    phase.write_text(text.replace("    pub(super) fn enter()", """
    pub fn lifetime(start: bool) -> (u64, u64, u64) {
        if start { PEAK.store(LIVE.load(Relaxed), Relaxed); }
        (ALLOCS.load(Relaxed), BYTES.load(Relaxed), PEAK.load(Relaxed))
    }
    pub(super) fn enter()"""))
    call = ("schema::infer_json_schema_from_strings(&rows, cfg).unwrap().schema" if sha == STREAM
            else "schema::infer_json_schema_only(&rows, cfg).unwrap()")
    driver = Path(__file__).with_name("lifetime.rs").read_text()
    (root / "genson-core/examples/lifetime.rs").write_text(driver.replace("CALL", call))
    # Distinct Cargo fingerprints for the archived crates sharing a target directory.
    manifest = root / "genson-core/Cargo.toml"
    manifest.write_text(manifest.read_text().replace(
        "alloc-stats = []", f'alloc-stats = ["probe{sha[:8]}"]\nprobe{sha[:8]} = []'))
    target = Path(os.environ.get("CARGO_TARGET_DIR", base / "target")).resolve()
    subprocess.run(["cargo", "build", "--locked", "-p", "genson-core", "--example", "lifetime",
                    "--features", "avro,parquet,alloc-stats"], cwd=root, check=True,
                   env=dict(os.environ, CARGO_TARGET_DIR=str(target)))
    exe = base / ("probe-" + sha[:8])
    shutil.copy2(target / "debug/examples/lifetime", exe)
    return exe


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Run with assertions enabled")
    base = Path(sys.argv[1]).resolve()
    arms = [STREAM, S1, CODE]
    bins = {sha: build(base, sha) for sha in arms}
    with (base / "inputs.tsv").open() as inputs, (base / "smoke.tsv").open("x") as out:
        print("workload", "threads", "commit", "in_place", "return_wall_ms", "full_wall_ms",
              "drop_work_ms", "drop_drain_ms", "total_allocs", "total_alloc_mb", "peak_live_mb",
              "peak_rss_mb", "avro_hash", sep="\t", file=out)
        for i, (path, threads, _, avro, _, fallback) in enumerate(csv.reader(inputs, delimiter="\t")):
            for sha in arms[i % 3:] + arms[:i % 3]:
                env = dict(os.environ, GENSON_IN_PLACE="1")
                result = subprocess.check_output([bins[sha], path, threads], env=env, text=True)
                row = result.strip().split("\t")
                assert row[-1] == avro and float(row[2]) >= float(row[1]) > 0, (sha, path, threads)
                if sha == CODE:
                    assert (row[0] == "false") == (fallback == "1"), (path, threads)
                print(Path(path).stem, threads, sha[:8], *row, sep="\t", file=out, flush=True)
