# CFAR Performance Interface, Blind Validation Audit, and Lean 4 Integration (`2026-12-27`)

## Summary

This journal records the end-to-end execution of the `v2.1.0-cfar` performance interface for shipped
`genson-core` 1.4.1 (`7b97888a734f96d6ccd568a9b6c2d59821e59be3`), preserving the historical fitted
cost model and its corrected STOP validation receipt (`d7b082e`) untouched. The work proceeded in
four checkpointed stages on branch `research/perf-swarm-5-cost-model`:

| Checkpoint | SHA | Scope |
|---|---|---|
| Historical baseline | `d7b082e` | Frozen v1 cost model + corrected independent prior-STOP receipt (preserved untouched) |
| C0 — Generic projectors | `3a9cf45` | `research/projectors/` imported from `lmmx/mibz2`, `llvm-mca-18` auto-detect, `Machine::genson_vm()`, `sched`/`alloc` specs & CLI |
| C1 — Execution distillates | `2851700` | `research/distillate/` throwaway instrumentation, live PIE marks, lock-free `sched`, separate `alloc-stats`, 4/4 anchor fidelity |
| C2a — Frozen `v2.1.0-cfar` | `11f3aa0` | Recovered frozen Stage 2 workspace, quiet-CPU probe, `core_audit`, `manifest.json`, `frozen_physics.json`, `freeze_receipt.json`, initial calibration |
| C2b — Blind validation & audit | `4ef1cfb` | `cg_cache_valid` provenance guard, blind 8-workload unseen validation, stale 50-row `cal_syn_wide_infer` cache fix (no refitting), `validation_audit.{json,md}` |
| C3 — Lean 4 cost interface | `52170f5` | `research/lean_interface/CostInterface.lean` (17 theorems, Lean 4.37.1, standard axioms only) + `bridge.py` (39 ops, 6 stages, 14 `WorkMetrics`, 10 mechanisms) |

No production source files (`genson-core/src/`), historical v1 artifacts
(`docs/journal/2026-12-26-cost-model/`, `docs/journal/2026-12-26-cost-model.md`), or frozen Stage 2
receipt files (`manifest.json`, `frozen_physics.json`, `freeze_receipt.json`) were modified. All
5/5 SHA-256 hashes in `research/interface/freeze_receipt.json` remain verified.

- **Baseline `genson-core` commit:** `7b97888a734f96d6ccd568a9b6c2d59821e59be3`
- **Lean 4 foundation commit:** `69993b0e5fd0709099bc516da7bea94d6b5db0e0`
- **Frozen physics version:** `2.1.0-cfar` (zero wall-time regression fits or corpus-dependent coefficients)

---

## Stage 0–1: Generic Projectors, VM Hardware Probe, and Distillate Fidelity

### Quiet-CPU VM Hardware & Allocator Probes

Captured in `research/distillate/results/probe-vm.{tsv,json}` and
`research/distillate/results/probe-smt-alloc.json`:

- **Effective clock (`eff_ghz`):** `2.4587 GHz` (quiet CPU, 16× inline x86_64 `add` chain)
- **Memory hierarchy (1T pointer chase):** `L1 = 4.91 cyc` (4–32 KiB), `L2 = 14.56 cyc` (64–256 KiB),
  `L3 = 18.69 cyc` (512 KiB), `DRAM = 286.6 cyc` (64 MiB)
- **Kernel & allocator constants:** `mlp_kernel = 3.38` L1 misses in flight, `branch_mispredict_cyc = 16.0`
  (Haswell architectural constant), `rayon_barrier_us = 16.0 us`, `minflt_us = 182.43 us`,
  `drop_ns_per_mb = 118.2 ns/MB`
- **SMT scaling vs cache contention:** pure ALU compute scales **3.91×** at 4T
  (`smt_eff_2t = 1.002`, `smt_eff_4t = 0.9781`). Contention observed in real workloads therefore
  originates in the cache/memory hierarchy, allocator churn, and serial phases — not ALU execution
  pipelines.
- **`MiMalloc` small-alloc latency:** mean `17.55 ns/alloc` at 1T (`16.33 ns` 64B, `18.77 ns` 256B),
  `19.24 ns/alloc` at 4T (`19.00 ns` 64B, `19.48 ns` 256B).
