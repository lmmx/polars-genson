#!/usr/bin/env python3
"""Fail-closed completeness and gate checker for Org 3 physical qualification packets.

Validates:
  1. Immutable provenance: on-disk and receipt SHA-256 digests of FROZEN-GATES.json,
     PHASE2-FROZEN-GATES.json, Cargo.lock, and exact audited genson-core tree SHA
     (a0a1c39:genson-core = 9c206f44f73b0bbea91a9e86e7304d6d3eb37bda).
  2. Structural completeness across 1T, 2T, 4T, 8T:
     - verify: all 26 workloads x 4 thread counts (104/104 PASS)
     - p2_heldout: all 8 p2_ho_* workloads x (org0a, org0b, org1, org3) x 4T
       for wall, alloc, pmu (required in physical mode) + 1T Callgrind Ir
     - train_adverse: all 12 train+adverse workloads x (org0a, org0b, org1, org3) x 4T
       for wall, alloc, pmu (required in physical mode) + 1T Callgrind Ir
     - unfeatured (--no-record-avro): all 3 comparator workloads x (org0a, org0b, org3)
       x 4T for wall, alloc + 1T Callgrind Ir, using a distinct binary SHA from
       record-avro receipts.
  3. Cross-org, cross-thread, and cross-stage output hash equality.
  4. Balanced Williams/Latin-square order verification on every wall and PMU cell.
  5. Frozen gate & physical promotion criteria evaluation (fail-closed in --mode physical;
     completeness/provenance/hash/deterministic checks fail-closed in --mode smoke while
     VM wall/IQR metrics are reported non-gating as OFF-I9 SMOKE).
"""

from __future__ import annotations

import argparse
import hashlib
import json
import math
import statistics
import sys
from pathlib import Path

FROZEN_GATES_SHA256 = "ee5ea08249c487fd54df96fa2b6146e1242faf9e49fc20c28183ebc8f35d9136"
PHASE2_FROZEN_GATES_SHA256 = "fb4223a36eb24d675717e98788d069f2da6f83e168297a0c3ef12d30af2ac9b4"
AUDITED_CORE_TREE_SHA = "9c206f44f73b0bbea91a9e86e7304d6d3eb37bda"
CARGO_LOCK_SHA256 = "ef44e8a12a97f8b79bec371300dff97424721899665aa426ad3853893033e283"

REQUIRED_THREADS = ("t1", "t2", "t4", "t8")
PRIMARY_ORGS = ("org0a", "org0b", "org1", "org3")
UNFEATURED_ORGS = ("org0a", "org0b", "org3")
REQUIRED_PMU_EVENTS = (
    "cycles",
    "instructions",
    "branches",
    "branch-misses",
    "L1-dcache-load-misses",
    "LLC-load-misses",
)

ALL_26_WORKLOADS = (
    # train (9)
    "real_labels_pq",
    "real_claims_pq",
    "real_x1818_l12_def",
    "real_prune_sensors",
    "syn_flat_50k",
    "syn_nested_records_10k",
    "syn_wide_500",
    "syn_optional_drift_20k",
    "syn_giant_homog_16",
    # heldout (6)
    "ho_flat_typed_80k",
    "ho_late_field_last_30k",
    "ho_late_int_to_float_30k",
    "ho_forced_map_nested_10k",
    "ho_wide_collision_400",
    "ho_cross_block_order_20k",
    # p2_heldout (8)
    "p2_ho_flat_events_60k",
    "p2_ho_nested_opt_15k",
    "p2_ho_wide_650_stable",
    "p2_ho_wide_550_late_drift",
    "p2_ho_forced_map_3field_12k",
    "p2_ho_unforced_map_native_15k",
    "p2_ho_giant_mixed_union_16",
    "p2_ho_combo_drift_25k",
    # adverse (3)
    "adv_struct_to_map_late_5k",
    "adv_dup_keys_10k",
    "adv_union_late_10k",
)

P2_HELDOUT_WORKLOADS = (
    "p2_ho_flat_events_60k",
    "p2_ho_nested_opt_15k",
    "p2_ho_wide_650_stable",
    "p2_ho_wide_550_late_drift",
    "p2_ho_forced_map_3field_12k",
    "p2_ho_unforced_map_native_15k",
    "p2_ho_giant_mixed_union_16",
    "p2_ho_combo_drift_25k",
)

TRAIN_ADVERSE_WORKLOADS = (
    "real_labels_pq",
    "real_claims_pq",
    "real_x1818_l12_def",
    "real_prune_sensors",
    "syn_flat_50k",
    "syn_nested_records_10k",
    "syn_wide_500",
    "syn_optional_drift_20k",
    "syn_giant_homog_16",
    "adv_struct_to_map_late_5k",
    "adv_dup_keys_10k",
    "adv_union_late_10k",
)

UNFEATURED_WORKLOADS = (
    "p2_ho_wide_650_stable",
    "real_labels_pq",
    "real_x1818_l12_def",
)

ADVERSE_AND_PRUNE_WORKLOADS = (
    "adv_struct_to_map_late_5k",
    "adv_dup_keys_10k",
    "adv_union_late_10k",
    "real_prune_sensors",
)


def sha256_file(path: Path) -> str | None:
    if not path.exists():
        return None
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def is_finite_pos(val: object) -> bool:
    return isinstance(val, (int, float)) and not isinstance(val, bool) and math.isfinite(val) and val > 0


def is_finite_nonneg(val: object) -> bool:
    return isinstance(val, (int, float)) and not isinstance(val, bool) and math.isfinite(val) and val >= 0


def pct_delta(cand: float, base: float) -> float:
    return (cand - base) / base * 100.0


def load_json(path: Path, label: str, errors: list[str]) -> dict | None:
    if not path.exists():
        errors.append(f"[{label}] missing receipt file: {path}")
        return None
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
    except Exception as exc:
        errors.append(f"[{label}] invalid JSON in {path}: {exc}")
        return None
    if not isinstance(data, dict):
        errors.append(f"[{label}] top-level JSON is not an object: {path}")
        return None
    return data


