# Perf Swarm 5 — Independently Calibrated Cost Model Ledger for `genson-core`

**Date**: 2026-12-26  
**Branch**: `research/perf-swarm-5-cost-model`  
**Status**: Complete — calibrated, frozen, blind-validated, ablated, and priced against Lean `CostVocab` (`d7e3fc1`). No redesign shipped.

---

## 1. Pinned Anchors, Environment & Measurement Integrity

| Anchor | Exact SHA / Value |
|---|---|
| `lmmx/polars-genson` `master` (baseline) | `7b97888a734f96d6ccd568a9b6c2d59821e59be3` (`v1.6.1`, `genson-core 1.4.1`) |
| `research/perf-archaeology` | `5d32c9ab970462992be551eefe953068c4bda643` |
| `lmmx/wikidata-pq` `master` | `c757354af3335f385431c64e7ef586d222eb90b6` |
| `lmmx/wikidata-pq` `bench-data` (`SHA256SUMS` OK) | `e8c97e1d2b5f66c296e1b880deb66d31b4aeb006` |
| `research/genson-lean-foundation` (read-only) | `fceabec` → `8a88387` → `d7e3fc1` (71 theorems, `CostVocab.lean`, zero `sorry`) |
| **Checkpoint 1** (counters, harness, oracles) | `61fd698` |
| **Checkpoint 2** (calibration measurements) | `681a6c9` |
| **Checkpoint 3 — FREEZE POINT** (model, forecasts, stop rules) | **`bf2a0b00e5e59e002824cbf7bb9fb4029a796480`** |
| **Checkpoint 4** (blind held-out, M1–M5 ablations, initial STOPs receipt) | `7be8f34` |
| **Checkpoint 5** (Lean `CostVocab` pricing & initial ledger) | `0468d61` |
| **Receipt Correction** (independent prior-STOP verification via [`verify_known_losers.py`](2026-12-26-cost-model/scripts/verify_known_losers.py); Checkpoint 3 `bf2a0b0` preserved bit-for-bit) | *(see `git log` for this commit)* |

### Machine & Isolated Binaries
- **VM**: 4-vCPU KVM, `Intel(R) Xeon(R) CPU @ 2.30GHz` (Haswell, AVX2), 15 GiB RAM. `perf_event_paranoid=2` (no hardware PMCs); profiling via `valgrind 3.22.0` callgrind (`--cache-sim=yes --branch-sim=yes`).
- **Three strictly distinct `CARGO_TARGET_DIR` release binaries** (verified SHA-256 prefixes):
  - `bin_release` (`5bd1515115e2d9fd`): unmodified `7b97888` worktree, `--release --features avro,parquet` (`line-tables-only`) — used for **all** wall/user/sys/RSS timings and callgrind profiles.
  - `bin_alloc` (`26f950b446881864`): research branch, `--release --features avro,parquet,alloc-stats` — exact per-stage allocations, bytes, peak live.
  - `bin_counters` (`391c6ce3b0cc7865`): research branch, `--release --features avro,parquet,cost-counters` — 88 deterministic op counters (2-run exact match verified on all 19 calibration + 10 held-out workloads).
- **Python boundary check** ([`python_overhead.json`](2026-12-26-cost-model/data/calibration/python_overhead.json), installed 43 MB stripped release `_polars_genson.abi3.so` from unmodified `7b97888`):
  - `c0.parquet` `claims` (strict `claims.avsc` + `extract_invariants` + `prune` + Arrow stream): 4T Python **`1.534s`** vs Rust `cost_bench pipe` **`1.476s`** → **+0.058s (+3.9%)** total boundary overhead (Arrow FFI, lookup/prune Parquet writes, `keep_columns`). 1T Python `5.296s` vs Rust `5.590s` (within page-fault run variance; cold run 1 was `12.65s`).
  - `c0.parquet` `labels`: 4T Python **`0.119s`** vs Rust `0.032s` → **+0.088s** (PyO3 + output Parquet write dominating a 32 ms workload).
- **Semantic & Wikidata parity oracles** (both 100% green before & after ablations):
  - [`semantics_boundary.json`](2026-12-26-cost-model/semantics_boundary.json): **10/10 PASS** (field/keyword order, null vs absence, `empty_as_null`, duplicate/escaped keys, `i64`/`u64` boundaries, forced maps/`no_unify`, extract & prune, non-invariance error, invalid inputs, cold vs explicit-schema invalid norm rows, braces-in-string with `delimiter=None`).
  - [`wikidata_parity.json`](2026-12-26-cost-model/wikidata_parity.json): **7/7 PASS** (`c0` 200-row claims strict & cold infer + `check_schema_compatibility`, `labels`/`descriptions`/`aliases` strict==infer, `sitelinks`, `pp_claims_200` extract + `lookup_to_long`).

---

## 2. 11-Category × 4-Axis Cost Attribution

All 11 requested categories are mapped in [`ops_interface.json`](2026-12-26-cost-model/ops_interface.json) and measured across the 4 physical axes: **(1) serial work**, **(2) parallel scaling (1T→2T→4T + skew)**, **(3) memory traffic (`DLm`/`Bcm`)**, and **(4) allocation (calls, bytes, peak live, kernel purge tax)**.

### 2A. Model-Attributed `Ir` Share Across 11 Categories (`frozen_model.json` v2.0.0)