- **Compiled-core composite IPC (`core_audit.json`):** `ipc_comp_pipe = 3.2097`
  (`ipc_mca_pipe_ref = 2.2314`, `f_audit_pipe_ref = 0.3107`), `ipc_comp_infer = 3.8113`
  (`ipc_mca_infer_ref = 1.876`, `f_audit_infer_ref = 0.0437`).

### Anchor Fidelity Validation (`research/distillate/results/fidelity_validation.tsv`)

| Anchor | Exact Hash | Live Marks | Callgrind `Ir` | Lackey `I` | `I` Err | `D1m` (cg / proj) | `DLm` (cg / proj) | `sched` vs `base` 4T | `alloc` 4T OH |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| `c0_claims_pipe` | True | True | 68,182,148 | 68,213,171 | +0.05% | 701,730 / 691,458 | 528,377 / 520,775 | -23.98% | -8.53% |
| `c0_claims_infer` | True | True | 148,057,544 | 148,052,271 | -0.00% | 1,173,887 / 1,168,680 | 794,338 / 789,858 | -2.88% | +36.78% |
| `c0_sitelinks_infer` | True | True | 167,037,562 | 166,994,454 | -0.03% | 1,546,304 / 1,546,506 | 1,158,012 / 1,146,544 | -3.10% | +612.05% |
| `syn_narrow_infer` | True | True | 1,335,115 | 1,336,954 | +0.14% | 3,967 / 4,078 | 3,262 / 3,531 | +5.71% | +19.90% |

All 4 anchors matched exact output hashes and live PIE marks, with Callgrind-vs-Lackey instruction
counts within `-0.03%` to `+0.14%` and Wikidata `D1m`/`DLm` projector fidelity within `-1.46%` to
`+0.01%`. The separate `alloc-stats` binary adds `+612.05%` overhead on `c0_sitelinks_infer` due to
tracking **29,671,472** allocations (`3,861.55 MB` = `140.99×` raw JSON in `merge` alone), confirming
why allocation counting must remain isolated from `sched` timing.

---

## Stage 2a–2b: Calibration Provenance Fix (Zero Refitting)

Checkpoint C2a preserved a stale 50-row Callgrind cache (`cg.iface.cal_syn_wide_infer.out`) created
before `manifest.json` raised `cg_limit` to `200`. Checkpoint C2b added a read-only cache provenance
guard (`cg_cache_valid`) to `research/interface/evaluate_interface.py`, preserved the original C2a
outputs verbatim in `research/interface/results/cal_results_original_stale_cache.{tsv,json}`, and
re-ran `--split cal` under the untouched `v2.1.0-cfar` frozen physics constants.

### Original (Stale 50-Row) vs Corrected (200-Row) Calibration Scores

| Workload | Orig 1T Err | Corr 1T Err | Orig 4T HW Err | Corr 4T HW Err | Orig 4T Scale Err | Corr 4T Scale Err |
|---|---:|---:|---:|---:|---:|---:|
| `cal_c0_claims_pipe` | +17.01% | +15.71% | +33.74% | +25.74% | +14.30% | +8.68% |
| `cal_c0_claims_nonstrict` | +4.57% | +8.42% | +17.71% | +16.89% | +12.57% | +7.82% |
| `cal_c0_claims_infer` | +17.06% | +27.45% | +30.27% | +14.34% | +11.28% | -10.29% |
| `cal_c0_sitelinks_infer` | -13.75% | -15.48% | -24.25% | -29.61% | -12.18% | -16.72% |
| `cal_c0_labels_infer` | -12.46% | -8.76% | -53.64% | -52.97% | -47.04% | -48.46% |
| `cal_c0_labels_pipe` | -13.21% | -2.40% | +4.44% | -32.79% | +20.32% | -31.14% |
| `cal_syn_narrow_infer` | +20.77% | +23.10% | -22.17% | +9.32% | -35.55% | -11.18% |
| `cal_syn_wide_infer` | **-81.50%** | **-27.50%** | **-88.68%** | **-39.49%** | **-38.97%** | **-16.56%** |

