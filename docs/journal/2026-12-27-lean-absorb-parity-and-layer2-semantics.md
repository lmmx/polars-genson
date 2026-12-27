# Lean absorb parity restoration and Layer-2 / Avro semantics

27 December 2026. Continuation of [`docs/journal/2026-12-26-lean-proof-distillation-results.md`](2026-12-26-lean-proof-distillation-results.md) on `research/genson-lean-distillation` starting from `e3408ed76dc1acfce3d480c7c73cf8b8c063863c`. Restores exact all-fuel equivalence of `Ref.shippedAbsorbAux` and `Ref.shippedAbsorbStrategy` to the frozen foundation `69993b0e5fd0709099bc516da7bea94d6b5db0e0`, corrects stale Mathlib documentation notes, and extends the distilled Lean foundation across the four remaining Layer-2 obligations: bare-object map conversion at `map_threshold == 0`, anonymous `__string` array-item promotion and union flattening, all-array map-value unification with the `len >= 50` halves split, and the Avro conversion boundary (`genson-core` + `avrotize 0.2.0` + Arrow/Polars lowering).

No shipped crate (`genson-core/`, `genson-cli/`, `polars-genson-py/`, `polars-jsonschema-bridge/`), root `Cargo.toml`, root `Cargo.lock`, CI workflow, or frozen baseline artifact was modified.

## 1. Pins and exact SHAs

- **Frozen foundation baseline (untouched):** `research/genson-lean-foundation` @ `69993b0e5fd0709099bc516da7bea94d6b5db0e0`
- **Prior distillation checkpoint:** `research/genson-lean-distillation` @ `e3408ed76dc1acfce3d480c7c73cf8b8c063863c` (code/receipts `97d793f546db157de6041ced271f9f05ccb0b522`)
- **Prior `master` journal readback:** `ec08c70027d84922b631fb9c439cb7cba5cc3296`
- **Research branch final tip:** `research/genson-lean-distillation` @ `bb1e73ff94d2167e7a775127c5092fa1895000bc`
  - D1 (exact all-fuel absorb parity + drift witnesses + doc fixes + D1 review): `a3aca89bc4f0cdc56b8152d2618b78e845623957`
  - D2 (bare-object map conversion at `map_threshold == 0`): `b155e332af31b09761993229c556d68f9f7c512a`
  - D3 (anonymous `__string` array-item promotion, union flattening, `make_nullable`): `566bce031c3cc4f4d9cc8185809cb2fa4b65a7a5`
  - D4 (all-array map-value unification, halves split, 15/15 held-out parity): `fdf74bfdde2a7025fced4c11a0e24e3dcc9cae31`
  - D5 (Avro conversion boundary model, universal Layer A/B proofs, axiom-free Layer C contract, 16 live checks): `e8eb31d5bc22091dfe3e5b5ab1e50067d78c6102`
  - Clean first-party build, census, axiom, and differential receipts + `lean/README.md`: `7c17d5afff64d838dd3c58384f5bfb60215a4d50`
  - Independent Pass E2 combined review report (`research/distillation/PASS-E2-REVIEW.md`): `bb1e73ff94d2167e7a775127c5092fa1895000bc`
- **Lean toolchain / Mathlib pin:** `leanprover/lean4:v4.37.1`, Mathlib `v4.37.1` (`58f6e1abecd1dd1ec62c854c5c1d0aa266502bcf`, 5 direct imports isolated in `Genson.OrderBand`)
- **Heartbeat budget:** global `maxHeartbeats = 200000` in `lean/lakefile.toml`; zero `set_option` overrides
- **Frozen reference hashes (unchanged):**
  - `research/data/lean_vectors.json`: `f0282eaacddb92f95f9d0d41d044b67b5ef318463584408e16f675600e77eaf9`
  - `research/AXIOMS.txt`: `b5548c59e9425ff6c44412c650473ef733b2875fbae6e8524a0406f3d9410f33`
