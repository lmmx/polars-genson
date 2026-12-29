# Iteration 1: 2x2 Factorial Ablation of Competing Typed-DAG Designs (`R1`, `R2`, `U1`)

## 1. Competing Designs Implemented & Preserved

Four opt-in feature configurations (`default = []`, zero `unsafe`, `0` bytes diff on `genson-core/src/schema/record_avro.rs`, `DirectSlot` untouched, `Cargo.lock` untouched) were implemented and priced in a full 2×2 factorial design against `base` (`master@ae35c7a`) and `c1` (`compile-typed-dag`):

| Variant | Feature flags | Representation | Unification |
|---|---|---|---|
| `base` | *(none)* | Upstream `dag.rs` | Upstream `FxHashMap`-per-call |
| `c1` | `compile-typed-dag` | Recovered C1 arena + 40B `TermMeta` | Upstream + 2-record fast path |
| `r1` | `dag-compact` | Zero-alloc `Dag::new()`, static `kw::WORDS[0..18]`, tagged immediates (`STR_TAG`, `IMM_TAG`), 32B `TermMeta`, stored `(hash32, id)` buckets, order-independent 64-bit `canon_hash` + shadow-free `same()`, `sym_prefix` sort, placeholder-order `F1` fast path | Upstream + 2-record fast path |
| `r1u1` | `dag-compact,unify-dense-slab` | `R1` compact DAG | `U1` linear stamped `unify_two_records_slab`, two-pass CSR dense-slab `unify_record_schemas_slab`, `unify_field_schemas_slab`, lazily resolved `Sym` config tables |
| `r2` | `dag-typed-ir` | `R1` + split typed-IR first-class 24B `RecordTerm` (`REC_TAG`), deferred `required` sorting (`AllSorted`, `Mask64Sorted`, `SliceSorted`, `Explicit`), O(1) nullability twin sharing (`rec_pair_id`), commutative string-array `canon_hash`, direct `RecordTerm` `to_value`/`to_value_reordered`, surviving-root `materialize_tree_for_avro` | Upstream + 2-record `RecordTerm` path |
| `r2u1` | `dag-typed-ir,unify-dense-slab` | `R2` split typed-IR DAG | `U1` dense-slab unification emitting `RecordTerm` directly + zero-`ObjBuf` `rewrite_record_anew` |

## 2. Gate-0 Exactness Verification (100% Pass, 0 Mismatches)

- **Full 26-corpus + 4-fallback byte/IPC sweep:** `398 / 398` checks passed with `0` mismatches across all 22 `finalise_bench` corpora + 4 guard schemas (`guard_clean`, `guard_first`, `guard_last`, `guard_depth`) across `json`, `avro`, `pipe (native=0)`, `pipe (native=1)`, and `metadata` for `r1u1`, `r2u1`, and `r2u1 + record-avro` vs `base`, plus all 4 `--mode fallback` kinds (`early_root`, `last_prop`, `depth_36`, `admitted_wide`).
- **Exact decoded differential fuzzing + active pruning (`finalise_compile_parity`):** `2,000 / 2,000` full decoded `StructArray` + ordered pruned-value cases passed (`1,000` distinct seeds × `2` map encodings, including >64-field wide records, `unify_maps: false`, `force_scalar_promotion`, `force_field_types`, `no_unify`) on `r2u1 + record-avro`; active 7-row `claims_prune.jsonl` control actively pruned values (`pruned_values > 0`) with exact byte-for-byte Arrow StructArray + Avro + ordered pruned-item row-index parity.
- **PO-3 & library unit tests:** `test_to_dag_foreign_required_and_extra_keywords_parity` and full `--lib` tests pass across default, `r1`, `r1u1+record-avro`, `r2`, and `r2u1+record-avro` with `0` compiler warnings in `genson-core`.
- **Untouched contracts:** `git diff master -- genson-core/src/schema/record_avro.rs` is `0` bytes; `Cargo.lock` diff is `0` bytes; `FROZEN-GATES.json` SHA-256 unchanged (`cb2d85c7e28cc3c930c7b8ad4d42d0ff29aa9ba00bf04fe5ee5a5705d455aaa7`).

## 3. Stage Budget (`F1 + F2b + dd`): Exact Callgrind `Ir` & Heap Allocations

Source: `data/iter1_stage_ir.json`, `data/iter1_alloc_stage.json`.

### 3.1 Exact Deterministic Callgrind Stage `Ir` (Millions)

