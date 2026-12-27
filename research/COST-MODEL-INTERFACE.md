# Cost-Model Investigator Interface & Operation Vocabulary

*Baselines:* `lmmx/polars-genson` `master` @ `7b97888a734f96d6ccd568a9b6c2d59821e59be3` · Archaeology reference (read-only): `research/perf-archaeology` @ `5d32c9ab970462992be551eefe953068c4bda643`  
*Machine-readable vocabulary:* [`research/OP-VOCABULARY.json`](OP-VOCABULARY.json) (6 stages, 39 ops)  
*Lean interface:* [`lean/Genson/CostVocab.lean`](../lean/Genson/CostVocab.lean) · *Rust interface:* [`research/semantics_check/src/cost_vocab.rs`](semantics_check/src/cost_vocab.rs)  
*Measured dataset census:* [`research/data/heldout_census.json`](data/heldout_census.json)

This document defines the exact, typed boundary for a separate cost-model investigator who may assign host-specific weights to atomic operations without violating any proved semantic invariant. Host-specific wall-clock/hardware weights remain `open`.

---

## 1. Six Independently Priceable Stages & 39 Atomic Operations

Every `Op` belongs to exactly one `Stage` (`Op.stage` in `CostVocab.lean:92-102`, mirrored 1:1 in `cost_vocab.rs` and verified against `lean_vectors.json`):

| Stage | Count | Operations (Rust typed signature & invariant link) |
|---|---|---|
| `validation` | 4 | `utf8Check` (`&[u8] → Result<&str, Utf8Error>`), `jsonValidate` (`&str → Result<(), JsonError>`), `ndjsonSplit` (`&str → Iterator<&str>`), `wrapRoot` (`(&str, &str) → Vec<u8>`). Pre-algebraic framing; preserved verbatim before `Summary.ofVal`. |
| `keyDiscovery` | 6 | `scanKey` (`&[u8] → RawKeySlice`), `unescapeKey` (`RawKeySlice → String`), `internKey` (`&str → KeyId`), `keyLookup` (`(&PropList, KeyId) → Option<usize>`), `keyInsert` (`(&mut PropList, KeyId, Summary) → ()`), `dupKeyMerge` (`(&mut Summary, Summary) → ()`). Preserves exact UTF-8 key identity & first-seen order (`mergeKeys_assoc`, `mergeKeys_left_regular`). |
| `summaryConstruction` | 7 | `classifyScalar` (`&JVal → ScalarTag`), `classifyInt64VsFloat` (`RawNumSlice → NumKind`), `initEmpty` (`() → Summary`), `singletonObj` (`(PropList, SortedKeys) → Summary`), `singletonArr` (`Summary → Summary`), `hashConsState` (`&Summary → u64`), `dedupRowLookup` (`(&mut HashSet<Summary>, &Summary) → bool`). Governed by `lb_must_keep_*`, `fold_dedupBySummary_eq`, `tracedDedupReduce_merges_le`. |
| `merge` | 7 | `mergeScalars` (`(&Summary, &Summary) → ScalarFlags`), `mergeCompoundOrder` (`(&[CompoundTag], &[CompoundTag]) → Vec<CompoundTag>`), `mergeReqIntersect` (`(&[String], &[String]) → Vec<String>`), `mergeObjProps` (`(&PropList, &PropList) → PropList`), `mergeListItems` (`(&Summary, &Summary) → Summary`), `skipAbsorbed` (`(&Summary, &Summary) → bool`), `treeMergeStep` (`(Summary, Summary) → Summary`). Governed by `WFSummary` left-regular band laws & `tracedTreeReduce_merges_eq`. |
| `finalization` | 9 | `emitBaseSchema` (`&Summary → JSchema`), `preprocessForcedMaps` (`(&Config, &Summary) → JSchema`), `classifyMapVsRecord` (`(&Config, &JSchema) → ObjKind`), `checkHomogeneity` (`&[(String, JSchema)] → Option<JSchema>`), `unifyRecords` (`(&Config, &[JSchema]) → Option<JSchema>`), `unifyFields` (`(&Config, &str, &[JSchema]) → Option<JSchema>`), `promoteScalar` (`(&str, &JSchema) → Option<JSchema>`), `reorderUnions` (`&mut JSchema → ()`), `avroEmptyFixup` (`&mut JSchema → ()`). Layer-2 only; see `CE6`–`CE9`, `CE11`–`CE12`. |
| `normalization` | 6 | `normParseRow` (`&str → JVal`), `normRoutePromoted` (`(&JSchema, &JVal) → JVal`), `normFillAbsentVsNull` (`(&JSchema, Option<&JVal>) → JVal`), `normCoerceScalar` (`(&NormCfg, &JSchema, &JVal) → JVal`), `normEncodeMap` (`(MapEncoding, &JVal) → JVal`), `normPruneField` (`(&Path, &JVal) → Outcome`). Governed by `ce_normalise_missing_record_vs_null` (absence != null). |

Full JSON specification with per-operation invariant references is published at [`research/OP-VOCABULARY.json`](OP-VOCABULARY.json).

