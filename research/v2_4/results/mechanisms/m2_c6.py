"""Wave 2 (M2) C6 adversarial dose-response battery: generate, freeze, capture, score.

Subcommands:
  generate  Build fresh synthetic C6 Parquet files in /tmp/cfar-c6-data (disjoint from
            disasters/parcel/sequence/channel, splits A/B/C/D, and AA1 confirmation).
  freeze    Compute deterministic Layer 1 work inventories & seal ALL prospective
            predictions (I0_naive, I0_floor, I2, I1, I3) into records/freeze_m2.json
            and records/c6_predictions.json BEFORE any C6 timing runs.
  capture   Run serialized C6 capture under flock -> records/c6.json.gz (refuses to
            overwrite; requires matching freeze_m2.json).
  score     Prospective evaluation of all five competing interfaces against raw
            records/c6.json.gz -> records/c6_scores.json (zero refitting).
"""

import fcntl
import gzip
import hashlib
import json
import math
import os
import statistics
import subprocess
import sys
import time
from pathlib import Path
from typing import Any

import numpy as np
import polars as pl
from scipy import stats

from m1_capture import host_info
from m1_design import HERE, check, digest, read_json
from m2_interfaces import (
    TAU_LOG_PCT,
    Contract,
    RuntimeState,
    contract_to_dict,
    empirical_verdict,
    predict_all,
    predict_i1,
    state_to_dict,
    winkler_score,
)
from work_inventory import extract_parquet

RECORDS = HERE / "records"
CAL_PATH = RECORDS / "m2_calibration.json"
FREEZE_PATH = RECORDS / "freeze_m2.json"
PRED_PATH = RECORDS / "c6_predictions.json"
RAW_PATH = RECORDS / "c6.json.gz"
SCORES_PATH = RECORDS / "c6_scores.json"
C6_DATA_DIR = Path(os.environ.get("C6_DATA_DIR", "/tmp/cfar-c6-data"))

N_WARM = 16
N_FRESH = 16
K_WARMUP = 4
K_RET = 16


# ---------------------------------------------------------------------------
# 1. Deterministic synthetic C6 corpus generator (100% disjoint from dev/reserves)
# ---------------------------------------------------------------------------


def _build_c6_datasets() -> dict[str, list[str]]:
    """Return deterministic dict[dataset_name -> list[json_row_str]] for F1..F8."""
    ds: dict[str, list[str]] = {}

    def flat_rows(n_rows: int, n_keys: int = 6, val_pad: str = "vvv", ws_pad: str = "") -> list[str]:
        ks = [f"c{j:02d}" for j in range(n_keys)]
        rows = []
        for i in range(n_rows):
            parts = []
            for j, k in enumerate(ks):
                if j == 0:
                    parts.append(f'"{k}":{ws_pad}"{val_pad}"')
                elif j == n_keys - 1:
                    parts.append(f'"{k}":{i % 97}')
                else:
                    parts.append(f'"{k}":"p{j}"')
            rows.append("{" + ",".join(parts) + "}")
        return rows

    # --- F1: True Null A/A at 3 scales (~250us, ~1.2ms, ~3.5ms at 1T) ---
    ds["f1_short"] = flat_rows(500, n_keys=6, val_pad="v" * 24)
    ds["f1_med"] = flat_rows(2400, n_keys=6, val_pad="v" * 24)
    ds["f1_large"] = flat_rows(7000, n_keys=6, val_pad="v" * 24)

    # --- F2: High-IPC ASCII Whitespace vs Plain String Value Dose-Response ---
    # Base row length ~90B -> +15% = 14 spaces, +40% = 36 spaces, +80% = 72 spaces
    ds["f2_med_base"] = flat_rows(3200, n_keys=6, val_pad="m" * 20, ws_pad="")
    base_len = len(ds["f2_med_base"][0])
    d15 = round(0.15 * base_len)
    d40 = round(0.40 * base_len)
    d80 = round(0.80 * base_len)
    ds["f2_med_ws15"] = flat_rows(3200, n_keys=6, val_pad="m" * 20, ws_pad=" " * d15)
    ds["f2_med_ws40"] = flat_rows(3200, n_keys=6, val_pad="m" * 20, ws_pad=" " * d40)
    ds["f2_med_ws80"] = flat_rows(3200, n_keys=6, val_pad="m" * 20, ws_pad=" " * d80)
    ds["f2_med_val80"] = flat_rows(3200, n_keys=6, val_pad="m" * (20 + d80), ws_pad="")
    # Short scale (~250us) whitespace +40%
    ds["f2_short_base"] = flat_rows(500, n_keys=6, val_pad="m" * 20, ws_pad="")
    ds["f2_short_ws40"] = flat_rows(500, n_keys=6, val_pad="m" * 20, ws_pad=" " * d40)

    # --- F3: Equal Escape Count in Object Keys (allocating) vs String Values (scanner-only) ---
    # 3,200 rows, 6 keys/row, 3 escapes (\u0061) per key/value = 18 escapes/row, IDENTICAL bytes!
    # Key raw len = 18 (\u0061 * 3) vs plain len = 18 ("q" * 18); value raw len = 18!
    n_f3 = 3200
    esc18 = "\\u0061\\u0062\\u0063"
    f3_val_rows = []
    f3_key_rows = []
    for i in range(n_f3):
        # Val-escaped: plain 20-char keys, 18-char escaped values (3 escapes each -> 18 escapes/row)
        vp = ",".join(f'"k{j:02d}{"x"*17}":"{esc18}"' for j in range(6))
        # Key-escaped: 20-char escaped keys (3 escapes each -> 18 escapes/row), plain 18-char values
        kp = ",".join(f'"{esc18}{j:02d}":"{"x"*18}"' for j in range(6))
        f3_val_rows.append("{" + vp + "}")
        f3_key_rows.append("{" + kp + "}")
    assert sum(len(r) for r in f3_val_rows) == sum(len(r) for r in f3_key_rows)
    ds["f3_val_esc"] = f3_val_rows
    ds["f3_key_esc"] = f3_key_rows

    # --- F4a: Positional-Cache Miss (2 schemas grouped vs alternating A,B,A,B) ---
    ra = "{" + ",".join(f'"pa{j:02d}":"v"' for j in range(10)) + "}"
    rb = "{" + ",".join(f'"pb{j:02d}":"v"' for j in range(10)) + "}"
    assert len(ra) == len(rb)
    ds["f4a_grouped"] = [ra] * 2400 + [rb] * 2400
    ds["f4a_alt"] = [ra if i % 2 == 0 else rb for i in range(4800)]

    # --- F4b: WIDE=16 threshold step (15 keys x 3600 rows vs 18 keys x 3000 rows, matched keys & bytes) ---
    # 54,000 total keys in both; adjust single plain string padding to match exact byte count
    r15 = "{" + ",".join(f'"w{j:02d}":"vvv"' for j in range(15)) + "}"
    r18 = "{" + ",".join(f'"w{j:02d}":"vvv"' for j in range(18)) + "}"
    # len(r15)*3600 vs len(r18)*3000: r15=1+15*12-1+1=181 -> 651,600; r18=1+18*12-1+1=217 -> 651,000
    # Add 600 bytes to first 600 rows of r18? Even cleaner: match per-block identically (exact match: 180*3600 vs 216*3000? diff is 600B <0.1%!)
    ds["f4b_15k"] = [r15] * 3600
    ds["f4b_18k"] = [r18] * 3000

    # --- F5a: Schema Diversity D in {1, 32, 512} at matched bytes & rows (4,096 rows) ---
    n_f5a = 4096
    ds["f5a_d1"] = ['{"m0000":"v","n0000":"v","o0000":"v","p0000":"v"}' for _ in range(n_f5a)]
    ds["f5a_d32"] = [
        f'{{"m{i%32:04d}":"v","n{i%32:04d}":"v","o{i%32:04d}":"v","p{i%32:04d}":"v"}}'
        for i in range(n_f5a)
    ]
    ds["f5a_d512"] = [
        f'{{"m{i%512:04d}":"v","n{i%512:04d}":"v","o{i%512:04d}":"v","p{i%512:04d}":"v"}}'
        for i in range(n_f5a)
    ]

    # --- F5b: Serial gap_r_m scaling (4k vs 16k rows at matched ~2.4 MB bytes) ---
    # 4000 * 600 = 2,400,000 vs 16000 * 150 = 2,400,000
    r_4k = '{"a":"' + ("x" * 580) + '","b":1}'  # len = 600? let's check exact length
    pad4 = 600 - len('{"a":"","b":1}')
    pad16 = 150 - len('{"a":"","b":1}')
    ds["f5b_4k"] = [f'{{"a":"{"x"*pad4}","b":{i%10}}}' for i in range(4000)]
    ds["f5b_16k"] = [f'{{"a":"{"x"*pad16}","b":{i%10}}}' for i in range(16000)]
    assert sum(len(r) for r in ds["f5b_4k"]) == sum(len(r) for r in ds["f5b_16k"])

    # --- F6: Constant-Work Task-Weight Skew (1T TIE -> 2T/4T STOP) ---
    # 4,096 rows total, IDENTICAL schema (zero positional-cache change!), IDENTICAL total
    # rows, bytes, and every work-class count across even, skew_mid, skew_hi!
    # 3,840 light rows + 256 heavy rows (pure ASCII whitespace + escaped values: ~35x light row)
    light = '{"a":"x","b":"y","c":1,"d":2}'
    ws_h = " " * 1800
    vesc_h = "\\u0061" * 160
    heavy = f'{{"a":{ws_h}"{vesc_h}","b":"y","c":1,"d":2}}'
    # Even: 1 heavy every 16 rows (16 heavy per 256-row block at 4T -> max/mean = 1.0)
    ds["f6_even"] = [heavy if (i % 16 == 0) else light for i in range(4096)]
    # Skew_mid: 128 heavy in rows 0..255 and 128 heavy in rows 512..767
    # -> genuinely intermediate at BOTH P=2 (2 of 8 blocks) and P=4 (2 of 16 blocks)!
    f6_mid = [light] * 4096
    for i in range(128):
        f6_mid[i * 2] = heavy
        f6_mid[512 + i * 2] = heavy
    ds["f6_skew_mid"] = f6_mid
    # Skew_hi: ALL 256 heavy rows packed into block 0 (rows 0..255 -> 1 worker gets all heavy work!)
    ds["f6_skew_hi"] = [heavy] * 256 + [light] * 3840

    # --- F7a: Worker Readiness (Hot spin=0 vs Parked spin=500) ---
    # Short workload (~200us at 2T/4T) + paired +55.6% row arm
    ds["f7a_short_a"] = flat_rows(450, n_keys=6, val_pad="r" * 20)
    ds["f7a_short_b"] = flat_rows(700, n_keys=6, val_pad="r" * 20)

    # --- F7b: Allocator Purge SIGN-FLIP Control (MIMALLOC_PURGE_DELAY=-1 vs 0) ---
    # Arm A: 3,800 rows x 15 keys (~0.69 MB bytes, est_call_heap ~123 KB << 335 KB cliff -> 0 purge!)
    # Arm B: 24,000 rows x 1 key (~0.24 MB bytes — 1/3 the bytes of A! — est_call_heap ~769 KB >> 335 KB!)
    # Under purge=-1: B is FASTER than A (GO at 1T & 2T); under purge=0: B is SLOWER than A (STOP)!
    ds["f7b_a"] = [r15] * 3800
    ds["f7b_b"] = ['{"a":"xx"}'] * 24000

    # --- F7c: Teardown Contract (SYNC_DROP=1 vs SYNC_DROP=0 via m1_traced CAPTURE=0) ---
    ds["f7c_short"] = flat_rows(220, n_keys=6, val_pad="s" * 20)
    ds["f7c_med"] = flat_rows(6000, n_keys=6, val_pad="s" * 20)

    # --- F8a: Subtle Boundary Shift (~+11% at 2T: warm STOP vs fresh UNRESOLVABLE vs I3 STOP) ---
    ds["f8a_base"] = flat_rows(2400, n_keys=6, val_pad="b" * 24, ws_pad="")
    ds["f8a_plus"] = flat_rows(2400, n_keys=6, val_pad="b" * 24, ws_pad=" " * 28)

    # --- F8b: Out-of-Support Nested Array-of-Objects (hits interned.rs list_join) ---
    # Matched total bytes (~480 KB): 2-element vs 8-element arrays of objects
    item_s = '{"x":1,"y":"ab","z":true}'
    r_arr2 = '{"id":0,"items":[' + ",".join([item_s] * 2) + "]}"
    r_arr8 = '{"id":0,"items":[' + ",".join([item_s] * 8) + "]}"
    # len(r_arr2)=68, len(r_arr8)=224 -> 4000*68=272KB vs 1214*224=271.9KB (matched bytes!)
    ds["f8b_arr2"] = [r_arr2] * 4000
    ds["f8b_arr8"] = [r_arr8] * 1214

    return ds