| Corpus | Variant | `F1` (M) | `F2b` (M) | `dd` (M) | `F1+F2b+dd` (M) | vs `base` | vs `c1` | `F1` vs `base` |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| `real_pp_claims_30` | `base` | 402.30 | 1116.25 | 5.67 | 1524.21 | +0.00% | n/a | +0.00% |
| | `c1` | 330.88 | 559.87 | 0.01 | 890.76 | -41.56% | +0.00% | -17.75% |
| | `r1` | 211.13 | 458.14 | 0.01 | 669.28 | -56.09% | -24.86% | -47.52% |
| | `r1u1` | 211.13 | 172.77 | 0.01 | 383.92 | -74.81% | -56.90% | -47.52% |
| | `r2` | 118.53 | 453.03 | 0.01 | 571.57 | -62.50% | -35.83% | -70.54% |
| | **`r2u1`** | **118.53** | **166.97** | **0.01** | **285.50** | **-81.27%** | **-67.95%** | **-70.54%** |
| `syn_sc_claims` | `base` | 184.80 | 682.38 | 5.97 | 873.15 | +0.00% | n/a | +0.00% |
| | `c1` | 195.91 | 224.78 | 0.01 | 420.70 | -51.82% | +0.00% | +6.01% |
| | `r1` | 129.00 | 196.40 | 0.01 | 325.41 | -62.73% | -22.65% | -30.20% |
| | `r1u1` | 129.00 | 119.05 | 0.01 | 248.05 | -71.59% | -41.04% | -30.20% |
| | `r2` | 74.74 | 183.16 | 0.01 | 257.91 | -70.46% | -38.70% | -59.56% |
| | **`r2u1`** | **74.74** | **112.61** | **0.01** | **187.36** | **-78.54%** | **-55.47%** | **-59.56%** |
| `real_x1818_l26_wiki` | `base` | 88.94 | 298.64 | 1.71 | 389.29 | +0.00% | n/a | +0.00% |
| | `c1` | 76.16 | 152.01 | 0.01 | 228.18 | -41.39% | +0.00% | -14.37% |
| | `r1u1` | 49.62 | 48.34 | 0.01 | 97.96 | -74.84% | -57.07% | -44.22% |
| | **`r2u1`** | **26.84** | **46.07** | **0.01** | **72.92** | **-81.27%** | **-68.04%** | **-69.82%** |
| `real_x1818_l12_wiki` | `base` | 24.15 | 90.79 | 0.70 | 115.64 | +0.00% | n/a | +0.00% |
| | `c1` | 21.06 | 46.37 | 0.00 | 67.44 | -41.69% | +0.00% | -12.79% |
| | `r1u1` | 13.66 | 13.97 | 0.00 | 27.63 | -76.10% | -59.02% | -43.44% |
| | **`r2u1`** | **7.05** | **14.12** | **0.00** | **21.17** | **-81.69%** | **-68.60%** | **-70.82%** |
| `real_claims_pq` | `base` | 22.42 | 85.46 | 0.56 | 108.45 | +0.00% | n/a | +0.00% |
| | `c1` | 19.29 | 45.46 | 0.00 | 64.76 | -40.28% | +0.00% | -13.96% |
| | `r1u1` | 12.60 | 13.26 | 0.01 | 25.87 | -76.15% | -60.06% | -43.79% |
| | **`r2u1`** | **6.74** | **13.98** | **0.00** | **20.72** | **-80.89%** | **-68.00%** | **-69.92%** |
| `real_prune_sensors` | `base` | 0.04 | 0.07 | 0.01 | 0.11 | +0.00% | n/a | +0.00% |
| | `c1` | 0.02 | 0.04 | 0.00 | 0.06 | -42.45% | +0.00% | -39.89% |
| | **`r2u1`** | **0.03** | **0.03** | **0.00** | **0.06** | **-42.38%** | **+0.12%** | **-16.97%** |
| `real_x1818_l26_def` | `base` | 88.97 | 6.51 | 0.55 | 96.03 | +0.00% | n/a | +0.00% |
| | `c1` | 76.17 | 5.98 | 0.00 | 82.15 | -14.45% | +0.00% | -14.39% |
| | **`r2u1`** | **27.04** | **4.26** | **0.00** | **31.31** | **-67.40%** | **-61.89%** | **-69.60%** |

