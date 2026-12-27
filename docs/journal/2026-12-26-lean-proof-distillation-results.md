# Lean proof distillation results: `genson-core` mathematical foundation

26 December 2026. Readback of the five-pass distillation procedure specified in [`docs/journal/2026-12-26-lean-proof-distillation.md`](2026-12-26-lean-proof-distillation.md), executed on the isolated research branch `research/genson-lean-distillation` starting from the frozen baseline `research/genson-lean-foundation@69993b0e5fd0709099bc516da7bea94d6b5db0e0`. No production crate, CI workflow, or frozen baseline commit was modified.

## 1. Pins and exact SHAs

- **Prospective journal (`master`):** `4b4406a741829a749a8a0e1574363201d423aa6d`
- **Frozen baseline (untouched):** `research/genson-lean-foundation` @ `69993b0e5fd0709099bc516da7bea94d6b5db0e0`
- **Distillation branch (final):** `research/genson-lean-distillation` @ `e3408ed76dc1acfce3d480c7c73cf8b8c063863c`
  - Audited Lean code & receipts: `97d793f546db157de6041ced271f9f05ccb0b522`
  - Intermediate checkpoints: Pass A (`35c7092`), Pass B (`266598c`), C1 (`91e4620`), C2 (`5c8c90b`), C3 (`361c166`), receipts (`97d793f`), Pass E report (`e3408ed`)
- **Lean toolchain:** `leanprover/lean4:v4.37.1` (commit `6be762c4573d467cf3159beda61a8e74cc269a36`)
- **Mathlib pin:** `v4.37.1` (`58f6e1abecd1dd1ec62c854c5c1d0aa266502bcf`), prebuilt oleans cached
- **Heartbeat budget:** explicit `maxHeartbeats = 200000` in `lean/lakefile.toml`; zero `set_option` overrides anywhere in `lean/`
- **Frozen reference hashes (unchanged):**
  - `research/data/lean_vectors.json`: `f0282eaacddb92f95f9d0d41d044b67b5ef318463584408e16f675600e77eaf9`
  - `research/AXIOMS.txt`: `b5548c59e9425ff6c44412c650473ef733b2875fbae6e8524a0406f3d9410f33`
- **Reproducible audit artifacts (this directory):** [`audit.py`](2026-12-26-lean-proof-distillation-results/audit.py), [`baseline_census.json`](2026-12-26-lean-proof-distillation-results/baseline_census.json), [`after_census.json`](2026-12-26-lean-proof-distillation-results/after_census.json), [`after_axioms_71.txt`](2026-12-26-lean-proof-distillation-results/after_axioms_71.txt), [`after_axioms_summary.txt`](2026-12-26-lean-proof-distillation-results/after_axioms_summary.txt)

## 2. Before / after source and elaborated census

First-party library modules under `lean/Genson/` are measured separately from the root import module, verification harnesses, and imported dependencies (including Mathlib). Transitive imported modules are reported in their own table below.

### Source census (`lean/Genson/`, 7 modules)

| Module | Before lines | After lines | Delta | Before code | After code | Before thm/lemma | After thm/lemma | Before def-like | After def-like | Direct Mathlib imports |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `Genson.Algebra` | 4,065 | 4,050 | −15 | 3,734 | 3,693 | 197 | 206 | 76 | 86 | 0 |
| `Genson.Counterexamples` | 1,695 | 973 | −722 | 1,494 | 799 | 63 | 39 | 15 | 15 | 0 |
| `Genson.LowerBounds` | 1,391 | 1,209 | −182 | 1,263 | 1,094 | 56 | 43 | 11 | 11 | 0 |
| `Genson.Reference` | 1,166 | 1,183 | +17 | 971 | 980 | 0 | 0 | 95 | 101 | 0 |
| `Genson.OrderBand` | 558 | 418 | −140 | 463 | 325 | 41 | 40 | 19 | 16 | 0 → 5 |
| `Genson.Syntax` | 448 | 452 | +4 | 329 | 331 | 11 | 11 | 57 | 57 | 0 |
| `Genson.CostVocab` | 306 | 303 | −3 | 238 | 233 | 10 | 10 | 12 | 12 | 0 |
| **Total (7 modules)** | **9,629** | **8,588** | **−1,041 (−10.8%)** | **8,492** | **7,455 (−12.2%)** | **378** | **349 (−29)** | **285** | **298 (+13)** | **0 → 5** |

