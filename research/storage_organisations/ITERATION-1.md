# Iteration 1 Screening Report (`CP2`)

**Scope:** Initial implementation and VM screening of all 4 competing cross-stage storage organisations (`Org 1..Org 4`) against both shipped comparators (`Org 0a: BaselineTape`, `Org 0b: BaselineStream + record-avro`), evaluated strictly on the **8 `train` + 3 `adverse` workloads**. The **6 `heldout` workloads remain completely unopened** until Iteration 2.

**Receipts:** [`data/iter1_results.json`](data/iter1_results.json)
**Frozen gates SHA-256:** `ee5ea08249c487fd54df96fa2b6146e1242faf9e49fc20c28183ebc8f35d9136` (verified unchanged from `CP1`)
**Host:** Linux x86_64 KVM, 4 vCPUs (2 physical cores, Intel Xeon @ 2.00 GHz), 15 GiB RAM, `rustc 1.100.0`, `valgrind-3.22.0`, `mimalloc`.

---

## 1. Parity Verification (`Gate G0`)

| Suite | Result |
| :--- | :--- |
| `cargo test -p genson-core --lib` (default features) | **PASS** (`99 passed, 0 failed, 2 ignored`) |
| `storage_org_parity::separating_examples_exact_parity_all_orgs` (`SE-1..SE-8`, all 6 orgs) | **PASS** |
| `storage_org_parity::real_fixtures_and_pruning_parity` (all 6 orgs) | **PASS** |
| `storage_org_parity::differential_fuzz_1200_corpora` (1,200 randomized corpora × 6 orgs) | **PASS** |
| `storage_org_bench --mode verify` on all 11 `train + adverse` workloads at `1T` and `4T` | **PASS** (11/11 × 6 orgs × 2 thread counts) |

### Semantic subtlety uncovered by differential fuzzing (`anyOf` container-null lattice)
Differential testing against shipped `genson_rs::SchemaNode::to_dag` + `avrotize` exposed an exact ordering invariant between `SE-2` (missing key) and `SE-3` (explicit JSON `null`):
- Scalars (`Bool`, `Int`, `Float`, `String`) and **empty objects `{}`** produce single-keyword `{"type": ...}` strategies, which `SchemaNode::to_dag` merges into `{"type": ["null", T]}` -> Avro `["null", T]`.
- **Non-empty containers** (`Object` with `properties` or `additionalProperties`, and `Array`) produce multi-keyword schemas, which `SchemaNode::to_dag` always emits as `{"anyOf": [<container>, {"type": "null"}]}` (non-scalar first, scalar `null` second regardless of observation order) -> Avro `[<container>, "null"]`.
- Distinguishing `NullFirst` (absent field or scalar/empty-object `null`) from `NullSecond` (explicit `null` on a non-empty container) in `DirectPipeIR`, `SpecInferDecode`, `DynColOnePass`, and `SharedTape` achieved **100% byte-for-byte parity** across all Avro schemas, Arrow `Fields`, `StructArray` buffers/null bitmaps, and pruned-value maps.

---

## 2. Deterministic Work: `1T` Callgrind `Ir` (`[DERIVED]` vs `[MODEL]`)

All measurements bracket the full cold-pipe lifetime (`S1..S4` + explicit output drop + `rayon::broadcast(|_| {})` teardown drain) inside `#[inline(never)] fn measured_window`.