**Prospective CP1 Prediction Calibration:** Every single `R1+U1` and `R2+U1` corpus landed cleanly inside the intervals frozen in `FROZEN-GATES.json` before implementation (`R1+U1`: predicted `[-80%, -62%]`, measured `-71.59%` to `-76.15%`; `R2+U1`: predicted `[-86%, -69%]`, measured `-78.54%` to `-81.69%`).

### 3.2 Stage Heap Allocations & Bytes (`F1 + F2b`)

| Corpus | `base` allocs / MB | `c1` allocs / MB | `r1u1` allocs / MB | `r2u1` allocs / MB | `r2u1` vs `base` |
|---|---:|---:|---:|---:|---:|
| `real_pp_claims_30` | 925,018 / 153.25 | 420,357 / 134.81 | 53,348 / 19.78 | **12,334 / 17.11** | **-98.67% / -88.83%** |
| `syn_sc_claims` | 814,958 / 85.77 | 182,606 / 41.01 | 12,895 / 19.97 | **12,140 / 11.83** | **-98.51% / -86.21%** |
| `real_x1818_l26_wiki` | 251,298 / 41.61 | 118,351 / 35.42 | 19,831 / 6.34 | **5,180 / 5.59** | **-97.94% / -86.58%** |
| `real_x1818_l12_wiki` | 80,403 / 13.40 | 30,064 / 10.08 | 2,447 / 2.54 | **2,409 / 1.55** | **-97.00% / -88.40%** |
| `real_claims_pq` | 71,138 / 12.51 | 33,768 / 10.61 | 2,652 / 1.87 | **2,643 / 1.76** | **-96.28% / -85.90%** |
| `real_x1818_l26_def` | 18,301 / 3.30 | 4,967 / 5.30 | 2,632 / 3.47 | **1,140 / 1.75** | **-93.77% / -46.76%** |

## 4. Full-Lifetime Callgrind `Ir` (`lifetime_window`), Bytes, `record-avro`, & Fallback

Source: `data/iter1_lifetime_ir.json`, `data/iter1_alloc_lifetime.json`.

| Consumer | Corpus | `base` `Ir` (M) | `c1` `Ir` (M) | `r2u1` `Ir` (M) | `r2u1` `Ir` vs `base` | `r2u1` `Ir` vs `c1` | `r2u1` Bytes vs `base` |
|---|---|---:|---:|---:|---:|---:|---:|
| `avro` | `real_pp_claims_30` | 4453.56 | 3771.80 | **3216.55** | **-27.78%** | **-14.72%** | **-25.58%** |
| `avro` | `syn_sc_claims` | 2217.24 | 1761.44 | **1538.87** | **-30.59%** | **-12.64%** | **-23.16%** |
| `avro` | `real_x1818_l26_wiki` | 1359.72 | 1197.61 | **1040.54** | **-23.47%** | **-13.12%** | **-14.03%** |
| `avro` | `real_x1818_l12_wiki` | 214.32 | 166.44 | **119.93** | **-44.04%** | **-27.94%** | **-29.61%** |
| `avro` | `real_claims_pq` | 217.07 | 174.18 | **129.13** | **-40.51%** | **-25.86%** | **-24.02%** |
| `pipe` | `real_pp_claims_30` | 8529.20 | n/a | **7292.22** | **-14.50%** | n/a | **-16.39%** |
| `pipe` | `syn_sc_claims` | 3018.78 | 2564.62 | **2341.33** | **-22.44%** | -8.71% | **-20.48%** |
| `pipe` | `real_x1818_l26_wiki` | 2022.05 | n/a | **1702.90** | **-15.78%** | n/a | **-11.38%** |
| `pipe` | `real_x1818_l12_wiki` | 273.05 | 225.20 | **178.68** | **-34.56%** | **-20.66%** | **-26.40%** |
| `pipe` | `real_claims_pq` | 269.24 | 226.37 | **181.32** | **-32.66%** | **-19.90%** | **-21.44%** |
| `avro` | `real_prune_sensors` | 0.46 | 0.41 | **0.39** | **-15.76%** | **-4.89%** | **-14.32%** |
| `pipe` | `real_prune_sensors` | 0.64 | 0.59 | **0.57** | **-10.99%** | **-3.81%** | **-4.33%** |
| `metadata` | `real_prune_sensors` | 0.66 | n/a | **0.58** | **-10.75%** | n/a | n/a |
| `avro` | `real_x1818_l26_def` | 1232.50 | 1216.56 | **1163.15** | **-5.63%** | **-4.39%** | **-0.66%** |
| `avro` | `syn_sc_narrow` | 448.40 | 449.15 | 450.85 | +0.55% | +0.38% | -0.07% |
| `avro` | `syn_sc_events` | 257.34 | n/a | 258.19 | +0.33% | n/a | -0.40% |
| `avro` | `real_labels_pq_map` | 288.13 | n/a | 289.76 | +0.57% | n/a | -0.21% |
| `avro` | `syn_wide_norewrite_2000` | 527.07 | 518.51 | **517.22** | **-1.87%** | **-0.25%** | **-1.34%** |

