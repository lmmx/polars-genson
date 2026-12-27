# Pass E2 Combined Review: `research/genson-lean-distillation` (D1–D5)

- **Commit audited:** `7c17d5afff64d838dd3c58384f5bfb60215a4d50`
- **Branch:** `research/genson-lean-distillation`
- **Frozen baseline:** `69993b0e5fd0709099bc516da7bea94d6b5db0e0`
- **Drift reference:** `97d793f`
- **Review mode:** Independent read-only audit of Lean sources, build/census/axiom receipts, Rust differential harnesses, and shipped Rust / `avrotize 0.2.0` sources
- **Verdict:** **PASS WITH NOTES**

---

## Executive Summary

The D1–D5 distillation meets every soundness, hygiene, and frozen-baseline requirement:

- Zero active `sorry`, `admit`, `native_decide`, `axiom`, `set_option`, `partial`, `unsafe`, `implemented_by`, `extern`, or user-written `opaque` declarations across `lean/Genson/`.
- All 23 `opaqueInfo` constants reported in `layer2_census.json` are compiler-generated mutual-`Repr` helpers (`instRepr*.repr_*`).
- `Genson.AbsorbParity` proves universal (`∀ f : Nat`) exact equivalence between the structurally recursive `Ref.shippedAbsorbAux` family and the verbatim `69993b0e` well-founded mutual block, plus concrete witnesses distinguishing the `97d793f` single-decrement drift.
- `Genson.Layer2` faithfully models D2 (`map_threshold == 0` bare-object map conversion), D3 (anonymous `__string` promotion, union flattening, `makeNullableShipped` vs `makeNullableClean`, `processAnyOfUnions` leak, `prune_sensors_finalizeFull_exact`), and D4 (all-array map-value unification, `promotionFieldName`, `len >= 50` binary halves split) with non-vacuous counterexamples matching shipped `genson-core`.
- `Genson.Avro` cleanly separates kernel-proved Layer A (`prepareForAvro`), kernel-proved pure Layer B (`toAvroCore` / `avroToArrowType` / `avroToPolarsType`), and axiom-free Layer C (`AvrotizeExternalContract` with zero bare `: Prop` placeholders).
- All 71 legacy theorems (`layer2_axioms_71.txt`), all 79 new D2–D5 theorems (`layer2_axioms_new.txt`), and all 2,834 public theorems in `layer2_axioms.txt` depend strictly on subsets of `{propext, Classical.choice, Quot.sound}`. Two legacy theorems strictly tightened their axiom footprints relative to frozen `research/AXIOMS.txt`.
- Frozen checksums for `research/data/lean_vectors.json` and `research/AXIOMS.txt` are intact, and shipped Rust crates / CI files are untouched relative to `69993b0e`.

No blocking defects were found. Several small comment/doc mismatches, a redundant twin-check in `avro_check.rs:360-364`, and minor Layer-2 abstraction boundaries are recorded under Non-blocking notes below.

---

## 1. Non-Vacuity & Semantic Fidelity (D1–D5)

### D1: `lean/Genson/AbsorbParity.lean`
- **Verbatim baseline match:** Verified against `git show 69993b0e:lean/Genson/Reference.lean` lines 353–425. `Frozen.{absorbStratAux, absorbProps, insertOrAbsorb, shippedAbsorbStrategy, shippedAbsorbAux}` match the frozen well-founded mutual block identically (definition bodies, `termination_by` measures, `schemaOrder`, `reqInter`, `mergeExtraKw`).
- **Universal equivalence:** `shippedAbsorbAux_eq_frozen`, `insertOrAbsorb_eq_frozen`, `absorbProps_eq_frozen`, `absorbStratAux_eq_frozen`, and `shippedAbsorbStrategy_eq_frozen` hold for all `f : Nat` (and all nodes/strategies/props), proved by `Nat.strongRecOn f` handling `0`, `1`, and `f'' + 2` (exact 2-decrements-per-nesting-level fuel step).
- **Drift witnesses:** Verified `Drift.{shippedAbsorbAux, shippedAbsorbStrategy}` against `git show 97d793f:lean/Genson/Reference.lean` lines 395–435 (verbatim single-decrement behavior).
  - `ce_absorb_fuel_zero_strategy_drift`: distinguishes `f = 0` (`Ref`/`Frozen` leave `nodeAW` untouched; `Drift` mutates it via `absorbStratWith (shippedAbsorbAux 0)`).
  - `ce_absorb_fuel_two_nesting_drift`: distinguishes `f = 2` (`Ref`/`Frozen` leave inner `"a"` as `.empty` after `2 → 1 → 0`; `Drift` populates `"a": nodeIntW` after `2 → 1`).
  - `ce_absorb_fuel_boundary_drift`: combines both universal equalities and both inequalities.
