# CFAR v2.2 Projector Calibration and Blind Validation Readout

**Date:** 2026-12-28
**Research branch:** `research/perf-swarm-5-cfar-v2-2`
**Base commit:** `c23c66abfd038e994072490e8e283472afb29ea4`
**Frozen validation SHA:** `50c8aae95d7929602762da6842c6cf3af886cdb1` (T3)
**Blind validation receipt SHA:** `29822a628072044842017306815e9621c4351295` (T4)
**Split SHA-256 (`research/v2_2/split_v2_2.json`):** `f9844546d0cd4b7f582ec71d93ce580d1b92de1521c247ebad5e79bbceee68b0`
**Protected paths touched vs `c23c66a`:** none (`v2.0.0`, `v2.1.0-cfar`, `research/interface/`, `research/distillate/results/`, `research/lean_interface/`, and `genson-core/src/` unchanged)

---

## Summary Verdict

Compared against `v2.1.0-cfar` (blind median absolute wall error `45.19%` at 1T and `43.60%` at 4T), the zero-fit `v2.2.0-cfar` distillate/projector/composition pipeline cut blind 1T median error in half and 4T median error by **3×** on the strictly unseen 14-workload `val_v2_2` split, and achieved **100.0% ordering accuracy (`13/13`)** on non-abstained paired deltas outside the `5.0%` noise band with `20/20` Lean Layer-A `ExactRefinement` parity.

However, **v2.2.0 did NOT pass every predeclared Gate 3 / Gate 4 target on the frozen split**, and no constants, laws, or holdout rules were refitted after opening `val_v2_2`:

| Gate | Target | v2.2.0 Result | Verdict |
|---|---|---|---|
| **Gate 1: Distillate Fidelity** | exact hash, live marks, `\|I_err\| <= 0.5%`, non-trivial `\|D1m\|/\|DLm\| <= 2.5%`, B/row skew `<= 5%` | 5/5 anchors pass | **PASS** |
| **Gate 2a: Core + Branch Projectors** | `<= 10%` med abs err (18 controlled kernels) | HSW `7.17%` all-18 / `8.41%` ho-16; TAGE `5.92%` / `7.42%` *(interim v1 `10.80%` preserved)* | **PASS** |
| **Gate 2b: Cache / Alloc / Purge** | `<= 15%` med abs err | `2.45%` all / `1.17%` cache | **PASS** |
| **Gate 2c: Sampling Size Ladders** | `<= 10%` Ir scale-invariance med abs err | `4.73%` | **PASS** |
| **Gate 3: Composed Unseen 1T** | `<= 15.0%` med abs err | `22.54%` (P75 `29.46%`, P90 `35.85%`, max `51.06%`, bias `+11.11%`, CI95 cov `50.0%`) | **FAIL** *(vs `45.19%` in v2.1)* |
| **Gate 3: Composed Unseen 4T** | `<= 15.0%` med abs err | `14.48%` (P75 `25.08%`, P90 `35.33%`, max `41.06%`, bias `-10.30%`, CI95 cov `57.1%`) | **PASS** *(vs `43.60%` in v2.1)* |
| **Gate 3: Composed Unseen 2T Scale** | `<= 10.0%` med abs err | `12.62%` (P75 `21.63%`, P90 `26.98%`, max `43.71%`, bias `-11.47%`) | **FAIL** |
| **Gate 3: Composed Unseen 4T Scale** | `<= 10.0%` med abs err | `23.37%` (P75 `32.03%`, P90 `54.43%`, max `85.17%`, bias `-19.09%`) | **FAIL** |
| **Gate 4: Ordering (`> 5%`, non-abstained)** | `100.0%` | `100.0%` (`13/13`) | **PASS** |
| **Gate 4: Known Losers (`no GO & > 0%`)** | `100.0%` across `pair_04, pair_05, pair_07` | `83.3%` (`5/6`; **0 predicted as `GO`**; sole miss `pair_04` 4T rounded to `0.00%` `INCONCLUSIVE: MEASURE`) | **FAIL (strict)** |
| **Gate 4: Hash Parity & Purge Contrast** | `ExactRefinement` parity + `pipe > infer` purge | `20/20` `hash_eq=True`; `pair_10` `pipe=42.0 ms > infer=12.0 ms` | **PASS** |

---

## Provenance and Commit Chain

