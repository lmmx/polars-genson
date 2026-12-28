# Composition & Non-Double-Counting Reconciliation: `S1`, `M1`, `M5`, and `C1`/`C2`/`C3`

- **Date:** 2026-12-28
- **Active branch:** `research/finalization-direct-compile`
- **Frozen prior controls (not re-run or double-counted):**
  - **`S1` (`in-place-summary`, `SummaryArena`):** `ctor-lower-bounds.md` (`L2` `InPlaceSummarySink` vs `L4` `RowStates`)
  - **`M1` (`m1-early-map` / `m1-forced-dag-bypass`):** `m1-crossover@cbdf61ca` (`m1-crossover-report.md`)
  - **`M5` (`StreamPlan` streaming Arrow decode):** `m5-streaming-decode@4d144b8c` (`m5-streaming-decode.md`)
- **This campaign's receipts:** [`data/baseline_ladder_cg.json`](data/baseline_ladder_cg.json), [`data/candidate_ladder_cg.json`](data/candidate_ladder_cg.json), [`data/baseline_e2e_and_cold_pipe.json`](data/baseline_e2e_and_cold_pipe.json), [`data/candidate_summary.json`](data/candidate_summary.json)

---

## 1. Disjoint Stage Ownership Matrix

Every optimization owns a strict slice of `[Front, F1, F2+drop_dag, F3..F6, F7ab, Decode]`. Two optimizations may only be summed when their column sets are **disjoint**:

| Optimization | `Front` (rows+merge) | `F1` (`to_dag`) | `F2 + drop_dag` (rewrite/unify) | `F3..F6` (JSON→Avro) | `F7ab` (Arrow+Plan) | `Decode` (Arrow rows) | Overlap Rule |
|---|:---:|:---:|:---:|:---:|:---:|:---:|---|
| **`S1`** (`SummaryArena`) | **OWN** | **OWN** | — | — | — | — | Replaces `Front + F1` |
| **`M1`** (`early-map` / bypass) | **COND**\* | **COND**\* | — | — | — | — | \*Forced-map columns only (`0%` on claims/entities/wide) |
| **`C1`** (`compile-typed-dag`) | — | **OWN** *(drop under `S1`)* | **OWN** | — | — | — | When composing with `S1`, **exclude `C1`'s `F1` delta** |
| **`C2`** (`compile-direct-avro`) | — | *(implies `C1`)* | *(implies `C1`)* | **OWN** | — | — | Disjoint from `S1`, `M1`, `M5` |
| **`C3`** (`compile-direct-arrow`) | — | *(implies `C1`)* | *(implies `C1`)* | **OWN** | **OWN** | — | Disjoint from `S1`, `M1`, `M5` |
| **`M5`** (`StreamPlan`) | — | — | — | — | — | **OWN** | Strictly disjoint from `S1`, `M1`, `C1`, `C2`, `C3` |

---

## 2. Disjoint-Stage Baseline & Candidate `Ir` (`cold_pipe` Corpora, `M Ir`)

| Corpus | `Front` | `F1` (`base → c1`, `Δ`) | `F2+dd` (`base → c1`, `Δ`) | `F3..F6` (`base`) | `F7ab` (`base`) | `C3` (`F3..F7b`) | `Decode` (`base`) | Total `cold_pipe` |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| `real_claims_pq` | 97.9 | 22.8 → 18.5 (-4.3) | 86.1 → 44.6 (**-41.5**) | 1.1 | 0.4 | 0.2 | 52.6 | 260.5 |
| `real_x1818_l12_wiki` | 88.8 | 24.6 → 20.2 (-4.4) | 91.6 → 45.5 (**-46.1**) | 1.1 | 0.4 | 0.2 | 59.4 | 265.7 |
| `real_x1818_l12_def` | 92.8 | 24.6 → 20.2 (-4.4) | 2.5 → 2.0 (-0.5) | 35.2 | 13.1 | **4.8** | 77.1 | 232.4 |
| `syn_sc_claims` | 1,215.2 | 180.1 → 184.8 (+4.7) | 685.1 → 221.4 (**-463.7**) | 2.3 | 0.7 | 0.4 | 812.9 | 2,913.1 |
| `syn_wide_norewrite_2000` | 202.1 | 10.0 → 6.4 (-3.6) | 4.2 → 3.8 (-0.4) | 285.8 | 86.8 | **30.1** | 419.1 | 922.0 |
| `real_prune_sensors` | 0.1 | 0.0 → 0.0 (-0.0) | 0.1 → 0.0 (-0.0) | 0.2 | 0.1 | **0.1** | 0.2 | 0.6 |
| `syn_sc_narrow` *(R3)* | 427.1 | 0.0 → 0.0 (-0.0) | 0.0 → 0.0 (-0.0) | 0.2 | 0.1 | 0.0 | 673.8 | 1,121.8 |
| `syn_sc_events` *(R3)* | 257.3 | 0.1 → 0.1 (-0.0) | 0.1 → 0.0 (-0.0) | 1.1 | 0.4 | 0.2 | 385.8 | 648.8 |
| `real_labels_pq_map` *(R3)* | 286.9 | 0.3 → 0.2 (-0.2) | 0.1 → 0.0 (-0.0) | 0.1 | 0.0 | 0.0 | 326.3 | 614.9 |

---

## 3. Reconciling `S1` (`SummaryArena`) Without Double Counting `F1`

Frozen `S1` reference (`ctor-lower-bounds.md`, `L2` vs `L4`):
- `cal_c0_claims_infer`: `-11.96%` 1T / `-91.55%` allocs (197k vs 2.33M)
- `cal_c0_labels_infer`: `-63.53%` 1T / `-99.95%` allocs
- `cal_c0_aliases_infer`: `-59.20%` 1T / `-99.93%` allocs
- `cal_syn_wide_infer`: `-37.05%` 1T / `-99.66%` allocs
- `cal_syn_narrow_infer`: `-4.41%` 1T / `-99.58%` allocs

