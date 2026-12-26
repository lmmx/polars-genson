# Pass B — Mathlib `v4.37.1` Integration & Library Replacement Map

*Pinned toolchain:* `leanprover/lean4:v4.37.1`  
*Pinned Mathlib:* `leanprover-community/mathlib4` tag `v4.37.1` (`58f6e1abecd1dd1ec62c854c5c1d0aa266502bcf`, prebuilt cache: 9,211/9,211 oleans via `lake exe cache get`)  
*Global options:* `autoImplicit = false`, `relaxedAutoImplicit = false`, `maxHeartbeats = 200000` ([`lean/lakefile.toml`](../../lean/lakefile.toml))

Every Mathlib declaration below was verified directly via `#check` / `#synth` against `v4.37.1`. No blanket `import Mathlib` is used; modules import only the minimal submodules they actually consume.

---

## 1. Targeted Mathlib Imports Used

| Submodule | Purpose |
| --- | --- |
| `Mathlib.Algebra.Group.Defs` | `Semigroup`, `MulOneClass`, `Monoid`, `CommMonoid` |
| `Mathlib.Algebra.BigOperators.Group.List.Basic` | `List.prod_eq_foldl`, `List.prod_append`, `List.prod_flatten`, `List.Perm.prod_eq`, `List.sum_eq_foldl`, `List.sum_append` |
| `Mathlib.Data.List.Pairwise` | `List.Pairwise`, `List.Pairwise.nodup`, `List.Pairwise.filter`, `List.Pairwise.of_cons`, `List.rel_of_pairwise_cons`, `List.Pairwise.eq_of_mem_iff` |
| `Mathlib.Data.String.Basic` | `String.instLinearOrder`, `String.decidableLT`, `String.lt_iff_toList_lt` |
| `Mathlib.Order.Setoid.Basic` | `Setoid`, `Quotient` conventions (`Quotient.lift₂`, `Quotient.sound`, `Quotient.exact`) |

---

## 2. Verified Replacement Map & Representation Boundaries

| Local baseline code | Verified Mathlib `v4.37.1` replacement | Boundary / Rationale |
| --- | --- | --- |
| `OrderBand.lean:90-167`: bespoke `strLtList`, `decStrLtList`, `strLt`, `strLtList_irrefl`, `strLtList_trans`, `strLtList_trichotomy`, `strLt_irrefl`, `strLt_trans`, `strLt_trichotomy` | `abbrev strLt (a b : String) : Prop := a < b` using `String.instLinearOrder`, `String.decidableLT`, `lt_irrefl`, `lt_trans`, `lt_trichotomy` | Exact semantic match: `String.lt_iff_toList_lt` reduces `a < b` to lexicographic `List Char` order (`Char.val.toNat`). Keeps `strLt` and `strLtB` aliases so every downstream signature stays compatible. |
| `OrderBand.lean:170-255`: bespoke inductive `SortedLT`, `SortedLT.tail`, `lt_of_mem`, `nodup`, `ext`, `filter` | `abbrev SortedLT (xs : List String) : Prop := xs.Pairwise (· < ·)` using `List.Pairwise.of_cons`, `List.rel_of_pairwise_cons`, `List.Pairwise.nodup`, `List.Pairwise.eq_of_mem_iff`, `List.Pairwise.filter` | Keeps executable `List String` representation for JSON emission (avoiding `Finset` noncomputability/order erasure) while discharging all strict-sorted-set invariants via standard Mathlib lemmas. |
| `OrderBand.lean:514-535`: monoid-like `BinTree.reduce_eq_foldl` | Generalized `BinTree.reduce_eq_prod` for `[Monoid M]` via `List.prod_eq_foldl` and `List.prod_append`, retaining `reduce_eq_foldl` as a corollary | Reuses Mathlib's `Monoid` / `List.prod` directly for both `WFSummary` and any future monoid. |
| `Algebra.lean:991-1095`: standalone `WFSummary` lemmas (`combine_empty_left/right`, `combine_assoc`) and manual `fold_append`/`fold_partition` | `instance : Monoid WFSummary` (+ `Std.Associative` / `Std.LawfulIdentity`) enabling `List.prod_append`, `List.prod_flatten`, `List.prod_eq_foldl` | **`WFSummary` is NOT a `CommMonoid`** because first-occurrence property & `compoundOrder` presentation order is observable (`mergeKeys_not_comm`, `CE4`). It is a `Monoid` with left-regular idempotent band laws (`mul_self`, `mul_left_regular`). |
| `Algebra.lean:1237-1575`: manual `Setoid` equivalence (`semEq_refl/symm/trans`), `combine_congr_semEq`, and ~120-line manual `List.Perm` induction for `fold_perm_semEq` | `instance WFSummary.setoid : Setoid WFSummary`, `abbrev SemSummary := Quotient WFSummary.setoid`, `instance : CommMonoid SemSummary` (+ `mul_self`), deriving `Summary.fold_perm_semEq` directly from `List.Perm.prod_eq` | Separates order-insensitive semantic quotient cleanly as a genuine Mathlib `CommMonoid`, keeping `WFSummary` order-exact. |
| `CostVocab.lean:154-168`: manual `hshift` accumulator induction inside `evalCost_additive` | `List.sum_eq_foldl` + `List.sum_append` | Direct 3-line proof reusing standard Mathlib list sum laws. |
| `Reference.lean`: `termination_by` well-founded recursion on fuel-bounded helpers (`shippedAbsorbAux`, `absorbStratAux`, `absorbProps`, `insertOrAbsorb`, `shippedAbsorbStrategy`, `rewriteObjectsAux`, `rewriteProps`, `unifyFieldPairSeq`, `unifyFieldSchemasSeq`) | Clean structural recursion on `fuel : Nat` (passing recursive callback into property helpers, matching `addFieldsToProps`) | Eliminates `WellFounded.fix` opacity so `Counterexamples.lean` and `LowerBounds.lean` unfold via `rfl`/`simp` instead of ~600+ lines of manual `.eq_def` boilerplate. |

---

## 3. Why Certain Local Structures Remain Bespoke

- **`JVal`, `JSchema`, `Summary` mutual inductives:** Pure executable ASTs with `DecidableEq`, `Repr`, and deterministic JSON serialization (`toJson`). Replacing `PropList` with `Finset` or `Finsupp` would erase observable first-seen key order and break executable vector generation (`genson_vectors`).
- **`mergeKeys` left-regular band:** Mathlib has `Semigroup`/`Monoid`/`CommMonoid`, not a dedicated first-seen ordered deduplicated union (`mergeKeys`), so keeping the 2-line definition in `OrderBand.lean` and proving its band laws is minimal and clear.
- **Dependency decision:** Pinning Mathlib `v4.37.1` with prebuilt oleans works cleanly offline after `lake exe cache get` (0 compilation of Mathlib from source) and gives direct reuse of `Monoid`, `CommMonoid`, `Quotient`, `List.Pairwise`, `List.Perm.prod_eq`, `List.prod_flatten`, and `String.instLinearOrder` while keeping `genson_vectors` executable.