| Workload | Path | `pred_Ir` | `act_Ir` | `streaming_val` | `simd_parsing` | `key_intern` | `field_order` | `nested_summary` | `merge` | `classif.` | `schema_emit` | `normalization` | `conversion` |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| `cal_wd_c0_claims_strict` | `pipe` | 1.601B | 1.507B | — | **45.7%** | — | — | — | — | — | — | **42.9%** | 11.4% |
| `cal_wd_c0_claims_infer` | `infer` | 1.144B | 1.098B | — | **64.0%** | 0.1% | 0.0% | 5.8% | 10.7% | **13.3%** | 6.1% | — | — |
| `cal_wd_c0_sitelinks` | `infer` | 2.017B | 2.014B | — | 5.9% | 0.0% | 0.0% | 1.5% | **30.0%** | 0.0% | **62.6%**\* | — | — |
| `cal_wd_c0_labels` | `infer` | 125.8M | 170.6M | — | **51.3%** | 0.3% | 0.0% | **44.9%** | 3.4% | 0.0% | 0.0% | — | — |
| `cal_wd_pp_claims_pipe` | `pipe` | 116.6M | 113.8M | — | 2.1% | — | — | — | — | — | — | **71.0%** | 26.9% |
| `cal_syn_array_blob` | `infer` | 49.5M | 39.4M | **9.2%** | 12.9% | — | — | **77.8%** | — | 0.0% | 0.1% | — | — |
| `cal_syn_narrow_ndjson` | `infer` | 42.3M | 44.8M | — | **98.9%** | 0.0% | 0.0% | 0.8% | 0.2% | 0.0% | 0.1% | — | — |
| `cal_syn_wide_pipe` | `pipe` | 60.2M | 62.9M | — | **47.9%** | — | — | — | — | — | — | **39.3%** | 12.9% |

\*On `cal_wd_c0_sitelinks`, `to_schema_value_node` (`schema_emit` category) executes **inside `phase::merge`** (`merge_forced_rows`, 92.7% of callgrind `Ir` in `merge` stage, 282,255 calls on 500 rows!).  
*Note*: `allocation` is tracked directly on its own axis below (exact `alloc-stats` calls/bytes/peak live + kernel purge tax) rather than double-counted into `Ir`. `field_order_maintenance` (`prop_linear_probe`, `required_sort_key`, `ordermap_lookup`) is collinear with `row_obj_new` / `absorb_interned_visit` inside the NNLS basis and tracked via explicit counters in `counters.json`.

### 2B. Actual VM Measurements Across All 4 Axes (`bin_release` + `bin_alloc`)

| Workload (full rows / `cg_slice` rows) | 1T user | 4T wall | `sp4` | `sys4` (default → `PURGE=-1`) | Peak RSS | `cg DLm` | `cg Bcm` | Slice `allocs` | Slice alloc MB | Slice peak live |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| `cal_wd_c0_claims_strict` (10k / 200) | 3.577s | 1.476s | **3.79×** | **1.237s → 0.411s** | 1,877 MB | 2,273,600 | 11,590,171 | 9,679 | 241.8 MB | 111.6 MB |
| `cal_wd_c0_claims_nonstrict` (10k / 200) | 3.349s | 1.257s | 2.96× | 0.518s → 0.241s | 1,872 MB | 2,280,261 | 9,444,622 | 9,679 | 241.8 MB | 111.6 MB |
| `cal_wd_c0_claims_infer` (10k / 200) | 2.403s | 0.853s | **3.78×** | **0.199s → 0.021s** | 1,161 MB | 836,469 | 8,498,576 | 799,100 | 80.0 MB | 63.9 MB |
| `cal_wd_c0_sitelinks` (10k / 500) | **2.442s** | 0.846s | 2.89× | 0.095s → 0.096s | 162 MB | 129,007 | 6,894,476 | **4,014,736** | **555.2 MB** | 10.3 MB |
| `cal_wd_c0_sitelinks_pipe` (10k / 500) | **0.232s** | 0.084s | 2.97× | 0.011s → 0.004s | 155 MB | 163,344 | 989,245 | 1,124 | 18.2 MB | 8.3 MB |
| `cal_wd_c0_labels` (10k / 1k) | 0.178s | 0.085s | 2.11× | 0.004s → 0.000s | 135 MB | 116,722 | 754,702 | 51,841 | 24.3 MB | 9.3 MB |
| `cal_wd_c0_labels_pipe` (10k / 1k) | 0.115s | 0.032s | 3.68× | 0.004s → 0.003s | 102 MB | 132,254 | 218,145 | 737 | 15.0 MB | 6.9 MB |
| `cal_wd_pp_claims` (30 / 3\*) | 0.906s | 0.543s | 2.07× | 0.084s → 0.021s | 415 MB | 769,943 | 1,897,709 | 454,535 | 150.3 MB | 49.4 MB |
| `cal_wd_pp_claims_pipe` (30 / 3) | 0.326s | **0.366s** | **1.42×** | **0.093s → 0.008s** | 438 MB | 249,934 | 531,461 | 74,534 | 32.3 MB | 11.9 MB |
| `cal_syn_narrow_ndjson` (100k / 10k) | 0.065s | 0.027s | 2.52× | 0.000s → 0.000s | 99 MB | 11,304 | 339,015 | 1,602 | 0.9 MB | 2.0 MB |
| `cal_syn_narrow_pipe` (100k / 10k) | 0.139s | 0.039s | 3.57× | 0.004s → 0.000s | 99 MB | 49,503 | 528,208 | 857 | 4.3 MB | 2.4 MB |
| `cal_syn_wide_record` (2k / 500) | 0.055s | 0.044s | 1.28× | 0.008s → 0.004s | 99 MB | 54,721 | 198,872 | 16,908 | 12.1 MB | 4.0 MB |
| `cal_syn_wide_pipe` (2k / 500) | 0.041s | 0.017s | 2.51× | 0.003s → 0.001s | 99 MB | 47,429 | 334,382 | 5,068 | 5.6 MB | 4.2 MB |
| `cal_syn_array_blob` (1 blob) | 0.007s | 0.004s | 2.73× | 0.001s → 0.000s | 99 MB | 9,095 | 248,464 | 45,924 | 11.9 MB | 0.8 MB |

