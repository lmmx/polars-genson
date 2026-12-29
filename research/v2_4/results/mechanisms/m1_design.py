"""M1 Wave 1 deterministic schedules, input witnesses, and canary calibration formula.

Uses ONLY already-opened development sizing files (disasters, parcel, sequence)
and plumbing file (channel) for pre-freeze canary calibration. Never touches
AA1 confirmation files (co2-concentration, verse, ledgerlines) or blind inputs.
"""

import hashlib
import json
import random
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[3]
D_VAL = HERE.parent / "row_fork" / "validation"
BASE_COMMIT = "0da98b4f304488a175dfcc5a2d28453b3403b692"
LIB_COMMIT = "7b97888a734f96d6ccd568a9b6c2d59821e59be3"
VERSION = "M1-W1"

DEV_SOURCES = ("disasters", "parcel", "sequence")
PLUMBING_SOURCE = "channel"
FORBIDDEN_SOURCES = ("co2-concentration", "verse", "ledgerlines")
P_ALL = (1, 2, 3, 4)
BINS = ("m1_bare", "m1_sync_bare", "m1_sysalloc", "m1_traced")
STAGES = ("rows", "merge", "write_schema", "rewrite", "materialise", "reorder")

SEEDS = {
    "C1": 41001001,
    "C2": 41002002,
    "C3": 41003003,
    "C4": 41004004,
    "C5": 41005005,
}

# Exact per-scan arithmetic sum of scan_once():
# 9102+16158+743+20839+55902+8309+781+60230+841+36017+810+997 = 210729
SCAN_LINE_SUM = 210729


def check(cond: bool, msg: str):
    if not cond:
        raise ValueError(msg)


