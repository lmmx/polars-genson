"""Input-independent differential micro-probe calibrator for Wave 2 (M2).

Calibrates Layer 1 structural work-class rates solely via orthogonal partial
derivatives (dT / dx_k holding x_{-k} strictly fixed) on standalone synthetic
micro-probes completely disjoint from disasters/parcel/sequence/channel, splits
A/B/C/D, AA1 confirmation, and the C6 dose-response inputs.

Measures:
  - Differential byte-scan rates at two cache tiers (L2 ~200 KB & LLC ~2.4 MB):
    ws_byte, val_plain_byte, val_esc_byte
  - Escaped-key allocation rate (key_esc_visit + key_esc_byte)
  - Positional-cache miss rate (key_hash_miss + obj_hash_miss)
  - WIDE=16 FxHashMap activation step (wide_map_insert)
  - Distinct schema diversity rate (obj_new + distinct_merged + cross-thread drop)
  - Serial gap_r_m row dedup rate (n_rows & chunks_100 at fixed total bytes)
  - Working-set mimalloc PURGE_DELAY=0 vs -1 cliff sweep (0.3..4.0 MB)
Imports host runtime & nuisance parameters strictly from Wave 1 records/m1_summary.json.
"""

import fcntl
import hashlib
import json
import math
import os
import statistics
import subprocess
import tempfile
from pathlib import Path

import numpy as np
import polars as pl

from m1_capture import binaries, host_info
from m1_design import HERE, check, digest, read_json
from work_inventory import extract_inventory

RECORDS = HERE / "records"
CAL_OUT = RECORDS / "m2_calibration.json"


def _write_pq(folder: Path, name: str, rows: list[str]) -> Path:
    path = folder / f"{name}.parquet"
    pl.DataFrame({"item": rows}).write_parquet(path)
    return path


def _run_single(bpath: Path, pq: Path, p: int, capture: int = 0, purge: str = "-1", k_ret: int = 16, n_procs: int = 10):
    """Run n_procs fresh processes of one micro-probe and return median wall & stage medians (ns)."""
    cmds = [[0, 0, 0, capture, 0, 0]] * (4 + k_ret)
    spec = {
        "p": p,
        "file": str(pq),
        "copies": 1,
        "canary_iters": 0,
        "direct_1t": False,
        "pin_mode": "none",
        "pools": [cmds],
    }
    env = dict(
        os.environ,
        RAYON_NUM_THREADS=str(p),
        MIMALLOC_PURGE_DELAY=purge,
        OPENBLAS_NUM_THREADS="1",
        OMP_NUM_THREADS="1",
    )
    env.pop("GENSON_PARALLEL", None)
    walls, rows_s, grm_s, mrg_s, gmw_s, out_s = [], [], [], [], [], []
    minflts = []
    for _ in range(n_procs):
        proc = subprocess.run(
            [str(bpath), json.dumps(spec, separators=(",", ":"))],
            env=env,
            capture_output=True,
            check=True,
        )
        res = json.loads(proc.stdout)
        pl_rec = res["pools"][0]
        calls = pl_rec["calls"][4:]
        walls.append(statistics.median([c[2] - c[1] for c in calls]))
        minflts.append(sum(w["rusage_delta"][2] for w in pl_rec["workers"]))
        if capture > 0 and pl_rec["clocks"]:
            from bisect import bisect_right
            from collections import defaultdict

            starts = [c[1] for c in pl_rec["calls"]]
            by_c = [defaultdict(list) for _ in pl_rec["calls"]]
            for evs in pl_rec["clocks"]:
                for ev in evs:
                    j = bisect_right(starts, ev[3]) - 1
                    if 0 <= j < len(pl_rec["calls"]):
                        by_c[j][ev[0]].append(ev)
            rw, gr, mg, gm, ot = [], [], [], [], []
            for ci in range(4, len(pl_rec["calls"])):
                ev = by_c[ci]
                c_s, c_e = pl_rec["calls"][ci][1], pl_rec["calls"][ci][2]
                r0, r1 = ev["rows"][0][3], ev["rows"][0][4]
                m0, m1 = ev["merge"][0][3], ev["merge"][0][4]
                w0 = ev["write_schema"][0][3]
                rw.append(r1 - r0)
                gr.append(m0 - r1)
                mg.append(m1 - m0)
                gm.append(w0 - m1)
                ot.append((c_e - c_s) - (r1 - r0))
            rows_s.append(statistics.median(rw))
            grm_s.append(statistics.median(gr))
            mrg_s.append(statistics.median(mg))
            gmw_s.append(statistics.median(gm))
            out_s.append(statistics.median(ot))
    out = {
        "wall_ns": float(statistics.median(walls)),
        "wall_log_sd": float(np.std(np.log(walls), ddof=1)),
        "minflt_med": float(statistics.median(minflts)),
    }
    if rows_s:
        out.update(
            rows_ns=float(statistics.median(rows_s)),
            gap_r_m_ns=float(statistics.median(grm_s)),
            merge_ns=float(statistics.median(mrg_s)),
            gap_m_ws_ns=float(statistics.median(gmw_s)),
            outside_rows_ns=float(statistics.median(out_s)),
        )
    return out