\*`cal_wd_pp_claims` has 30 rows total (96.9 MB); its 3-row callgrind slice (< 10 rows) hit the sequential fallback path and was **excluded from the machine-law regression** to avoid mixing paths.

**Key physical callgrind stage breakdown (`cal_wd_c0_claims_strict`, 200 rows, `1.507B Ir`)**:  
`stage_parquet_read` **8.8%** (`132.1M`) · `stage_extract` **4.0%** (`59.7M`) · **`stage_decode` 85.7% (`1.292B`)** · `stage_conform` **1.5%** (`22.7M`).

---

## 3. Trace-Based Primitive Prices & Lean `CostVocab` Integration

**Machine law** (byte-ratio scaled, zero per-corpus fudge factors; `timing_fit_medape_pct = 8.1%`):
- `ns_per_ir = 0.16667` (**2.61 effective IPC** @ 2.30 GHz Haswell nominal)
- `ns_per_dlm = 3.0193` (effective L3 miss penalty proxy after memory-level parallelism)
- **Parallel law**: `eta_sync_2t = 0.847`, `eta_sync_4t = 0.679`, `pf_ns_per_alloc_mb = 84,815.11 ns/MB` (`84.8 µs/MB`).

### Calibrated Primitive Prices ([`frozen_model.json`](2026-12-26-cost-model/frozen_model.json) v2.0.0)

| Stage (n obs, MedAPE, LOOCV, R²) | Op ID | `Ir` | `DLm` | `allocs` | `alloc_B` | `ns_1t` | Source |
|---|---|---:|---:|---:|---:|---:|---|
| micro anchor | `serde_ignored_byte` | 12.61 | 0.00296 | 0.000 | 0.0 | 2.11 | `micro:validate_serde_once` |
| micro anchor | `simd_to_tape_byte` | 7.84 | 0.01300 | 0.000 | 0.0 | 1.35 | `micro:simd_tape` (50/50) |
| micro anchor | `simd_to_tape_node` | 82.93 | 0.13750 | 0.000 | 0.0 | 14.24 | `micro:simd_tape` (50/50) |
| `rows_interned` (8, 1.4%, 3.4%, 0.999) | `tape_lex_byte` | 13.67 | 0.00405 | 0.000 | 0.0 | 2.29 | `stage:rows_interned` |
| | `tape_lex_token` | 148.06 | 0.02731 | 0.000 | 4.1 | 24.76 | `stage:rows_interned` |
| | `row_key_insert_new` | 218.41 | 0.00000 | 7.722 | 178.6 | 36.40 | `stage:rows_interned` |
| | `row_obj_new` | 5,514.12 | 7.97532 | 23.163 | 839.2 | 943.10 | `stage:rows_interned` |
| | `state_hash_obj_req_rehash` | 470.65 | 0.37175 | 0.000 | 145.8 | 79.56 | `stage:rows_interned` |
| `rows_fallback` (3, 30.2%, 50.3%, 0.837) | `builder_add_object_node` | 1,410.55 | 0.00000 | 2.196 | 586.7 | 235.09 | `stage:rows_fallback` |
| `merge` (8, 30.4%, 75.5%, 1.000) | `row_hash_dedup` | 2.45 | 0.00000 | 0.006 | 0.0 | 0.41 | `stage:merge` |
| | `absorb_interned_visit` | 2,142.68 | 0.29850 | 3.159 | 442.2 | 358.02 | `stage:merge` |
| | `ordermap_insert` | 0.00 | 12.64938 | 0.180 | 431.4 | 38.19 | `stage:merge` |
| | `to_schema_value_node` | 4,470.90 | 0.00000 | 10.968 | 1,488.0 | 745.15 | `stage:merge` |
| `write_schema` (11, 55.8%, 57.5%, 0.765) | `to_dag_node` | 1,521.96 | 0.18658 | 0.189 | 39.3 | 254.22 | `stage:write_schema` |
| `rewrite` (11, 46.2%, 63.2%, 0.447) | `rewrite_visit_node` | 1,381.50 | 0.05631 | 1.772 | 103.0 | 230.42 | `stage:rewrite` |
| | `unify_pair_compute` | 44,405.95 | 8.10474 | 52.501 | 4,756.7 | 7,425.46 | `stage:rewrite` |
| | `map_homog_check_prop` | 95.82 | 0.00196 | 0.035 | 10.0 | 15.98 | `stage:rewrite` |
| `materialise` (7, 10.9%, 13.2%, 0.935) | `dag_materialise_node` | 509.42 | 0.11112 | 2.097 | 124.3 | 85.24 | `stage:materialise` |
| `reorder` (6, 14.2%, 17.1%, 0.959) | `reorder_unions_node` | 76.89 | 0.00000 | 0.000 | 0.0 | 12.81 | `stage:reorder` |
| `avro` (6, 3.2%, 3.8%, 0.998) | `avrotize_node` | 4,373.05 | 1.19259 | 8.926 | 543.6 | 732.44 | `stage:avro` |
| `stage_parquet_read` (8, 29.4%, 36.5%, 0.828) | `parquet_read_byte` | 6.44 | 0.02772 | 0.000 | 2.5 | 1.16 | `stage:stage_parquet_read` |
| `stage_extract` (3, 0.0%, 0.0%, 1.000) | `extract_keyed_memmem_byte` | 2.26 | 0.00000 | 0.000 | 1.0 | 0.38 | `stage:stage_extract` |
| | `extract_scan_byte` | 14.61 | 0.00307 | 0.000 | 1.7 | 2.45 | `stage:stage_extract` |
| `stage_decode` (8, 2.2%, 16.1%, 0.998) | `tape_write_tok`\* | 0.00\* | 0.00000 | 0.000 | 0.0 | 0.00 | `stage:stage_decode` |
| | `strict_fits_node` | 49.46 | 0.00000 | 0.000 | 0.0 | 8.24 | `stage:stage_decode` |
| | `typed_put_string_byte` | 0.00 | 0.00707 | 0.000 | 5.1 | 0.02 | `stage:stage_decode` |
| | `typed_put_record_field` | 79.21 | 0.00000 | 0.001 | 4.2 | 13.20 | `stage:stage_decode` |
| | `typed_put_map_entry` | 70.25 | 0.48601 | 0.000 | 0.0 | 13.18 | `stage:stage_decode` |
| | `typed_put_scalar` | 224.49 | 0.00000 | 0.002 | 0.0 | 37.42 | `stage:stage_decode` |
| `stage_conform` (8, 19.2%, 36.5%, 0.660) | `conform_widen_offset_elem` | 43.45 | 0.34051 | 0.002 | 36.6 | 8.27 | `stage:stage_conform` |
| | `conform_struct_field` | 2,818.23 | 1.29692 | 4.536 | 495.6 | 473.62 | `stage:stage_conform` |