def check_meta(
    receipt: dict,
    label: str,
    expected_feature: str,
    expected_core_tree: str,
    expected_lock_sha: str,
    strict_clean: bool,
    errors: list[str],
) -> None:
    meta = receipt.get("meta")
    if not isinstance(meta, dict):
        errors.append(f"[{label}] missing meta object")
        return
    if meta.get("frozen_gates_sha256") != FROZEN_GATES_SHA256:
        errors.append(
            f"[{label}] meta.frozen_gates_sha256={meta.get('frozen_gates_sha256')} != {FROZEN_GATES_SHA256}"
        )
    if meta.get("phase2_frozen_gates_sha256") != PHASE2_FROZEN_GATES_SHA256:
        errors.append(
            f"[{label}] meta.phase2_frozen_gates_sha256={meta.get('phase2_frozen_gates_sha256')} != {PHASE2_FROZEN_GATES_SHA256}"
        )
    if meta.get("genson_core_tree_sha") != expected_core_tree:
        errors.append(
            f"[{label}] meta.genson_core_tree_sha={meta.get('genson_core_tree_sha')} != {expected_core_tree} (a0a1c39:genson-core)"
        )
    if meta.get("cargo_lock_sha256") != expected_lock_sha:
        errors.append(
            f"[{label}] meta.cargo_lock_sha256={meta.get('cargo_lock_sha256')} != {expected_lock_sha}"
        )
    if meta.get("feature_label") != expected_feature:
        errors.append(
            f"[{label}] meta.feature_label={meta.get('feature_label')!r} != {expected_feature!r}"
        )
    if strict_clean and meta.get("git_dirty") is not False:
        errors.append(f"[{label}] meta.git_dirty must be False in physical mode (got {meta.get('git_dirty')!r})")


def check_schedule_balance(
    schedule: object,
    orgs: tuple[str, ...],
    strict_balanced: bool,
    ctx: str,
    errors: list[str],
) -> None:
    if not isinstance(schedule, list) or not schedule:
        errors.append(f"{ctx}: missing/empty order_schedule")
        return
    org_set = set(orgs)
    k = len(orgs)
    pos_counts = [{o: 0 for o in orgs} for _ in range(k)]
    for i, row in enumerate(schedule):
        if not isinstance(row, list) or len(row) != k or set(row) != org_set:
            errors.append(f"{ctx}: order_schedule[{i}]={row!r} is not a permutation of {list(orgs)}")
            return
        for pos, org in enumerate(row):
            pos_counts[pos][org] += 1
    if strict_balanced:
        if len(schedule) < k or len(schedule) % k != 0:
            errors.append(
                f"{ctx}: unbalanced order_schedule length {len(schedule)} (must be a positive multiple of {k} orgs)"
            )
            return
        expected = len(schedule) // k
        for pos, counts in enumerate(pos_counts):
            if any(c != expected for c in counts.values()):
                errors.append(
                    f"{ctx}: unbalanced org frequency at slot {pos}: {counts} (expected {expected} each)"
                )
        # First-order carryover balance (Williams design: every ordered pair a -> b appears equally often)
        if k >= 2:
            period = k if (k % 2 == 0) else 2 * k
            if len(schedule) % period != 0:
                errors.append(
                    f"{ctx}: order_schedule length {len(schedule)} is not a multiple of Williams period {period} for {k} orgs"
                )
                return
            pair_counts = {(a, b): 0 for a in orgs for b in orgs if a != b}
            for row in schedule:
                for a, b in zip(row, row[1:]):
                    pair_counts[(a, b)] += 1
            exp_pair = len(schedule) * (k - 1) // (k * (k - 1))
            if any(c != exp_pair for c in pair_counts.values()):
                errors.append(
                    f"{ctx}: unbalanced first-order carryover pairs (expected {exp_pair} each): {pair_counts}"
                )


def check_verify_receipt(receipt: dict, errors: list[str]) -> None:
    ver = receipt.get("verify")
    if not isinstance(ver, dict):
        errors.append("[verify] missing verify section")
        return
    for tk in REQUIRED_THREADS:
        tmap = ver.get(tk)
        if not isinstance(tmap, dict):
            errors.append(f"[verify] missing thread key {tk}")
            continue
        for wl in ALL_26_WORKLOADS:
            entry = tmap.get(wl)
            if not isinstance(entry, dict):
                errors.append(f"[verify/{tk}] missing workload {wl}")
                continue
            if entry.get("pass") is not True:
                errors.append(f"[verify/{tk}/{wl}] pass != True ({entry.get('pass')!r})")
            if not is_finite_pos(entry.get("rows")):
                errors.append(f"[verify/{tk}/{wl}] invalid rows={entry.get('rows')!r}")


