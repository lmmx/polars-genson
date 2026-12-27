# Constructor-First Lower-Bound Ladder (`L0..L4`) & Go/Stop Decisions

All measurements collected **before** wiring or evaluating end-to-end consumers, strictly on the
5 training corpora (`cal_c0_claims_infer`, `cal_c0_labels_infer`, `cal_c0_aliases_infer`,
`cal_syn_wide_infer`, `cal_syn_narrow_infer`). Full raw outputs:
[`results/constructor_ladder.tsv`](results/constructor_ladder.tsv) and
[`results/constructor_ladder.json`](results/constructor_ladder.json).

## 1. The Constructor Ladder (Zero `unsafe`)

| Level | Arm | Definition |
|---|---|---|
| `L0` | `L0_lex_noop` | `tape::read` → `NoopSink` (anti-DCE token/byte checksum, 0 heap allocs) |
| `L1` | `L1_lex_key_intern` | `tape::read` → `FlatKeyInternSink` (semantic lower bound from `constructor_must_distinguish_key_sets`) |
| `L2` | `L2_ctor_in_place_summary` | `tape::read` → `InPlaceSummarySink` (block-local 12-byte `SumNode` + `FlatKeys` + `u64`/epoch `required` + hoisted cursor stack) |
| `L3` | `L3_ctor_flat_rowstates` | `tape::read` → `FlatRowStatesSink` (arena-packed row-state hash-consing, no `Box<str>`/`Obj::clone()`/`Vec<u8>`) |
| `L4` | `L4_ctor_shipped_rowstates` | Unmodified shipped `RowStates::row` (`rows` constructor only) |

> **Constructor-first catch before building consumers:** The initial `L2` draft allocated
> `Vec::with_capacity(16)` for the cursor stack on every row (`100,070` allocs / `73.27 MB` on
> `cal_syn_narrow_infer`, `10,220` allocs on `cal_c0_labels_infer`). Hoisting `stack` onto
> `SummaryArena` cut `cal_syn_narrow_infer` to **`52` allocs (`0.02 MB`)** and `cal_c0_labels_infer`
> to **`204` allocs (`0.32 MB`)**.

## 2. Measured Constructor Results (5 Training Corpora)

| Workload (cg slice / full) | Arm | `cg Ir` | `cg DLm` | Allocs (1T) | Alloc MB | 1T ms | 4T ms | `L - L1` 1T (ms) | `Δ` Allocs vs `L4` | `Δ` 1T vs `L4` |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| **`cal_c0_claims_infer`** (20 / 10,000, 357.5 MB) | `L0` | 59,751,199 | 10 | 0 | 0.00 | 634.18 | 189.13 | — | -100.0% | -67.5% |
| | `L1` | 95,139,383 | 11,110 | 180 | 3.02 | 1,114.13 | 378.52 | 0.00 | -100.0% | -42.9% |
| | **`L2`** | **132,133,212** | 30,516 | **197,068** | **59.16** | **1,718.88** | **527.22** | **+604.75** | **-91.55%** | **-11.96%** |
| | `L3` | 131,435,056 | 17,974 | 876,385 | 102.03 | 1,760.97 | 569.43 | +646.84 | -62.42% | -9.80% |
| | `L4` | 133,939,809 | 22,867 | 2,331,772 | 193.95 | 1,952.33 | 657.15 | +838.20 | 0.00% | 0.00% |
| **`cal_c0_labels_infer`** (20 / 10,000, 12.6 MB) | `L0` | 1,273,897 | 3 | 0 | 0.00 | 26.72 | 10.81 | — | -100.0% | -82.6% |
| | `L1` | 2,215,063 | 214 | 99 | 0.12 | 47.43 | 17.92 | 0.00 | -100.0% | -69.0% |
| | **`L2`** | **3,061,548** | **781** | **204** | **0.32** | **55.88** | **24.32** | **+8.45** | **-99.95%** | **-63.53%** |
| | `L3` | 3,158,883 | 1,032 | 60,054 | 27.84 | 72.50 | 27.96 | +25.07 | -84.85% | -52.68% |
| | `L4` | 5,956,353 | 3,836 | 396,460 | 95.89 | 153.21 | 55.84 | +105.78 | 0.00% | 0.00% |
| **`cal_c0_aliases_infer`** (20 / 10,000, 4.1 MB) | `L0` | 597,455 | 4 | 0 | 0.00 | 9.46 | 7.45 | — | -100.0% | -76.8% |
| | `L1` | 824,419 | 94 | 89 | 0.09 | 12.28 | 5.46 | 0.00 | -100.0% | -69.9% |
| | **`L2`** | **1,226,480** | **444** | **186** | **0.26** | **16.63** | **8.72** | **+4.35** | **-99.93%** | **-59.20%** |
| | `L3` | 1,269,798 | 447 | 42,814 | 8.91 | 24.20 | 11.83 | +11.92 | -84.29% | -40.63% |
| | `L4` | 2,074,909 | 1,303 | 272,495 | 21.37 | 40.76 | 14.92 | +28.48 | 0.00% | 0.00% |
| **`cal_syn_wide_infer`** (200 / 2,000, 3.8 MB) | `L0` | 5,839,476 | 4 | 0 | 0.00 | 7.58 | 3.05 | — | -100.0% | -78.3% |
| | `L1` | 9,896,989 | 98 | 64 | 0.03 | 15.46 | 6.04 | 0.00 | -100.0% | -55.7% |
| | **`L2`** | **14,266,368** | **233** | **168** | **0.08** | **21.95** | **9.44** | **+6.49** | **-99.66%** | **-37.05%** |
| | `L3` | 15,942,976 | 6,749 | 6,382 | 7.06 | 24.78 | 7.53 | +9.32 | -87.10% | -28.94% |
| | `L4` | 20,060,665 | 3,887 | 49,470 | 33.32 | 34.87 | 13.63 | +19.41 | 0.00% | 0.00% |
| **`cal_syn_narrow_infer`** (2,000 / 100,000, 9.9 MB) | `L0` | 4,920,149 | 4 | 0 | 0.00 | 32.04 | 10.48 | — | -100.0% | -47.3% |
| | `L1` | 6,295,733 | 22 | 28 | 0.01 | 42.62 | 15.92 | 0.00 | -100.0% | -29.9% |
| | **`L2`** | **8,939,460** | **34** | **52** | **0.02** | **58.08** | **20.21** | **+15.46** | **-99.58%** | **-4.41%** |
| | `L3` | 8,926,224 | 172 | 260 | 0.06 | 58.58 | 27.17 | +15.96 | -78.76% | -3.59% |
| | `L4` | 8,667,850 | 275 | 1,224 | 0.07 | 60.76 | 22.37 | +18.14 | 0.00% | 0.00% |

