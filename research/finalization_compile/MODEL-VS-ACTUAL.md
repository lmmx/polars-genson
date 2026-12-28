# Model vs Actual: Direct Finalization & Conversion Compilation (`C1`, `C2`, `C3`)

- **Date:** 2026-12-28
- **Branch:** `research/finalization-direct-compile`
- **Baseline (`master` at start):** `43621a2fa0c7e0b51bb7ded814b5a585ff2416c5`
- **Frozen predictions:** [`frozen_predictions.json`](frozen_predictions.json) (frozen in CP1 `475403e`, unmodified; `git diff HEAD -- research/finalization_compile/frozen_predictions.json` is empty)
- **Checkpoints:** CP1 `475403e`, CP1 raw Callgrind archive `af898e2`, CP2 `c5c61a1`
- **Receipts:** [`data/candidate_provenance.json`](data/candidate_provenance.json), [`data/candidate_ladder_cg.json`](data/candidate_ladder_cg.json), [`data/candidate_ladder_alloc.json`](data/candidate_ladder_alloc.json), [`data/candidate_e2e_and_cold_pipe.json`](data/candidate_e2e_and_cold_pipe.json), [`data/candidate_fallback.json`](data/candidate_fallback.json), [`data/candidate_abba_and_rss.json`](data/candidate_abba_and_rss.json), [`data/candidate_summary.json`](data/candidate_summary.json)

---

## 1. Stop-Rule & GO/STOP Gate Evaluation

Every frozen rule from `frozen_predictions.json` is evaluated below against measured deterministic Callgrind `Ir`, heap allocation counters (`alloc-stats`), solo ABBA 1T/4T wall/RSS runs, and exact hash parity.