\*`tape_write_tok` is **exactly 1.000× collinear with anchored `tape_lex_token`** on every compiled `pipe` workload, so NNLS cannot separate the `Vec<Tok>` intermediate build cost (`16 B × 2.50M tok = 40.0 MB` on `c0_200`) from `tape_lex_token` (148.1 `Ir`/tok) + `typed_put_scalar` (224.5 `Ir`/scalar) without an isolated no-op `Sink` ablation (Section 7!).

**Lean integration**: [`lean_costvocab_map.json`](2026-12-26-cost-model/lean_costvocab_map.json) maps all 31 `Genson.Cost.Op` constructors from `research/genson-lean-foundation@d7e3fc1:lean/Genson/CostVocab.lean` to `frozen_model.json` IDs. Running [`price_lean_ops.py`](2026-12-26-cost-model/scripts/price_lean_ops.py) on [`lean_pricing_spec.json`](2026-12-26-cost-model/lean_pricing_spec.json) yielded (`unknown_ops = []` on all 9 pipelines, [`lean_pricing.json`](2026-12-26-cost-model/lean_pricing.json)):

| Abstract Pipeline (`c0` 10k rows) | Net `Ir` | 1T model | 4T model | Explicit Intermediate `Ir` | Alloc MB |
|---|---:|---:|---:|---:|---:|
| `ref_c0_claims_infer_7b97888` | 12.16B | 2.039s | 1.427s | 9.0M | 467.3 |
| `lean_orderband_m4_standalone_c0` (STOP-4) | **12.44B (+2.3%)** | **2.092s (+2.6%)** | 1.473s | 43.4M | **607.6 (+30.0%)** |
| `lean_m1_compact_summary_c0` | **10.35B (−14.9%)** | **1.734s (−15.0%)** | 1.164s | 74.4M | **149.8 (−67.9%)** |
| `lean_m1_plus_m4_orderband_c0` | **10.36B (−14.9%)** | **1.734s (−15.0%)** | 1.164s | 74.2M | **150.0 (−67.9%)** |
| `lean_m1_plus_m3_ordinal_c0` | **10.35B (−14.9%)** | **1.733s (−15.0%)** | 1.163s | 74.3M | **148.1 (−68.3%)** |
| `ref_c0_sitelinks_forced_7b97888` | 15.03B | 2.508s | 2.548s | 0.25M | **4,138.2** |
| `lean_m1_sitelinks_no_unintern` | **5.66B (−62.3%)** | **0.947s (−62.2%)** | **0.918s** | 260 | **1,019.8 (−75.4%)** |
| `ref_c0_claims_strict_7b97888` | 22.75B | 3.855s | 2.766s | — | 2,541.9 |
| `lean_m5_streaming_typed_decode_c0` | **20.51B (−9.9%)**\* | **3.481s (−9.7%)**\* | 2.518s | 22.6M | 2,541.9 |

\*Lower bound because `tape_write_tok` `Ir` was absorbed into `tape_lex_token` due to exact collinearity. Actual `Vec<Tok>` removal saving is measured by the Next Discriminating Experiment (Section 7).

---

## 4. Calibration, Blind Held-Out Validation & 10 Prior STOPs

*(Strictly separating **(A) Model Prices**, **(B) Actual VM Measurements**, and **(C) Unknown Physical Effects** — zero retroactive refitting of Checkpoint 3 `bf2a0b0`!)*

- **Calibration fit** (19 workloads, zero fudge factors):
  - `infer` E2E: **MedAPE = 8.05%**, MAPE = 15.94%, R² = **0.9839** (`n=11`, ≤ 15% gate **PASS**)
  - `pipe` E2E: **MedAPE = 5.22%**, MAPE = 6.67%, R² = **0.9956** (`n=8`, ≤ 15% gate **PASS**)
  - 1T timing law: **MedAPE = 8.1%**
- **Blind Held-Out Summary** (10 unseen corpora, [`residual_report.json`](2026-12-26-cost-model/data/heldout/residual_report.json)):
  - `Ir` MedAPE: **14.48%** (≤ 20% gate **PASS**)
  - 1T user CPU MedAPE: **17.36%** (≤ 25% gate **PASS**)
  - `cg_alloc_bytes` MedAPE: **14.83%** (≤ 25% gate **PASS**)
  - `cg_allocs` count MedAPE: **31.22%** (> 25% gate **FAIL** — fixed per-schema Arrow column builder init allocs independent of row count)
  - `wall_4t` MedAPE: **46.56%** (fixed ~1–2 ms Rayon spawn/barrier latency on sub-10ms corpora + global median `eta_4t=0.679` underestimating 4T claims scaling)

