"""Compare relative conditional branch positions and jump targets in the three callers."""
from hashlib import file_digest, sha256
import csv
import lzma
from pathlib import Path
import re
from subprocess import check_output
import sys

HERE = Path(__file__).resolve().parent
ARMS = ("b07d875a", "f82d65e0", "f74dbb59")
BUILDS = ("plain", "common", "public")


def inventory():
    with (HERE.parent / "features.tsv").open() as f:
        expected = {("plain", r["arm"]): r["sha256"] for r in csv.DictReader(f, delimiter="\t")
                    if r["probe"] == "plain"}
    for line in (HERE.parent / "common/binaries.txt").read_text().splitlines():
        rev, features, digest, *_ = line.split()
        if features == "avro,parquet":
            expected["common", rev[:8]] = digest
    for rev in ARMS:
        expected["public", rev] = (HERE / "raw" / f"{rev}.sha256").read_text().split()[0]
    return expected


def collect(q, dest):
    dest.mkdir()
    for arm in ARMS:
        paths = [q / f"plain-{arm}", q / "common-b07d875a" / f"plain-{arm}",
                 q / "public-api" / f"public-{arm}"]
        for tag, binary in zip(BUILDS, paths, strict=True):
            symbols = check_output(["nm", "-SC", binary], text=True).splitlines()
            symbol, = [s for s in symbols if s.endswith("summary::Reading>>::value")]
            pos, size = [int(v, 16) for v in symbol.split()[:2]]
            cmd = ["objdump", "-d", "--no-show-raw-insn", f"--start-address={pos}",
                   f"--stop-address={pos + size}", binary]
            with binary.open("rb") as f:
                digest = file_digest(f, "sha256").hexdigest()
            text = digest + "\n" + symbol + "\n" + check_output(cmd, text=True)
            (dest / (arm + "-" + tag + ".xz")).write_bytes(lzma.compress(text.encode()))


def verify(dest):
    expected = inventory()
    print("arm", "build", "symbol", "low7", "bytes", "instructions", "jcc_count",
          "relative_jcc_sha256", sep="\t")
    for arm in ARMS:
        shapes = set()
        for tag in BUILDS:
            data = lzma.open(dest / f"{arm}-{tag}.xz", "rt").read().splitlines()
            assert data[0] == expected[tag, arm]
            lo, size = [int(x, 16) for x in data[1].split()[:2]]
            assert data[1].endswith("summary::Reading>>::value")
            pcs = []
            branches = []
            for line in data[2:]:
                match = re.match(r"^\s*([0-9a-f]+):\s+(\S+)\s*(.*)", line)
                if match:
                    pc, opcode, arg = match.groups()
                    pc = int(pc, 16)
                    pcs.append(pc)
                    if opcode.startswith("j") and opcode != "jmp":
                        dst = int(arg.split()[0], 16)
                        assert lo <= dst < lo + size
                        branches.append(f"{pc-lo} {opcode} {dst-lo}\n")
            assert pcs == sorted(set(pcs)) and pcs[0] == lo and pcs[-1] < lo + size
            assert branches
            digest = sha256("".join(branches).encode()).hexdigest()
            shapes.add((size, len(pcs), digest))
            print(arm, tag, hex(lo), lo % 128, size, len(pcs), len(branches), digest, sep="\t")
        assert len(shapes) == 1


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Assertions required")
    path = HERE / "assembly"
    if len(sys.argv) == 3:
        collect(Path(sys.argv[2]), Path(sys.argv[1]))
    else:
        verify(path)
