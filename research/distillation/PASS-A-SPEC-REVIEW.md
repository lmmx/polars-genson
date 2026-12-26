# Pass A — Specification Review, Elaborated Audit & Dependency Spine

*Frozen baseline:* `research/genson-lean-foundation` @ `69993b0e5fd0709099bc516da7bea94d6b5db0e0`  
*Toolchain:* `leanprover/lean4:v4.37.1` (commit `6be762c4573d467cf3159beda61a8e74cc269a36`)  
*Frozen vector SHA-256:* `research/data/lean_vectors.json` = `f0282eaacddb92f95f9d0d41d044b67b5ef318463584408e16f675600e77eaf9`  
*Frozen legacy axiom audit SHA-256:* `research/AXIOMS.txt` = `b5548c59e9425ff6c44412c650473ef733b2875fbae6e8524a0406f3d9410f33`  
*Raw receipts:* [`baseline_census.json`](baseline_census.json), [`baseline_axioms.txt`](baseline_axioms.txt)

---

## 1. Clean Baseline Build & Source/Elaborated Census

- **Clean rebuild (`lake clean && time -p lake build`):** `real 44.57s`, `user 62.53s`, `sys 11.76s`, `19` jobs, `0` errors, `0` warnings.
- **Heartbeat budget:** zero `set_option` overrides anywhere in `lean/`; the baseline already builds under Lean 4's default `maxHeartbeats = 200000`.
- **Source census** (first-party modules under `lean/Genson/`, excluding root `Genson.lean`, harnesses, and dependencies):

| Module | Lines | Code lines | Theorem / lemma | Def-like | Direct Mathlib imports |
| --- | ---: | ---: | ---: | ---: | ---: |
| `Genson.Algebra` | 4,065 | 3,734 | 197 | 76 | 0 |
| `Genson.Counterexamples` | 1,695 | 1,494 | 63 | 15 | 0 |
| `Genson.LowerBounds` | 1,391 | 1,263 | 56 | 11 | 0 |
| `Genson.Reference` | 1,166 | 971 | 0 | 95 | 0 |
| `Genson.OrderBand` | 558 | 463 | 41 | 19 | 0 |
| `Genson.Syntax` | 448 | 329 | 11 | 57 | 0 |
| `Genson.CostVocab` | 306 | 238 | 10 | 12 | 0 |
| **Total (7 modules)** | **9,629** | **8,492** | **378** | **285** | **0** |

