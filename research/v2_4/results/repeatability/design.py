"""AA1. Deterministic rosters, balanced epochs and byte-level witnesses."""

import json
import random
from hashlib import sha256
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[3]
D = HERE.parent / "row_fork" / "validation"
BASE = "06785e622003eeeaf6c7cfb8b6fd4826f27e1d81"
LIB = "7b97888a734f96d6ccd568a9b6c2d59821e59be3"
VERSION = "AA1"
P = (1, 2, 4)
CONTRACTS = ("fresh", "warm")
SIZE = ("disasters", "parcel", "sequence")
HOLD = ("co2-concentration", "verse", "ledgerlines")
ARM_RUNS = 8
WARMUP = 4
EPOCH = 4
DIAGNOSTIC_N = 12
SIZING_N = 32
CONFIRM_N = 64
SEEDS = {"nested": 366126710, "sizing": 929741095, "confirmation": 107471230}
STAGES = ("rows", "merge", "write_schema", "rewrite", "materialise", "reorder")
BINS = ("aa_repeat", "aa_traced")


def check(test, message):
    if not test:
        raise ValueError(message)


def digest(path):
    return sha256(path.read_bytes()).hexdigest()


def read(path):
    return json.loads(path.read_bytes())


def encode(value):
    return json.dumps(
        value, sort_keys=True, separators=(",", ":"), allow_nan=False
    ).encode()


def key_of(name, p):
    return f"{name}/{p}T"


def inventory():
    """Use only these six old files and their archived primary traces."""
    manifest = read(D / "manifest.json")["files"]
    out = {}
    for name in SIZE + HOLD:
        f = manifest[name + "/plain"]
        file = D / "traces" / f"{name}-plain.json"
        t = read(file)["prior"]["primary"]
        check(
            f["file"] == name + "-plain.parquet"
            and all(f[k] == t[k] for k in ("rows", "bytes", "sha256")),
            name,
        )
        check(
            t["spec"] == ["infer", "item", "default_ndjson"]
            and t["census"]["route"] == "interned"
            and t["census"]["chunk_size"] == 100,
            "wrong dispatch",
        )
        check(
            {k for k, v in t["inventory"].items() if v == "work"} == {*STAGES, "glue"},
            "stage path",
        )
        for p in P:
            stage = t["sched"][str(p)]["stages"]
            check(
                all(stage[k]["visits"] == 1 for k in STAGES)
                and stage["rows"]["tasks"] == 4 * p
                and all(stage[k]["tasks"] == 0 for k in STAGES[1:]),
                "missing visit or task",
            )
        out[name] = {**f, "schema": t["schema_hash"], "trace": digest(file)}
    for field in ("ordered", "sha256", "logical"):
        check(
            len({v[field] for v in out.values()}) == len(SIZE) + len(HOLD),
            "repeat identity",
        )
    return out


def order(rng, mode, a_slot, starter):
    if mode == "fresh":
        return "0" * (WARMUP + ARM_RUNS)

    # Choose a first retained quartet, then permute the other three.
    def quartet(label):
        return "0110" if label == a_slot else "1001"

    warm = rng.randrange(2)
    rest = [1 - starter, 0, 1]
    rng.shuffle(rest)
    return "".join(quartet(x) for x in [warm, 1 - warm, starter] + rest)


def schedule(phase):
    """No pairing of separate processes by call number or by nearby start."""
    rng = random.Random(SEEDS[phase])
    nested = phase == "nested"
    n = {"nested": DIAGNOSTIC_N, "sizing": SIZING_N, "confirmation": CONFIRM_N}[phase]
    names = HOLD if phase == "confirmation" else SIZE
    epochs = []
    for epoch in range(n // EPOCH):
        deck = []
        for name in names:
            for p in P:
                # Same schedules for both nested builds. Different independent starts.
                for mode in CONTRACTS:
                    pool_count = 3 if nested else 1
                    offsets = [rng.randrange(4) for _ in range(pool_count)]
                    for j in range(EPOCH):
                        rep = epoch * EPOCH + j
                        labels = ["A", "B"] if mode == "fresh" and not nested else ["A"]
                        for label in labels:
                            arm = label if mode == "fresh" else "AB"
                            pools = []
                            for offset in offsets:
                                choice = offset ^ j
                                slot = choice // 2 if mode == "warm" else 0
                                pools.append([slot, order(rng, mode, slot, choice % 2)])
                            for traced in [False, True] if nested else [False]:
                                deck.append([name, p, mode, arm, rep, traced, pools])
        rng.shuffle(deck)
        epochs.append(deck)
    return epochs


def plan_hash(phase):
    return sha256(encode(schedule(phase))).hexdigest()
