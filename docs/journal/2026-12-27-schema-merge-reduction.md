# 2026-12-27 — Schema Merge & Allocation Reduction (`in-place-summary`)

Continuing from `v2.1.0-cfar` (`c23c66a`) on `research/perf-swarm-5-cost-model`, this journal records the discovery, formal Lean 4 refinement, constructor-first lower-bound measurement, competing-mechanism falsification, independent adversarial review, and blind 11-workload held-out evaluation of an opt-in, zero-`unsafe` schema merge reduction (`--features in-place-summary`).

## 1. Checkpoint Lineage & Immutability

| Checkpoint | Commit | Contents |
|---|---|---|
| Base (`v2.1.0-cfar` readback) | `c23c66a` | Preserved CFAR interface, blind validation audit, Stage 3 `CostInterface.lean`, and dated journal. |
| **M-C1** | `fccab89` | M1/M5 reconciliation, Lean 4 `InPlaceMerge.lean` (55/55 theorems), `L0..L4` constructor-first lower-bound ladder. |
| **M-C2** | `9feb432` | End-to-end arms (`S1`, `S1P`, `S2`, `S3`, `S4a`), training ablation (42/42 runs, 0 mismatches), parity & 600-corpus fuzz suite, `candidate_freeze.json` frozen before held-out evaluation. |
| **M-C3** | `9bcffda` | Independent Peer 3 adversarial audit, 611-case fuzzing, blind 11-workload held-out evaluation + M1 control + 3 `S4a` negative controls (`APPROVE_WITH_NOTES`). |
| **M-C4** | *(this commit)* | This reproducible dated journal readback. |