*(Note: the prospective journal counted 286 def-like declarations in the baseline; `audit.py`'s regex counts 285 top-level `def`/`abbrev`/`structure`/`inductive`/`class`/`instance` declarations and matches the journal on modules=7, lines=9,629, code_lines=8,492, and theorem_or_lemma=378. Across all 11 modified files under `lean/`, `git diff --stat` is 800 insertions(+), 1,570 deletions(−).)*

### Elaborated environment & imported-module census (counted separately)

| Metric | Baseline (`69993b0`) | After (`97d793f`) | Delta |
| --- | ---: | ---: | ---: |
| First-party modules (`Genson` + 7 submodules) | 8 | 8 | 0 |
| Imported modules total (external/core/Mathlib) | 678 | 2,380 | +1,702 |
| Imported Mathlib modules (transitive, separate) | 0 | 348 | +348 |
| Elaborated first-party constants | 5,101 | 4,853 | −248 (−4.9%) |
| Public theorems (all elaborated) | 1,877 | 1,644 | −233 (−12.4%) |
| Public theorems (non-internal names) | 621 | 569 | −52 |
| Private theorems | 923 | 877 | −46 |
| Public definitions | 1,716 | 1,713 | −3 |
| Private definitions | 392 | 426 | +34 |
| Inductives / constructors / recursors | 29 / 119 / 29 | 29 / 119 / 29 | 0 |
| Axioms declared | 0 | 0 | 0 |
| Opaques declared (`deriving Repr` helpers only) | 16 | 16 | 0 |
| Constants reachable from public theorems | 1,627 | 1,649 | +22 |
| Public theorems using non-standard axioms | **0** | **0** | 0 |

All 16 `opaques_declared` were inspected directly in the elaborated Lean environment and confirmed to be auto-generated `deriving Repr` helpers (`instReprJSchema.repr_{1..5}` and `instReprJVal.repr_{1..3}` in `Genson.Syntax`, `instReprShippedStrat.repr_{1..4}` in `Genson.Reference`, and `instReprSummary.repr_{1..4}` in `Genson.Algebra`), with zero mathematical opaques.

## 3. Build times, heartbeat compliance, and differential checks

| Check | Baseline | After | Notes |
| --- | --- | --- | --- |
| Clean first-party `lake build` | `real 44.57s`, `user 62.53s`, `sys 11.76s` (19 jobs) | `real 47.47s`, `user 72.47s`, `sys 13.62s` (1,323 jobs) | Mathlib oleans cached; +2.9s wall time; 0 errors, 0 warnings |
| Per-module build times (`after_build.log`) | — | `Algebra` 20s, `Reference` 13s, `Counterexamples` 6.2s, `LowerBounds` 5.8s, `Syntax` 4.8s, `CostVocab` 3.4s, `OrderBand` 2.6s, `Genson` 796ms | `Counterexamples` dropped from 10s → 6.2s (5.2s incremental); `LowerBounds` 9.4s → 5.8s (3.7s incremental) |
| Heartbeat limit | Default 200,000 (implicit) | Explicit `maxHeartbeats = 200000` in `lean/lakefile.toml` | 0 `set_option` overrides anywhere in `lean/` |
| `lake env lean AxiomsCheck.lean` | 71/71 pass | 71/71 pass (exact name & order match) | Two theorems strictly dropped axioms (see Section 5) |
| `lake env lean --run Vectors.lean` vs `lean_vectors.json` | Byte-identical | Byte-identical | Empty `diff -u` |
| `lake exe genson_vectors` vs `lean_vectors.json` | Byte-identical | Byte-identical | Empty `diff -u` |
| Rust `semantics_check` (`cargo test --release && cargo run --release`) | Pass | Pass | 100% pass; `research/data/heldout_census.json` byte-identical |
| Forbidden tokens (`sorry`, `admit`, `axiom`, `native_decide`) | Prose comments only | Prose comments only | Verified across `lean/Genson/` |

## 4. Mathlib reuse and material rewrites

All 5 direct Mathlib imports are isolated in `Genson.OrderBand` (using Lean 4.37 `module` / `public import` / `@[expose] public section` headers, eliminating module-system warnings):

- `Mathlib.Algebra.Group.Defs`
- `Mathlib.Algebra.BigOperators.Group.List.Basic`
- `Mathlib.Data.List.Pairwise`
- `Mathlib.Data.List.Sort`
- `Mathlib.Data.String.Basic`

*(Note: `Setoid` and `Quotient` come from Lean core `Init`, so `Mathlib.Order.Setoid.Basic` was not needed.)*

| Module | Material rewrite | Library declarations reused | Rationale |
| --- | --- | --- | --- |
| `OrderBand.lean` | Replaced bespoke `strLtList` / `SortedLT` proofs with Mathlib `String` order and `List.Pairwise`; generalized `BinTree.reduce_eq_foldl` over `[Monoid M]` | `String.lt_iff_toList_lt`, `List.Pairwise`, `List.Pairwise.of_cons`, `List.rel_of_pairwise_cons`, `List.Pairwise.filter`, `List.Sublist.pairwise`, `List.Perm.eq_of_pairwise'`, `List.perm_ext_iff_of_nodup`, `List.prod_eq_foldl`, `List.prod_append` | Keeps `strLt a b := a.toList < b.toList` kernel-decidable for `decide` while proving `strLt_iff_lt : strLt a b ↔ a < b` against Mathlib's `LinearOrder String`; drops `strLtList_{irrefl,trans,trichotomy}` |
| `CostVocab.lean` | Rewrote `evalCost_additive` in 2 lines | `List.sum_eq_foldl`, `List.sum_append` | Eliminates bespoke accumulator-shift induction; axiom footprint drops from `[propext, Classical.choice, Quot.sound]` to `[propext]` |
| `Reference.lean` | Replaced `WellFounded.fix` mutual blocks for `shippedAbsorbAux`, `unifyFieldPairSeq`/`unifyFieldSchemasSeq`, and `rewriteObjectsAux` with structural recursion on `fuel` via higher-order `*With` helpers | Structural `Nat` recursion | Removes ~560+ lines of `.eq_def` unfolding boilerplate in downstream proofs; see Section 6 Note 1 for the subtle `shippedAbsorbAux` fuel-boundary note |
| `Counterexamples.lean` | Deleted `eval_absorb_*`, `eval_unify*`, and `eval_rewrite*` unfolding lemmas; witnesses reduce directly via `rfl`/`decide` | — | Largest source reduction (−722 lines, −42.6%) and faster build while preserving all 14 `ce_*` public theorems verbatim, including `CE8` (`ce_early_forced_map_diverges`) |
| `LowerBounds.lean` | Deleted 8 `rewriteProps_*`/`rewriteObjects_*`/`any_*_false` unfolding lemmas; collapsed 6 `mem_*_bareTypeList` lemmas into one `mem_bareTypeList_iff` | `List.Pairwise.nil`, `List.pairwise_singleton` | Removes 182 lines of duplicated boilerplate and accelerates compilation |
| `Algebra.lean` | Added `instance : Monoid WFSummary`, `WFSummary.fold`/`fold_val`, `instance WFSummary.setoid : Setoid WFSummary`, `abbrev SemSummary := Quotient WFSummary.setoid`, `instance : CommMonoid SemSummary`, `SemSummary.mul_self`, `SemSummary.ofWF_prod`; distilled `treeReduce_eq_fold`, `fold_append`, `fold_partition`, `fold_perm_semEq`; sharpened `early_map_commit_homogeneous_exact'` (dropping unused `_hnoUnify`, retaining original as 1-line corollary); replaced private `list_map_inj` with `hf.list_map`; factored `SimNum`/`SimArr`/`SimObj` + `sim_append_*`/`sim_set_*` out of `simulates_step` | `Monoid`, `CommMonoid`, `List.prod_append`, `List.prod_flatten`, `List.prod_eq_foldl`, `List.Perm.prod_eq`, `Function.Injective.list_map`, core `Setoid` / `Quotient` | Expresses both the exact order-sensitive left-regular band (`WFSummary`) and the order-insensitive quotient (`SemSummary`, commutative idempotent monoid) using standard algebraic typeclasses; replaces the 45-line manual `List.Perm` induction in `fold_perm_semEq` with `List.Perm.prod_eq` |
| `Syntax.lean` | Added Lean 4.37 module headers; removed `private` on `renderTypeField`, `renderStrArray`, `renderObjFields` | — | Required for exposed `JSchema.toJson` under Lean 4.37 `module` semantics |

## 5. Public theorem signatures and axiom inventory

- **Shared public theorem signatures:** **212 / 212** identical (whitespace-normalized) between `69993b0` and `97d793f` (`Syntax` 11, `OrderBand` 38, `Algebra` 126, `CostVocab` 10, `LowerBounds` 13, `Counterexamples` 14).
- **Removed internal/superseded declarations:** `strLtList_{irrefl,trans,trichotomy}` (replaced by `strLt` + `strLt_iff_lt`), private `list_map_inj`, and private `eval_*` / `rewrite*` / `mem_*_bareTypeList` unfolding helpers.
- **New public declarations:** `BinTree.reduce_eq_prod`, `strLt_iff_lt`, `WFSummary.fold`, `WFSummary.fold_val`, `instance : Monoid WFSummary`, `instance WFSummary.setoid : Setoid WFSummary`, `SemSummary`, `SemSummary.ofWF`, `SemSummary.ofVal`, `instance : CommMonoid SemSummary`, `SemSummary.mul_self`, `SemSummary.ofWF_prod`, `early_map_commit_homogeneous_exact'` (with frozen `early_map_commit_homogeneous_exact` retained as a 1-line corollary).
- **`CE8` (`ce_early_forced_map_diverges`):** retained verbatim in `lean/Genson/Counterexamples.lean:695-759`, still capturing the `GENSON_PARALLEL=0` vs `1` divergence.
- **Legacy 71-theorem audit (`AxiomsCheck.lean`):** exact 71/71 name and order match. Exactly two theorems changed, both strictly *dropping* axioms:
  - `Genson.BinTree.reduce_eq_foldl`: `[propext, Quot.sound]` → `[propext]`
  - `Genson.Cost.evalCost_additive`: `[propext, Classical.choice, Quot.sound]` → `[propext]`
- **Full public theorem axiom audit ([`after_axioms_summary.txt`](2026-12-26-lean-proof-distillation-results/after_axioms_summary.txt)):** **1,644 / 1,644** elaborated public theorems depend solely on `{propext, Classical.choice, Quot.sound}` (`0` non-standard):
  - `[]`: 822
  - `[Classical.choice, Quot.sound, propext]`: 499
  - `[Classical.choice, propext]`: 264
  - `[propext]`: 53
  - `[Quot.sound, propext]`: 4
  - `[Quot.sound]`: 2

## 6. Independent Pass E review findings

An independent read-only Pass E review of `research/genson-lean-distillation@97d793f546db157de6041ced271f9f05ccb0b522` against `69993b0e5fd0709099bc516da7bea94d6b5db0e0` is recorded verbatim in `research/distillation/PASS-E-REVIEW.md` on `research/genson-lean-distillation` (`e3408ed76dc1acfce3d480c7c73cf8b8c063863c`).

- **Overall verdict:** **`PASS WITH NOTES`**
- **Blocking findings:** **None.**
- **Non-blocking observations:**
  1. **Subtle fuel-boundary difference in `Ref.shippedAbsorbAux` / `Ref.shippedAbsorbStrategy` (`lean/Genson/Reference.lean:409-432`):** Baseline decremented fuel by 2 per nesting level (via `shippedAbsorbAux` → `shippedAbsorbStrategy` → `absorbStratAux`) and treated `shippedAbsorbStrategy 0` as a no-op on existing strategies. The distilled version decrements fuel by 1 per nesting level and runs `absorbStratWith (shippedAbsorbAux 0)` at `f = 0`. Non-blocking because `shippedAbsorb` runs with `fuel = 64` (exact agreement for all depths ≤ 31) and all counterexamples (`CE2`, `CE3`) and `lean_vectors.json` match. Both `unifyFieldPairSeq`/`unifyFieldSchemasSeq` and `rewriteObjectsAux`/`rewriteProps` are exact for all `fuel : Nat`. A follow-on `0` guard matching `unifyFieldPairSeq` can restore strict all-`fuel` equality if desired.
  2. **Cosmetic documentation drift:** `lean/README.md:3` still mentions `"zero Mathlib"`, and `research/distillation/PASS-B-LIBRARY-MAP.md:19` lists `Mathlib.Order.Setoid.Basic` instead of `Mathlib.Data.List.Sort`.
  3. **Lean 4.37 module visibility adjustments:** `private` was removed on 3 JSON helpers in `Syntax.lean:343,348,351` and 8 witness docs (`docInt1`..`docA1B2_B`) in `Counterexamples.lean:39-46` so exposed definitions and public theorem types remain visible under `module` + `@[expose] public section`. No semantic change.
  4. **Segregated Mathlib accounting & preserved open obligations:** Confirmed 5 direct Mathlib imports isolated in `Genson.OrderBand`, 348 transitive Mathlib modules counted separately, zero edits to shipped crates/CI/frozen vectors, and all open Layer-2 obligations preserved in `PASS-A-SPEC-REVIEW.md`.

## 7. Open Layer-2 obligations and cost of extending

These obligations remain open follow-on semantics work (explicitly separated from this semantics-preserving distillation pass, never suppressed):

1. **Anonymous `__string` scalar promotion** on array items inside `anyOf` (observed on `prune_sensors.jsonl` under `default` config).
2. **`check_unifiable_item_schemas`** for all-array map values (observed under `wikidata_claims` on `P813`, `P31`, `P500`, `P248`).
3. **Bare-object `map_threshold == 0` map conversion** on `{"type": "object"}` (`"labels": {}` in `chunk_ddminv2_reduced_jsonl`).
4. **Avro target conversion** (`avrotize`) beyond JSON Schema Layer-2.
5. **Follow-on hygiene from Pass E:** restore strict all-`fuel` parity on `Ref.shippedAbsorbAux`/`shippedAbsorbStrategy` (Note 1) and refresh the two stale doc lines in `lean/README.md:3` and `PASS-B-LIBRARY-MAP.md:19`.

**Does distillation lower the cost of adding items 1–3?** Yes. Because `Reference.lean`'s `rewriteObjectsAux` and `unifyFieldPairSeq`/`unifyFieldSchemasSeq` are now structurally recursive on `fuel` without `WellFounded.fix`, new Layer-2 counterexamples and regression theorems for items 1–3 can be discharged directly by `rfl`/`decide` instead of writing bespoke `.eq_def` unfolding lemmas (which previously accounted for ~560 lines across `Counterexamples.lean` and `LowerBounds.lean`). Moreover, `Monoid WFSummary`, `CommMonoid SemSummary`, and Mathlib `List.Pairwise` infrastructure keep the Layer-1 algebraic core decoupled from Layer-2 extensions, and the sharpened `early_map_commit_homogeneous_exact'` removes an unnecessary `noUnify` obligation.

## 8. Reproducible commands

```bash
# On branch research/genson-lean-distillation @ e3408ed76dc1acfce3d480c7c73cf8b8c063863c
cd lean
export PATH="$HOME/.elan/bin:$PATH"

# 1. Clean first-party rebuild (preserving cached Mathlib oleans)
rm -rf .lake/build && { time -p lake build; }

# 2. Full source + elaborated census + all-public-theorem axiom audit
python3 ../research/distillation/audit.py ../research/distillation/after

# 3. Legacy 71-theorem explicit axiom check
lake env lean AxiomsCheck.lean > ../research/distillation/after_axioms_71.txt

# 4. Byte-identical test vector checks (interpreted + compiled)
diff -u <(lake env lean --run Vectors.lean) ../research/data/lean_vectors.json
diff -u <(lake exe genson_vectors) ../research/data/lean_vectors.json

# 5. Rust semantic twin & exhaustive/Catalan/held-out dataset checks
cd ../research/semantics_check
CARGO_TARGET_DIR=../../target cargo test --release
CARGO_TARGET_DIR=../../target cargo run --release
```
