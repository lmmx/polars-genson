# Pass E — Independent Review & Acceptance Report

*Reviewer role:* Independent read-only review (did not perform the distillation rewrite)  
*Branch / HEAD:* `research/genson-lean-distillation` @ `97d793f546db157de6041ced271f9f05ccb0b522`  
*Frozen baseline:* `69993b0e5fd0709099bc516da7bea94d6b5db0e0`  
*Overall verdict:* **`PASS WITH NOTES`**

---

## 1. Summary Verdict

The distillation meets every core acceptance criterion with **zero blocking findings**: clean build under `maxHeartbeats = 200000` (0 errors, 0 warnings), zero `sorry`/`admit`/`native_decide`/custom axioms/`set_option` overrides, all 1,644 elaborated public theorems depending exclusively on `{propext, Classical.choice, Quot.sound}`, all 71 legacy audited theorem names preserved identically (with two strictly *fewer* axiom dependencies), all 212 shared public theorem signatures unchanged (whitespace-normalized), `CE8` (`ce_early_forced_map_diverges`) fully intact, all 16 `opaques_declared` verified directly as auto-generated `deriving Repr` helpers, zero changes to shipped crates or frozen vectors, and Mathlib imports tightly isolated to 5 direct imports in `Genson.OrderBand`.

One subtle **fuel-boundary behavioral difference** was identified in `Ref.shippedAbsorbAux` / `Ref.shippedAbsorbStrategy` (non-blocking at `shippedAbsorb`'s `fuel = 64` for depths ≤ 31, documented below) alongside two minor doc-drift items (`lean/README.md` and `PASS-B-LIBRARY-MAP.md`).

---

## 2. Blocking Findings

**None.**

---

## 3. Non-Blocking Observations / Follow-On Notes

1. **Subtle fuel-boundary difference in `Ref.shippedAbsorbAux` / `Ref.shippedAbsorbStrategy` (`lean/Genson/Reference.lean:409-432`):**
   - **Baseline (`69993b0e...`: `Reference.lean:350-420`):** `shippedAbsorbAux (f' + 1)` called `shippedAbsorbStrategy f'`, which called `absorbStratAux f'`, which matched `f'` as `f'' + 1` and decremented again to `f''` before calling `shippedAbsorbAux f''` (decrementing fuel by **2** per nesting level). At `f = 0`, `shippedAbsorbStrategy 0 n s` called `absorbStratAux 0 e s = e` (no-op on existing strategy, `s.newOfSameKind` on new strategy).
   - **HEAD (`Reference.lean:409-432`):** `shippedAbsorbAux (f' + 1)` binds `step := shippedAbsorbStrategyWith (shippedAbsorbAux f')`, decrementing fuel by **1** per nesting level instead of 2; and `shippedAbsorbStrategy 0 n s` executes `absorbStratWith (shippedAbsorbAux 0) e s`, which still merges `kw'`, `r'`, `num` kind, and inserts missing object keys with `.empty` values.
   - **Impact:** Non-blocking because `shippedAbsorb` runs with `fuel = 64` (`Reference.lean:434-435`), where both agree for all realistic depths (≤ 31), and all counterexamples (`CE2`, `CE3`) and `lean_vectors.json` match. By contrast, `unifyFieldPairSeq`/`unifyFieldSchemasSeq` (`Reference.lean:731-788`, via explicit `match f with | 0 => fun _ _ _ => none | f' + 1 => ...`) and `rewriteObjectsAux`/`rewriteProps` (`Reference.lean:930-1019`) are **exactly** equivalent to the baseline for all `fuel : Nat`.
   - **Follow-on note:** If strict all-`fuel` equality of `shippedAbsorbAux`/`shippedAbsorbStrategy` is ever desired, matching `f'` with a `0` guard (as done for `unifyFieldPairSeq`) would restore exact parity.

2. **Stale documentation headers (cosmetic doc drift):**
   - `lean/README.md:3` still states `"zero Mathlib"` after Mathlib `v4.37.1` was introduced in `Genson.OrderBand`.
   - `research/distillation/PASS-B-LIBRARY-MAP.md:19` lists `Mathlib.Order.Setoid.Basic` in its import table, whereas `lean/Genson/OrderBand.lean:3-7` actually imports `Mathlib.Data.List.Sort` (for `List.Perm.eq_of_pairwise'`) and does not import `Mathlib.Order.Setoid.Basic` (`Setoid`/`Quotient` come from Core/`Init`).

3. **Minor public-visibility expansion required by Lean 4.37 module system:**
   - `lean/Genson/Syntax.lean:343,348,351` removed `private` on `renderTypeField`, `renderStrArray`, `renderObjFields` (called by exposed `JSchema.toJson`).
   - `lean/Genson/Counterexamples.lean:39-46` removed `private` on `docInt1`, `docEmptyObj`, `docArr1`, `docA`, `docB`, `docAB`, `docA1B2_A`, `docA1B2_B` (referenced by public counterexample theorem statements such as `docA` at line 324) under `module` + `@[expose] public section`. No semantic change.

4. **Module-by-module distillation balance:**
   - Total first-party source under `lean/Genson/` dropped **9,629 → 8,588 lines (−1,041, −10.8%)** and **8,492 → 7,455 code lines (−1,037, −12.2%)**:
     - `Counterexamples.lean`: 1,695 → 973 (−722)
     - `LowerBounds.lean`: 1,391 → 1,209 (−182)
     - `OrderBand.lean`: 558 → 418 (−140)
     - `Algebra.lean`: 4,065 → 4,050 (−15; added `Monoid WFSummary`, `WFSummary.setoid`, `CommMonoid SemSummary`, `SemSummary.mul_self`, `SemSummary.ofWF_prod`, `WFSummary.fold`, `early_map_commit_homogeneous_exact'`, and `SimNum`/`SimArr`/`SimObj` helpers)
     - `CostVocab.lean`: 306 → 303 (−3)
     - `Syntax.lean`: 448 → 452 (+4, module header)
     - `Reference.lean`: 1,166 → 1,183 (+17, structural `*With` helpers)
   - `lean/` git diff stat across all 11 modified files: `800 insertions(+), 1570 deletions(-)`.

5. **Open Layer-2 obligations remain explicitly tracked (not suppressed):**
   - `research/distillation/PASS-A-SPEC-REVIEW.md:57-62,83` explicitly preserves all three open Layer-2 semantics obligations (plus Avro target conversion) as separate future work:
     1. Anonymous `__string` scalar promotion on array items inside `anyOf`
     2. `check_unifiable_item_schemas` for all-array map values
     3. Bare-object `map_threshold == 0` map conversion on `{"type": "object"}`

6. **Transitive Mathlib footprint properly segregated:**
   - Direct Mathlib imports: **5** (all in `Genson.OrderBand`: `Mathlib.Algebra.Group.Defs`, `Mathlib.Algebra.BigOperators.Group.List.Basic`, `Mathlib.Data.List.Pairwise`, `Mathlib.Data.List.Sort`, `Mathlib.Data.String.Basic`).
   - Transitive Mathlib modules: **348** (`imported_modules_total`: 2,380 vs baseline 678), reported separately from the 8 first-party modules (`Genson` + 7 submodules) in `research/distillation/after_census.json`.

---

## 4. Acceptance Checklist Table

| Criterion | Status | Evidence |
| --- | --- | --- |
| Clean git state & expected HEAD | PASS | Branch `research/genson-lean-distillation`, HEAD `97d793f546db157de6041ced271f9f05ccb0b522`, working tree clean |
| `lean/` diff inspected across all 7 modules, `Genson.lean`, `lakefile.toml` | PASS | `git diff --stat 69993b0e5...HEAD -- lean/`: 11 files, `800 insertions(+), 1570 deletions(-)` |
| `OrderBand.lean` Mathlib integration & `strLt_iff_lt` | PASS | `lean/Genson/OrderBand.lean:3-7` (5 imports); `strLt := a.toList < b.toList`, `strLt_iff_lt` via `String.lt_iff_toList_lt.symm`; `SortedLT := xs.Pairwise strLt`; `List.Pairwise.of_cons`, `List.rel_of_pairwise_cons`, `List.Perm.eq_of_pairwise'`, `List.perm_ext_iff_of_nodup`, `List.Pairwise.filter`; `BinTree.reduce_eq_prod` + `reduce_eq_foldl` corollary |
| `Reference.lean` structural fuel recursion equivalence | PASS w/ Note | `unifyFieldPairSeq`/`unifyFieldSchemasSeq` (`Reference.lean:731-788`) and `rewriteObjectsAux`/`rewriteProps` (`Reference.lean:930-1019`) exact for all `fuel`; `shippedAbsorbAux`/`shippedAbsorbStrategy` (`Reference.lean:409-432`) differ at fuel boundary (decrement 1 vs 2; `f=0` strategy step), see Note 1 |
| `Algebra.lean` `Monoid WFSummary`, `CommMonoid SemSummary`, `simulates_step`, `early_map_commit_homogeneous_exact'` | PASS | `instance : Monoid WFSummary` (`Algebra.lean:1018-1023`), `WFSummary.fold`/`fold_val` (1033-1039), `treeReduce_eq_fold` / `fold_append` / `fold_partition` (1042-1079), `WFSummary.setoid` & `SemSummary` & `CommMonoid SemSummary` & `SemSummary.mul_self` & `SemSummary.ofWF_prod` (1528-1569), `fold_perm_semEq` via `List.Perm.prod_eq` (1572-1578), `early_map_commit_homogeneous_exact'` + frozen corollary `early_map_commit_homogeneous_exact` (2431-2470), `SimNum`/`SimArr`/`SimObj` + `sim_append_*`/`sim_set_*` (3130-3204), `typeAtom_name_injective.list_map` (3660) |
| `CostVocab.lean` & `Syntax.lean` | PASS | `evalCost_additive` uses `List.sum_eq_foldl` + `List.sum_append` (`CostVocab.lean:161-164`); `Syntax.lean` module header + `private` removed on 3 JSON helpers (`Syntax.lean:343,348,351`) for Lean 4.37 module system |
| Public theorem names & exact types preserved vs baseline | PASS | 212/212 shared public theorem signatures identical (whitespace-normalized): Syntax 11, OrderBand 38, Algebra 126, CostVocab 10, LowerBounds 13, Counterexamples 14. Only removed: `strLtList_{irrefl,trans,trichotomy}` (replaced `strLtList`). Added: `reduce_eq_prod`, `strLt_iff_lt`, `SemSummary.mul_self`, `SemSummary.ofWF_prod`, `WFSummary.fold_val`, `early_map_commit_homogeneous_exact'` |
| `CE8` (`ce_early_forced_map_diverges`) intact | PASS | `lean/Genson/Counterexamples.lean:695-759`: statement unchanged, proved cleanly via `hS1`, `hS2`, `hS12`, `rfl`, `decide` |
| 71 legacy audited theorems (`AxiomsCheck.lean` / `AXIOMS.txt` vs `after_axioms_71.txt`) | PASS | Exact 71/71 name & order match (`exact_order_match=True`). Only 2 diffs: `Genson.BinTree.reduce_eq_foldl` dropped `Quot.sound` (`[propext, Quot.sound]` → `[propext]`); `Genson.Cost.evalCost_additive` dropped `Classical.choice, Quot.sound` (`[propext, Classical.choice, Quot.sound]` → `[propext]`) |
| Full axiom audit (`after_axioms.txt`) | PASS | 1,644/1,644 public theorems use only `{propext, Classical.choice, Quot.sound}`; `non_standard_axiom_theorems: []` |
| Forbidden token scan (`sorry`, `admit`, `native_decide`, `axiom`, `set_option`, `opaque`) | PASS | `git grep` over `lean/`: zero proof/option hits (only doc comments, `AuditEnv.lean` match arms, and `lean/README.md`) |
| Build hygiene & heartbeat cap | PASS | `lean/lakefile.toml:8` sets `maxHeartbeats = 200000`; `research/distillation/after_build.log`: `Build completed successfully (1323 jobs)`, `real 47.47s`, 0 errors, 0 warnings |
| All 16 `opaques_declared` verified | PASS | Verified directly via Lean env inspection: `instReprShippedStrat.repr_{1..4}` (Reference), `instReprJSchema.repr_{1..5}` & `instReprJVal.repr_{1..3}` (Syntax), `instReprSummary.repr_{1..4}` (Algebra); 0 mathematical opaques |
| Mathlib import hygiene & module accounting | PASS | 5 direct Mathlib imports (all in `Genson.OrderBand`); 348 transitive Mathlib modules accounted separately from 8 first-party modules (`after_census.json`) |
| Shipped crates, CI, & frozen vectors untouched | PASS | `git diff 69993b0e5...HEAD -- genson-core genson-cli polars-genson-py polars-jsonschema-bridge Cargo.toml Cargo.lock .github research/data/` is empty; SHA-256 `lean_vectors.json` = `f0282eaacddb92f95f9d0d41d044b67b5ef318463584408e16f675600e77eaf9`, `AXIOMS.txt` = `b5548c59e9425ff6c44412c650473ef733b2875fbae6e8524a0406f3d9410f33` |
| No semantic weakening & open Layer-2 obligations preserved | PASS | All top-level statements preserved; `early_map_commit_homogeneous_exact` kept alongside sharpened `early_map_commit_homogeneous_exact'`; 3 open Layer-2 obligations documented in `PASS-A-SPEC-REVIEW.md:57-62,83` |

---

*Note: All checks performed were strictly read-only. No repository files were modified.*