All 5 SHA-256 hashes in [freeze_receipt.json](file:///home/antigravity/lmmx/polars-genson/research/interface/freeze_receipt.json) (`v2.1.0-cfar`) remain unchanged on disk (`manifest_sha256`, `frozen_physics_sha256`, `core_audit_sha256`, `probe_vm_sha256`, `probe_smt_alloc_sha256`). Zero edits were made to `research/interface/`, `research/distillate/results/`, `research/lean_interface/`, `docs/journal/2026-12-26-cost-model*`, `Cargo.lock`, `polars-genson-py/`, `genson-cli/`, or `.github/`.

---

## 2. Reconciliation with M1 (`6ae1322`) and M5 (`4d144b8`)

Full scope boundaries are recorded in [RECONCILIATION.md](file:///home/antigravity/lmmx/polars-genson/research/merge_reduction/RECONCILIATION.md).

- **M5 (`origin/research/m5-streaming-typed-decode@4d144b8`)** owns typed normalization `decode` (`genson-core/src/normalise/stream.rs`, `-46.78%` to `-48.11%` decode `Ir`). It does not touch schema inference.
- **M1 (`origin/research/m1-crossover-experiment@6ae1322`)** owns `force_field_types = "map"` (`m1-early-map`, `m1-forced-dag-bypass`). M1 verified `0.00%` allocation reduction on non-forced production workloads (`c0_claims_prod`, `s30_claims_prod`, `pp_claims_30`, `c0_labels_prod`, `c0_aliases_prod`).
- **This campaign** owns **non-forced schema inference** (`rows`, `merge`, `write_schema`/`to_dag`). `in-place-summary` explicitly declines whenever `force_field_types` contains `"map"`. On the M1 non-interference control (`cal_c0_sitelinks_infer`), Peer 3 confirmed exact decline (`processed_count` `5 -> 5`, allocs `30,072,292 -> 30,072,292`, `+0.0%`, alloc bytes `4,129.98 -> 4,129.98 MB`, `+0.0%`, 1T `0.98x`, 4T `1.01x`).

---

## 3. Formal Lean 4 Refinement & Lower Bounds (`InPlaceMerge.lean`)

[InPlaceMerge.lean](file:///home/antigravity/lmmx/polars-genson/research/merge_reduction/lean/InPlaceMerge.lean) (SHA-256 `4cd90280778e8157bc4f1247b875681fc742ebbb4595842cd41f2987b1a9f12c`) was compiled against `origin/research/genson-lean-foundation@69993b0` on `leanprover/lean4:v4.37.1`.

- **Build log** ([lean_build.log](file:///home/antigravity/lmmx/polars-genson/research/merge_reduction/results/lean_build.log)): `Build completed successfully (16 jobs).` (0 errors, 0 warnings).
- **Axiom audit** ([lean_axioms_check.txt](file:///home/antigravity/lmmx/polars-genson/research/merge_reduction/results/lean_axioms_check.txt)): **55/55 theorems** depend strictly on `∅` or a subset of `{propext, Classical.choice, Quot.sound}`. Zero `sorry`, `admit`, `native_decide`, `sorryAx`, `Lean.ofReduceBool`, or `Lean.trustCompiler`.
- **Key proved laws:**
  - Block-local fold & non-empty tree merge preserve left-regular band fold order (`blockFoldMerge_eq_fold`, `blockTreeMerge_nonempty_eq_fold`).
  - `u64` bitmask and epoch-stamped monotone `required` intersection (`bitsetReqIntersect_eq_reqInter`, `bitsetReqIntersect_fits_u64`, `epochStep_req_eq_reqInter`, `total_req_evictions_eq`, `total_req_evictions_le`).
  - Injective `KeyId` remap commutes with `Summary` combination and decoding (`remap_preserves_summary`, `remapSummary_combine_of_injective`, `decodeSummary_combine_of_injective`).
  - Constructor lower bound (`constructor_must_distinguish_key_sets`).
  - Negative-control refutations (`per_row_tree_merge_more_work_than_block_fold`, `per_row_tree_merge_more_work_than_dedup`).

---

## 4. Constructor-First Lower-Bound Ladder (`L0..L4`)

Before implementing consumers, we measured isolated constructors (`L0`: `tape::read -> NoopSink`, `L1`: lex + `FlatKeys` intern, `L2`: in-place `SummaryArena`, `L3`: `FlatRowStates`, `L4`: shipped `RowStates`) on the calling thread (`threads <= 1` executes directly without Rayon dispatch, so `cg_Ir` captures full constructor work). Data: [constructor_ladder.tsv](file:///home/antigravity/lmmx/polars-genson/research/merge_reduction/results/constructor_ladder.tsv), analysis: [CONSTRUCTOR-LOWER-BOUNDS.md](file:///home/antigravity/lmmx/polars-genson/research/merge_reduction/CONSTRUCTOR-LOWER-BOUNDS.md).

Constructor-first measurement immediately caught a per-row `stack: Vec::with_capacity(16)` allocation in `L2` (`100,070 -> 52` allocs on `cal_syn_narrow_infer` once hoisted onto `SummaryArena`). After hoisting:

| Workload | Arm | `cg_Ir` (head) | `allocs_1t` | `alloc_MB_1t` | `vs L4 alloc` | `wall_1t_ms` | `wall_4t_ms` | `vs L4 1T` |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| `cal_c0_claims_infer` | `L0_lex_noop` | 59,751,199 | 0 | 0.00 | -100.0% | 634.18 | 189.13 | -67.5% |
| `cal_c0_claims_infer` | `L1_lex_key_intern` | 95,139,383 | 180 | 3.03 | -99.99% | 1114.13 | 378.52 | -42.9% |
| `cal_c0_claims_infer` | **`L2_ctor_in_place_summary`** | 132,133,212 | **197,068** | **59.16** | **-91.55%** | **1718.88** | **527.22** | **-12.0%** |
| `cal_c0_claims_infer` | `L3_ctor_flat_rowstates` | 131,435,056 | 876,385 | 102.03 | -62.42% | 1760.97 | 569.43 | -9.8% |
| `cal_c0_claims_infer` | `L4_ctor_shipped_rowstates` | 133,939,809 | 2,331,772 | 193.95 | 0.0% | 1952.33 | 657.15 | 0.0% |
| `cal_c0_labels_infer` | `L2_ctor_in_place_summary` | 3,061,548 | **204** | **0.32** | **-99.95%** | **55.88** | **24.32** | **-63.5%** |
| `cal_c0_labels_infer` | `L4_ctor_shipped_rowstates` | 5,956,353 | 396,460 | 95.89 | 0.0% | 153.21 | 55.84 | 0.0% |
| `cal_c0_aliases_infer` | `L2_ctor_in_place_summary` | 1,226,480 | **186** | **0.26** | **-99.93%** | **16.63** | **8.72** | **-59.2%** |
| `cal_c0_aliases_infer` | `L4_ctor_shipped_rowstates` | 2,074,909 | 272,495 | 21.37 | 0.0% | 40.76 | 14.92 | 0.0% |
| `cal_syn_wide_infer` | `L2_ctor_in_place_summary` | 14,266,368 | **168** | **0.08** | **-99.66%** | **21.95** | **9.44** | **-37.1%** |
| `cal_syn_wide_infer` | `L4_ctor_shipped_rowstates` | 20,060,665 | 49,470 | 33.32 | 0.0% | 34.87 | 13.63 | 0.0% |
| `cal_syn_narrow_infer` | `L2_ctor_in_place_summary` | 8,939,460 | **52** | **0.02** | **-95.75%** | **58.08** | **20.21** | **-4.4%** |
| `cal_syn_narrow_infer` | `L4_ctor_shipped_rowstates` | 8,667,850 | 1,224 | 0.07 | 0.0% | 60.76 | 22.37 | 0.0% |

`L2` beat `L3` and `L4` on **5/5** workloads in allocation count, bytes, and 1T wall time, and beat `L4` on **5/5** in 4T wall time (`4/5` vs `L3`).

---

## 5. Competing Mechanism Training Ablation (7 Corpora × 6 Arms)

Six end-to-end arms were run via [run_training_ablation.py](file:///home/antigravity/lmmx/polars-genson/research/merge_reduction/run_training_ablation.py) ([training_ablation.tsv](file:///home/antigravity/lmmx/polars-genson/research/merge_reduction/results/training_ablation.tsv), [training_ablation.json](file:///home/antigravity/lmmx/polars-genson/research/merge_reduction/results/training_ablation.json)): **42/42 runs, 0 JSON/Avro parity mismatches**.

### Selection & Falsification Verdicts

| Arm | `cal_c0_claims_infer` Allocs (MB) | `merge` Allocs | 1T ms | 4T ms | Verdict |
|---|---:|---:|---:|---:|---|
| `baseline` | 4,578,297 (433.24) | 1,019,827 | 2697.49 | 836.40 | Shipped reference |
| **`S1_in_place_summary`** | **936,927 (179.08)** | **33,697** | **1880.88** | **619.37** | **SELECTED** (`parallel_merge = false`; wins 7/7 on allocs, MB, peak live, 4T wall) |
| `S1P_in_place_par_merge` | 1,018,227 (211.74) | 114,997 | 1960.64 | 636.99 | **REJECTED** — 3.41× more `merge` allocs, +32.7 MB churn, slower 1T & 4T on 10k claims |
| `S2_flat_rowstates_merge` | 6,444,992 (324.04) | 4,859,679 | 2652.47 | 1252.00 | **FALSIFIED** — +40.8% allocs, +49.7% slower 4T |
| `S3_surgical_alloc_fix` | 20,235,874 (526.81) | 16,703,972 | 2932.81 | 1470.31 | **FALSIFIED** — 4.42× allocs, +75.8% slower 4T |
| `S4a_per_row_tree_merge` | 5,494,909 (1680.32) | 934,963 | 3112.33 | 853.16 | **FALSIFIED** — negative control; 1295 MB HWM on claims, 231× allocs / 778 MB HWM on narrow |

### `S1_in_place_summary` vs `baseline` Across All 7 Training Corpora

| Workload | `allocs_4t` `A → B` (Δ) | `MB_4t` `A → B` | `peak_MB` `A → B` | `1T ms` `A → B` | `4T ms` `A → B` | `cg_Ir`* Δ |
|---|---:|---:|---:|---:|---:|---:|
| `cal_c0_claims_infer` | 4,578,297 → 936,927 (-79.5%) | 433.24 → 179.08 | 512.93 → 421.43 | 2697.49 → 1880.88 (**1.43×**) | 836.40 → 619.37 (**1.35×**) | +0.8% |
| `cal_c0_labels_infer` | 434,538 → 2,104 (-99.5%) | 125.12 → 1.17 | 49.32 → 13.57 | 199.42 → 62.69 (**3.18×**) | 93.35 → 20.45 (**4.56×**) | -67.3% |
| `cal_c0_aliases_infer` | 312,139 → 1,895 (-99.4%) | 29.93 → 1.00 | 14.03 → 4.95 | 46.53 → 16.79 (**2.77×**) | 26.47 → 7.35 (**3.60×**) | -44.1% |
| `cal_syn_wide_infer` | 63,414 → 4,693 (-92.6%) | 46.04 → 0.63 | 15.14 → 4.34 | 53.80 → 22.60 (**2.38×**) | 33.99 → 9.26 (**3.67×**) | -81.5% |
| `cal_syn_narrow_infer` | 5,726 → 726 (-87.3%) | 6.37 → 0.14 | 17.69 → 13.17 | 64.13 → 64.40 (1.00×) | 27.84 → 23.86 (**1.17×**) | -69.6% |
| `cal_syn_hetero_unions` | 30,949 → 1,549 (-95.0%) | 2.51 → 0.19 | 1.45 → 0.70 | 4.52 → 3.02 (**1.50×**) | 2.68 → 1.50 (**1.79×**) | -55.0% |
| `cal_syn_deep_escaped` | 45,428 → 2,984 (-93.4%) | 2.40 → 0.27 | 1.67 → 0.91 | 5.69 → 5.08 (**1.12×**) | 3.57 → 2.58 (**1.38×**) | -37.9% |

*\*See Section 6 Callgrind harness caveat: `infer_window` Callgrind counts capture main-thread phases only, excluding Rayon worker-thread `phase::rows` and `baseline`'s `absorb_deferred`. Wall clock, `user_ms`, `alloc-stats`, and `VmHWM` capture all threads and all phases.*

Note on remaining bottlenecks: on `cal_c0_claims_infer`, `rows` fell `3,031,992 -> 403,518` (`-86.7%`), `merge` fell `1,019,827 -> 33,697` (`-96.7%`), and `write_schema` fell `72,266 -> 45,522` (`-37.0%`), leaving **`OnDag::rewrite_objects` (`448,910 / 936,927 = 47.9%`)** as the single largest remaining allocation source. On `val_pp_claims_infer`, `rewrite` is **`878,302 / 1,055,113 = 83.2%`**.

---

## 6. Independent Peer 3 Review & Blind 11-Workload Held-Out Evaluation

Before opening any held-out corpus, `S1_in_place_summary` (`parallel_merge = false`) was frozen in [candidate_freeze.json](file:///home/antigravity/lmmx/polars-genson/research/merge_reduction/candidate_freeze.json) (commit `9feb432`). Independent Peer 3 verified **9/9** `candidate_freeze.json` hashes and **5/5** `v2.1.0-cfar` hashes, audited the code, executed **611/611** standalone adversarial differential fuzz cases (0 failures, 0 panics in new code), and ran [run_heldout_eval.py](file:///home/antigravity/lmmx/polars-genson/research/merge_reduction/run_heldout_eval.py) ([heldout_evaluation.tsv](file:///home/antigravity/lmmx/polars-genson/research/merge_reduction/results/heldout_evaluation.tsv), [adversarial_review.md](file:///home/antigravity/lmmx/polars-genson/research/merge_reduction/adversarial_review.md)).

- **Verdict:** **`APPROVE_WITH_NOTES`**
- **Parity:** **12/12** held-out + M1 control + **3/3** `S4a` negative controls = **15/15 PASS** (0 mismatches across JSON Schema & Avro Schema at 1T & 4T).
- **Timing protocol:** ABBA-interleaved fresh single-run processes (`--runs 1` per process; 3 pairs on `val_s30_claims_infer`, `val_pp_claims_infer`, `cal_c0_sitelinks_infer`; 5 pairs on the other 9 workloads). `VmHWM` is taken from uncontaminated single-run 4T processes.

### Blind Held-Out Table (`S1_in_place_summary` vs `baseline`)

| Workload | Kind | Rows | `pc` (`A→B`) | `cg_Ir`* Δ | Allocs `A → B` (Δ) | Alloc MB `A → B` (Δ) | Peak MB `A → B` (Δ) | 1T med ms `A → B` (×) | 4T med ms `A → B` (×) | `VmHWM` 4T MB `A → B` (Δ) |
|---|---|---:|:---:|---:|---:|---:|---:|---:|---:|---:|
| `val_s30_claims_infer` | heldout | 7,301 | 4133→7301 | -1.5% | 365,996 → 18,701 (-94.9%) | 36.51 → 4.32 (-88.2%) | 223.28 → 214.64 (-3.9%) | 861.43 → 799.36 (1.08×) | 242.24 → 231.26 (1.05×) | 598.55 → 597.52 (-0.2%) |
| `val_pp_claims_infer` | heldout | 30 | 30→30 | -3.4% | 3,159,329 → 1,055,113 (-66.6%) | 566.20 → 280.59 (-50.4%) | 340.59 → 154.05 (-54.8%) | 1128.25 → 659.45 (1.71×) | 560.81 → 423.34 (1.32×) | 426.38 → 325.82 (-23.6%) |
| `val_r50_desc_infer` | heldout | 7,000 | 396→7000 | -34.7% | 53,511 → 1,295 (-97.6%) | 5.20 → 0.54 (-89.6%) | 3.96 → 2.54 (-36.0%) | 10.47 → 5.80 (1.80×) | 4.85 → 2.31 (2.10×) | 34.85 → 26.85 (-23.0%) |
| `val_b1_nested_infer` | heldout | 8,000 | 4→8000 | -26.9% | 5,279 → 851 (-83.9%) | 0.70 → 0.16 (-77.2%) | 5.93 → 5.63 (-5.1%) | 30.36 → 31.79 (**0.96×**) | 13.51 → 9.68 (1.40×) | 22.27 → 20.73 (-6.9%) |
| `ho_s30_labels_infer` | heldout | 7,301 | 20→7301 | -21.2% | 18,545 → 448 (-97.6%) | 0.70 → 0.13 (-81.8%) | 2.14 → 1.87 (-12.6%) | 3.60 → 2.45 (1.47×) | 1.81 → 1.32 (1.37×) | 22.90 → 22.95 (+0.2%) |
| `ho_s30_desc_infer` | heldout | 7,301 | 137→7301 | -39.0% | 33,463 → 916 (-97.3%) | 5.48 → 0.28 (-94.9%) | 18.07 → 16.72 (-7.5%) | 41.65 → 36.23 (1.15×) | 13.79 → 10.71 (1.29×) | 64.86 → 56.81 (-12.4%) |
| `ho_r50_labels_infer` | heldout | 7,000 | 403→7000 | -30.9% | 48,243 → 1,121 (-97.7%) | 2.60 → 0.29 (-89.0%) | 1.90 → 1.10 (-42.1%) | 6.49 → 2.80 (2.31×) | 3.69 → 1.49 (2.47×) | 28.82 → 20.71 (-28.1%) |
| `ho_adversarial_map_churn` | heldout | 1,500 | 1500→1500 | **+147.3%** | 161,352 → 45,008 (-72.1%) | 21.65 → 17.90 (-17.3%) | 9.67 → 10.64 (**+10.0%**) | 29.82 → 22.36 (1.33×) | 16.92 → 13.62 (1.24×) | 49.22 → 46.68 (-5.2%) |
| `ho_github_events` | heldout | 20,000 | 147→20000 | -31.0% | 60,876 → 3,377 (-94.5%) | 6.22 → 0.32 (-94.9%) | 11.02 → 8.72 (-20.8%) | 42.78 → 39.42 (1.09×) | 14.50 → 11.49 (1.26×) | 33.21 → 24.75 (-25.5%) |
| `ho_b1_mixed_records` | heldout | 3,000 | 2977→3000 | -59.4% | 127,174 → 1,989 (-98.4%) | 9.69 → 0.38 (-96.1%) | 4.54 → 1.78 (-60.7%) | 21.08 → 9.24 (2.28×) | 9.71 → 2.88 (3.37×) | 31.21 → 16.74 (-46.4%) |
| `ho_b1_heavy_skew` | heldout | 4,000 | 96→4000 | -0.3% | 42,391 → 31,517 (-25.7%) | 4.95 → 2.96 (-40.2%) | 2.57 → 2.60 (**+1.2%**) | 11.65 → 12.10 (**0.96×**) | 8.56 → 7.40 (1.16×) | 27.14 → 28.70 (**+5.8%**) |
| **`cal_c0_sitelinks_infer`** | **M1 ctrl** | 10,000 | **5→5** | -0.0% | 30,072,292 → 30,072,292 (**+0.0%**) | 4129.98 → 4129.98 (**+0.0%**) | 58.01 → 57.13 (-1.5%) | 2536.99 → 2579.26 (0.98×) | 755.86 → 751.61 (1.01×) | 107.02 → 105.23 (-1.7%) |

### Out-of-Sample Negative Controls (`S4a_per_row_tree_merge`)

| Workload | Allocs (vs `S1`) | Alloc MB (vs `S1`) | 1T ms (vs `S1`) | 4T ms (vs `S1`) | `VmHWM` 4T MB |
|---|---:|---:|---:|---:|---:|
| `val_s30_claims_infer` | 1,710,956 (**91.5×**) | 545.78 (**126.3×**) | 1706.69 (2.14× slower) | 303.88 (1.31× slower) | 668.58 |
| `ho_github_events` | 393,705 (**116.6×**) | 144.28 (**450.9×**) | 1040.54 (26.40× slower) | 48.97 (4.26× slower) | 159.88 |
| `ho_adversarial_map_churn` | 170,482 (**3.79×**) | 61.75 (**3.45×**) | 38.32 (1.71× slower) | 17.64 (1.30× slower) | 57.75 |

### Honest Limitations, Crossovers & Methodology Caveats

1. **Callgrind `--toggle-collect` thread scope:** Under `RAYON_NUM_THREADS=1`, Valgrind Callgrind's `--collect-atstart=no --toggle-collect=*infer_window*` only toggles on the main thread, so `phase::rows` (only `1,971–3,409 Ir` = `0.02%–0.09%`) and `baseline`'s `absorb_deferred` run uncounted on Rayon's worker thread. Wall clock, `user_ms`, `alloc-stats`, and fresh-process `VmHWM` are unaffected.
2. **`ho_adversarial_map_churn`:** `write_schema` takes `6.28M Ir` vs `baseline`'s `2.01M Ir` (`3.13×`: `3,144` dynamic `d_*` entries, `6,288` `Dag::object_from` calls, `263k Ir` in `FlatKeys::key_str`'s redundant `from_utf8`), and `peak_live_bytes` rose `+10.0%` (`9.67 -> 10.64 MB`). End-to-end wall clock still beat baseline (`1.33×` 1T, `1.24×` 4T, allocs `-72.1%`, `VmHWM -5.2%`).
3. **1T crossovers on tiny/lexer-bound schemas:** `val_b1_nested_infer` (`0.96×` 1T, `1.40×` 4T, `-83.9%` allocs) and `ho_b1_heavy_skew` (`0.96×` 1T, `1.16×` 4T, `-25.7%` allocs, `+5.8%` `VmHWM` where the 27.2 KB JSON / 41.1 KB Avro schema emission dominates).
4. **`processed_count` difference:** `in-place-summary` reports `non_empty_rows` (matching sequential `genson-core`) instead of `process_json_strings_interned`'s distinct-schema-hash count. Declining workloads (`force_field_types = "map"`) match `baseline`'s `processed_count` identically.
5. **Non-blocking hardening notes (deferred, not edited post-freeze):** eliminate redundant UTF-8 re-validation in `FlatKeys::key_str`, consider `has_mixed` caching in `node_is_mixed`, clear `wide_hits` on mid-row `add_row` error for direct reuse safety, and document `u32` ID/offset bounds.

---

## 7. Candidate Summary & Reproducible Commands

- **Opt-in candidate:** `--features in-place-summary` ([summary.rs](file:///home/antigravity/lmmx/polars-genson/genson-core/src/genson_rs/summary.rs), [schema.rs](file:///home/antigravity/lmmx/polars-genson/genson-core/src/schema.rs), [Cargo.toml](file:///home/antigravity/lmmx/polars-genson/genson-core/Cargo.toml)) — zero `unsafe`, zero new external dependencies, default build untouched.
- **Research harness:** `--features merge-research` ([merge_research.rs](file:///home/antigravity/lmmx/polars-genson/genson-core/src/genson_rs/merge_research.rs), [merge_bench.rs](file:///home/antigravity/lmmx/polars-genson/genson-core/examples/merge_bench.rs), [in_place_summary_parity.rs](file:///home/antigravity/lmmx/polars-genson/genson-core/tests/in_place_summary_parity.rs)).

```bash
# Test suites (default, candidate, and 600-corpus differential parity)
cargo test --manifest-path genson-core/Cargo.toml --lib --tests --target-dir /tmp/merge-target-rel
cargo test --manifest-path genson-core/Cargo.toml --lib --tests --features in-place-summary,avro --target-dir /tmp/merge-target-rel
cargo test --manifest-path genson-core/Cargo.toml --features merge-research,avro --test in_place_summary_parity --target-dir /tmp/merge-target-rel

# Build benchmark binaries (release, alloc-stats, unstripped Callgrind)
cargo build --release --manifest-path genson-core/Cargo.toml --example merge_bench --features merge-research,avro,parquet --target-dir /tmp/merge-target-rel
cargo build --release --manifest-path genson-core/Cargo.toml --example merge_bench --features merge-research,avro,parquet,alloc-stats --target-dir /tmp/merge-target-rel
cargo build --release --manifest-path genson-core/Cargo.toml --example merge_bench --features merge-research,avro,parquet --target-dir /tmp/merge-target-cg --config 'profile.release.strip="none"' --config 'profile.release.debug=true'

# Reproduce experiments
python3 research/merge_reduction/run_constructor_ladder.py
python3 research/merge_reduction/run_training_ablation.py
python3 research/merge_reduction/run_heldout_eval.py
```

**Recommended next campaign:** Target **`OnDag::rewrite_objects`**, which now accounts for `47.9%` (`cal_c0_claims_infer`) to `83.2%` (`val_pp_claims_infer`) of all remaining allocations under `in-place-summary`, and fix Callgrind's multi-thread capture (or bypass Rayon on `threads == 1`) before comparing constructor-heavy instruction counts.