- **Axiom check:** All 8 theorems appear in `layer2_axioms.txt` with `[Classical.choice, Quot.sound, propext]`.
- **Assessment:** Exact and non-vacuous.

### D2: `lean/Genson/Layer2.lean` (bare-object map at `map_threshold == 0`)
- **Rust fidelity:** Compared against `genson-core/src/schema/map_inference.rs:225-233` (`is_object_type`), `270-398` (`rewrite_objects`), and `genson-core/src/schema/map_inference/unification.rs:62-74` (`is_empty_record_schema`).
  - `isObjectType` matches `"object"`, `["null", "object"]`, and `["object", "null"]`.
  - Bare-object rule gate in `rewriteObjectsFullAux` (`Layer2.lean:781`): `cfg.mapThreshold == 0 && !(isRoot && cfg.noRootMap) && isEmptyRecordSchemaFull other` matches `map_inference.rs:377-384` (after `force_field_types` and `anyOf`, before the `force_scalar_promotion` object guard at line 417).
  - Outer nullability preservation (`convertBareObjectToMap`) matches `map_inference.rs:391-396` (does not overwrite `"type"` to `"object"`), contrasting heuristic `unifiedValues` rewriting (`map_inference.rs:476`, `Layer2.lean:809`).
- **Scope limits (inherent to `JSchema`):**
  - Simultaneous `properties` + `additionalProperties` (warning path in `map_inference.rs:426-439`) and `patternProperties` are not separate constructors in `JSchema`.
  - Root `anyOf` is unreachable via live `genson_rs::trim_to_object` (properly marked `liveExpected := false` in `Layer2Vectors.lean:83-87`).
- **Theorem non-vacuity checks:**
  - `bareObject_map_accepts_empty_and_null`, `bareObject_map_strict_narrowing`, `rewriteObjectsFull_bareObject_preserves_null`, `rewriteObjectsFull_bareObject_forceRecord_blocks`, `rewriteObjectsFull_bareObject_threshold_pos_invariant`, `rewriteObjectsFull_bareObject_forceScalarPromotion_precedence`, and `rewriteObjectsFull_bareObject_idempotent`: all non-vacuous and faithfully gated.
  - Note on `rewriteObjectsFull_bareObject_anyOf_bypasses_noRootMap` (`Layer2.lean:1016-1039`): takes `(_hNoRoot : cfg.noRootMap = true)` unused (harmless — conclusion is stronger) and requires `cfg.wrapScalars = false` (when `true`, `unifyAnyOfFullAux` promotes the union before branch recursion).
  - Note on `rewriteObjectsFull_bareObject_root_gated` (`Layer2.lean:974-982`): holds for all `cfg.mapThreshold` (stronger than strictly needed; tests the root gate when `mapThreshold = 0`).
- **Assessment:** Faithful and non-vacuous.

### D3: `lean/Genson/Layer2.lean` (anonymous `__string` promotion, unions, `make_nullable`)
- **Rust fidelity:** Compared against `map_inference.rs:167-222` (`process_anyof_unions`) and `unification.rs:633-767, 809-1092`.
  - `makeNullableShipped` (`Layer2.lean:68-76`) matches `unification.rs:754-767` exactly: multi-type arrays (`["integer", "string"]`, `multiType`) are returned unchanged without prepending `"null"`. `makeNullableClean` models the intended fix.
  - `kindsClash`, `typeUnionClashes`, `typeUnionBranches` (stable rank sort), `unionBranchesAux` (fuel-bounded vs Rust unbounded recursion), `withoutNull`, `collectRecordFieldsD3` (including `unified_anyofs` deferral at `unification.rs:681-683`), and `processAnyOfUnionsAux` (including the `map_inference.rs:202-208` bug that retains `fieldName` inside `items`/`additionalProperties`) match shipped Rust.
  - Minor internal note: `unifyScalarSchemasFull` (`Layer2.lean:241`) rejects when `bts.length != schemas.length`, whereas `unification.rs:409-413` uses `filter_map` + `BTreeSet` (silently skipping entries where `base_type` is `None`). Agreement holds at all call sites because `unifyScalarSchemasFull` is guarded by `schemas.all (fun s => isScalarSchema (normaliseNullable s))`.
