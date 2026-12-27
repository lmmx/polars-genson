# Constructor-First Cost Ladder & Per-Stage Deletion Budget (`F0..F7`)

- **Date:** 2026-12-27
- **Baseline commit (`master`):** `43621a2fa0c7e0b51bb7ded814b5a585ff2416c5`
- **Lean semantic reference:** `research/genson-lean-distillation@bb1e73ff94d2167e7a775127c5092fa1895000bc` (`Layer2.lean`, `Avro.lean`, `CostVocab.lean`)
- **Prior Perf Swarm 5 evidence:** `m1-crossover@cbdf61ca`, `m5-streaming-typed-decode@4d144b8c`, `perf-swarm-5-cost-model@9feb4328` (39-op `OP-VOCABULARY.json`; CFAR elapsed-time predictions had 45%+ blind residuals and are **not** used here)
- **Measurement basis:** Deterministic Callgrind instruction counts (`Ir`, 1T, `--collect-atstart=no --toggle-collect=*on_the_pool*`, 99.7% stage attribution), separate `alloc-stats` heap accounting (`Counting` allocator), and 1T/4T wall/RSS baselines across **22 real and synthetic corpora**.
- **Raw receipts:** [`data/baseline_census.json`](data/baseline_census.json), [`data/baseline_ladder_cg.json`](data/baseline_ladder_cg.json), [`data/baseline_ladder_alloc.json`](data/baseline_ladder_alloc.json), [`data/baseline_e2e_and_cold_pipe.json`](data/baseline_e2e_and_cold_pipe.json), [`data/primitive_costs.json`](data/primitive_costs.json).

---

## 1. Directly Measured Primitive Costs (`Ir / op`) Mapped to the 39-Op `CostVocab`

Zero regression fitting or CFAR wall-time multipliers. Every primitive price is the direct quotient of isolated Callgrind `Ir` over exact structural operation counts from `baseline_census.json`:

| Stage | Primitive / Lean `CostVocab` Op | Unit | Median (`Ir / op`) | Min–Max Across Corpora | Architectural Finding |
|---|---|---|---:|---:|---|
| `F0` | Zero-alloc `SchemaNode` walk (physical floor) | `Ir / builder_node` | **70.1** | 63.5–70.1 | True lower bound to visit the post-merge summary |
| `F1` | `emitBaseSchema` (`SchemaBuilder::to_dag`) | `Ir / builder_node` | **1,157.4** | 1,097.6–1,305.1 | **16.5× above `F0`**: `sort_string_items` (33%), `Dag::sym` (26%), `Box<[u32]>` ×2 + unused `properties` `FxHashMap` indexes |
| `F2b` | `classifyMapVsRecord` (inert, 0 unified pairs) | `Ir / rewritten_node` | **1,879.4** | 1,356.8–3,516.3 | Allocates `ObjBuf` & re-interns unchanged objects |
| `F2b` | `checkHomogeneity + unifyRecords + unifyFields + promoteScalar` | `Ir / on_dag_pair` | **212,944.5** | 42,412–288,986 | `9.5M` `Dag::term`, `3.6M` `Dag::get`, `776k` `canonical`, `305k` uncached `make_nullable`, `7,539` unused `FxHashMap` indexes on `real_pp_claims_30` |
| `F3` | `materialise` (`Dag::to_value`) | `Ir / jval_node` | **526.1** | 430.9–559.7 | Destroys hash-consing sharing (`8,885` DAG terms → `344,906` `Value` nodes on `syn_sc_entities`) |
| `F4` | `reorderUnions` | `Ir / jval_node` | **88.5** | 73.5–91.9 | Separate full-tree walk; purely local per `type` array |
| `F5a` | `avro_clone` (`to_avro_schema` `self.schema.clone()`) | `Ir / jval_node` | **339.4** | 326.2–356.8 | Pure waste: `infer_json_schema_from_strings` owns & immediately drops `final_schema` |
| `drop` | `drop_json_val` (also `drop_avro_clone`) | `Ir / jval_node` | **207.0** | 201.9–215.2 | Clone + drop alone costs **`546.4 Ir / jval_node`** (> `F3`!) |
| `F5bc` | `avroEmptyFixup` (`type_empty_array_items_as_null` + `keep_empty_objects_as_records`) | `Ir / jval_node` | **275.9** | 207.7–298.5 | Two separate full-tree walks over unshared `Value` |
| `F6` | `avrotize::jsons_to_avro` (no collision) | `Ir / avro_node` | **4,352.8** | 3,273–4,968 | 6 passes: `without_null = obj.clone()` quadratic in depth, `O(K^2)` `required.contains`, SipHash `union_members`, `adjust_deps`, `strip_bookkeeping` |
| `F6` | `avrotize::jsons_to_avro` (name collision) | `Ir / avro_node` | **7,614.8** | 7,614.8 | `disambiguate_named_types` `ShapeIds` sorts & SipHashes every `Value` (`40.8%` of `F6` on `syn_wide_collision_500`) |
| `F7a` | `avro_record_fields` (incl. `avro.clone()` for `prune_schema`) | `Ir / arrow_field` | **3,535.4** | 3,178–3,773 | Deep-clones entire Avro `Value` then builds unshared `ArrowFields` |
| `F7b` | `NormalisePlan::new + to_arrow` | `Ir / arrow_field` | **2,742.5** | 2,524–2,992 | Walks Avro `Value` twice (`Plan::new` + `has_union`) |
| `F7c` | `serde_json::to_string` | `Ir / json_byte` | **18.1** | 16.7–19.5 | Tight; only avoidable by skipping `Value` materialisation |
| `drop` | `drop_dag` | `Ir / dag_f2_term` | **120.6** | 97.5–157.5 | Frees `2×N` `Box<[u32]>` + `7,539` `FxHashMap`s |

