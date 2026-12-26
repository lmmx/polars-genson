# Mechanized Algebraic Foundation for `genson-core`

*Baselines:* `lmmx/polars-genson` `master` @ `7b97888a734f96d6ccd568a9b6c2d59821e59be3` · Archaeology reference (read-only): `research/perf-archaeology` @ `5d32c9ab970462992be551eefe953068c4bda643`  
*Lean 4.37.1 proofs (zero Mathlib, zero `sorry`, zero `admit`, zero `native_decide`, zero custom axioms):* [`lean/Genson/`](../lean/Genson/) · Axiom log: [`research/AXIOMS.txt`](AXIOMS.txt)  
*Rust semantic twin & differential suite:* [`research/semantics_check/`](semantics_check/) · Run output: [`research/data/semantics_check_run.txt`](data/semantics_check_run.txt)

Every claim carries an explicit epistemic label: `proved` (Lean 4 kernel), `verified` (exhaustive/differential Rust+Lean), `measured` (exact census counts), `refuted` (counterexample), or `open`.

---

## 1. Two-Layer Architecture

`genson-core` schema inference naturally separates into two layers whose algebraic properties are fundamentally different:

1. **Layer 1 — Evidence Collection (`Summary` / `WFSummary`, [`lean/Genson/Algebra.lean`](../lean/Genson/Algebra.lean)):**
   - Accumulates exact sufficient statistics over an ordered sequence of JSON documents without committing to map vs record interpretations, without `Typeless` nodes, and without `extra_keywords` pollution.
   - Forms a **left-regular band with identity** on well-formed states (`WFSummary`), yielding deterministic, partition-invariant, deduplication-invariant merging and exact structural simulation of the shipped sequential `SchemaBuilder::new(None)` + `add_object` builder (`toBaseSchema_fold_eq_shippedSeq`).