---

## 2. Typed Interfaces

### Lean 4 (`lean/Genson/CostVocab.lean`)
- `Stage` (`:34-41`), `Op` (`:44-90`), `Op.stage` (`:92-102`), `Op.all` (`:104-114`).
- `WorkMetrics` (`:117-132`): 14 host-independent structural counters (`docs`, `nonEmptyDocs`, `uniqueRowSummaries`, `leafConstructions`, `treeMerges`, `propLookups`, `propInserts`, `reqIntersections`, `numWidens`, `listMerges`, `mapCandidates`, `unifications`, `scalarPromotions`, `outputNodes`) with `WorkMetrics.add` (`:134-148`).
- `CostModel` (`:151-152`) and `evalCost` (`:154-155`).
- Traced evaluators: `tracedCombine` (`:171`), `tracedTreeReduce` (`:196`), `tracedDedupReduce` (`:279`).

### Rust (`research/semantics_check/src/cost_vocab.rs`)
- `Stage`, `Op`, `WorkMetrics`, `CostModel` (`eval_cost`, `eval_counts`), `OpCounts` (`inc`, `merge`, `by_name`).
- `TracedSummaryEngine` trait exposing `validate_and_parse`, `build_leaf`, `combine_traced`, `reduce_tree_traced`, `dedup_first_traced`, `finalize_traced`.
- `ReferenceTracedEngine`: reference implementation emitting both `WorkMetrics` and per-`Op` counts (`BTreeMap<Op, u64>`).

---

## 3. Proved Cost Hypotheses (Permitted Optimizations)

| Hypothesis / Transformation | Proved Lean Theorem | Exact Conditions |
|---|---|---|
| Additive cost composition across concatenated traces | `Genson.Cost.evalCost_additive` (`CostVocab.lean:157`) | Always holds for any `CostModel`. |
| Tracing preserves exact `Summary` semantics | `Genson.Cost.tracedCombine_result_eq` (`:193`), `tracedTreeReduce_result_eq` (`:205`), `tracedDedupReduce_result_eq` (`:284`) | Always holds on `WFSummary`. |
| Arbitrary binary partition / tree reduction | `Summary.treeReduce_eq_fold` (`Algebra.lean:1021`), `finalize_partition_exact` (`:1205`) | Preserves left-to-right leaf order (`flatten`). Uses `Summary.combine`, **NOT** shipped `absorb` or `add_builder(AUTO)`. |
| Shape-invariant merge step count | `Genson.Cost.tracedTreeReduce_merges_eq` (`CostVocab.lean:239`) | Every non-empty binary tree with no empty subtrees executes exact `treeMerges = leafCount - 1`. |
| First-occurrence row/summary deduplication | `Summary.fold_dedupBySummary_eq` (`Algebra.lean:1089`), `tracedDedupReduce_merges_le` (`CostVocab.lean:291`) | Must keep **first** occurrence of each distinct `Summary.ofVal`; guarantees `treeMerges = u - 1 ≤ n - 1`. |
| Order-insensitive commutative parallel merge | `Summary.canonical_combine_comm` (`Algebra.lean:1850`), `Summary.fold_perm_semEq` (`:1533`) | Only when the caller explicitly opts out of preserving document/first-seen property & `anyOf` order. |
| Early forced-map collapse | `early_map_commit_homogeneous_exact` (`Algebra.lean:2423`) | Only when homogeneity preconditions hold and `noUnify` / cross-kind widening cannot change the value schema. |

---

## 4. Forbidden Shortcuts (Refuted by Counterexamples & Lower Bounds)

A cost model **must not** price or permit these transformations as semantics-preserving:

- `refuted` Using shipped `SchemaNode::absorb` as a monoid identity or associative tree merge (`CE1`, `CE2`).
- `refuted` Using shipped `SchemaBuilder::add_builder` under `schema_uri = Some("AUTO")` in parallel/tree reduction (`CE3`: unsound `required`).
- `refuted` Reordering documents or merging chunks out of order while claiming exact `toBaseSchema` equivalence (`CE4`, `lb_cannot_drop_key_order_for_exact_output`).
- `refuted` Drop-first or arbitrary-representative row deduplication (`CE5`).
- `refuted` Treating pairwise `unify_record_pair` as associative (`CE6`) or mixed scalar promotion as idempotent (`CE7`).
- `refuted` Unconditionally applying `force_field_types = "map"` per row before merging (`CE8`: live `GENSON_PARALLEL=0` `"string"` vs `1` `"number"` divergence).
- `refuted` Using property-presence count (`count == len`) for `required` during unification (`CE9`, pre-fix `5d32c9ab`).
- `refuted` Stripping nullability during homogeneous map rewriting (`CE11`, `CE12`).
- `refuted` Compressing object keys to cardinality (`lb_cannot_compress_keys_to_cardinality`), `required` to count (`lb_cannot_compress_required_to_count`), conflating empty `{}` with no-object (`lb_cannot_conflate_empty_obj_and_no_obj`), conflating absent with `null` (`lb_cannot_conflate_absent_and_null`, `CE10`), or collapsing homogeneous records to maps before evidence collection finishes (`lb_cannot_merge_keys_before_commit_general`).

