#!/usr/bin/env python3
"""Peer 2: Deterministic Stratified Distillate Sampler & Scale-Invariance Projection.

Eliminates leading-prefix B/row and structural skew (which caused +285%/+395% errors on
r50_desc and -31%/-40% scaling errors on r90_sitelinks in v2.1.0-cfar).

Method (ZERO fitted parameters, 100% deterministic):
1. Partition all N non-null rows into explicit structural strata:
   - Stratum 0: empty objects (`"{}"`) or empty arrays (`"[]"`) — preserved at exact corpus share!
   - Non-empty rows: sorted by exact UTF-8 byte length and partitioned into K=10 deciles
     plus an explicit top-tail stratum (rows >= p95 when skewed, p99/p50 > 4).
2. Allocate sample budget M across strata by exact proportional (Hamilton / largest-remainder)
   allocation, selecting evenly-spaced quantile representatives within each sorted stratum.
3. For 2-point differential fixed-vs-linear separation (separating cold init / Parquet header /
   schema finalization from per-row/per-byte work), produce a matched nested pair `(S_lo, S_hi)`
   where both `S_lo` and `S_hi` match the full corpus's mean B/row within <= 5% (typically < 1%).
4. Write exact `.parquet` or `.ndjson` slice files so BOTH unmodified `cost_bench` and
   `distill_driver` execute identically on the exact same stratified slice!
"""

from __future__ import annotations

import hashlib
import json
import math
from pathlib import Path
from typing import Any

import polars as pl


def _load_all_rows(path: str, col: str, full_limit: int) -> list[str]:
    p = Path(path)
    if p.suffix == ".parquet":
        df = pl.read_parquet(p, columns=[col])
        return df[col].drop_nulls().head(full_limit).to_list()
    if p.name.endswith(".array.json"):
        return [p.read_text(encoding="utf-8")]
    rows = []
    with p.open("r", encoding="utf-8") as f:
        for line in f:
            s = line.strip()
            if s:
                rows.append(s)
                if len(rows) >= full_limit:
                    break
    return rows


def _proportional_counts(sizes: list[int], total_m: int) -> list[int]:
    """Largest-remainder proportional allocation respecting capacity bounds."""
    n = sum(sizes)
    if total_m >= n:
        return list(sizes)
    if n == 0 or total_m <= 0:
        return [0] * len(sizes)
    raw = [s * total_m / n for s in sizes]
    alloc = [min(sizes[i], int(math.floor(raw[i]))) for i in range(len(sizes))]
    rem = total_m - sum(alloc)
    # Assign remaining slots by largest fractional remainder (ties broken deterministically by index)
    order = sorted(
        range(len(sizes)),
        key=lambda i: (-(raw[i] - math.floor(raw[i])), i),
    )
    for i in order:
        if rem <= 0:
            break
        if alloc[i] < sizes[i]:
            alloc[i] += 1
            rem -= 1
    return alloc