**Untouched `record-avro` Composition (`r2u1-ra` vs `base-ra`, `lifetime_window` `Ir`):**
- `real_pp_claims_30`: **-29.14%**, `syn_sc_claims`: **-31.29%**, `real_x1818_l26_wiki`: **-23.57%**, `real_x1818_l12_wiki`: **-44.25%**, `real_claims_pq`: **-40.67%**, `real_prune_sensors`: **-21.60%**, `real_x1818_l26_def`: **-5.95%**.
- **Exotic Fallback Probes (`run_fallback_schema_probe` `Ir`):** `early_root` **-2.54%**, `last_prop` **-2.63%**, `depth_36` **-5.50%**, `admitted_wide` **-2.61%** (negative overhead on all 4).

## 5. Disposition of Iteration 1 Variants & Next Bottlenecks for Iteration 2

- **Rejected / Superseded (`r1`, `r1u1`, `r2`):**
  - `r1` and `r2` without `U1` leave 453M–458M `Ir` and 360k–401k allocations in `F2b` (`FxHashMap`-per-call unification).
  - `r1u1` leaves `F1` 1.78× heavier than `r2u1` (`211.1M` vs `118.5M Ir`, `8.31 MB` vs `4.40 MB` on `real_pp_claims_30`) and still bloats `real_x1818_l26_def` `F1` bytes (`+5.13%` vs `base`, failing Gate 1's `<= 0.0%` guard), whereas `r2u1` cuts `real_x1818_l26_def` `F1+F2b` bytes by `-46.76%` and `F1` `Ir` by `-69.60%`.
  - All 3 superseded variants remain preserved on this branch for factorial auditability.
- **Advancing to Iteration 2 (`r2u1` Callgrind Hotspot Breakdown on `real_pp_claims_30`, `285.5M Ir` remaining):**
  1. **`Dag::compute_rec_flags_and_hash` (`35.43M Ir` self; drives `intern_record_explicit` `26.38M` + `intern_record_from_entries` `12.80M`):** Eagerly computes `canon_hash` (`splitmix64` + `mix_kv` over every property and required bit) for every newly interned `RecordTerm`, even though `Dag::same(a, b)` with `a != b` is called on a tiny fraction of records. Switching to **lazy on-demand `canon_hash`** (keeping only a 1-byte `flags` pass) targets `~30–35M Ir`.
  2. **`Dag::sym` (`51.45M Ir` inclusive, `387,558` `memcmp` calls) + `OnDag::join` (`10.03M Ir`, `63,852` calls):** `F1` hashes/probes repeated Wikidata field names (`snaktype`, `property`, `hash`, `datavalue`, `datatype`, `value`, `mainsnak`, `rank`, `id`, ...) across ~48k `ObjectStrategy` nodes, and `F2b` formats heap strings `"a.b"` on every `join` cache miss (`12,143` remaining `F2b` allocs!) AND fragments the `pairs` memo cache by `path` when `path` is only used for `promotion_field_name` (leaf component!) and `pairs` keying.
  3. **`unify_two_records_slab::{closure#0,#1}` (`37.57M Ir`, `542,165` non-inlined calls) + `make_nullable` (`14.74M Ir`, `304,312` calls) + `check_unifiable_schemas` (`30.77M Ir` self):** `PropsView::for_each` closures did not inline into `unify_two_records_slab`, every field called `normalise_nullable_dag` constructing a 32B `TermMeta` even on `REC_TAG`/`IMM_TAG` IDs that can never be nullable wrappers, and `make_nullable` was not split into an inlined fast path (`imm`/`rec`/`make_nullable_vec`) + cold slow path.
  4. **Guard micro-check (`syn_sc_narrow` `+0.55%`, `syn_sc_events` `+0.33%`, `real_labels_pq_map` `+0.57%`):** Audit why `r2u1` adds `+0.8M–2.4M Ir` during `rows+merge` on narrow non-claims schemas and eliminate any avoidable overhead.