- **Counterexamples & exact theorem:**
  - `ce_makeNullable_shipped_drops_null_on_multitype`: genuine shipped bug witness (`acceptsBase ... .null = false` vs `true` for `makeNullableClean`).
  - `ce_processAnyOfUnions_leaks_field_name`: genuine shipped bug witness (`"m__string"` vs `"__string"` through `additionalProperties`).
  - `ce_unifyAnyOf_non_monotone_in_null`: genuine shipped non-monotonicity (`unification.rs:920-924`): `[array(int), array(str)]` returns `none`, while adding `null` succeeds with nullable `array(...)`.
  - `ce_coerceStrings_residual_string_promotion`: genuinely shows `["boolean","integer","string"]` still clashes under `coerce_strings = true`.
  - `prune_sensors_finalizeFull_exact`: verified `pruneSensorsBase` against `genson-cli/tests/data/prune_sensors.jsonl` (all 3 rows match); `calibration` is deferred after `__string` via `unified_anyofs`.
- **Assessment:** Faithful and non-vacuous.

### D4: `lean/Genson/Layer2.lean` (all-array map-value unification & halves split)
- **Rust fidelity:** Compared against `map_inference.rs:569-629` (`unified_values`) and `unification.rs:16-25, 247-251, 316-338, 341-397, 432-509, 592-627, 1139-1255`.
  - `normaliseNullable := id` (`Layer2.lean:97`): accurate for `JSchema`, which has no legacy `["null", <schema>]` JSON array wrapper constructor and explicitly does not unwrap `{"anyOf": [{"type": "null"}, T]}` (matching `unification.rs:16-25`, verified empirically by `d4_v4b_live_anyof_array_not_unwrapped`).
  - `promotionFieldName` (`Layer2.lean:339-340`): exact match to `unification.rs:247-251`.
  - `hasStrictArrayType` & `strictArrayItems?` (`Layer2.lean:349-358`): exact match to `map_inference.rs:595-598` (requires non-nullable `"type": "array"` and present `items`, keeping `{}`).
  - `unifyMapSchemasWith` & `unifyMapsBesideNullValuesWith` (`Layer2.lean:367-393`): exact match to `unification.rs:316-338, 453-509`.
  - `unifyFieldHalvesWith` & `len >= 50` switch (`Layer2.lean:409-420, 461-465, 628-636`): exact match to `unification.rs:592-627` (`len < 10` base, `needs_scalar_promo || len < 50` sequential). Uses fuel `16` (supports binary splitting up to `9 * 2^16 = 589,824` schemas per field).
  - **Minor fidelity gap:** `unifyForcedMapsWith` (`Layer2.lean:396-405`) delegates to the Layer-1 `Ref.mapValueSchema` (`Reference.lean:850-875`), which lacks the D3/D4 `check_unifiable_schemas` / `unify_anyof_schemas` / `rewritten` fallback present in `map_inference.rs:138-154`.
  - **Minor edge-case note:** Scalar promotion in `unifyFieldSeq` (`Layer2.lean:504, 514`) passes `fieldName` directly rather than `promotion_field_name(&format!("{path}.{field_name}"))` (`unification.rs:285`), which only differs if `fieldName ∈ {"", "items", "additionalProperties"}`.
- **Counterexamples:**
  - `ce_unifyArraySchemas_drops_outer_null`: genuine shipped bug (`unification.rs:392`).
  - `ce_unifiedValues_missing_items_vs_nullable_asymmetry`: genuine shipped asymmetry (`map_inference.rs:595` vs `unification.rs:361`).
  - `ce_unifyFieldSchemas_seq_vs_halves_mixed_scalars`: verified non-vacuous — 25 `integer` + 25 `string` (`length = 50`, `needsScalarPromo = false`); sequential promotes to `{f__integer, f__string}` (remaining strings merge cleanly into the record), while halves split reduces left to `integer`, right to `string`, and `checkUnifiable [integer, string]` returns `none`.
  - `ce_unifyFieldSchemas_seq_vs_halves_maps`: verified non-vacuous — 25 `map(recA)` + 25 `map(recB)`; sequential fails (`unifyFieldPair` has no map-value unification branch), while halves split calls `checkUnifiable [mA, mB]` and succeeds.
  - `ce_checkUnifiableSchemas_all_empty_records_map_string`: genuine shipped quirk (`unification.rs:1166-1169`).