All tranches are checkpointed and verified on `origin/research/perf-swarm-5-cfar-v2-2`:

- **T0 `9748048`**: Frozen unseen validation split `research/v2_2/split_v2_2.json` (14 workloads + 10 paired mechanisms `pair_01..pair_10`; unmodified after T0). Reserve chunks `s10.parquet`, `s50.parquet`, `r30.parquet` remain untouched for any future revision.
- **T1a `647594d`**: WIP probes, branch projector, and preserved interim failed Gate 2 v1 receipt (`research/v2_2/probes/core_branch_projector_validation.{json,tsv}`, `10.80%`).
- **T1b `2ce636d`**: Gate 1 (`5/5` anchors) and Gate 2 (`fe_block_probe` LSD/DSB front-end reconciliation -> HSW `7.17%/8.41%`, TAGE `5.92%/7.42%`; `mem_alloc_gate2_validation` `2.45%/1.17%`; `size_ladders` `4.73%`).
- **T2 `c74cb8d`**: Zero-fit calibration composition laws (9 calibration workloads, quiet CPU: `med_1t=11.44%`, `med_4t=7.12%`, `med_2t_sc=4.71%`, `med_4t_sc=9.67%`), `core_audit_v2_2.py` batch-isolation fix, Lean Layer-A `check_m1_early_map_admission()` fallback replay, and 7 calibration mechanism controls (`14/14` `hash_eq=True`, `100%` ordering outside noise band, `ctrl_m5_reparse_fallback` `STOP` at `+37.8%` vs `+42.4%/+66.6%`).
- **T3 `50c8aae9`**: Frozen `model_v2_2.json`, one-command `pipeline.py`, updated `audit_v2_2.py`, and `freeze_receipt_v2_2.json` hashing 12 frozen files — pushed **strictly before** opening `val_v2_2`.
- **T4 `29822a6`**: Unseen `val_v2_2` results (`research/v2_2/results/val_v2_2_workloads.{json,tsv}`, `val_v2_2_mechanisms.{json,tsv}`, `audit_v2_2.{json,md}`). Zero modifications to any frozen file vs `50c8aae9`.

Audit verification (`research/v2_2/audit_v2_2.py --check-only`):
- `v21_freeze_receipt`: `True` (all files in `research/interface/` byte-for-byte unchanged vs `c23c66a`; upstream pre-existing `core_audit_sha256` receipt difference `29add7fcb88427f4` vs `89029f02c2649e59` at `c23c66a` explicitly logged)
- `v22_freeze_receipt`: `True` (`12/12` SHA-256 hashes match)
- `protected_paths_untouched`: `True`
- `zero_calibration_leakage`: `True`
- `commit_order`: `T0 (9748048e7885) -> T3 (50c8aae95d79) -> T4 (29822a628072)`

---

## Frozen Physical Laws (`v2.2.0-cfar`, Zero Wall-Time Fits)

- **Core + Branch:** `core_audit_v2_2.py` (`body_insns`-weighted `llvm-mca-18` harmonic mean, `eff_width = 4.0`, hex pseudo-symbol filtering and batch-failure isolation), Haswell 4-wide DSB plateau front-end (`fe_block_probe.json`), `HaswellCbp` + `ITTAGE` + `RSB` mispredict penalties (`core_branch_projector_validation_v2.json`).
- **Cache / Memory / Purge:** `projectors cache --machine genson-vm-v2-2 --prefetch stream` (10 MiB effective L3, demand-load `load_L1miss/L2miss/L3miss`), `active_chunk_cap` (`active_ws_mb = peak_live_mb * threads / 16.0`), closed-queue MVA shared L3 latency, explicit 4K EPT walk term (`+39.51 cyc`), `mimalloc` v2.2.4 cross-thread purge rates (`mem_alloc_summary.json`).
- **Composition:** `roofline` overlap (`max(core + branch, mem)`), `rayon_ws` work-stealing imbalance on `4*P` chunks, `smt_alloc_l3` contention, `parquet_read` parallel for `.parquet` `> 256 KB`, `extract` parallel for `rows > 16`, serial `merge` `linear_with_fixed` when `alpha_m >= 0.70` (else `schema_sublinear`).
- **Speculative Fast-Path Admission:** `check_m1_early_map_admission()` mirrors Rust `EarlyMapSink` + `try_process_early_map` across the full input; on rejection, prices `T_base + f_scan(th) * T_admit_full(th)` using clean admissible-only stratified slices.
- **Measurement Protocol:** `--runs 9`, steady-state median of `runs[2:]`, quiet CPU, serial execution.