| Workload | Split | `0a` (M Ir) | `0b` (M Ir) | `Org 1` vs `0b` | `Org 2` vs `0b` | `Org 3` vs `0b` | `Org 4` vs `0b` |
| :--- | :--- | ---: | ---: | ---: | ---: | ---: | ---: |
| `real_labels_pq` | train | 1,692.8 | 1,493.3 | `+0.5%` | **`-50.2%`** | **`-40.3%`** | `-28.6%` |
| `real_claims_pq` | train | 213.6 | 209.1 | `+8.9%` | `+8.9%` | `+8.9%` | `-18.8%` |
| `real_x1818_l12_def` | train | 1,132.5 | 1,081.0 | `+12.0%` | `+12.0%` | `+187.9%` | `+51.0%` |
| `real_prune_sensors` | train | 7.0 | 7.2 | `+2.0%` | `+2.0%` | `+166.9%` | `+2.0%` |
| `syn_flat_50k` | train | 313.7 | 261.9 | `-0.1%` | **`-49.4%`** | **`-32.1%`** | `-20.1%` |
| `syn_nested_records_10k` | train | 108.4 | 86.1 | `+1.2%` | **`-49.8%`** | `-9.2%` | `-13.8%` |
| `syn_wide_500` | train | 312.1 | 265.3 | `-1.0%` | **`-46.4%`** | `-19.7%` | `-15.2%` |
| `syn_optional_drift_20k` | train | 101.8 | 81.4 | `-2.0%` | `+7.5%` (abort) | **`-38.3%`** | `-22.6%` |
| `adv_struct_to_map_late_5k` | adverse | 162.1 | 154.6 | `-1.2%` | `+36.3%` | `+28.7%` | `-15.8%` |
| `adv_dup_keys_10k` | adverse | 44.9 | 36.1 | `+9.4%` | `+55.2%` | `+75.3%` | `-7.1%` |
| `adv_union_late_10k` | adverse | 50.2 | 38.0 | `+0.2%` | `+43.6%` | `+91.9%` | `+53.7%` |

---

## 3. Full-Lifetime Heap & Allocation Counts (`alloc-stats`)

### Peak live heap (`MB`) at `1T` and `4T` (`Gate G3`: `<= 1.05×` baseline; `Gate G4` `Org 4` bloat `>= +40%`)

> **Baseline feature note:** Because `record-avro` is a compile-time Cargo feature in `genson-core`, the single `storage_org_bench` binary compiled with `--features storage-org,record-avro` uses `record-avro` in both `Org 0a` (`BaselineTape`) and `Org 0b` (`BaselineStream`). `Org 0a` is therefore a conservative `Tape + record-avro` comparator (faster than default `avrotize` on wide schemas); `Org 3`'s gains vs default `avrotize` are equal or larger.

| Workload | `0b` 1T | `Org 2` 1T | `Org 3` 1T (`3/0b`) | `Org 4` 1T (`4/0b`) | `0b` 4T | `Org 3` 4T (`3/0b`) | `Org 4` 4T (`4/0b`) |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `real_labels_pq` | 15.92 | 15.84 | 16.45 (`1.03×`) | **33.45 (`2.10×`)** | 14.99 | 13.90 (`0.93×`) | **34.66 (`2.31×`)** |
| `real_claims_pq` | 32.06 | 31.58 | 31.58 (`0.98×`) | 24.66 (`0.77×`) | 21.87 | 21.39 (`0.98×`) | **28.10 (`1.28×`)** |
| `real_x1818_l12_def` | 65.07 | 64.18 | 74.96 (`1.15×`) | 68.13 (`1.05×`) | 126.58 | 141.72 (`1.12×`) | 129.63 (`1.02×`) |
| `syn_flat_50k` | 3.43 | 3.09 | 3.09 (`0.90×`) | **11.89 (`3.46×`)** | 3.46 | 3.13 (`0.90×`) | **11.71 (`3.39×`)** |
| `syn_nested_records_10k` | 0.83 | 0.76 | 0.76 (`0.91×`) | **3.26 (`3.91×`)** | 0.88 | 0.79 (`0.90×`) | **3.25 (`3.70×`)** |
| `syn_wide_500` | 12.04 | 11.91 | 12.14 (`1.01×`) | 14.52 (`1.21×`) | 45.76 | 46.59 (`1.02×`) | 47.86 (`1.05×`) |
| `syn_optional_drift_20k` | 1.65 | 1.65 | 1.10 (`0.67×`) | **2.79 (`1.70×`)** | 1.68 | 1.12 (`0.67×`) | **2.77 (`1.65×`)** |
| `adv_struct_to_map_late_5k` | 2.15 | 2.18 | 2.16 (`1.01×`) | **4.36 (`2.03×`)** | 2.18 | 2.19 (`1.01×`) | **4.40 (`2.02×`)** |
| `adv_dup_keys_10k` | 0.82 | 0.83 | 0.38 (`0.46×`) | **1.32 (`1.60×`)** | 0.85 | 0.39 (`0.46×`) | **1.27 (`1.51×`)** |
| `adv_union_late_10k` | 0.83 | 0.83 | 0.44 (`0.54×`) | **1.91 (`2.31×`)** | 0.85 | 0.50 (`0.59×`) | **1.91 (`2.25×`)** |