| Gate | Frozen Criterion | Measured Result | Verdict |
|---|---|---|---|
| `parity_gate` | 0 mismatches on JSON Schema, Avro JSON, Arrow Fields, `NormalisePlan`, and `Err` strings across 22 corpora + Lean adversarial + fuzz | **0 mismatches**: 66/66 ladder corpus-arm checks, 90/90 E2E checks, 33/33 `cold_pipe` checks (incl. `decode_hash`), 4/4 fallback checks, ABBA 1T/4T hash checks, blind `finalise_compile_parity` tests (19×3 real, 19 adversarial, wide collision, depth-42 fallback, 250 fuzz) | **PASS** |
| `c1_go_gate` | `>= 35%` `Ir` reduction on `F1+F2` on `real_pp_claims_30` & `syn_sc_claims`, `>= 50%` alloc reduction, `<= +5%` peak RSS | `real_pp_claims_30`: **`-43.51%` `Ir`** (`-54.56%` allocs, RSS `-0.3%` 1T / `+0.0%` 4T); `syn_sc_claims`: **`-53.05%` `Ir`** (`-77.59%` allocs, RSS `-0.0%` 1T / `+1.6%` 4T) *(after fixing the pre-gate `F1` regression documented in §5)* | **PASS** (1/6 isolated bands IN, 5/6 OUT — see §2) |
| `c2_go_gate` | `>= 60%` `Ir` reduction on `F3..F6` (4 gate corpora), `>= 40%` E2E `Ir` on `syn_sc_entities` & `syn_wide_collision_500`, `<= +5%` peak RSS | `syn_sc_entities`: **`-82.39%`** (`F3..F6`), **`-66.42%`** E2E, RSS **`-40.1%` 1T / `-38.2%` 4T**; `syn_wide_norewrite_2000`: **`-87.43%`** (`-51.20%` E2E, RSS `-33.0%`/`-21.2%`); `syn_wide_collision_500`: **`-85.95%`** (**`-69.09%`** E2E, RSS `-12.9%`/`-6.6%`); `real_x1818_l26_def`: **`-83.54%`** (RSS `+0.1%`/`+0.9%`) | **PASS** (7/7 isolated bands IN) |
| `c3_go_gate` | `>= 80%` `Ir` reduction on `F3..F7b` (`syn_sc_entities`, `syn_wide_norewrite_2000`, `real_x1818_l26_def`), exact Arrow + `ArrowPlan` + `Err` parity | `syn_sc_entities`: **`-88.94%`** (`-88.58%` allocs); `syn_wide_norewrite_2000`: **`-91.92%`** (`-89.96%` allocs); `real_x1818_l26_def`: **`-90.09%`** (`-89.16%` allocs); 100% Arrow/`decode_hash`/`Err` parity | **PASS** (6/6 isolated bands IN) |
| `fallback_gate` | Early O(1) meta bailout `<= +1.0%` `Ir` vs baseline; worst-case late bailout measured + `a*_min` | `c2 vs base`: `early_root` **`-8.372%`**, `last_prop` **`-8.441%`**, `depth_36` **`-12.863%`**, `admitted_wide` **`-68.880%`**, `a*_min = 0.0`. Isolated `c2 vs c1`: `early_root` **`-7.424%`**, `last_prop` **`-7.430%`**, `depth_36` **`-10.528%`**, `admitted_wide` **`-68.533%`**, `a*_min = 0.0`. *(Note §4 on `F4`/`F5a` deletion inside `c2`'s fallback path.)* | **PASS** |
| `negative_regime_disclosure` | Disclose Regime 3 corpora (`<= 0.5%` E2E / `<= 0.2%` `cold_pipe`) where faster compilation cannot move E2E/`cold_pipe` | Reported in §6: `syn_sc_narrow` (`0.046%` E2E), `real_labels_pq_forced` (`0.005%` E2E), `real_labels_pq_map` (`0.144%` E2E), `syn_sc_usual` (`0.355%` E2E), `syn_sc_events` (`0.481%` E2E) | **PASS** |

---

## 2. Frozen Predictions vs Measured Actuals (Isolated Stage Budgets)

### 2.1 C1 (`compile-typed-dag`): `F1 + F2a + F2b + drop_dag`

Note: `syn_wide_collision_500` and all small stages were re-parsed after fixing `parse_cg_file` in `run_candidate_campaign.py` to pass `--auto=no --threshold=100` (preventing 1-`Ir` auto-annotation matches); zero bogus 1-`Ir` entries remain across all 66 ladder files.

| Corpus | Base `F1+F2+dd` | Cand `F1+F2+dd` | Actual `Δ%` | Frozen Pred | Frozen Band | In Band? | `F1 Δ%` | `F2+dd Δ%` | Alloc `Δ%` | Bytes `Δ%` |
|---|---:|---:|---:|---:|---:|:---:|---:|---:|---:|---:|
| `real_pp_claims_30` | 1,532.4M | 865.7M | **-43.51%** | -56.1% | [-68.1, -44.1] | **OUT** (+0.59 pp) | -22.8% | -51.1% | -54.56% | -12.04% |
| `syn_sc_claims` | 865.2M | 406.2M | **-53.05%** | -57.1% | [-69.1, -45.1] | **IN** | +2.6% | -67.7% | -77.59% | -52.18% |
| `real_x1818_l26_wiki` | 390.9M | 221.9M | **-43.24%** | -56.6% | [-68.6, -44.6] | **OUT** (+1.36 pp) | -19.5% | -50.4% | -52.90% | -14.86% |
| `real_claims_pq` | 108.9M | 63.1M | **-42.09%** | -57.0% | [-69.0, -45.0] | **OUT** (+2.91 pp) | -18.9% | -48.2% | -52.53% | -15.17% |
| `real_x1818_l12_wiki` | 116.2M | 65.7M | **-43.45%** | -57.0% | [-69.0, -45.0] | **OUT** (+1.55 pp) | -17.8% | -50.3% | -62.61% | -24.74% |
| `real_x1818_l26_def` | 97.9M | 78.9M | **-19.39%** | -46.2% | [-58.2, -34.2] | **OUT** (+14.81 pp) | -19.5% | -18.0% | -72.86% | **+60.96%** |

**Why C1 landed above its frozen `-56%..-57%` center (honest model miss):**
1. **`F1` retained ~77–102% of baseline `Ir`:** after fixing the `to_dag_with_keywords` and UTF-8 slicing regression (§5), `required_to_dag_fast` still sorts required keys with `sort_unstable_by` and interns every `sym`, and `syn_sc_claims` `F1` sits at `+2.6%` (`180.1M → 184.8M`) while `F2+dd` drops `-67.7%`.
2. **`real_x1818_l26_def` is `F1`-dominated (`90.7M` of `97.9M`):** only `6.7M` `Ir` of map unification exists to eliminate, so the frozen `-46.2%` model over-predicted `F1` deletion; actual `F1` dropped `-19.5%` and total `F1+F2+dd` dropped `-19.39%`.
3. **Allocation bytes on `real_x1818_l26_def` (`+60.96%`):** flat open-addressed power-of-2 arena doubling reserves contiguous capacity (`F1`: `2.64 MB → 4.93 MB`), while cutting allocation *count* by **`-72.86%`** (`18,301 → 4,967`) and lowering `peak_live` (`104.48 MB → 103.91 MB`) and RSS (`-0.1%` 1T, `+0.8%` 4T).

Selected non-frozen C1 corpora (from all 22 measured): `syn_wide_norewrite_2000` `-54.82%` (`-71.14%` allocs), `syn_many_unions_100` `-44.91%`, `syn_wide_collision_500` `-25.29%` (`2.03M → 1.51M`, `-82.42%` allocs), `syn_sc_entities` `-8.39%`, `syn_unify_hetero_200` `-26.93%`.

### 2.2 C2 (`compile-direct-avro`): `F3..F6` (`+ drop_json_val + drop_avro_clone`)

`cand_ir_to_value` measures `Dag → AvroIr → serde_json::Value` (exact API parity); `cand_ir_to_json` measures `Dag → AvroIr → JSON String` (skipping Avro `Value` materialisation entirely).

| Corpus | Base `F3..F6` | Cand `→ Value` | `Δ%` (`Value`) | `Δ%` (`JSON`) | Frozen Pred | Frozen Band | In Band? | Alloc `Δ%` | Bytes `Δ%` |
|---|---:|---:|---:|---:|---:|---:|:---:|---:|---:|
| `syn_sc_entities` | 1,672.6M | 294.6M | **-82.39%** | **-89.00%** | -81.7% | [-91.7, -69.7] | **IN** | -71.50% | -64.23% |
| `syn_wide_norewrite_2000` | 285.8M | 35.9M | **-87.43%** | **-93.12%** | -83.0% | [-93.0, -71.0] | **IN** | -73.61% | -71.49% |
| `syn_wide_collision_500` | 67.1M | 9.4M | **-85.95%** | **-91.20%** | -88.4% | [-95.0, -76.4] | **IN** | -72.75% | -64.73% |
| `real_x1818_l26_def` | 113.0M | 18.6M | **-83.54%** | **-90.62%** | -81.8% | [-91.8, -69.8] | **IN** | -71.78% | -63.89% |
| `real_x1818_l12_def` | 35.2M | 5.8M | **-83.56%** | **-90.67%** | -81.7% | [-91.7, -69.7] | **IN** | -71.49% | -64.62% |
| `syn_sc_labels` | 17.2M | 3.2M | **-81.43%** | **-88.90%** | -79.6% | [-89.6, -67.6] | **IN** | -65.65% | -59.09% |
| `syn_deep_12_norewrite` | 3.7M | 0.7M | **-80.15%** | **-85.76%** | -83.9% | [-93.9, -71.9] | **IN** | -69.57% | -61.55% |

**7/7** isolated C2 predictions land squarely inside their frozen bands.

### 2.3 C3 (`compile-direct-arrow`): `F3..F7b` (`Dag → AvroIr → ArrowFields + NormalisePlan`)

| Corpus | Base `F3..F7b` | Cand `C3` | Actual `Δ%` | Frozen Pred | Frozen Band | In Band? | Alloc `Δ%` | Bytes `Δ%` |
|---|---:|---:|---:|---:|---:|:---:|---:|---:|
| `syn_sc_entities` | 2,294.7M | 253.9M | **-88.94%** | -93.6% | [-98.0, -83.6] | **IN** | -88.58% | -81.82% |
| `syn_wide_norewrite_2000` | 372.6M | 30.1M | **-91.92%** | -94.3% | [-98.0, -84.3] | **IN** | -89.96% | -85.00% |
| `syn_wide_collision_500` | 83.6M | 8.1M | **-90.32%** | -95.2% | [-98.0, -85.2] | **IN** | -87.83% | -80.65% |
| `real_x1818_l26_def` | 155.5M | 15.4M | **-90.09%** | -91.1% | [-98.0, -81.1] | **IN** | -89.16% | -81.99% |
| `real_x1818_l12_def` | 48.4M | 4.8M | **-90.13%** | -90.6% | [-98.0, -80.6] | **IN** | -88.94% | -82.35% |
| `syn_sc_labels` | 23.6M | 2.8M | **-88.03%** | -93.8% | [-98.0, -83.8] | **IN** | -84.87% | -79.76% |

**6/6** isolated C3 predictions land inside their frozen bands, cutting Arrow-consumer allocations by **84.9%–90.0%** and bytes by **79.8%–85.0%**.

---

## 3. End-to-End (`avro=1`), `cold_pipe`, and Solo ABBA Wall-Clock / RSS

Note: `c2` enables `compile-typed-dag` (`C1+C2`) and `c3` enables `compile-direct-avro` (`C1+C2+C3`).

### 3.1 E2E `avro=1` `Ir` Deltas

| Corpus | Base `Ir` | `c1` | `c2` (`C1+C2`) | `c3` (`C1+C2+C3`) | Frozen `C1+C2` Band |
|---|---:|---:|---:|---:|---:|
| `syn_sc_entities` | 2,074.9M | -1.37% | **-66.42%** | -66.42% | [-74.0, -58.0] **IN** |
| `syn_wide_collision_500` | 84.5M | -1.76% | **-69.09%** | -69.09% | [-76.0, -60.0] **IN** |
| `syn_wide_norewrite_2000` | 502.9M | -2.11% | **-51.20%** | -51.20% | [-55.0, -40.0] **IN** |
| `real_prune_sensors` | 0.4M | -11.61% | **-44.91%** | -44.97% | *(not frozen)* |
| `syn_deep_12_norewrite` | 8.8M | -0.94% | **-34.28%** | -34.28% | *(not frozen)* |
| `real_x1818_l12_wiki` | 206.2M | **-24.60%** | -25.01% | -25.01% | [-38.0, -24.0] **IN** |
| `real_claims_pq` | 207.9M | **-22.09%** | -22.50% | -22.51% | [-35.0, -22.0] **IN** |
| `syn_sc_claims` | 2,100.1M | **-22.72%** | -22.82% | -22.81% | [-28.0, -17.0] **IN** |
| `real_x1818_l12_def` | 155.3M | -3.53% | **-22.18%** | -22.18% | [-32.0, -18.0] **IN** |
| `syn_sc_labels` | 195.0M | -1.09% | -8.15% | -8.15% | *(not frozen)* |
| `syn_sc_narrow` *(Regime 3)* | 447.9M | +0.11% | +0.08% | +0.08% | [-0.1, +0.1] **IN** (`c2`) |

### 3.2 `cold_pipe` `Ir` Deltas (Incl. Non-Double-Counted `C3 + M5`)

| Corpus | Base `Ir` | `c1` | `c2` | `c3` | Frozen `C3` Band | `m5` only | `c3 + m5` |
|---|---:|---:|---:|---:|---:|---:|---:|
| `real_prune_sensors` | 0.6M | -7.69% | -31.97% | **-46.96%** | [-48.0, -30.0] **IN** | -13.38% | **-60.34%** |
| `syn_wide_norewrite_2000` | 922.0M | -1.25% | -28.01% | **-37.71%** | [-40.0, -25.0] **IN** | -21.27% | **-58.98%** |
| `syn_deep_12_norewrite` | 18.2M | -0.57% | -16.56% | **-23.17%** | *(not frozen)* | -24.15% | **-47.32%** |
| `real_x1818_l12_def` | 232.4M | -2.38% | -14.83% | **-18.87%** | [-26.0, -15.0] **IN** | -15.52% | **-34.39%** |
| `real_x1818_l12_wiki` | 265.7M | -19.10% | **-19.42%** | -17.88% *(reg. §5)* | *(not frozen)* | -10.46% | -28.34% |
| `real_claims_pq` | 260.5M | -17.62% | **-17.96%** | -16.54% *(reg. §5)* | *(not frozen)* | -9.45% | -25.99% |
| `syn_sc_claims` | 2,913.1M | -16.34% | **-16.45%** | -14.17% *(reg. §5)* | *(not frozen)* | -13.05% | -27.22% |
| `syn_sc_labels` | 402.0M | -0.53% | -3.95% | -5.50% | *(not frozen)* | -24.09% | -29.59% |
| `syn_sc_events` *(Regime 3)* | 648.8M | -0.86% | -0.99% | -1.02% | [-0.3, +0.1] *(see §6)* | -27.82% | -28.84% |
| `real_labels_pq_map` *(Regime 3)* | 614.9M | -0.44% | -0.44% | -0.44% | [-0.2, +0.1] *(see §6)* | -24.83% | -25.27% |
| `syn_sc_narrow` *(Regime 3)* | 1,121.8M | +0.09% | +0.13% | +0.18% | [-0.1, +0.1] *(see §6)* | -28.10% | -27.92% |

### 3.3 Solo ABBA Wall-Clock & Peak RSS (5 reps interleaved, `RAYON_NUM_THREADS ∈ {1, 4}`)

| Corpus | Threads | Base (ms / MB) | `c1` Wall / RSS | `c2` Wall / RSS | `c3` Wall / RSS |
|---|---:|---:|---:|---:|---:|
| `real_pp_claims_30` | 1T | 993.6 / 373.8 | **-21.1%** / -0.3% | -14.3% / -0.8% | +12.9%* / -0.8% |
| `real_pp_claims_30` | 4T | 518.1 / 396.6 | **-21.1%** / +0.0% | **-21.2%** / +0.5% | **-23.9%** / +0.6% |
| `syn_sc_claims` | 1T | 644.8 / 204.9 | **-35.3%** / -0.0% | **-38.0%** / -0.1% | **-36.6%** / +0.0% |
| `syn_sc_claims` | 4T | 318.4 / 216.8 | **-20.8%** / +1.6% | **-23.4%** / +1.0% | **-28.2%** / +1.1% |
| `real_x1818_l26_wiki` | 1T | 261.3 / 122.1 | -10.8% / +0.0% | -6.8% / +0.0% | -9.3% / +0.3% |
| `real_x1818_l26_wiki` | 4T | 344.4 / 137.8 | **-26.8%** / +1.8% | **-26.8%** / +1.8% | **-25.5%** / +2.0% |
| `real_x1818_l26_def` | 1T | 246.1 / 122.0 | +5.9% / -0.1% | -10.3% / +0.1% | -11.0% / +0.3% |
| `real_x1818_l26_def` | 4T | 293.1 / 138.8 | -6.8% / +0.8% | -0.7% / +0.9% | **-14.6%** / +1.1% |
| `syn_sc_entities` | 1T | 570.3 / 258.4 | -10.8% / -0.5% | **-68.6%** / **-40.1%** | **-61.1%** / **-39.7%** |
| `syn_sc_entities` | 4T | 654.5 / 250.5 | -32.1% / -0.1% | **-79.4%** / **-38.2%** | **-78.9%** / **-38.0%** |
| `syn_wide_norewrite_2000` | 1T | 90.5 / 48.7 | +0.8% / +0.2% | **-51.6%** / **-33.0%** | **-51.2%** / **-32.8%** |
| `syn_wide_norewrite_2000` | 4T | 75.2 / 64.3 | -1.2% / +1.1% | **-63.0%** / **-21.2%** | **-56.5%** / **-20.9%** |
| `syn_wide_collision_500` | 1T | 16.9 / 18.9 | -1.2% / -0.9% | **-57.5%** / **-12.9%** | **-59.9%** / **-11.5%** |
| `syn_wide_collision_500` | 4T | 18.3 / 36.8 | -4.2% / +0.1% | **-58.9%** / **-6.6%** | **-60.4%** / **-5.7%** |
| `syn_sc_narrow` *(Regime 3)* | 1T | 69.8 / 28.8 | -6.2% / +0.8% | -7.3% / -0.4% | -1.9% / +0.1% |
| `syn_sc_narrow` *(Regime 3)* | 4T | 20.7 / 37.0 | +31.3%† / +5.0% | +36.7%† / +4.5% | +36.5%† / +5.1%† |

\* `real_pp_claims_30` 1T `c3` raw samples were bimodal `[1652.0, 1579.6, 808.9, 1121.6, 815.2]` (vs `base` `[2040.8, 889.6, 954.9, 1128.4, 993.6]`), consistent with VM scheduling jitter; 4T `c3` is **`-23.9%`**.
† `syn_sc_narrow` 4T is a 20 ms Regime 3 workload whose RSS oscillates between 36.9 MB and 38.9 MB (one 2 MB allocator segment) across *all four* arms including `base` (`[37.0, 38.9, 38.9, 36.9, 36.9]`). Deterministic `Ir` is `+0.08%..+0.18%`.

---

## 4. Fallback Cost & Break-Even Admission Rate (`a*_min`)

| Fallback Case | `base` `Ir` | `c1` `Ir` | `c2` `Ir` | `c2 vs base` | `c2 vs c1` | Admitted? | Hash Match | `c2` Admit Allocs |
|---|---:|---:|---:|---:|---:|:---:|:---:|---:|
| `early_root` | 128,288,019 | 126,974,006 | 117,547,244 | **-8.372%** | **-7.424%** | `false` | **yes** | **0** |
| `last_prop` | 128,348,354 | 126,947,280 | 117,514,463 | **-8.441%** | **-7.430%** | `false` | **yes** | **0** |
| `depth_36` | 497,007 | 484,039 | 433,078 | **-12.863%** | **-10.528%** | `false` | **yes** | **0** |
| `admitted_wide` | 128,379,658 | 126,964,325 | 39,952,356 | **-68.880%** | **-68.533%** | `true` | **yes** | 88,185 |

- **Why there is zero late-bailout penalty:** `F_SUBTREE_EXOTIC` and `F_EXCEEDS_AVROTIZE_DEPTH` are propagated bottom-up at `Dag` intern time, so even `last_prop` is rejected in **O(1)** at the root with **0 allocations** before emitting any `AvroIr`.
- **Why `c2` beats `c1` even when rejected (`-7.4%..-10.5%`):** in `run_fallback_schema_probe` (`genson-core/src/finalise_probe.rs:756-775`), the `compile-direct-avro` fallback path skips the redundant `jv.clone(); drop(jv);` (`F5a` + `drop_json_val`) and fuses `F4` into `to_value_reordered`. Therefore `p_early = p_last = 0` and **`a*_min = 0.0`** under both `vs base` (`s_hit = 88.4M Ir`) and `vs c1` (`s_hit = 87.0M Ir`). Even against a hypothetical pure-overhead check without `F5a` deletion, 2 bitwise reads per root admission are `< 0.001%` of `F3..F6`.

---

## 5. Rejected Regressions & Negative Findings

1. **Rejected pre-gate `C1` `F1` regression (caught & fixed before full campaign):** initial `c1` spot-check regressed `F1` on `real_pp_claims_30` from `410.5M` to `538.4M` (`+31.2%`, leaving total `F1+F2` at `-29.0%`, failing the `>= 35%` gate). Root cause: `ObjectStrategy::to_dag_with_keywords` still called `required_to_dag` → `sort_string_items`, and `dag_typed.rs` sliced `&sym_buf[s..e]` as `&str` (UTF-8 char-boundary checks costing `~70M Ir` across `sort_string_items` + `sym`). Fix: route `to_dag_with_keywords` through `required_to_dag_fast` and compare UTF-8 bytes directly via `as_bytes()`. Result: `F1` dropped `538.4M → 316.7M` (`-22.8%` vs baseline), total `F1+F2+dd` improved to `-43.51%`.
2. **Rejected claim — `C3` claims `cold_pipe` regression vs `C2`:** on the 3 claims `cold_pipe` corpora, `c3` (`stage_cold_pipe_direct_arrow`) trails `c2` by **`+1.4%..+2.3%`** (`real_claims_pq`: `-16.54%` vs `-17.96%`; `real_x1818_l12_wiki`: `-17.88%` vs `-19.42%`; `syn_sc_claims`: `-14.17%` vs `-16.45%`) because `cand_cold_pipe` (`genson-core/examples/finalise_bench.rs:1199-1204` / `genson-core/src/finalise_probe.rs:678,702,745`) calls `build_merged_builder`, allocates `opt_rows: Vec<Option<&str>>`, and runs `art.ir.emit_json_string()` + `hash_bytes` *inside* the `measured(...)` window, whereas `cold_pipe` (`c1`/`c2`, lines `1080,1096-1106`) keeps `opt_rows` allocation and schema hashing *outside* `measured(...)` and invokes `infer_json_schema_from_strings` directly. Until `cand_cold_pipe` matches `cold_pipe`'s measurement boundary and bypasses `build_merged_builder`, **we reject any claim that C3 improves claims `cold_pipe` over C2**. On uncollapsed wide schemas, C3 beats C2 decisively even with that harness handicap (`syn_wide_norewrite_2000`: `-37.71%` vs `-28.01%`; `real_prune_sensors`: `-46.96%` vs `-31.97%`; `real_x1818_l12_def`: `-18.87%` vs `-14.83%`; `syn_deep_12_norewrite`: `-23.17%` vs `-16.56%`).
3. **STOPped alternatives (not built, preserved from [`ALTERNATIVES.md`](ALTERNATIVES.md)):** `A2.4` canonical-id pair memo (unsound: key-order-dependent), `A2.5` rayon-parallel unify (unsound: `ce_unify_record_pair_not_assoc_order`), `A2.6` whole-tree DAG bypass (0% hit on entities/def, destroys hash-consing), `A1.3` standalone clone/prep fusion (`<= 15%`, subsumed by C2), `A1.4` serializer-only (`<= 2.7%`, subsumed by C2).
4. **Segregated semantic corrections (`compile-semantic-corrections`):** fixes `core.rs:289` (`ce_prepareForAvro_misses_nullable_empty_array`) and `make_nullable` multi-type drop (`ce_makeNullable_shipped_drops_null_on_multitype`). Mutually exclusive via `compile_error!`; **never** counted as semantics-preserving speedups.

---

## 6. Regime 3 Negative Disclosure (Where a Faster Compiler Cannot Matter)

| Corpus | Baseline `finalise_ir` | E2E Total `Ir` | Finalise % E2E | Finalise % `cold_pipe` | Measured `c2` E2E `Δ%` |
|---|---:|---:|---:|---:|---:|
| `syn_sc_narrow` | 0.20M | 447.9M | **0.046%** | **0.018%** | +0.08% |
| `real_labels_pq_forced` | 0.12M | 2,480.8M | **0.005%** | n/a | -0.15% |
| `real_labels_pq_map` | 0.41M | 288.6M | **0.144%** | **0.067%** | -0.95%* |
| `syn_sc_usual` | 1.16M | 327.6M | **0.355%** | n/a | -1.96%* |
| `syn_sc_events` | 1.26M | 263.0M | **0.481%** | **0.195%** | -2.48%* |

\* Note: the `-0.95%..-2.48%` E2E delta exceeds the `0.14%..0.48%` finalization share because `unattributed_ir` (`1.3M` on `real_labels_pq_map`, `4.4M` on `syn_sc_events`) and allocator/code-layout shifts in `front_ir` contribute `~0.8%–2.0%`. Direct finalization compilation itself saves at most `<= 0.48%` of E2E / `<= 0.20%` of `cold_pipe` on these 5 corpora — row lexing and Arrow decoding dominate.
