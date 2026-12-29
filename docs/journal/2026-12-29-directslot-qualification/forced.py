"""Build untimed parity probes for the original uncapped forced sitelinks test."""

import os
from pathlib import Path
import shutil
import subprocess
import sys

from build import S1, L1

base = Path(sys.argv[1]).resolve()
for sha in (S1, L1):
    root = base / sha[:8]
    src = (root / "genson-core/src/bin/l1_window.rs").read_text()
    # The benchmark config caps builders at 100. The original forced-map test
    # leaves the field at its default. Preserve the separate claims cap.
    start = src.index('"sitelinks_forced" => {')
    cap = "cfg.max_builders = Some(100);"
    assert src.count(cap) == 2 and src[start:].count(cap) == 1
    src = src[:start] + src[start:].replace(cap, "assert!(cfg.max_builders.is_none());")
    path = root / "genson-core/examples/forced_check.rs"
    path.write_text(src)
    target = Path(os.environ.get("CARGO_TARGET_DIR", base / "target")).resolve()
    subprocess.run(
        [
            "cargo",
            "build",
            "--locked",
            "-p",
            "genson-core",
            "--example",
            "forced_check",
            "--features",
            "avro,parquet,probe" + sha[:8],
        ],
        env=dict(os.environ, CARGO_TARGET_DIR=str(target)),
        cwd=root,
        check=True,
    )
    shutil.copy2(target / "debug/examples/forced_check", base / ("forced-" + sha[:8]))