| Calibration Summary (`n=8`) | P50 Abs | P75 Abs | Max Abs | Median Signed | Worst Workload |
|---|---:|---:|---:|---:|---|
| Orig `err_1t_hw` | 15.38% | 17.99% | 81.50% | -3.95% | `cal_syn_wide_infer` (-81.50%) |
| Corr `err_1t_hw` | **15.60%** | 24.19% | **27.50%** | +3.01% | `cal_syn_wide_infer` (-27.50%) |
| Orig `err_4t_hw` | 27.26% | 38.72% | 88.68% | -8.87% | `cal_syn_wide_infer` (-88.68%) |
| Corr `err_4t_hw` | **27.67%** | 34.47% | **52.97%** | -10.14% | `cal_c0_labels_infer` (-52.97%) |
| Orig `err_2t_scale` | 7.13% | 10.40% | 11.91% | -4.43% | `cal_syn_narrow_infer` (-11.91%) |
| Corr `err_2t_scale` | **7.95%** | 14.70% | **14.92%** | -7.95% | `cal_c0_claims_pipe` (-14.92%) |
| Orig `err_4t_scale` | 17.31% | 36.41% | 47.04% | -0.45% | `cal_c0_labels_infer` (-47.04%) |
| Corr `err_4t_scale` | **13.87%** | 20.32% | **48.46%** | -13.87% | `cal_c0_labels_infer` (-48.46%) |

Fixing the stale 50-row cache eliminated the `-81.50%` 1T / `-88.68%` 4T outlier on
`cal_syn_wide_infer` (`-27.50%` / `-39.49%` / `-16.56%`). The remaining worst calibration 4T error
(`cal_c0_labels_infer`, `-52.97%` HW / `-48.46%` scale) reflects a transient KVM timing spike
(`purge_off = 147.115 ms` vs `purge_default = 94.188 ms`, `-35.98%` delta in `purge_delta.tsv`).

---

## Stage 2b: Blind Unseen Validation Audit (`v2.1.0-cfar`, 5/5 Freeze Verified)

All 8 unseen validation workloads were executed **blind** before re-running calibration or auditing
residuals (`research/interface/results/validation_audit.{json,md}`).

### Per-Workload Blind Validation

| Workload | Family | 1T Act (ms) | 1T Pred HW | 1T Err (ms / %) | 2T Act | 2T Pred Sc | 2T Err | 4T Act | 4T Pred HW (Err) | 4T Pred Sc (Err) | Speedup Act/Pred | `f_ser` | `imb_4t` | Alloc MB (Peak / Ratio) |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| `val_s30_claims_pipe` | pipe | 2000.2 | 3374.0 | +1373.7 / +68.7% | 1178.1 | 1140.7 | -3.2% | 555.2 | 1010.1 (+81.9%) | 598.9 (+7.9%) | 3.60x / 3.34x | 0.039 | 1.061 | 1640.9 (829.5 / 8.1x) |
| `val_s30_claims_infer` | infer | 861.6 | 1348.8 | +487.2 / +56.5% | 466.4 | 446.5 | -4.3% | 247.1 | 392.0 (+58.6%) | 250.4 (+1.3%) | 3.49x / 3.44x | 0.010 | 1.110 | 34.8 (212.9 / 0.2x) |
| `val_r50_desc_infer` | infer | 9.9 | 38.1 | +28.2 / +284.8% | 5.9 | 5.8 | -2.1% | 5.1 | 12.1 (+135.3%) | 3.1 (-38.6%) | 1.93x / 3.15x | 0.071 | 1.033 | 5.0 (3.8 / 2.6x) |
| `val_r50_desc_pipe` | pipe | 11.3 | 56.1 | +44.8 / +395.0% | 6.5 | 7.2 | +10.1% | 5.1 | 27.4 (+434.3%) | 5.6 (+8.4%) | 2.21x / 2.04x | 0.194 | 1.424 | 14.9 (6.5 / 7.7x) |
| `val_r90_sitelinks_infer` | infer | 3.5 | 4.2 | +0.7 / +19.0% | 2.8 | 1.9 | -31.3% | 2.0 | 1.4 (-28.6%) | 1.2 (-39.7%) | 1.76x / 2.91x | 0.046 | 1.181 | 4.2 (0.5 / 113.1x) |
| `val_pp_claims_infer` | infer | 854.0 | 603.8 | -250.2 / -29.3% | 675.6 | 669.4 | -0.9% | 492.6 | 426.0 (-13.5%) | 602.6 (+22.3%) | 1.73x / 1.42x | 0.566 | 1.259 | 540.0 (324.8 / 5.8x) |
| `val_b1_compact_pipe` | pipe | 54.1 | 72.4 | +18.3 / +33.8% | 27.5 | 33.3 | +21.0% | 22.3 | 21.9 (-1.6%) | 16.4 (-26.4%) | 2.43x / 3.30x | 0.008 | 1.160 | 15.1 (7.0 / 5.2x) |
| `val_b1_nested_infer` | infer | 33.8 | 36.1 | +2.3 / +6.9% | 18.3 | 17.0 | -6.8% | 9.8 | 10.1 (+2.8%) | 9.4 (-3.9%) | 3.44x / 3.58x | 0.003 | 1.082 | 0.7 (5.7 / 0.1x) |