---

## Gate 3: Per-Cell Unseen `val_v2_2` Workloads (14 Workloads)

| Workload | Family | Size | Act 1T (ms) | Pred 1T (ms) | 1T Err | CI1 | Act 2T | 2T Sc Err | Act 4T | Pred 4T | 4T Err | CI4 | 4T Sc Err | `f_ser` | `ipc` | Spk 4T |
|---|---|---|---:|---:|---:|:---:|---:|---:|---:|---:|---:|:---:|---:|---:|---:|---:|
| `v22_s90_claims_infer` | infer | large | 1040.3 | 1175.4 | +12.99% | Y | 550.8 | -1.14% | 316.4 | 357.3 | +12.93% | Y | **-0.05%** | 0.004 | 2.85 | 0 |
| `v22_s70_claims_pipe` | pipe | large | 1158.1 | 1224.8 | +5.76% | Y | 618.5 | -2.36% | 407.7 | 369.9 | -9.28% | Y | -14.22% | 0.008 | 2.73 | 6 |
| `v22_r10_claims_cold_pipe` | cold_pipe | large | 768.4 | 956.6 | +24.50% | Y | 490.6 | -9.15% | 302.4 | 311.6 | +3.06% | Y | -17.22% | 0.034 | 2.57 | 4 |
| `v22_claims_xl_infer` | infer | large_gt_l3 | 949.2 | 585.0 | **-38.37%** | N | 573.6 | +43.71% | 411.3 | 469.4 | +14.12% | Y | **+85.17%** | **0.715** | 2.19 | 2 |
| `v22_s90_labels_infer` | infer | medium | 4.8 | 6.2 | +29.69% | N | 2.9 | -11.92% | 2.6 | 1.9 | -26.58% | N | -43.38% | 0.023 | 2.86 | 0 |
| `v22_r10_labels_pipe` | pipe | short | 6.5 | 7.1 | +8.46% | Y | 4.9 | -23.23% | 3.7 | 2.7 | -28.38% | N | -33.96% | 0.005 | 2.86 | 0 |
| `v22_s90_desc_infer` | infer | medium | 84.2 | 108.5 | +28.76% | N | 51.4 | -13.78% | 34.1 | 32.5 | -4.48% | Y | -25.82% | 0.020 | 2.45 | 0 |
| `v22_r70_desc_pipe` | pipe | short | 5.8 | 6.6 | +14.11% | Y | 4.5 | -28.59% | 2.5 | 2.3 | -9.80% | Y | -20.95% | 0.012 | 2.81 | 0 |
| `v22_r10_sitelinks_infer` | infer | short | 4.1 | 6.1 | **+51.06%** | N | 3.4 | -16.88% | 4.3 | 2.7 | -38.31% | N | **-59.16%** | 0.068 | 2.12 | 0 |
| `v22_syn_narrow_infer` | infer | medium | 90.8 | 79.7 | -12.19% | Y | 52.8 | -11.03% | 28.6 | 22.7 | -20.60% | N | -9.58% | 0.004 | 3.64 | 0 |
| `v22_syn_narrow_cold_pipe` | cold_pipe | medium | 144.1 | 114.4 | -20.58% | N | 97.5 | -23.22% | 55.9 | 33.0 | **-41.06%** | N | -25.79% | 0.007 | 3.12 | 1 |
| `v22_syn_wide_infer` | infer | medium | 154.3 | 115.6 | -25.07% | N | 92.5 | +6.32% | 59.9 | 53.5 | -10.80% | Y | +19.05% | 0.251 | 2.28 | 0 |
| `v22_syn_hetero_infer` | infer | short | 6.4 | 7.0 | +9.24% | Y | 3.9 | -13.33% | 2.7 | 2.2 | -19.40% | N | -26.22% | 0.031 | 2.87 | 0 |
| `v22_syn_sitelinks_large_infer` | infer | large | 271.4 | 352.7 | +29.98% | N | 155.2 | -8.69% | 90.3 | 103.7 | +14.83% | Y | -11.66% | 0.012 | 2.08 | 0 |

### Breakdown by Family, Size Class, and Source Class