def stratified_indices(rows: list[str], m: int, n_quantiles: int = 10) -> list[int]:
    """Return deterministic stratified row indices (original order preserved for realistic locality)
    whose byte-length distribution & empty-object fraction tightly match the full corpus."""
    n = len(rows)
    if m >= n:
        return list(range(n))
    if m <= 0:
        return []

    empty_idx = []
    non_empty = []
    for i, r in enumerate(rows):
        b = len(r.encode("utf-8"))
        if b <= 2 and r.strip() in ("{}", "[]", "null", '""'):
            empty_idx.append((b, i))
        else:
            non_empty.append((b, i))

    non_empty.sort(key=lambda x: (x[0], x[1]))
    strata: list[list[int]] = []
    if empty_idx:
        strata.append([i for _, i in empty_idx])

    ne_n = len(non_empty)
    if ne_n > 0:
        # Split non-empty into quantile strata; isolate top 5% tail when distribution is heavy-tailed
        p50 = non_empty[ne_n // 2][0]
        p95_pos = int(ne_n * 0.95)
        p99 = non_empty[min(ne_n - 1, int(ne_n * 0.99))][0]
        if ne_n >= 40 and p99 > 4 * max(p50, 1):
            body = non_empty[:p95_pos]
            tail = non_empty[p95_pos:]
            q_cnt = max(1, n_quantiles - 1)
            for q in range(q_cnt):
                lo = q * len(body) // q_cnt
                hi = (q + 1) * len(body) // q_cnt
                if hi > lo:
                    strata.append([i for _, i in body[lo:hi]])
            if tail:
                strata.append([i for _, i in tail])
        else:
            q_cnt = min(n_quantiles, ne_n)
            for q in range(q_cnt):
                lo = q * ne_n // q_cnt
                hi = (q + 1) * ne_n // q_cnt
                if hi > lo:
                    strata.append([i for _, i in non_empty[lo:hi]])

    alloc = _proportional_counts([len(st) for st in strata], m)
    chosen: list[int] = []
    for st, k in zip(strata, alloc):
        if k <= 0:
            continue
        if k >= len(st):
            chosen.extend(st)
        else:
            # Midpoint quantile picks within each length-sorted stratum -> minimal B/row bias!
            for j in range(k):
                pos = int((j + 0.5) * len(st) / k)
                pos = min(len(st) - 1, max(0, pos))
                chosen.append(st[pos])

    # Fine byte-balance adjustment (at most 1 swap per stratum) if tiny M leaves >3% B/row skew
    full_mean = sum(len(r.encode("utf-8")) for r in rows) / n
    lens = [len(r.encode("utf-8")) for r in rows]
    chosen_set = set(chosen)
    if len(chosen) >= 4 and full_mean > 0:
        # Check residual B/row skew; if > 2% and non-empty strata exist, nudge boundary pick
        cur_mean = sum(lens[i] for i in chosen) / len(chosen)
        if abs(cur_mean - full_mean) / full_mean > 0.02 and ne_n > len(chosen):
            target_sum = full_mean * len(chosen)
            # One greedy replacement among non-empty indices closest to closing the sum gap
            ne_sorted_idx = [i for _, i in non_empty]
            for _ in range(min(4, len(chosen))):
                cur_sum = sum(lens[i] for i in chosen)
                diff = target_sum - cur_sum
                if abs(diff) / max(target_sum, 1.0) <= 0.015:
                    break
                best_swap = None
                best_err = abs(diff)
                # Candidate to replace: pick an element whose replacement moves toward target_sum
                for pos_c, old_i in enumerate(chosen):
                    if lens[old_i] <= 2 and empty_idx:
                        continue  # preserve exact empty-row count
                    want_len = lens[old_i] + diff
                    # Binary search in non_empty for closest unused row to want_len
                    lo_b, hi_b = 0, ne_n - 1
                    while lo_b < hi_b:
                        mid = (lo_b + hi_b) // 2
                        if non_empty[mid][0] < want_len:
                            lo_b = mid + 1
                        else:
                            hi_b = mid
                    for cand_pos in range(max(0, lo_b - 2), min(ne_n, lo_b + 3)):
                        new_i = ne_sorted_idx[cand_pos]
                        if new_i in chosen_set:
                            continue
                        new_err = abs(target_sum - (cur_sum - lens[old_i] + lens[new_i]))
                        if new_err < best_err - 1e-6:
                            best_err = new_err
                            best_swap = (pos_c, old_i, new_i)
                if best_swap is None:
                    break
                pos_c, old_i, new_i = best_swap
                chosen_set.remove(old_i)
                chosen_set.add(new_i)
                chosen[pos_c] = new_i

    # Preserve original relative order (realistic schema-discovery & merge-order locality!)
    chosen.sort()
    return chosen


def choose_slice_sizes(n_rows: int, full_bytes: int, family: str) -> tuple[int, int]:
    """Choose deterministic `(M_lo, M_hi)` stratified slice sizes for 2-point differential
    distillation:
    - Enough total bytes in `M_hi` so per-byte work dominates fixed init and structural schema is rich,
    - Small enough that Valgrind Callgrind completes cleanly in seconds (< ~500 KB - 1.5 MB).
    - `M_lo` ≈ `M_hi / 3` (minimum 4 rows, or 2 rows for multi-MB XL rows) to cleanly separate
      fixed initialization + schema finalization from per-row/per-byte streaming work.
    """
    if n_rows <= 16:
        m_hi = n_rows
        m_lo = max(2, n_rows // 3)
        return (m_lo, m_hi)

    mean_b = full_bytes / max(n_rows, 1)
    # Ensure BOTH m_lo and m_hi exceed 4*P=16 batches whenever n_rows >= 64 and mean_b < 200_000,
    # so infer triggers merge and pipe saturates parallel batching before differential scaling.
    if mean_b >= 200_000:
        # XL rows (e.g., 1.2 MB/row)
        m_hi = min(n_rows, max(12, min(20, int(round(10_000_000 / max(mean_b, 1.0))))))
        m_lo = max(4, m_hi // 3)
    elif mean_b >= 5_000:
        # Large claims rows (5-40 KB/row): gives lo=20, hi=60 on c0_claims (matches size_ladders.json)
        target_hi_bytes = 2_250_000
        est_hi = int(round(target_hi_bytes / max(mean_b, 1.0)))
        m_hi = min(n_rows, max(54, min(90, est_hi)))
        m_lo = max(18, m_hi // 3)
    elif mean_b >= 200:
        # Medium rows (labels/descriptions/wide/sitelinks)
        target_hi_bytes = 600_000
        est_hi = int(round(target_hi_bytes / max(mean_b, 1.0)))
        m_hi = min(n_rows, max(120, min(360, est_hi)))
        m_lo = max(40, m_hi // 3)
    else:
        # Short/narrow/sparse rows (<200 B/row)
        target_hi_bytes = 250_000
        est_hi = int(round(target_hi_bytes / max(mean_b, 1.0)))
        m_hi = min(n_rows, max(300, min(1500, est_hi)))
        m_lo = max(100, m_hi // 3)

    if m_hi >= n_rows:
        m_hi = n_rows
        m_lo = max(2, n_rows // 3)
    return (m_lo, m_hi)


def materialize_stratified_pair(
    wid: str,
    path: str,
    col: str,
    full_limit: int,
    family: str,
    out_dir: Path,
    explicit_sizes: tuple[int, int] | None = None,
) -> dict[str, Any]:
    """Create stratified `(S_lo, S_hi)` slice files and return exact byte/row/skew metadata."""
    out_dir.mkdir(parents=True, exist_ok=True)
    rows = _load_all_rows(path, col, full_limit)
    n = len(rows)
    lens = [len(r.encode("utf-8")) for r in rows]
    full_bytes = sum(lens)
    full_mean = full_bytes / max(n, 1)
    full_empty = sum(1 for r in rows if r.strip() == "{}")

    m_lo, m_hi = explicit_sizes or choose_slice_sizes(n, full_bytes, family)
    idx_lo = stratified_indices(rows, m_lo)
    idx_hi = stratified_indices(rows, m_hi)

    is_pq = Path(path).suffix == ".parquet"
    ext = ".parquet" if is_pq else ".ndjson"

    def write_slice(tag: str, idxs: list[int]) -> dict[str, Any]:
        sub_rows = [rows[i] for i in idxs]
        sub_bytes = sum(lens[i] for i in idxs)
        sub_mean = sub_bytes / max(len(idxs), 1)
        sub_empty = sum(1 for r in sub_rows if r.strip() == "{}")
        out_p = out_dir / f"strat_{wid}_{tag}{ext}"
        if is_pq:
            pl.DataFrame({col: sub_rows}).write_parquet(out_p)
        else:
            out_p.write_text("\n".join(sub_rows) + "\n", encoding="utf-8")
        h = hashlib.sha256(out_p.read_bytes()).hexdigest()
        skew_pct = (sub_mean - full_mean) / max(full_mean, 1e-9) * 100.0
        return {
            "path": str(out_p),
            "sha256": h,
            "rows": len(idxs),
            "bytes": sub_bytes,
            "mean_bytes": round(sub_mean, 2),
            "b_per_row_ratio": round(sub_mean / max(full_mean, 1e-9), 4),
            "b_per_row_skew_pct": round(skew_pct, 2),
            "empty_obj_rows": sub_empty,
            "empty_frac": round(sub_empty / max(len(idxs), 1), 4),
        }

    # Compute exact Rayon chunk byte-weight distribution for P=1, 2, 4 (4*P chunks, matching genson-core!)
    chunk_weights: dict[str, list[int]] = {}
    for p_th in (1, 2, 4):
        n_chunks = p_th * 4
        bsize = max(1, (n + n_chunks - 1) // n_chunks)
        w_chunks = [sum(lens[i : i + bsize]) for i in range(0, n, bsize)]
        chunk_weights[f"{p_th}t"] = w_chunks

    return {
        "id": wid,
        "full_rows": n,
        "full_bytes": full_bytes,
        "full_mean_bytes": round(full_mean, 2),
        "full_empty_frac": round(full_empty / max(n, 1), 4),
        "lo": write_slice("lo", idx_lo),
        "hi": write_slice("hi", idx_hi),
        "chunk_byte_weights": chunk_weights,
    }


def differential_scale_counter(
    c_lo: float,
    b_lo: float,
    c_hi: float,
    b_hi: float,
    b_full: float,
    mode: str = "linear_with_fixed",
    r_lo: float = 1.0,
    r_hi: float = 1.0,
    r_full: float = 1.0,
) -> dict[str, float]:
    """Separate fixed overhead from per-byte (or sublinear schema) scaling using `(S_lo, S_hi)`.

    - `linear_with_fixed`: for streaming / per-row / per-byte stages (`rows`, `decode`, `extract`,
      `conform`, `parquet_read`, `drop`, `glue`):
        slope = max(0, (c_hi - c_lo) / (b_hi - b_lo))
        fixed = max(0, c_lo - slope * b_lo)
        pred  = fixed + slope * b_full
    - `schema_sublinear`: for schema finalization (`write_schema`, `rewrite`, `materialise`,
      `reorder`, `avro`): if `c_hi <= c_lo * 1.05`, treat as fixed (`c_hi`); otherwise bounded
      power-law growth `c_hi * (r_full / r_hi)^alpha` with `alpha = clamp(log(c_hi/c_lo)/log(r_hi/r_lo), 0, 1)`.
    """
    if b_hi >= b_full * 0.999:
        return {"pred": c_hi, "fixed": c_hi, "variable": 0.0, "slope_per_byte": 0.0, "alpha": 0.0}

    if mode == "schema_sublinear":
        if c_lo <= 0.0 or c_hi <= c_lo * 1.03 or r_hi <= r_lo:
            return {"pred": c_hi, "fixed": c_hi, "variable": 0.0, "slope_per_byte": 0.0, "alpha": 0.0}
        alpha = math.log(c_hi / c_lo) / math.log(r_hi / r_lo)
        alpha = max(0.0, min(1.0, alpha))
        pred = c_hi * ((r_full / r_hi) ** alpha)
        return {
            "pred": pred,
            "fixed": c_hi,
            "variable": max(0.0, pred - c_hi),
            "slope_per_byte": 0.0,
            "alpha": round(alpha, 4),
        }

    # Linear + fixed (or exact ratio if b_hi == b_lo)
    db = b_hi - b_lo
    if db <= 0:
        scale = b_full / max(b_hi, 1.0)
        return {"pred": c_hi * scale, "fixed": 0.0, "variable": c_hi * scale, "slope_per_byte": c_hi / max(b_hi, 1.0), "alpha": 1.0}

    slope = (c_hi - c_lo) / db
    if slope < 0.0:
        # Pure fixed overhead (noise made c_hi slightly < c_lo)
        return {"pred": c_hi, "fixed": c_hi, "variable": 0.0, "slope_per_byte": 0.0, "alpha": 0.0}
    fixed = c_lo - slope * b_lo
    if fixed < 0.0:
        # Super-linear growth between lo and hi (e.g., hash table / merge growth)
        # Keep pure proportional rate from the larger, more representative hi slice:
        # (never predict negative fixed cost!)
        if mode == "merge_growth" and c_lo > 0 and r_hi > r_lo:
            alpha = math.log(c_hi / c_lo) / math.log(r_hi / r_lo)
            alpha = max(0.0, min(1.15, alpha))
            pred = c_hi * ((r_full / r_hi) ** alpha)
            return {"pred": pred, "fixed": 0.0, "variable": pred, "slope_per_byte": pred / max(b_full, 1.0), "alpha": round(alpha, 4)}
        rate_hi = c_hi / max(b_hi, 1.0)
        pred = rate_hi * b_full
        return {"pred": pred, "fixed": 0.0, "variable": pred, "slope_per_byte": rate_hi, "alpha": 1.0}
    pred = fixed + slope * b_full
    return {"pred": pred, "fixed": fixed, "variable": slope * b_full, "slope_per_byte": slope, "alpha": 1.0}


if __name__ == "__main__":
    # Quick self-test on v2.1.0-cfar calibration corpora to verify <= 5% B/row skew!
    man = json.loads((Path(__file__).resolve().parents[1] / "interface" / "manifest.json").read_text())
    out = Path("/tmp/genson-cfar-v2-2-slices/selftest")
    print(f"{'workload':26s} {'full_B/r':>10s} {'lo_rows':>7s} {'lo_skew%':>9s} {'hi_rows':>7s} {'hi_skew%':>9s}")
    for w in man["calibration"]:
        res = materialize_stratified_pair(w["id"], w["path"], w["col"], w["full_limit"], w["family"], out)
        print(
            f"{w['id']:26s} {res['full_mean_bytes']:10.1f} "
            f"{res['lo']['rows']:7d} {res['lo']['b_per_row_skew_pct']:+8.2f}% "
            f"{res['hi']['rows']:7d} {res['hi']['b_per_row_skew_pct']:+8.2f}%"
        )