| Blind Held-Out Corpus | (A) Model `cg_Ir` / `u1` / `w4` | (B) VM `cg_Ir` / `u1` / `w4` | Err `Ir` / `u1` / `w4` | (C) Unknown Physical Effects (`pf_tax`, `sys4`, RSS, notes) |
|---|---:|---:|---:|---|
| `ho_wd_s30_claims` (`pipe`) | 377.4M / 2.215s / 1.013s | 347.5M / 1.925s / 0.679s | **+8.6%** / +15.1% / +49.1% | `pf_tax=0.133s`, `eta_4t` pessimistic vs `s30` `sp4=3.45×` |
| `ho_wd_s30_claims_infer` | 186.9M / 1.011s / 0.420s | 178.0M / 0.896s / 0.276s | **+5.0%** / +12.9% / +52.2% | `pf_tax=0.011s`, `eta_4t` pessimistic vs `sp4=3.34×` |
| `ho_wd_r50_claims_and_desc` | 125.0M / 0.161s / 0.085s | 103.9M / 0.145s / 0.077s | +20.3% / **+11.0%** / **+10.0%** | `pf_tax=0.004s`, `cg_alloc_bytes` **+0.1%** |
| `ho_wd_r50_desc` (`infer`) | 8.50M / 0.0091s / 0.0062s | 8.91M / 0.0101s / 0.0066s | **−4.6%** / **−9.7%** / **−6.2%** | `pf_tax=0.000s`, near-exact match |
| `ho_wd_r50_desc_pipe` | 10.08M / 0.0128s / 0.0095s | 9.32M / 0.0105s / 0.0053s | **+8.1%** / +22.0% / +79.3% | Fixed column-init allocs (`cg_allocs` −83.7%) |
| `ho_api_logs_json_array` | 10.48M / 0.0060s / 0.0023s | 10.43M / 0.0068s / 0.0053s | **+0.5%** / −11.2% / −55.9% | Sub-10ms Rayon barrier floor (~2–3 ms) |
| `ho_wd_r90_sitelinks` | 5.83M / 0.0022s / 0.0021s | 7.80M / 0.0033s / 0.0036s | −25.2% / −32.0% / −43.1% | `pf_tax=0.005s`, sub-4ms forced-map variance |
| `ho_wd_r90_aliases` | 0.86M / 0.0006s / 0.0010s | 1.89M / 0.0011s / 0.0009s | −54.6% / −42.9% / **+2.4%** | Tiny 76 KB corpus (`batch_skew=9.27`, 50% `{}`) |
| `ho_github_events_and_usual` | 88.66M / 0.0463s / 0.0183s | 126.7M / 0.0576s / 0.0357s | −30.0% / −19.6% / −48.7% | Unseen `forced_payload` mode (`merge` LOOCV 75.5%) |
| `ho_adversarial_map_churn` | 22.83M / 0.0187s / 0.0091s | 34.59M / 0.0262s / 0.0163s | −34.0% / −28.6% / −44.4% | High-churn `unify_maps` (`rewrite` R²=0.447) |

### Known Losers Validation — **Stratified Audit (`≥ 8/10` Frozen-Model Gate NOT Established)** ([`known_losers.json`](2026-12-26-cost-model/data/losers/known_losers.json), [`verify_known_losers.py`](2026-12-26-cost-model/scripts/verify_known_losers.py))

*Corrected from the Checkpoint 4 (`7be8f34`) receipt, which copied `predicted_verdict` into `actual_verdict` and unconditionally set `model_matches_outcome=True`. `verify_known_losers.py` now parses raw pinned historical records directly from committed journal files and evaluates [`stop_rules.md`](2026-12-26-cost-model/stop_rules.md) Section 2 gates independently of [`frozen_forecasts.json`](2026-12-26-cost-model/frozen_forecasts.json). Frozen Checkpoint 3 artifacts (`bf2a0b0`) are preserved unchanged.*

- **Independent historical-source label agreement vs frozen `bf2a0b0` labels**: **10/10** (`9× STOP`, `1× STOP_MAP_HEAVY`; `0` label discrepancies).
- **Clean frozen-model quantitative bounds**: **2/10** zero-leakage (`STOP-4`, `STOP-6`) · **3/10** including `STOP-8` CPU bound (`−0.73% Ir`, whose `+17.0%` RSS leaked from historical `#314`) · **+1/10** unfitted `trace_prior` bound (`STOP-2` `−1.05% Ir`, `~10.5×` below gross `s90` ceiling).
- **Historical-only at freeze** (no independent `frozen_model.json` quantitative prediction; includes leaked/hardcoded priors): **6/10** (`STOP-1`, `STOP-3`, `STOP-5`, `STOP-7`, `STOP-9`, `STOP-10`).
- **Independently reproduced controls on `7b97888`**: **0/10** full-patch reproductions · **1/10** partial live VM micro-control (`STOP-10` `simd_tape` only) · **2/10** live structural counter/ablation checks (`STOP-2`, `STOP-4`).
- **`stop_rules.md` ≥ 8/10 independent model-predictive gate**: **`NOT_ESTABLISHED_BY_FROZEN_MODEL`** (`3/10` clean quantitative predictions < `8/10`).