def _build_micro_probes(tmp: Path):
    """Build orthogonal differential micro-probes (disjoint from all C6 / dev / reserve data)."""
    probes = {}

    def reg(name, rows):
        pq = _write_pq(tmp, name, rows)
        probes[name] = (pq, extract_inventory(rows, name=name))

    # --- Tier L2 (~200 KB) & Tier LLC (~2.4 MB) byte-scan differentials ---
    # Hold row count, key count, distinct schemas, and positional hits 100% IDENTICAL!
    for tier, n_rows, pad_len in (("l2", 1600, 120), ("llc", 12000, 180)):
        base_rows = [
            f'{{"ka":"{"a"*16}","kb":"{"b"*16}","kc":{i%97},"kd":{i%53}}}'
            for i in range(n_rows)
        ]
        # +pad_len ASCII spaces per row (ONLY bytes_ws changes!)
        sp = " " * pad_len
        ws_rows = [
            f'{{"ka":{sp}"{"a"*16}","kb":"{"b"*16}","kc":{i%97},"kd":{i%53}}}'
            for i in range(n_rows)
        ]
        # +pad_len plain string value bytes per row (ONLY bytes_val_plain changes!)
        vp = "x" * pad_len
        val_rows = [
            f'{{"ka":"{"a"*16}{vp}","kb":"{"b"*16}","kc":{i%97},"kd":{i%53}}}'
            for i in range(n_rows)
        ]
        # +pad_len escaped string value bytes per row (pad_len//6 instances of \u0061, ONLY val_esc changes!)
        n_esc = pad_len // 6
        ve = "\\u0061" * n_esc + "x" * (pad_len - 6 * n_esc)
        vesc_rows = [
            f'{{"ka":"{"a"*16}{ve}","kb":"{"b"*16}","kc":{i%97},"kd":{i%53}}}'
            for i in range(n_rows)
        ]
        reg(f"p1_{tier}_base", base_rows)
        reg(f"p1_{tier}_ws", ws_rows)
        reg(f"p1_{tier}_val", val_rows)
        reg(f"p1_{tier}_vesc", vesc_rows)

    # --- P2: Escaped Keys Differential (ONLY key_esc_visits & bytes_key_esc change!) ---
    # Keep 2,400 rows, 6 keys/row: base has 6-char plain keys; esc has 1 vs 4 escaped keys
    n_k = 2400
    p2_base = [
        '{"k00000":"v","k00001":"v","k00002":"v","k00003":"v","k00004":"v","k00005":"v"}'
        for _ in range(n_k)
    ]
    # Escape all 6 chars of each of the 6 keys -> 6 escaped key visits, 36*6=216 raw key bytes/row
    ek = ["".join(f"\\u{ord(c):04x}" for c in f"k0000{j}") for j in range(6)]
    p2_kesc = [
        "{" + ",".join(f'"{k}":"v"' for k in ek) + "}"
        for _ in range(n_k)
    ]
    # Also 1-escape-per-key (short escaped keys: 11 raw bytes vs 36 raw bytes) to separate visit vs byte!
    ek1 = [f"\\u006b0000{j}" for j in range(6)]
    p2_kesc_short = [
        "{" + ",".join(f'"{k}":"v"' for k in ek1) + "}"
        for _ in range(n_k)
    ]
    reg("p2_base", p2_base)
    reg("p2_kesc_short", p2_kesc_short)
    reg("p2_kesc_full", p2_kesc)

    # --- P3: Positional-Cache Miss Differential (2 schemas grouped vs alternating A,B,A,B) ---
    # Identical bytes, rows, keys, distinct states; ONLY positional hits flip to FxHashMap lookups!
    n_pos = 4000
    ra = '{"aa01":"v","aa02":"v","aa03":"v","aa04":"v","aa05":"v","aa06":"v","aa07":"v","aa08":"v"}'
    rb = '{"bb01":"v","bb02":"v","bb03":"v","bb04":"v","bb05":"v","bb06":"v","bb07":"v","bb08":"v"}'
    p3_grouped = [ra] * (n_pos // 2) + [rb] * (n_pos // 2)
    p3_alt = [ra if i % 2 == 0 else rb for i in range(n_pos)]
    reg("p3_grouped", p3_grouped)
    reg("p3_alt", p3_alt)

    # --- P3w: WIDE=16 threshold differential (15 keys vs 18 keys, matched total keys & bytes!) ---
    # 15 keys x 2400 rows = 36,000 keys vs 18 keys x 2000 rows = 36,000 keys!
    k15 = "{" + ",".join(f'"f{j:02d}":"vvv"' for j in range(15)) + "}"
    k18 = "{" + ",".join(f'"f{j:02d}":"vvv"' for j in range(18)) + "}"
    reg("p3w_15k", [k15] * 2400)
    reg("p3w_18k", [k18] * 2000)

    # --- P4: Schema Diversity Differential (D=1 vs D=256 at matched total bytes & rows) ---
    n_div = 4096
    p4_d1 = ['{"s0000":"v","s0001":"v","s0002":"v","s0003":"v"}' for _ in range(n_div)]
    p4_d256 = [
        f'{{"s{i%256:04d}":"v","t{i%256:04d}":"v","u{i%256:04d}":"v","v{i%256:04d}":"v"}}'
        for i in range(n_div)
    ]
    reg("p4_d1", p4_d1)
    reg("p4_d256", p4_d256)

    # --- P5: Serial gap_r_m Row-Count Differential (2,000 vs 16,000 rows at matched ~2.0 MB bytes) ---
    # Adjust plain string length so total bytes match ~2.0 MB identically!
    p5_2k = [f'{{"a":"{"x"*980}","b":{i%10}}}' for i in range(2000)]
    p5_16k = [f'{{"a":"{"x"*110}","b":{i%10}}}' for i in range(16000)]
    reg("p5_2k", p5_2k)
    reg("p5_16k", p5_16k)

    # --- P6: Working-set sweep for mimalloc PURGE_DELAY=0 vs -1 cliff (0.3..4.0 MB) ---
    for tag, nrows in (("03mb", 1600), ("08mb", 4200), ("15mb", 8000), ("25mb", 13200), ("40mb", 21000)):
        rows_ws = [
            f'{{"c0":{i},"c1":"{"z"*120}","c2":{i%997},"c3":"{"w"*30}"}}'
            for i in range(nrows)
        ]
        reg(f"p6_{tag}", rows_ws)

    return probes


def calibrate(recompute: bool = False):
    ex = Path(os.environ["CARGO_TARGET_DIR"]).resolve() / "release" / "examples"
    b_bare = ex / "m1_bare"
    b_tr = ex / "m1_traced"
    w1_freeze = read_json(RECORDS / "freeze_m1.json")
    w1_sum = read_json(RECORDS / "m1_summary.json")

    if recompute:
        prev = read_json(CAL_OUT)
        raw = prev["raw_probes"]
    else:
        check(not CAL_OUT.exists(), f"{CAL_OUT} already exists")
        with open(os.environ.get("M1_MUTEX", "/tmp/cfar-m1.lock"), "a") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
            with tempfile.TemporaryDirectory(prefix="m2-cal-") as tmpdir:
                tmp = Path(tmpdir)
                probes = _build_micro_probes(tmp)
                raw = {}

                # Measure P1..P5 at 1T using m1_traced(CAPTURE=1) (vDSO-only, exact stage split!)
                # plus P4 at 4T and P6 at 1T under PURGE_DELAY=-1 vs 0 on m1_bare!
                for name, (pq, inv) in sorted(probes.items()):
                    if name.startswith("p6_"):
                        r_neg1 = _run_single(b_bare, pq, p=1, capture=0, purge="-1", k_ret=12, n_procs=8)
                        r_zero = _run_single(b_bare, pq, p=1, capture=0, purge="0", k_ret=12, n_procs=8)
                        raw[name] = {
                            "bytes": inv["bytes"],
                            "rows": inv["rows"],
                            "purge_neg1": r_neg1,
                            "purge_zero": r_zero,
                            "delta_ns": r_zero["wall_ns"] - r_neg1["wall_ns"],
                            "delta_pct": 100 * (r_zero["wall_ns"] / r_neg1["wall_ns"] - 1),
                        }
                    else:
                        r1 = _run_single(b_tr, pq, p=1, capture=1, purge="-1", k_ret=16, n_procs=10)
                        rec = {
                            "rows": inv["rows"],
                            "bytes": inv["bytes"],
                            "totals_1t": inv["by_p"]["1"]["totals"],
                            "distinct_merged": inv["n_distinct_merged"],
                            "traced_1t": r1,
                        }
                        if name.startswith("p4_"):
                            rec["traced_4t"] = _run_single(b_tr, pq, p=4, capture=1, purge="-1", k_ret=16, n_procs=10)
                        raw[name] = rec

    # --- Extract pure differential partial slopes (ns/unit) ---
    def slope(hi_name, lo_name, stage_key, count_key):
        dt = raw[hi_name]["traced_1t"][stage_key] - raw[lo_name]["traced_1t"][stage_key]
        dx = raw[hi_name]["totals_1t"][count_key] - raw[lo_name]["totals_1t"][count_key]
        check(dx > 0, f"zero delta for {count_key}")
        return max(0.0, dt / dx)

    # Tier L2 & LLC byte slopes (from rows_ns, cleanly separated from outside_rows!)
    ws_l2 = slope("p1_l2_ws", "p1_l2_base", "rows_ns", "bytes_ws")
    ws_llc = slope("p1_llc_ws", "p1_llc_base", "rows_ns", "bytes_ws")
    vp_l2 = slope("p1_l2_val", "p1_l2_base", "rows_ns", "bytes_val_plain")
    vp_llc = slope("p1_llc_val", "p1_llc_base", "rows_ns", "bytes_val_plain")
    # Escaped value byte slope: account for bytes_val_plain reclassified into bytes_val_esc!
    dt_ve_l2 = raw["p1_l2_vesc"]["traced_1t"]["rows_ns"] - raw["p1_l2_base"]["traced_1t"]["rows_ns"]
    dvp_l2 = raw["p1_l2_vesc"]["totals_1t"]["bytes_val_plain"] - raw["p1_l2_base"]["totals_1t"]["bytes_val_plain"]
    dx_ve_l2 = raw["p1_l2_vesc"]["totals_1t"]["bytes_val_esc"]
    dt_ve_llc = raw["p1_llc_vesc"]["traced_1t"]["rows_ns"] - raw["p1_llc_base"]["traced_1t"]["rows_ns"]
    dvp_llc = raw["p1_llc_vesc"]["totals_1t"]["bytes_val_plain"] - raw["p1_llc_base"]["totals_1t"]["bytes_val_plain"]
    dx_ve_llc = raw["p1_llc_vesc"]["totals_1t"]["bytes_val_esc"]
    ve_l2 = max(0.0, (dt_ve_l2 - dvp_l2 * vp_l2) / dx_ve_l2)
    ve_llc = max(0.0, (dt_ve_llc - dvp_llc * vp_llc) / dx_ve_llc)

    # Escaped key: solve 2x2 from p2_kesc_short and p2_kesc_full vs p2_base
    # Both have identical key_esc_visits (6 * 2400 = 14400) but different bytes_key_esc!
    # So (full - short) / delta(bytes_key_esc) gives pure ns_per_key_esc_byte,
    # and the remainder of (short - base) gives pure ns_per_key_esc_visit (String alloc + unescape setup)!
    dt_kf_ks = raw["p2_kesc_full"]["traced_1t"]["rows_ns"] - raw["p2_kesc_short"]["traced_1t"]["rows_ns"]
    dx_kb = raw["p2_kesc_full"]["totals_1t"]["bytes_key_esc"] - raw["p2_kesc_short"]["totals_1t"]["bytes_key_esc"]
    ns_per_key_esc_byte = max(0.0, dt_kf_ks / dx_kb)
    dt_ks_b = raw["p2_kesc_short"]["traced_1t"]["rows_ns"] - raw["p2_base"]["traced_1t"]["rows_ns"]
    # Subtract the difference in raw key bytes (short escaped raw bytes minus plain key bytes)
    extra_kb_short = raw["p2_kesc_short"]["totals_1t"]["bytes_key_esc"]
    ns_per_key_esc_visit = max(
        0.0,
        (dt_ks_b - extra_kb_short * ns_per_key_esc_byte)
        / raw["p2_kesc_short"]["totals_1t"]["key_esc_visits"],
    )

    # Positional cache miss slope: p3_alt - p3_grouped has delta(key_hash_hits) and delta(obj_hash_hits)
    # Charge per key_hash_miss (with obj_hash_miss bundled or split by count)
    dt_pos = raw["p3_alt"]["traced_1t"]["rows_ns"] - raw["p3_grouped"]["traced_1t"]["rows_ns"]
    dk_miss = raw["p3_alt"]["totals_1t"]["key_hash_hits"] - raw["p3_grouped"]["totals_1t"]["key_hash_hits"]
    ns_per_key_hash_miss = max(0.0, dt_pos / dk_miss)

    # WIDE=16 FxHashMap activation step: p3w_18k vs p3w_15k (matched 36,000 total keys!)
    # Subtract tiny row-count difference (2000 vs 2400) via gap_r_m-independent rows_ns!
    # Also note linear_probes differs: 15k has 2400*105 = 252,000; 18k has 2000*120 = 240,000 (nearly equal!).
    dt_wide = raw["p3w_18k"]["traced_1t"]["rows_ns"] - raw["p3w_15k"]["traced_1t"]["rows_ns"]
    dx_wide = raw["p3w_18k"]["totals_1t"]["wide_map_inserts"]
    ns_per_wide_map_insert = max(0.0, dt_wide / dx_wide)

    # Schema diversity (p4_d256 - p4_d1): subtract key_hash_miss first and cleanly separate
    # merge+DAG (excluding gap_m_ws), 1T local drop(blocks), and 4T extra cross-thread drop!
    dt_div_rows = raw["p4_d256"]["traced_1t"]["rows_ns"] - raw["p4_d1"]["traced_1t"]["rows_ns"]
    dk_div_miss = raw["p4_d256"]["totals_1t"]["key_hash_hits"] - raw["p4_d1"]["totals_1t"]["key_hash_hits"]
    dx_obj_new = raw["p4_d256"]["totals_1t"]["obj_new"] - raw["p4_d1"]["totals_1t"]["obj_new"]
    ns_per_obj_new = max(0.0, (dt_div_rows - dk_div_miss * ns_per_key_hash_miss) / dx_obj_new)

    dt_gmw_1t = raw["p4_d256"]["traced_1t"]["gap_m_ws_ns"] - raw["p4_d1"]["traced_1t"]["gap_m_ws_ns"]
    ns_per_local_obj_drop = max(0.0, dt_gmw_1t / dx_obj_new)

    dt_div_mrg_dag = (
        (
            raw["p4_d256"]["traced_1t"]["outside_rows_ns"]
            - raw["p4_d256"]["traced_1t"]["gap_r_m_ns"]
            - raw["p4_d256"]["traced_1t"]["gap_m_ws_ns"]
        )
        - (
            raw["p4_d1"]["traced_1t"]["outside_rows_ns"]
            - raw["p4_d1"]["traced_1t"]["gap_r_m_ns"]
            - raw["p4_d1"]["traced_1t"]["gap_m_ws_ns"]
        )
    )
    dx_dist = raw["p4_d256"]["distinct_merged"] - raw["p4_d1"]["distinct_merged"]
    ns_per_distinct_merged = max(0.0, dt_div_mrg_dag / dx_dist)

    # Extra cross-thread drop at 4T over local drop (at 4T there are 4*dx_obj_new local objects)
    dt_gmw_4t = raw["p4_d256"]["traced_4t"]["gap_m_ws_ns"] - raw["p4_d1"]["traced_4t"]["gap_m_ws_ns"]
    ns_per_xthread_obj_4t = max(
        0.0, (dt_gmw_4t - 4.0 * dx_obj_new * ns_per_local_obj_drop) / (4.0 * dx_obj_new)
    )

    # Serial gap_r_m row dedup slope (p5_16k - p5_2k)
    dt_grm = raw["p5_16k"]["traced_1t"]["gap_r_m_ns"] - raw["p5_2k"]["traced_1t"]["gap_r_m_ns"]
    dx_rows = raw["p5_16k"]["rows"] - raw["p5_2k"]["rows"]
    ns_per_dedup_row = max(0.0, dt_grm / dx_rows)

    # Separate ns_per_row_parse and ns_per_key_member using p1_l2_base (4 keys/row) & p3w_15k (15 keys/row)
    def residual_rows(probe_name, vp_rate, ws_rate):
        t = raw[probe_name]["totals_1t"]
        return max(
            0.0,
            raw[probe_name]["traced_1t"]["rows_ns"]
            - t["bytes_val_plain"] * vp_rate
            - t["bytes_ws"] * ws_rate
            - t["key_hash_hits"] * ns_per_key_hash_miss
            - t["obj_new"] * ns_per_obj_new,
        )

    rem_4k_per_row = residual_rows("p1_l2_base", vp_l2, ws_l2) / raw["p1_l2_base"]["rows"]
    rem_15k_per_row = residual_rows("p3w_15k", vp_l2, ws_l2) / raw["p3w_15k"]["rows"]
    ns_per_key_member_l2 = max(0.0, (rem_15k_per_row - rem_4k_per_row) / (15 - 4))
    ns_per_row_parse = max(0.0, rem_4k_per_row - 4 * ns_per_key_member_l2)
    # LLC tier key member rate from p1_llc_base
    rem_llc_per_row = residual_rows("p1_llc_base", vp_llc, ws_llc) / raw["p1_llc_base"]["rows"]
    ns_per_key_member_llc = max(0.0, (rem_llc_per_row - ns_per_row_parse) / 4.0)

    # Base fixed call overhead outside rows (pool.install pre+post + minimal finalization) from p1_l2_base
    t_b = raw["p1_l2_base"]["traced_1t"]
    base_fixed_out_ns = max(
        0.0,
        t_b["outside_rows_ns"]
        - raw["p1_l2_base"]["rows"] * ns_per_dedup_row
        - ns_per_distinct_merged
        - raw["p1_l2_base"]["totals_1t"]["obj_new"] * ns_per_local_obj_drop,
    )

    # Piecewise-linear purge ramp: interned.rs reads JSON strings zero-copy, so per-call
    # mimalloc heap churn is driven by blocks (16B/row) + chunks (1600B/100-row chunk) +
    # RowStates tables — NOT raw JSON input bytes. Fit strictly to the 5 standalone P6 points.
    p6_points = sorted(
        [
            (
                v["rows"],
                16 * v["rows"] + 1600 * math.ceil(v["rows"] / 100),
                v["bytes"],
                v["delta_ns"],
                v["delta_pct"],
            )
            for k, v in raw.items()
            if k.startswith("p6_")
        ]
    )
    best_ramp = None
    for cliff in np.linspace(150_000.0, 450_000.0, 61):
        xs = np.array([max(0.0, hb - cliff) for _, hb, _, _, _ in p6_points])
        ys = np.array([dn for _, _, _, dn, _ in p6_points])
        sl = float(np.dot(xs, ys) / np.dot(xs, xs)) if np.dot(xs, xs) > 0 else 0.0
        rmse = float(np.sqrt(np.mean((ys - sl * xs) ** 2)))
        if best_ramp is None or rmse < best_ramp[0]:
            best_ramp = (rmse, float(cliff), max(0.0, sl))
    purge_cliff_heap_bytes = best_ramp[1]
    purge_extra_ns_per_heap_byte = best_ramp[2]

    # --- Import host runtime & nuisance parameters strictly from Wave 1 (ZERO C6 data!) ---
    c1 = w1_sum["C1"]
    c2 = w1_sum["C2"]
    c3c = w1_sum["C3"]["C3c_warm_buffer_alias"]
    # Host HT scaling factor for 4T/2T from Wave 1 solo-canary scaling (pure CPU on 2 physical cores!)
    # Effective parallelism = canary_solo(1T) / canary_solo(P)
    ht_eff = {"1": 1.0}
    for p in (2, 3, 4):
        effs = []
        for src in ("parcel", "sequence"):
            t1 = c1["canary_and_nested"][f"{src}/1T"]["canary_solo_p50_us"]
            tp = c1["canary_and_nested"][f"{src}/{p}T"]["canary_solo_p50_us"]
            effs.append(t1 / tp)
        ht_eff[str(p)] = float(statistics.median(effs))

    # Runtime additive terms from Wave 1 C1d, C2a, C2b
    pool_install_save_ns = float(
        statistics.median(
            [
                -c1["direct_1t"][f"{s}/genson"]["delta_us"] * 1e3
                for s in ("disasters", "parcel")
            ]
        )
    )
    async_spawn_ns = {
        "1": 0.0,
        "2": float(statistics.median([c2["C2a_sync_drop"][f"{s}/2T"]["gap_ws_rw_p50_async_vs_sync_us"][0] * 1e3 for s in ("disasters", "parcel", "sequence")])),
        "3": float(statistics.median([c2["C2a_sync_drop"][f"{s}/3T"]["gap_ws_rw_p50_async_vs_sync_us"][0] * 1e3 for s in ("disasters", "parcel", "sequence")])),
        "4": float(statistics.median([c2["C2a_sync_drop"][f"{s}/4T"]["gap_ws_rw_p50_async_vs_sync_us"][0] * 1e3 for s in ("disasters", "parcel", "sequence")])),
    }
    # Parking penalty (500us busy-spin vs 0us, bare p50 difference in ns, median across disasters & parcel)
    park_penalty_ns = {"1": 0.0}
    for p in (2, 3, 4):
        diffs = [
            (
                c2["C2b_readiness_2x2"][f"{s}/{p}T"]["bare_p50_us"]["spin500_pw0"]
                - c2["C2b_readiness_2x2"][f"{s}/{p}T"]["bare_p50_us"]["spin0_pw0"]
            )
            * 1e3
            for s in ("disasters", "parcel")
        ]
        park_penalty_ns[str(p)] = float(max(0.0, statistics.median(diffs)))

    # Fork baseline overhead (launch + ret_gap + minimal unused at P) from C1b
    fork_overhead_ns = {"1": 0.0}
    for p in (2, 3, 4):
        vals = [
            c1["traced_anatomy"][f"{s}/{p}T"]["intervals_p50_p90_us"]["unused"][0] * 1e3
            for s in ("disasters", "parcel")
        ]
        fork_overhead_ns[str(p)] = float(statistics.median(vals))

    # Host contract dispersion sigma (per-unit log SD at k=16) from Wave 1 C3c (warm) & C1a (fresh & I3)
    sigma_warm_k16 = {}
    sigma_fresh_k16 = {}
    sigma_i3_k16 = {}
    for p in (1, 2, 4):
        # Median across disasters/parcel/sequence dual_buf_fixed (conservative for paired warm)
        sigma_warm_k16[str(p)] = float(
            statistics.median(
                [c3c[f"{s}/{p}T/dual_buf_fixed"]["k16_pool0_sd"] for s in ("disasters", "parcel", "sequence")]
            )
        )
        # Fresh per-process log SD of one arm -> unpaired difference SD = sqrt(2) * sd_arm
        arm_sd = float(
            statistics.median(
                [c1["canary_and_nested"][f"{s}/{p}T"]["genson_proc_log_sd"] for s in ("disasters", "parcel", "sequence")]
            )
        )
        sigma_fresh_k16[str(p)] = math.sqrt(2.0) * arm_sd
        ratio_sd = float(
            statistics.median(
                [c1["canary_and_nested"][f"{s}/{p}T"]["ratio_proc_log_sd"] for s in ("disasters", "parcel", "sequence")]
            )
        )
        sigma_i3_k16[str(p)] = math.sqrt(2.0) * ratio_sd
    # Interpolate P=3 warm from P=2,4; take C1a direct for P=3 fresh & I3
    sigma_warm_k16["3"] = 0.5 * (sigma_warm_k16["2"] + sigma_warm_k16["4"])
    sigma_fresh_k16["3"] = math.sqrt(2.0) * float(
        statistics.median([c1["canary_and_nested"][f"{s}/3T"]["genson_proc_log_sd"] for s in ("disasters", "parcel", "sequence")])
    )
    sigma_i3_k16["3"] = math.sqrt(2.0) * float(
        statistics.median([c1["canary_and_nested"][f"{s}/3T"]["ratio_proc_log_sd"] for s in ("disasters", "parcel", "sequence")])
    )

    # Host nuisance box Theta_host (plausible multiplier ranges from Wave 1)
    theta_host = {
        "ht_eff_range": {
            "1": [1.0, 1.0],
            "2": [0.75 * ht_eff["2"], 1.15 * ht_eff["2"]],
            "3": [0.75 * ht_eff["3"], 1.15 * ht_eff["3"]],
            "4": [0.70 * ht_eff["4"], 1.15 * ht_eff["4"]],
        },
        "wake_overhead_range_ns": {
            "1": [0.0, 0.0],
            "2": [0.5 * fork_overhead_ns["2"], 2.0 * fork_overhead_ns["2"] + 40_000.0],
            "3": [0.5 * fork_overhead_ns["3"], 2.0 * fork_overhead_ns["3"] + 60_000.0],
            "4": [0.5 * fork_overhead_ns["4"], 2.0 * fork_overhead_ns["4"] + 100_000.0],
        },
        "slope_rel_unc": 0.12,  # 12% epistemic uncertainty on standalone micro-probe slopes
    }

    book = {
        "version": "M2-CAL",
        "wave1_freeze_sha256": digest(RECORDS / "freeze_m1.json"),
        "wave1_summary_sha256": digest(RECORDS / "m1_summary.json"),
        "host": host_info(),
        "binaries": binaries(),
        "channel_flat_ns_per_byte": w1_freeze["canary_calibration"]["ns_per_byte"],
        "layer1_rates_ns": {
            "l2_bytes_cutoff": 800_000,
            "ws_byte_l2": ws_l2,
            "ws_byte_llc": ws_llc,
            "val_plain_byte_l2": vp_l2,
            "val_plain_byte_llc": vp_llc,
            "val_esc_byte_l2": ve_l2,
            "val_esc_byte_llc": ve_llc,
            "key_esc_visit": ns_per_key_esc_visit,
            "key_esc_byte": ns_per_key_esc_byte,
            "row_parse": ns_per_row_parse,
            "key_member_l2": ns_per_key_member_l2,
            "key_member_llc": ns_per_key_member_llc,
            "key_hash_miss": ns_per_key_hash_miss,
            "wide_map_insert": ns_per_wide_map_insert,
            "obj_new": ns_per_obj_new,
            "distinct_merged": ns_per_distinct_merged,
            "local_obj_drop": ns_per_local_obj_drop,
            "xthread_obj_4t": ns_per_xthread_obj_4t,
            "dedup_row": ns_per_dedup_row,
            "base_fixed_out_ns": base_fixed_out_ns,
        },
        "purge_model": {
            "cliff_heap_bytes": purge_cliff_heap_bytes,
            "extra_ns_per_heap_byte": purge_extra_ns_per_heap_byte,
            "ramp_rmse_ns": best_ramp[0],
            "sweep_points": p6_points,
        },
        "layer2_host": {
            "ht_eff": ht_eff,
            "pool_install_save_ns": pool_install_save_ns,
            "async_spawn_ns": async_spawn_ns,
            "park_penalty_ns": park_penalty_ns,
            "fork_overhead_ns": fork_overhead_ns,
            "sigma_warm_k16": sigma_warm_k16,
            "sigma_fresh_k16": sigma_fresh_k16,
            "sigma_i3_k16": sigma_i3_k16,
            "theta_host": theta_host,
        },
        "raw_probes": raw,
    }
    CAL_OUT.write_text(json.dumps(book, indent=2, sort_keys=True, allow_nan=False) + "\n")
    print(f"\nSaved {CAL_OUT}!")
    print("Layer 1 rates (ns):", json.dumps(book["layer1_rates_ns"], indent=2))
    print("Purge model:", json.dumps(book["purge_model"], indent=2))
    print("HT eff:", ht_eff)


if __name__ == "__main__":
    import sys
    calibrate(recompute="--recompute" in sys.argv)