---

## 5. Measured Exact Operation Census (8 Held-Out Real Datasets)

Measured verbatim via `ReferenceTracedEngine` in [`research/data/heldout_census.json`](data/heldout_census.json). Every dataset passed `all_6_partitions_byte_identical = true` and `summary_eq_shipped_seq_builder_exact = true`.

| Dataset | Rows `N` | Unique `U` (`U/N`) | Input Bytes | Base Schema Bytes (Nodes) | Default Output Nodes | `left_fold` (`merges` / `lookups` / `inserts`) | `balanced_tree` (`merges` / `lookups` / `inserts`) | `dedup_first` (`merges` / `lookups` / `inserts`) |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| `claims_parquet` | 4 | 4 (100.0%) | 1,174,826 | 584,978 (19,453) | 1,308 | 3 / 55 / 38 | 3 / 75 / 58 | 3 / 55 / 38 |
| `labels_parquet` | 1,000 | 996 (99.6%) | 6,124,488 | 59,653 (1,420) | 1,420 | 999 / 105,265 / 385 | 999 / 155,051 / 50,171 | 995 / 105,228 / 385 |
| `claims_fixture_json` | 1 | 1 (100.0%) | 6,065 | 7,257 (174) | 174 | 0 / 0 / 0 | 0 / 0 / 0 | 0 / 0 / 0 |
| `claims_fixture_x4_jsonl` | 4 | 4 (100.0%) | 1,174,826 | 584,978 (19,453) | 1,308 | 3 / 55 / 38 | 3 / 75 / 58 | 3 / 55 / 38 |
| `prune_sensors_jsonl` | 3 | 3 (100.0%) | 258 | 409 (13) | 13 | 2 / 4 / 0 | 2 / 4 / 0 | 2 / 4 / 0 |
| `chunk_ddminv2_reduced_jsonl` | 3 | 3 (100.0%) | 8,308 | 5,481 (157) | 156 | 2 / 2 / 1 | 2 / 2 / 1 | 2 / 2 / 1 |
| `chunk_x750_t30_rewritten_jsonl` | 1 | 1 (100.0%) | 588 | 2,142 (46) | 46 | 0 / 0 / 0 | 0 / 0 / 0 | 0 / 0 / 0 |
| `x1818_L12_jsonl` | 1 | 1 (100.0%) | 1,419,022 | 657,608 (21,244) | 2,289 | 0 / 0 / 0 | 0 / 0 / 0 | 0 / 0 / 0 |

### Key Structural Cost Observations (`measured`)
1. **Merge count is shape-invariant, property work is NOT:** While `tracedTreeReduce_merges_eq` guarantees `tree_merges = k - 1` (`999` on `labels_parquet` for both `left_fold` and `balanced_tree`), `prop_lookups` and `prop_inserts` grow sharply under balanced reduction:
   - `labels_parquet`: `left_fold` performs `105,265` root `prop_lookups` and `385` root `prop_inserts`, whereas `balanced_tree` performs `155,051` lookups (`+47.3%`) and `50,171` inserts (**`130.3×`**) because intermediate subtrees repeatedly discover and merge overlapping key subsets before reaching the root. Total `keyInsert` ops across all depths rise from `316,444` (`left_fold`) to `366,230` (`balanced_tree`).
   - `claims_parquet`: `left_fold` performs `55` lookups / `38` inserts vs `balanced_tree` `75` / `58` (`+52.6%` inserts).
2. **Row-level deduplication (`dedup_first`):** On `labels_parquet`, exact `Summary` dedup eliminates 4 duplicate rows (`999 → 995` merges; `105,265 → 105,228` root lookups) for a cost of `1,000` `dedupRowLookup` ops. Higher-duplication workloads benefit proportionally (`u - 1 ≤ n - 1`).
3. **Layer-1 bloat before Layer-2 collapse:** On `claims_parquet` (default config), Layer-1 base schema holds `19,453` nodes (`584,978` bytes) before Layer-2 collapses unions/maps down to `1,308` output nodes (`14.9×` reduction). On `x1818_L12_jsonl`, Layer-1 holds `21,244` nodes (`657,608` bytes) vs `2,289` default output nodes (`9.3×` reduction).
4. **Leaf-dominated single-row corpora:** On `x1818_L12_jsonl` (`1` row), zero merges occur; cost is entirely `validation` + `keyDiscovery` (`29,244` `scanKey` / `29,244` `keyInsert`) + `summaryConstruction` (`28,362` `classifyScalar`, `88` `classifyInt64VsFloat`, `918` `singletonObj`, `265` `singletonArr`) + `finalization`.
5. **Next step (`open`):** Fit empirical per-`Op` unit prices on target hardware (e.g., via `CostModel::eval_counts`) to quantify the exact parallel-depth vs balanced-insert-amplification crossover point.