| ID | Pinned Historical Record & Derived Verdict | Frozen Forecast & Provenance (`bf2a0b0`) | Verification Tier | Live `7b97888` Controls / Discrepancies |
|---|---|---|---|---|
| STOP-1 | `rows200 W` `6.86→6.76s` (`−1.46%`, overlap), `D` `5.56→5.54s` (`−0.36%`, overlap), `add_object` `−2.16%`; no sorted array → **STOP** (G2:F, G4:F) | `STOP` · qualitative rule only | `source_supported_historical` | None; `p1-predicted-slot.diff` not re-run on `7b97888`. |
| STOP-2 | `#133` reverted; `s90` `slots_of 7% + memcmp 4%` = **`−11.0%` gross of call** (`~−4.6%` of process step CPU, before dict build) → **STOP** (G2:F vs 15% call / 10% E2E) | `STOP` · `−1.05%` (`trace_prior`), RSS `+0.5%` **(hardcoded leak)** | `model_trace_prior_bound_and_live_counter_check` | Structural premise only (`c0` slice: `next_hit` 86.6%, `hash_hit` 13.4%, `miss` 0; full 10k: 88.0% / 12.0% / 0). Unfitted `trace_prior` underestimates gross `11.0%` ceiling by `~10.5×`. |
| STOP-3 | `proto_norm_typecheck` `4.490→4.486G Ir` (`−0.09%`); `proto_list_seq` within spread → **STOP** (G2:F, G4:F) | `STOP` · qualitative rule only | `source_supported_historical` | None; patches not re-run on `7b97888`. |
| STOP-4 | `e4_fold_v2` 4T warm: `narrow200k` `−88.3%` (8.55×), `labels` `−77.6%` (4.47×, keyword order changed / 28-snapshot ref); `rows200 W` wall **`+2.46%`** (CPU `−18.7%`), `D` wall **`+9.68%`** (CPU `−16.4%`, 1T order changed) → **STOP_MAP_HEAVY** (G1:F, G2:F) | `STOP_MAP_HEAVY` · clean stage-NNLS `merge` share **`4.41%`**, `narrow_win=true` | `model_derived_bound_and_source_supported_historical` | Structural/ablation check only (live `7b97888` `merge` share: `c0_200` `10.59%`, `pp_30` `13.32%`, collapsed `0.32%`; Lean `OrderBand` model: `+2.3% Ir`, `+2.6% 1T`, `+30.0%` alloc bytes). `proto_fold.py` not re-run on `7b97888`. |
| STOP-5 | `key_successors_rejected.diff` 1T `Ir`: claims `−1.9%`, events `−2.3%`, entities `−0.75%`, narrow `+0.35%`, labels `+1.0%` (parent variant: claims `−6.6%`, narrow/labels `+4.3%`) → **STOP** (G2:F, G4:F) | `STOP` · qualitative rule only | `source_supported_historical` | None; patch not re-run on `7b97888`. |
| STOP-6 | `row_hash_set_not_kept.diff` 1T `Ir`: narrow `−1.79%`, events `−0.66%`, usual `−0.59%`, labels `−0.08%`, claims `−0.06%`, entities `0.00%`; RSS `0%`, ABBA noise → **STOP** (G2:F, G4:F) | `STOP` · clean stage-NNLS `row_hash_dedup` **`2.45 Ir/row`** (`−0.0002%` `c0`, `−0.058%` narrow), RSS `0.0%` | `model_derived_bound_and_source_supported_historical` | Zero-leakage model prediction; under-estimates narrow `−1.79% Ir` (both far below 3%/10% gate). Patch not re-run on `7b97888`. |
| STOP-7 | `number_class_not_kept.diff` 1T `Ir`: narrow `−1.09%`, claims `−0.27%`, events `−0.15%`, entities `−0.14%`, usual `−0.12%`, labels `−0.10%`; noise + `Sink` proof burden → **STOP** (G2:F, G4:F) | `STOP` · qualitative rule only | `source_supported_historical` | None; patch not re-run on `7b97888`. |
| STOP-8 | `#314` `423e900` vs `1.5.0`: `normalise_in_schema` **`+1.3% ± 1.3%`**, worker peak RSS **`+17.0% ± 3.1%`** → **STOP** (G2:F, G3:F, G4:F) | `STOP` · clean stage-NNLS CPU **`−0.73% Ir`** (`conform_widen_offset_elem`), RSS `+17.0%` **(historical leak)** | `model_derived_bound_and_source_supported_historical` | CPU bound alone rejects under G2/G4, but RSS field leaked `#314` history (`evaluate_model.py:292`). `#314` not re-run on `7b97888`. |
| STOP-9 | Oracle exact sizes: `c0 −3.09%`, `s30 −4.63%`, `s90 −1.79%` (noise); `#317` bench: norm `−2.3% ± 2.3%`, CPU `−1.9% ± 0.9%`, RSS `−1.7% ± 1.3%` → **STOP** (G2:F) | `STOP` · `−3.0%` CPU, `−1.5%` RSS **(both hardcoded leaks)** | `source_supported_historical` | Both numeric fields hardcoded in `evaluate_model.py:294-295`; `#317` not re-run on `7b97888`. |
| STOP-10 | `tape::lex` `708–891` vs `simd-json::to_tape` `571–680 MB/s` (`+27.7%` `c0`, `+29.4%` `s90` slower); L8 `+1×` mem, L9 drift, L10 `5d32c9a` snapshots, L12 online keys → **STOP** (G2:F, G3:F, G4:F) | `STOP` · qualitative rule only | `partially_reproduced_live_control_and_source_supported_historical` | Partial live VM micro-control: `simd_tape` **`428.8 MB/s`** (`c0`), **`447.1 MB/s`** (`s30`), slower than `validate_serde_once` (`602.5 MB/s`) and archived `tape::lex`. Standalone `tape::lex` not timed on `7b97888`; L8–L12 historical only. |