### Total allocation count at `1T` (diagnosing `Org 3` Iter 1 overhead)

| Workload | `0b` | `Org 1` | `Org 2` | `Org 3` (Iter 1) | `Org 4` |
| :--- | ---: | ---: | ---: | ---: | ---: |
| `real_labels_pq` | 132,797 | 132,664 | **6,813** | 33,700 | 344,672 |
| `real_x1818_l12_def` | 277,484 | 308,494 | 308,494 | **1,716,739** | 674,014 |
| `syn_flat_50k` | 849 | 747 | **725** | 816 | 50,419 |
| `syn_nested_records_10k` | 1,729 | 1,508 | **1,371** | **91,385** | 30,681 |
| `syn_wide_500` | 26,860 | 21,279 | 22,295 | 42,841 | 23,347 |
| `syn_optional_drift_20k` | 1,118 | 984 | 1,535 | **761** | 20,447 |
| `adv_dup_keys_10k` | 673 | 653 | 1,181 | **60,921** | 10,367 |

---

## 4. Interleaved Full-Lifetime Wall Times & `VmHWM` (`[UNCERTAIN]` host/scheduling effects separated)

Each `(workload, org, threads)` cell ran `3` interleaved fresh processes in balanced forward/reverse org order × `3` rounds (`9` full-lifetime samples per cell, median ± IQR).

| Workload | `0a` 1T (ms) | `0b` 1T (ms) | `Org 2` 1T | `Org 3` 1T | `0b` 4T (ms) | `Org 2` 4T | `Org 3` 4T | `Org 4` 4T |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `real_labels_pq` | 270.6±10.9 | 237.9±5.1 | **105.2±2.9** (-55.8%) | **135.6±14.2** (-43.0%) | 74.1±1.8 | **32.6±7.3** (-55.9%) | **41.2±7.1** (-44.4%) | 62.0±12.9 |
| `real_claims_pq` | 46.1±3.1 | 41.1±0.8 | 45.3±3.0 (+10.3%) | 45.7±1.0 (+11.2%) | 39.7±7.6 | 44.9±4.2 (+13.1%) | 46.5±4.8 (+17.2%) | 37.9±11.1 |
| `real_x1818_l12_def` | 225.4±81.3 | 225.1±36.9 | 247.9±10.3 (+10.1%) | 647.7±16.1 (+187.8%) | 106.1±14.9 | 304.3±83.7 (+186.7%) | 500.2±39.6 (+371.3%) | 381.8±225.4 |
| `real_prune_sensors` | 1.11±0.06 | 1.20±0.83 | 1.28±0.09 | 3.59±0.43 | 1.36±0.25 | 1.31±0.35 | 2.05±0.33 | 1.01±0.47 |
| `syn_flat_50k` | 41.5±1.5 | 35.4±1.9 | **16.0±0.9** (-54.7%) | **23.9±1.9** (-32.6%) | 15.4±3.7 | **5.7±2.1** (-62.8%) | **6.8±1.2** (-55.8%) | 8.7±1.2 |
| `syn_nested_records_10k` | 15.7±1.6 | 12.9±0.6 | **6.1±0.1** (-52.4%) | 12.2±4.5 (-5.8%) | 6.1±1.0 | **3.0±0.9** (-50.6%) | 5.1±1.5 (-17.2%) | 4.6±1.8 |
| `syn_wide_500` | 41.9±1.4 | 37.8±1.5 | **21.5±1.2** (-43.0%) | 32.4±0.8 (-14.3%) | 18.9±2.7 | **11.0±0.7** (-42.2%) | 20.4±4.5 (+7.8%) | 34.5±18.5 |
| `syn_optional_drift_20k` | 14.0±2.2 | 11.8±0.5 | 12.2±1.8 (+4.0%) | **7.1±0.6** (-39.5%) | 6.0±0.4 | 5.5±1.7 (-9.3%) | **2.9±0.8** (-52.1%) | 3.3±1.3 |
| `adv_struct_to_map_late_5k` | 21.4±2.5 | 20.5±1.5 | 26.6±2.5 (+29.8%) | 25.2±1.9 (+23.3%) | 6.3±2.6 | 8.2±1.2 (+29.0%) | 8.0±0.8 (+25.6%) | 5.3±0.9 |
| `adv_dup_keys_10k` | 6.0±0.5 | 5.5±2.2 | 7.3±0.8 (+34.3%) | 9.7±0.4 (+77.0%) | 3.1±0.5 | 3.9±0.9 (+24.2%) | 3.9±1.2 (+27.2%) | 2.2±0.8 |
| `adv_union_late_10k` | 7.0±0.7 | 5.2±0.4 | 8.9±1.6 (+71.1%) | 11.2±0.7 (+114.2%) | 2.6±0.7 | 5.2±0.3 (+100.4%) | 4.1±0.8 (+59.5%) | 5.7±0.8 |

