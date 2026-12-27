import Genson.Syntax
import Genson.OrderBand
import Genson.Algebra
import Genson.LowerBounds
import Genson.CostVocab

/-!
# `Genson.CostInterface`: Formal Cost Identities & Refinement Obligations

Integrates the `v2.1.0-cfar` execution interface with the exact abstract cost semantics of
`research/genson-lean-foundation@69993b0` (`Genson.CostVocab`, `Genson.Algebra`,
`Genson.LowerBounds`).

## Layer Separation
- **Layer A (this file, machine-checked):** exact additive stage accounting, explicit
  intermediate-overhead charging (`build`, `admit`, `fallback`, `drop`), shape-sensitivity
  of `propInserts` vs shape-invariance of `treeMerges`, dedup dominance on leaf/merge counts,
  exact Amdahl / serial-floor makespan lower bounds in `Nat`, and `ExactRefinement`
  obligations linking candidate implementations to `Summary.fold`, `toBaseSchema`, and
  `Summary.finalize`.
- **Layer B (empirical, outside Lean):** actual Haswell / KVM wall time, cache/TLB/branch
  predictor physics, allocator churn & `mimalloc` purge delay, Rayon spawn/barrier/imbalance
  costs. Those are measured by `research/distillate/` + `research/interface/`, NEVER asserted
  as Lean axioms.

Zero `sorry`, zero `admit`, zero `native_decide`, zero custom axioms.
-/

namespace Genson.CostInterface

open Genson
open Genson.Cost

/-! ## 1. Exact 6-Stage Additive Partition (Zero Double-Counting) -/

/-- Filter an operation trace to those belonging to a single `Stage`. -/
def stageOps (s : Stage) (ops : List Op) : List Op :=
  ops.filter (fun op => op.stage == s)

/-- Total abstract cost attributed to a single `Stage` under `CostModel m`. -/
def stageCost (m : CostModel) (s : Stage) (ops : List Op) : Nat :=
  evalCost m (stageOps s ops)

private theorem foldl_add_shift (xs : List Nat) (acc : Nat) :
    xs.foldl (· + ·) acc = acc + xs.foldl (· + ·) 0 := by
  induction xs generalizing acc with
  | nil => simp
  | cons x xs ih =>
      simp only [List.foldl_cons]
      rw [ih (acc + x), ih (0 + x)]
      omega

theorem evalCost_nil (m : CostModel) : evalCost m [] = 0 := rfl

theorem evalCost_cons (m : CostModel) (op : Op) (ops : List Op) :
    evalCost m (op :: ops) = m.weight op + evalCost m ops := by
  unfold evalCost
  simp only [List.map_cons, List.foldl_cons]
  rw [foldl_add_shift (ops.map m.weight) (0 + m.weight op)]
  omega

theorem stageCost_nil (m : CostModel) (s : Stage) : stageCost m s [] = 0 := rfl

theorem stageCost_cons (m : CostModel) (s : Stage) (op : Op) (ops : List Op) :
    stageCost m s (op :: ops) =
      (if op.stage == s then m.weight op else 0) + stageCost m s ops := by
  unfold stageCost stageOps
  simp only [List.filter_cons]
  by_cases h : op.stage == s
  · simp [h, evalCost_cons]
  · simp [h]

/-- **Exact 6-stage cost partition:** for any `CostModel` and any operation trace `ops`,
    the total cost equals the exact sum of the 6 disjoint stage costs (zero double-counting
    and zero unattributed ops). -/
theorem evalCost_stage_partition (m : CostModel) (ops : List Op) :
    evalCost m ops =
      stageCost m .validation ops +
      stageCost m .keyDiscovery ops +
      stageCost m .summaryConstruction ops +
      stageCost m .merge ops +
      stageCost m .finalization ops +
      stageCost m .normalization ops := by
  induction ops with
  | nil =>
      simp [evalCost_nil, stageCost_nil]
  | cons op ops ih =>
      rw [evalCost_cons, ih]
      simp only [stageCost_cons]
      cases op.stage <;> simp <;> omega

/-! ## 2. Explicit Intermediate-Overhead Charging -/

/-- Every candidate rewrite introducing a new intermediate representation must explicitly
    itemize its four overhead traces: construction (`buildOps`), admission check (`admitOps`),
    fallback path (`fallbackOps`), and teardown/drop (`dropOps`). -/
structure IntermediateOverhead where
  buildOps : List Op
  admitOps : List Op
  fallbackOps : List Op
  dropOps : List Op
  deriving DecidableEq, Repr

def IntermediateOverhead.allOps (oh : IntermediateOverhead) : List Op :=
  oh.buildOps ++ oh.admitOps ++ oh.fallbackOps ++ oh.dropOps

def IntermediateOverhead.totalCost (m : CostModel) (oh : IntermediateOverhead) : Nat :=
  evalCost m oh.allOps