- **Assessment:** Faithful and non-vacuous, with two minor abstraction notes.

### D5: `lean/Genson/Avro.lean` (Layers A, B, C)
- **Layer A (`prepareForAvro`):** Verified against `genson-core/src/schema/core.rs:209-330`.
  - `isUntypedArray` matches `core.rs:288-293` (only `.array false (.some .empty) _`, missing nullable `["null", "array"]`).
  - `isEmptyObject` matches `core.rs:275-285` (modulo `JSchema` lacking `patternProperties`).
  - `collectAnyOfScalars` / `typeEmptyArrayItemsAsNull` / `keepEmptyObjectsAsRecords` match `core.rs:238-329`.
  - Universal proofs (`noUntypedArray_prepareForAvro`, `noEmptyObject_prepareForAvro`, `prepareForAvro_idempotent`, `prepareForAvro_eliminates_empty_object`) hold for all `s : JSchema` via mutual structural induction.
  - `ce_prepareForAvro_misses_nullable_empty_array` (`core.rs:289`) and `ce_prepareForAvro_passes_non_commutative` (`f2 ∘ f1 ≠ f1 ∘ f2`) are exact and non-vacuous.
- **Layer B (pure Avro + Arrow/Polars lowering):** Verified against `avrotize-0.2.0/src/common/generic.rs:1-82`, `src/converter/types.rs:60-90`, `src/converter/unions.rs:75-115`, `genson-core/src/parquet.rs:520-605`, and `polars-jsonschema-bridge/src/deserialise.rs:135-190`.
  - Primitive mapping (`integer ↦ int`, `number ↦ float`), widening (`int|long ↦ Int64`, `float|double ↦ Float64`), union first-non-null selection, and `.ref` rejection all match.
  - `avroGenericType` accurately captures the leading primitive prefix (`null, boolean, int, string`) of `avrotize 0.2.0`'s 10-element 3-level `GENERIC_TYPE`, whose first non-null branch is `"boolean"`.
  - `avroToArrowType_isSome_of_clean`, `avroToArrowType_polars_agree`, `avroToArrowType_none_of_ref`, and `avroToArrowType_union_picks_first_non_null` are genuinely universal.
  - Minor Layer B model abstractions: `toAvroCoreAux` drops `ps/req/it/ap` on `.multiType` (`Avro.lean:1010-1015`), does not model `avrotize`'s root double-wrap on empty `{}` (documented in `Avro.lean:36-38`), and abstracts Arrow `Map` vs `List<Struct{key, value}>` nullability behind `ArrowType.map (value : ArrowType) (native : Bool)` (`Avro.lean:865`).
- **Layer C (`AvrotizeExternalContract`):**
  - Zero `axiom` declarations; zero bare `: Prop` placeholders.
  - All three fields (`h1_clean_on_prepared`, `h2_shape_agrees_up_to_record_names`, `h3_generic_first_non_null_boolean`) are concrete propositions over `impl : JSchema → AvroSchema`.
  - `endToEnd_avro_arrow_total_under_contract` (`Avro.lean:1410-1425`) genuinely chains `h.h1_clean_on_prepared` → `avroToArrowType_isSome_of_clean`, `h.h2_shape_agrees_up_to_record_names` → `avroToArrowType_eq_of_sameShape`, `avroToArrowType_polars_agree`, and `h.h3_generic_first_non_null_boolean`.
- **Assessment:** Cleanly structured, universal where claimed, zero axioms.

---

## 2. Hygiene, Axioms & Dependencies

- **Forbidden tokens (`lean/Genson/`):** `grep -rnE '\b(sorry|admit|native_decide|axiom|set_option|partial|unsafe|implemented_by|extern|opaque)\b' lean/Genson/` returned zero active code occurrences (all 12 hits are inside doc comments).
- **`opaques_declared: 23`:** Direct inspection of the elaborated `Genson` environment confirms all 23 `opaqueInfo` constants are compiler-generated mutual-`Repr` helpers (no user-written `opaque`):
  - `Genson.Syntax` (8): `instReprJSchema.repr_1..5`, `instReprJVal.repr_1..3`
  - `Genson.Reference` (4): `instReprShippedStrat.repr_1..4`
  - `Genson.Algebra` (4): `instReprSummary.repr_1..4`
  - `Genson.Avro` (7): `instReprAvroSchema.repr_1..3`, `instReprArrowType.repr_1..2`, `instReprPolarsType.repr_1..2`
  (Up from 16 in `baseline_census.json` / `after_census.json` / `d1_absorb_parity_census.json` solely because `Genson.Avro` added 3 mutual inductive families deriving `Repr`.)
