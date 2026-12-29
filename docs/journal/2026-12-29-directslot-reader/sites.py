"""Resolve first-pair mixed branch addresses against the exact release executable."""
from collections import defaultdict, deque
from hashlib import sha256
import json
from pathlib import Path
import re
import subprocess
import sys


def show(base, row):
    exe = base / ("plain-" + row["arm"])
    assert sha256(exe.read_bytes()).hexdigest() == row["binary"]
    # Recursion contexts can charge the same instruction to multiple symbols.
    totals = defaultdict(lambda: [0, 0, 0])
    for misses, addr, bc, _, bi, _, _ in row["sites"]:
        counts = totals[int(addr, 16)]
        counts[0] += misses
        counts[1] += bc
        counts[2] += bi
    want = dict(sorted(totals.items(), key=lambda item: -item[1][0])[:12])
    lo, hi = min(want), max(want)
    # Disassemble from a symbol boundary even when the first miss is mid-function.
    syms = subprocess.check_output(["nm", "-n", exe], text=True).splitlines()
    start = max(int(s[:16], 16) for s in syms if re.match(r"^[0-9a-f]{16} [Tt] ", s)
                and int(s[:16], 16) <= lo)
    code = subprocess.check_output(
        ["objdump", "-d", "--no-show-raw-insn", f"--start-address={start}",
         f"--stop-address={hi+16}", exe], text=True)
    recent = deque(maxlen=3)
    for line in code.splitlines():
        match = re.match(r"\s*([a-f0-9]+):\s+(.+)", line)
        if not match:
            continue
        pc = int(match[1], 16)
        asm = " ".join(match[2].split(" <")[0].split())
        if pc in want:
            misses, bc, bi = want.pop(pc)
            print(row["arm"], hex(pc), pc % (128 if bc else 512), "Bc" if bc else "Bi",
                  bc+bi, misses, " | ".join([*recent, asm]), sep="\t")
        recent.append(asm)
    assert not want, want


if __name__ == "__main__":
    print("arm", "address", "index_bits", "kind", "branches", "misses", "preceding and branch", sep="\t")
    for line in Path(sys.argv[2]).read_text().splitlines():
        data = json.loads(line)
        if data["pair"] == 0 and "sites" in data:
            show(Path(sys.argv[1]), data)