| Group | `n` | Med 1T Abs | Med 4T Abs | Med 2T Sc Abs | Med 4T Sc Abs |
|---|---:|---:|---:|---:|---:|
| family: `pipe` | 3 | 8.46% | 9.80% | 23.23% | 20.95% |
| family: `infer` | 9 | 28.76% | 14.83% | 11.92% | 25.82% |
| family: `cold_pipe` | 2 | 22.54% | 22.06% | 16.18% | 21.51% |
| size: `large` | 4 | 18.74% | 11.10% | **5.53%** | 12.94% |
| size: `medium` | 5 | 25.07% | 20.60% | 11.92% | 25.79% |
| size: `short` | 4 | 11.67% | 23.89% | 20.06% | 30.09% |
| size: `large_gt_l3` | 1 | 38.37% | 14.12% | 43.71% | 85.17% |
| source: `real_wikidata` | 8 | 19.30% | 11.37% | 12.85% | 23.38% |
| source: `synthetic_fresh` | 5 | 20.58% | 19.40% | 11.03% | 19.05% |

### 4T MiMalloc Purge Contrast (`default` vs `off`)

| Workload | `xt_freed_MB` | Pred Purge (ms) | Act Delta (ms) | `off` (ms) | `def` (ms) | `steady_sys` (ms) | Compaction Spikes |
|---|---:|---:|---:|---:|---:|---:|---:|
| `v22_s90_claims_infer` | 119.93 | +12.14 | +8.74 | 316.43 | 325.18 | 16.51 | 0 |
| `v22_s70_claims_pipe` | 414.76 | +41.97 | -9.11 | 407.71 | 398.60 | 137.34 | 7 |
| `v22_r10_claims_cold_pipe` | 256.13 | +25.92 | -22.65 | 302.38 | 279.73 | 55.10 | 4 |

---

## Gate 4: Per-Cell Unseen Paired Mechanisms (`pair_01..pair_10`)