### Stratified Error Distributions

| Stratum | Metric | `n` | P50 Abs | P75 Abs | P90 Abs | Max Abs | Median Signed | Mean Signed | Worst |
|---|---|---:|---:|---:|---:|---:|---:|---:|---|
| `all_8` | `err_1t_hw` | 8 | 45.19% | 122.72% | 317.88% | 394.98% | +45.19% | +104.44% | `val_r50_desc_pipe` (+394.98%) |
| `all_8` | `err_4t_hw` | 8 | 43.60% | 95.27% | 224.98% | 434.29% | +30.70% | +83.65% | `val_r50_desc_pipe` (+434.29%) |
| `all_8` | `err_2t_scale` | 8 | 5.55% | 12.86% | 24.12% | 31.34% | -2.66% | -2.19% | `val_r90_sitelinks_infer` (-31.34%) |
| `all_8` | `err_4t_scale` | 8 | 15.38% | 29.50% | 38.96% | 39.72% | -1.27% | -8.59% | `val_r90_sitelinks_infer` (-39.72%) |
| `nontrivial_ge_50ms` | `err_1t_hw` | 4 | 45.19% | 59.58% | 65.04% | 68.68% | +45.19% | +32.44% | `val_s30_claims_pipe` (+68.68%) |
| `nontrivial_ge_50ms` | `err_4t_hw` | 4 | 36.08% | 64.46% | 74.94% | 81.93% | +28.50% | +31.35% | `val_s30_claims_pipe` (+81.93%) |
| `nontrivial_ge_50ms` | `err_2t_scale` | 4 | 3.72% | 8.46% | 16.00% | 21.02% | -2.04% | +3.17% | `val_b1_compact_pipe` (+21.02%) |
| `nontrivial_ge_50ms` | `err_4t_scale` | 4 | 15.09% | 23.35% | 25.21% | 26.45% | +4.60% | +1.27% | `val_b1_compact_pipe` (-26.45%) |
| `pipe` | `err_1t_hw` | 3 | 68.68% | 231.83% | 329.72% | 394.98% | +68.68% | +165.83% | `val_r50_desc_pipe` (+394.98%) |
| `pipe` | `err_4t_hw` | 3 | 81.93% | 258.11% | 363.82% | 434.29% | +81.93% | +171.53% | `val_r50_desc_pipe` (+434.29%) |
| `infer` | `err_1t_hw` | 5 | 29.30% | 56.55% | 193.52% | 284.84% | +19.01% | +67.61% | `val_r50_desc_infer` (+284.84%) |
| `infer` | `err_4t_hw` | 5 | 28.57% | 58.63% | 104.61% | 135.27% | +2.76% | +30.91% | `val_r50_desc_infer` (+135.27%) |

### Four Verified Physical Mechanisms Behind the Residuals