Because `S1` already replaces `RowStates → SchemaBuilder → Dag` (`Front + F1`), **do NOT add `C1`'s `F1` saving (`-4.3M` to `-4.4M Ir` on `real_claims_pq` / `real_x1818_l12_*`) on top of `S1`**. Only `C1`'s strictly disjoint `F2 + drop_dag` saving is additive:
- `real_claims_pq`: incremental `C1` (`F2+dd` only) = **`-41.5M Ir`** (`-15.9%` of `cold_pipe`), vs `-45.8M` if `F1` were mistakenly double-counted.
- `real_x1818_l12_wiki`: incremental `C1` (`F2+dd` only) = **`-46.1M Ir`** (`-17.4%` of `cold_pipe`), vs `-50.5M` if `F1` were mistakenly double-counted.
- `syn_sc_claims`: incremental `C1` (`F2+dd` only) = **`-463.7M Ir`** (`-15.9%` of `cold_pipe`).
- `real_x1818_l12_def`: incremental `C1` (`F2+dd` only) = `-0.5M Ir` (`-0.2%`); **incremental `C3` (`F3..F7b`) = `-43.5M Ir` (`-18.7%` of `cold_pipe`)**.
- `syn_wide_norewrite_2000`: incremental `C1` (`F2+dd` only) = `-0.4M Ir`; **incremental `C3` (`F3..F7b`) = `-342.5M Ir` (`-37.1%` of `cold_pipe`)**.

*Note:* `S1` is measured in wall-clock/allocs on `cal_*` benchmarks rather than our `22`-corpus Callgrind ladder, so we intentionally do **not** fabricate a combined `S1 + C1` total `% Ir` number without running `S1` in the same Callgrind harness.

---

## 4. Reconciling `M1` (Forced-Map Columns Only)

Frozen `M1` reference (`m1-crossover-report.md`):
- `M1-S2` (`m1-early-map`, `allow_empty`): `c0_labels_forced` `-94.90% Ir` / `-96.36%` 1T (`cold_pipe`: `-83.89% Ir`); `c0_descriptions_forced` `-94.08% Ir`.
- `M1-R2` (`m1-forced-dag-bypass`): `c0_sitelinks_forced` `-87.34% Ir` (`cold_pipe`: `-80.50% Ir`).
- **Claims & production `map_threshold=0` hit rate: `0.00%`.**

**Zero overlap / zero double counting:** `M1` accelerates forced-map columns (`real_labels_pq_forced` is Regime 3 for our compiler: `0.005%` finalization), whereas `C1`/`C2`/`C3` accelerate unforced claims unification (`F2+dd`), wide schemas (`F3..F6`), and Arrow lowering (`F7ab`) where `M1` has `0.00%` hit rate. They target disjoint columns.

---

## 5. Exact Non-Double-Counted `C3 + M5` Composition (`cold_pipe`)

`M5` (`StreamPlan`) owns only `Decode`. Using the conservative lower of M5's measured `stage_decode` savings (`-46.78%` on `c0_200`; `s30_200` was `-48.11%`), `m5_save = round(base_decode_ir * 0.4678)`:

| Corpus | Base `cold_pipe` | `C3` Alone | `M5` Alone *(conservative)* | **`C3 + M5` Additive** | Regime |
|---|---:|---:|---:|---:|---|
| `real_prune_sensors` | 0.6M | **-46.96%** | -13.38% | **-60.34%** | Wall 1 (C3 leads) |
| `syn_wide_norewrite_2000` | 922.0M | **-37.71%** | -21.27% | **-58.98%** | Wall 1 (both large) |
| `syn_deep_12_norewrite` | 18.2M | **-23.17%** | -24.15% | **-47.32%** | Balanced (`C3 ≈ M5`) |
| `real_x1818_l12_def` | 232.4M | **-18.87%** | -15.52% | **-34.39%** | Balanced (`C3 ≈ M5`) |
| `real_x1818_l12_wiki` | 265.7M | -17.88%\* | -10.46% | -28.34% | Wall 2 (`C2`: -19.42%) |
| `real_claims_pq` | 260.5M | -16.54%\* | -9.45% | -25.99% | Wall 2 (`C2`: -17.96%) |
| `syn_sc_claims` | 2,913.1M | -14.17%\* | -13.05% | -27.22% | Wall 2 (`C2`: -16.45%) |
| `syn_sc_labels` | 402.0M | -5.50% | **-24.09%** | **-29.59%** | Decode-heavy (M5 leads) |
| `syn_sc_events` | 648.8M | -1.02% | **-27.82%** | **-28.84%** | Regime 3 (M5 only) |
| `real_labels_pq_map` | 614.9M | -0.44% | **-24.83%** | **-25.27%** | Regime 3 (M5 only) |
| `syn_sc_narrow` | 1,121.8M | +0.18% | **-28.10%** | **-27.92%** | Regime 3 (M5 only) |

\* Honest note: on the 3 claims corpora, `cand_cold_pipe` (`stage_cold_pipe_direct_arrow`) currently trails `c2` by `+1.4%..+2.3%` because it calls `build_merged_builder`, allocates `opt_rows`, and runs `art.ir.emit_json_string()` + `hash_bytes` inside the `measured(...)` window (whereas `cold_pipe` keeps `opt_rows` and schema hashing outside). On wide schemas (`syn_wide_norewrite_2000`, `real_prune_sensors`, `real_x1818_l12_def`, `syn_deep_12_norewrite`), `C3` and `M5` stack cleanly with zero overlap.