---

## 2. Constructor-First `F0..F7` Cost Ladder Across All 22 Corpora (`M Ir` & Allocs)

| Corpus | `F0` (k Ir) | `F1` to_dag | `F2` rewrite | `F3` mat | `F4` reord | `F5` clone+prep | `F6` avrotize | `F7ab` Arrow+Plan | Total Allocs / MB | Dominant Wall |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|
| `real_pp_claims_30` | 22,039 | **410.5M** | **1,116.3M** | 0.2M | 0.0M | 0.2M | 1.3M | 0.6M | 931k / 153.7 MB | **Wall 2 (`F1+F2` = 99.4%)** |
| `syn_sc_claims` | 13,927 | **180.1M** | **679.2M** | 0.2M | 0.0M | 0.2M | 1.8M | 0.7M | 823k / 86.4 MB | **Wall 2 (`F1+F2` = 98.9%)** |
| `real_x1818_l26_wiki` | 5,257 | **90.7M** | **298.6M** | 0.1M | 0.0M | 0.2M | 1.2M | 0.5M | 257k / 42.0 MB | **Wall 2 (`F1+F2` = 98.9%)** |
| `real_x1818_l12_wiki` | 1,354 | **24.6M** | **90.9M** | 0.1M | 0.0M | 0.1M | 0.8M | 0.4M | 84k / 13.7 MB | **Wall 2 (`F1+F2` = 97.9%)** |
| `real_claims_pq` | 1,236 | **22.8M** | **85.5M** | 0.1M | 0.0M | 0.1M | 0.8M | 0.4M | 75k / 12.8 MB | **Wall 2 (`F1+F2` = 97.9%)** |
| `syn_sc_entities` | 5,089 | 67.0M | 7.7M | **185.0M** | 30.2M | **283.8M** | **1,173.6M** | **622.2M** | **4,979k / 345.3 MB** | **Wall 1 (`F3..F7b` = 94.7%)** |
| `syn_wide_norewrite_2000` | 424 | 10.0M | 3.9M | **26.2M** | 3.9M | **39.0M** | **216.8M** | **86.8M** | 735k / 50.3 MB | **Wall 1 (`F3..F7b` = 94.1%)** |
| `real_x1818_l26_def` | 5,257 | **90.7M** | 6.7M | **12.8M** | 2.1M | **20.1M** | **78.0M** | **42.6M** | 355k / 25.2 MB | **Both (`F1`=32%, `F3..F7b`=61%)** |
| `syn_wide_collision_500` | 15 | 1.2M | 0.8M | 5.0M | 0.9M | 7.9M | **53.3M** | **16.5M** | 153k / 10.0 MB | **Wall 1 (`F6` disambig = 55%)** |
| `real_x1818_l12_def` | 1,354 | **24.6M** | 2.2M | 4.0M | 0.7M | 6.3M | **24.4M** | **13.2M** | 113k / 8.1 MB | **Both (`F1`=29%, `F3..F7b`=64%)** |
| `syn_sc_labels` | 9 | 0.2M | 0.5M | 1.8M | 0.3M | 2.7M | **12.4M** | **6.4M** | 53k / 3.6 MB | **Wall 1 (`F3..F7b` = 96.7%)** |
| `syn_many_unions_100` | 5 | 0.3M | 4.9M | 1.4M | 0.2M | 2.2M | **9.2M** | **4.2M** | 53k / 3.4 MB | **Wall 1 + `F2` unions** |
| `syn_deep_12_norewrite` | 16 | 0.2M | 0.0M | 0.4M | 0.1M | 0.6M | **2.7M** | **1.2M** | 11k / 0.7 MB | **Wall 1 (`F3..F7b` = 94.5%)** |
| `real_ddminv2` | 10 | 0.2M | 0.1M | 0.3M | 0.0M | 0.4M | **1.5M** | **0.8M** | 7.5k / 0.6 MB | **Wall 1** |
| `syn_unify_hetero_200` | 225 | 3.2M | 1.3M | 0.1M | 0.0M | 0.1M | 0.3M | 0.1M | 3.7k / 0.3 MB | **Wall 2** |
| `real_labels_pq_map` | 13 | 0.4M | 0.0M | 0.0M | 0.0M | 0.0M | 0.1M | 0.0M | 1.2k / 0.1 MB | **Regime 3 (0.1% of E2E)** |
| `real_labels_pq_forced` | 0.4 | 0.0M | 0.0M | 0.0M | 0.0M | 0.0M | 0.1M | 0.0M | 0.3k / 0.0 MB | **Regime 3 (0.0% of E2E)** |
| `syn_sc_events` | 5 | 0.1M | 0.1M | 0.1M | 0.0M | 0.2M | 0.8M | 0.4M | 3.8k / 0.3 MB | **Regime 3 (0.5% of E2E)** |
| `syn_sc_narrow` | 0.8 | 0.0M | 0.0M | 0.0M | 0.0M | 0.0M | 0.1M | 0.1M | 0.6k / 0.0 MB | **Regime 3 (0.0% of E2E)** |
| `syn_sc_usual` | 3.5 | 0.1M | 0.2M | 0.1M | 0.0M | 0.2M | 0.6M | 0.3M | 3.4k / 0.2 MB | **Regime 3 (0.4% of E2E)** |

