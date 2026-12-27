# Checkpoint D1 — Independent Verification Review (`D1-PARITY-REVIEW`)

- **Branch:** `research/genson-lean-distillation`
- **Base commit:** `e3408ed76dc1acfce3d480c7c73cf8b8c063863c` (uncommitted working tree)
- **Scope:** Read-only verification of `lean/Genson/Reference.lean`, `lean/Genson.lean`, `lean/Genson/AbsorbParity.lean`, `lean/README.md`, `research/distillation/PASS-B-LIBRARY-MAP.md`, `research/distillation/d1_absorb_parity_census.json`, `research/distillation/d1_absorb_parity_axioms_71.txt`, and `research/distillation/d1_absorb_parity_axioms.txt`.
- **Verdict:** **`PASS WITH NOTES`**

---

## Summary of Checks

| # | Check | Status | Notes |
| --- | --- | --- | --- |
| 1 | Working tree diff (`Reference.lean`, `Genson.lean`, `README.md`, `PASS-B-LIBRARY-MAP.md`, `AbsorbParity.lean`) | PASS | Cleanly scoped; zero dangling references to `shippedAbsorbStrategyWith` in `lean/`. |
| 2 | `AbsorbParity.Frozen` vs `69993b0e:lean/Genson/Reference.lean` (lines 353–421) | PASS | Byte-for-byte identical except one omitted comment line. |
| 3 | `AbsorbParity.Drift` vs `97d793f:lean/Genson/Reference.lean` (lines 409–418, 431–432) | PASS | Exact single-helper substitution (`shippedAbsorbStrategyWith f` ≡ `shippedAbsorbStrategyStep (absorbStratWith f)`). |
| 4 | Universal parity theorems & drift counterexamples in `Genson.AbsorbParity` | PASS | All 5 parity theorems universal over `∀ f : Nat`; all 3 `ce_*` witnesses non-vacuous; zero forbidden keywords. |
| 5 | Documentation corrections (`lean/README.md`, `PASS-B-LIBRARY-MAP.md`) | PASS WITH NOTES | Accurate overall; one unused Mathlib lemma (`List.Sublist.pairwise`) added in `PASS-B-LIBRARY-MAP.md:17`. |
| 6 | Census & axiom receipts (`d1_absorb_parity_census.json`, `*_axioms_71.txt`, `*_axioms.txt`) | PASS | All counts match disk; 0 non-standard axioms across 71 legacy checks and 1,723 elaborated theorems. |

---

## Detailed Findings

### 1. Working Tree Diff & `lean/Genson/Reference.lean`
- `lean/Genson.lean` adds `public import Genson.AbsorbParity` immediately after `Genson.Reference`.
- `lean/Genson/Reference.lean` renames `shippedAbsorbStrategyWith` to `shippedAbsorbStrategyStep (stratFn : ShippedStrat → ShippedStrat → ShippedStrat)`, restores exact 2-decrements-per-nesting-level structural recursion in `shippedAbsorbAux` (`| 0`, `| 1`, `| f'' + 2`) and `absorbStratAux` (`| 0`, `| f + 1`), and redefines `shippedAbsorbStrategy f n s := shippedAbsorbStrategyStep (absorbStratAux f) n s`.
- `git grep -n "shippedAbsorbStrategyWith" lean/` returned no matches.
- `git diff 69993b0e5fd0709099bc516da7bea94d6b5db0e0 -- lean/Genson/Reference.lean` confirms only the module header, absorb block, `unifyFieldPairSeq`/`unifyFieldSchemasSeq`, and `rewriteObjectsAux`/`rewriteProps` differ from `69993b0e`; no unrelated helper definitions (`mergeExtraKw`, `schemaOrder`, `ShippedStrat.objSchemaKeys`, `ShippedStrat.newOfSameKind`, `ShippedStratList.ofList`, etc.) were modified.

### 2. Line-for-Line Comparison: `Genson.AbsorbParity.Frozen` vs `69993b0e`
`diff -u` between `git show 69993b0e5fd0709099bc516da7bea94d6b5db0e0:lean/Genson/Reference.lean` (lines 353–421) and `lean/Genson/AbsorbParity.lean` (lines 29–96) shows **exactly one line difference**:
- Omitted inline comment: `-- \`absorb_keywords_and_required\` (object.rs:613-648)` inside `absorbStratAux`.

All code lines, identifiers, pattern arms, recursive calls, and `termination_by` tuples (`(fuel, 0, 0)`, `(f, 4, sizeOf p2)`, `(f, 3, sizeOf p)`, `(f, 1, 0)`, `(f, 2, 0)`) match verbatim with zero syntactic or semantic drift.

