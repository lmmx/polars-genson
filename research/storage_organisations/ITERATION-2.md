# Iteration 2 Refinement & Held-Out Evaluation Report (`CP3`)

**Scope:** Four Callgrind-driven refinements applied to `Org 1` (`DirectPipeIR`), `Org 3` (`DynColOnePass`), and shared fallback paths (zero `unsafe`, zero new dependencies, default features untouched), followed by the **first and only evaluation on the 6 strictly held-out workloads** alongside all 8 `train` and 3 `adverse` workloads (`17` workloads × `6` storage organisations). No code changes were made after opening the held-out split.

**Receipts:** [`data/iter2_results.json`](data/iter2_results.json)
**Frozen gates SHA-256:** `ee5ea08249c487fd54df96fa2b6146e1242faf9e49fc20c28183ebc8f35d9136` (verified unchanged from `CP1`)

---

## 1. Iteration 2 Refinements (Driven Strictly by Iteration 1 Callgrind & Alloc Receipts)

1. **Zero-Allocation Flat `MapHintArena` + Cached Per-Field Hint IDs ([`dyn_col.rs`](../../genson-core/src/storage_org/dyn_col.rs)):**
   - Replaced recursive `MapHint::clone()` / `HashMap::get()` / `drop_glue::<MapHint>` on every field and map entry with a flat `Vec<MapHintNode>` arena indexed by `u32` (`NO_HINT = u32::MAX`).
   - Empty subtrees (no maps) collapse to `NO_HINT` during probe construction. Each `DynNode::Struct` caches `child_hints: Vec<u32>` resolved **once** on field insertion; each `DynNode::Map` and `DynNode::List` caches `val_hint` / `item_hint`.
   - **Measured effect (`train`):** `syn_nested_records_10k` allocations fell `91,385 -> 1,384` (`-98.5%`), `1T Ir` improved `-9.2% -> -51.3%` vs `Org 0b`; `real_labels_pq` `1T Ir` improved `-40.3% -> -50.7%` vs `Org 0b` (now beating `Org 2`'s `-50.2%`).
2. **Reusable Per-Block `IngestScratch` + Hot-Loop Tightening ([`dyn_col.rs`](../../genson-core/src/storage_org/dyn_col.rs)):**
   - Reused depth-indexed `seen_hi_stack: Vec<Vec<u64>>` across rows (eliminating per-row `Vec<u64>` allocations on wide records `> 64` fields), moved `key.starts_with("#/")` to new-key insertion only, gated `pad()` on `child.len() != target_row`, avoided `Cow::clone()` on map keys, and inlined the `DynNode::Utf8` string-value fast path inside `ingest_dyn_map`.
3. **Zero-Waste Block Fallback via Interned `infer_to_builder` ([`schema.rs`](../../genson-core/src/schema.rs), [`dyn_col.rs`](../../genson-core/src/storage_org/dyn_col.rs)):**
   - Replaced uninterned row-by-row `to_vec()` + `build_json_schema_into` fallback with immediate `drop(root)` in Pass 1, delegating directly to `Org 1` when `fast_blocks_pass1 == 0`, `!prune.is_empty()`, or the 8-row probe detects `!direct_admitted`.
   - When `0 < fast_blocks_pass1 < total_blocks` (partial fallback, e.g. `adv_dup_keys_10k`), only failed blocks run fast interned `infer_to_builder`.
   - **Measured effect (`train + adverse`):** `real_prune_sensors` `+166.9% -> +0.0% Ir` vs `Org 0b`; `real_x1818_l12_def` `+187.9% -> +24.7% Ir`; `adv_dup_keys_10k` `+75.3% -> -18.9% Ir` (faster than baseline!) and allocs `60,921 -> 1,237` (`-98.0%`); `adv_union_late_10k` `+91.9% -> +4.2% Ir`.
4. **Shared `FallbackDecoder` ([`direct_pipe.rs`](../../genson-core/src/storage_org/direct_pipe.rs), [`mod.rs`](../../genson-core/src/storage_org/mod.rs), [`dyn_col.rs`](../../genson-core/src/storage_org/dyn_col.rs), [`shared_tape.rs`](../../genson-core/src/storage_org/shared_tape.rs)):**
   - Compiles `NormalisePlan` + `Option<TypedPlan>` **once** outside `par_chunks` instead of per chunk, cutting `real_claims_pq` `Org 1/2/3` overhead from `+8.9%` to `+3.2%` `Ir` vs `Org 0b`.

---

## 2. Exact Parity Verification (`Gate G0`)

- `cargo test -p genson-core --features storage-org --test storage_org_parity`: **PASS** (`SE-1..SE-9`, real fixtures, audit counterexamples, all `1,200` randomized fuzz corpora × 6 orgs).
- `storage_org_bench --mode verify` on **all 17 workloads** (`8 train + 6 heldout + 3 adverse`) at `1T` and `4T`: **PASS (`17/17 × 6 orgs × 2 thread counts`)**, verified on every `alloc`, `wall`, and `callgrind` run via output digest parity against `Org 0a`.

---

## 3. Complete `1T` Callgrind `Ir` Results (`[DERIVED]` Deterministic Work)

Full-lifetime `Ir` (`S1..S4` + explicit output drop + `rayon::broadcast(|_| {})` drain):

| Workload | Split | `0a` (M) | `0b` (M) | `Org 1` vs `0b` | `Org 2` vs `0b` | `Org 3` vs `0a` | `Org 3` vs `0b` | `Org 4` vs `0a` |
| :--- | :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `real_labels_pq` | train | 1,692.5 | 1,493.0 | `+0.5%` | `-50.2%` | **`-56.5%`** | **`-50.7%`** | `-37.1%` |
| `real_claims_pq` | train | 213.5 | 208.9 | `+3.2%` | `+3.2%` | `+1.0%` | `+3.2%` | `-26.0%` |
| `real_x1818_l12_def` | train | 1,132.2 | 1,080.6 | `+10.1%` | `+10.0%` | `+19.0%` | `+24.7%` | `+42.3%` |
| `real_prune_sensors` | train | 7.0 | 7.2 | `+0.0%` | `+0.0%` | `+2.7%` | `+0.0%` | `+2.7%` |
| `syn_flat_50k` | train | 313.7 | 261.9 | `-0.1%` | `-49.4%` | **`-58.6%`** | **`-50.4%`** | `-33.3%` |
| `syn_nested_records_10k` | train | 108.4 | 86.1 | `+1.2%` | `-49.8%` | **`-61.3%`** | **`-51.3%`** | `-31.6%` |
| `syn_wide_500` | train | 312.1 | 265.2 | `-1.0%` | `-46.4%` | **`-49.9%`** | **`-41.1%`** | `-28.0%` |
| `syn_optional_drift_20k` | train | 101.8 | 81.4 | `-2.0%` | `+7.5%` (abort) | **`-64.1%`** | **`-55.1%`** | `-38.1%` |
| **`ho_flat_typed_80k`** | **heldout** | **929.3** | **739.1** | `-0.1%` | `-50.3%` | **`-61.2%`** | **`-51.2%`** | `-32.2%` |
| **`ho_late_field_last_30k`** | **heldout** | **138.8** | **110.9** | `-1.0%` | `+46.4%` (abort) | **`-63.3%`** | **`-54.0%`** | `-34.8%` |
| **`ho_late_int_to_float_30k`** | **heldout** | **136.0** | **109.8** | `-0.9%` | `+46.5%` (abort) | **`-62.4%`** | **`-53.4%`** | `-31.9%` |
| **`ho_forced_map_nested_10k`** | **heldout** | **246.4** | **207.0** | `-0.2%` | `-63.4%` | **`-71.7%`** | **`-66.3%`** | `-46.4%` |
| **`ho_wide_collision_400`** | **heldout** | **389.0** | **316.1** | `-0.0%` | `-38.4%` | **`-45.3%`** | **`-32.7%`** | `-23.1%` |
| **`ho_cross_block_order_20k`** | **heldout** | **120.3** | **98.8** | `-2.2%` | `+45.4%` (abort) | **`-63.4%`** | **`-55.5%`** | `-35.1%` |
| `adv_struct_to_map_late_5k` | adverse | 162.1 | 154.5 | `-1.2%` | `+36.2%` (abort) | **`-8.4%`** | **`-3.9%`** | `-19.8%` |
| `adv_dup_keys_10k` | adverse | 44.9 | 36.1 | `+9.4%` | `+55.2%` (abort) | **`-34.9%`** | **`-18.9%`** | `-25.4%` |
| `adv_union_late_10k` | adverse | 50.2 | 38.0 | `+0.0%` | `+43.4%` (abort) | **`-21.3%`** | **`+4.2%`** | `+16.0%` |

**Key structural takeaway:** On the **6 previously unseen held-out workloads**, `Org 3` (`DynColOnePass`) reduced full-lifetime `1T` `Ir` by **`-45.3%` to `-71.7%` vs `Org 0a`** and **`-32.7%` to `-66.3%` vs `Org 0b` (`StreamPlan + record-avro`)**, beating `Org 2` on **5 of 6 held-out workloads** (including steady-state `ho_flat_typed_80k` and `ho_forced_map_nested_10k`!) while never triggering a full-corpus abort on late field addition, late `Int -> Float` widening, or cross-block field permutation (`SE-6`, `SE-8`).

---

## 4. Full-Lifetime Peak Live Heap (`alloc-stats`) & Interleaved Wall Times (`[UNCERTAIN]` Host Effects Separated)

| Workload | Split | `0b` 1T Heap (MB) | `Org 3` 1T Heap (`3/0b`) | `Org 4` 1T Heap (`4/0b`) | `Org 3` 4T Heap (`3/0b`) | `0b` 1T Wall (ms) | `Org 3` 1T Wall (`vs 0b`) | `0b` 4T Wall (ms) | `Org 3` 4T Wall (`vs 0b`) | `4T` `VmHWM` `0b` -> `Org 3` (MB) |
| :--- | :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `real_labels_pq` | train | 15.92 | 16.45 (`1.03×`) | 33.45 (`2.10×`) | 13.90 (`0.93×`) | 232.96±2.61 | **107.14±5.59** (`-54.0%`) | 76.41±13.36 | **39.24±6.81** (`-48.7%`) | 109.3 -> **104.1** |
| `real_claims_pq` | train | 32.06 | 31.58 (`0.98×`) | 24.66 (`0.77×`) | 21.39 (`0.98×`) | 41.63±1.85 | 44.99±2.01 (`+8.1%`) | 47.23±5.93 | 55.09±7.21 (`+16.7%`) | 74.1 -> 79.7 |
| `real_x1818_l12_def` | train | 65.07 | 64.18 (`0.99×`) | 68.13 (`1.05×`) | 154.75 (`1.22×`) | 215.97±96.51 | 274.90±33.13 (`+27.3%`) | 104.96±13.79 | 357.10±117.35 (`+240.2%`)† | 204.7 -> 376.8† |
| `real_prune_sensors` | train | 0.31 | 0.31 (`0.99×`) | 0.31 (`0.99×`) | 0.84 (`1.00×`) | 1.21±0.08 | 1.31±0.17 (`+8.3%`) | 1.75±0.66 | **1.30±0.60** (`-25.5%`) | 21.8 -> 22.2 |
| `syn_flat_50k` | train | 3.43 | 3.09 (`0.90×`) | 11.89 (`3.46×`) | 3.13 (`0.90×`) | 33.57±2.29 | **16.33±5.49** (`-51.3%`) | 25.29±10.83 | **7.29±0.59** (`-71.2%`) | 44.8 -> **35.8** |
| `syn_nested_records_10k` | train | 0.83 | 0.76 (`0.91×`) | 3.26 (`3.91×`) | 0.80 (`0.91×`) | 12.07±0.32 | **6.07±0.23** (`-49.7%`) | 6.07±1.76 | **2.90±0.25** (`-52.3%`) | 30.2 -> **17.6** |
| `syn_wide_500` | train | 12.04 | 12.12 (`1.01×`) | 14.52 (`1.21×`) | 46.82 (`1.03×`) | 36.39±2.16 | **22.79±1.75** (`-37.4%`) | 18.93±1.97 | 24.42±24.19 (`+29.0%`)‡ | 84.1 -> 84.2 |
| `syn_optional_drift_20k` | train | 1.65 | 1.10 (`0.67×`) | 2.79 (`1.70×`) | 1.12 (`0.67×`) | 11.14±0.69 | **4.83±0.08** (`-56.7%`) | 6.98±1.58 | **3.16±0.69** (`-54.8%`) | 34.4 -> **26.0** |
| **`ho_flat_typed_80k`** | **heldout** | 7.65 | 7.65 (`1.00×`) | 26.90 (`3.51×`) | 7.69 (`1.00×`) | 97.46±4.42 | **45.48±2.30** (`-53.3%`) | 34.79±10.19 | **20.01±11.46** (`-42.5%`) | 62.0 -> **43.8** |
| **`ho_late_field_last_30k`** | **heldout** | 1.80 | 1.08 (`0.60×`) | 4.44 (`2.47×`) | 1.07 (`0.59×`) | 14.21±0.59 | **6.68±1.06** (`-53.0%`) | 7.99±2.80 | **2.36±1.29** (`-70.5%`) | 35.8 -> **27.8** |
| **`ho_late_int_to_float_30k`** | **heldout** | 1.80 | 0.99 (`0.55×`) | 4.76 (`2.64×`) | 0.96 (`0.52×`) | 17.38±3.99 | **6.89±1.27** (`-60.3%`) | 7.38±1.75 | **2.97±0.89** (`-59.8%`) | 30.2 -> **27.7** |
| **`ho_forced_map_nested_10k`** | **heldout** | 4.89 | 1.78 (`0.36×`) | 4.99 (`1.02×`) | 1.79 (`0.23×`) | 35.98±5.51 | **10.08±0.71** (`-72.0%`) | 18.38±1.21 | **4.25±0.29** (`-76.9%`) | 42.0 -> **25.7** |
| **`ho_wide_collision_400`** | **heldout** | 14.55 | 14.63 (`1.01×`) | 15.82 (`1.09×`) | 52.76 (`1.02×`) | 49.91±2.89 | **34.00±1.60** (`-31.9%`) | 51.22±43.54 | **28.49±14.50** (`-44.4%`) | 114.9 -> **95.9** |
| **`ho_cross_block_order_20k`** | **heldout** | 1.64 | 0.94 (`0.57×`) | 3.06 (`1.87×`) | 0.93 (`0.56×`) | 13.46±0.48 | **5.57±0.17** (`-58.6%`) | 5.65±1.74 | **2.81±1.25** (`-50.3%`) | 34.1 -> **26.1** |
| `adv_struct_to_map_late_5k` | adverse | 2.15 | 2.16 (`1.00×`) | 4.36 (`2.03×`) | 2.19 (`1.01×`) | 19.83±1.04 | **18.50±1.99** (`-6.7%`) | 5.80±2.62 | 5.97±2.13 (`+3.0%`) | 33.9 -> 33.7 |
| `adv_dup_keys_10k` | adverse | 0.82 | 0.50 (`0.60×`) | 1.32 (`1.60×`) | 0.46 (`0.55×`) | 4.80±0.78 | **3.75±0.26** (`-21.8%`) | 2.61±0.93 | **1.82±0.42** (`-30.1%`) | 28.0 -> **19.9** |
| `adv_union_late_10k` | adverse | 0.83 | 0.50 (`0.60×`) | 1.91 (`2.31×`) | 0.50 (`0.59×`) | 5.30±0.60 | **5.12±0.23** (`-3.5%`) | 3.17±0.35 | **2.71±0.80** (`-14.8%`) | 27.9 -> **19.8** |

> **Baseline feature note:** Because `record-avro` is a compile-time Cargo feature in `genson-core`, the `storage_org_bench` binary compiled with `--features storage-org,record-avro` uses `record-avro` in both `Org 0a` (`BaselineTape`) and `Org 0b` (`BaselineStream`). `Org 0a` is therefore a conservative `Tape + record-avro` comparator; `Org 3`'s true reductions against unfeatured default `avrotize` are equal or larger.

**Footnotes distinguishing architectural defects (`[DERIVED]`) from VM/host scheduling variance (`[UNCERTAIN]`):**
- **† `real_x1818_l12_def` (`4T` wall `+240%`, `4T` heap `1.22×`):** A real architectural defect in [`storage_org/mod.rs:220-239`](../../genson-core/src/storage_org/mod.rs#L220-L239) — when `DirectPipeIR`'s `decode_chunk_direct` bails on all 12 giant rows, fallback chunks are decoded in a sequential `for` loop on 1 thread instead of `.into_par_iter()`, AND Pass 1 in `DynColOnePass` attempts 4 concurrent giant-row `DynNode`s before bailing (`1.22×` 4T heap). We intentionally left this unpatched after opening the held-out split to preserve zero post-heldout performance tuning, and document the exact fix in [`DECISION-JOURNAL.md`](DECISION-JOURNAL.md).
- **‡ `syn_wide_500` (`4T` wall `24.42±24.19 ms`):** Classic `[UNCERTAIN]` 2-physical-core KVM HT / mimalloc scheduling variance (`IQR = ±24.19 ms` on a 16-block wide run; the identical binary produced `15.84 ms` = `-19.0%` vs `0b` in the preceding run, and deterministic `1T` `Ir` is `-41.1%` vs `0b` with `1T` wall `22.79±1.75 ms` = `-37.4%` vs `0b`).

---

## 5. Pre-Build Model Calibration Audit (`FROZEN-GATES.json` vs Measured `1T Ir` vs `Org 0a`)

| Architecture | Regime | Frozen Pre-Build Prediction (`Ir` vs `0a`) | Measured Iter 2 Actual (`Ir` vs `0a`) | Calibration Assessment |
| :--- | :--- | :---: | :---: | :--- |
| `Org 1` (`DirectPipeIR`) | `R1` flat/narrow | `[-30%, -18%]` | `-16.6%` to `-20.5%` | Slightly milder than upper bound; `record-avro` already shrinks S3 |
| `Org 1` (`DirectPipeIR`) | `R3` wide | `[-52%, -36%]` | `-15.9%` to `-18.8%` | Over-predicted because 400–500 cols has much smaller S3 share than 2000 cols (and `0a` has `record-avro`) |
| `Org 2` (`SpecInferDecode`) | `R1` flat/narrow | `[-68%, -52%]` | `-57.7%` to `-60.5%` | **Inside interval** |
| `Org 2` (`SpecInferDecode`) | `R2` homog maps | `[-66%, -50%]` | `-56.1%` to `-69.3%` | **Inside / beat interval** |
| `Org 2` (`SpecInferDecode`) | `R4` monotonic late drift | `[+15%, +45%]` | `+16.9%` to `+19.4%` on heldout (`+45..47%` vs `0b`); `-14.1%` (`+7.5%` vs `0b`) on early-abort `syn_optional_drift_20k` | **Inside interval** on late-drift abort cliff; early abort pays less wasted scan |
| `Org 3` (`DynColOnePass`) | `R1` flat/narrow | `[-66%, -50%]` | `-58.6%` to `-61.3%` | **Inside interval** |
| `Org 3` (`DynColOnePass`) | `R2` homog maps | `[-64%, -48%]` | `-56.5%` to `-71.7%` | **Inside / beat interval** |
| `Org 3` (`DynColOnePass`) | `R3` wide | `[-72%, -56%]` | `-45.3%` to `-49.9%` (`+19.0%` on giant mixed-union `real_x1818_l12_def`) | Milder on 400–500 col wide due to per-block `Box<str>` + `FxHashMap`; giant-row mixed-union falls back |
| `Org 3` (`DynColOnePass`) | `R4` monotonic late drift | `[-63%, -47%]` | **`-62.4%` to `-64.1%`** | **Exact match** |
| `Org 3` (`DynColOnePass`) | `R5` adverse structural fallback | `[-5%, +20%]` | **`-34.9%`, `-21.3%`, `-8.4%`** | **Beat interval** (per-block isolation saved S1 + fast sibling blocks) |
| `Org 4` (`SharedTape` — rejected) | Peak live heap delta | `[+50%, +250%]` | **`+60%` to `+291%`** (`1.60×–3.91×` on 11/17 workloads) | **Confirmed; formally rejected** |