- **Mathlib isolation & heartbeats:**
  - Exactly 5 direct Mathlib imports, all isolated in `lean/Genson/OrderBand.lean:3-7` (`Mathlib.Algebra.Group.Defs`, `Mathlib.Algebra.BigOperators.Group.List.Basic`, `Mathlib.Data.List.Pairwise`, `Mathlib.Data.List.Sort`, `Mathlib.Data.String.Basic`).
  - Global `maxHeartbeats = 200000` in `lean/lakefile.toml:8`; no per-file/per-theorem overrides.
- **Build log (`research/distillation/layer2_build.log`):** 0 compiler warnings, 0 errors, `Build completed successfully (1329 jobs).`, wall time `211.96s` (`Genson.Layer2`: `143s`, `Genson.Avro`: `13s`).
- **Axiom audits:**
  - `research/distillation/layer2_axioms_71.txt`: **71** theorems, 0 non-standard axioms (strict subset of `{propext, Classical.choice, Quot.sound}`).
  - `research/distillation/layer2_axioms_new.txt`: **79** theorems (9 D2 + 14 D3 + 16 D4 + 40 D5), 0 non-standard axioms.
  - `research/distillation/layer2_axioms.txt`: **2,834** public theorems (including all 8 `AbsorbParity` theorems), 0 non-standard axioms.
  - `diff -u research/AXIOMS.txt research/distillation/layer2_axioms_71.txt` shows exactly **two tightenings**:
    1. `Genson.BinTree.reduce_eq_foldl`: `[propext, Quot.sound]` → `[propext]`
    2. `Genson.Cost.evalCost_additive`: `[propext, Classical.choice, Quot.sound]` → `[propext]`

---

## 3. Epistemic Separation

Overall separation across the repo is strong:
- **(a) Kernel-proved Lean theorems** are clearly distinguished from external assumptions and finite tests.
- **(b) `AvrotizeExternalContract`** encodes `avrotize 0.2.0` assumptions explicitly as a hypothesis structure (`ZERO` Lean `axiom` declarations).
- **(c) Shipped-code bug witnesses** (`ce_makeNullable_shipped_drops_null_on_multitype`, `ce_processAnyOfUnions_leaks_field_name`, `ce_unifyAnyOf_non_monotone_in_null`, `ce_unifyArraySchemas_drops_outer_null`, `ce_unifiedValues_missing_items_vs_nullable_asymmetry`, `ce_unifyFieldSchemas_seq_vs_halves_*`, `ce_prepareForAvro_misses_nullable_empty_array`, `ce_prepareForAvro_passes_non_commutative`) are proved against models matching the cited Rust lines.
- **(d) Finite differential / held-out checks** (`research/data/lean_layer2_vectors.json`: 36 D2–D4 vectors [30 live, 6 model-only] + 6 Avro prep vectors; `layer2_differential_summary.json`: `epistemic_note` explicitly disclaims refinement proof; `heldout_real_configs`: `15/15` kw-normalized match, transparently recording `exact_seq = false` on 10/15 configs due to keyword ordering).

Specific discrepancies between comments/docs and code/tests:
1. **`research/semantics_check/src/avro_check.rs:360-364`:** The comment states *"Also verify direct `SchemaInferenceResult::to_avro_schema` matches shipped `f2∘f1`"*, but the code re-runs the local `*_twin` functions instead of calling `SchemaInferenceResult::to_avro_schema`. (Live `to_avro_schema` IS exercised directly in `avro_16_live_cases_against_genson_core_and_avrotize` cases 05b and 09.)
2. **`lean/Genson/Avro.lean:14-15`:** The module header summarizes Layer A as including *"acceptance preservation, scalar-wrap soundness"*, whereas `prepareForAvro_preserves_empty_array_and_empty_obj_accepts` covers two concrete value/schema pairs and `typeEmptyArrayItems_scalar_wrap_sound` covers one fixed 2-branch `anyOf` (universal in `s : String`), not arbitrary schemas.
3. **`lean/Genson/Layer2.lean:20`:** Stale checkpoint comment says `**D4:** (added in next checkpoint)`, even though D4 is implemented in lines 1304–1456.
4. **`avro_check.rs` case 05a vs 05b & case 12:** `layer2_differential_summary.json:78-81` accurately reports both nuances (live `[{"a":[]},{"a":null}]` emits `anyOf`, shielding it from `core.rs:289` and giving `List(Null)`, while direct `["null","array"]` hits `core.rs:289` → `List(Boolean)`; and on case 12 `avrotize 0.2.0` inlined duplicate identical nested records with distinct names rather than emitting `.ref`, while `.ref` rejection was tested directly). `Avro.lean:32-33` carefully writes *"may emit"*, and `lean/README.md` omits the 05a shielding detail.
5. **`lean/README.md:32`:** Lists `lake env lean AxiomsCheck.lean > ../research/AXIOMS.txt` without warning that re-running it would overwrite the frozen `research/AXIOMS.txt` baseline (due to the two axiom tightenings recorded in `layer2_axioms_71.txt`).