---

## 3. End-to-End & Cold-Pipe Dominance: Where a Faster Compiler CANNOT Matter

From `baseline_e2e_and_cold_pipe.json`, finalization share varies from **`84.2%`** down to **`0.0%`**:

- **Regime 1 — Uncollapsed Schema Conversion Wall (Compiler dominates):** `syn_sc_entities` (**84.2%** of E2E), `syn_wide_collision_500` (**81.7%** E2E), `real_prune_sensors` (**72.8%** E2E, **52.0%** `cold_pipe`), `syn_wide_norewrite_2000` (**59.6%** E2E, **32.5%** `cold_pipe`), `syn_deep_12_norewrite` (**45.1%** E2E, **21.8%** `cold_pipe`), `real_x1818_l12_def` (**40.1%** E2E, **26.8%** `cold_pipe`).
- **Regime 2 — Map-Unification / DAG-Construction Wall (Compiler dominates):** `real_x1818_l12_wiki` (**56.6%** E2E, **43.9%** `cold_pipe`), `real_claims_pq` (**52.6%** E2E, **42.0%** `cold_pipe`), `syn_sc_claims` (**41.0%** E2E, **29.6%** `cold_pipe`), `real_pp_claims_30` (~**40–58%** of 4T wall; `F1+F2 = 1,526.8M Ir`, `153.3 MB` allocs serial).
- **Regime 3 — Row-Lexing / Decoding Dominated (Faster compiler CANNOT matter):**
  - `syn_sc_narrow` (100k rows): **0.0%** E2E, **0.0%** `cold_pipe` (`60.1%` decode, `39.9%` front)
  - `real_labels_pq_forced` (1k rows): **0.0%** E2E (`100.0%` front)
  - `real_labels_pq_map` (1k rows): **0.1%** E2E, **0.1%** `cold_pipe` (`53.1%` decode)
  - `syn_sc_usual` (20k rows): **0.4%** E2E (`99.6%` front)
  - `syn_sc_events` (20k rows): **0.5%** E2E, **0.2%** `cold_pipe` (`59.5%` decode)
  - `syn_sc_labels` (1k rows): **9.2%** E2E, **4.5%** `cold_pipe` (`51.5%` decode)

---