## 3. Structural Takeaways & Gap Analysis

1. **Semantic lower bound dominates `claims` CPU:** On `cal_c0_claims_infer` (10k rows, 357.5 MB),
   pure `tape::read` lexing (`L0`) takes `634.18 ms` (1T) and adding exact key discovery/interning
   (`L1`) takes `1,114.13 ms` (**57.1%** of shipped `L4` constructor time). Any exact constructor
   must cross `L1` per `Genson.InPlaceMerge.constructor_must_distinguish_key_sets`.
2. **`L2` (`InPlaceSummarySink`) approaches the `L1` lower bound on map-heavy corpora:**
   - `cal_c0_labels_infer`: `L2 - L1 = +8.45 ms` (vs `L4 - L1 = +105.78 ms`, **12.5×** lower overhead!)
   - `cal_c0_aliases_infer`: `L2 - L1 = +4.35 ms` (vs `L4 - L1 = +28.48 ms`, **6.5×** lower overhead!)
   - `cal_syn_wide_infer`: `L2 - L1 = +6.49 ms` (vs `L4 - L1 = +19.41 ms`, **3.0×** lower overhead!)
3. **`L2` beats `L3` (`FlatRowStates`) and `L4` (`RowStates`) across 5/5 training corpora:**
   - **5/5** wins on `allocs_1t` (`-91.55%` to `-99.95%` vs `L4`; `-77.5%` to `-99.7%` vs `L3`)
   - **5/5** wins on `alloc_MB_1t` (`-69.5%` to `-99.76%` vs `L4`)
   - **5/5** wins on `wall_1t_ms` (`1.05×` to `2.74×` faster than `L4`)
   - **5/5** wins on `wall_4t_ms` vs `L4` (`1.11×` to `2.30×` faster) and **4/5** vs `L3`
4. **Remaining `L2` allocs on `claims` (`197,068` allocs, `59.16 MB`):** Driven by per-`SumObj`
   `props: Vec<(KeyId, NodeId)>` and `wide_index` maps on deeply nested heterogeneous Wikidata
   claims — still **11.8×** fewer allocations than `L4` (`2,331,772`).

## 4. Explicit Phase 2 Go/Stop Decisions

- **`S1` (`in-place-summary`, `SummaryArena` seq block merge + direct `Dag`)** → **GO (Primary Candidate)**
- **`S1+P` (`in-place-summary` + parallel pairwise block tree merge)** → **GO (Composition Ablation)**
- **`S2` (`FlatRowStates` + direct `SummaryArena -> Dag`)** → **KEEP as competing peer arm** in `merge_bench` (lost `5/5` on allocs and `5/5` on 1T time at constructor level, still worth checking end-to-end on `claims` where hash-consing compresses repeated subtrees before merge).
- **`S3` (`surgical-alloc-fix` baseline control)** → **KEEP as minimal control** in `merge_bench`.
- **`S4a` (`per-row-tree-merge` negative control)** → **STOP for production / KEEP as negative control** (refuted formally by `Genson.InPlaceMerge.per_row_tree_merge_more_work_than_block_fold`).