| Pair | Th | Pred Δ% | CI95% | Act Δ% | ΔCtor | ΔCons | ΔFB | ΔMem/P | Decision | Par Surv | Hash Eq |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---|---:|:---:|
| `pair_01_m1_early_map_s90_labels_infer` | 1T | -54.18% | [-65.4, -42.9] | -48.58% | -4.24 | +0.00 | +0.00 | -0.05 | `GO` | 0.285 | Y |
| `pair_01_m1_early_map_s90_labels_infer` | 4T | -51.71% | [-62.6, -40.9] | -75.24% | -1.21 | +0.00 | +0.00 | -0.05 | `GO` | 0.285 | Y |
| `pair_02_m1_early_map_s90_labels_cold_pipe` | 1T | -24.30% | [-31.1, -17.5] | -15.45% | -1.44 | -2.67 | +0.00 | -0.12 | `GO` | 0.285 | Y |
| `pair_02_m1_early_map_s90_labels_cold_pipe` | 4T | -23.33% | [-30.0, -16.6] | -38.51% | -0.41 | -0.76 | +0.00 | -0.13 | `GO` | 0.285 | Y |
| `pair_03_m1_forced_dag_v22_sitelinks_large_infer` | 1T | **-83.35%** | [-99.1, -67.7] | **-83.90%** | -295.14 | +0.00 | +0.00 | -18.88 | `GO` | 0.206 | Y |
| `pair_03_m1_forced_dag_v22_sitelinks_large_infer` | 4T | **-60.31%** | [-72.5, -48.1] | **-61.46%** | -60.89 | +0.00 | +0.00 | -19.11 | `GO` | 0.206 | Y |
| `pair_04_m1_early_strict_fallback_r10_desc_infer` | 1T | +0.02% | [-2.9, +3.0] | -5.99% | +0.00 | +0.00 | +0.01 | +0.00 | `INCONCLUSIVE: MEASURE` | — | Y |
| `pair_04_m1_early_strict_fallback_r10_desc_infer` | 4T | +0.00% | [-2.9, +2.9] | -25.18% | +0.00 | +0.00 | +0.00 | +0.00 | `INCONCLUSIVE: MEASURE` | — | Y |
| `pair_05_m1_early_late_incompat_fallback_infer` | 1T | +1.99% | [-1.0, +5.0] | +6.71% | +0.00 | +0.00 | +1.85 | +0.26 | `INCONCLUSIVE: MEASURE` | 0.344 | Y |
| `pair_05_m1_early_late_incompat_fallback_infer` | 4T | +2.35% | [-0.7, +5.4] | -18.73% | +0.00 | +0.00 | +0.64 | +0.26 | `INCONCLUSIVE: MEASURE` | 0.344 | Y |
| `pair_06_m5_stream_decode_s70_claims_pipe` | 1T | -32.19% | [-40.2, -24.2] | -27.25% | +0.00 | -469.09 | +0.00 | -29.89 | `GO` | 0.303 | Y |
| `pair_06_m5_stream_decode_s70_claims_pipe` | 4T | -32.17% | [-40.1, -24.2] | -21.30% | +0.00 | -142.13 | +0.00 | -30.95 | `GO` | 0.303 | Y |
| `pair_07_m5_stream_fallback_r10_claims_pipe` | 1T | +30.07% | [+20.1, +40.0] | +8.13% | +0.00 | +0.00 | +85.11 | +5.31 | `STOP` | 0.309 | Y |
| `pair_07_m5_stream_fallback_r10_claims_pipe` | 4T | **+30.06%** | [+20.1, +40.0] | **+33.41%** | +0.00 | +0.00 | +26.27 | +5.43 | `STOP` | 0.309 | Y |
| `pair_08_ctor_ladder_L2_vs_L4_v22_wide_infer` | 1T | **-30.54%** | [-38.3, -22.8] | **-29.02%** | -24.09 | +0.00 | +0.00 | -2.65 | `GO` | 0.282 | Y |
| `pair_08_ctor_ladder_L2_vs_L4_v22_wide_infer` | 4T | -30.47% | [-38.2, -22.8] | -36.14% | -6.80 | +0.00 | +0.00 | -2.67 | `GO` | 0.282 | Y |
| `pair_09_near_tie_L2_vs_L3_v22_narrow_infer` | 1T | -9.26% | [-14.2, -4.4] | -0.31% | -8.48 | +0.00 | +0.00 | -0.05 | `GO` | 0.282 | Y |
| `pair_09_near_tie_L2_vs_L3_v22_narrow_infer` | 4T | -9.24% | [-14.1, -4.3] | -18.02% | -2.39 | +0.00 | +0.00 | -0.05 | `GO` | 0.282 | Y |
| `pair_10_purge_policy_s70_claims_pipe_vs_s90_claims_infer` | 4T pipe | -10.20% | [-15.5, -4.9] | +4.84% | +0.00 | +0.00 | +0.00 | -41.97 | `GO` | — | Y |
| `pair_10_purge_policy_s70_claims_pipe_vs_s90_claims_infer` | 4T infer | -3.25% | [-6.5, +0.0] | +0.96% | +0.00 | +0.00 | +0.00 | -11.97 | `INCONCLUSIVE: MEASURE` | — | Y |

---

## Physical Residual Causes (Without Refitting)

1. **XL slice under-triggering (`v22_claims_xl_infer`: 1T `-38.37%`, 4T scale `+85.17%`):**
   With 120 × 1.29 MB rows, the stratified `S_lo = 4` slice sat below `4*P = 16`, producing `lo_Ir["merge"] = 0` while `S_hi = 12` had `hi_Ir["merge"] = 140.8M`. Combined with `hi_Ir["fixed"] = 473.5M` (`rewrite = 68.3 ms`, `write_schema = 26.5 ms`, `merge = 32.9 ms` vs `rows = 77.6 ms`), the scaled serial fraction inflated to `f_ser = 0.715`, drastically under-predicting 4T scaling (actual speedup `2.31×`). Furthermore, `S_dist = 1` row hit the 15M Ir budget, representing the entire workload's branch/cache profile from a single row.
2. **Sub-10 ms thread-pool dispatch & OS scheduling floor (`v22_r10_sitelinks_infer`, `v22_s90_labels_infer`, `v22_r10_labels_pipe`, `v22_r70_desc_pipe`, `v22_syn_hetero_infer`):**
   All five short workloads (`4.1–6.5 ms` at 1T, `2.5–4.3 ms` at 4T) under-predicted 4T time by `-9.8%` to `-38.3%` and 4T scaling by `-21.0%` to `-59.2%` (`v22_r10_sitelinks_infer` actually ran slower at 4T: `4.1 ms -> 4.3 ms`). The `49 us` synthetic Rayon micro-barrier probe misses full-call wakeup/scheduling overhead on sub-10 ms calls.