### 3. Line-for-Line Comparison: `Genson.AbsorbParity.Drift` vs `97d793f`
- `diff -u` of `97d793f:lean/Genson/Reference.lean` lines 357–407 vs current `lean/Genson/Reference.lean` lines 357–407 confirms `insertOrAbsorbWith`, `absorbPropsWith`, and `absorbStratWith` are byte-for-byte identical, and `shippedAbsorbStrategyStep (absorbStratWith absorbNode)` differs from `shippedAbsorbStrategyWith absorbNode` solely by abstracting `absorbStratWith absorbNode` as `stratFn`.
- `diff -u` of `Drift.shippedAbsorbAux` (`AbsorbParity.lean:200-209`) vs `97d793f:lean/Genson/Reference.lean:409-418` shows only:
  - `shippedAbsorbStrategyWith (shippedAbsorbAux f')` → `shippedAbsorbStrategyStep (absorbStratWith (shippedAbsorbAux f'))`.
- `diff -u` of `Drift.shippedAbsorbStrategy` (`AbsorbParity.lean:211-212`) vs `97d793f:lean/Genson/Reference.lean:431-432` shows only:
  - `shippedAbsorbStrategyWith (shippedAbsorbAux f) n s` → `shippedAbsorbStrategyStep (absorbStratWith (shippedAbsorbAux f)) n s`.

Thus `Drift` is semantically identical to `97d793f`.

### 4. Theorems, Proofs & Forbidden-Construct Audit (`lean/Genson/AbsorbParity.lean`)
- **Universal parity theorems** (no side conditions, no fuel bounds, non-vacuous):
  - `shippedAbsorbAux_eq_frozen : ∀ (f : Nat) (a b : ShippedNode), Ref.shippedAbsorbAux f a b = Frozen.shippedAbsorbAux f a b` (proved via `Nat.strongRecOn f` with arms `0`, `1`, `f'' + 2`).
  - `insertOrAbsorb_eq_frozen (f : Nat) (k : String) (v2 : ShippedNode) (p : ShippedProps) : Ref.insertOrAbsorb f k v2 p = Frozen.insertOrAbsorb f k v2 p`
  - `absorbProps_eq_frozen (f : Nat) (p1 p2 : ShippedProps) : Ref.absorbProps f p1 p2 = Frozen.absorbProps f p1 p2`
  - `absorbStratAux_eq_frozen (f : Nat) (own other : ShippedStrat) : Ref.absorbStratAux f own other = Frozen.absorbStratAux f own other`
  - `shippedAbsorbStrategy_eq_frozen (f : Nat) (n : ShippedNode) (s : ShippedStrat) : Ref.shippedAbsorbStrategy f n s = Frozen.shippedAbsorbStrategy f n s`
- **Boundary counterexamples** (non-vacuous concrete witnesses):
  - `ce_absorb_fuel_zero_strategy_drift`: at `f = 0` on `nodeAW` and `stratB2W`, proves `Ref = Frozen`, `Ref = nodeAW`, and `Drift ≠ Ref` (via `decide`).
  - `ce_absorb_fuel_two_nesting_drift`: at `f = 2` on `.empty` and `nodeAW`, proves `Ref = Frozen`, `Ref` leaves inner `"a"` as `.empty`, `Drift` populates `"a": nodeIntW`, and `Drift ≠ Ref` (via `decide`).
  - `ce_absorb_fuel_boundary_drift`: combines the two universal parity statements with both concrete drift disequalities.
- **Forbidden-construct scan** across `lean/Genson/AbsorbParity.lean` and `lean/Genson/Reference.lean`: zero occurrences of `sorry`, `admit`, `native_decide`, `axiom`, `opaque`, `set_option`, `unsafe`, `implemented_by`, `extern`, or `partial` in code (only prose mentions of `sorry`, `admit`, and `native_decide` on lines 15–16 of `AbsorbParity.lean`).

