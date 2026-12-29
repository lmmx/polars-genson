"""Partition mixed misses into exclusive reader, byte comparison and remaining sites."""
from collections import Counter, defaultdict
import lzma
from pathlib import Path
import re
import sys
import tarfile

ROOT = Path(__file__).resolve().parent
TARGET = "0x0000000000162120"
VALUE = "Lexer<genson_core::genson_rs::summary::Reading>>::value"


def report(tag, arm, text):
    rows = text.splitlines()
    pos, = [len(line.split()) - 1 for line in rows if line.startswith("positions: ")]
    fields, = [line.split()[1:] for line in rows if line.startswith("events: ")]
    totals, = [dict(zip(fields, map(int, line.split()[1:]), strict=True))
               for line in rows if line.startswith("summary: ")]
    assert "creator: callgrind-3.24.0" in rows
    assert any("/libc.so.6" in line for line in rows)
    assert any(f"/plain-{arm} " in line and line.endswith(" 1 cg 500")
               for line in rows if line.startswith("cmd: "))
    names = {}
    functions = defaultdict(Counter)
    links = defaultdict(Counter)
    caller = callee = count = None
    for line in rows:
        if line.startswith(("fn=", "cfn=")):
            key, _, name = line.split("=", 1)[1].partition(" ")
            if name:
                names[key] = name
            if line.startswith("fn="):
                caller = names[key]
            else:
                callee = names[key]
        elif line.startswith("calls="):
            assert count is None
            count = int(line[6:].split()[0])
        elif re.match(r"^(?:0x[0-9a-f]+|[-+]?\d+|\*) ", line):
            words = line.split()
            events = dict(zip(fields, map(int, words[pos:])))
            if count is None:
                functions[caller].update(events)
            else:
                if callee == TARGET:
                    pc = words[0] if pos == 2 else "-"
                    links[caller, pc].update(events, calls=count)
                count = None
    assert count is None
    # No call-edge costs can enter this sum.
    total = sum(functions.values(), Counter())
    assert all(total[k] == totals[k] for k in ("Ir", "Bcm", "Bim"))
    compare = functions[TARGET]
    incoming = sum(links.values(), Counter())
    assert incoming.pop("calls") > 0 and compare == incoming
    reader = sum((c for k, c in functions.items() if VALUE in k), Counter())
    assert reader["Bcm"] and reader["Bim"]
    remaining = total - compare - reader
    assert remaining + compare + reader == total

    def emit(kind, key, pc, record):
        print(tag, arm, kind, key, pc, record.get("calls", "-"), record["Ir"],
              record["Bcm"], record["Bim"], record["Bcm"] + record["Bim"], sep="\t")

    for label, value in (("value", reader), ("libc_162120", compare), ("remaining", remaining)):
        emit("exclusive", label, "-", value)
    other = Counter()
    for (caller, pc), cost in sorted(links.items()):
        if "genson_rs::summary::" in caller and cost["calls"] > 100:
            emit("libc_callers", caller.split("::")[-1], pc, cost)
        else:
            other.update(cost)
    emit("libc_callers", "other", "-", other)


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Assertions required")
    print("profile", "arm", "section", "item", "pc", "calls", "Ir", "Bcm", "Bim", "Bm", sep="\t")
    folder = ROOT / "12-boundaries"
    with tarfile.open(folder / "profiles.tar.xz", "r:xz") as tar:
        for arm in ("b07d875a", "f74dbb59"):
            data = tar.extractfile("pr336_mixed_500-" + arm + ".out").read()
            report("primary", arm, data.decode(errors="replace"))
    for mode in ("stock", "wider"):
        for name, arm in (("references", "b07d875a"), ("00-hold", "f82d65e0"), ("12-boundaries", "f74dbb59")):
            with lzma.open(ROOT / name / f"jumps-{mode}.cg.xz", "rt", errors="replace") as f:
                report(mode, arm, f.read())