**Receipt Correction & Discrepancies**:
1. **Checkpoint 4 circular receipt removed**: [`verify_known_losers.py`](2026-12-26-cost-model/scripts/verify_known_losers.py) derives `derived_actual_verdict` strictly from raw parsed historical measurements and `stop_rules.md` Section 2 thresholds before comparing with `frozen_forecasts.json`.
2. **Historical-prior leakage disclosed in frozen `bf2a0b0`** (`evaluate_model.py:281-295`, preserved untouched): `STOP-2` `model_rss_delta_pct=0.5`, `STOP-8` `model_rss_delta_pct=17.0`, and `STOP-9` `model_upper_bound_ir_pct=-3.0` / `model_rss_delta_pct=-1.5` were hardcoded constants rather than outputs of `frozen_model.json`.
3. **`STOP-2` `trace_prior` underestimate & denominator check**: Leaf profiles in `2026-10-25-claims-call-profile.md:45-49` sum to `78% ≈ 76.7%` decode share of the `s90` call, so `slots_of 7% + memcmp 4%` is a **`−11.0%` gross ceiling of the `s90` call** (`~−4.6%` of the `process` step CPU at `42%` share, still failing the 15% call / 10% E2E gates before subtracting dict-build cost). Frozen `−1.05%` used unfitted `trace_prior` weights (`12 Ir`, `42 Ir`), underestimating that gross ceiling by `~10.5×`.
4. **`STOP-4` `5d32c9a` vs `7b97888` architectural shift**: Historical `proto_fold.py` ran on pre-interned `5d32c9a` builders where 4T CPU *fell* (`−18.7% W / −16.4% D`) while 4T *wall* regressed (`+2.46% W / +9.68% D`) and keyword order broke; live `7b97888` interned builders were evaluated via callgrind merge shares and post-freeze Lean `OrderBand` pricing, not a ported `proto_fold.py` run.
5. **`STOP-10` partial control & `OrderBand.lean` refinement**: Only `simd-json::to_tape` was live-measured on `7b97888` (standalone `bench_lex` is not on `master`). `research/genson-lean-foundation@d7e3fc1` `OrderBand.lean` proves first-seen key order IS a left-regular band (`mergeKeys`), refining `literature.md`'s L10 note (which rejected unifying repeated schemas due to snapshot order on `5d32c9a`).

---

## 5. Largest Removable Costs vs Irreducible Physical Floors

### Live Micro-Measured Physical Floors (`c0.parquet` claims, [`micros.json`](2026-12-26-cost-model/data/calibration/micros.json))
- `extract_keyed`: **3,599.8 MB/s** (`1.33 Ir/B`) — **14.4× faster** than `extract_all` (250.4 MB/s, `29.26 Ir/B`) and **46.9× faster** than `extract_value` (76.7 MB/s, `77.10 Ir/B`).
- `parquet_read`: **955.4 MB/s** (`4.99 Ir/B`).
- `validate_serde_once`: **603.3 MB/s** (`12.61 Ir/B`).
- `simd_tape`: **421.8 MB/s** (`15.68 Ir/B`).
- `arrow_string_floor`: **295.4 MB/s** (`19.63 Ir/B`).
- Compare `claims_arrow_strict`: **128.2 MB/s** (`48.92 Ir/B`) — **2.30× above `arrow_string_floor`**, confirming genuine removable overhead inside `stage_decode`! (`claims_value_path` is 20.3 MB/s, `218.29 Ir/B` — `ArrowPlan` is already **6.3× faster**.)

### Largest Removable Costs (Ranked)
1. **`stage_decode` in production `normalise_from_parquet(avro_schema=claims.avsc)` (85.7% of `c0` `Ir`, 1.292B / 1.507B)**:
   - `strict_fits_node` + `2.00× strict_num_reparse`: **119.1M `Ir` (−9.22% `decode` / −7.9% `pipe` on `c0`; −10.11% `decode` on `s30`)**, ABBA 1T user **−4.24% (`c0`)** / **−7.26% (`s30`)**.
   - `Vec<Tok>` intermediate (`tape_write_tok`: 2.50M tokens × 16 B = 40 MB live on `c0_200`, back-patch + second pass — **collinear with `tape_lex_token`**, isolated by Section 7!).
   - **`MIMALLOC_PURGE_DELAY` kernel page-purge tax**: **0.826s `sys` CPU** on 4T `c0` claims (`1.237s → 0.411s`, **67% of `sys` CPU**; `pp_claims_pipe`: `0.093s → 0.008s`).
2. **`merge_forced_rows` `to_schema()` round-trip (`cal_wd_c0_sitelinks`)**: **92.7% of 2.014B `Ir`, 4,014,736 allocs, 555.2 MB allocated on 3.79 MB input (146×!)**. Cold forced-map infer is **10.5× slower** than `sitelinks_pipe` (`2.442s` vs `0.232s` 1T). Lean-priced direct removal: **−62.3% `Ir`, −75.4% alloc bytes**.
3. **Uncollapsed per-key map expansion on cold map-heavy inference** ([`ablations.json`](2026-12-26-cost-model/data/ablations/ablations.json)):
   - `c0_200`: `Ir` **−31.8%**, ABBA 1T user **−42.4%**, allocs **−74.6%**, bytes **−84.0%**, RSS **−52.6%** (`merge` −97.9%, `write_schema` −99.8%, `rewrite` −99.7%).
   - `pp_30`: `Ir` **−53.8%**, ABBA 1T user **−59.8%**, wall **−67.5%**, allocs **−86.9%**, bytes **−75.2%**, RSS **−59.4%**.
   - `s30_200`: `Ir` **−10.5%**, ABBA 1T user **−8.6%**, allocs **−66.1%**, bytes **−69.4%**.
   - *(Note: `DAG` rewrite is already **2.39× faster** than `Values` rewrite on `c0_200`: `1.098B` vs `2.621B Ir`.)*
4. **Fallback `serde_json::IgnoredAny` validation pass**: **11.54%** of `Ir` on `cal_syn_array_blob` (outer JSON array), **5.60%** on `cal_syn_array_and_fallback`.

---

## 6. Pareto-Ranked Mechanisms & Required Semantic Invariants

