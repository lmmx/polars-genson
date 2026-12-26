# `gensonSpec`: Lean 4 Foundation for `genson-core`

Pure core Lean `4.37.1` formalization (zero Mathlib, zero `sorry`, zero `admit`,
zero `native_decide`, zero custom axioms) of the shipped `genson-core` JSON schema
inference algorithm at `master` (`7b97888a734f96d6ccd568a9b6c2d59821e59be3`) and
pre-fix `research/perf-archaeology` (`5d32c9ab970462992be551eefe953068c4bda643`).

## Module Map

| File | Contents |
|---|---|
| `Genson/Syntax.lean` | Core AST (`NumKind`, `CompoundTag`, `TypeAtom`, `JVal`, `JSchema`, `Config`) and deterministic JSON serializers preserving key, keyword, and `anyOf` order. |
| `Genson/OrderBand.lean` | Idempotent left-regular band (`mergeKeys`), sorted required-key intersection (`reqInter`), `dedupFirst`/`dedupFirstBy`, and binary reduction tree (`BinTree`) laws. |
| `Genson/Reference.lean` | Executable reference model of shipped `genson-core`: `shippedAddObject`, `shippedAbsorb`, `shippedAddBuilderAuto`, `shippedNodeToSchema`, `finalizeShipped`, unification (`master` and `5d32c9ab`), and `normaliseVal`. |
| `Genson/Algebra.lean` | Valid replacement sufficient-statistics algebra (`Summary`, `WFSummary`): monoid, idempotence, left-regularity, `SemEq` commutativity, partition invariance, `dedupFirst`, soundness (`Summary.fold_sound`), `early_map_commit_homogeneous_exact`, and exact structural simulation of `Ref.shippedSeqBuild`. |
| `Genson/CostVocab.lean` | 6-stage, 39-op atomic cost vocabulary (`Stage`, `Op`, `WorkMetrics`, `CostModel`), traced evaluators, and proved structural identities (`treeMerges = k - 1`, `u - 1 ≤ n - 1`, `evalCost_additive`). |
| `Genson/LowerBounds.lean` | Myhill-Nerode minimality (`summary_minimal`, `sem_minimal`), `canonicalize`, and 8 concrete lower-bound impossibility witnesses (`lb_*`). |
| `Genson/Counterexamples.lean` | 14 machine-checked counterexample theorems (`ce_*`) covering all 12 bug/non-monoid families. |
| `Genson.lean` | Root library re-exporting all 7 modules. |
| `AxiomsCheck.lean` | `#print axioms` audit script for every major theorem. |
| `Vectors.lean` | Executable `genson_vectors` exporting canonical JSON test vectors to `research/data/lean_vectors.json`. |

## Commands

Run from `lean/`:

```bash
export PATH="$HOME/.elan/bin:$PATH"
lake build
lake env lean AxiomsCheck.lean > ../research/AXIOMS.txt
lake exe genson_vectors > ../research/data/lean_vectors.json
```