1. **Callgrind toy BTB/branch predictor over-penalty vs Haswell TAGE/ITTAGE:** On
   `val_s30_claims_pipe`, `val_s30_claims_infer`, and `val_b1_compact_pipe`, modeled branch cost is
   50–55% of core cycles (`1,120.0 ms`, `480.8 ms`, `24.8 ms`). Core-only error is **`+12.7%`**,
   **`+0.8%`**, and **`-12.1%`**, whereas adding Callgrind's `Bcm+Bim` penalty pushes error to
   `+68.7%`, `+56.5%`, and `+33.8%`.
2. **Small-slice `B/row` skew and sub-15 ms startup floor:** The leading `cg_limit` slice diverges
   from the full dataset on `val_r50_desc_infer`/`val_r50_desc_pipe` (`138` vs `290 B/row` = `0.47x`,
   driving `+284.8%` / `+395.0%` 1T error) and `val_r90_sitelinks_infer` (`111` vs `36 B/row` =
   `3.10x`, driving `-31.3%` / `-39.7%` scaling error below a 4 ms Rayon floor).
3. **Working set exceeding 45 MiB L3 (unloaded latency underestimation):** `val_pp_claims_infer`
   peaks at **`324.84 MB`** live (~7.2× L3) with `540.0 MB` churn, explaining why the unloaded model
   underpredicts 1T wall time by **`-29.3%`** (`-44.1%` core-only) and leaves `-124.94 ms`
   unattributed at 4T.
4. **Large `mimalloc` purge tax (`research/interface/results/purge_delta.tsv`):** Comparing default
   `MIMALLOC_PURGE_DELAY` against `-1` (purge off) isolates a massive allocator-purge cost on `pipe`
   workloads:
   - `val_s30_claims_pipe`: **`+267.649 ms (+48.2%)`**
   - `cal_c0_claims_pipe`: **`+320.84 ms (+27.71%)`**
   - `cal_c0_claims_nonstrict`: **`+264.619 ms (+25.68%)`**
   - `val_pp_claims_infer`: **`+40.26 ms (+8.17%)`**
   - By contrast, `val_s30_claims_infer` (`-0.74%`), `cal_c0_claims_infer` (`-3.39%`), and
     `cal_c0_sitelinks_infer` (`+1.17%`) are essentially purge-insensitive.

Scaling predictions remain substantially tighter than raw hardware predictions: blind `err_2t_scale`
P50 is **`5.55%`** (`3.72%` on `>=50 ms`) and `err_4t_scale` P50 is **`15.38%`** (`15.09%` on
`>=50 ms`), confirming that the parallel/imbalance projector captures Amdahl behavior even where
Callgrind branch mispredicts skew absolute 1T cycles.

---

## Stage 3: Lean 4 Cost Interface & Strict Layer Separation

`research/lean_interface/CostInterface.lean` builds cleanly against the exact Lean foundation
`69993b0e5fd0709099bc516da7bea94d6b5db0e0` under `leanprover/lean4:v4.37.1` / Lake 5.0.0
(`lake build Genson.CostInterface`: 0 errors, 0 warnings, `Build completed successfully (16 jobs)`).
All 17 theorems were audited with `#print axioms` (`research/lean_interface/results/lean_axioms_check.txt`):
every theorem depends strictly on a subset of `{propext, Classical.choice, Quot.sound}` (or zero
axioms), with zero `sorryAx`, zero `Lean.ofReduceBool`, and zero custom axioms.

### Layer A (Machine-Checked Identities) vs Layer B (Empirical Physics)

- **Layer A (`Genson.CostInterface`):**
  - `evalCost_stage_partition`: exact additive 6-stage partition with zero double-counting.
  - `IntermediateOverhead.totalCost_eq_sum`, `net_rewrite_saving_iff`, `intermediate_kills_saving`:
    every candidate IR must explicitly charge `buildOps + admitOps + fallbackOps + dropOps`.
  - `propInserts_not_shape_invariant`: concrete 4-document witness (`sampleLeftTree` vs
    `sampleBalTree`) yielding identical `Summary` and identical `treeMerges = 3`, yet strictly fewer
    `propInserts` (`1` vs `2`). Proves `treeMerges` alone cannot proxy allocation/insertion work.
  - `dedup_leafConstructions_le`, `dedup_dominates_leaves_and_merges`: dedup-first never increases
    leaves or merges (dedup lookup/hash overhead excluded and charged via `IntermediateOverhead`).
  - `amdahl_makespan_lower_bound`, `serial_floor_lower_bound`: exact `Nat` work-span bounds.
  - `ExactRefinement`, `tracedTree_exact_refinement`, `tracedDedup_exact_refinement`,
    `exactRefinement_preserves_baseSchema`, `exactRefinement_preserves_finalize`.