def check_panel_completeness(
    receipt: dict,
    label: str,
    workloads: tuple[str, ...],
    orgs: tuple[str, ...],
    min_wall_samples: int,
    require_callgrind: bool,
    require_pmu: bool,
    min_pmu_samples: int,
    strict_balanced: bool,
    errors: list[str],
) -> dict[str, str]:
    """Validate wall, alloc, callgrind, and pmu completeness & hash agreement.

    Returns {workload: canonical_hash} for cross-receipt consistency checks.
    """
    wl_hashes: dict[str, str] = {}

    def record_hash(wl: str, h: object, ctx: str) -> None:
        if not isinstance(h, str) or len(h) != 16:
            errors.append(f"{ctx}: invalid output hash {h!r}")
            return
        prev = wl_hashes.get(wl)
        if prev is None:
            wl_hashes[wl] = h
        elif prev != h:
            errors.append(f"{ctx}: output hash mismatch {h} != {prev}")

    # 1. alloc (1T/2T/4T/8T)
    alloc = receipt.get("alloc")
    if not isinstance(alloc, dict):
        errors.append(f"[{label}] missing alloc section")
    else:
        for tk in REQUIRED_THREADS:
            tmap = alloc.get(tk)
            if not isinstance(tmap, dict):
                errors.append(f"[{label}/alloc] missing thread key {tk}")
                continue
            for wl in workloads:
                entry = tmap.get(wl)
                if not isinstance(entry, dict) or not isinstance(entry.get("orgs"), dict):
                    errors.append(f"[{label}/alloc/{tk}] missing workload {wl}")
                    continue
                for org in orgs:
                    row = entry["orgs"].get(org)
                    ctx = f"[{label}/alloc/{tk}/{wl}/{org}]"
                    if not isinstance(row, dict):
                        errors.append(f"{ctx} missing org entry")
                        continue
                    record_hash(wl, row.get("hash"), ctx)
                    for field in ("allocs", "bytes", "peak_live_bytes"):
                        if not is_finite_pos(row.get(field)):
                            errors.append(f"{ctx} invalid {field}={row.get(field)!r}")

    # 2. wall (1T/2T/4T/8T, balanced schedule)
    wall = receipt.get("wall")
    if not isinstance(wall, dict):
        errors.append(f"[{label}] missing wall section")
    else:
        for tk in REQUIRED_THREADS:
            tmap = wall.get(tk)
            if not isinstance(tmap, dict):
                errors.append(f"[{label}/wall] missing thread key {tk}")
                continue
            for wl in workloads:
                entry = tmap.get(wl)
                if not isinstance(entry, dict) or not isinstance(entry.get("orgs"), dict):
                    errors.append(f"[{label}/wall/{tk}] missing workload {wl}")
                    continue
                sched = entry.get("order_schedule")
                check_schedule_balance(
                    sched,
                    orgs,
                    strict_balanced,
                    f"[{label}/wall/{tk}/{wl}]",
                    errors,
                )
                sched_len = len(sched) if isinstance(sched, list) and len(sched) > 0 else None
                cell_sample_len: int | None = None
                for org in orgs:
                    row = entry["orgs"].get(org)
                    ctx = f"[{label}/wall/{tk}/{wl}/{org}]"
                    if not isinstance(row, dict):
                        errors.append(f"{ctx} missing org entry")
                        continue
                    record_hash(wl, row.get("hash"), ctx)
                    samples = row.get("samples_ms")
                    samples_ok = False
                    if not isinstance(samples, list) or len(samples) < min_wall_samples:
                        errors.append(
                            f"{ctx} samples_ms count {len(samples) if isinstance(samples, list) else None} < {min_wall_samples}"
                        )
                    elif not all(is_finite_pos(x) for x in samples):
                        errors.append(f"{ctx} non-positive or non-finite value in samples_ms")
                    else:
                        samples_ok = True
                        if sched_len is not None and len(samples) % sched_len != 0:
                            errors.append(
                                f"{ctx} samples_ms count {len(samples)} is not a multiple of order_schedule length {sched_len}"
                            )
                        if cell_sample_len is None:
                            cell_sample_len = len(samples)
                        elif len(samples) != cell_sample_len:
                            errors.append(
                                f"{ctx} samples_ms count {len(samples)} != cell peer count {cell_sample_len}"
                            )
                    if not is_finite_pos(row.get("median_ms")):
                        errors.append(f"{ctx} invalid median_ms={row.get('median_ms')!r}")
                    elif samples_ok:
                        exp_med = round(statistics.median(samples), 4)
                        if abs(float(row["median_ms"]) - exp_med) > 1e-3:
                            errors.append(
                                f"{ctx} median_ms={row['median_ms']} inconsistent with samples_ms median={exp_med}"
                            )
                    if not is_finite_nonneg(row.get("iqr_ms")):
                        errors.append(f"{ctx} invalid iqr_ms={row.get('iqr_ms')!r}")
                    elif samples_ok:
                        xs = sorted(samples)
                        exp_iqr = round(xs[(3 * len(xs)) // 4] - xs[len(xs) // 4], 4)
                        if abs(float(row["iqr_ms"]) - exp_iqr) > 1e-3:
                            errors.append(
                                f"{ctx} iqr_ms={row['iqr_ms']} inconsistent with samples_ms iqr={exp_iqr}"
                            )
                    if not is_finite_pos(row.get("peak_rss_kb_max")):
                        errors.append(f"{ctx} invalid peak_rss_kb_max={row.get('peak_rss_kb_max')!r}")

    # 3. callgrind (1T)
    cg = receipt.get("callgrind")
    if require_callgrind:
        if not isinstance(cg, dict) or not cg:
            errors.append(f"[{label}] missing callgrind section")
        else:
            for wl in workloads:
                entry = cg.get(wl)
                if not isinstance(entry, dict) or not isinstance(entry.get("orgs"), dict):
                    errors.append(f"[{label}/callgrind] missing workload {wl}")
                    continue
                for org in orgs:
                    row = entry["orgs"].get(org)
                    ctx = f"[{label}/callgrind/{wl}/{org}]"
                    if not isinstance(row, dict):
                        errors.append(f"{ctx} missing org entry")
                        continue
                    record_hash(wl, row.get("hash"), ctx)
                    if not is_finite_pos(row.get("ir")):
                        errors.append(f"{ctx} invalid ir={row.get('ir')!r}")

    # 4. pmu (1T/2T/4T/8T balanced perf stat)
    pmu = receipt.get("pmu")
    if require_pmu or (isinstance(pmu, dict) and bool(pmu)):
        if not isinstance(pmu, dict) or not pmu:
            errors.append(f"[{label}] missing pmu section (required in physical mode)")
        else:
            for tk in REQUIRED_THREADS:
                tmap = pmu.get(tk)
                if not isinstance(tmap, dict):
                    errors.append(f"[{label}/pmu] missing thread key {tk}")
                    continue
                for wl in workloads:
                    entry = tmap.get(wl)
                    if not isinstance(entry, dict) or not isinstance(entry.get("orgs"), dict):
                        errors.append(f"[{label}/pmu/{tk}] missing workload {wl}")
                        continue
                    pmu_sched = entry.get("order_schedule")
                    check_schedule_balance(
                        pmu_sched,
                        orgs,
                        strict_balanced,
                        f"[{label}/pmu/{tk}/{wl}]",
                        errors,
                    )
                    pmu_sched_len = (
                        len(pmu_sched) if isinstance(pmu_sched, list) and len(pmu_sched) > 0 else None
                    )
                    for org in orgs:
                        row = entry["orgs"].get(org)
                        ctx = f"[{label}/pmu/{tk}/{wl}/{org}]"
                        if not isinstance(row, dict):
                            errors.append(f"{ctx} missing org entry")
                            continue
                        record_hash(wl, row.get("hash"), ctx)
                        cs = row.get("counters_samples")
                        cm = row.get("counters_median")
                        if not isinstance(cs, dict) or not isinstance(cm, dict):
                            errors.append(f"{ctx} missing counters_samples/counters_median")
                            continue
                        for ev in REQUIRED_PMU_EVENTS:
                            arr = cs.get(ev)
                            if not isinstance(arr, list) or len(arr) < max(1, min_pmu_samples):
                                errors.append(
                                    f"{ctx} event {ev} sample count "
                                    f"{len(arr) if isinstance(arr, list) else None} < {max(1, min_pmu_samples)}"
                                )
                                continue
                            if pmu_sched_len is not None and len(arr) != pmu_sched_len:
                                errors.append(
                                    f"{ctx} event {ev} sample count {len(arr)} != order_schedule length {pmu_sched_len}"
                                )
                            checker = is_finite_pos if ev in ("cycles", "instructions") else is_finite_nonneg
                            if not all(checker(x) for x in arr) or not checker(cm.get(ev)):
                                errors.append(f"{ctx} invalid counter values for {ev}: med={cm.get(ev)!r}")
                            else:
                                exp_cm = round(statistics.median(arr), 2)
                                if abs(float(cm[ev]) - exp_cm) > max(1.0, abs(exp_cm) * 1e-6):
                                    errors.append(
                                        f"{ctx} event {ev} counters_median={cm[ev]} inconsistent with samples median={exp_cm}"
                                    )

    return wl_hashes


def evaluate_gates(
    p2_gates: dict,
    p2_ho: dict,
    tr_adv: dict,
    unfeat: dict,
    has_cg: bool,
    has_pmu: bool,
) -> tuple[list[dict], list[str], list[str]]:
    """Evaluate all frozen PHASE2-FROZEN-GATES.json & physical promotion criteria.

    Returns (rows, deterministic_failures, physical_wall_failures).
    """
    gates = p2_gates["gates"]
    det_failures: list[str] = []
    phys_failures: list[str] = []
    rows: list[dict] = []

    def add_check(gate: str, metric: str, observed: str, threshold: str, passed: bool, kind: str) -> None:
        rows.append(
            {
                "gate": gate,
                "metric": metric,
                "observed": observed,
                "threshold": threshold,
                "pass": passed,
                "kind": kind,
            }
        )
        if not passed:
            msg = f"{gate} | {metric}: observed={observed}, required={threshold}"
            if kind == "deterministic":
                det_failures.append(msg)
            else:
                phys_failures.append(msg)

    def lookup(wl: str) -> dict:
        return p2_ho if wl in P2_HELDOUT_WORKLOADS else tr_adv

    # --- Criterion 2 / G_P2_4: 7 fast-path p2_heldout workloads ---
    g4 = gates["G_P2_4_p2_heldout_fast_path_wins"]
    min_ir_0b = float(g4["min_1t_ir_saving_vs_org0b_pct"])
    min_ir_0a = float(g4["min_1t_ir_saving_vs_org0a_pct"])
    max_heap_0b = float(g4["max_peak_live_heap_ratio_vs_org0b"])

    for wl in g4["workloads"]:
        if has_cg:
            c = p2_ho["callgrind"][wl]["orgs"]
            d0a = pct_delta(c["org3"]["ir"], c["org0a"]["ir"])
            d0b = pct_delta(c["org3"]["ir"], c["org0b"]["ir"])
            add_check("G_P2_4/C2", f"{wl} 1T Ir vs 0a", f"{d0a:+.1f}%", f"<= -{min_ir_0a:.1f}%", d0a <= -min_ir_0a, "deterministic")
            add_check("G_P2_4/C2", f"{wl} 1T Ir vs 0b", f"{d0b:+.1f}%", f"<= -{min_ir_0b:.1f}%", d0b <= -min_ir_0b, "deterministic")
        if has_pmu:
            pm = p2_ho["pmu"]["t1"][wl]["orgs"]
            p0a = pct_delta(pm["org3"]["counters_median"]["instructions"], pm["org0a"]["counters_median"]["instructions"])
            p0b = pct_delta(pm["org3"]["counters_median"]["instructions"], pm["org0b"]["counters_median"]["instructions"])
            add_check("C2-PMU", f"{wl} 1T PMU insns vs 0a", f"{p0a:+.1f}%", f"<= -{min_ir_0a:.1f}%", p0a <= -min_ir_0a, "physical")
            add_check("C2-PMU", f"{wl} 1T PMU insns vs 0b", f"{p0b:+.1f}%", f"<= -{min_ir_0b:.1f}%", p0b <= -min_ir_0b, "physical")
        for tk in ("t1", "t2", "t4", "t8"):
            a = p2_ho["alloc"][tk][wl]["orgs"]
            r = a["org3"]["peak_live_bytes"] / a["org0b"]["peak_live_bytes"]
            add_check("G_P2_4", f"{wl} {tk} peak heap vs 0b", f"{r:.2f}x", f"<= {max_heap_0b:.2f}x", r <= max_heap_0b, "deterministic")
        # Physical wall criteria: 1T <= -35% vs 0a & <= -25% vs 0b; 4T/8T <= -25% vs 0b; IQR <= 5%
        w1 = p2_ho["wall"]["t1"][wl]["orgs"]
        w1_0a = pct_delta(w1["org3"]["median_ms"], w1["org0a"]["median_ms"])
        w1_0b = pct_delta(w1["org3"]["median_ms"], w1["org0b"]["median_ms"])
        add_check("C2-wall", f"{wl} 1T wall vs 0a", f"{w1_0a:+.1f}%", "<= -35.0%", w1_0a <= -35.0, "physical")
        add_check("C2-wall", f"{wl} 1T wall vs 0b", f"{w1_0b:+.1f}%", "<= -25.0%", w1_0b <= -25.0, "physical")
        for tk in ("t4", "t8"):
            wt = p2_ho["wall"][tk][wl]["orgs"]
            d0b = pct_delta(wt["org3"]["median_ms"], wt["org0b"]["median_ms"])
            add_check("C2-wall", f"{wl} {tk} wall vs 0b", f"{d0b:+.1f}%", "<= -25.0%", d0b <= -25.0, "physical")
        for tk in ("t1", "t2", "t4", "t8"):
            wt = p2_ho["wall"][tk][wl]["orgs"]["org3"]
            iqr_pct = (wt["iqr_ms"] / wt["median_ms"]) * 100.0
            add_check("C2-IQR", f"{wl} {tk} Org3 IQR/med", f"{iqr_pct:.1f}%", "<= 5.0%", iqr_pct <= 5.0, "physical")

    # --- Criterion 3 / G_P2_3: Wide workloads ---
    g3 = gates["G_P2_3_target_b_wide_alloc"]
    stable_max = float(g3["stable_wide_max_1t_alloc_ratio_vs_org0b"])
    drift_max = float(g3["late_drift_wide_max_1t_alloc_ratio_vs_org0b"])
    wide_min_ir = float(g3["min_1t_ir_saving_vs_org0b_pct"])
    for wl in g3["workloads"]:
        src = lookup(wl)
        a1 = src["alloc"]["t1"][wl]["orgs"]
        ar = a1["org3"]["allocs"] / a1["org0b"]["allocs"]
        lim = drift_max if "drift" in wl else stable_max
        add_check("G_P2_3/C3", f"{wl} 1T alloc ratio vs 0b", f"{ar:.2f}x", f"<= {lim:.2f}x", ar <= lim, "deterministic")
        if has_cg:
            c = src["callgrind"][wl]["orgs"]
            d0b = pct_delta(c["org3"]["ir"], c["org0b"]["ir"])
            add_check("G_P2_3/C3", f"{wl} 1T Ir vs 0b", f"{d0b:+.1f}%", f"<= -{wide_min_ir:.1f}%", d0b <= -wide_min_ir, "deterministic")
        for tk in ("t4", "t8"):
            wt = src["wall"][tk][wl]["orgs"]
            rr = wt["org3"]["peak_rss_kb_max"] / wt["org0b"]["peak_rss_kb_max"]
            add_check("C3-RSS", f"{wl} {tk} VmHWM vs 0b", f"{rr:.2f}x", "<= 0.80x", rr <= 0.80, "physical")

    # --- Criterion 4 / G_P2_2: Giant mixed-union fallback + giant homogeneous control ---
    g2 = gates["G_P2_2_target_a_giant_fallback"]
    max_ir_0a = float(g2["max_1t_ir_overhead_vs_org0a_pct"])
    for wl in g2["workloads"]:
        src = lookup(wl)
        if has_cg:
            c = src["callgrind"][wl]["orgs"]
            d0a = pct_delta(c["org3"]["ir"], c["org0a"]["ir"])
            add_check("G_P2_2/C4", f"{wl} 1T Ir vs 0a", f"{d0a:+.1f}%", f"<= +{max_ir_0a:.1f}%", d0a <= max_ir_0a, "deterministic")
        if has_pmu:
            pm = src["pmu"]["t1"][wl]["orgs"]
            p0a = pct_delta(pm["org3"]["counters_median"]["instructions"], pm["org0a"]["counters_median"]["instructions"])
            add_check("C4-PMU", f"{wl} 1T PMU insns vs 0a", f"{p0a:+.1f}%", f"<= +{max_ir_0a:.1f}%", p0a <= max_ir_0a, "physical")
        for tk in ("t4", "t8"):
            wt = src["wall"][tk][wl]["orgs"]
            dw0a = pct_delta(wt["org3"]["median_ms"], wt["org0a"]["median_ms"])
            rr0a = wt["org3"]["peak_rss_kb_max"] / wt["org0a"]["peak_rss_kb_max"]
            add_check("C4-wall", f"{wl} {tk} wall vs 0a", f"{dw0a:+.1f}%", "<= +5.0%", dw0a <= 5.0, "physical")
            add_check("C4-RSS", f"{wl} {tk} VmHWM vs 0a", f"{rr0a:.2f}x", "<= 1.10x", rr0a <= 1.10, "physical")
        # Record StreamPlan-vs-Tape 4T live heap explicitly (non-blocking info for p2_ho_giant, gated on real_x1818)
        a4 = src["alloc"]["t4"][wl]["orgs"]
        r0a = a4["org3"]["peak_live_bytes"] / a4["org0a"]["peak_live_bytes"]
        r0b = a4["org3"]["peak_live_bytes"] / a4["org0b"]["peak_live_bytes"]
        if wl == "real_x1818_l12_def":
            lim_h = float(g2["max_4t_peak_live_heap_ratio_vs_org0a"])
            add_check("G_P2_2", f"{wl} 4T peak heap vs 0a", f"{r0a:.2f}x (0b={r0b:.2f}x)", f"<= {lim_h:.2f}x", r0a <= lim_h, "deterministic")
        else:
            # p2_ho_giant_mixed_union_16: must match 0b (StreamPlan) <= 1.05x; 0a ratio disclosed per PHASE2-EVALUATION.md
            add_check("G_P2_2/C4", f"{wl} 4T peak heap vs 0b (0a={r0a:.2f}x)", f"{r0b:.2f}x", "<= 1.05x vs 0b", r0b <= 1.05, "deterministic")

    ctrl = g2["homog_control_workload"]
    ctrl_min = float(g2["homog_control_min_1t_ir_saving_vs_org0b_pct"])
    if has_cg:
        c = tr_adv["callgrind"][ctrl]["orgs"]
        d0b = pct_delta(c["org3"]["ir"], c["org0b"]["ir"])
        add_check("G_P2_2/C4", f"{ctrl} 1T Ir vs 0b", f"{d0b:+.1f}%", f"<= -{ctrl_min:.1f}%", d0b <= -ctrl_min, "deterministic")
    if has_pmu:
        pm = tr_adv["pmu"]["t1"][ctrl]["orgs"]
        p0b = pct_delta(pm["org3"]["counters_median"]["instructions"], pm["org0b"]["counters_median"]["instructions"])
        add_check("C4-PMU", f"{ctrl} 1T PMU insns vs 0b", f"{p0b:+.1f}%", f"<= -{ctrl_min:.1f}%", p0b <= -ctrl_min, "physical")
    for tk in ("t1", "t4", "t8"):
        wt = tr_adv["wall"][tk][ctrl]["orgs"]
        d0b = pct_delta(wt["org3"]["median_ms"], wt["org0b"]["median_ms"])
        add_check("C4-ctrl", f"{ctrl} {tk} wall vs 0b", f"{d0b:+.1f}%", "<= -25.0%", d0b <= -25.0, "physical")

    # --- Criterion 5: Adverse workloads + real_prune_sensors ---
    for wl in ADVERSE_AND_PRUNE_WORKLOADS:
        for tk in ("t4", "t8"):
            wt = tr_adv["wall"][tk][wl]["orgs"]
            dw0b = pct_delta(wt["org3"]["median_ms"], wt["org0b"]["median_ms"])
            dw0a = pct_delta(wt["org3"]["median_ms"], wt["org0a"]["median_ms"])
            add_check("C5-wall", f"{wl} {tk} wall vs 0b", f"{dw0b:+.1f}%", "<= +10.0%", dw0b <= 10.0, "physical")
            add_check("C5-wall", f"{wl} {tk} wall vs 0a", f"{dw0a:+.1f}%", "<= +5.0%", dw0a <= 5.0, "physical")
        for tk in ("t1", "t4", "t8"):
            at = tr_adv["alloc"][tk][wl]["orgs"]
            rh = at["org3"]["peak_live_bytes"] / at["org0b"]["peak_live_bytes"]
            add_check("C5-heap", f"{wl} {tk} peak heap vs 0b", f"{rh:.2f}x", "<= 1.05x", rh <= 1.05, "deterministic")

    # --- Secondary Unfeatured (--no-record-avro) Comparator ---
    for wl in UNFEATURED_WORKLOADS:
        if has_cg and wl in unfeat.get("callgrind", {}):
            c = unfeat["callgrind"][wl]["orgs"]
            d0a = pct_delta(c["org3"]["ir"], c["org0a"]["ir"])
            if wl == "real_x1818_l12_def":
                add_check("Unfeat-Ir", f"{wl} 1T Ir vs unfeat 0a", f"{d0a:+.1f}%", "<= +2.0%", d0a <= 2.0, "deterministic")
            else:
                add_check("Unfeat-Ir", f"{wl} 1T Ir vs unfeat 0a", f"{d0a:+.1f}%", "<= -30.0%", d0a <= -30.0, "deterministic")
        for tk in ("t1", "t4", "t8"):
            wt = unfeat["wall"][tk][wl]["orgs"]
            dw0a = pct_delta(wt["org3"]["median_ms"], wt["org0a"]["median_ms"])
            if wl == "real_x1818_l12_def":
                if tk in ("t4", "t8"):
                    add_check("Unfeat-wall", f"{wl} {tk} wall vs unfeat 0a", f"{dw0a:+.1f}%", "<= +5.0%", dw0a <= 5.0, "physical")
            else:
                add_check("Unfeat-wall", f"{wl} {tk} wall vs unfeat 0a", f"{dw0a:+.1f}%", "<= -25.0%", dw0a <= -25.0, "physical")

    return rows, det_failures, phys_failures


def main() -> int:
    ap = argparse.ArgumentParser(
        description="Fail-closed completeness & promotion gate checker for Org 3 physical qualification"
    )
    ap.add_argument("--verify", required=True, type=Path, help="26x4T verify JSON receipt")
    ap.add_argument("--p2-heldout", required=True, type=Path, help="p2_heldout JSON receipt")
    ap.add_argument("--train-adverse", required=True, type=Path, help="train,adverse JSON receipt")
    ap.add_argument("--unfeatured", required=True, type=Path, help="unfeatured (--no-record-avro) JSON receipt")
    ap.add_argument("--mode", choices=("physical", "smoke"), default="physical")
    ap.add_argument("--min-wall-samples", type=int, default=None)
    ap.add_argument("--min-pmu-samples", type=int, default=None)
    ap.add_argument("--allow-missing-pmu", action="store_true", help="Allowed ONLY in --mode smoke")
    ap.add_argument("--allow-missing-callgrind", action="store_true", help="Allowed ONLY in --mode smoke")
    ap.add_argument("--allow-dirty", action="store_true", help="Allowed ONLY in --mode smoke")
    ap.add_argument("--expected-core-tree-sha", default=AUDITED_CORE_TREE_SHA)
    ap.add_argument("--expected-cargo-lock-sha", default=CARGO_LOCK_SHA256)
    ap.add_argument("--out-json", type=Path, default=None)
    args = ap.parse_args()

    if args.mode == "physical":
        if args.allow_missing_pmu or args.allow_missing_callgrind or args.allow_dirty:
            ap.error("--allow-missing-pmu / --allow-missing-callgrind / --allow-dirty are forbidden in --mode physical")
        if args.min_wall_samples is not None and args.min_wall_samples < 24:
            ap.error("--min-wall-samples cannot be weakened below 24 in --mode physical")
        if args.min_pmu_samples is not None and args.min_pmu_samples < 4:
            ap.error("--min-pmu-samples cannot be weakened below 4 in --mode physical")
        min_wall = 24 if args.min_wall_samples is None else args.min_wall_samples
        min_pmu = 4 if args.min_pmu_samples is None else args.min_pmu_samples
        strict_clean = True
        strict_balanced = True
        require_cg = True
        require_pmu = True
    else:
        min_wall = 1 if args.min_wall_samples is None else args.min_wall_samples
        min_pmu = 0 if args.min_pmu_samples is None else args.min_pmu_samples
        strict_clean = not args.allow_dirty
        strict_balanced = False
        require_cg = not args.allow_missing_callgrind
        require_pmu = not args.allow_missing_pmu

    errors: list[str] = []

    # 1. On-disk immutable frozen-gate & Cargo.lock checks
    fg_path = Path("research/storage_organisations/FROZEN-GATES.json")
    p2_path = Path("research/storage_organisations/PHASE2-FROZEN-GATES.json")
    lock_path = Path("Cargo.lock")
    if sha256_file(fg_path) != FROZEN_GATES_SHA256:
        errors.append(f"[disk] FROZEN-GATES.json SHA-256 mismatch: {sha256_file(fg_path)} != {FROZEN_GATES_SHA256}")
    if sha256_file(p2_path) != PHASE2_FROZEN_GATES_SHA256:
        errors.append(f"[disk] PHASE2-FROZEN-GATES.json SHA-256 mismatch: {sha256_file(p2_path)} != {PHASE2_FROZEN_GATES_SHA256}")
    if sha256_file(lock_path) != args.expected_cargo_lock_sha:
        errors.append(f"[disk] Cargo.lock SHA-256 mismatch: {sha256_file(lock_path)} != {args.expected_cargo_lock_sha}")

    p2_gates = load_json(p2_path, "PHASE2-FROZEN-GATES", errors)
    ver_rec = load_json(args.verify, "verify", errors)
    p2_rec = load_json(args.p2_heldout, "p2_heldout", errors)
    ta_rec = load_json(args.train_adverse, "train_adverse", errors)
    uf_rec = load_json(args.unfeatured, "unfeatured", errors)

    if None in (p2_gates, ver_rec, p2_rec, ta_rec, uf_rec):
        print("FAIL-CLOSED: missing or unreadable input receipt(s):", file=sys.stderr)
        for e in errors:
            print(f"  - {e}", file=sys.stderr)
        return 1

    # 2. Receipt provenance & binary distinctness checks
    check_meta(ver_rec, "verify", "storage-org,record-avro", args.expected_core_tree_sha, args.expected_cargo_lock_sha, strict_clean, errors)
    check_meta(p2_rec, "p2_heldout", "storage-org,record-avro", args.expected_core_tree_sha, args.expected_cargo_lock_sha, strict_clean, errors)
    check_meta(ta_rec, "train_adverse", "storage-org,record-avro", args.expected_core_tree_sha, args.expected_cargo_lock_sha, strict_clean, errors)
    check_meta(uf_rec, "unfeatured", "storage-org", args.expected_core_tree_sha, args.expected_cargo_lock_sha, strict_clean, errors)

    heads = [
        r.get("meta", {}).get("git_head")
        for r in (ver_rec, p2_rec, ta_rec, uf_rec)
    ]
    if not all(isinstance(h, str) and len(h) == 40 for h in heads):
        errors.append(f"[meta] missing or invalid git_head across receipts: {heads}")
    elif len(set(heads)) != 1:
        errors.append(f"[meta] inconsistent git_head across receipts: {heads}")

    ver_bin_sha = ver_rec.get("meta", {}).get("bench_rel_sha256")
    p2_bin_sha = p2_rec.get("meta", {}).get("bench_rel_sha256")
    ta_bin_sha = ta_rec.get("meta", {}).get("bench_rel_sha256")
    uf_bin_sha = uf_rec.get("meta", {}).get("bench_rel_sha256")
    if not all((ver_bin_sha, p2_bin_sha, ta_bin_sha, uf_bin_sha)):
        errors.append("[meta] missing bench_rel_sha256 in one or more receipts")
    else:
        if not (ver_bin_sha == p2_bin_sha == ta_bin_sha):
            errors.append(
                f"[meta] primary record-avro receipts used inconsistent bench_rel binaries: "
                f"verify={ver_bin_sha}, p2_heldout={p2_bin_sha}, train_adverse={ta_bin_sha}"
            )
        if p2_bin_sha == uf_bin_sha:
            errors.append(
                f"[meta] unfeatured receipt reused the identical bench_rel binary SHA ({uf_bin_sha}) "
                f"as record-avro p2_heldout — must build separately with --features storage-org only"
            )

    p2_alloc_sha = p2_rec.get("meta", {}).get("bench_alloc_sha256")
    ta_alloc_sha = ta_rec.get("meta", {}).get("bench_alloc_sha256")
    uf_alloc_sha = uf_rec.get("meta", {}).get("bench_alloc_sha256")
    if not all((p2_alloc_sha, ta_alloc_sha, uf_alloc_sha)):
        errors.append("[meta] missing bench_alloc_sha256 in p2_heldout, train_adverse, or unfeatured receipt")
    else:
        if p2_alloc_sha != ta_alloc_sha:
            errors.append(
                f"[meta] inconsistent bench_alloc_sha256 between p2_heldout ({p2_alloc_sha}) and train_adverse ({ta_alloc_sha})"
            )
        if p2_alloc_sha == uf_alloc_sha:
            errors.append(
                f"[meta] unfeatured receipt reused identical bench_alloc binary SHA ({uf_alloc_sha}) as record-avro"
            )

    if require_cg:
        p2_cg_sha = p2_rec.get("meta", {}).get("bench_cg_sha256")
        ta_cg_sha = ta_rec.get("meta", {}).get("bench_cg_sha256")
        uf_cg_sha = uf_rec.get("meta", {}).get("bench_cg_sha256")
        if not all((p2_cg_sha, ta_cg_sha, uf_cg_sha)):
            errors.append("[meta] missing bench_cg_sha256 in p2_heldout, train_adverse, or unfeatured receipt")
        else:
            if p2_cg_sha != ta_cg_sha:
                errors.append(
                    f"[meta] inconsistent bench_cg_sha256 between p2_heldout ({p2_cg_sha}) and train_adverse ({ta_cg_sha})"
                )
            if p2_cg_sha == uf_cg_sha:
                errors.append(
                    f"[meta] unfeatured receipt reused identical bench_cg binary SHA ({uf_cg_sha}) as record-avro"
                )

    # 3. Structural completeness, hash agreement, and balanced schedule checks
    check_verify_receipt(ver_rec, errors)
    p2_hashes = check_panel_completeness(
        p2_rec,
        "p2_heldout",
        P2_HELDOUT_WORKLOADS,
        PRIMARY_ORGS,
        min_wall,
        require_cg,
        require_pmu,
        min_pmu,
        strict_balanced,
        errors,
    )
    ta_hashes = check_panel_completeness(
        ta_rec,
        "train_adverse",
        TRAIN_ADVERSE_WORKLOADS,
        PRIMARY_ORGS,
        min_wall,
        require_cg,
        require_pmu,
        min_pmu,
        strict_balanced,
        errors,
    )
    uf_hashes = check_panel_completeness(
        uf_rec,
        "unfeatured",
        UNFEATURED_WORKLOADS,
        UNFEATURED_ORGS,
        min_wall,
        require_cg,
        False,  # PMU optional on secondary unfeatured comparator
        0,
        strict_balanced,
        errors,
    )

    # Cross-receipt output hash consistency between unfeatured and primary receipts
    primary_hashes = {**p2_hashes, **ta_hashes}
    for wl in UNFEATURED_WORKLOADS:
        uh = uf_hashes.get(wl)
        ph = primary_hashes.get(wl)
        if uh is None or ph is None:
            errors.append(f"[cross-receipt/{wl}] missing canonical hash (unfeatured={uh!r}, primary={ph!r})")
        elif uh != ph:
            errors.append(f"[cross-receipt/{wl}] output hash mismatch: unfeatured={uh} != primary={ph}")

    gate_rows: list[dict] = []
    det_failures: list[str] = []
    phys_failures: list[str] = []
    if not errors:
        has_cg = bool(p2_rec.get("callgrind")) and bool(ta_rec.get("callgrind"))
        has_pmu = bool(p2_rec.get("pmu")) and bool(ta_rec.get("pmu"))
        gate_rows, det_failures, phys_failures = evaluate_gates(
            p2_gates, p2_rec, ta_rec, uf_rec, has_cg, has_pmu
        )

    # Final verdict
    completeness_ok = len(errors) == 0
    det_ok = len(det_failures) == 0
    phys_ok = len(phys_failures) == 0
    if args.mode == "physical":
        overall_pass = completeness_ok and det_ok and phys_ok
        verdict = "PASS_PHYSICAL_QUALIFICATION" if overall_pass else "FAIL_CLOSED"
    else:
        overall_pass = completeness_ok and det_ok
        verdict = "PASS_SMOKE_COMPLETENESS_NOT_PHYSICAL_QUALIFICATION" if overall_pass else "FAIL_CLOSED"

    report = {
        "mode": args.mode,
        "verdict": verdict,
        "completeness_ok": completeness_ok,
        "deterministic_gates_ok": det_ok,
        "physical_wall_gates_ok": phys_ok,
        "completeness_errors": errors,
        "deterministic_failures": det_failures,
        "physical_wall_failures": phys_failures,
        "gate_checks": gate_rows,
    }
    if args.out_json is not None:
        args.out_json.parent.mkdir(parents=True, exist_ok=True)
        args.out_json.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")

    print(f"=== check_phys_qual ({args.mode}) : {verdict} ===")
    print(
        f"  completeness_errors={len(errors)}  "
        f"deterministic_failures={len(det_failures)}  "
        f"physical_wall_failures={len(phys_failures)}  "
        f"total_gate_checks={len(gate_rows)}"
    )
    if errors:
        print("\nCOMPLETENESS / PROVENANCE ERRORS (FAIL-CLOSED):")
        for e in errors[:40]:
            print(f"  - {e}")
        if len(errors) > 40:
            print(f"  ... ({len(errors) - 40} more)")
    if det_failures:
        print("\nDETERMINISTIC GATE FAILURES (FAIL-CLOSED):")
        for f in det_failures:
            print(f"  - {f}")
    if phys_failures:
        tag = "FAIL-CLOSED" if args.mode == "physical" else "NON-GATING OFF-I9 SMOKE PREVIEW"
        print(f"\nPHYSICAL WALL / IQR / PMU CHECKS ({tag}):")
        for f in phys_failures[:30]:
            print(f"  - {f}")
        if len(phys_failures) > 30:
            print(f"  ... ({len(phys_failures) - 30} more)")

    return 0 if overall_pass else 1


if __name__ == "__main__":
    sys.exit(main())