---

## 4. Frozen Baseline Invariants

- **`research/data/lean_vectors.json` SHA-256:**
  `f0282eaacddb92f95f9d0d41d044b67b5ef318463584408e16f675600e77eaf9` — **UNCHANGED**
- **`research/AXIOMS.txt` SHA-256:**
  `b5548c59e9425ff6c44412c650473ef733b2875fbae6e8524a0406f3d9410f33` — **UNCHANGED**
- **Shipped crates & protected paths vs `69993b0e`:**
  `git diff --stat 69993b0e..HEAD -- genson-core/ genson-cli/ polars-genson-py/ polars-jsonschema-bridge/ Cargo.toml Cargo.lock .github/ research/data/lean_vectors.json research/AXIOMS.txt` — **EMPTY** (0 files changed).
  (Vs `7075af1`: `genson-core/`, `genson-cli/`, `polars-genson-py/`, `polars-jsonschema-bridge/`, root `Cargo.toml`, and root `Cargo.lock` are likewise untouched; only `.github/`, `research/AXIOMS.txt`, and `research/data/lean_vectors.json` changed between `7075af1` and `69993b0e`.)
- **`Ref.rewriteObjects` & `Ref.finalizeShipped` (`lean/Genson/Reference.lean`):** `git diff 69993b0e..HEAD -- lean/Genson/Reference.lean` confirms only mechanical hoisting (`rewritePropsWith`, `unifyFieldSchemasSeqWith`, and structural `shippedAbsorbAux` proved equivalent in `AbsorbParity.lean`); `finalizeShipped` is untouched.

---

## 5. Verdict

**`PASS WITH NOTES`**

### Blocking findings
None.

### Non-blocking notes / follow-on obligations
1. Fix `research/semantics_check/src/avro_check.rs:360-364` so it either calls `SchemaInferenceResult::to_avro_schema` directly (matching the comment) or updates the comment to describe the local twin re-check.
2. Remove the stale `(added in next checkpoint)` phrase in `lean/Genson/Layer2.lean:20`.
3. Tighten `lean/Genson/Avro.lean:14-15` doc wording so it distinguishes the concrete acceptance-preservation / single-shape scalar-wrap theorems from the universal elimination/idempotence theorems (or generalize them).
4. Add a brief warning to `lean/README.md:32` that running `AxiomsCheck.lean > ../research/AXIOMS.txt` overwrites the frozen baseline hash (`layer2_axioms_71.txt` should be used for fresh runs).
5. Note in future Layer-2 refinements that `unifyForcedMapsWith` (`Layer2.lean:396-405`) delegates to Layer-1 `Ref.mapValueSchema` rather than the extended D3/D4 unification fallback in `map_inference.rs:138-154`, and that `unifyScalarSchemasFull` (`Layer2.lean:241`) enforces strict length equality rather than `filter_map` drop (`unification.rs:409-413`).
6. Minor cleanup: remove unused `_hNoRoot` parameter in `rewriteObjectsFull_bareObject_anyOf_bypasses_noRootMap` (`Layer2.lean:1019`) if desired; optionally document `fieldName` passing on scalar promotion (`Layer2.lean:504, 514`) vs `promotion_field_name` (`unification.rs:285`).
7. Follow-on outside D1–D5 scope: `Genson.Avro` proves `endToEnd_avro_arrow_total_under_contract` conditionally on `AvrotizeExternalContract`; upgrading Layer C requires either verifying `avrotize 0.2.0` separately or replacing it with a verified converter.