### 5. Documentation Accuracy (`lean/README.md`, `PASS-B-LIBRARY-MAP.md`)
- **`lean/README.md`:** Matches `lean/lake-manifest.json` (`mathlib` `v4.37.1`, rev `58f6e1abecd1dd1ec62c854c5c1d0aa266502bcf`), `lean/lakefile.toml` (`maxHeartbeats = 200000`), `d1_absorb_parity_census.json` (5 direct Mathlib imports isolated in `Genson.OrderBand`), `lean/Genson/OrderBand.lean` (`strLt_iff_lt`, `SortedLT := xs.Pairwise strLt`, `BinTree.reduce_eq_prod`/`reduce_eq_foldl`), `lean/Genson/Algebra.lean` (`early_map_commit_homogeneous_exact'` + retained frozen corollary `early_map_commit_homogeneous_exact`), and `lean/AxiomsCheck.lean` (71 `#print axioms` checks).
- **`research/distillation/PASS-B-LIBRARY-MAP.md`:**
  - All 5 Mathlib module paths match `lean/Genson/OrderBand.lean:3-7` and `d1_absorb_parity_census.json`.
  - `Setoid`/`Quotient` core `Init` note is accurate (`Mathlib.Order.Setoid.Basic` is not imported).
  - `strLt := a.toList < b.toList`, `strLt_iff_lt`, `String.lt_iff_toList_lt`, `SortedLT := xs.Pairwise strLt`, `List.Perm.eq_of_pairwise'`, `List.perm_ext_iff_of_nodup`, and `List.Pairwise.filter` match `lean/Genson/OrderBand.lean`.
  - `List.prod_eq_foldl`, `List.prod_append`, `List.prod_flatten`, `List.Perm.prod_eq`, `List.sum_eq_foldl`, and `List.sum_append` are all used across `Algebra.lean`, `OrderBand.lean`, and `CostVocab.lean`.

### 6. Census & Axiom Receipts
- **`research/distillation/d1_absorb_parity_census.json`:**
  - Every module's `lines` matches `len(path.read_text().splitlines())` (`AbsorbParity`: 259, `Algebra`: 4050, `CostVocab`: 303, `Counterexamples`: 973, `LowerBounds`: 1209, `OrderBand`: 418, `Reference`: 1191, `Syntax`: 452).
  - `source_totals` match per-module sums (`modules: 8`, `lines: 8855`, `code_lines: 7657`, `theorem_or_lemma: 361`, `def_like: 308`, `distinct_direct_mathlib_imports: 5`).
  - Delta vs `after_census.json`: +1 module, +267 lines, +202 code lines, +12 theorems/lemmas, +10 defs; `elaborated_first_party_constants` 4853 → 5056, `first_party_modules` 8 → 9, `public_theorems_all` 1644 → 1723, `public_theorems_non_internal` 569 → 599; `axioms_declared: 0`, `opaques_declared: 16` (unchanged), `non_standard_axiom_theorems: []`.
- **`research/distillation/d1_absorb_parity_axioms_71.txt`:** Byte-for-byte identical to `after_axioms_71.txt`. Joining the 3 wrapped lines yields exactly 71 entries (70 depending only on subsets of `{propext, Classical.choice, Quot.sound}`, plus `Genson.mergeKeys_not_comm` depending on no axioms). Zero non-standard axioms.
- **`research/distillation/d1_absorb_parity_axioms.txt`:** All 1,723 lines parsed cleanly (`unparsed=0`, `non_std=0`). Distinct axiom sets: `{}`, `{propext}`, `{Quot.sound}`, `{Quot.sound, propext}`, `{Classical.choice, propext}`, `{Classical.choice, Quot.sound, propext}`. All 8 public `Genson.AbsorbParity` theorems appear with `[Classical.choice, Quot.sound, propext]`.

---

## Blocking Findings
None.

## Non-Blocking Findings
1. **`research/distillation/PASS-B-LIBRARY-MAP.md:17`:** Lists `List.Sublist.pairwise` under `Mathlib.Data.List.Pairwise`, but `List.Sublist.pairwise` is not directly referenced anywhere in `lean/Genson/*.lean` or `lean/*.lean` (it replaced `List.Pairwise.eq_of_mem_iff` in the D1 diff). Remove or mark as unused/indirect.
2. **`lean/Genson/OrderBand.lean:15-16` (pre-existing):** Module header docstring still describes `strLt` and `SortedLT` as `thin aliases over Mathlib's LinearOrder String (<) and List.Pairwise (· < ·)` rather than `a.toList < b.toList` and `xs.Pairwise strLt` (lines 88–109 are already accurate).
3. **`research/distillation/PASS-B-LIBRARY-MAP.md:19,35` (minor phrasing):** `String.instLinearOrder` is not explicitly named in source (it is synthesized via typeclass search for `String.<` in `strLt_iff_lt`), and `Reference.lean`'s `shippedAbsorbAux` specifically uses 2-step structural recursion (`| 0 | 1 | f'' + 2`) to preserve exact parity with `69993b0e`.
