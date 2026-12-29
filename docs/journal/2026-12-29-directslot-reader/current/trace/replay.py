"""Replay the exact conditional and indirect decisions, including pre-window training."""
from collections import Counter
import json
import lzma
from pathlib import Path
import struct
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent.parent))
from probe import EVENTS, sites

# These are link-time addresses in the f82d65e0 probe.
COLON, KEY, LENGTH = 0x524d84, 0x50ef04, 0x524784
TARGET = (COLON, KEY, LENGTH)
HOLD = "f82d65e0"


def receipts(folder, arm):
    p = folder / arm
    sha = p.with_suffix(".sha256").read_text().strip()
    screen = HERE.parent / ("12-boundaries" if arm == "f74dbb59" else "00-hold")
    matches = {r["binary"] for r in map(json.loads, (screen / "cg.jsonl").read_text().splitlines())
               if r["arm"] == arm}
    assert matches == {sha}
    r = json.loads(p.with_suffix(".json").read_text())
    assert r["hashes"] == ["57f470342835f8db", "e98ee587846ccfa8"]
    assert r["rows"] == 500 and r["bytes"] == 141622 and r["samples"][0][0]
    rows = lzma.open(p.with_suffix(".cg.xz"), "rt", errors="replace").read().splitlines()
    assert "events: " + " ".join(EVENTS) in rows
    summary, = [line.split()[1:] for line in rows if line.startswith("summary: ")]
    totals, = [line.split()[1:] for line in rows if line.startswith("totals: ")]
    assert summary == totals
    counts = dict(zip(EVENTS, map(int, summary), strict=True))
    addr, size, _, name = p.with_suffix(".nm").read_text().split()
    assert name.endswith("summary::Reading>>::value")
    lo = int(addr, 16)
    hi = lo + int(size, 16)
    miss = Counter()
    for bm, pc, *_ in sites(rows):
        assert lo <= int(pc, 16) < hi
        miss[int(pc, 16)] += bm
    return counts, lo, hi, miss


def replay(folder, arm, bias):
    counts, lo, hi, required = receipts(folder, arm)
    stock = bytearray(1 << 14)
    prev_pc = [None] * len(stock)
    wide, private = {}, {}
    target = [0] * 512
    wide_target, private_target = {}, {}
    test = TARGET if arm == HOLD else ()
    split = [{}, {}, {}]
    histories = Counter()
    detail = Counter()
    visits, missed = Counter(), Counter()
    reader, cm, im = [0] * 6, [0] * 6, [0] * 6
    nbc = nbi = history = total = 0
    words = iter(struct.iter_unpack("<Q", lzma.open(folder / (arm + ".br.xz")).read()))
    for w, in words:
        total += 1
        address = w & ((1 << 60) - 1)
        pc = address - bias
        in_value = lo <= pc < hi
        measured = w >> 63
        observed = (w >> 62) & 1
        if (w >> 61) & 1:
            dst, = next(words)
            k = address & 511
            miss = target[k] != dst
            assert miss == observed
            target[k] = dst
            j = address & 131071
            wmiss = wide_target.get(j, 0) != dst
            pmiss = private_target.get(address, 0) != dst
            wide_target[j] = private_target[address] = dst
            if measured:
                nbi += 1
                for i, v in enumerate((miss, wmiss, pmiss, miss, miss, miss)):
                    im[i] += v
                    if in_value:
                        reader[i] += v
                if in_value and miss:
                    missed[pc] += 1
            continue
        actual = (w >> 60) & 1
        k = (history << 7) | (address & 127)
        old = stock[k]
        miss = (old >= 2) != actual
        assert miss == observed
        step = 1 if actual else -1
        stock[k] = max(0, min(3, old + step))
        j = (history << 17) | (address & 131071)
        before = wide.get(j, 0)
        wmiss = (before >= 2) != actual
        wide[j] = max(0, min(3, before + step))
        j = (address, history)
        before = private.get(j, 0)
        pmiss = (before >= 2) != actual
        private[j] = max(0, min(3, before + step))
        if measured:
            nbc += 1
            for i, v in enumerate((miss, wmiss, pmiss)):
                cm[i] += v
                if in_value:
                    reader[i] += v
            if in_value and miss:
                missed[pc] += 1
            if pc in test:
                visits[pc, actual] += 1
                if miss:
                    detail[pc, prev_pc[k]] += 1
                    histories[pc, history] += 1
        # Give just one PC its own counter bank, otherwise use the
        # original predictor. Its outcome still enters global history.
        if test:
            if (address & 127) == ((COLON + bias) & 127):
                for i, site in enumerate(test):
                    bank = split[i]
                    idx = k + ((pc == site) << 14)
                    before = bank.get(idx, 0)
                    v = (before >= 2) != actual
                    bank[idx] = max(0, min(3, before + step))
                    if measured:
                        cm[3+i] += v
                        if in_value:
                            reader[3+i] += v
            elif measured:
                for i in range(3, 6):
                    cm[i] += miss
                    if in_value:
                        reader[i] += miss
        prev_pc[k] = pc
        history = ((history << 1) | actual) & 127
    assert (nbc, cm[0], nbi, im[0]) == tuple(counts[k] for k in ("Bc", "Bcm", "Bi", "Bim"))
    assert missed == required and reader[0] == sum(missed.values())
    print(arm, "trace", total, "in_window", nbc+nbi, "Ir", counts["Ir"], sep="\t")
    print("arm", "model", "Bcm", "Bim", "Bm", "value_Bm", sep="\t")
    models = ["stock", "17bit", "full_pc"] + [f"split_{pc:#x}" for pc in test]
    for i, model in enumerate(models):
        print(arm, model, cm[i], im[i], cm[i] + im[i], reader[i], sep="\t")
    if test:
        assert [visits[COLON, 1], visits[KEY, 0], visits[LENGTH, 1]] == [12484, 9626, 6553]
        print("pc", "visits", "taken", "misses", "prior_pc_at_index", "history7", sep="\t")
        for pc in test:
            def group(table):
                return ",".join(f"{hex(x) if x is not None else 'cold'}={n}"
                                for (here, x), n in table.most_common() if here == pc) or "-"
            print(hex(pc), visits[pc, 0] + visits[pc, 1], visits[pc, 1],
                  sum(n for (here, _), n in detail.items() if here == pc),
                  group(detail), group(histories), sep="\t")


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Assertions required")
    path = Path(sys.argv[1]) if len(sys.argv) > 1 else HERE / "raw"
    load_bias = int(sys.argv[2], 0) if len(sys.argv) > 2 else 0x108000
    for revision in (HOLD, "b07d875a", "f74dbb59"):
        replay(path, revision, load_bias)
