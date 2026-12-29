"""Balanced matched-duration and fixed-operation scans without input data."""

import json
import os
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "noise"))
from placebo import digest, load, save

EXE = Path(os.environ.get("CARGO_TARGET_DIR", "target")) / "release/examples/scan27"
RAW = HERE / "scans.json.gz"


def design():
    return [(p, r) for r in range(12) for p in ([1, 2, 4] if r % 2 == 0 else [4, 2, 1])]


def collect():
    records = []
    for p, r in design():
        env = dict(os.environ, RAYON_NUM_THREADS=str(p), MIMALLOC_PURGE_DELAY="-1")
        env.pop("GENSON_PARALLEL", None)
        records.append(
            json.loads(subprocess.check_output([EXE, str(p), str(r)], env=env))
        )
    save(
        RAW, {"source": digest(HERE / "scan.rs"), "probe": digest(EXE), "runs": records}
    )


if __name__ == "__main__":
    if len(sys.argv) > 1 and sys.argv[1] == "collect":
        collect()
    print(len(load(RAW)["runs"]), "processes")