3. **1T `llvm-mca` pessimism vs pure `roofline` optimism:**
   Lower-IPC infer workloads (`v22_r10_sitelinks_infer` `ipc=2.12` `+51.1%`, `v22_syn_sitelinks_large_infer` `ipc=2.08` `+30.0%`, `v22_s90_desc_infer` `ipc=2.45` `+28.8%`, `v22_r10_claims_cold_pipe` `ipc=2.57` `+24.5%`) were systematically over-predicted at 1T by worst-case Haswell `llvm-mca` loop-body dependency chains. Conversely, high-IPC or wide/cold synthetic workloads (`v22_syn_narrow_infer` `ipc=3.64` `-12.2%`, `v22_syn_narrow_cold_pipe` `ipc=3.12` `-20.6%`, `v22_syn_wide_infer` `ipc=2.28` `-25.1%`) were under-predicted because pure `roofline` (`max(core + branch, mem)`) completely hides L2/L3/DRAM latency whenever `core + branch` is larger.
4. **Gate 4 fallback & THP compaction residuals:**
   - `pair_04` (`r10.parquet` descriptions, strict): `check_m1_early_map_admission()` correctly caught `empty_obj_strict` at row `27/6541` (`f_scan_4t = 0.0001`). The resulting overhead (`+0.00 ms` rounded) abstained honestly as `INCONCLUSIVE: MEASURE` (never `GO`), triggering the strict `pred_delta_pct > 0.0` failure. Measured 4T swung `-25.2%` (`19.1 -> 14.3 ms`) due to VM/THP noise on a short run.
   - `pair_05` (late incompatible row `4999/5000`): caught `non_scalar_or_null` (`f_scan_1t = 1.0`, `f_scan_4t = 0.9938`), predicting `+1.99%` 1T (`act = +6.71%`) and `+2.35%` 4T (`act = -18.73%`), abstaining as `INCONCLUSIVE: MEASURE`.
   - `pair_09` (`L2_vs_L3` narrow constructor): predicted `-9.26%` `GO` while actual was `-0.31%` (1T) / `-18.02%` (4T), reflecting modest `llvm-mca` pessimism on `L3`'s layout relative to `L2` at 1T.
   - `pair_10` (`s70_claims_pipe` 4T purge): predicted `-41.97 ms` (`-10.2%`, `GO`) vs measured `+18.41 ms` (`+4.84%`) across **7 THP compaction spikes** (`iqr = 71.6 ms`, `steady_sys = 137.3 ms`), demonstrating that Linux THP compaction variance can swamp a `~42 ms` purge signal on `~400 ms` 4T runs.
5. **Minor frozen CLI wrapper quirk:** `python3 research/v2_2/pipeline.py audit` passes `sys.argv` containing `"audit"` into `audit_v2_2.main()`, causing `argparse` to exit with code 2. Invoking `python3 research/v2_2/audit_v2_2.py` directly runs cleanly; left untouched to preserve T3 freeze integrity.

---

## Reproducible Usage

On branch `research/perf-swarm-5-cfar-v2-2` (T4 = `29822a628072044842017306815e9621c4351295`):

```bash
python3 research/v2_2/pipeline.py probe
python3 research/v2_2/pipeline.py distill --workload <workload.json> --out /tmp/d.json
python3 research/v2_2/pipeline.py project --distillate /tmp/d.json
python3 research/v2_2/pipeline.py validate --part all --stage eval
python3 research/v2_2/audit_v2_2.py
```

## Environment & Measurement Limitations

- **No hardware PMU:** This KVM guest returns `ENOENT` on `perf_event_open` hardware counters. Physical measurements use `rdtscp`, quiet-CPU wall time, and `getrusage`; microarchitectural counts (`Ir`, cache fills, branch mispredicts, `llvm-mca-18` IPC) are explicitly separated as simulated proxies.
- **`HaswellCbp` history lengths:** Skylake-like lengths `[22, 58, 186]` are assumed; `periodic32` remains sensitive to exact hardware PHR history length.
- **Linux THP compaction spikes:** Heavy 4T allocation workloads (`v22_s70_claims_pipe`, `v22_r10_claims_cold_pipe`, `pair_10`) hit synchronous compaction (`steady_sys` `55–137 ms`), limiting single-session wall repeatability at the `~10–40 ms` scale.