**Explicit `[UNCERTAIN]` VM/host attribution:**
- On `real_x1818_l12_def` (`4T`), `Org 0b` has IQR `±14.9 ms` while `Org 1`/`Org 2`/`Org 4` show huge IQR (`±83–225 ms`) and `1.12×` higher `Ir` but `~2.9×` higher `4T` wall — indicating a **real architectural parallelism/fallback defect in `Org 1`** (investigated below) compounded by 2-physical-core KVM HT contention and mimalloc `> 335 KB` purge overhead (`CFAR v2.4`).
- On Regime-3 workloads (`real_labels_pq`, `syn_flat_50k`, `syn_optional_drift_20k`), `4T` wall reductions (`-44%` to `-63%`) closely track deterministic `1T` `Ir` reductions (`-32%` to `-50%`), confirming genuine cross-stage work elimination (`1` JSON lex pass instead of `2`) rather than allocator noise.

---

## 5. Decisions & Callgrind-Backed Root Causes for Iteration 2

### 5.1 Formal Rejection of `Org 4 (SharedTape)` (Preserved Control)
**Status:** **REJECTED** (kept intact in `genson-core/src/storage_org/shared_tape.rs` with full receipts).
- **Primary failure (`Gate G3` / confirmed `Gate G4` bloat):** Peak live heap is `2.10×–3.91×` `Org 0b` (`real_labels_pq`: `2.31×`, `syn_flat_50k`: `3.39×`, `syn_nested_records_10k`: `3.91×`, `syn_optional_drift_20k`: `1.70×`, `adv_union_late_10k`: `2.31×`), directly confirming the `STORAGE-EFFECTS.md` prediction that retaining a flat `Vec<Tok>` slab across `S1 -> S4` violates `Q_5`'s live-footprint bound (`<= 1.05×`).
- **Secondary failure (`Dominance`):** Strictly dominated by `Org 2` and `Org 3` on `Ir`, `allocs`, `peak_live_bytes`, and `4T` wall across steady-state and drift workloads (`syn_wide_500` `4T` regresses `+82%` vs `Org 0b`).
- **Honest nuance recorded:** On `real_claims_pq` (`-18.8% Ir`) and `adv_struct_to_map_late_5k` (`-15.8% Ir`), retaining tokens saved a second lex pass where `Org 2`/`Org 3` fell back — confirming the exit-conditioned tradeoff in `STORAGE-EFFECTS.md`, while still failing `G3` (`2.03×` heap on `adv_struct_to_map_late_5k`).

### 5.2 Exact Iteration 1 Root Causes Identified by `callgrind_annotate` (Targets for Iteration 2)