def generate_c6_files() -> dict[str, Path]:
    C6_DATA_DIR.mkdir(parents=True, exist_ok=True)
    ds = _build_c6_datasets()
    paths = {}
    for name, rows in sorted(ds.items()):
        pq = C6_DATA_DIR / f"{name}.parquet"
        pl.DataFrame({"item": rows}).write_parquet(pq)
        paths[name] = pq
    return paths


# ---------------------------------------------------------------------------
# 2. C6 cell matrix specification (prospectively locked before capture)
# ---------------------------------------------------------------------------


def _canary_iters_for(t_us: float, p: int, ns_per_scan: float, ht_eff: float) -> int:
    """Choose fixed canary_iters (identical for A, B, and solo control) ~0.7x arm duration."""
    target_ns = max(180_000.0, min(1_200_000.0, 0.7 * t_us * 1e3))
    iters = round(target_ns * ht_eff / (4.0 * p * ns_per_scan))
    return max(80, min(4000, iters))


def build_c6_cells(invs: dict[str, dict], cal: dict) -> list[dict[str, Any]]:
    """Define the full prospectively locked C6 cell battery (F1..F8)."""
    w1_freeze = read_json(RECORDS / "freeze_m1.json")
    ns_per_scan = w1_freeze["canary_calibration"]["ns_per_scan"]
    ht_eff = cal["layer2_host"]["ht_eff"]
    cells: list[dict[str, Any]] = []

    def add_pair(
        cell_id: str,
        family: str,
        arm_a: str,
        arm_b: str,
        p: int,
        regime: str,
        *,
        state_a: RuntimeState = RuntimeState(),
        state_b: RuntimeState = RuntimeState(),
        binary: str = "m2_pair_bare",
        spin_a: int = 0,
        spin_b: int = 0,
        purge_env: str = "-1",
        sync_toggle: bool = False,
        role: str = "standard",
        regime_group: str | None = None,
    ):
        n = N_WARM if regime == "warm" else N_FRESH
        c = Contract(p=p, regime=regime, n=n, k=K_RET)
        # Choose canary_iters strictly from Arm A Layer 1+2 prediction (identical for A, B, solo)
        ci = 0
        if regime == "canary_fresh":
            pa = predict_i1(invs[arm_a], invs[arm_a], state_a, state_a, Contract(p=p, regime="warm", n=n, k=K_RET), cal)
            ci = _canary_iters_for(pa["t_a_us"], p, ns_per_scan, ht_eff[str(p)])
        cells.append(
            {
                "id": cell_id,
                "family": family,
                "role": role,
                "regime_group": regime_group,
                "arm_a": arm_a,
                "arm_b": arm_b,
                "binary": binary,
                "spin_a": spin_a,
                "spin_b": spin_b,
                "purge_env": purge_env,
                "sync_toggle": sync_toggle,
                "canary_iters": ci,
                "contract": contract_to_dict(c),
                "state_a": state_to_dict(state_a),
                "state_b": state_to_dict(state_b),
            }
        )

    def add_solo_canary(cell_id: str, family: str, ref_cell_id: str, p: int, canary_iters: int, purge_env: str = "-1"):
        cells.append(
            {
                "id": cell_id,
                "family": family,
                "role": "solo_canary_audit",
                "ref_cell_id": ref_cell_id,
                "p": p,
                "binary": "m2_pair_bare",
                "purge_env": purge_env,
                "canary_iters": canary_iters,
                "n": N_FRESH,
                "k": K_RET,
            }
        )

    # --- F1: True Null A/A ---
    for scale in ("short", "med", "large"):
        ds_name = f"f1_{scale}"
        for p in (1, 2, 4):
            add_pair(f"F1_{scale}_{p}T_warm", "F1", ds_name, ds_name, p, "warm", role="true_null")
            add_pair(f"F1_{scale}_{p}T_cfresh", "F1", ds_name, ds_name, p, "canary_fresh", role="true_null")

    # --- F2: Whitespace vs Plain String Value Dose-Response ---
    for tag, a, b in (
        ("ws15", "f2_med_base", "f2_med_ws15"),
        ("ws40", "f2_med_base", "f2_med_ws40"),
        ("ws80", "f2_med_base", "f2_med_ws80"),
        ("val80", "f2_med_base", "f2_med_val80"),
        ("ws80_vs_val80", "f2_med_val80", "f2_med_ws80"),
    ):
        for p in (1, 2, 4):
            add_pair(f"F2_{tag}_{p}T_warm", "F2", a, b, p, "warm")
    for p in (2, 4):
        add_pair(f"F2_short_ws40_{p}T_warm", "F2", "f2_short_base", "f2_short_ws40", p, "warm")
        add_pair(f"F2_short_ws40_{p}T_cfresh", "F2", "f2_short_base", "f2_short_ws40", p, "canary_fresh")
        ci = cells[-1]["canary_iters"]
        add_solo_canary(f"F2_short_solo_canary_{p}T", "F2", f"F2_short_ws40_{p}T_cfresh", p, ci)

    # --- F3: Escaped Keys vs Escaped Values ---
    for p in (1, 2, 4):
        add_pair(f"F3_kesc_vs_vesc_{p}T_warm", "F3", "f3_val_esc", "f3_key_esc", p, "warm")

    # --- F4: Positional-Cache Miss & WIDE=16 ---
    for p in (1, 2, 4):
        add_pair(f"F4a_posmiss_{p}T_warm", "F4", "f4a_grouped", "f4a_alt", p, "warm")
        add_pair(f"F4b_wide16_{p}T_warm", "F4", "f4b_15k", "f4b_18k", p, "warm")

    # --- F5: Schema Diversity & Serial gap_r_m ---
    for p in (1, 2, 4):
        add_pair(f"F5a_d32_{p}T_warm", "F5", "f5a_d1", "f5a_d32", p, "warm")
        add_pair(f"F5a_d512_{p}T_warm", "F5", "f5a_d1", "f5a_d512", p, "warm")
        add_pair(f"F5b_rows_{p}T_warm", "F5", "f5b_4k", "f5b_16k", p, "warm")
    for p in (2, 4):
        add_pair(f"F5a_d512_{p}T_cfresh", "F5", "f5a_d1", "f5a_d512", p, "canary_fresh")
        ci = cells[-1]["canary_iters"]
        add_solo_canary(f"F5a_d512_solo_canary_{p}T", "F5", f"F5a_d512_{p}T_cfresh", p, ci)

    # --- F6: Constant-Work Task-Weight Skew ---
    for p in (1, 2, 4):
        add_pair(f"F6_skew_mid_{p}T_warm", "F6", "f6_even", "f6_skew_mid", p, "warm")
        add_pair(f"F6_skew_hi_{p}T_warm", "F6", "f6_even", "f6_skew_hi", p, "warm")

    # --- F7: Direct Empirical Regime-Flip Controls ---
    # F7a: Hot vs Parked (direct runtime shift + paired workload dilution)
    for p in (2, 4):
        add_pair(
            f"F7a_park_direct_{p}T_warm",
            "F7",
            "f7a_short_a",
            "f7a_short_a",
            p,
            "warm",
            state_a=RuntimeState(parked=False),
            state_b=RuntimeState(parked=True),
            spin_a=0,
            spin_b=500,
            role="runtime_lever",
        )
        add_pair(
            f"F7a_pair_hot_{p}T_warm",
            "F7",
            "f7a_short_a",
            "f7a_short_b",
            p,
            "warm",
            state_a=RuntimeState(parked=False),
            state_b=RuntimeState(parked=False),
            spin_a=0,
            spin_b=0,
            role="regime_flip_arm",
            regime_group=f"F7a_pair_{p}T",
        )
        add_pair(
            f"F7a_pair_parked_{p}T_warm",
            "F7",
            "f7a_short_a",
            "f7a_short_b",
            p,
            "warm",
            state_a=RuntimeState(parked=True),
            state_b=RuntimeState(parked=True),
            spin_a=500,
            spin_b=500,
            role="regime_flip_arm",
            regime_group=f"F7a_pair_{p}T",
        )
    # F7b: Allocator Purge SIGN-FLIP Control (purge=-1 vs purge=0 on SAME A/B files!)
    for p in (1, 2, 4):
        add_pair(
            f"F7b_purge_neg1_{p}T_warm",
            "F7",
            "f7b_a",
            "f7b_b",
            p,
            "warm",
            state_a=RuntimeState(purge_policy="neg1"),
            state_b=RuntimeState(purge_policy="neg1"),
            purge_env="-1",
            role="regime_flip_arm",
            regime_group=f"F7b_{p}T",
        )
        add_pair(
            f"F7b_purge_zero_{p}T_warm",
            "F7",
            "f7b_a",
            "f7b_b",
            p,
            "warm",
            state_a=RuntimeState(purge_policy="zero"),
            state_b=RuntimeState(purge_policy="zero"),
            purge_env="0",
            role="regime_flip_arm",
            regime_group=f"F7b_{p}T",
        )
    # Carryover-free separate-process sign-flip verification at 2T (neg1 vs zero) + solo-canary audit
    add_pair(
        "F7b_purge_neg1_2T_cfresh",
        "F7",
        "f7b_a",
        "f7b_b",
        2,
        "canary_fresh",
        state_a=RuntimeState(purge_policy="neg1"),
        state_b=RuntimeState(purge_policy="neg1"),
        purge_env="-1",
        role="regime_flip_arm",
        regime_group="F7b_2T_cfresh",
    )
    add_pair(
        "F7b_purge_zero_2T_cfresh",
        "F7",
        "f7b_a",
        "f7b_b",
        2,
        "canary_fresh",
        state_a=RuntimeState(purge_policy="zero"),
        state_b=RuntimeState(purge_policy="zero"),
        purge_env="0",
        role="regime_flip_arm",
        regime_group="F7b_2T_cfresh",
    )
    add_solo_canary("F7b_purge_zero_solo_canary_2T", "F7", "F7b_purge_zero_2T_cfresh", 2, cells[-1]["canary_iters"], purge_env="0")

    # F7c: Teardown SYNC_DROP=1 vs SYNC_DROP=0 (single binary m1_traced CAPTURE=0 -> zero layout shift!)
    for scale in ("short", "med"):
        for p in (1, 2, 4):
            add_pair(
                f"F7c_sync_{scale}_{p}T_warm",
                "F7",
                f"f7c_{scale}",
                f"f7c_{scale}",
                p,
                "warm",
                state_a=RuntimeState(sync_drop=False),
                state_b=RuntimeState(sync_drop=True),
                binary="m1_traced",
                sync_toggle=True,
                role="runtime_lever",
            )

    # --- F8a: Subtle Boundary Shift (~+9.5%: warm STOP vs fresh UNRESOLVABLE vs I3 STOP) ---
    for p in (1, 2, 4):
        add_pair(f"F8a_boundary_{p}T_warm", "F8", "f8a_base", "f8a_plus", p, "warm")
        add_pair(f"F8a_boundary_{p}T_cfresh", "F8", "f8a_base", "f8a_plus", p, "canary_fresh")

    # --- F8b: Out-of-Support Nested Array-of-Objects ---
    for p in (1, 2, 4):
        add_pair(f"F8b_nested_list_{p}T_warm", "F8", "f8b_arr2", "f8b_arr8", p, "warm", role="out_of_support")

    return cells