def digest(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def encode(obj) -> bytes:
    return json.dumps(
        obj, sort_keys=True, separators=(",", ":"), allow_nan=False
    ).encode()


def read_json(path: Path):
    return json.loads(path.read_bytes())


def canary_checksum(p: int, iters: int) -> str:
    total = (4 * p * iters * SCAN_LINE_SUM) & 0xFFFFFFFFFFFFFFFF
    return f"{total:016x}"


def inventory():
    """Load exact manifest + trace witnesses for ONLY the 3 dev files + plumbing channel."""
    manifest = read_json(D_VAL / "manifest.json")["files"]
    out = {}
    for name in (*DEV_SOURCES, PLUMBING_SOURCE):
        check(name not in FORBIDDEN_SOURCES, f"forbidden source {name}")
        f = manifest[name + "/plain"]
        tfile = D_VAL / "traces" / f"{name}-plain.json"
        t = read_json(tfile)["prior"]["primary"]
        check(
            f["file"] == f"{name}-plain.parquet"
            and all(f[k] == t[k] for k in ("rows", "bytes", "sha256")),
            f"manifest mismatch {name}",
        )
        check(
            t["spec"] == ["infer", "item", "default_ndjson"]
            and t["census"]["route"] == "interned"
            and t["census"]["chunk_size"] == 100,
            f"unexpected route {name}",
        )
        out[name] = {**f, "schema": t["schema_hash"], "trace": digest(tfile)}
    return out


def compute_canary_table(chan_wall_ns: float, scan2048_wall_ns: float, inv=None):
    """Lock canary per-task iterations solely from channel/plain 1T ns/byte and scan(2048)."""
    inv = inv or inventory()
    chan_bytes = inv[PLUMBING_SOURCE]["bytes"]
    ns_per_byte = chan_wall_ns / chan_bytes
    # 1T scan(2048) runs 4 tasks x 2048 scans = 8192 scans total
    ns_per_scan = scan2048_wall_ns / (4 * 2048)
    table = {}
    for src in DEV_SOURCES:
        total_scans = round(inv[src]["bytes"] * ns_per_byte / ns_per_scan)
        table[src] = {
            str(p): max(32, int(round(total_scans / (4 * p)))) for p in P_ALL
        }
    return {
        "chan_wall_ns": chan_wall_ns,
        "scan2048_wall_ns": scan2048_wall_ns,
        "ns_per_byte": ns_per_byte,
        "ns_per_scan": ns_per_scan,
        "iters_per_task": table,
    }


def _quartet_seq(rng, a_cmd, b_cmd, n_warm_per_arm, n_ret_per_arm):
    """Balanced ABBA/BAAB quartets (each quartet has 2 of a_cmd and 2 of b_cmd)."""
    check(n_warm_per_arm % 4 == 0 and n_ret_per_arm % 4 == 0, "multiples of 4 per arm")

    def q(first_a: bool):
        return (
            [a_cmd, b_cmd, b_cmd, a_cmd]
            if first_a
            else [b_cmd, a_cmd, a_cmd, b_cmd]
        )

    out = []
    # Warm-up quartets: balanced ABBA/BAAB pairs (each pair gives 4 calls per arm)
    w_order = [True, False] * (n_warm_per_arm // 4)
    rng.shuffle(w_order)
    for flag in w_order:
        out.extend(q(flag))
    # Retained quartets: balanced ABBA/BAAB pairs
    r_order = [True, False] * (n_ret_per_arm // 4)
    rng.shuffle(r_order)
    for flag in r_order:
        out.extend(q(flag))
    return out


def _triplet_seq(rng, cmds, n_warm_trips, n_ret_trips):
    """Balanced permutations of 3 commands."""
    perms = [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ]
    out = []
    for count in (n_warm_trips, n_ret_trips):
        order = []
        while len(order) < count:
            block = list(perms)
            rng.shuffle(block)
            order.extend(block)
        for perm in order[:count]:
            for idx in perm:
                out.append(cmds[idx])
    return out


def schedule_c1(canary_table):
    """C1: C1a (interleaved canary, 3 pools), C1s (solo canary), C1d (direct_1t), C1b (traced)."""
    rng = random.Random(SEEDS["C1"])
    iters = canary_table["iters_per_task"]
    epochs = []
    # 4 balanced epochs
    for ep in range(4):
        deck = []
        for src in DEV_SOURCES:
            for p in P_ALL:
                it = iters[src][str(p)]
                # C1a: 4 procs/epoch -> n=16 total, 3 sequential pools, 4 warm + 16 ret per arm
                for j in range(4):
                    rep = ep * 4 + j
                    pools = [
                        _quartet_seq(rng, [0, 0, 0, 0, 0, 0], [2, 0, 0, 0, 0, 0], 4, 16)
                        for _ in range(3)
                    ]
                    deck.append(
                        {
                            "sub": "C1a",
                            "bin": "m1_bare",
                            "src": src,
                            "p": p,
                            "rep": rep,
                            "copies": 1,
                            "canary_iters": it,
                            "direct_1t": False,
                            "pin_mode": "none",
                            "env": {"MIMALLOC_PURGE_DELAY": "-1"},
                            "aslr_off": False,
                            "pools": pools,
                        }
                    )
                # C1s: 2 procs/epoch -> n=8 total, 1 pool, solo canary (zero genson)
                for j in range(2):
                    rep = ep * 2 + j
                    deck.append(
                        {
                            "sub": "C1s",
                            "bin": "m1_bare",
                            "src": src,
                            "p": p,
                            "rep": rep,
                            "copies": 0,
                            "canary_iters": it,
                            "direct_1t": False,
                            "pin_mode": "none",
                            "env": {"MIMALLOC_PURGE_DELAY": "-1"},
                            "aslr_off": False,
                            "pools": [[[2, 0, 0, 0, 0, 0]] * 20],
                        }
                    )
                # C1b: 2 procs/epoch -> n=8 total, traced CAPTURE=2, 3 pools, 4 warm + 8 ret/arm
                for j in range(2):
                    rep = ep * 2 + j
                    pools = [
                        _quartet_seq(rng, [0, 0, 0, 2, 0, 0], [2, 0, 0, 2, 0, 0], 4, 8)
                        for _ in range(3)
                    ]
                    deck.append(
                        {
                            "sub": "C1b",
                            "bin": "m1_traced",
                            "src": src,
                            "p": p,
                            "rep": rep,
                            "copies": 1,
                            "canary_iters": it,
                            "direct_1t": False,
                            "pin_mode": "none",
                            "env": {"MIMALLOC_PURGE_DELAY": "-1"},
                            "aslr_off": False,
                            "pools": pools,
                        }
                    )
            # C1d: direct_1t vs per_call_1t at P=1 on m1_sync_bare (genson) & m1_bare (canary)
            it1 = iters[src]["1"]
            for arm, bname, copies, kind, direct in (
                ("genson_per_call", "m1_sync_bare", 1, 0, False),
                ("genson_direct_1t", "m1_sync_bare", 1, 0, True),
                ("canary_per_call", "m1_bare", 0, 2, False),
                ("canary_direct_1t", "m1_bare", 0, 2, True),
            ):
                for j in range(4):
                    rep = ep * 4 + j
                    deck.append(
                        {
                            "sub": "C1d",
                            "arm": arm,
                            "bin": bname,
                            "src": src,
                            "p": 1,
                            "rep": rep,
                            "copies": copies,
                            "canary_iters": it1 if kind == 2 else 0,
                            "direct_1t": direct,
                            "pin_mode": "none",
                            "env": {"MIMALLOC_PURGE_DELAY": "-1"},
                            "aslr_off": False,
                            "pools": [[[kind, 0, 0, 0, 0, 0]] * 20],
                        }
                    )
        rng.shuffle(deck)
        epochs.append(deck)
    return epochs


def schedule_c2():
    """C2: C2a (paired SYNC_DROP + bare check) and C2b (2x2 Latin-square busy-spin x prewake)."""
    rng = random.Random(SEEDS["C2"])
    # Balanced 4x4 Latin square over conditions: (spin_us, prewake)
    conds = [(0, 0), (0, 1), (500, 0), (500, 1)]
    latin = [
        [0, 1, 2, 3],
        [1, 3, 0, 2],
        [2, 0, 3, 1],
        [3, 2, 1, 0],
    ]
    epochs = []
    for ep in range(4):
        deck = []
        for src in DEV_SOURCES:
            # C2a traced paired SYNC_DROP=0 vs 1: 3 procs/epoch -> n=12
            for p in P_ALL:
                for j in range(3):
                    rep = ep * 3 + j
                    seq = _quartet_seq(
                        rng, [0, 0, 0, 2, 0, 0], [0, 0, 0, 2, 1, 0], 4, 12
                    )
                    deck.append(
                        {
                            "sub": "C2a_traced",
                            "bin": "m1_traced",
                            "src": src,
                            "p": p,
                            "rep": rep,
                            "copies": 1,
                            "canary_iters": 0,
                            "direct_1t": False,
                            "pin_mode": "none",
                            "env": {"MIMALLOC_PURGE_DELAY": "-1"},
                            "aslr_off": False,
                            "pools": [seq],
                        }
                    )
            # C2a bare verification at P in (1, 4): 3 procs/epoch -> n=12 per arm
            for p in (1, 4):
                for arm, bname in (("async", "m1_bare"), ("sync", "m1_sync_bare")):
                    for j in range(3):
                        rep = ep * 3 + j
                        deck.append(
                            {
                                "sub": "C2a_bare",
                                "arm": arm,
                                "bin": bname,
                                "src": src,
                                "p": p,
                                "rep": rep,
                                "copies": 1,
                                "canary_iters": 0,
                                "direct_1t": False,
                                "pin_mode": "none",
                                "env": {"MIMALLOC_PURGE_DELAY": "-1"},
                                "aslr_off": False,
                                "pools": [[[0, 0, 0, 0, 0, 0]] * 20],
                            }
                        )
            # C2b: 2x2 Latin-square blocks with 4 transition warm-ups per block
            for p in (2, 3, 4):
                # Bare: 4 procs/epoch -> n=16 (covers all 4 Latin rows per epoch!)
                for j in range(4):
                    rep = ep * 4 + j
                    row = list(latin[j])
                    seq = []
                    for ci in row:
                        sp, pw = conds[ci]
                        seq.extend([[0, sp, pw, 0, 0, 0]] * (4 + 16))
                    deck.append(
                        {
                            "sub": "C2b_bare",
                            "latin_row": row,
                            "bin": "m1_bare",
                            "src": src,
                            "p": p,
                            "rep": rep,
                            "copies": 1,
                            "canary_iters": 0,
                            "direct_1t": False,
                            "pin_mode": "none",
                            "env": {"MIMALLOC_PURGE_DELAY": "-1"},
                            "aslr_off": False,
                            "pools": [seq],
                        }
                    )
                # Traced: 2 procs/epoch -> n=8 (covers all 4 Latin rows twice across 4 epochs)
                for j in range(2):
                    rep = ep * 2 + j
                    row = list(latin[rep % 4])
                    seq = []
                    for ci in row:
                        sp, pw = conds[ci]
                        seq.extend([[0, sp, pw, 2, 0, 0]] * (4 + 8))
                    deck.append(
                        {
                            "sub": "C2b_traced",
                            "latin_row": row,
                            "bin": "m1_traced",
                            "src": src,
                            "p": p,
                            "rep": rep,
                            "copies": 1,
                            "canary_iters": 0,
                            "direct_1t": False,
                            "pin_mode": "none",
                            "env": {"MIMALLOC_PURGE_DELAY": "-1"},
                            "aslr_off": False,
                            "pools": [seq],
                        }
                    )
        rng.shuffle(deck)
        epochs.append(deck)
    return epochs


def schedule_c3():
    """C3: C3a (allocator/purge), C3b (matched-barrier DROP_MODE 1 vs 2), C3c (single vs dual fixed-slot warm)."""
    rng = random.Random(SEEDS["C3"])
    epochs = []
    for ep in range(4):
        deck = []
        # C3a: {parcel, sequence} x P in {1, 2, 4} x 3 arms x 4/epoch (n=16), 3 sequential pools x 20 calls
        for src in ("parcel", "sequence"):
            for p in (1, 2, 4):
                for arm, bname, purge in (
                    ("mimalloc_neg1", "m1_bare", "-1"),
                    ("mimalloc_zero", "m1_bare", "0"),
                    ("sysalloc", "m1_sysalloc", "-1"),
                ):
                    for j in range(4):
                        rep = ep * 4 + j
                        deck.append(
                            {
                                "sub": "C3a",
                                "arm": arm,
                                "bin": bname,
                                "src": src,
                                "p": p,
                                "rep": rep,
                                "copies": 1,
                                "canary_iters": 0,
                                "direct_1t": False,
                                "pin_mode": "none",
                                "env": {"MIMALLOC_PURGE_DELAY": purge},
                                "aslr_off": False,
                                "pools": [[[0, 0, 0, 0, 0, 0]] * 20 for _ in range(3)],
                            }
                        )
            # C3b: {parcel, sequence} x P in {2, 4}, n=12 (3/epoch), matched-barrier DROP_MODE 0/1/2 triplets
            for p in (2, 4):
                for j in range(3):
                    rep = ep * 3 + j
                    cmds = [
                        [0, 0, 0, 2, 0, 0],  # unmodified serial drop
                        [0, 0, 0, 2, 0, 1],  # local_bcast
                        [0, 0, 0, 2, 0, 2],  # remote_bcast
                    ]
                    seq = _triplet_seq(rng, cmds, 4, 12)
                    deck.append(
                        {
                            "sub": "C3b",
                            "bin": "m1_traced",
                            "src": src,
                            "p": p,
                            "rep": rep,
                            "copies": 1,
                            "canary_iters": 0,
                            "direct_1t": False,
                            "pin_mode": "none",
                            "env": {"MIMALLOC_PURGE_DELAY": "-1"},
                            "aslr_off": False,
                            "pools": [seq],
                        }
                    )
        # C3c: {disasters, parcel, sequence} x P in {1, 2, 4} x {single_buf, dual_buf_fixed}, 3 pools x (8+32) calls
        for src in DEV_SOURCES:
            for p in (1, 2, 4):
                for arm, copies in (("single_buf", 1), ("dual_buf_fixed", 2)):
                    for j in range(4):
                        rep = ep * 4 + j
                        # Fixed buffer-to-label slot across all 3 pools of one process!
                        a_slot = rep % 2
                        a_cmd = [a_slot, 0, 0, 0, 0, 0]
                        b_cmd = [1 - a_slot, 0, 0, 0, 0, 0]
                        pools = [
                            _quartet_seq(rng, a_cmd, b_cmd, 4, 16) for _ in range(3)
                        ]
                        deck.append(
                            {
                                "sub": "C3c",
                                "arm": arm,
                                "a_slot": a_slot,
                                "bin": "m1_bare",
                                "src": src,
                                "p": p,
                                "rep": rep,
                                "copies": copies,
                                "canary_iters": 0,
                                "direct_1t": False,
                                "pin_mode": "none",
                                "env": {"MIMALLOC_PURGE_DELAY": "-1"},
                                "aslr_off": False,
                                "pools": pools,
                            }
                        )
        rng.shuffle(deck)
        epochs.append(deck)
    return epochs


def schedule_c4():
    """C4: C4a (vCPU pinning across 1T/2T/3T/4T) and C4b (ASLR-on vs off + k=32 + temporal ACF)."""
    rng = random.Random(SEEDS["C4"])
    pin_arms = [
        (1, "none"),
        (1, "same"),
        (1, "split"),
        (2, "none"),
        (2, "distinct"),
        (2, "collide"),
        (3, "none"),
        (3, "distinct"),
        (4, "none"),
        (4, "share_main"),
    ]
    epochs = []
    for ep in range(4):
        deck = []
        for src in ("parcel", "sequence"):
            # C4a: 3 procs/epoch -> n=12 per arm, 3 sequential pools x 20 calls
            for p, pm in pin_arms:
                for j in range(3):
                    rep = ep * 3 + j
                    deck.append(
                        {
                            "sub": "C4a",
                            "arm": f"{p}T_{pm}",
                            "bin": "m1_bare",
                            "src": src,
                            "p": p,
                            "rep": rep,
                            "copies": 1,
                            "canary_iters": 0,
                            "direct_1t": False,
                            "pin_mode": pm,
                            "env": {"MIMALLOC_PURGE_DELAY": "-1"},
                            "aslr_off": False,
                            "pools": [[[0, 0, 0, 0, 0, 0]] * 20 for _ in range(3)],
                        }
                    )
            # C4b: 6 procs/epoch -> n=24 per arm, k=32 retained calls (+4 warm = 36)
            for p in (1, 2, 4):
                for arm, aslr_off in (("aslr_on", False), ("aslr_off", True)):
                    for j in range(6):
                        rep = ep * 6 + j
                        deck.append(
                            {
                                "sub": "C4b",
                                "arm": arm,
                                "bin": "m1_bare",
                                "src": src,
                                "p": p,
                                "rep": rep,
                                "copies": 1,
                                "canary_iters": 0,
                                "direct_1t": False,
                                "pin_mode": "none",
                                "env": {"MIMALLOC_PURGE_DELAY": "-1"},
                                "aslr_off": aslr_off,
                                "pools": [[[0, 0, 0, 0, 0, 0]] * 36],
                            }
                        )
        rng.shuffle(deck)
        epochs.append(deck)
    return epochs


def schedule_c5():
    """C5: Same-process CAPTURE in {0, 1, 2} triplets (m1_traced) + epoch-matched m1_bare."""
    rng = random.Random(SEEDS["C5"])
    epochs = []
    for ep in range(4):
        deck = []
        for src in DEV_SOURCES:
            for p in (1, 2, 4):
                for j in range(4):
                    rep = ep * 4 + j
                    # Traced triplets: 4 warm triplets + 12 retained triplets = 48 calls
                    cmds = [
                        [0, 0, 0, 0, 0, 0],
                        [0, 0, 0, 1, 0, 0],
                        [0, 0, 0, 2, 0, 0],
                    ]
                    seq = _triplet_seq(rng, cmds, 4, 12)
                    deck.append(
                        {
                            "sub": "C5_traced",
                            "bin": "m1_traced",
                            "src": src,
                            "p": p,
                            "rep": rep,
                            "copies": 1,
                            "canary_iters": 0,
                            "direct_1t": False,
                            "pin_mode": "none",
                            "env": {"MIMALLOC_PURGE_DELAY": "-1"},
                            "aslr_off": False,
                            "pools": [seq],
                        }
                    )
                    # Epoch-matched bare binary reference (4 warm + 12 retained = 16 calls)
                    deck.append(
                        {
                            "sub": "C5_bare",
                            "bin": "m1_bare",
                            "src": src,
                            "p": p,
                            "rep": rep,
                            "copies": 1,
                            "canary_iters": 0,
                            "direct_1t": False,
                            "pin_mode": "none",
                            "env": {"MIMALLOC_PURGE_DELAY": "-1"},
                            "aslr_off": False,
                            "pools": [[[0, 0, 0, 0, 0, 0]] * 16],
                        }
                    )
        rng.shuffle(deck)
        epochs.append(deck)
    return epochs


def schedule(control: str, canary_table=None):
    if control == "C1":
        check(canary_table is not None, "C1 requires canary_table")
        return schedule_c1(canary_table)
    return {
        "C2": schedule_c2,
        "C3": schedule_c3,
        "C4": schedule_c4,
        "C5": schedule_c5,
    }[control]()


def plan_hash(control: str, canary_table=None) -> str:
    return hashlib.sha256(encode(schedule(control, canary_table))).hexdigest()
