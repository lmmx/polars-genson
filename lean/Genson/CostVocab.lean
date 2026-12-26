import Genson.Syntax
import Genson.OrderBand
import Genson.Algebra

/-!
# `Genson.CostVocab`: Explicit Operation Vocabulary and Traced Cost Accounting

Typed operation vocabulary across all 6 independently priceable stages of `genson-core`
schema inference, designed for a separate cost-model investigator:
1. `validation` — UTF-8 check, JSON syntax validation, NDJSON splitting, root wrapping.
2. `keyDiscovery` — key scanning, unescaping, interning, lookup/insert, duplicate-key merge.
3. `summaryConstruction` — scalar/number classification, singleton node/state creation,
   hash-consing, row deduplication lookup.
4. `merge` — scalar flags, compound order, `required` intersection, object properties,
   list items, absorbed skip, binary tree merge step.
5. `finalization` — base schema emission, forced-map preprocessing, map/record classification,
   homogeneity check, record/field unification, scalar promotion, union reordering, Avro fixup.
6. `normalization` — row parsing, promoted scalar routing, absent-vs-null filling, scalar
   coercion, map encoding (`mapping`/`entries`/`kv`), field pruning.

Proved structural identities (zero `sorry`, standard axioms only):
- `tracedCombine_result_eq`: tracing preserves exact `Summary` semantics.
- `tracedTreeReduce_result_eq`: traced tree reduction equals `Summary.fold t.flatten`.
- `tracedTreeReduce_merges_eq`: every non-empty binary tree with `k` leaves executes
  exact `treeMerges = k - 1` merge steps regardless of shape.
- `tracedDedupReduce_result_eq`: dedup-first preserves exact `Summary` semantics.
- `tracedDedupReduce_merges_le`: dedup-first never increases `treeMerges` (exact `u - 1 ≤ n - 1`).
- `evalCost_additive`: additive cost composition across concatenated operation traces.
-/

namespace Genson.Cost

/-- The 6 independently priceable stages of `genson-core` schema inference. -/
inductive Stage where
  | validation
  | keyDiscovery
  | summaryConstruction
  | merge
  | finalization
  | normalization
  deriving DecidableEq, Repr

/-- Atomic, independently priceable operations across the 6 stages. -/
inductive Op where
  -- Stage 1: Validation
  | utf8Check
  | jsonValidate
  | ndjsonSplit
  | wrapRoot
  -- Stage 2: Key Discovery
  | scanKey
  | unescapeKey
  | internKey
  | keyLookup
  | keyInsert
  | dupKeyMerge
  -- Stage 3: Summary Construction
  | classifyScalar
  | classifyInt64VsFloat
  | initEmpty
  | singletonObj
  | singletonArr
  | hashConsState
  | dedupRowLookup
  -- Stage 4: Merge
  | mergeScalars
  | mergeCompoundOrder
  | mergeReqIntersect
  | mergeObjProps
  | mergeListItems
  | skipAbsorbed
  | treeMergeStep
  -- Stage 5: Finalization
  | emitBaseSchema
  | preprocessForcedMaps
  | classifyMapVsRecord
  | checkHomogeneity
  | unifyRecords
  | unifyFields
  | promoteScalar
  | reorderUnions
  | avroEmptyFixup
  -- Stage 6: Normalization
  | normParseRow
  | normRoutePromoted
  | normFillAbsentVsNull
  | normCoerceScalar
  | normEncodeMap
  | normPruneField
  deriving DecidableEq, Repr

def Op.stage : Op → Stage
  | .utf8Check | .jsonValidate | .ndjsonSplit | .wrapRoot => .validation
  | .scanKey | .unescapeKey | .internKey | .keyLookup | .keyInsert | .dupKeyMerge => .keyDiscovery
  | .classifyScalar | .classifyInt64VsFloat | .initEmpty | .singletonObj | .singletonArr
    | .hashConsState | .dedupRowLookup => .summaryConstruction
  | .mergeScalars | .mergeCompoundOrder | .mergeReqIntersect | .mergeObjProps
    | .mergeListItems | .skipAbsorbed | .treeMergeStep => .merge
  | .emitBaseSchema | .preprocessForcedMaps | .classifyMapVsRecord | .checkHomogeneity
    | .unifyRecords | .unifyFields | .promoteScalar | .reorderUnions | .avroEmptyFixup => .finalization
  | .normParseRow | .normRoutePromoted | .normFillAbsentVsNull | .normCoerceScalar
    | .normEncodeMap | .normPruneField => .normalization