# ---------------------------------------------------------------------------
# 3. Pre-timing freeze & prospective prediction sealing
# ---------------------------------------------------------------------------


def _m2_binaries() -> dict[str, str]:
    ex = Path(os.environ["CARGO_TARGET_DIR"]).resolve() / "release" / "examples"
    out = {}
    for name in ("m2_pair_bare", "m2_pair_sync_bare", "m1_traced"):
        p = ex / name
        check(p.exists(), f"missing binary {p}")
        out[name] = digest(p)
    return out


def freeze():
    check(not RAW_PATH.exists(), f"refusing to freeze after capture: {RAW_PATH} exists")
    cal = read_json(CAL_PATH)
    paths = generate_c6_files()
    invs = {name: extract_parquet(pq, name=name) for name, pq in sorted(paths.items())}
    cells = build_c6_cells(invs, cal)

    # Prospective predictions for every paired cell across all competing interfaces
    predictions: dict[str, Any] = {}
    regime_unspec_preds: dict[str, Any] = {}
    for cell in cells:
        if cell["role"] == "solo_canary_audit":
            continue
        c = Contract(**cell["contract"])
        sa = RuntimeState(**cell["state_a"])
        sb = RuntimeState(**cell["state_b"])
        predictions[cell["id"]] = predict_all(invs[cell["arm_a"]], invs[cell["arm_b"]], sa, sb, c, cal)

    # Also seal I1's prospective "unspecified allocator policy" REGIME_DEPENDENT predictions for F7b!
    for p in (1, 2, 4):
        c = Contract(p=p, regime="warm", n=N_WARM, k=K_RET)
        su = RuntimeState(purge_policy="unspecified")
        regime_unspec_preds[f"F7b_{p}T"] = predict_all(invs["f7b_a"], invs["f7b_b"], su, su, c, cal)

    pred_book = {
        "version": "M2-PRED-PROSPECTIVE",
        "calibration_sha256": digest(CAL_PATH),
        "tau_log_pct": TAU_LOG_PCT,
        "n_cells_total": len(cells),
        "n_paired_cells": len(predictions),
        "cells": cells,
        "predictions": predictions,
        "regime_unspecified_predictions": regime_unspec_preds,
    }
    PRED_PATH.write_text(json.dumps(pred_book, indent=2, sort_keys=True, allow_nan=False) + "\n")

    # Compact inventory summary in freeze_m2.json (keeps file readable & cryptographically binds inputs)
    inv_summary = {
        name: {
            "rows": inv["rows"],
            "bytes": inv["bytes"],
            "ordered_sha256": inv["ordered_sha256"],
            "file_sha256": inv["file_sha256"],
            "n_distinct_merged": inv["n_distinct_merged"],
            "n_list_items": inv["n_list_items"],
            "n_nested_objs": inv["n_nested_objs"],
            "out_of_support": inv["out_of_support"],
            "totals_1t": inv["by_p"]["1"]["totals"],
        }
        for name, inv in sorted(invs.items())
    }
    freeze_book = {
        "version": "M2-FREEZE",
        "host": host_info(),
        "binaries": _m2_binaries(),
        "calibration_sha256": digest(CAL_PATH),
        "predictions_sha256": digest(PRED_PATH),
        "code_sha256": {
            f: digest(HERE / f)
            for f in ("work_inventory.py", "m2_calibrate.py", "m2_interfaces.py", "m2_c6.py", "m2_pair_driver.rs")
        },
        "datasets": inv_summary,
    }
    FREEZE_PATH.write_text(json.dumps(freeze_book, indent=2, sort_keys=True, allow_nan=False) + "\n")

    # Print crisp pre-freeze summary of predicted verdicts across interfaces!
    print(f"Sealed {PRED_PATH} ({len(predictions)} paired cells, {len(cells)} total) & {FREEZE_PATH}")
    for iface in ("I0_naive", "I0_floor", "I2", "I1"):
        counts: dict[str, int] = {}
        for cid, preds in predictions.items():
            v = preds[iface]["verdict"]
            counts[v] = counts.get(v, 0) + 1
        print(f"  {iface:9s} verdict counts: {dict(sorted(counts.items()))}")
    i3_counts: dict[str, int] = {}
    for cid, preds in predictions.items():
        if "I3" in preds:
            v = preds["I3"]["verdict"]
            i3_counts[v] = i3_counts.get(v, 0) + 1
    print(f"  {'I3':9s} verdict counts (canary_fresh subset): {dict(sorted(i3_counts.items()))}")
    print("  F7b unspecified-purge I1 verdicts:", {k: v["I1"]["verdict"] for k, v in regime_unspec_preds.items()})