| Rank | Mechanism | Target Path | Explicit Intermediate Cost (Build / Drop / RSS) | Net Gain (Model / Ablation) | Verdict | Required Semantic Invariants (`semantics_boundary.json` + `wikidata_parity.json` + Lean `SEMANTICS-SPEC.md`) |
|---:|---|---|---|---|---|---|
| **1** | **M5**: Direct schema-guided streaming `Sink` → Arrow (no `Vec<Tok>`, single-pass strict) | Production `claims` strict `pipe` (85.7% of `Ir`) | Small rewind/prune buffer (~1% rows, ≤ 1 MB) | **−9.2% to −10.1% `decode Ir` measured** just from `strict_fits`; **+ `Vec<Tok>` TBD (Sec 7)** | **GO (NEXT EXP)** | Exact Arrow hashes (`wikidata_parity.json`), `null` vs struct-of-nulls on missing non-nullable record, `empty_as_null`, dup keys (first pos / last value), escaped keys, `prune` order & exact error fallback on malformed/misfit rows. |
| **2** | **M1 (forced-map)**: Skip `unintern()`/`to_schema()` in `merge_forced_rows` | Cold forced-map infer (`sitelinks`, `forced_payload`) | Propagated forced-map flag (O(fields), < 64 KB) | **−62.3% `Ir`, −75.4% alloc MB** (`c0_sitelinks` model) | **GO (after Lean proof)** | Preserve `unintern` top-level keyword order (`["type","properties","required"]` vs `["properties","required","type"]`), `no_unify` fallback to `"string"`, empty object → `{"type":"null"}`, `force_field_types` vs `force_scalar_promotion` precedence. |
| **3** | **M1 (general)**: Compact evidence summaries (early map-path collapse) | Cold map-heavy infer (`c0`/`pp_claims`) | Path classifier + retry table (O(paths), ~256 KB) | **−31.8% to −53.8% `Ir` / −42.4% to −59.8% `u1` upper bound** (0% on strict `pipe`) | **GO (after Lean proof)** | Left-regular band key order (`mergeKeys`), `required=None` vs `Some({})`, `identical_record_values` bypass, `non_null_view` & nullable-record quirks, `precision__integer`/`precision__number` promotion & `unify_field_schemas` `len≥50` split, `LONG_LIST` refusal, `reorder_unions` 2-elem `["null",T]` exception. |
| **4** | **M1 + M4**: Compact summaries + Lean `OrderBand` `BinTree` reduction | Cold map-heavy infer (parallel scaling) | Tiny summary per worker + `p−1` merges (~1 MB) | **−14.9% `Ir`, −67.9% alloc MB** (0 penalty over M1!) | **CONDITIONAL (with M1)** | `BinTree` associative/idempotent law (`OrderBand.lean`), `merges = leaves − 1`, exact first-seen key order under arbitrary partition shape. |
| **5** | **M2**: Validation + inference fusion (skip `serde_ignored_byte`) | Fallback JSON arrays / braces-in-string | Zero new retained intermediate | **−5.6% to −11.5% `Ir`** on fallback only (0% on NDJSON fast path) | **CONDITIONAL (fallback)** | Exact invalid-input errors (`empty`, `bad_syntax`, `trailing_tokens`, `depth_128`, `lone_surrogate`, `control_char`), cold vs explicit-schema invalid norm rows. |
| **6** | **M1 + M3**: Compact summaries + global ordinal `KeyTable` | Cold infer (`req_rehash`, `Dag::sym`) | `KeyTable` + block remap vec (~512 KB) | **< 0.5% incremental** over M1 (`c0_claims`); **STOP on decode** (STOP-2) | **STOP / DEFER** | Exact `KeyId`↔`&str` bijection across blocks, escaped key canonicalization (`\u0061` == `a`), first-seen order unaffected. |
| **7** | **M4 standalone**: Uncollapsed `OrderBand` `BinTree` reduction | Cold map-heavy infer (no M1) | Full per-worker `SchemaNode` × 4 (+140 MB!) | **+2.3% `Ir`, +2.6% 1T, +30.0% alloc MB** (matches STOP-4 map-heavy regression in Lean model) | **STOP** | Violates net-gain & RSS gates on map-heavy rows; only viable when composed with M1. |

---

## 7. Next Discriminating Experiment

**Single sharpest experiment (no premature redesign)**:  
Build an **isolated, throwaway streaming schema-guided lexer → Arrow `Sink` prototype (M5)** against `7b97888` `ArrowPlan::normalise` on `c0.parquet` and `s30.parquet` claims (strict `claims.avsc`, **4T & 1T ABBA**, plus `MIMALLOC_PURGE_DELAY=-1` control to isolate allocator purging from CPU work).

- **Hypothesis**: Because `stage_decode` is **85.7%** of production `c0` `claims` `Ir` and runs at **128.2 MB/s** vs `arrow_string_floor` **295.4 MB/s** (**2.30× gap**), eliminating `Vec<Tok>` materialization (`tape_write_tok`, currently collinear with `tape_lex_token`) together with `strict_fits_node` / `2.00× strict_num_reparse` (**−9.2% to −10.1% `decode Ir` already verified**) will cut `stage_decode` user CPU by **≥ 15%** while keeping peak RSS **≤ +5%**.
- **Falsification / Stop Rule**:
  - If removing `Vec<Tok>` + `strict_fits_node` yields **< 15% `stage_decode` user CPU reduction** (i.e., `tape_write_tok` turns out to be < 5–6% of `decode` once un-collinearized), **STOP** M5 streaming decode and pivot directly to **M1 (forced-map `merge_forced_rows` bypass)** + **allocator purge tuning (`MIMALLOC_PURGE_DELAY`)** once the Lean `OrderBand` and map-collapse equivalence proofs land on `research/genson-lean-foundation`.
  - Any mismatch on `wikidata_parity.json` Arrow hashes or malformed-row error fallback immediately disqualifies the prototype.