def Op.all : List Op :=
  [ .utf8Check, .jsonValidate, .ndjsonSplit, .wrapRoot,
    .scanKey, .unescapeKey, .internKey, .keyLookup, .keyInsert, .dupKeyMerge,
    .classifyScalar, .classifyInt64VsFloat, .initEmpty, .singletonObj, .singletonArr,
    .hashConsState, .dedupRowLookup,
    .mergeScalars, .mergeCompoundOrder, .mergeReqIntersect, .mergeObjProps,
    .mergeListItems, .skipAbsorbed, .treeMergeStep,
    .emitBaseSchema, .preprocessForcedMaps, .classifyMapVsRecord, .checkHomogeneity,
    .unifyRecords, .unifyFields, .promoteScalar, .reorderUnions, .avroEmptyFixup,
    .normParseRow, .normRoutePromoted, .normFillAbsentVsNull, .normCoerceScalar,
    .normEncodeMap, .normPruneField ]

/-- Host-independent structural work counters. -/
structure WorkMetrics where
  docs : Nat := 0
  nonEmptyDocs : Nat := 0
  uniqueRowSummaries : Nat := 0
  leafConstructions : Nat := 0
  treeMerges : Nat := 0
  propLookups : Nat := 0
  propInserts : Nat := 0
  reqIntersections : Nat := 0
  numWidens : Nat := 0
  listMerges : Nat := 0
  mapCandidates : Nat := 0
  unifications : Nat := 0
  scalarPromotions : Nat := 0
  outputNodes : Nat := 0
  deriving DecidableEq, Repr

def WorkMetrics.add (a b : WorkMetrics) : WorkMetrics :=
  { docs := a.docs + b.docs
    nonEmptyDocs := a.nonEmptyDocs + b.nonEmptyDocs
    uniqueRowSummaries := a.uniqueRowSummaries + b.uniqueRowSummaries
    leafConstructions := a.leafConstructions + b.leafConstructions
    treeMerges := a.treeMerges + b.treeMerges
    propLookups := a.propLookups + b.propLookups
    propInserts := a.propInserts + b.propInserts
    reqIntersections := a.reqIntersections + b.reqIntersections
    numWidens := a.numWidens + b.numWidens
    listMerges := a.listMerges + b.listMerges
    mapCandidates := a.mapCandidates + b.mapCandidates
    unifications := a.unifications + b.unifications
    scalarPromotions := a.scalarPromotions + b.scalarPromotions
    outputNodes := a.outputNodes + b.outputNodes }

/-- Abstract cost model assigning a natural-number weight to each atomic operation. -/
structure CostModel where
  weight : Op → Nat

def evalCost (m : CostModel) (ops : List Op) : Nat :=
  (ops.map m.weight).foldl (· + ·) 0

theorem evalCost_additive (m : CostModel) (ops1 ops2 : List Op) :
    evalCost m (ops1 ++ ops2) = evalCost m ops1 + evalCost m ops2 := by
  unfold evalCost
  rw [List.map_append, List.foldl_append]
  have hshift : ∀ (xs : List Nat) (acc : Nat), xs.foldl (· + ·) acc = acc + xs.foldl (· + ·) 0 := by
    intro xs; induction xs with
    | nil => intro acc; simp
    | cons x xs ih =>
        intro acc; simp only [List.foldl_cons]
        rw [ih (acc + x), ih (0 + x)]; omega
  exact hshift (ops2.map m.weight) ((ops1.map m.weight).foldl (· + ·) 0)

/-! ## Traced Summary Evaluators & Structural Identities -/

def tracedCombine (a b : Summary) : Summary × WorkMetrics :=
  let numWiden := match a.seenNum, b.seenNum with
    | some .int, some .float => 1
    | some .float, some .int => 1
    | _, _ => 0
  let lMerge := match a.arr, b.arr with
    | .some _, .some _ => 1
    | _, _ => 0
  let (pLook, pIns, rInt) := match a.obj, b.obj with
    | .some p1 _, .some p2 _ =>
        let ks := p2.keys
        let ins := (ks.filter (fun k => !p1.hasKey k)).length
        (ks.length, ins, 1)
    | _, _ => (0, 0, 0)
  (Summary.combine a b,
   { treeMerges := 1
     propLookups := pLook
     propInserts := pIns
     reqIntersections := rInt
     numWidens := numWiden
     listMerges := lMerge })

@[simp] theorem tracedCombine_result_eq (a b : Summary) :
    (tracedCombine a b).1 = Summary.combine a b := rfl

def tracedTreeReduce : BinTree JVal → Summary × WorkMetrics
  | .empty => (.empty, {})
  | .leaf v => (Summary.ofVal v, { docs := 1, nonEmptyDocs := 1, leafConstructions := 1 })
  | .node l r =>
      let (sl, ml) := tracedTreeReduce l
      let (sr, mr) := tracedTreeReduce r
      let (s, mm) := tracedCombine sl sr
      (s, WorkMetrics.add (WorkMetrics.add ml mr) mm)

theorem tracedTreeReduce_result_eq (t : BinTree JVal) :
    (tracedTreeReduce t).1 = Summary.fold t.flatten := by
  have h : ∀ u : BinTree JVal,
      (tracedTreeReduce u).1 = u.reduce .empty Summary.combine Summary.ofVal := by
    intro u; induction u with
    | empty => rfl
    | leaf v => rfl
    | node l r ihl ihr =>
        simp only [tracedTreeReduce, tracedCombine_result_eq, BinTree.reduce]
        rw [ihl, ihr]
  rw [h, Summary.treeReduce_eq_fold]

