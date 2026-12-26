#!/usr/bin/env python3
"""Branch probabilities for `projectors core --branch-probs`, from a Callgrind run.

    valgrind --tool=callgrind --collect-jumps=yes --branch-sim=yes --dump-instr=yes \\
        --dump-line=no --compress-pos=no --compress-strings=no --callgrind-out-file=cg.out BIN ARGS...
    branch_profile.py cg.out BIN > probs.txt

Prints `#calls COUNT FUNCTION` for every called function, then `ADDR PROB_TAKEN EXECUTIONS [MISPREDICT_RATE]` for every conditional jump Callgrind
saw; the last column (with --branch-sim=yes) is Callgrind's simulated predictor's mispredicts
per execution (Bcm/Bc), a stand-in for the real predictor. ADDR is in the binary's own
(link-time) addresses: Valgrind loads a position-independent executable at an
offset, recovered here by matching Callgrind's function names to `nm`'s. Generic: knows
nothing of the program.
"""

import collections
import re
import subprocess
import sys


def nm_starts(binary):
    out = subprocess.run(["nm", "-C", binary], capture_output=True, text=True, check=True).stdout
    starts = {}
    for line in out.splitlines():
        parts = line.split(" ", 2)
        if len(parts) == 3 and parts[0] and parts[1] in "tTwW":
            starts.setdefault(parts[2], int(parts[0], 16))
    return starts


def main():
    cg, binary = sys.argv[1], sys.argv[2]
    starts = nm_starts(binary)
    fn = None
    fn_min = {}
    pending = None  # (executed, count) of a jcnd awaiting its source position
    jumps = collections.defaultdict(lambda: [0, 0])
    bc = collections.defaultdict(lambda: [0, 0])
    events = []
    calls = collections.Counter()
    cfn = None
    pos = re.compile(r"^(0x[0-9a-fA-F]+)\b")
    with open(cg) as f:
        for line in f:
            line = line.rstrip("\n")
            if line.startswith("fn="):
                fn = line[3:]
                if fn.startswith("(") and ") " in fn:
                    fn = fn.split(") ", 1)[1]
                continue
            if line.startswith("events:"):
                events = line.split()[1:]
                continue
            if line.startswith("jcnd="):
                e, c = line[5:].split()[0].split("/")
                pending = (int(e), int(c))
                continue
            if line.startswith("cfn="):
                cfn = line[4:]
                if cfn.startswith("(") and ") " in cfn:
                    cfn = cfn.split(") ", 1)[1]
                continue
            if line.startswith("calls="):
                if cfn is not None:
                    calls[cfn] += int(line[6:].split()[0])
                continue
            if line.startswith("jump="):
                continue
            m = pos.match(line)
            if m:
                a = int(m.group(1), 16)
                if fn is not None:
                    fn_min[fn] = min(fn_min.get(fn, a), a)
                if "Bc" in events and "Bcm" in events:
                    vals = line.split()[1:]
                    i, j = events.index("Bc"), events.index("Bcm")
                    if len(vals) > max(i, j):
                        bc[a][0] += int(vals[i])
                        bc[a][1] += int(vals[j])
                if pending is not None:
                    jumps[a][0] += pending[0]
                    jumps[a][1] += pending[1]
                    pending = None
    offsets = collections.Counter()
    for name, a in fn_min.items():
        if name in starts:
            offsets[(a - starts[name]) & ~0xFFF] += 1
    off = offsets.most_common(1)[0][0] if offsets else 0
    print(f"# from {cg}; load offset {off:#x} ({offsets.most_common(1)[0][1] if offsets else 0} functions agree)")
    for name, n in sorted(calls.items()):
        print(f"#calls\t{n}\t{name}")
    for a in sorted(jumps):
        e, c = jumps[a]
        if c:
            b, bm = bc.get(a, (0, 0))
            extra = f" {bm / b:.6f}" if b else ""
            print(f"{a - off:x} {e / c:.6f} {c}{extra}")


if __name__ == "__main__":
    main()