*(Note: the prospective journal reported 286 def-like declarations; `audit.py`'s regex counts 285 top-level def/abbrev/structure/inductive/class/instance declarations and agrees exactly on modules=7, lines=9,629, code_lines=8,492, theorem_or_lemma=378.)*

- **Elaborated environment census (`lean/AuditEnv.lean`):**
  - `first_party_modules`: 8 (`Genson` + 7 submodules)
  - `imported_modules_total`: 678 (`Init`/`Std`/`Lean` core; `imported_mathlib_modules`: 0)
  - `elaborated_first_party_constants`: 5,101
  - `public_theorems_all`: **1,877** (`public_theorems_non_internal`: 621), `private_theorems`: 923
  - `public_defs`: 1,716, `private_defs`: 392, `inductives`: 29, `ctors`: 119, `recursors`: 29
  - `axioms_declared`: 0
  - `opaques_declared`: 16 — **all 16** are auto-generated `deriving Repr` helpers (`instReprJSchema.repr_{1..5}`, `instReprJVal.repr_{1..3}`, `instReprShippedStrat.repr_{1..4}`, `instReprSummary.repr_{1..4}`), zero mathematical opaques.
  - `non_standard_axiom_theorems`: **`[]`** (0 of 1,877 public theorems depend on any axiom outside `{propext, Classical.choice, Quot.sound}`).
  - `reachable_from_public_thms`: 1,627 / 5,101 elaborated constants.

---

## 2. Independent Specification & Statement Review

Reviewing the frozen top-level contracts backwards from their conclusions reveals five concrete specification/representation findings (none suppressed):

1. **Depth precondition on simulation theorems (`Algebra.lean:4046-4057`):**
   - `toBaseSchema_fold_eq_shippedSeq` and `finalize_treeReduce_eq_shippedSeq` assume `∀ d ∈ docs, d.maxDepth ≤ 64` because `Ref.shippedSeqBuild` invokes `Ref.shippedAddObjectAux 64`.
   - The fuel-parameterized theorem `toBaseSchema_fold_eq_shippedSeqFuel` holds for *any* `fuel : Nat` with `d.maxDepth ≤ fuel`. The `64` bound is an artifact of the executable reference definition, not a limitation of `Summary` (which is structurally recursive with zero fuel).
2. **Correspondence boundary vs shipped `infer_json_schema_from_strings`:**
   - `Ref.shippedSeqBuild` models direct `SchemaBuilder::new(None)` + `add_object` (`genson_rs/builder.rs`, `strategy/*.rs`), emitting `["type", "properties", "required"]`.
   - Live `infer_json_schema_from_strings` (even under `GENSON_PARALLEL=0`) routes through `add_schema_from_object_par_iter` (`genson_rs/mod.rs:144-166`) → `builder.absorb(combined_builder)` → `ObjectStrategy::absorb_keywords_and_required`, placing `"properties"`/`"required"` ahead of `"type"` (`CE1`).
   - This distinction must remain explicit; `Summary` matches direct `add_object` byte-for-byte including keyword order, and matches `infer_json_schema_from_strings` on all semantic/property/union/required fields up to `CE1` keyword reordering.
3. **Unused hypothesis & narrow scope in `early_map_commit_homogeneous_exact` (`Algebra.lean:2423-2429`):**
   - The parameter `_hnoUnify : ∀ k ∈ k0 :: ks, cfg.isNoUnify k = false` is **unused** in the proof body because the homogeneous value branch in `Ref.mapValueSchema` (`Reference.lean:835`) returns before checking `noUnify`.
   - Moreover, the theorem states single-record `forcedMapValueSchema` equality rather than multi-row partition commutativity. During distillation we keep the exact frozen statement as a compatibility corollary and add the sharpened version dropping the unused hypothesis.
4. **Omitted real Layer-2 behaviors (open follow-on semantics obligations, NOT bugs to hide):**
   - Anonymous `__string` scalar promotion on array items inside `anyOf` (observed on `prune_sensors.jsonl` under `default` config).
   - `check_unifiable_item_schemas` for all-array map values (observed under `wikidata_claims` on `P813`, `P31`, `P500`, `P248`).
   - `map_threshold == 0` empty-object map conversion on bare `{"type": "object"}` (`"labels": {}` in `chunk_ddminv2_reduced_jsonl`).
   - Avro target conversion (`avrotize`) beyond JSON Schema Layer-2.
   - None of these affect Layer-1 `Summary` or `toBaseSchema_fold_eq_shippedSeq`.
5. **Unnecessary `WellFounded.fix` in fuel-bounded `Reference.lean` definitions:**
   - `shippedAbsorbAux` / `absorbStratAux` / `absorbProps` / `insertOrAbsorb` / `shippedAbsorbStrategy`, `rewriteObjectsAux` / `rewriteProps`, and `unifyFieldPairSeq` / `unifyFieldSchemasSeq` use `termination_by` well-founded recursion even though they already carry an explicit `fuel : Nat` parameter.
   - This forced ~600+ lines of manual `.eq_def` unfolding lemmas in `Counterexamples.lean` (lines 201–647) and `LowerBounds.lean` (lines 1119–1213). Rewriting them as clean structural recursion on `fuel` preserves exact operational semantics while collapsing manual unfolding boilerplate.

---

## 3. Largest Modules & Distillation Targets

From the Pass A declaration span profile:
- `Algebra.lean` (4,065 lines, 197 theorems): `simulates_step` (313 lines), `simulates_toBaseSchema` (271 lines), `Summary.combine_congr_semEq` (129 lines), `Summary.fits_ofVal` (110 lines), `accepts_of_fitsAt` (110 lines), `combine_left_regular_of_depth` (83 lines), `combine_assoc_of_depth` (68 lines), `canonical_eq_of_semEq` (61 lines).
- `Counterexamples.lean` (1,695 lines, 63 theorems): ~446 lines of parametric `eval_*` unfolding lemmas plus `ce_unify_record_pair_not_assoc_order` (153 lines), `ce_early_forced_map_diverges` (120 lines), `ce_addBuilder_auto_non_assoc_and_unsound` (103 lines).
- `LowerBounds.lean` (1,391 lines, 56 theorems): `summary_minimal_aux` (274 lines), `toBaseSchema_eq_imp_semEqAux` (93 lines), `lb_cannot_merge_keys_before_commit_general` (85 lines), 6 repeated `mem_*_bareTypeList` lemmas, 8 repeated `rewrite*` unfolding lemmas.
- `OrderBand.lean` (558 lines, 41 theorems): bespoke `strLtList`/`strLt` (~75 lines) and `SortedLT` (~90 lines) duplicating Lean/Mathlib `LinearOrder String` and `List.Pairwise (· < ·)`.
- `CostVocab.lean` (306 lines, 10 theorems): already compact; `evalCost_additive` can reuse `List.sum_append`.

---

## 4. Separation of Semantics-Preserving Refactor vs Semantic Extension

- **This distillation pass (Passes B–E):** strictly semantics-preserving. All 71 legacy audited theorems retain exact names and compatible signatures, `research/data/lean_vectors.json` remains byte-for-byte identical, and zero shipped Layer-1/Layer-2 semantics are weakened or dropped.
- **Future semantics extension (separate pass):** adding anonymous `__string` array-item promotion, `check_unifiable_item_schemas`, and bare-object `map_threshold == 0` map conversion to `Genson.Reference`.