/-- **Exact overhead decomposition:** total intermediate cost equals the sum of build, admit,
    fallback, and drop trace costs. -/
theorem IntermediateOverhead.totalCost_eq_sum (m : CostModel) (oh : IntermediateOverhead) :
    oh.totalCost m =
      evalCost m oh.buildOps +
      evalCost m oh.admitOps +
      evalCost m oh.fallbackOps +
      evalCost m oh.dropOps := by
  unfold IntermediateOverhead.totalCost IntermediateOverhead.allOps
  rw [evalCost_additive, evalCost_additive, evalCost_additive]

/-- **Net rewrite saving criterion:** a rewrite strictly beats `oldOps` iff its new core cost
    plus all four itemized intermediate overheads is strictly less than `oldOps`. -/
theorem net_rewrite_saving_iff (m : CostModel) (oldOps newOps : List Op)
    (oh : IntermediateOverhead) :
    evalCost m newOps + oh.totalCost m < evalCost m oldOps ↔
      evalCost m newOps +
        (evalCost m oh.buildOps + evalCost m oh.admitOps +
         evalCost m oh.fallbackOps + evalCost m oh.dropOps) < evalCost m oldOps := by
  rw [IntermediateOverhead.totalCost_eq_sum]

/-- **Intermediate overhead can erase a gross saving:** even when `newOps` is strictly cheaper
    than `oldOps`, if the intermediate's total overhead meets or exceeds the gross saving
    `evalCost m oldOps - evalCost m newOps`, the rewrite yields no net win. -/
theorem intermediate_kills_saving (m : CostModel) (oldOps newOps : List Op)
    (oh : IntermediateOverhead)
    (_hgross : evalCost m newOps < evalCost m oldOps)
    (hoh : evalCost m oldOps - evalCost m newOps ≤ oh.totalCost m) :
    ¬ (evalCost m newOps + oh.totalCost m < evalCost m oldOps) := by
  omega

/-! ## 3. Shape Sensitivity of `propInserts` vs Shape Invariance of `treeMerges` -/

private def sampleO1 : JVal := .obj (.cons "a" (.int 1) .nil)
private def sampleO2 : JVal := .obj (.cons "b" (.int 1) .nil)
private def sampleO3 : JVal := .obj (.cons "a" (.int 2) .nil)
private def sampleO4 : JVal := .obj (.cons "b" (.int 2) .nil)

private def sampleLeftTree : BinTree JVal :=
  .node (.node (.node (.leaf sampleO1) (.leaf sampleO2)) (.leaf sampleO3)) (.leaf sampleO4)

private def sampleBalTree : BinTree JVal :=
  .node (.node (.leaf sampleO1) (.leaf sampleO2)) (.node (.leaf sampleO3) (.leaf sampleO4))

/-- **Shape sensitivity witness:** `sampleLeftTree` and `sampleBalTree` flatten to the exact
    same 4-document sequence, compute the exact same `Summary`, and execute the exact same
    `treeMerges = 3` (consistent with `tracedTreeReduce_merges_eq`), yet `sampleLeftTree`
    performs strictly fewer `propInserts` (1 vs 2) than `sampleBalTree`. Therefore
    `treeMerges` alone is NOT a faithful proxy for allocation/insertion work. -/
theorem propInserts_not_shape_invariant :
    ∃ (tLeft tBal : BinTree JVal),
      tLeft.flatten = tBal.flatten ∧
      (tracedTreeReduce tLeft).1 = (tracedTreeReduce tBal).1 ∧
      (tracedTreeReduce tLeft).2.treeMerges = (tracedTreeReduce tBal).2.treeMerges ∧
      (tracedTreeReduce tLeft).2.treeMerges = 3 ∧
      (tracedTreeReduce tLeft).2.propInserts = 1 ∧
      (tracedTreeReduce tBal).2.propInserts = 2 ∧
      (tracedTreeReduce tLeft).2.propInserts < (tracedTreeReduce tBal).2.propInserts := by
  refine ⟨sampleLeftTree, sampleBalTree, ?_, ?_, ?_, ?_, ?_, ?_, ?_⟩
  · rfl
  · rw [tracedTreeReduce_result_eq, tracedTreeReduce_result_eq]
    have hf : sampleLeftTree.flatten = sampleBalTree.flatten := rfl
    rw [hf]
  · rfl
  · rfl
  · simp [sampleLeftTree, sampleO1, sampleO2, sampleO3, sampleO4,
      tracedTreeReduce, tracedCombine, WorkMetrics.add,
      Summary.ofVal, Summary.ofFieldList, Summary.singletonObj, Summary.obj,
      PropList.keys, PropList.hasKey]
  · simp [sampleBalTree, sampleO1, sampleO2, sampleO3, sampleO4,
      tracedTreeReduce, tracedCombine, WorkMetrics.add,
      Summary.ofVal, Summary.ofFieldList, Summary.singletonObj, Summary.obj,
      PropList.keys, PropList.hasKey]
  · simp [sampleLeftTree, sampleBalTree, sampleO1, sampleO2, sampleO3, sampleO4,
      tracedTreeReduce, tracedCombine, WorkMetrics.add,
      Summary.ofVal, Summary.ofFieldList, Summary.singletonObj, Summary.obj,
      PropList.keys, PropList.hasKey]

