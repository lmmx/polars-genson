"""Measure the compiled reader with no library instrumentation. Never score gates here."""
from collections import Counter
from hashlib import sha256
import json
import lzma
import os
from pathlib import Path
import subprocess
import sys

HERE = Path(__file__).resolve().parent
BOUND = HERE.parent / "12-boundaries"
ARMS = ("b07d875a", "f82d65e0", "f74dbb59")
PREFIX = ("mixed", 500)
INPUTS = (PREFIX, PREFIX, PREFIX, ("mixed", 5000), ("php_empties", 500), ("php_empties", 10000))
READER = "Lexer<genson_core::genson_rs::summary::Reading>>::value"
EVENTS = "Ir Dr Dw I1mr D1mr D1mw ILmr DLmr DLmw Bc Bcm Bi Bim".split()


def jobs():
    for index, (name, n) in enumerate(INPUTS):
        order = index % len(ARMS)
        for arm in ARMS[order:] + ARMS[:order]:
            yield index, name, n, arm, f"{index}-{name}-{n}-{arm}"


def expected(name, n):
    label = "pr336_" + name
    record, *_ = [r for r in map(json.loads, (BOUND / "whole/raw.jsonl").read_text().splitlines())
                  if r["name"] == label]
    digest = record["input_sha256"]
    if n == 500:
        short = label if name == "mixed" else name
        panel = dict(map(json.loads, (BOUND / "panel.jsonl").read_text().splitlines()))
        record = panel["cg-" + short + "_500-1"][0]
    assert record["rows"] == n
    return digest, f'{n} {record["bytes"]} {record["hashes"][0]}'


def collect(base, out):
    out.mkdir()
    p = base / "public-api"
    env = dict(os.environ, GENSON_IN_PLACE="1")
    for option in ("GENSON_PARALLEL", "GENSON_STREAM_DECODE"):
        env.pop(option, None)
    for arm in ARMS:
        for ext in ("log", "sha256", "nm"):
            src = p / (arm + "." + ext)
            (out / src.name).write_bytes(src.read_bytes())
        digest, fname = (p / (arm + ".sha256")).read_text().split()
        assert fname == "public-" + arm and digest == sha256((p / fname).read_bytes()).hexdigest()
    for index, name, n, arm, stem in jobs():
        path = p / (stem + ".cg")
        assert not path.exists()
        data = base / "inputs" / (name + ".ndjson")
        digest, want = expected(name, n)
        assert sha256(data.read_bytes()).hexdigest() == digest
        cmd = ["taskset", "-c", env.get("CPUS", "0-3"), "valgrind", "--tool=callgrind",
               "--cache-sim=yes", "--branch-sim=yes", "--dump-instr=yes",
               "--compress-pos=no", f"--callgrind-out-file={path}",
               p / ("public-" + arm), data, str(n)]
        run = subprocess.run(cmd, env=env, capture_output=True, check=True)
        (out / (stem + ".txt")).write_bytes(run.stdout)
        (out / (stem + ".cg.xz")).write_bytes(lzma.compress(path.read_bytes(), preset=2))
        assert b"panicked" not in run.stderr and run.stdout.decode().strip() == want
        print(stem, want, file=sys.stderr, flush=True)


def exclusive(data, lo, hi):
    # Aggregate all recursion contexts. Calls have their own inclusive cost
    # line at the caller PC, which must never enter this sum.
    names, hits, addresses = {}, Counter(), set()
    symbol = ""
    skip = False
    for line in data:
        if line.startswith(("fn=", "cfn=")):
            key, _, name = line.partition("=")[2].partition(" ")
            if name:
                names[key] = name
            if line.startswith("fn="):
                symbol = names[key]
        elif line.startswith("calls="):
            skip = True
        elif line.startswith("0x"):
            if not skip and READER in symbol:
                addr, _, *cost = line.split()
                pc = int(addr, 16)
                assert lo <= pc < hi
                addresses.add(pc)
                hits.update(dict(zip(EVENTS, map(int, cost))))
            skip = False
    assert addresses and hits["Ir"] > 0 and hits["Bc"] >= hits["Bcm"] > 0
    return hits


def report(folder):
    samples = {}
    binaries = set()
    for index, name, n, arm, stem in jobs():
        digest, exe = (folder / f"{arm}.sha256").read_text().split()
        assert exe == "public-" + arm and len(bytes.fromhex(digest)) == 32
        binaries.add(digest)
        log = (folder / f"{arm}.log").read_text()
        assert "Compiling genson-core " in log and "Finished `release`" in log
        start, size, _, symbol = (folder / f"{arm}.nm").read_text().split()
        assert READER in symbol
        lo = int(start, 16)
        text = lzma.open(folder / (stem + ".cg.xz"), "rt", errors="replace").read().splitlines()
        assert "events: " + " ".join(EVENTS) in text
        cmd, = [line.split()[1:] for line in text if line.startswith("cmd: ")]
        assert [Path(x).name for x in cmd] == [exe, name + ".ndjson", str(n)]
        assert (folder / (stem + ".txt")).read_text().strip() == expected(name, n)[1]
        hits = exclusive(text, lo, lo + int(size, 16))
        hits["Bm"] = hits["Bcm"] + hits["Bim"]
        samples[index, arm] = hits
    assert len(binaries) == len(ARMS)
    print("trial", "input", "rows", "arm", "Ir", "Bc", "Bcm", "Bi", "Bim", "Bm",
          "Ir/S1", "Bm/S1", sep="\t")
    for i, name, n, arm, stem in jobs():
        a, b = samples[i, ARMS[0]], samples[i, arm]
        print(i, name, n, arm, *(b[k] for k in ("Ir", "Bc", "Bcm", "Bi", "Bim", "Bm")),
              *(f"{b[k]/a[k]:.6f}" for k in ("Ir", "Bm")), sep="\t")


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Assertions required")
    path = Path(sys.argv[1]) if len(sys.argv) > 1 else HERE / "raw"
    if len(sys.argv) == 3:
        collect(Path(sys.argv[2]).resolve(), path)
    report(path)