theorem tracedTreeReduce_merges_eq_mergeCount (t : BinTree JVal) :
    (tracedTreeReduce t).2.treeMerges = t.mergeCount := by
  induction t with
  | empty => rfl
  | leaf _ => rfl
  | node l r ihl ihr =>
      simp only [tracedTreeReduce, WorkMetrics.add, tracedCombine, BinTree.mergeCount]
      rw [ihl, ihr]
      omega

theorem tracedTreeReduce_leaves_eq_leafCount (t : BinTree JVal) :
    (tracedTreeReduce t).2.leafConstructions = t.leafCount := by
  induction t with
  | empty => rfl
  | leaf _ => rfl
  | node l r ihl ihr =>
      simp only [tracedTreeReduce, WorkMetrics.add, tracedCombine, BinTree.leafCount]
      rw [ihl, ihr]
      omega

/-- **Exact merge-count identity:** for every non-empty binary reduction tree with no empty
    subtrees, `treeMerges + 1 = leafCount` regardless of partition shape. -/
theorem tracedTreeReduce_merges_eq (t : BinTree JVal) (hne : t.noEmpty) :
    (tracedTreeReduce t).2.treeMerges + 1 = t.leafCount := by
  rw [tracedTreeReduce_merges_eq_mergeCount]
  exact t.mergeCount_add_one_eq_leafCount hne

/-- Build a left-associated non-empty binary tree from a non-empty list. -/
def listToTree : List JVal → BinTree JVal
  | [] => .empty
  | [x] => .leaf x
  | x :: xs => xs.foldl (fun acc y => .node acc (.leaf y)) (.leaf x)

theorem listToTree_flatten (xs : List JVal) : (listToTree xs).flatten = xs := by
  cases xs with
  | nil => rfl
  | cons x rest =>
      have h : ∀ (ys : List JVal) (acc : BinTree JVal),
          (ys.foldl (fun a y => BinTree.node a (.leaf y)) acc).flatten = acc.flatten ++ ys := by
        intro ys; induction ys with
        | nil => intro acc; simp
        | cons y ys ih =>
            intro acc; simp only [List.foldl_cons, ih, BinTree.flatten, List.append_assoc,
              List.singleton_append]
      cases rest with
      | nil => rfl
      | cons y ys => exact h (y :: ys) (.leaf x)

theorem listToTree_noEmpty {xs : List JVal} (hne : xs ≠ []) : (listToTree xs).noEmpty := by
  cases xs with
  | nil => exact absurd rfl hne
  | cons x rest =>
      have h : ∀ (ys : List JVal) (acc : BinTree JVal), acc.noEmpty →
          (ys.foldl (fun a y => BinTree.node a (.leaf y)) acc).noEmpty := by
        intro ys; induction ys with
        | nil => intro acc ha; exact ha
        | cons y ys ih => intro acc ha; exact ih _ ⟨ha, trivial⟩
      cases rest with
      | nil => trivial
      | cons y ys => exact h (y :: ys) (.leaf x) trivial

/-- Dedup-first reduction: keeps first occurrence of each distinct `Summary.ofVal`. -/
def tracedDedupReduce (docs : List JVal) : Summary × WorkMetrics :=
  let unique := dedupFirstBy Summary.ofVal docs
  let (s, m) := tracedTreeReduce (listToTree unique)
  (s, { m with docs := docs.length, uniqueRowSummaries := unique.length })

theorem tracedDedupReduce_result_eq (docs : List JVal) :
    (tracedDedupReduce docs).1 = Summary.fold docs := by
  simp only [tracedDedupReduce, tracedTreeReduce_result_eq, listToTree_flatten]
  exact Summary.fold_dedupBySummary_eq docs

/-- **Dedup-first merge-count bound:** dedup-first executes at most as many tree merges as
    raw left-fold reduction (`u - 1 ≤ n - 1`). -/
theorem tracedDedupReduce_merges_le (docs : List JVal) :
    (tracedDedupReduce docs).2.treeMerges ≤ (tracedTreeReduce (listToTree docs)).2.treeMerges := by
  have hmc : ∀ (xs : List JVal),
      (tracedTreeReduce (listToTree xs)).2.treeMerges = xs.length - 1 := by
    intro xs
    cases xs with
    | nil => rfl
    | cons x rest =>
        have h1 := tracedTreeReduce_merges_eq (listToTree (x :: rest)) (listToTree_noEmpty (by simp))
        have h2 := BinTree.leafCount_eq_flatten_length (listToTree (x :: rest))
        rw [listToTree_flatten] at h2
        omega
  simp only [tracedDedupReduce, hmc]
  exact Nat.sub_le_sub_right (dedupFirstBy_length_le Summary.ofVal docs) 1

end Genson.Cost