/-! ## 4. Dedup-First Work Dominance (Excluding Dedup Overhead) -/

/-- Dedup-first constructs at most as many leaf summaries as raw left-fold reduction
    (`u ≤ n`). Note: the cost of `dedupRowLookup` and `hashConsState` is NOT included in
    `leafConstructions` and must be charged separately via `IntermediateOverhead`. -/
theorem dedup_leafConstructions_le (docs : List JVal) :
    (tracedDedupReduce docs).2.leafConstructions ≤
      (tracedTreeReduce (listToTree docs)).2.leafConstructions := by
  simp only [tracedDedupReduce, tracedTreeReduce_leaves_eq_leafCount,
    BinTree.leafCount_eq_flatten_length, listToTree_flatten]
  exact dedupFirstBy_length_le Summary.ofVal docs

/-- Combined dedup-first dominance theorem: preserves exact `Summary.fold` result while
    never increasing either `leafConstructions` or `treeMerges`. -/
theorem dedup_dominates_leaves_and_merges (docs : List JVal) :
    (tracedDedupReduce docs).1 = (tracedTreeReduce (listToTree docs)).1 ∧
    (tracedDedupReduce docs).2.leafConstructions ≤
      (tracedTreeReduce (listToTree docs)).2.leafConstructions ∧
    (tracedDedupReduce docs).2.treeMerges ≤
      (tracedTreeReduce (listToTree docs)).2.treeMerges := by
  refine ⟨?_, dedup_leafConstructions_le docs, tracedDedupReduce_merges_le docs⟩
  rw [tracedDedupReduce_result_eq, tracedTreeReduce_result_eq, listToTree_flatten]

/-! ## 5. Exact Amdahl / Serial-Floor Makespan Lower Bounds (`Nat`) -/

/-- **Amdahl / work-span lower bound:** if `p ≥ 1` workers execute total parallel work
    `totalPar` with critical-path worker load `maxWorkerPar` satisfying
    `totalPar ≤ p * maxWorkerPar`, then the parallel makespan `serial + maxWorkerPar`
    satisfies `p * serial + totalPar ≤ p * (serial + maxWorkerPar)`. -/
theorem amdahl_makespan_lower_bound (p serial totalPar maxWorkerPar : Nat)
    (_hp : 1 ≤ p) (hbal : totalPar ≤ p * maxWorkerPar) :
    p * serial + totalPar ≤ p * (serial + maxWorkerPar) := by
  rw [Nat.mul_add]
  exact Nat.add_le_add_left hbal (p * serial)

/-- **Serial-floor lower bound:** no amount of parallelism can reduce makespan below the
    irreducible serial critical path `serial`. -/
theorem serial_floor_lower_bound (serial maxWorkerPar : Nat) :
    serial ≤ serial + maxWorkerPar :=
  Nat.le_add_right serial maxWorkerPar

/-! ## 6. Exact Refinement Obligations for Candidate Implementations -/

/-- A traced implementation is an `ExactRefinement` of the Lean `Summary` algebra iff it
    produces the exact same `Summary` (including exact first-seen key order and compound
    order, not merely semantic equivalence) as `Summary.fold docs` on every input list. -/
def ExactRefinement (impl : List JVal → Summary × WorkMetrics) : Prop :=
  ∀ docs : List JVal, (impl docs).1 = Summary.fold docs

theorem tracedTree_exact_refinement :
    ExactRefinement (fun docs => tracedTreeReduce (listToTree docs)) := by
  intro docs
  rw [tracedTreeReduce_result_eq, listToTree_flatten]

theorem tracedDedup_exact_refinement :
    ExactRefinement tracedDedupReduce := by
  intro docs
  exact tracedDedupReduce_result_eq docs

/-- Any `ExactRefinement` preserves exact base schema output on every document sequence. -/
theorem exactRefinement_preserves_baseSchema
    {impl : List JVal → Summary × WorkMetrics} (h : ExactRefinement impl)
    (docs : List JVal) :
    (impl docs).1.toBaseSchema = (Summary.fold docs).toBaseSchema := by
  rw [h docs]

/-- Any `ExactRefinement` preserves exact finalized schema output under any `Config`. -/
theorem exactRefinement_preserves_finalize
    {impl : List JVal → Summary × WorkMetrics} (h : ExactRefinement impl)
    (cfg : Config) (docs : List JVal) :
    Summary.finalize cfg (impl docs).1 = Summary.finalize cfg (Summary.fold docs) := by
  rw [h docs]

end Genson.CostInterface