- **Reproducible receipts (this directory):** [`audit.py`](2026-12-27-lean-absorb-parity-and-layer2-semantics/audit.py), [`d1_absorb_parity_census.json`](2026-12-27-lean-absorb-parity-and-layer2-semantics/d1_absorb_parity_census.json), [`layer2_census.json`](2026-12-27-lean-absorb-parity-and-layer2-semantics/layer2_census.json), [`layer2_axioms_71.txt`](2026-12-27-lean-absorb-parity-and-layer2-semantics/layer2_axioms_71.txt), [`layer2_axioms_new.txt`](2026-12-27-lean-absorb-parity-and-layer2-semantics/layer2_axioms_new.txt), [`layer2_differential_summary.json`](2026-12-27-lean-absorb-parity-and-layer2-semantics/layer2_differential_summary.json)

## 2. D1: Exact all-fuel absorb parity restoration

During the earlier `97d793f` distillation, the structurally recursive rewrite of `Ref.shippedAbsorbAux` / `Ref.shippedAbsorbStrategy` had shifted from the frozen `69993b0e` two-decrements-per-nesting-level fuel step to a single-decrement step. Checkpoint `a3aca89` restores the exact two-decrement behavior in `lean/Genson/Reference.lean` and formalizes the comparison in `lean/Genson/AbsorbParity.lean`:

- **Universal parity (`∀ f : Nat`):** embeds the verbatim `69993b0e` well-founded mutual block under `Frozen.{absorbStratAux, absorbProps, insertOrAbsorb, shippedAbsorbStrategy, shippedAbsorbAux}` and proves `shippedAbsorbAux_eq_frozen`, `insertOrAbsorb_eq_frozen`, `absorbProps_eq_frozen`, `absorbStratAux_eq_frozen`, and `shippedAbsorbStrategy_eq_frozen` by strong induction on `f` (`0`, `1`, `f'' + 2`).
- **Preserved drift witnesses:** embeds the verbatim `97d793f` single-decrement definitions under `Drift.*` and proves:
  - `ce_absorb_fuel_zero_strategy_drift` (at `f = 0`, `Ref`/`Frozen` leave `nodeAW` untouched while `Drift` mutates it),
  - `ce_absorb_fuel_two_nesting_drift` (at `f = 2`, `Ref`/`Frozen` leave inner `"a"` as `.empty` after `2 → 1 → 0` while `Drift` populates `"a": nodeIntW` after `2 → 1`),
  - `ce_absorb_fuel_boundary_drift` (combined parity + divergence witness).
- **Documentation corrections:** updated stale Mathlib notes in `lean/README.md` and `research/distillation/PASS-B-LIBRARY-MAP.md` (removing unused `List.Sublist.pairwise`, clarifying `String.instLinearOrder` synthesis and the 2-step absorb recursion).
- **Independent D1 review:** `research/distillation/D1-PARITY-REVIEW.md` returned `PASS WITH NOTES` (0 blocking findings).

## 3. Layer-2 and Avro semantics (D2–D5)

All four remaining Layer-2 obligations were added in `lean/Genson/Layer2.lean` and `lean/Genson/Avro.lean` without modifying `Ref.rewriteObjects`, `Ref.finalizeShipped`, or frozen `research/data/lean_vectors.json` / `research/AXIOMS.txt`.