1. **`Org 3` (`DynColOnePass`) per-field `MapHint` cloning & hash probing (`dyn_col.rs`):**
   - `callgrind_annotate --inclusive=no` attributes `~13–15%` of total `Ir` on `syn_flat_50k`, `syn_wide_500`, and `real_labels_pq`, and **`91,385` vs `1,371` allocs (`67×`)** on `syn_nested_records_10k`, to `MapHint::child_for_field`, `MapHint::clone`, `HashMap<Box<str>, MapHint>::get`, and `drop_glue::<MapHint>` executing on every field and every map entry!
   - **Fix:** Pass `hint: Option<&MapHint>` by immutable reference (zero clones, zero drops, zero allocs), skip lookup completely when `hint.is_none()`, and reuse a per-block `seen_hi: Vec<u64>` scratch buffer so wide objects (`> 64` fields, e.g. `syn_wide_500`) perform zero per-row `Vec<u64>` allocations.

2. **`Org 3` (`DynColOnePass`) uninterned row-by-row fallback (`infer_block_fallback_builder` in `dyn_col.rs`):**
   - On `real_x1818_l12_def` (`+187.9% Ir`, `1.72M` allocs), `real_prune_sensors` (`+166.9% Ir`), `adv_dup_keys_10k` (`+75.3% Ir`, `60.9k` allocs), and `adv_union_late_10k` (`+91.9% Ir`), `callgrind_annotate` shows **`77.3%` of total `Ir` (`2.41B Ir`)** inside `ObjectStrategy::add_object` because `infer_block_fallback_builder` copied each row (`s.as_bytes().to_vec()`) and ran uninterned `build_json_schema_into` row-by-row instead of `genson_core`'s interned `infer_to_rewritten_dag` / `RowStates`!
   - **Fix:**
     - Bail immediately to `Org 1` (`DirectPipeIR`) before block ingestion when `!prune.is_empty()` or `rows.len() < 16` (or when the 8-row probe itself detects a multi-type union / unsupported schema).
     - When `blocks_fast == 0`, skip `infer_block_fallback_builder` completely and delegate directly to `Org 1`'s interned `infer_to_rewritten_dag` (eliminating double work on `adv_struct_to_map_late_5k` and `adv_union_late_10k`!).
     - When `0 < blocks_fast < blocks_total` (partial fallback like `adv_dup_keys_10k` with `15/16` fast blocks), infer ONLY the failed block(s) using `genson_core`'s fast interned path instead of row-by-row `to_vec()` + `simd-json`!

3. **`Org 1` (`DirectPipeIR`) `real_x1818_l12_def` `4T` regression (`310 ms` vs `106 ms` in `Org 0b`, `+12% Ir` at `1T`):**
   - `callgrind_annotate` on `real_x1818_l12_def__org1` shows `DirectPipeIR` falling back through `values_to_struct_array` AFTER `compile_from_dag` / `decode_chunk_direct` work (and triggering `4T` contention on 12 giant rows). Investigating `direct_pipe.rs` chunking & fallback routing in Iteration 2 will bring `Org 1`, `Org 2`, and `Org 3` back to `<= 1.00×` `Org 0b` on `real_x1818_l12_def` and `real_claims_pq` (fixing Gate `G3`!).

4. **Closing the `Org 2` vs `Org 3` steady-state gap (`132.6M` vs `177.8M` on `syn_flat_50k`, `743.3M` vs `892.1M` on `real_labels_pq`):**
   - `Org 2` (`SpecInferDecode`) proved the single-pass ceiling (`-49.4%` to `-50.2% Ir` vs `Org 0b`, `-55.9%` to `-62.8%` `4T` wall!), while `Org 3` (`DynColOnePass`) proved single-pass immunity to schema drift (`-38.3% Ir` / `-52.1%` `4T` wall on `syn_optional_drift_20k`, `15/16` fast blocks on `adv_dup_keys_10k`).
   - In Iteration 2, eliminating `MapHint` cloning, per-row `seen_hi` allocation, redundant `pad()` dispatch, and slow fallback in `Org 3` — plus optionally promoting `Org 3`'s steady-state leaf ingestion — targets bringing `Org 3` within striking distance of `Org 2`'s `-46%..-50% Ir` on steady-state workloads while preserving `Org 3`'s drift and adverse-case advantages!