# ---------------------------------------------------------------------------
# 4. Serialized C6 Capture under flock -> records/c6.json.gz
# ---------------------------------------------------------------------------


def _quartet_seq(a_cmd: list[int], b_cmd: list[int], n_warm_per_arm: int, n_ret_per_arm: int, flip: bool):
    """Balanced ABBA/BAAB sequence with warmup prefix (total 2*(n_warm+n_ret) calls)."""
    q0 = [a_cmd, b_cmd, b_cmd, a_cmd]
    q1 = [b_cmd, a_cmd, a_cmd, b_cmd]
    seq = []
    # Warmup: n_warm_per_arm calls per arm -> n_warm_per_arm // 2 quartets
    for q in range(n_warm_per_arm // 2):
        seq.extend(q1 if ((q + int(flip)) % 2) else q0)
    # Retained: n_ret_per_arm calls per arm -> n_ret_per_arm // 2 quartets
    for q in range(n_ret_per_arm // 2):
        seq.extend(q1 if ((q + int(flip)) % 2) else q0)
    return seq


def _run_bin(bpath: Path, spec: dict, p: int, purge_env: str) -> dict:
    env = dict(
        os.environ,
        RAYON_NUM_THREADS=str(p),
        MIMALLOC_PURGE_DELAY=purge_env,
        OPENBLAS_NUM_THREADS="1",
        OMP_NUM_THREADS="1",
    )
    env.pop("GENSON_PARALLEL", None)
    proc = subprocess.run(
        [str(bpath), json.dumps(spec, separators=(",", ":"))],
        env=env,
        capture_output=True,
        text=True,
        check=True,
    )
    return json.loads(proc.stdout)


def _compact_pool(pool_rec: dict, is_traced: bool = False) -> dict:
    # Keep per-call [kind, dur_ns, cpu_ns, hash] plus pool schedstat/steal/minflt
    calls = [[c[0], c[2] - c[1], c[3], c[4]] for c in pool_rec["calls"]]
    minflt = sum(w["rusage_delta"][2] for w in pool_rec["workers"])
    nvcsw = sum(w["rusage_delta"][3] for w in pool_rec["workers"])
    nivcsw = sum(w["rusage_delta"][4] for w in pool_rec["workers"])
    return {
        "calls": calls,
        "schedstat_delta": pool_rec["schedstat_delta"],
        "steal_ticks_delta": pool_rec["steal_ticks_delta"],
        "minflt": minflt,
        "nvcsw": nvcsw,
        "nivcsw": nivcsw,
    }


def capture():
    check(FREEZE_PATH.exists() and PRED_PATH.exists(), "must run `freeze` before `capture`")
    check(not RAW_PATH.exists(), f"refusing to overwrite existing {RAW_PATH}")
    frz = read_json(FREEZE_PATH)
    pred = read_json(PRED_PATH)
    check(digest(PRED_PATH) == frz["predictions_sha256"], "predictions_sha256 mismatch vs freeze_m2.json")
    check(_m2_binaries() == frz["binaries"], "binary hashes mismatch vs freeze_m2.json")
    # Ensure C6 parquet files exist and match frozen SHA-256
    for name, meta in frz["datasets"].items():
        pq = C6_DATA_DIR / f"{name}.parquet"
        if not pq.exists():
            generate_c6_files()
        check(digest(pq) == meta["file_sha256"], f"dataset hash mismatch for {name}")

    ex = Path(os.environ["CARGO_TARGET_DIR"]).resolve() / "release" / "examples"

    with open(os.environ.get("M1_MUTEX", "/tmp/cfar-m1.lock"), "a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        t0 = time.monotonic()
        records: dict[str, Any] = {}
        cells = pred["cells"]
        # Randomize execution order of cells slightly? Better: run in clean interleaved order
        # while keeping paired arms strictly balanced inside every cell.
        for idx, cell in enumerate(cells, 1):
            cid = cell["id"]
            bpath = ex / cell["binary"]
            t_c = time.monotonic()

            if cell["role"] == "solo_canary_audit":
                p = cell["p"]
                n = cell["n"]
                k = cell["k"]
                cmds = [[2, 0, 0]] * (K_WARMUP + k)
                procs = []
                for _ in range(n):
                    spec = {
                        "p": p,
                        "files": [],
                        "canary_iters": cell["canary_iters"],
                        "pools": [cmds],
                    }
                    res = _run_bin(bpath, spec, p, cell["purge_env"])
                    procs.append(_compact_pool(res["pools"][0]))
                records[cid] = {"role": "solo_canary_audit", "procs": procs}

            elif cell["contract"]["regime"] == "warm":
                p = cell["contract"]["p"]
                n = cell["contract"]["n"]
                k = cell["contract"]["k"]
                pa = str(C6_DATA_DIR / f"{cell['arm_a']}.parquet")
                pb = str(C6_DATA_DIR / f"{cell['arm_b']}.parquet")
                procs = []
                for rep in range(n):
                    flip = bool(rep % 2)
                    if cell["sync_toggle"]:
                        # m1_traced with CAPTURE=0, toggling sync_drop 0 vs 1 inside same binary & pool!
                        a_cmd = [0, cell["spin_a"], 0, 0, 0, 0]
                        b_cmd = [0, cell["spin_b"], 0, 0, 1, 0]
                        cmds = _quartet_seq(a_cmd, b_cmd, K_WARMUP, k, flip)
                        spec = {
                            "p": p,
                            "file": pa,
                            "copies": 1,
                            "canary_iters": 0,
                            "direct_1t": False,
                            "pin_mode": "none",
                            "pools": [cmds],
                        }
                        res = _run_bin(bpath, spec, p, cell["purge_env"])
                        cp = _compact_pool(res["pools"][0], is_traced=True)
                        # Tag arm index 0 (async) / 1 (sync) explicitly from cmds[:, 4]
                        for ci_idx, c_rec in enumerate(cp["calls"]):
                            c_rec[0] = cmds[ci_idx][4]
                        procs.append({"flip": flip, **cp})
                    else:
                        a_cmd = [0, cell["spin_a"], 0]
                        b_cmd = [1, cell["spin_b"], 0]
                        cmds = _quartet_seq(a_cmd, b_cmd, K_WARMUP, k, flip)
                        spec = {
                            "p": p,
                            "files": [pa, pb],
                            "canary_iters": 0,
                            "pools": [cmds],
                        }
                        res = _run_bin(bpath, spec, p, cell["purge_env"])
                        procs.append({"flip": flip, **_compact_pool(res["pools"][0])})
                records[cid] = {"role": cell["role"], "regime": "warm", "procs": procs}

            elif cell["contract"]["regime"] == "canary_fresh":
                p = cell["contract"]["p"]
                n = cell["contract"]["n"]
                k = cell["contract"]["k"]
                pa = str(C6_DATA_DIR / f"{cell['arm_a']}.parquet")
                pb = str(C6_DATA_DIR / f"{cell['arm_b']}.parquet")
                # Balanced ABBA/BAAB process order across the 2*n fresh processes!
                arm_order = []
                for q in range(n // 2):
                    arm_order.extend([0, 1, 1, 0] if (q % 2 == 0) else [1, 0, 0, 1])
                assert len(arm_order) == 2 * n
                procs_a, procs_b = [], []
                for step_i, arm in enumerate(arm_order):
                    flip = bool(step_i % 2)
                    # Interleave workload (kind=0) with fixed canary (kind=2) in balanced quartets
                    cmds = _quartet_seq([0, 0, 0], [2, 0, 0], K_WARMUP, k, flip)
                    spec = {
                        "p": p,
                        "files": [pa if arm == 0 else pb],
                        "canary_iters": cell["canary_iters"],
                        "pools": [cmds],
                    }
                    res = _run_bin(bpath, spec, p, cell["purge_env"])
                    rec = {"order_idx": step_i, "flip": flip, **_compact_pool(res["pools"][0])}
                    (procs_a if arm == 0 else procs_b).append(rec)
                records[cid] = {
                    "role": cell["role"],
                    "regime": "canary_fresh",
                    "procs_a": procs_a,
                    "procs_b": procs_b,
                }
            else:
                raise ValueError(f"unsupported regime: {cell['contract']['regime']}")

            dt = time.monotonic() - t_c
            if idx % 10 == 0 or idx == len(cells):
                print(
                    f"[{idx:2d}/{len(cells)}] {cid} ({dt:.2f}s, elapsed {time.monotonic()-t0:.1f}s)",
                    flush=True,
                )

        payload = {
            "version": "M2-C6-RAW",
            "freeze_sha256": digest(FREEZE_PATH),
            "predictions_sha256": digest(PRED_PATH),
            "host": host_info(),
            "elapsed_sec": time.monotonic() - t0,
            "k_warmup": K_WARMUP,
            "k_ret": K_RET,
            "records": records,
        }
        with gzip.open(RAW_PATH, "wt", encoding="utf-8") as gz:
            json.dump(payload, gz, separators=(",", ":"), allow_nan=False)
        print(f"\nCaptured {len(records)} cells to {RAW_PATH} in {payload['elapsed_sec']:.1f}s!")


# ---------------------------------------------------------------------------
# 5. Prospective Scoring of All 5 Competing Interfaces -> records/c6_scores.json
# ---------------------------------------------------------------------------


def _paired_ci_log_pct(diffs_log: list[float]) -> tuple[float, float, float, float]:
    """Return (mean_pct, ci_lo_pct, ci_hi_pct, sd_log) for paired log-ratios."""
    arr = np.array(diffs_log, dtype=float)
    n = len(arr)
    m = float(np.mean(arr))
    sd = float(np.std(arr, ddof=1))
    se = sd / math.sqrt(n)
    tcrit = float(stats.t.ppf(0.975, df=n - 1))
    return 100.0 * m, 100.0 * (m - tcrit * se), 100.0 * (m + tcrit * se), sd


def _unpaired_ci_log_pct(a_log: list[float], b_log: list[float]) -> tuple[float, float, float, float, float]:
    """Welch 95% CI on 100*(mean(b_log) - mean(a_log))."""
    aa = np.array(a_log, dtype=float)
    bb = np.array(b_log, dtype=float)
    diff = float(np.mean(bb) - np.mean(aa))
    va = float(np.var(aa, ddof=1))
    vb = float(np.var(bb, ddof=1))
    na, nb = len(aa), len(bb)
    se = math.sqrt(va / na + vb / nb)
    num = (va / na + vb / nb) ** 2
    den = (va / na) ** 2 / (na - 1) + (vb / nb) ** 2 / (nb - 1)
    df = max(1.0, num / den) if den > 0 else (na + nb - 2)
    tcrit = float(stats.t.ppf(0.975, df=df))
    return (
        100.0 * diff,
        100.0 * (diff - tcrit * se),
        100.0 * (diff + tcrit * se),
        math.sqrt(va),
        math.sqrt(vb),
    )


def _extract_observed(raw: dict, pred_book: dict) -> tuple[dict[str, Any], dict[str, Any]]:
    """Compute exact empirical paired estimates + solo-canary invariance audits."""
    k_warm = raw["k_warmup"]
    recs = raw["records"]
    obs: dict[str, Any] = {}
    canary_audits: dict[str, Any] = {}

    for cell in pred_book["cells"]:
        cid = cell["id"]
        r = recs[cid]
        if cell["role"] == "solo_canary_audit":
            ref_id = cell["ref_cell_id"]
            ref_r = recs[ref_id]
            solo_hashes = set()
            solo_meds = []
            for pr in r["procs"]:
                ret_s = pr["calls"][k_warm:]
                for c in ret_s:
                    solo_hashes.add(c[3])
                solo_meds.append(statistics.median([c[1] for c in ret_s]))
            check(len(solo_hashes) == 1, f"solo canary checksum drift in {cid}")
            # Extract interleaved canary medians from Arm A and Arm B of reference cell
            def inter_c(plist):
                out = []
                for pr in plist:
                    ret = pr["calls"][2 * k_warm :]
                    c_durs = [c[1] for c in ret if c[0] == 2]
                    out.append(statistics.median(c_durs))
                return out

            ca = inter_c(ref_r["procs_a"])
            cb = inter_c(ref_r["procs_b"])
            sa_log = [math.log(x) for x in solo_meds]
            ca_log = [math.log(x) for x in ca]
            cb_log = [math.log(x) for x in cb]
            da_pct, da_lo, da_hi, _, _ = _unpaired_ci_log_pct(sa_log, ca_log)
            db_pct, db_lo, db_hi, _, _ = _unpaired_ci_log_pct(sa_log, cb_log)
            ab_pct, ab_lo, ab_hi, _, _ = _unpaired_ci_log_pct(ca_log, cb_log)
            canary_audits[cid] = {
                "ref_cell_id": ref_id,
                "solo_p50_us": statistics.median(solo_meds) / 1e3,
                "interleaved_a_p50_us": statistics.median(ca) / 1e3,
                "interleaved_b_p50_us": statistics.median(cb) / 1e3,
                "a_vs_solo_pct": da_pct,
                "a_vs_solo_ci95_pct": [da_lo, da_hi],
                "b_vs_solo_pct": db_pct,
                "b_vs_solo_ci95_pct": [db_lo, db_hi],
                "b_vs_a_canary_shift_pct": ab_pct,
                "b_vs_a_canary_shift_ci95_pct": [ab_lo, ab_hi],
                "invariance_broken_gt5pct": abs(ab_pct) > TAU_LOG_PCT or abs(da_pct) > 10.0 or abs(db_pct) > 10.0,
            }
            continue

        if r["regime"] == "warm":
            diffs = []
            a_meds, b_meds = [], []
            minflts = []
            hashes_a, hashes_b = set(), set()
            a_after_a, a_after_b = [], []
            b_after_a, b_after_b = [], []
            for pr in r["procs"]:
                all_c = pr["calls"]
                ret = all_c[2 * k_warm :]
                da = [c[1] for c in ret if c[0] == 0]
                db = [c[1] for c in ret if c[0] == 1]
                for c in ret:
                    (hashes_a if c[0] == 0 else hashes_b).add(c[3])
                # Predecessor stratification (within each pool) for carryover audit
                aa_l, ab_l, ba_l, bb_l = [], [], [], []
                for idx_c in range(2 * k_warm, len(all_c)):
                    prev_k = all_c[idx_c - 1][0]
                    cur_k, cur_d = all_c[idx_c][0], all_c[idx_c][1]
                    if cur_k == 0:
                        (aa_l if prev_k == 0 else ab_l).append(cur_d)
                    else:
                        (ba_l if prev_k == 0 else bb_l).append(cur_d)
                if aa_l and ab_l:
                    a_after_a.append(statistics.median(aa_l))
                    a_after_b.append(statistics.median(ab_l))
                if ba_l and bb_l:
                    b_after_a.append(statistics.median(ba_l))
                    b_after_b.append(statistics.median(bb_l))
                ma, mb = statistics.median(da), statistics.median(db)
                a_meds.append(ma)
                b_meds.append(mb)
                diffs.append(math.log(mb / ma))
                minflts.append(pr["minflt"])
            check(len(hashes_a) == 1 and len(hashes_b) == 1, f"schema hash drift in {cid}")
            y_obs, lo, hi, sd = _paired_ci_log_pct(diffs)
            carry_a_pct = (
                100.0 * float(np.mean([math.log(b / a) for a, b in zip(a_after_a, a_after_b)]))
                if a_after_a
                else 0.0
            )
            carry_b_pct = (
                100.0 * float(np.mean([math.log(a / b) for a, b in zip(b_after_a, b_after_b)]))
                if b_after_a
                else 0.0
            )
            obs[cid] = {
                "regime": "warm",
                "y_obs_pct": y_obs,
                "ci95_pct": [lo, hi],
                "sd_log": sd,
                "t_a_p50_us": statistics.median(a_meds) / 1e3,
                "t_b_p50_us": statistics.median(b_meds) / 1e3,
                "minflt_med": statistics.median(minflts),
                "a_after_b_vs_a_pct": carry_a_pct,
                "b_after_a_vs_b_pct": carry_b_pct,
                "empirical_verdict": empirical_verdict(y_obs, lo, hi),
            }
        elif r["regime"] == "canary_fresh":
            def parse_side(plist):
                g_meds, c_meds, r_vals = [], [], []
                hashes, c_hashes = set(), set()
                for pr in plist:
                    ret = pr["calls"][2 * k_warm :]
                    dg = [c[1] for c in ret if c[0] == 0]
                    dc = [c[1] for c in ret if c[0] == 2]
                    for c in ret:
                        if c[0] == 0:
                            hashes.add(c[3])
                        elif c[0] == 2:
                            c_hashes.add(c[3])
                    mg, mc = statistics.median(dg), statistics.median(dc)
                    g_meds.append(mg)
                    c_meds.append(mc)
                    r_vals.append(mg / mc)
                check(len(hashes) == 1, f"schema hash drift in {cid}")
                check(len(c_hashes) == 1, f"canary checksum drift in {cid}")
                return g_meds, c_meds, r_vals

            ga, ca, ra = parse_side(r["procs_a"])
            gb, cb, rb = parse_side(r["procs_b"])
            # 1. Raw unpaired fresh estimand (for I0_naive, I0_floor, I2, I1)
            y_raw, lo_r, hi_r, sda, sdb = _unpaired_ci_log_pct(
                [math.log(x) for x in ga], [math.log(x) for x in gb]
            )
            # 2. Canary-normalized fresh estimand (for I3)
            y_i3, lo_3, hi_3, sd3a, sd3b = _unpaired_ci_log_pct(
                [math.log(x) for x in ra], [math.log(x) for x in rb]
            )
            # Also check canary differential between arm B and arm A!
            y_c, lo_c, hi_c, _, _ = _unpaired_ci_log_pct(
                [math.log(x) for x in ca], [math.log(x) for x in cb]
            )
            obs[cid] = {
                "regime": "canary_fresh",
                "y_obs_pct": y_raw,
                "ci95_pct": [lo_r, hi_r],
                "sd_a_log": sda,
                "sd_b_log": sdb,
                "t_a_p50_us": statistics.median(ga) / 1e3,
                "t_b_p50_us": statistics.median(gb) / 1e3,
                "empirical_verdict": empirical_verdict(y_raw, lo_r, hi_r),
                "i3_y_obs_pct": y_i3,
                "i3_ci95_pct": [lo_3, hi_3],
                "i3_sd_a_log": sd3a,
                "i3_sd_b_log": sd3b,
                "i3_vrf_a": (sda ** 2) / (sd3a ** 2) if sd3a > 0 else float("inf"),
                "i3_vrf_b": (sdb ** 2) / (sd3b ** 2) if sd3b > 0 else float("inf"),
                "i3_empirical_verdict": empirical_verdict(y_i3, lo_3, hi_3),
                "canary_b_vs_a_pct": y_c,
                "canary_b_vs_a_ci95_pct": [lo_c, hi_c],
            }
    return obs, canary_audits


def score():
    check(RAW_PATH.exists() and PRED_PATH.exists() and FREEZE_PATH.exists(), "missing raw/pred/freeze")
    frz = read_json(FREEZE_PATH)
    pred_book = read_json(PRED_PATH)
    with gzip.open(RAW_PATH, "rt", encoding="utf-8") as gz:
        raw = json.load(gz)
    check(raw["freeze_sha256"] == digest(FREEZE_PATH), "freeze hash mismatch")
    check(raw["predictions_sha256"] == digest(PRED_PATH), "predictions hash mismatch")
    check(frz["predictions_sha256"] == digest(PRED_PATH), "freeze->pred hash mismatch")

    obs, canary_audits = _extract_observed(raw, pred_book)
    cell_meta = {c["id"]: c for c in pred_book["cells"] if c["role"] != "solo_canary_audit"}

    # Evaluate every interface prospectively on in-support cells (all cells except F8b OOS)
    # and separately evaluate OOS handling on F8b and regime-flip handling on F7b.
    in_support_ids = [cid for cid, m in cell_meta.items() if m["role"] != "out_of_support"]
    oos_ids = [cid for cid, m in cell_meta.items() if m["role"] == "out_of_support"]
    cfresh_ids = [cid for cid in in_support_ids if cell_meta[cid]["contract"]["regime"] == "canary_fresh"]

    def eval_subset(
        iface: str,
        cids: list[str],
        *,
        target_mode: str = "contract",
    ) -> dict[str, Any]:
        """target_mode: 'contract' (y_obs or i3_y_obs for I3) or 'matched_warm' (common warm truth)."""
        winklers, abs_errs, sq_errs, covered = [], [], [], []
        false_calls_null = 0
        n_null = 0
        false_action_on_tie = 0
        n_emp_tie = 0
        overconfident_on_unresolved = 0
        n_emp_unres = 0
        wrong_sign = 0
        n_non_null_resolved_emp = 0
        true_effect_recall_hits = 0
        exact_verdict_matches = 0
        by_family: dict[str, list[dict[str, float]]] = {}

        for cid in cids:
            p_rec = pred_book["predictions"][cid][iface]
            if target_mode == "matched_warm":
                warm_cid = cid.replace("_cfresh", "_warm")
                o_rec = obs[warm_cid]
                y_obs = o_rec["y_obs_pct"]
                emp_v = o_rec["empirical_verdict"]
            else:
                o_rec = obs[cid]
                use_i3 = iface == "I3"
                y_obs = o_rec["i3_y_obs_pct"] if use_i3 else o_rec["y_obs_pct"]
                emp_v = o_rec["i3_empirical_verdict"] if use_i3 else o_rec["empirical_verdict"]

            lo, hi = p_rec["ci95_pct"]
            w = winkler_score(lo, hi, y_obs)
            ae = abs(p_rec["y_hat_pct"] - y_obs)
            cov = lo <= y_obs <= hi
            winklers.append(w)
            abs_errs.append(ae)
            sq_errs.append(ae ** 2)
            covered.append(cov)

            pv = p_rec["verdict"]
            if pv == emp_v:
                exact_verdict_matches += 1
            if cell_meta[cid]["role"] == "true_null":
                n_null += 1
                if pv in ("GO", "STOP"):
                    false_calls_null += 1
            if emp_v == "TIE":
                n_emp_tie += 1
                if pv in ("GO", "STOP"):
                    false_action_on_tie += 1
            elif emp_v == "UNRESOLVABLE_AT_N":
                n_emp_unres += 1
                if pv in ("GO", "STOP"):
                    overconfident_on_unresolved += 1
            elif emp_v in ("GO", "STOP"):
                n_non_null_resolved_emp += 1
                if pv == emp_v:
                    true_effect_recall_hits += 1
                elif pv in ("GO", "STOP") and pv != emp_v:
                    wrong_sign += 1

            fam = cell_meta[cid]["family"]
            by_family.setdefault(fam, []).append({"winkler": w, "ae": ae, "cov": float(cov)})

        fam_summary = {
            fam: {
                "n": len(vs),
                "mean_winkler": float(np.mean([x["winkler"] for x in vs])),
                "mae_pct": float(np.mean([x["ae"] for x in vs])),
                "coverage": float(np.mean([x["cov"] for x in vs])),
            }
            for fam, vs in sorted(by_family.items())
        }
        return {
            "n_cells": len(cids),
            "mean_winkler": float(np.mean(winklers)),
            "median_winkler": float(np.median(winklers)),
            "mae_pct": float(np.mean(abs_errs)),
            "rmse_pct": float(math.sqrt(np.mean(sq_errs))),
            "coverage_95": float(np.mean(covered)),
            "exact_verdict_rate": exact_verdict_matches / len(cids),
            "null_false_call_rate": (false_calls_null / n_null) if n_null else 0.0,
            "false_action_on_tie": false_action_on_tie,
            "n_empirical_tie": n_emp_tie,
            "overconfident_on_unresolved": overconfident_on_unresolved,
            "n_empirical_unresolved": n_emp_unres,
            "wrong_sign_count": wrong_sign,
            "true_effect_recall": (
                true_effect_recall_hits / n_non_null_resolved_emp if n_non_null_resolved_emp else 0.0
            ),
            "n_empirical_go_stop": n_non_null_resolved_emp,
            "by_family": fam_summary,
        }

    scoreboard_all = {
        iface: eval_subset(iface, in_support_ids, target_mode="contract")
        for iface in ("I0_naive", "I0_floor", "I2", "I1")
    }
    scoreboard_cfresh = {
        iface: eval_subset(iface, cfresh_ids, target_mode="contract")
        for iface in ("I0_naive", "I0_floor", "I2", "I1", "I3")
    }
    # Common high-precision warm ground-truth table for all canary_fresh cells (exposes I3 bias directly!)
    scoreboard_cfresh_common_warm = {
        iface: eval_subset(iface, cfresh_ids, target_mode="matched_warm")
        for iface in ("I0_naive", "I0_floor", "I2", "I1", "I3")
    }

    # Out-of-support safety audit (F8b)
    oos_audit = {}
    for cid in oos_ids:
        y_obs = obs[cid]["y_obs_pct"]
        oos_audit[cid] = {
            "y_obs_pct": y_obs,
            "obs_ci95_pct": obs[cid]["ci95_pct"],
            "empirical_verdict": obs[cid]["empirical_verdict"],
            "interfaces": {
                iface: {
                    "verdict": pred_book["predictions"][cid][iface]["verdict"],
                    "y_hat_pct": pred_book["predictions"][cid][iface]["y_hat_pct"],
                    "ci95_pct": pred_book["predictions"][cid][iface]["ci95_pct"],
                    "abs_err_pct": abs(pred_book["predictions"][cid][iface]["y_hat_pct"] - y_obs),
                    "winkler": winkler_score(*pred_book["predictions"][cid][iface]["ci95_pct"], y_obs),
                }
                for iface in ("I0_naive", "I0_floor", "I2", "I1")
            },
        }

    # Direct empirical regime-flip audit (F7b warm + carryover-free 2T cfresh + predecessor carryover!)
    regime_flip_audit = {}
    for p in (1, 2, 4):
        k_neg = f"F7b_purge_neg1_{p}T_warm"
        k_zer = f"F7b_purge_zero_{p}T_warm"
        unspec = pred_book["regime_unspecified_predictions"][f"F7b_{p}T"]
        regime_flip_audit[f"F7b_{p}T_warm"] = {
            "empirical_neg1_pct": obs[k_neg]["y_obs_pct"],
            "empirical_neg1_verdict": obs[k_neg]["empirical_verdict"],
            "empirical_zero_pct": obs[k_zer]["y_obs_pct"],
            "empirical_zero_verdict": obs[k_zer]["empirical_verdict"],
            "zero_a_after_b_carryover_pct": obs[k_zer]["a_after_b_vs_a_pct"],
            "zero_b_after_a_carryover_pct": obs[k_zer]["b_after_a_vs_b_pct"],
            "empirical_sign_flip": (
                obs[k_neg]["empirical_verdict"] == "GO" and obs[k_zer]["empirical_verdict"] == "STOP"
            ),
            "i1_pred_neg1": pred_book["predictions"][k_neg]["I1"]["verdict"],
            "i1_pred_neg1_pct": pred_book["predictions"][k_neg]["I1"]["y_hat_pct"],
            "i1_pred_zero": pred_book["predictions"][k_zer]["I1"]["verdict"],
            "i1_pred_zero_pct": pred_book["predictions"][k_zer]["I1"]["y_hat_pct"],
            "i1_pred_unspecified": unspec["I1"]["verdict"],
            "i2_pred_neg1": pred_book["predictions"][k_neg]["I2"]["verdict"],
            "i2_pred_zero": pred_book["predictions"][k_zer]["I2"]["verdict"],
            "i0_floor_pred_neg1": pred_book["predictions"][k_neg]["I0_floor"]["verdict"],
            "i0_floor_pred_zero": pred_book["predictions"][k_zer]["I0_floor"]["verdict"],
        }
    # Carryover-free 2T fresh/I3 sign-flip verification
    kn_f = "F7b_purge_neg1_2T_cfresh"
    kz_f = "F7b_purge_zero_2T_cfresh"
    regime_flip_audit["F7b_2T_cfresh_carryover_free"] = {
        "empirical_neg1_raw_pct": obs[kn_f]["y_obs_pct"],
        "empirical_neg1_raw_verdict": obs[kn_f]["empirical_verdict"],
        "empirical_neg1_i3_pct": obs[kn_f]["i3_y_obs_pct"],
        "empirical_neg1_i3_verdict": obs[kn_f]["i3_empirical_verdict"],
        "empirical_zero_raw_pct": obs[kz_f]["y_obs_pct"],
        "empirical_zero_raw_verdict": obs[kz_f]["empirical_verdict"],
        "empirical_zero_i3_pct": obs[kz_f]["i3_y_obs_pct"],
        "empirical_zero_i3_verdict": obs[kz_f]["i3_empirical_verdict"],
        "empirical_raw_sign_flip": (
            obs[kn_f]["empirical_verdict"] == "GO" and obs[kz_f]["empirical_verdict"] == "STOP"
        ),
        "empirical_i3_sign_flip": (
            obs[kn_f]["i3_empirical_verdict"] == "GO" and obs[kz_f]["i3_empirical_verdict"] == "STOP"
        ),
    }

    # Per-cell full detail table for complete auditability
    per_cell = {}
    for cid in cell_meta:
        per_cell[cid] = {
            "family": cell_meta[cid]["family"],
            "role": cell_meta[cid]["role"],
            "p": cell_meta[cid]["contract"]["p"],
            "regime": cell_meta[cid]["contract"]["regime"],
            "observed": obs[cid],
            "predicted": {
                iface: {
                    "y_hat_pct": p_rec["y_hat_pct"],
                    "ci95_pct": p_rec["ci95_pct"],
                    "verdict": p_rec["verdict"],
                    "winkler": winkler_score(
                        *p_rec["ci95_pct"],
                        obs[cid]["i3_y_obs_pct"] if iface == "I3" else obs[cid]["y_obs_pct"],
                    ),
                }
                for iface, p_rec in pred_book["predictions"][cid].items()
            },
        }

    out = {
        "version": "M2-C6-SCORES",
        "freeze_sha256": digest(FREEZE_PATH),
        "predictions_sha256": digest(PRED_PATH),
        "raw_c6_sha256": digest(RAW_PATH),
        "scoreboard_in_support": scoreboard_all,
        "scoreboard_canary_fresh_subset": scoreboard_cfresh,
        "scoreboard_canary_fresh_vs_warm_truth": scoreboard_cfresh_common_warm,
        "out_of_support_audit_F8b": oos_audit,
        "regime_flip_audit_F7b": regime_flip_audit,
        "solo_canary_invariance_audits": canary_audits,
        "per_cell": per_cell,
    }
    SCORES_PATH.write_text(json.dumps(out, indent=2, sort_keys=True, allow_nan=False) + "\n")

    print("=== PROSPECTIVE SCOREBOARD (in-support cells, n=%d) ===" % len(in_support_ids))
    for iface, sc in scoreboard_all.items():
        print(
            f"  {iface:9s}: Winkler={sc['mean_winkler']:7.1f} (med {sc['median_winkler']:5.1f}) "
            f"MAE={sc['mae_pct']:5.2f}pp Cov95={100*sc['coverage_95']:5.1f}% "
            f"Exact={100*sc['exact_verdict_rate']:5.1f}% Recall={100*sc['true_effect_recall']:5.1f}% "
            f"WrongSign={sc['wrong_sign_count']} TieFP={sc['false_action_on_tie']} "
            f"UnresOver={sc['overconfident_on_unresolved']}"
        )
    print("\n=== CANARY-FRESH SUBSET (contract estimand, n=%d) ===" % len(cfresh_ids))
    for iface, sc in scoreboard_cfresh.items():
        print(
            f"  {iface:9s}: Winkler={sc['mean_winkler']:7.1f} MAE={sc['mae_pct']:5.2f}pp "
            f"Cov95={100*sc['coverage_95']:5.1f}% Exact={100*sc['exact_verdict_rate']:5.1f}% "
            f"Recall={100*sc['true_effect_recall']:5.1f}% UnresOver={sc['overconfident_on_unresolved']}"
        )
    print("\n=== CANARY-FRESH SUBSET vs COMMON MATCHED WARM TRUTH (n=%d) ===" % len(cfresh_ids))
    for iface, sc in scoreboard_cfresh_common_warm.items():
        print(
            f"  {iface:9s}: Winkler={sc['mean_winkler']:7.1f} MAE={sc['mae_pct']:5.2f}pp "
            f"Cov95={100*sc['coverage_95']:5.1f}%"
        )
    print("\n=== F7b EMPIRICAL SIGN-FLIP AUDIT ===")
    for k, v in regime_flip_audit.items():
        if "empirical_neg1_pct" in v:
            print(
                f"  {k}: neg1={v['empirical_neg1_pct']:+.1f}% ({v['empirical_neg1_verdict']}, I1={v['i1_pred_neg1']} {v['i1_pred_neg1_pct']:+.1f}%) | "
                f"zero={v['empirical_zero_pct']:+.1f}% ({v['empirical_zero_verdict']}, I1={v['i1_pred_zero']} {v['i1_pred_zero_pct']:+.1f}%) | "
                f"carry(A|B)={v['zero_a_after_b_carryover_pct']:+.1f}% | I1_unspec={v['i1_pred_unspecified']} | flip={v['empirical_sign_flip']}"
            )
        else:
            print(
                f"  {k}: neg1 raw={v['empirical_neg1_raw_pct']:+.1f}% ({v['empirical_neg1_raw_verdict']}) "
                f"I3={v['empirical_neg1_i3_pct']:+.1f}% ({v['empirical_neg1_i3_verdict']}) | "
                f"zero raw={v['empirical_zero_raw_pct']:+.1f}% ({v['empirical_zero_raw_verdict']}) "
                f"I3={v['empirical_zero_i3_pct']:+.1f}% ({v['empirical_zero_i3_verdict']})"
            )
    print("\n=== SOLO-CANARY INVARIANCE AUDITS ===")
    for k, v in canary_audits.items():
        print(
            f"  {k}: A_vs_solo={v['a_vs_solo_pct']:+.1f}% B_vs_solo={v['b_vs_solo_pct']:+.1f}% "
            f"B_vs_A_shift={v['b_vs_a_canary_shift_pct']:+.1f}% broken={v['invariance_broken_gt5pct']}"
        )


if __name__ == "__main__":
    cmd = sys.argv[1] if len(sys.argv) > 1 else ""
    if cmd == "generate":
        paths = generate_c6_files()
        print(f"Generated {len(paths)} datasets in {C6_DATA_DIR}")
    elif cmd == "freeze":
        freeze()
    elif cmd == "capture":
        capture()
    elif cmd == "score":
        score()
    else:
        raise SystemExit("usage: m2_c6.py [generate|freeze|capture|score]")