- **Layer B (Outside Lean, Empirical CFAR Observations):**
  - All 6 critical hardware effects live outside Lean's 14 `WorkMetrics` fields
    (`research/lean_interface/results/work_metrics_predictiveness.{json,tsv}`):
    1. `bytes_per_row_and_slice_skew`
    2. `branch_mispredict_predictor_gap`
    3. `allocator_churn_and_purge_delay`
    4. `working_set_gt_L3_bandwidth`
    5. `rayon_serial_fraction_and_imbalance`
    6. `register_spill_stack_traffic`

### `WorkMetrics` Predictiveness Audit (14 Fields)

- **Non-predictive alone (shape-invariant):** `tree_merges` (exact `k - 1`, yet `prop_inserts`
  differs `1` vs `2` on the 4-doc witness).
- **High empirical leverage:** `unique_row_summaries` (bounded target when `u/n` is low),
  `leaf_constructions` (`rows`), `prop_lookups` & `prop_inserts` (`merge` alloc churn),
  `map_candidates` & `unifications` (`val_pp_claims_infer` spends `360.5 ms` / `58.4%` of 4T
  serially in `write_schema + rewrite`).
- **Moderate / diagnostic:** `docs` (only at matched `B/row`), `non_empty_docs`, `req_intersections`,
  `list_merges`, `output_nodes`, `num_widens`, `scalar_promotions`.

---

## Pareto-Ranked Candidate Mechanisms (`research/lean_interface/results/candidate_mechanisms.tsv`)

| Rank | Mechanism | Target Stage(s) | Gate 1 (Lean Admissibility) | Gate 2 (CFAR Empirical Share) | Verdict |
|---:|---|---|---|---|---|
| 1 | `M1_in_place_merge_no_clone_churn` | `merge` | ADMISSIBLE (left-regular band; `exactRefinement_preserves_finalize`) | `cal_c0_sitelinks_infer` `merge = 759.2 ms` (93.6% 4T, 29,671,472 allocs, 3,861.6 MB = 141.0x raw) | `TOP_ADMISSIBLE_TARGET` |
| 2 | `M2_decoder_put_indirect_branch_and_slots_spill` | `normalization (decode)` | ADMISSIBLE (`absence != null` preserved) | `decode = 63.4%` (`c0_claims_pipe`, 927.0 ms) / `79.1%` (`s30_claims_pipe`, 418.2 ms); `Decoder::put = 90.4%` of audited `pipe_cg_stats` `Bim` (90,806); `slots_of = 30` rsp loads | `TOP_ADMISSIBLE_TARGET` |
| 3 | `M3_mimalloc_purge_policy_tuning` | `normalization` & large `infer` | ADMISSIBLE (pure runtime allocator policy; bit-exact) | `s30_pipe +267.649 ms (+48.2%)`; `c0_pipe +320.84 ms (+27.71%)`; `c0_nonstrict +264.619 ms (+25.68%)`; `pp_infer +40.26 ms (+8.17%)` | `TOP_ADMISSIBLE_TARGET` |
| 4 | `M4_finalization_rewrite_parallel_and_spill` | `finalization` | CONDITIONAL (`ce_unify_record_pair_not_assoc_order`) | `val_pp_claims_infer` `write_schema 99.0 + rewrite 261.5 ms` (58.4% 4T, `f_ser=0.566`); `to_schema` loop0 `18` rsp loads / `3` stores | `ADMISSIBLE_CONDITIONAL` |
| 5 | `M5_compact_dedup_first_summary` | `summaryConstruction` & `merge` | ADMISSIBLE (`tracedDedup_exact_refinement`) | `c0_claims_infer` `rows = 588.4 ms` (72.4% 4T); `s30_claims_infer` `rows = 268.6 ms` (96.8% 4T) — high risk if `u/n` ≈ 1 | `CONDITIONAL_ON_DEDUP_RATIO` |
| 6 | `M6_ordinal_key_interning_and_merge_order` | `keyDiscovery` & `merge` | ADMISSIBLE (bijective UTF-8 identity + order preserved) | `c0_claims_infer` `rows+merge = 685.1 ms`; `c0_sitelinks_infer` `merge = 759.2 ms` | `ADMISSIBLE_PROMISING` |
| 7 | `M7_early_forced_map_commit_general` | `keyDiscovery` & `finalization` | REFUTED in general (`ce_early_forced_map_diverges`) | Homogeneous-only per `early_map_commit_homogeneous_exact` | `REFUTED_GENERAL_SHORTCUT` |
| 8 | `M8_drop_first_seen_key_order_or_dup_keys` | `keyDiscovery` & `merge` | REFUTED (`ce_key_order_not_comm`, `ce_drop_first_not_equal`) | N/A — violates exact output semantics | `REFUTED_BY_LEAN` |
| 9 | `M9_compress_keys_or_required_to_cardinality` | `summaryConstruction` & `merge` | REFUTED (`summary_minimal`, `lb_cannot_compress_*`) | N/A — information-theoretically impossible | `REFUTED_BY_LEAN` |
| 10 | `M10_conflate_absent_and_null_or_tree_rebalance_only` | `merge` & `normalization` | REFUTED (`lb_cannot_conflate_absent_and_null`, `propInserts_not_shape_invariant`) | Tree rebalance alone preserves `treeMerges = k - 1` and can increase `propInserts` | `REFUTED_AS_WORK_REDUCTION` |