- **D2 — Bare-object map conversion at `map_threshold == 0` (`Layer2.lean`):** models `map_inference.rs:225-233, 270-398` (`isObjectType`, root gate `!(isRoot && cfg.noRootMap)`, `force_field_types` blocking, `force_scalar_promotion` precedence, outer nullability preservation, `threshold > 0` invariance, idempotence, and `anyOf` bypassing `noRootMap`).
- **D3 — Anonymous `__string` array-item promotion and union flattening (`Layer2.lean`):** models `unification.rs:633-767, 809-1092` and `map_inference.rs:167-222` using structurally recursive `UnifyOps` + `unifyOps` (zero `WellFounded.fix`): `makeNullableShipped` vs `makeNullableClean`, `kindsClash`, stable rank sorting in `typeUnionBranches`, `unifyIntoArrayAux` (anonymous `""` prefix), `collectRecordFieldsD3` (`unified_anyofs` deferral), `processAnyOfUnionsAux` (including the field-name leak bug), `normaliseValFull`, and `prune_sensors_finalizeFull_exact` against `genson-cli/tests/data/prune_sensors.jsonl`.
- **D4 — All-array map-value unification and halves split (`Layer2.lean`):** models `map_inference.rs:569-629` and `unification.rs:16-25, 247-251, 316-397, 432-509, 592-627, 1139-1255`: `promotionFieldName`, `hasStrictArrayType`/`strictArrayItems?`, `unifyMapSchemasWith`, `unifyMapsBesideNullValuesWith`, `unifyFieldHalvesWith` (`len >= 50 && !needsScalarPromo`), `all empty records -> map(string)`, and `normaliseNullable := id` (matching `unification.rs:16-25`, which does not unwrap `{"anyOf":[{"type":"null"}, T]}` objects).
- **D5 — Avro conversion boundary (`Avro.lean`):** strictly separates:
  - **Layer A (`prepareForAvro`):** exact mirror of `genson-core/src/schema/core.rs:209-330` with universal structural-induction proofs (`noUntypedArray_prepareForAvro`, `noEmptyObject_prepareForAvro`, `prepareForAvro_idempotent`, `prepareForAvro_eliminates_empty_object`), concrete acceptance/scalar-wrap witnesses, and two counterexamples (`core.rs:289` and pass non-commutativity).
  - **Layer B (`toAvroCore` + `avroToArrowType` + `avroToPolarsType`):** pure model reconciled against `avrotize 0.2.0` (`integer ↦ int`, `number ↦ float`, optional fields prepend `null` without default, `avroGenericType` modeling the leading primitive prefix of `avrotize`'s 10-element `GENERIC_TYPE`) and `genson-core/src/parquet.rs:525-603`, with structurally recursive universal proofs (`avroToArrowType_isSome_of_clean`, `avroToArrowType_polars_agree`, `avroToArrowType_none_of_ref`, `avroToArrowType_union_picks_first_non_null`).
  - **Layer C (`AvrotizeExternalContract`):** explicit hypothesis structure with zero bare `: Prop` placeholders and **zero Lean `axiom` declarations** (`h1_clean_on_prepared`, `h2_shape_agrees_up_to_record_names` modulo record `name` sanitization via `avroSameShape`, and `h3_generic_first_non_null_boolean`). `endToEnd_avro_arrow_total_under_contract` chains Layer B and Layer C lemmas to establish totality, Arrow agreement up to record names, Arrow/Polars parity, and `GENERIC_TYPE` lowering to `Boolean` conditionally on the contract.

## 4. Epistemic separation

The four layers of evidence are kept strictly separate; finite vectors are **never** presented as a refinement proof of shipped Rust or `avrotize 0.2.0`.

### (a) Kernel-proved Lean theorems
- `layer2_axioms_71.txt`: **71/71** legacy audited theorems valid, strictly within `{propext, Classical.choice, Quot.sound}`. Relative to frozen `research/AXIOMS.txt`, two theorems tightened their footprints:
  - `Genson.BinTree.reduce_eq_foldl`: `[propext, Quot.sound]` → `[propext]`
  - `Genson.Cost.evalCost_additive`: `[propext, Classical.choice, Quot.sound]` → `[propext]`
- `layer2_axioms_new.txt`: **79/79** D2–D5 audited theorems (9 D2 + 14 D3 + 16 D4 + 40 D5) valid, strictly within `{propext, Classical.choice, Quot.sound}`.
- `layer2_census.json` / `layer2_axioms.txt`: **2,834** elaborated public theorems (1,011 non-internal), `axioms_declared: 0`, `non_standard_axiom_theorems: []`.
- Zero active `sorry`, `admit`, `native_decide`, `axiom`, `set_option`, `partial`, `unsafe`, `implemented_by`, `extern`, or user-written `opaque` across `lean/Genson/`.

### (b) External library assumptions (`avrotize 0.2.0`)
- Captured solely as parameters of `Genson.Avro.AvrotizeExternalContract` (zero Lean `axiom` declarations).
- Scope assumptions outside the core model (documented, not axiomatized): root wrapping for arrays/maps/empty records, ignoring local `base_uri`, and nesting depth `< 40` to avoid `avrotize`'s generic cutoff.

### (c) Proved shipped-code bug counterexamples
- **D1 (`AbsorbParity.lean`):** `ce_absorb_fuel_zero_strategy_drift`, `ce_absorb_fuel_two_nesting_drift`, `ce_absorb_fuel_boundary_drift` (exposing the `97d793f` single-decrement drift).
- **D3 (`Layer2.lean`):**
  - `ce_makeNullable_shipped_drops_null_on_multitype` (`unification.rs:754-767`),
  - `ce_processAnyOfUnions_leaks_field_name` (`map_inference.rs:202-208`),
  - `ce_unifyAnyOf_non_monotone_in_null` (`unification.rs:920-924`),
  - `ce_coerceStrings_residual_string_promotion`.
- **D4 (`Layer2.lean`):**
  - `ce_unifyArraySchemas_drops_outer_null` (`unification.rs:392`),
  - `ce_unifiedValues_missing_items_vs_nullable_asymmetry` (`map_inference.rs:595` vs `unification.rs:361`),
  - `ce_unifyFieldSchemas_seq_vs_halves_mixed_scalars` (25 `int` + 25 `str`),
  - `ce_unifyFieldSchemas_seq_vs_halves_maps` (25 `map(recA)` + 25 `map(recB)`),
  - `ce_checkUnifiableSchemas_all_empty_records_map_string` (`unification.rs:1166-1169`).
- **D5 (`Avro.lean`):**
  - `ce_prepareForAvro_misses_nullable_empty_array` (`core.rs:289`),
  - `ce_prepareForAvro_passes_non_commutative` (`f2 ∘ f1 ≠ f1 ∘ f2`).

### (d) Finite differential and held-out evidence (empirical only)
- `cargo test --release -- --nocapture` in `research/semantics_check`: **11/11 passed in 2.90s**, zero warnings in `semantics_check` (one inherited manifest warning from `genson-core/Cargo.toml`).
- **36 Layer-2 vectors** (`research/data/lean_layer2_vectors.json`): D2 (9 total: 8 live, 1 model-only), D3 (15 total: 12 live, 3 model-only), D4 (12 total: 10 live, 2 model-only); all 30 live vectors match `genson-core` in both `GENSON_PARALLEL=0` and `GENSON_PARALLEL=1`.
- **15/15 real held-out dataset configs** (`kw_norm_exact=15/15`, identical byte counts across full/seq/par; `exact_seq = false` on 10/15 due to JSON keyword ordering only): `claims.parquet` (56,425 / 51,882 B), `labels.parquet` (59,653 / 224 B), `claims_fixture.json` (7,257 / 2,458 B), `claims_fixture_x4.jsonl` (56,425 / 51,882 B), `prune_sensors.jsonl` (442 B), `chunk_ddminv2_REDUCED.jsonl` (5,510 / 2,533 B), `chunk_x750_t30_REDUCED_REWRITTEN.jsonl` (2,142 / 1,935 B), `x1818_L12.jsonl` (98,751 / 87,946 B).
- **6/6 Lean/Rust Avro prep vectors** (exact `f2 ∘ f1` and `f1 ∘ f2` match).
- **16/16 live Avro checks** against `genson-core` + `avrotize 0.2.0` + `avro_record_fields`/`avro_to_arrow_type`, including two notable empirical findings:
  - Case 05a vs 05b: live `[{"a":[]},{"a":null}]` emits `{"anyOf":[{"type":"array","items":{}},{"type":"null"}]}`, shielding it from `core.rs:289` and yielding Arrow `List(Null)`, whereas direct `{"type":["null","array"],"items":{}}` passed to `to_avro_schema` hits `core.rs:289` → `GENERIC_TYPE` → Arrow `List(Boolean)`.
  - Case 12: `avrotize 0.2.0` inlines duplicate identical nested records (`a: {x:1}`, `b: {x:1}`) as distinct named records (`arrow_ok=true`), while `avro_to_arrow_type` explicitly returns `Err("Unsupported Avro type: genson.Document.Sub")` when given a string record ref.
  - Case 14: root empty `{}` double-wraps as `record("document", [field("document", record("document_1", []))])`.
  - Cases 15–16: `prune_sensors.jsonl` (`avro=true`, 637 B, Arrow `fields=2` in both `kv` and `native` modes) and `chunk_ddminv2_REDUCED.jsonl` (`map_threshold=20, unify_maps=true, avro=true`, 7,581 B, Arrow `fields=ok(2)`).

## 5. Source and elaborated census progression

First-party library modules under `lean/Genson/` are measured separately from the root import module, harnesses, and Mathlib (5 direct imports, 348 transitive modules).

| Checkpoint | Modules | Lines | Code lines | Thm/lemma | Def-like | Direct Mathlib | Transitive Mathlib | Public thms (all) | User axioms | Elaborated opaques |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Frozen (`69993b0`) | 7 | 9,629 | 8,492 | 378 | 285 | 0 | 0 | — | 0 | 16 |
| Distilled (`97d793f`) | 7 | 8,588 | 7,455 | 349 | 298 | 5 | 348 | — | 0 | 16 |
| D1 parity (`a3aca89`) | 8 | 8,855 | 7,657 | 361 | 308 | 5 | 348 | 1,723 | 0 | 16 |
| D1–D5 final (`bb1e73f`) | 10 | 11,738 | 10,066 | 458 | 433 | 5 | 348 | 2,834 | 0 | 23* |

*\*All 23 `opaqueInfo` constants are compiler-generated mutual-`Repr` helpers (`instReprJSchema.repr_1..5`, `instReprJVal.repr_1..3`, `instReprShippedStrat.repr_1..4`, `instReprSummary.repr_1..4`, `instReprAvroSchema.repr_1..3`, `instReprArrowType.repr_1..2`, `instReprPolarsType.repr_1..2`). Zero user-written `opaque` declarations exist.*

Clean first-party Lean build (`rm -rf .lake/build && time -p lake build` on `7c17d5a`): **0 errors, 0 warnings, 1,329 jobs, `211.96s` real** (`Genson.Layer2`: `143s`, `Genson.Avro`: `13s`, `Genson.Algebra`: `25s`, `Genson.Reference`: `18s`, `Genson.AbsorbParity`: `4.2s`).

## 6. Independent Pass E2 review and follow-on obligations

The independent read-only Pass E2 combined review (`research/distillation/PASS-E2-REVIEW.md` at `bb1e73f`) returned **`PASS WITH NOTES`** with **zero blocking findings**. Non-blocking notes and follow-on obligations:

1. `research/semantics_check/src/avro_check.rs:360-364`: comment says it checks `SchemaInferenceResult::to_avro_schema` directly, whereas the block re-runs the local twin functions (live `to_avro_schema` is exercised in cases 05b and 09).
2. `lean/Genson/Layer2.lean:20`: stale `(added in next checkpoint)` comment next to D4.
3. `lean/Genson/Avro.lean:14-15`: clarify in the module docstring that the Layer A acceptance-preservation and scalar-wrap theorems are concrete / single-shape (while elimination and idempotence are universal).
4. `lean/README.md:32`: note that redirecting `AxiomsCheck.lean` into `../research/AXIOMS.txt` overwrites the frozen baseline hash (use `layer2_axioms_71.txt` for fresh audits).
5. Minor Layer-2 abstraction boundaries for future refinement: `unifyForcedMapsWith` delegates to Layer-1 `Ref.mapValueSchema` rather than the extended D3/D4 fallback (`map_inference.rs:138-154`), `unifyScalarSchemasFull` enforces strict length equality rather than `filter_map` drop (`unification.rs:409-413`), and scalar promotion in `unifyFieldSeq` passes `fieldName` directly rather than `promotion_field_name` (`unification.rs:285`).
6. Separate future programme: fixing the proved shipped-code bugs in `genson-core` (behind explicit semantic-change approval, not disguised as optimization), verifying or replacing `avrotize 0.2.0` to discharge `AvrotizeExternalContract`, and connecting the proved cost vocabulary to empirical performance projectors.
