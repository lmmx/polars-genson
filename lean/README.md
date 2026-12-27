# `gensonSpec`: Lean 4 Foundation for `genson-core`

Lean `4.37.1` formalization using pinned Mathlib `v4.37.1` (`58f6e1abecd1dd1ec62c854c5c1d0aa266502bcf`, 5 direct imports isolated in `Genson.OrderBand`; zero `sorry`, zero `admit`, zero `native_decide`, zero custom axioms, global `maxHeartbeats = 200000`) of the shipped `genson-core` JSON schema inference algorithm at `master` (`7b97888a734f96d6ccd568a9b6c2d59821e59be3`) and pre-fix `research/perf-archaeology` (`5d32c9ab970462992be551eefe953068c4bda643`).

## Module Map

| File | Contents |
|---|---|
| `Genson/Syntax.lean` | Core AST (`NumKind`, `CompoundTag`, `TypeAtom`, `JVal`, `JSchema`, `Config`) and deterministic JSON serializers preserving key, keyword, and `anyOf` order. |
| `Genson/OrderBand.lean` | Idempotent left-regular band (`mergeKeys`), kernel-decidable `strLt` (`strLt_iff_lt : strLt a b ↔ a < b` against Mathlib `LinearOrder String`), `SortedLT` over `List.Pairwise`, sorted required-key intersection (`reqInter`), `dedupFirst`/`dedupFirstBy`, and `BinTree.reduce_eq_prod` / `reduce_eq_foldl`. |
| `Genson/Reference.lean` | Executable reference model of shipped `genson-core`: `shippedAddObject`, `shippedAbsorb` (structurally recursive with exact 2-decrements-per-nesting-level fuel semantics), `shippedAddBuilderAuto`, `shippedNodeToSchema`, `finalizeShipped`, unification (`master` and `5d32c9ab`), and `normaliseVal`. |
| `Genson/AbsorbParity.lean` | Exact all-fuel equivalence proofs (`∀ f : Nat`) reconciling `Ref.shippedAbsorbAux`/`shippedAbsorbStrategy` with frozen `69993b0e` plus boundary counterexamples exposing the `97d793f` single-decrement drift. |
| `Genson/Algebra.lean` | Valid replacement sufficient-statistics algebra (`Summary`, `WFSummary` with `Monoid`, `SemSummary` quotient `CommMonoid`): idempotence, left-regularity, `SemEq` commutativity, partition invariance via `List.prod`, `fold_perm_semEq` via `List.Perm.prod_eq`, `dedupFirst`, soundness (`Summary.fold_sound`), `early_map_commit_homogeneous_exact'` (and retained frozen corollary), and exact structural simulation of `Ref.shippedSeqBuild`. |
| `Genson/CostVocab.lean` | 6-stage, 39-op atomic cost vocabulary (`Stage`, `Op`, `WorkMetrics`, `CostModel`), traced evaluators, and proved structural identities (`treeMerges = k - 1`, `u - 1 ≤ n - 1`, `evalCost_additive`). |
| `Genson/LowerBounds.lean` | Myhill-Nerode minimality (`summary_minimal`, `sem_minimal`), `canonicalize`, and 8 concrete lower-bound impossibility witnesses (`lb_*`). |
| `Genson/Counterexamples.lean` | 14 machine-checked counterexample theorems (`ce_*`) covering all 12 bug/non-monoid families. |
| `Genson/Layer2.lean` | D2 bare-object map conversion (`map_threshold == 0`), D3 anonymous `__string` array-item promotion / union flattening / `makeNullableShipped` vs `makeNullableClean`, D4 all-array map-value unification / `promotionFieldName` / `len >= 50` halves split, plus shipped-bug counterexamples and `prune_sensors` exact theorem. |
| `Genson/Avro.lean` | D5 Avro conversion boundary: Layer A exact `prepareForAvro` (`core.rs:209-330`, universal elimination/idempotence + 2 counterexamples), Layer B pure `toAvroCore` + structural `avroToArrowType`/`avroToPolarsType` (`parquet.rs:525-603`, universal totality/parity), and Layer C concrete `AvrotizeExternalContract` (zero Lean `axiom` declarations). |
| `Genson.lean` | Root library re-exporting all modules. |
| `AxiomsCheck.lean` | `#print axioms` audit script for the 71 legacy audited theorems. |
| `AxiomsCheckLayer2.lean` | `#print axioms` audit script for all 79 D2–D5 Layer-2 and Avro theorems. |
| `Vectors.lean` | Executable `genson_vectors` exporting canonical JSON test vectors to `research/data/lean_vectors.json`. |
| `Layer2Vectors.lean` | Executable `genson_layer2_vectors` exporting 36 D2–D4 differential vectors and 6 Avro Layer A prep vectors to `research/data/lean_layer2_vectors.json`. |

## Commands

Run from `lean/`:

```bash
export PATH="$HOME/.elan/bin:$PATH"
lake build
lake env lean AxiomsCheck.lean > ../research/AXIOMS.txt
lake env lean AxiomsCheckLayer2.lean > ../research/distillation/layer2_axioms_new.txt
lake exe genson_vectors > ../research/data/lean_vectors.json
lake env lean --run Layer2Vectors.lean > ../research/data/lean_layer2_vectors.json
```
