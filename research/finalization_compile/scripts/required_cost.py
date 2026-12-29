"""Isolate the required-key scratch ablation. Paths are the two binary directories."""

import json
import os
import re
import subprocess
import sys
import tempfile
from pathlib import Path

from lifetime import sha

main, trial = map(Path, sys.argv[1:])
for name in ["c1", "c1-alloc"]:
    assert sha(main / name) != sha(trial / name), (
        f"reused {name} binary, build in a separate target directory"
    )
env = {k: v for k, v in os.environ.items() if not k.startswith("GENSON_")}
env["RAYON_NUM_THREADS"] = "1"
for case in ["real_x1818_l26_def", "real_claims_pq", "syn_sc_claims"]:
    reference = None
    for arm, exe in [
        ("base", main / "base"),
        ("c1", main / "c1"),
        ("scratch", trial / "c1"),
    ]:
        args = [
            "--mode",
            "ladder" if arm == "base" else "cand_ladder",
            "--corpus",
            case,
        ]
        stats = json.loads(
            subprocess.check_output([str(exe) + "-alloc", *args], env=env)
        )
        receipt = stats["receipt"]
        hashes = [
            receipt[k]
            for k in (
                "json_schema_hash",
                "avro_schema_hash",
                "arrow_hash",
                "arrow_error",
            )
        ]
        if reference is None:
            reference = hashes
        assert hashes == reference
        stages = {r["stage"]: r for r in stats["allocs"]}
        with tempfile.TemporaryDirectory() as td:
            cg = Path(td) / "cg"
            out = json.loads(
                subprocess.check_output(
                    [
                        "valgrind",
                        "--quiet",
                        "--tool=callgrind",
                        "--collect-atstart=no",
                        "--toggle-collect=genson_core::finalise_probe::stage_f1_to_dag",
                        "--callgrind-out-file=" + str(cg),
                        exe,
                        *args,
                    ],
                    env=env,
                )
            )
            assert all(
                out["receipt"][k] == v
                for k, v in zip(
                    (
                        "json_schema_hash",
                        "avro_schema_hash",
                        "arrow_hash",
                        "arrow_error",
                    ),
                    hashes,
                )
            )
            raw = cg.read_text()
            ir = int(re.search(r"^summary: (\d+)", raw, re.MULTILINE)[1])
            assert ir > 10000 and "stage_f1_to_dag" in raw
        print(
            json.dumps(
                {
                    "case": case,
                    "arm": arm,
                    "hashes": hashes,
                    "f1_ir": ir,
                    "f1": stages["f1_to_dag"],
                }
            ),
            flush=True,
        )
