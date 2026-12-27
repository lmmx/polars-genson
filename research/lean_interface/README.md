# Stage 3: Lean 4 Cost Interface & CFAR Empirical Bridge

Integrates the frozen `v2.1.0-cfar` execution interface (`research/interface/`) with the exact
abstract cost semantics of `research/genson-lean-foundation@69993b0e5fd0709099bc516da7bea94d6b5db0e0`
(`Genson.CostVocab`, `Genson.Algebra`, `Genson.LowerBounds`, 6 stages / 39 ops / 14 `WorkMetrics`).

## Strict Layer Separation
- **Layer A — Machine-checked mathematical identities (`CostInterface.lean`)**:
  Compiled cleanly against `leanprover/lean4:v4.37.1` (`lake build Genson.CostInterface` — 0 errors,
  0 warnings, 0 `sorry`/`admit`/`native_decide`). Every theorem audited in
  [`results/lean_axioms_check.txt`](results/lean_axioms_check.txt): strictly a subset of
  `{propext, Classical.choice, Quot.sound}` (or axiom-free).
- **Layer B — Empirical hardware physics & residuals (`bridge.py`, Stage 2 artifacts)**:
  Actual VM wall time, Callgrind BTB/predictor gap, cache/L3 capacity, `MiMalloc` small-alloc and
  purge delay, Rayon serial fraction/imbalance, and register-spill stack traffic are kept strictly
  outside Lean as empirical observations.

## Machine-Checked Theorems (`Genson.CostInterface`)
- `evalCost_stage_partition`: exact additive 6-stage cost partition (zero double-counting).
- `IntermediateOverhead.totalCost_eq_sum`, `net_rewrite_saving_iff`, `intermediate_kills_saving`:
  forces explicit `build + admit + fallback + drop` charging for any new intermediate representation.
- `propInserts_not_shape_invariant`: concrete 4-document witness showing `sampleLeftTree` and
  `sampleBalTree` yield identical `Summary` and identical `treeMerges = 3`, yet `propInserts` is
  `1` vs `2` — proving `treeMerges` alone is not a faithful proxy for allocation/insertion work.
- `dedup_leafConstructions_le`, `dedup_dominates_leaves_and_merges`: exact dedup-first upper bound
  on leaves and merges (dedup lookup/hash overhead explicitly excluded and charged via
  `IntermediateOverhead`).
- `amdahl_makespan_lower_bound`, `serial_floor_lower_bound`: exact `Nat` work-span and serial-floor
  bounds.
- `ExactRefinement`, `tracedTree_exact_refinement`, `tracedDedup_exact_refinement`,
  `exactRefinement_preserves_baseSchema`, `exactRefinement_preserves_finalize`.

## Generated Artifacts
- [`results/lean_build.log`](results/lean_build.log) — `lake build Genson.CostInterface` output.
- [`results/lean_axioms_check.txt`](results/lean_axioms_check.txt) — `#print axioms` audit for all 17 theorems.
- [`results/op_stage_bridge.{json,tsv}`](results/op_stage_bridge.tsv) — all 39 ops / 6 stages mapped to shipped `genson-core` stages, CFAR observables, Layer A refs, and Layer B limits.
- [`results/work_metrics_predictiveness.{json,tsv}`](results/work_metrics_predictiveness.tsv) — all 14 `WorkMetrics` fields classified alongside 6 critical empirical effects outside `WorkMetrics`.
- [`results/candidate_mechanisms.{json,tsv}`](results/candidate_mechanisms.tsv) — 10 Pareto-ranked mechanisms (admissible targets vs Lean-refuted shortcuts) with Gate 1 (Lean admissibility) and Gate 2 (CFAR empirical share).

## Reproducing
```bash
# 1. Verify Lean 4 module & axioms against detached 69993b0 worktree
git worktree add --detach /tmp/genson-lean-wt 69993b0e5fd0709099bc516da7bea94d6b5db0e0
cp research/lean_interface/CostInterface.lean /tmp/genson-lean-wt/lean/Genson/CostInterface.lean
(cd /tmp/genson-lean-wt/lean && lake build Genson.CostInterface && lake env lean CostInterfaceAxioms.lean)

# 2. Regenerate CFAR <-> Lean bridge tables
python3 research/lean_interface/bridge.py
```