## 4. Candidate Matrix: GO / STOP / SEGREGATED Verdicts (Frozen Pre-Implementation)

All numeric predictions are frozen in [`frozen_predictions.json`](frozen_predictions.json) prior to writing any candidate code:

| Candidate | Feature Flag | Verdict | Deleted Stages / Work | Frozen Isolated Target Reduction |
|---|---|---|---|---|
| **C1** | `compile-typed-dag` | **GO** | Flat `u32` term arena (`hashbrown::HashTable`), zero unused `properties` `FxHashMap` indexes (`7,539 → 0`), O(1) intern-time packed `TermMeta` (`base_type`, `nullable`, `CONTAINS_ANYOF`, `IS_CANONICAL`, `HAS_EXOTIC_KW`, `MAX_DEPTH`, `NEEDS_REORDER`), dense `non_null`/`make_nullable` caches, `required_to_dag` sym reuse + direct `&str` sort, inert-node bypass, scratch-reused & 2-record specialized `unify_record_schemas`, lazy `join`, bitmask `kinds_clash`, reorder-fused `Dag::to_value` | **`-46%` to `-57%` `Ir`** on `F1+F2+drop_dag` (`real_pp_claims_30`, `syn_sc_claims`, `real_x1818_l26_wiki`, `real_claims_pq`, `real_x1818_l26_def`); **`-22%` to `-38%`** E2E `Ir` on claims |
| **C2** | `compile-direct-avro` | **GO** | Deletes `F3` (`to_value`), `F4` (`reorder`), `F5a` (`avro_clone`), `drop_json_val`, `F5b+F5c` (`prepareForAvro`), `drop_avro_clone`, and all 6 `avrotize 0.2.0` passes (`without_null` quadratic clone, `O(K^2)` `required.contains`, SipHash `union_members`, `ShapeIds` disambiguation, `adjust_deps` fixpoint, `strip_bookkeeping`) via direct `Dag → AvroIr → Avro Value` (plus direct `AvroIr → JSON` byte emission) with O(1) `meta` admission and exact fallback | **`-80%` to `-88%` `Ir`** on `F3..F6` (`syn_sc_entities`, `syn_wide_norewrite_2000`, `syn_wide_collision_500`, `real_x1818_l26_def`); **`-58%` to `-75%`** E2E `Ir` on entities & wide schemas |
| **C3** | `compile-direct-arrow` | **GO** | Deletes `F3..F7b` JSON/Avro intermediates for Arrow/Parquet consumers: compiles `Dag` directly to `Arc`-memoized `ArrowFields` + direct `ArrowPlan`/`NormalisePlan` while preserving exact `(ns, name, shape)` duplicate-ref `Err` parity | **`-91%` to `-95%` `Ir`** on `F3..F7b`; **`-15%` to `-48%`** `cold_pipe` `Ir` on uncollapsed schemas (`syn_wide_norewrite_2000`, `real_x1818_l12_def`, `real_prune_sensors`) |
| **STOP-1** | *(not built)* | **STOP** | Rayon-parallelizing `unify_record_schemas` | Refuted by mutable `Dag` contention + `Layer2.lean` non-associativity (`ce_unify_record_pair_not_assoc_order`); 70%+ of `F2b` is single-threaded representation churn deleted cleanly by C1 |
| **STOP-2** | *(not built)* | **STOP** | Whole-tree `Dag`-bypass (`SchemaBuilder → Value`) | `0%` hit on `real_x1818_l26_def` & `syn_sc_entities` (both rewrite sub-objects to maps); `<= 3.8%` budget on inert corpora; destroys DAG sharing needed by C2/C3 |
| **STOP-3** | *(not built)* | **STOP** | Standalone `F4` reorder or `F5b+F5c` `prepareForAvro` fusion | `<= 1.5%` (`F4`) and `<= 2.5%` (`F5bc`); subsumed at zero extra cost by C1/C2/C3 |
| **STOP-4** | *(not built)* | **STOP** | Optimising `serde_json::to_string(&Value)` alone | `<= 2.7%` ceiling; dominated by C2 direct `AvroIr → JSON` byte serialization |
| **SEG** | `compile-semantic-corrections` | **SEGREGATED** | Fixes `core.rs:289` (`ce_prepareForAvro_misses_nullable_empty_array`) and `make_nullable` multi-type (`ce_makeNullable_shipped_drops_null_on_multitype`) | Strictly opt-in & mutually exclusive (`compile_error!`); **never** counted as a semantics-preserving speedup |
