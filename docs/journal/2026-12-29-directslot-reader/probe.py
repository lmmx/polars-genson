"""Run from the repository root with Python assertions enabled. See README."""
from collections import Counter, defaultdict
from hashlib import sha256
import json
import os
from pathlib import Path
import runpy
import shutil
import subprocess
import sys

HERE = Path(__file__).resolve().parent
Q = HERE.with_name("2026-12-29-directslot-qualification")
sys.path.insert(0, str(Q))
import build
from panel import panels, locate
from subjects import S1_FULL, HELD_FULL

# Reuse the archived instrumentation, workload inventory and guards verbatim.
build.S1, build.L1 = S1_FULL, HELD_FULL

S1, HOLD = build.S1[:8], build.L1[:8]
ENV = dict(os.environ, GENSON_IN_PLACE="1")
for var in ("GENSON_PARALLEL", "GENSON_STREAM_DECODE"):
    ENV.pop(var, None)


def compile_arm(base, sha, kind):
    root = base / sha[:8]
    if not root.exists():
        build.prepare(base, sha)
    flags = "avro,parquet,probe" + sha[:8] + (",alloc-stats" if kind == "alloc" else "")
    subprocess.run(
        ["cargo", "build", "--locked", "--release", "-p", "genson-core", "--bin", "l1_window",
         "--features", flags],
        env=dict(ENV, CARGO_TARGET_DIR=str(base / "target"), CARGO_PROFILE_RELEASE_STRIP="none"),
        cwd=root, check=True,
    )
    exe = base / f"{kind}-{sha[:8]}"
    shutil.copy2(base / "target/release/l1_window", exe)
    print("READY", exe, flush=True)


def sites(log):
    # Absolute instruction positions, excluding the inclusive cost line after each call.
    names, counts = {}, defaultdict(Counter)
    skip = False
    for line in log:
        if line.startswith(("fn=", "cfn=")):
            key, _, name = line.split("=", 1)[1].partition(" ")
            if name:
                names[key] = name
            if line.startswith("fn="):
                symbol = names[key]
        elif line.startswith("calls="):
            skip = True
        elif line.startswith("0x"):
            if not skip and "Lexer<genson_core::genson_rs::summary::Reading>>::value" in symbol:
                pc, _, *costs = line.split()
                counts[pc, symbol].update(dict(zip(EVENTS, map(int, costs))))
            skip = False
    return sorted(
        ([c["Bcm"] + c["Bim"], pc, c["Bc"], c["Bcm"], c["Bi"], c["Bim"], sym]
         for (pc, sym), c in counts.items() if c["Bcm"] or c["Bim"]),
        reverse=True,
    )


EVENTS = "Ir Dr Dw I1mr D1mr D1mw ILmr DLmr DLmw Bc Bcm Bi Bim".split()


def capture(base, arm, cell, action, path):
    kind = "alloc" if action == "alloc" else "plain"
    exe = base / f"{kind}-{arm}"
    args = ["taskset", "-c", ENV.get("CPUS", "0-3")]
    if action == "cg":
        args += ["valgrind", "--tool=callgrind", "--cache-sim=yes", "--branch-sim=yes",
                 "--collect-atstart=no", "--toggle-collect=*infer_window*",
                 "--dump-instr=yes", "--compress-pos=no", f"--callgrind-out-file={path}"]
    args += [exe, locate(base, cell), cell["col"], cell["mode"], str(cell["t"]), action]
    if cell.get("limit"):
        args.append(str(cell["limit"]))
    result = subprocess.run(args, env=ENV, text=True, capture_output=True)
    if result.returncode or "panicked" in result.stderr or (action != "cg" and result.stderr):
        raise RuntimeError(args, result.stderr[:2048])
    row = json.loads(result.stdout)
    row.update(arm=arm, action=action, name=cell["name"], t=cell["t"],
               binary=sha256(exe.read_bytes()).hexdigest())
    if action == "cg":
        log = path.read_text(errors="replace").splitlines()
        assert "events: " + " ".join(EVENTS) in log
        costs = next(line.split()[1:] for line in log if line.startswith("summary:"))
        row["events"] = dict(zip(EVENTS, map(int, costs), strict=True))
        if cell["name"] == "pr336_mixed_500":
            row["sites"] = sites(log)
            assert row["sites"]
    return row


def screen(base, arm, stage, out):
    cells, _, slices = panels()
    refs = {k: v[0] for k, v in map(json.loads, (Q / "raw.jsonl").read_text().splitlines())}
    with out.open("x") as f:
        def pair(c, action, idx):
            for a in (S1, arm)[::(-1)**idx]:
                k = f'{action}-{c["name"]}-{c["t"]}'
                row = capture(base, a, c, action, base / f"{out.stem}-{k}-{a}-{idx}.cg")
                row["pair"] = idx
                print(json.dumps(row, separators=(",", ":")), file=f, flush=True)
                ref = refs[k if action != "alloc" else k.replace("alloc-", "wall-", 1)]
                assert all(row[p] == ref[p] for p in ("hashes", "bytes", "rows"))
                if action == "check":
                    assert row["route"] == ref["route"]
                else:
                    fast, _, mem = row["samples"][0]
                    assert fast == ref["samples"][0][0]
                    if action == "alloc":
                        assert min(mem) > 0
                e = row.get("events", {})
                print(k, a, idx, e.get("Ir"), e.get("Bcm", 0) + e.get("Bim", 0),
                      row.get("samples", [[None, None, None]])[0][2], flush=True)

        if stage == "cg":
            for idx in range(3):
                pair(slices[0], stage, idx)
            for c in slices:
                if c["name"] in {"php_empties_500", "nb_wide_shuffled_40_500",
                                 "nb_wide_sparse_50_500", "nb_wide_req_80_500"}:
                    pair(c, stage, 0)
        else:
            assert stage in ("alloc", "check")
            for c in cells:
                if c["t"] in (1, 4) and c["name"] in {
                    "pr336_mixed", "pr336_php_empties", "churn_giant", "nb_giant_churn_strings",
                    "nb_giant_churn_mixed_late", "nb_wide_shuffled_40", "nb_wide_sparse_50",
                    "nb_wide_req_80_drift", "small_block_churn_500",
                }:
                    pair(c, stage, 0)


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Assertions required")
    base, rev, stage, *extra = sys.argv[1:]
    base = Path(base).resolve()
    sha = build.git("rev-parse", "--verify", rev + "^{commit}").decode().strip()
    if stage in ("plain", "alloc-build"):
        compile_arm(base, sha, stage.split("-")[0])
    elif stage in ("cg", "alloc", "check"):
        screen(base, sha[:8], stage, Path(extra[0]))
    else:
        # Reuse the frozen runner and scoring code with only the second revision changed.
        assert stage in ("run", "score", "forced", "adverse")
        build.L1 = sha
        sys.argv = [stage, str(base), *extra]
        runpy.run_path(str(Q / (stage + ".py")), run_name="__main__")