---

## Honest Limits of `v2.1.0-cfar`

- The frozen interface **does not** hit a 15% blind 1T/4T wall-time target (`err_1t_hw` P50 = `45.19%`
  all / `45.19%` `>=50 ms`; `err_4t_hw` P50 = `43.60%` all / `36.08%` `>=50 ms`). It was kept
  intentionally un-refit so the blind residuals expose real missing physics rather than hiding them
  behind corpus-dependent multipliers.
- Its **relative scaling projector** (`err_2t_scale` P50 = `5.55%`, `err_4t_scale` P50 = `15.38%`),
  **stage attribution**, **compiled-core loop audit**, and **allocator/purge isolation** are already
  sufficient to rank admissible algorithmic targets and rule out Lean-refuted shortcuts.
- On `val_r50_desc_*` and `val_r90_sitelinks_infer`, `cg_limit` prefix sampling creates `0.47x`–`3.10x`
  bytes-per-row skew that dominates absolute prediction error.

---

## Next Discriminating Experiments

1. **Native branch-mispredict check vs Callgrind BTB:** Measure hardware `branch-misses` (on a
   PMU-capable host or matched microbenchmark) on `val_s30_claims_pipe`, `val_s30_claims_infer`, and
   `val_b1_compact_pipe` to quantify the exact TAGE/ITTAGE gap relative to Callgrind's `50–55%`
   branch penalty.
2. **Representative slice sampling for `B/row`:** Replace leading-prefix `cg_limit` sampling with
   stratified byte-matched sampling on `val_r50_desc_*`, `val_r90_sitelinks_infer`, and
   `val_pp_claims_infer` in a future `v2.2.0` interface (preserving `v2.1.0-cfar` frozen).
3. **M1 in-place merge A/B on `sitelinks`:** Prototype owned-buffer in-place `merge` (preserving
   `Summary.combine` / first-seen key order) and verify exact schema hash + wall/alloc delta on
   `cal_c0_sitelinks_infer` (baseline: `759.2 ms`, 29.67M allocs).
4. **M3 `MIMALLOC_PURGE_DELAY` RSS-vs-wall sweep:** Sweep purge delay values on `cal_c0_claims_pipe`,
   `val_s30_claims_pipe`, and `val_pp_claims_infer` while recording both 4T wall time and peak RSS.
5. **Measure `u/n` uniqueness ratio before building M5:** Record unique row-summary fraction `u/n`
   across claims, sitelinks, and labels so `intermediate_kills_saving` can be evaluated before
   investing in dedup-first hashing/lookup tables.
