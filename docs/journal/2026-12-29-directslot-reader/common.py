"""Build sensitivity diagnostic. Compile every subject with the original manifest."""
from hashlib import sha256
import os
from pathlib import Path
import shutil
import subprocess
import sys

from probe import build, ENV, S1, HOLD


def compile_at_common_path(base, revision, kind):
    sha = build.git("rev-parse", "--verify", revision + "^{commit}").decode().strip()
    root = base / sha[:8]
    if not root.exists():
        build.prepare(base, sha)
        (root / "genson-core/Cargo.toml").write_bytes(build.git("show", sha + ":genson-core/Cargo.toml"))
    for relative in ("Cargo.toml", "Cargo.lock", "genson-core/Cargo.toml",
                     "genson-core/src/tape.rs", "genson-core/src/genson_rs/summary.rs"):
        assert (root / relative).read_bytes() == build.git("show", sha + ":" + relative)
    src = base / "current"
    target = base / "target"
    exe = base / f"{kind}-{sha[:8]}"
    assert not exe.exists() and not src.exists()
    flags = "avro,parquet" + (",alloc-stats" if kind == "alloc" else "")
    root.rename(src)
    try:
        # Same Cargo package ID and source path. Invalidate all instrumented
        # core source files even with a shared dependency cache.
        for path in (src / "genson-core/src").rglob("*.rs"):
            path.touch()
        result = subprocess.run(
            ["cargo", "build", "--locked", "--release", "-p", "genson-core",
             "--bin", "l1_window", "--features", flags],
            env=dict(ENV, CARGO_TARGET_DIR=str(target), CARGO_PROFILE_RELEASE_STRIP="none"),
            cwd=src, text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
        )
        (base / f"{exe.name}.log").write_text(result.stdout)
        result.check_returncode()
        line, = (line for line in result.stdout.splitlines() if "Compiling genson-core " in line)
        assert str(src / "genson-core") in line
        shutil.copy2(target / "release/l1_window", exe)
        print(sha, flags, sha256(exe.read_bytes()).hexdigest(), line.strip(), flush=True)
    finally:
        src.rename(root)


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Assertions required")
    folder = Path(sys.argv[1]).resolve()
    for mode in ("plain", "alloc"):
        for arm in (S1, HOLD, *sys.argv[2:]):
            compile_at_common_path(folder, arm, mode)