2. **Layer 2 — Configuration-Dependent Finalization (`Ref.finalizeShipped`, [`lean/Genson/Reference.lean:1008-1009`](../lean/Genson/Reference.lean#L1008-L1009)):**
   - Applies `rewriteObjects` (forced scalar promotion, forced map/record overrides, heuristic map conversion, `mapThreshold`, `mapMaxRequiredKeys`, `unifyMaps`, `noUnify`) and `reorderUnions` (sorting multi-type arrays by `TypeAtom.rank`, preserving 2-element `["null", T]`).
   - Non-monotone, non-idempotent, and order-sensitive in general (`ce_unify_record_pair_not_assoc_order`, `ce_mixed_scalar_promo_not_idempotent`, `ce_map_classification_non_monotone`). Must be deferred until Layer-1 evidence collection completes unless exact preconditions hold (`early_map_commit_homogeneous_exact`).

---

## 2. Order-Sensitive Presentation vs Order-Insensitive Semantics

The core design principle of `Summary` ([`Algebra.lean:40-43`](../lean/Genson/Algebra.lean#L40-L43)) is separating **presentation metadata** (order-sensitive) from **semantic facts** (order-insensitive):

| Field in `Summary` | Category | Algebra | Role |
|---|---|---|---|
| `seenNull : Bool` | Order-insensitive semantic | `(false, \|\|)` join-semilattice | Tracks explicit `null` (distinct from absence) |
| `seenBool : Bool` | Order-insensitive semantic | `(false, \|\|)` join-semilattice | Tracks `boolean` values |
| `seenNum : Option NumKind` | Order-insensitive semantic | `(none, optNumJoin)` join-semilattice (`float` absorbs `int`) | Tracks `integer` vs `number` widening (`Syntax.lean:69-85`) |
| `seenStr : Bool` | Order-insensitive semantic | `(false, \|\|)` join-semilattice | Tracks `string` values |
| `arr : ArrOpt` | Order-insensitive structure | `(.none, ArrOpt.combine)` homomorphic | Merges array element `Summary` recursively |
| `obj` key set + child summaries | Order-insensitive semantic | Key-wise `Summary.combine` | Presence of keys & recursive field schemas |
| `obj` `req : List String` | Order-insensitive semantic | `SortedLT` strictly ascending list with `reqInter` | Bounded meet-semilattice (`none` = no object seen; `some []` = absorbing zero) |
| `compoundOrder : List CompoundTag` | **Order-sensitive presentation** | `([], mergeKeys)` left-regular band | First-seen `anyOf` branch order (`.obj` vs `.arr`) |
| `PropList` key order | **Order-sensitive presentation** | `(.nil, mergeKeys)` left-regular band | First-seen object property key order |

### 2.1 Reusable Band & Semilattice Primitives (`lean/Genson/OrderBand.lean`)
- `proved` `mergeKeys_assoc` (`OrderBand.lean:57`), `mergeKeys_idem` (`OrderBand.lean:66`), `mergeKeys_left_regular` (`OrderBand.lean:75`): first-seen deduplicated union is a left-regular band with identity `[]` (`mergeKeys_nil_left`, `mergeKeys_nil_right`).
- `proved` `mergeKeys_not_comm` (`OrderBand.lean:84`, **zero axioms**): `mergeKeys ["a"] ["b"] ≠ mergeKeys ["b"] ["a"]`.
- `proved` `reqInter_assoc` (`OrderBand.lean:345`), `reqInter_comm` (`OrderBand.lean:340`), `reqInter_idem` (`OrderBand.lean:353`): strictly sorted string lists (`SortedLT`) form a commutative idempotent meet-semilattice under `reqInter`.
- `proved` `dedupFirstBy_preserves_band_fold` (`OrderBand.lean:441`), `dedupFirst_preserves_band_fold` (`OrderBand.lean:452`): in ANY left-regular band, keeping the **first** occurrence of each distinct element preserves the exact fold result.
- `proved` `BinTree.reduce_eq_foldl` (`OrderBand.lean:514`), `BinTree.mergeCount_add_one_eq_leafCount` (`OrderBand.lean:537`): any monoid fold over an arbitrary binary tree equals the left fold of its flattened leaves, executing exact `leafCount - 1` merges when `noEmpty`.

### 2.2 Exact Layer-1 Algebra (`WFSummary`, `lean/Genson/Algebra.lean`)
- `proved` Well-formedness preservation: `Summary.wf_empty` (`Algebra.lean:629`), `Summary.wf_ofVal_all` (`Algebra.lean:738`), `Summary.wf_combine` (`Algebra.lean:696`), `Summary.wf_fold` (`Algebra.lean:783`).
- `proved` **Left-regular band with identity** on `WFSummary`:
  - `WFSummary.combine_empty_left` (`Algebra.lean:1000`) / `Summary.combine_empty_left` (`Algebra.lean:632`)
  - `WFSummary.combine_empty_right` (`Algebra.lean:1002`) / `Summary.combine_empty_right` (`Algebra.lean:635`)
  - `WFSummary.combine_assoc` (`Algebra.lean:1004`) / `Summary.combine_assoc` (`Algebra.lean:862`)
  - `WFSummary.combine_idem` (`Algebra.lean:1007`) / `Summary.combine_idem` (`Algebra.lean:901`)
  - `WFSummary.combine_left_regular` (`Algebra.lean:1009`) / `Summary.combine_left_regular` (`Algebra.lean:987`)
- `refuted` Commutativity of exact output: `ce_key_order_not_comm` (`Counterexamples.lean:873`), `lb_cannot_drop_key_order_for_exact_output` (`LowerBounds.lean:1070`).

### 2.3 Semantic Quotient (`SemEq`) & Canonicalization (`canonicalize`)
Quotienting out `compoundOrder` and `PropList` order via `Summary.SemEq` (`Algebra.lean:1237`) and canonical representative `Summary.canonicalize` (`Algebra.lean:1587`, placing `.obj` before `.arr` and sorting property keys by Unicode scalar order `strLt`) recovers a **commutative idempotent monoid**:
- `proved` Equivalence relation: `Summary.semEq_refl` (`Algebra.lean:1286`), `Summary.semEq_symm` (`Algebra.lean:1288`), `Summary.semEq_trans` (`Algebra.lean:1306`).
- `proved` Congruence & commutativity: `Summary.combine_congr_semEq` (`Algebra.lean:1404`), `Summary.combine_comm_semEq` (`Algebra.lean:1348`), `Summary.fold_perm_semEq` (`Algebra.lean:1533`).
- `proved` Canonical form: `LowerBounds.canonicalize_wf` (`LowerBounds.lean:935`), `LowerBounds.semEq_canonicalize` (`LowerBounds.lean:977`), `Summary.canonical_eq_of_semEq` (`Algebra.lean:1789`), `Summary.canonical_combine_comm` (`Algebra.lean:1850`).

---

## 3. Partition Invariance, Deduplication, Soundness & Exact Simulation

| Property | Lean Theorem (`lean/Genson/Algebra.lean`) | Epistemic Status |
|---|---|---|
| Binary partition append | `Summary.fold_append` (line 1037) | `proved` |
| Arbitrary chunked partition | `Summary.fold_partition` (line 1051) | `proved` |
| Arbitrary binary reduction tree | `Summary.treeReduce_eq_fold` (line 1021) | `proved` |
| Full finalized partition exactness | `Summary.finalize_partition_exact` (line 1205) | `proved` |
| First-occurrence doc dedup | `Summary.fold_dedupFirst_eq` (line 1098) | `proved` |
| First-occurrence `Summary` dedup | `Summary.fold_dedupBySummary_eq` (line 1089) | `proved` |
| Full finalized dedup exactness | `Summary.finalize_dedup_exact` (line 1210) | `proved` |
| Strict schema acceptance soundness | `Summary.fold_sound` (line 2388) | `proved` |
| Exact simulation of shipped sequential builder | `toBaseSchema_fold_eq_shippedSeq` (line 4046), `toBaseSchema_fold_eq_shippedSeq_empty` (line 4061) | `proved` |
| Tree-reduced finalization equals shipped sequential | `finalize_treeReduce_eq_shippedSeq` (line 4052) | `proved` |
| Conditional early forced-map exactness | `early_map_commit_homogeneous_exact` (line 2423) | `proved` |

### When Early Map Commitment Is Exact vs Unsound
- `proved` `early_map_commit_homogeneous_exact` (`Algebra.lean:2423`): rewriting a field forced to `"map"` before merging preserves exact equivalence **only** when values satisfy the homogeneity preconditions without `noUnify` interference or cross-kind scalar widening conflicts.
- `refuted` Unconditional early forced-map rewriting: `ce_early_forced_map_diverges` (`Counterexamples.lean:1264`) and live `CE8` confirm that on `[{"m":{"a":1}}, {"m":{"b":1.5}}]` with `force_field_types = {"m":"map"}, no_unify = {"b"}`, shipped `genson-core` produces `additionalProperties: {"type":"string"}` under `GENSON_PARALLEL=0` (sequential/post-merge) vs `additionalProperties: {"type":"number"}` under `GENSON_PARALLEL=1` (parallel/early rewrite).
- `verified` Note on `infer_json_schema_from_strings` keyword order: even under `GENSON_PARALLEL=0`, `infer_json_schema_from_strings` routes through `add_schema_from_object_par_iter` (`genson-core/src/genson_rs/mod.rs:144-166`), which calls `builder.absorb(combined_builder)` and triggers `ObjectStrategy::absorb_keywords_and_required` (`strategy/object.rs:613-648`), placing `"properties"`/`"required"` ahead of `"type"` (`CE1`). Direct `SchemaBuilder::new(None)` + `build_single_json_object_schema` emits canonical `["type", "properties", "required"]` and matches `Summary.toBaseSchema` **byte-for-byte**.

---

## 4. Minimal Counterexamples (Shipped Bugs & Non-Monoid Witnesses)

All 14 theorems in [`lean/Genson/Counterexamples.lean`](../lean/Genson/Counterexamples.lean) are `proved` in Lean 4; the 12 core families `CE1`–`CE12` are checked in [`research/semantics_check/src/counterexamples.rs`](semantics_check/src/counterexamples.rs) (`12/12 confirmed`).

| ID | Lean Theorem (`Counterexamples.lean`) | Minimal Witness | Observed Behavior (Shipped vs `Summary`) | Status |
|---|---|---|---|---|
| `CE1` | `ce_absorb_not_identity_keywords` (:655) | `absorb(empty, {"a":1})` | Shipped emits `{"properties":...,"required":["a"],"type":"object"}` vs direct `{"type":"object","properties":...,"required":["a"]}` (`None` & `AUTO`). `Summary.combine(empty, s) == s`. | `proved` / `verified` (live) |
| `CE2` | `ce_absorb_not_assoc_schema_order` (:698) | `[1]`, `[{}, [1]]`, `[{"a":1}]` | Shipped `anyOf` swaps `array` and `object` branches between left- and right-associated `add_builder`. `Summary.combine` is strictly associative. | `proved` / `verified` (live) |
| `CE3` | `ce_addBuilder_auto_non_assoc_and_unsound` (:770) | `AUTO`: `{"a":1,"b":2}`, `{"a":1}`, `{"b":2}` | Right-associated `add_builder` drops empty `required` via `to_schema()`, emitting `"required":["a","b"]` (rejects both `{"a":1}` and `{"b":2}`!). `Summary` keeps `req = some []` and accepts all 3 docs. | `proved` / `verified` (live) |
| `CE4` | `ce_key_order_not_comm` (:873) | `[{"a":1},{"b":2}]` vs `[{"b":2},{"a":1}]` | Property key order swaps (`a,b` vs `b,a`). `Summary.semEq` IS commutative. | `proved` / `verified` (live) |
| `CE5` | `ce_drop_first_not_equal` (:892) | `[{"a":1},{"b":1},{"a":1}]` | Dropping first `{"a":1}` reverses key order to `b,a`; keeping first (`dedupFirst`) preserves exact `a,b`. | `proved` / `verified` (live) |
| `CE6` | `ce_unify_record_pair_not_assoc_order` (:909) | `rAB`, `rAC`, `rBC` | Pairwise `unify_record_pair` emits `b,c,a` vs `a,b,c` depending on grouping. Layer-1 `Summary` never calls `unify_record_pair`. | `proved` / `verified` (twin+live probe) |
| `CE7` | `ce_mixed_scalar_promo_not_idempotent` (:1149) | `[int, str]` vs `[int, str, int]` | Live `genson-core` (`unify_maps:true`) flips `x__integer`/`x__string` from non-nullable (`2` keys) to nullable (`3` keys) on re-seeing `int`. | `proved` / `verified` (live) |
| `CE8` | `ce_early_forced_map_diverges` (:1264) | `[{"m":{"a":1}}, {"m":{"b":1.5}}]` (`forceMap`, `no_unify:["b"]`) | Live `GENSON_PARALLEL=0` emits `additionalProperties:{"type":"string"}`; live `GENSON_PARALLEL=1` emits `additionalProperties:{"type":"number"}`. Post-hoc `Summary.finalize` matches `seq(0)` regardless of partition. | `proved` / `verified` (live) |
| `CE9` | `ce_legacy_required_unsound_5d32c9ab` (:1384) | `sReqX` + `sOptX` | Legacy `5d32c9ab` (`count == len`) marks `x` `required`; `master` (`required_in == len`) and `Summary` make `x` optional/nullable. | `proved` / `verified` (live) |
| `CE10` | `ce_normalise_missing_record_vs_null` (:1451) | `{}` vs non-null vs nullable inner record `sub` | Live Avro `normalise_value`: non-null inner produces `{"sub":{"x":null}}`, nullable inner produces `{"sub":null}`. | `proved` / `verified` (live) |
| `CE11` | `ce_unified_values_drops_null` (:1497) | `[{"a":"x","b":"y"},{"a":"x","b":null}]` (`thresh2`) | Live `genson-core` strips nullability via `non_null_view`, emitting `additionalProperties:{"type":"string"}` (rejecting `b:null`). `Summary` base keeps `["null","string"]`. | `proved` / `verified` (live) |
| `CE12` | `ce_heuristic_map_drops_outer_null` (:1529) | nullable record `{a:str, b:str}` (`thresh2`) | `rewriteObjects` line 476 overwrites outer `["null","object"]` with `"object"` in the twin. Live `anyOf` probe wraps `null` in a separate branch. | `proved` / `verified` (twin; live `anyOf` probe) |
| — | `ce_map_classification_non_monotone` (:1612) | Adding heterogeneous doc to homogeneous map candidate | Lean witness proving Layer-2 map/record classification is non-monotone over growing evidence. | `proved` |
| — | `ce_absence_vs_null` (:1683) | `[{"a":1},{"a":1,"b":null}]` vs `[{"a":1},{"a":1}]` | Lean witness distinguishing absent field from present `null`. | `proved` |

---

## 5. Information-Theoretic Lower Bounds (`lean/Genson/LowerBounds.lean`)

### 5.1 Myhill–Nerode Minimality
- `proved` `toBaseSchema_eq_imp_semEq` (`LowerBounds.lean:492`): equal base schemas imply semantic equivalence.
- `proved` `summary_minimal` (`LowerBounds.lean:844`): for ANY two distinct well-formed summaries `s₁ ≠ s₂`, there exists a distinguishing suffix/context separating their exact `toBaseSchema` outputs — so **no proper quotient of `WFSummary` can compute exact `toBaseSchema` under arbitrary monoid composition**.
- `proved` `sem_minimal` (`LowerBounds.lean:1010`): for ANY two well-formed summaries with `¬ s₁.SemEq s₂`, there exists a distinguishing suffix/context separating their order-insensitive semantic outputs — so **no proper quotient of `WFSummary / SemEq` can compute order-insensitive schema inference**.

### 5.2 Concrete Compression Impossibility Theorems
All 8 are `proved` in `lean/Genson/LowerBounds.lean`:
1. `lb_cannot_compress_keys_to_cardinality` (`LowerBounds.lean:1022`): `{"a":1}` and `{"b":1}` both have cardinality `1`, yet diverge when merged with `{"a":1}` (`required: ["a"]` vs omitted).
2. `lb_cannot_compress_required_to_count` (`LowerBounds.lean:1043`): identical property maps `{"a":int,"b":int}` and identical required count `1` (`["a"]` vs `["b"]`) diverge when merged with `{"a":1}`.
3. `lb_cannot_drop_key_order_for_exact_output` (`LowerBounds.lean:1070`): `[{"a":1},{"b":1}]` and `[{"b":1},{"a":1}]` are `SemEq` yet produce distinct exact `toBaseSchema` outputs.
4. `lb_cannot_conflate_empty_obj_and_no_obj` (`LowerBounds.lean:1086`): `Summary.empty` (no object seen) and `Summary.ofVal {}` (empty object seen) diverge when merged with `{"a":1}` (`required: ["a"]` vs omitted).
5. `lb_cannot_conflate_absent_and_null` (`LowerBounds.lean:1102`): absent `b` yields optional `integer`, explicit `b:null` yields required `["integer","null"]`.
6. `lb_cannot_merge_keys_before_commit_general` (`LowerBounds.lean:1222`): under `{mapThreshold := 2, noRootMap := false}`, `{"a":1,"b":1}` and `{"a":1,"c":1}` both rewrite to the identical map `{"type":"object","additionalProperties":{"type":"integer"}}`, yet merging each with `{"a":1,"b":1,"d":"x"}` breaks homogeneity, reverts both to records, and separates them via `required` (`["a","b"]` vs `["a"]`).
7. `lb_mapMaxRequiredKeys_flip` (`LowerBounds.lean:1307`): `{"a":1,"b":1}` stays a record (`reqCount = 2 > 1`), then flips to a map after merging with `{"a":1}` (`reqCount = 1 ≤ 1`).
8. `lb_noUnify_prevents_map` (`LowerBounds.lean:1343`): encountering a `"special"` key listed in `noUnify` blocks map unification in `unifiedValues` and forces a record representation.
