import Genson.Syntax
import Genson.OrderBand
import Genson.Reference
import Genson.Algebra

/-!
# `Genson.Counterexamples`: Minimal Machine-Checked Counterexamples for Shipped `genson-core`

Every theorem in `Genson.Counterexamples` is proved in pure core Lean 4 with
zero `sorry`, zero `admit`, zero `native_decide`, and zero custom axioms.

Each counterexample witnesses a concrete algebraic, ordering, or soundness bug in
the shipped Rust implementation modeled by `Genson.Reference` (at `master`
`7b97888a734f96d6ccd568a9b6c2d59821e59be3` and pre-fix `5d32c9ab`):

1. `ce_absorb_not_identity_keywords` — `node.rs:173-184`, `object.rs:613-648`
2. `ce_absorb_not_assoc_schema_order` — `node.rs:196-203, 399-427`
3. `ce_addBuilder_auto_non_assoc_and_unsound` — `builder.rs:21-31, 98-111`
4. `ce_key_order_not_comm` — first-seen property order is a left-regular band, not commutative
5. `ce_drop_first_not_equal` — keeping last occurrence instead of first changes `Summary.fold`
6. `ce_unify_record_pair_not_assoc_order` — `unification.rs:1352-1459`
7. `ce_mixed_scalar_promo_not_idempotent` — `unification.rs:513-589, 592-607, 770-803`
8. `ce_early_forced_map_diverges` — `map_inference.rs:59-164`, `schema.rs:459`
9. `ce_legacy_required_unsound_5d32c9ab` & `ce_normalise_missing_record_vs_null`
   — `unification.rs:633-750` (pre-fix `5d32c9ab`) & `normalise.rs:125-132`
10. `ce_unified_values_drops_null` — `map_inference.rs:569-629`
11. `ce_heuristic_map_drops_outer_null` — `map_inference.rs:476`
12. `ce_map_classification_non_monotone` & `ce_absence_vs_null` — `map_inference.rs:266-502`
-/

namespace Genson.Counterexamples

/-! ## Shared concrete values & nodes -/

private def docInt1 : JVal := .int 1
private def docEmptyObj : JVal := .obj .nil
private def docArr1 : JVal := .arr (.cons (.int 1) .nil)
private def docA : JVal := .obj (.cons "a" (.int 1) .nil)
private def docB : JVal := .obj (.cons "b" (.int 1) .nil)
private def docAB : JVal := .obj (.cons "a" (.int 1) (.cons "b" (.int 2) .nil))
private def docA1B2_A : JVal := .obj (.cons "a" (.int 1) .nil)
private def docA1B2_B : JVal := .obj (.cons "b" (.int 2) .nil)

private def nodeInt : Ref.ShippedNode :=
  ⟨.cons (.num .int []) .nil⟩

private def nodeArr1 : Ref.ShippedNode :=
  ⟨.cons (.arr nodeInt []) .nil⟩

private def nodeEmptyObj : Ref.ShippedNode :=
  ⟨.cons (.obj .nil (some []) []) .nil⟩

private def nodeEmptyObjArr : Ref.ShippedNode :=
  ⟨.cons (.obj .nil (some []) []) (.cons (.arr nodeInt []) .nil)⟩

private def nodeA : Ref.ShippedNode :=
  ⟨.cons (.obj (.cons "a" nodeInt .nil) (some ["a"]) []) .nil⟩

private def nodeB2 : Ref.ShippedNode :=
  ⟨.cons (.obj (.cons "b" nodeInt .nil) (some ["b"]) []) .nil⟩

private def nodeAB : Ref.ShippedNode :=
  ⟨.cons (.obj (.cons "a" nodeInt (.cons "b" nodeInt .nil)) (some ["a", "b"]) []) .nil⟩

private theorem stratKind_beq_eq (a b : Ref.ShippedStratKind) : (a == b) = decide (a = b) := by
  cases a <;> cases b <;> rfl

private theorem shippedAddObjectAux_step (f : Nat) (node : Ref.ShippedNode) (v : JVal) :
    Ref.shippedAddObjectAux (f + 1) node v =
      let vk := Ref.valStratKind v
      let ss := node.strats.toList
      match ss.findIdx? (fun s => s.kind == vk) with
      | some idx =>
          let updated := ss.mapIdx (fun i s =>
            if i == idx then Ref.shippedAddObjectAux.addValToStrat f s v else s)
          ⟨Ref.ShippedStratList.ofList updated⟩
      | none =>
          let base := match ss.reverse with
            | .typeless _ :: revRest => revRest.reverse
            | _ => ss
          let created := Ref.shippedAddObjectAux.addValToStrat f (Ref.newStratForVal v) v
          ⟨Ref.ShippedStratList.ofList (base ++ [created])⟩ := by
  rw [Ref.shippedAddObjectAux]
  dsimp only
  cases h : node.strats.toList.findIdx? (fun s => s.kind == Ref.valStratKind v) with
  | some idx => rfl
  | none =>
      dsimp only
      congr 2

private theorem addValToStrat_int (f : Nat) (k : NumKind) (kw : List String) (n : Int) :
    Ref.shippedAddObjectAux.addValToStrat f (.num k kw) (.int n) = .num k kw := by
  unfold Ref.shippedAddObjectAux.addValToStrat; rfl

private theorem addValToStrat_arr (f : Nat) (it : Ref.ShippedNode) (kw : List String) (vs : JValList) :
    Ref.shippedAddObjectAux.addValToStrat f (.arr it kw) (.arr vs) =
      .arr (Ref.addItemsToNode vs (Ref.shippedAddObjectAux f) it) kw := by
  unfold Ref.shippedAddObjectAux.addValToStrat; rfl

private theorem addValToStrat_obj (f : Nat) (props : Ref.ShippedProps) (req : Option (List String))
    (kw : List String) (fs : JFieldList) :
    Ref.shippedAddObjectAux.addValToStrat f (.obj props req kw) (.obj fs) =
      .obj (Ref.addFieldsToProps fs (Ref.shippedAddObjectAux f) props)
        (match req with
         | none => some (sortStrings fs.keys)
         | some r => some (reqInter r (sortStrings fs.keys)))
        kw := by
  unfold Ref.shippedAddObjectAux.addValToStrat; rfl

private theorem shippedAddObject_empty_int (f : Nat) (n : Int) :
    Ref.shippedAddObjectAux (f + 1) { strats := .nil } (.int n) = nodeInt := by
  rw [shippedAddObjectAux_step]
  simp [Ref.ShippedStratList.toList, Ref.valStratKind,
    Ref.newStratForVal, addValToStrat_int, Ref.ShippedStratList.ofList, nodeInt]

private theorem shippedAddObject_empty_emptyObj (f : Nat) :
    Ref.shippedAddObjectAux (f + 1) .empty docEmptyObj = nodeEmptyObj := by
  rw [shippedAddObjectAux_step]
  simp [Ref.ShippedNode.empty, Ref.ShippedStratList.toList, docEmptyObj, Ref.valStratKind,
    Ref.newStratForVal, addValToStrat_obj, Ref.addFieldsToProps, JFieldList.keys, sortStrings,
    Ref.ShippedStratList.ofList, nodeEmptyObj]

private theorem shippedSeqBuild_docInt1 : Ref.shippedSeqBuild [docInt1] = nodeInt :=
  shippedAddObject_empty_int 63 1

private theorem shippedSeqBuild_docEmptyObjArr :
    Ref.shippedSeqBuild [docEmptyObj, docArr1] = nodeEmptyObjArr := by
  change Ref.shippedAddObjectAux 64 (Ref.shippedAddObjectAux 64 .empty docEmptyObj) docArr1 = nodeEmptyObjArr
  rw [shippedAddObject_empty_emptyObj 63, shippedAddObjectAux_step]
  simp [nodeEmptyObj, Ref.ShippedStratList.toList, docArr1, Ref.valStratKind,
    Ref.ShippedStrat.kind, stratKind_beq_eq, Ref.newStratForVal, addValToStrat_arr,
    Ref.addItemsToNode, Ref.ShippedNode.empty, shippedAddObject_empty_int 62 1,
    Ref.ShippedStratList.ofList, nodeEmptyObjArr]

private theorem shippedSeqBuild_docA : Ref.shippedSeqBuild [docA] = nodeA := by
  change Ref.shippedAddObjectAux 64 .empty docA = nodeA
  rw [shippedAddObjectAux_step]
  simp [Ref.ShippedNode.empty, Ref.ShippedStratList.toList, docA, Ref.valStratKind,
    Ref.newStratForVal, addValToStrat_obj, Ref.addFieldsToProps, Ref.addObjToProps,
    shippedAddObject_empty_int 62 1, JFieldList.keys, sortStrings, insertSorted,
    Ref.ShippedStratList.ofList, nodeA]

private theorem shippedSeqBuild_docAB : Ref.shippedSeqBuild [docAB] = nodeAB := by
  change Ref.shippedAddObjectAux 64 .empty docAB = nodeAB
  rw [shippedAddObjectAux_step]
  simp [Ref.ShippedNode.empty, Ref.ShippedStratList.toList, docAB, Ref.valStratKind,
    Ref.newStratForVal, addValToStrat_obj, Ref.addFieldsToProps, Ref.addObjToProps,
    shippedAddObject_empty_int 62 1, shippedAddObject_empty_int 62 2,
    JFieldList.keys, sortStrings, insertSorted, String.reduceEq,
    Ref.ShippedStratList.ofList, nodeAB]
  decide

private theorem shippedSeqBuild_docA1B2_A : Ref.shippedSeqBuild [docA1B2_A] = nodeA :=
  shippedSeqBuild_docA

private theorem shippedSeqBuild_docA1B2_B : Ref.shippedSeqBuild [docA1B2_B] = nodeB2 := by
  change Ref.shippedAddObjectAux 64 .empty docA1B2_B = nodeB2
  rw [shippedAddObjectAux_step]
  simp [Ref.ShippedNode.empty, Ref.ShippedStratList.toList, docA1B2_B, Ref.valStratKind,
    Ref.newStratForVal, addValToStrat_obj, Ref.addFieldsToProps, Ref.addObjToProps,
    shippedAddObject_empty_int 62 2, JFieldList.keys, sortStrings, insertSorted,
    Ref.ShippedStratList.ofList, nodeB2]

private theorem eval_acceptsBase_typeOnly (ts : List TypeAtom) (v : JVal) :
    Ref.acceptsBase (.typeOnly ts) v = ts.any (fun t => Ref.matchesTypeAtom t v) := by
  rw [Ref.acceptsBase.eq_def]

private theorem eval_acceptsBase_record (nb : Bool) (ps : SchemaPropsOpt) (req : Option (List String))
    (kw : List String) (v : JVal) :
    Ref.acceptsBase (.record nb ps req kw) v =
      match v with
      | .null => nb
      | .obj fs =>
          (match req with | none => true | some rs => rs.all (fun k => fs.hasKey k)) &&
          (match ps with | .none => true | .some p => Ref.acceptsObjFields p fs)
      | _ => false := by
  rw [Ref.acceptsBase.eq_def]
  cases v <;> rfl

private theorem eval_acceptsBase_map (nb : Bool) (vs : JSchema) (kw : List String) (v : JVal) :
    Ref.acceptsBase (.map nb vs kw) v =
      match v with
      | .null => nb
      | .obj fs => Ref.acceptsMapValues vs fs
      | _ => false := by
  rw [Ref.acceptsBase.eq_def]
  cases v <;> rfl

private theorem eval_acceptsObjFields_nil (ps : SchemaProps) :
    Ref.acceptsObjFields ps .nil = true := by
  rw [Ref.acceptsObjFields.eq_def]

private theorem eval_acceptsObjFields_cons (ps : SchemaProps) (k : String) (v : JVal) (t : JFieldList) :
    Ref.acceptsObjFields ps (.cons k v t) =
      ((match ps.lookup k with | none => true | some sch => Ref.acceptsBase sch v) &&
       Ref.acceptsObjFields ps t) := by
  rw [Ref.acceptsObjFields.eq_def]
  dsimp only
  rfl

/-! ## Parametric evaluation lemmas for well-founded `Ref` helpers

Parameterizing fuel by `f : Nat` lets `rw` unfold exact step counts without
forcing the Lean kernel to reduce `WellFounded.fix`. -/

private theorem eval_absorb_empty_empty (f : Nat) :
    Ref.shippedAbsorbAux (f + 1) .empty .empty = ⟨.cons (.typeless []) .nil⟩ := by
  rw [Ref.shippedAbsorbAux]
  rw [Ref.shippedAbsorbStrategy]
  simp [Ref.ShippedNode.empty, Ref.ShippedStratList.toList]

private theorem eval_absorb_empty_nodeInt (f : Nat) :
    Ref.shippedAbsorbAux (f + 2) .empty nodeInt = nodeInt := by
  rw [Ref.shippedAbsorbAux]
  simp only [nodeInt, Ref.ShippedStratList.toList]
  rw [Ref.shippedAbsorbStrategy]
  dsimp only [Ref.ShippedNode.empty, Ref.ShippedStratList.toList, List.findIdx?,
    List.findIdx?.go, Ref.ShippedStrat.newOfSameKind]
  rw [Ref.absorbStratAux]
  · simp [Ref.ShippedStratList.ofList]
  · intro _ h; cases h

private theorem eval_absorb_nil_nodeInt (f : Nat) :
    Ref.shippedAbsorbAux (f + 2) ⟨.nil⟩ nodeInt = nodeInt :=
  eval_absorb_empty_nodeInt f

private theorem eval_absorb_nodeInt_nodeInt (f : Nat) :
    Ref.shippedAbsorbAux (f + 2) nodeInt nodeInt = nodeInt := by
  rw [Ref.shippedAbsorbAux]
  simp only [nodeInt, Ref.ShippedStratList.toList]
  rw [Ref.shippedAbsorbStrategy]
  dsimp only [Ref.ShippedStratList.toList, Ref.ShippedStrat.kind]
  simp only [stratKind_beq_eq, decide_true, List.findIdx?, List.findIdx?.go,
    List.mapIdx, List.mapIdx.go, ↓reduceIte]
  rw [Ref.absorbStratAux]
  · simp [Ref.ShippedStratList.ofList]
  · intro _ h; cases h

private theorem eval_absorb_empty_nodeA (f : Nat) :
    Ref.shippedAbsorbAux (f + 4) .empty nodeA =
      ⟨.cons (.obj (.cons "a" nodeInt .nil) (some ["a"]) ["properties", "required"]) .nil⟩ := by
  rw [Ref.shippedAbsorbAux]
  simp only [nodeA, Ref.ShippedStratList.toList]
  rw [Ref.shippedAbsorbStrategy]
  dsimp only [Ref.ShippedNode.empty, Ref.ShippedStratList.toList, List.findIdx?,
    List.findIdx?.go, Ref.ShippedStrat.newOfSameKind]
  rw [Ref.absorbStratAux]
  · simp [Ref.absorbProps.eq_def, Ref.insertOrAbsorb.eq_def, eval_absorb_empty_nodeInt f,
      Ref.ShippedStratList.ofList, Ref.ShippedStrat.objSchemaKeys, Ref.ShippedStrat.isEmptyProps,
      Ref.ShippedStrat.writesReq, Ref.mergeExtraKw, mergeKeys]
  · intro _ h; cases h

private theorem eval_absorb_empty_nodeAB (f : Nat) :
    Ref.shippedAbsorbAux (f + 4) .empty nodeAB =
      ⟨.cons (.obj (.cons "a" nodeInt (.cons "b" nodeInt .nil)) (some ["a", "b"])
        ["properties", "required"]) .nil⟩ := by
  rw [Ref.shippedAbsorbAux]
  simp only [nodeAB, Ref.ShippedStratList.toList]
  rw [Ref.shippedAbsorbStrategy]
  dsimp only [Ref.ShippedNode.empty, Ref.ShippedStratList.toList, List.findIdx?,
    List.findIdx?.go, Ref.ShippedStrat.newOfSameKind]
  rw [Ref.absorbStratAux]
  · dsimp only
    rw [Ref.absorbProps.eq_def]; dsimp only
    rw [Ref.insertOrAbsorb.eq_def]; dsimp only
    rw [eval_absorb_empty_nodeInt f]
    rw [Ref.absorbProps.eq_def]; dsimp only
    rw [Ref.insertOrAbsorb.eq_def]; dsimp only
    simp only [beq_iff_eq, String.reduceEq, ↓reduceIte]
    rw [Ref.insertOrAbsorb.eq_def]; dsimp only
    rw [eval_absorb_empty_nodeInt f]
    rw [Ref.absorbProps.eq_def]
    simp [Ref.ShippedStratList.ofList, Ref.ShippedStrat.objSchemaKeys,
      Ref.ShippedStrat.isEmptyProps, Ref.ShippedStrat.writesReq, Ref.mergeExtraKw, mergeKeys]
  · intro _ h; cases h

private theorem eval_absorb_nodeInt_nodeEmptyObjArr (f : Nat) :
    Ref.shippedAbsorbAux (f + 4) nodeInt nodeEmptyObjArr =
      ⟨.cons (.num .int [])
        (.cons (.arr nodeInt [])
          (.cons (.obj .nil (some []) []) .nil))⟩ := by
  rw [Ref.shippedAbsorbAux]
  have hord : Ref.schemaOrder nodeEmptyObjArr.strats.toList =
      [.arr nodeInt [], .obj .nil (some []) []] := by decide
  simp only [nodeEmptyObjArr, Ref.ShippedStratList.toList] at hord ⊢
  rw [hord]
  simp only [List.foldl_cons, List.foldl_nil]
  have hstep1 : Ref.shippedAbsorbStrategy (f + 3) nodeInt (.arr nodeInt []) =
      ⟨.cons (.num .int []) (.cons (.arr nodeInt []) .nil)⟩ := by
    rw [Ref.shippedAbsorbStrategy]
    dsimp only
    have hfi1 : (nodeInt.strats.toList.findIdx? (fun e => e.kind == (Ref.ShippedStrat.arr nodeInt []).kind)) = none := by
      decide
    rw [hfi1]
    dsimp only [Ref.ShippedStrat.newOfSameKind]
    rw [Ref.absorbStratAux]
    · rw [eval_absorb_nil_nodeInt f]; rfl
    · intro _ h; cases h
  rw [hstep1, Ref.shippedAbsorbStrategy]
  have hfi2 : (([Ref.ShippedStrat.num .int [], Ref.ShippedStrat.arr nodeInt []]).findIdx?
      (fun e => e.kind == (Ref.ShippedStrat.obj .nil (some []) []).kind)) = none := by decide
  dsimp only [Ref.ShippedStratList.toList]
  rw [hfi2]
  dsimp only [Ref.ShippedStrat.newOfSameKind]
  rw [Ref.absorbStratAux]
  · rw [Ref.absorbProps.eq_def]
    simp [Ref.ShippedStratList.ofList, Ref.ShippedStrat.objSchemaKeys, Ref.ShippedStrat.isEmptyProps,
      Ref.ShippedStrat.writesReq, Ref.mergeExtraKw, mergeKeys]
  · intro _ h; cases h

private theorem eval_absorb_ce2_left (f : Nat) :
    Ref.shippedAbsorbAux (f + 4)
      ⟨.cons (.num .int []) (.cons (.arr nodeInt []) (.cons (.obj .nil (some []) []) .nil))⟩
      nodeA =
      ⟨.cons (.num .int [])
        (.cons (.arr nodeInt [])
          (.cons (.obj (.cons "a" nodeInt .nil) (some []) ["properties", "required"]) .nil))⟩ := by
  rw [Ref.shippedAbsorbAux]
  simp only [nodeA, Ref.ShippedStratList.toList]
  rw [Ref.shippedAbsorbStrategy]
  have hfi : (([Ref.ShippedStrat.num .int [], Ref.ShippedStrat.arr nodeInt [],
      Ref.ShippedStrat.obj .nil (some []) []]).findIdx?
      (fun e => e.kind == (Ref.ShippedStrat.obj (.cons "a" nodeInt .nil) (some ["a"]) []).kind)) = some 2 := by
    decide
  dsimp only [Ref.ShippedStratList.toList]
  rw [hfi]
  simp [List.mapIdx, List.mapIdx.go, Ref.ShippedStratList.ofList]
  rw [Ref.absorbStratAux]
  · dsimp only
    rw [Ref.absorbProps.eq_def]; dsimp only
    rw [Ref.insertOrAbsorb.eq_def]; dsimp only
    rw [eval_absorb_empty_nodeInt f]
    rw [Ref.absorbProps.eq_def]
    simp [Ref.ShippedStrat.objSchemaKeys, Ref.ShippedStrat.isEmptyProps,
      Ref.ShippedStrat.writesReq, Ref.mergeExtraKw, mergeKeys, reqInter]
  · intro _ h; cases h

private theorem eval_absorb_nodeEmptyObjArr_nodeA (f : Nat) :
    Ref.shippedAbsorbAux (f + 4) nodeEmptyObjArr nodeA =
      ⟨.cons (.obj (.cons "a" nodeInt .nil) (some []) ["properties", "required"])
        (.cons (.arr nodeInt []) .nil)⟩ := by
  rw [Ref.shippedAbsorbAux]
  simp only [nodeA, Ref.ShippedStratList.toList]
  rw [Ref.shippedAbsorbStrategy]
  have hfi : (nodeEmptyObjArr.strats.toList.findIdx?
      (fun e => e.kind == (Ref.ShippedStrat.obj (.cons "a" nodeInt .nil) (some ["a"]) []).kind)) = some 0 := by
    decide
  dsimp only [nodeEmptyObjArr, Ref.ShippedStratList.toList] at hfi ⊢
  rw [hfi]
  simp [List.mapIdx, List.mapIdx.go, Ref.ShippedStratList.ofList]
  rw [Ref.absorbStratAux]
  · dsimp only
    rw [Ref.absorbProps.eq_def]; dsimp only
    rw [Ref.insertOrAbsorb.eq_def]; dsimp only
    rw [eval_absorb_empty_nodeInt f]
    rw [Ref.absorbProps.eq_def]
    simp [Ref.ShippedStrat.objSchemaKeys, Ref.ShippedStrat.isEmptyProps,
      Ref.ShippedStrat.writesReq, Ref.mergeExtraKw, mergeKeys, reqInter]
  · intro _ h; cases h

private theorem eval_absorb_ce2_right (f : Nat) :
    Ref.shippedAbsorbAux (f + 4) nodeInt
      ⟨.cons (.obj (.cons "a" nodeInt .nil) (some []) ["properties", "required"])
        (.cons (.arr nodeInt []) .nil)⟩ =
      ⟨.cons (.num .int [])
        (.cons (.obj (.cons "a" nodeInt .nil) (some []) ["properties"])
          (.cons (.arr nodeInt []) .nil))⟩ := by
  rw [Ref.shippedAbsorbAux]
  have hord : Ref.schemaOrder
      [.obj (.cons "a" nodeInt .nil) (some []) ["properties", "required"], .arr nodeInt []] =
      [.obj (.cons "a" nodeInt .nil) (some []) ["properties", "required"], .arr nodeInt []] := by
    decide
  simp only [Ref.ShippedStratList.toList, hord, List.foldl_cons, List.foldl_nil]
  have hstep1 : Ref.shippedAbsorbStrategy (f + 3) nodeInt
      (.obj (.cons "a" nodeInt .nil) (some []) ["properties", "required"]) =
      ⟨.cons (.num .int [])
        (.cons (.obj (.cons "a" nodeInt .nil) (some []) ["properties"]) .nil)⟩ := by
    rw [Ref.shippedAbsorbStrategy]
    dsimp only
    have hfi1 : (nodeInt.strats.toList.findIdx?
        (fun e => e.kind == (Ref.ShippedStrat.obj (.cons "a" nodeInt .nil) (some [])
          ["properties", "required"]).kind)) = none := by decide
    rw [hfi1]
    dsimp only [Ref.ShippedStrat.newOfSameKind]
    rw [Ref.absorbStratAux]
    · dsimp only
      rw [Ref.absorbProps.eq_def]; dsimp only
      rw [Ref.insertOrAbsorb.eq_def]; dsimp only
      have harg : Ref.shippedAbsorbAux (f + 2) Ref.ShippedNode.empty nodeInt = nodeInt :=
        eval_absorb_empty_nodeInt f
      rw [harg]
      rw [Ref.absorbProps.eq_def]
      simp [nodeInt, Ref.ShippedStratList.toList, Ref.ShippedStratList.ofList,
        Ref.ShippedStrat.objSchemaKeys, Ref.ShippedStrat.isEmptyProps,
        Ref.ShippedStrat.writesReq, Ref.mergeExtraKw, mergeKeys]
    · intro _ h; cases h
  rw [hstep1, Ref.shippedAbsorbStrategy]
  have hfi2 : (([Ref.ShippedStrat.num .int [],
      Ref.ShippedStrat.obj (.cons "a" nodeInt .nil) (some []) ["properties"]]).findIdx?
      (fun e => e.kind == (Ref.ShippedStrat.arr nodeInt []).kind)) = none := by decide
  dsimp only [Ref.ShippedStratList.toList]
  rw [hfi2]
  dsimp only [Ref.ShippedStrat.newOfSameKind, List.reverse, List.reverseAux]
  rw [Ref.absorbStratAux]
  · rw [eval_absorb_nil_nodeInt f]; rfl
  · intro _ h; cases h

private theorem eval_absorb_nodeAB_nodeA (f : Nat) (kw : List String) :
    Ref.shippedAbsorbAux (f + 4)
      ⟨.cons (.obj (.cons "a" nodeInt (.cons "b" nodeInt .nil)) (some ["a", "b"]) kw) .nil⟩
      nodeA =
      ⟨.cons (.obj (.cons "a" nodeInt (.cons "b" nodeInt .nil)) (some ["a"])
        (Ref.mergeExtraKw kw ["properties", "required"])) .nil⟩ := by
  rw [Ref.shippedAbsorbAux]
  simp only [nodeA, Ref.ShippedStratList.toList]
  rw [Ref.shippedAbsorbStrategy]
  dsimp only [Ref.ShippedStratList.toList]
  simp only [List.findIdx?, List.findIdx?.go, Ref.ShippedStrat.kind, stratKind_beq_eq,
    decide_true, List.mapIdx, List.mapIdx.go, ↓reduceIte]
  rw [Ref.absorbStratAux]
  · dsimp only
    rw [Ref.absorbProps.eq_def]; dsimp only
    rw [Ref.insertOrAbsorb.eq_def]; dsimp only
    simp only [beq_self_eq_true, ↓reduceIte]
    rw [eval_absorb_nodeInt_nodeInt f]
    rw [Ref.absorbProps.eq_def]
    simp [Ref.ShippedStratList.ofList, Ref.ShippedStrat.objSchemaKeys, Ref.ShippedStrat.isEmptyProps,
      Ref.ShippedStrat.writesReq, reqInter]
  · intro _ h; cases h

private theorem eval_absorb_ce3_left (f : Nat) (kw : List String) :
    Ref.shippedAbsorbAux (f + 4)
      ⟨.cons (.obj (.cons "a" nodeInt (.cons "b" nodeInt .nil)) (some ["a"]) kw) .nil⟩
      nodeB2 =
      ⟨.cons (.obj (.cons "a" nodeInt (.cons "b" nodeInt .nil)) (some [])
        (Ref.mergeExtraKw kw ["properties", "required"])) .nil⟩ := by
  rw [Ref.shippedAbsorbAux]
  simp only [nodeB2, Ref.ShippedStratList.toList]
  rw [Ref.shippedAbsorbStrategy]
  dsimp only [Ref.ShippedStratList.toList]
  simp only [List.findIdx?, List.findIdx?.go, Ref.ShippedStrat.kind, stratKind_beq_eq,
    decide_true, List.mapIdx, List.mapIdx.go, ↓reduceIte]
  rw [Ref.absorbStratAux]
  · dsimp only
    rw [Ref.absorbProps.eq_def]; dsimp only
    rw [Ref.insertOrAbsorb.eq_def]; dsimp only
    simp only [beq_iff_eq, String.reduceEq, ↓reduceIte]
    rw [Ref.insertOrAbsorb.eq_def]; dsimp only
    simp only [beq_self_eq_true, ↓reduceIte]
    rw [eval_absorb_nodeInt_nodeInt f]
    rw [Ref.absorbProps.eq_def]
    simp [Ref.ShippedStratList.ofList, Ref.ShippedStrat.objSchemaKeys, Ref.ShippedStrat.isEmptyProps,
      Ref.ShippedStrat.writesReq, reqInter]
  · intro _ h; cases h

private theorem eval_absorb_nodeA_nodeB2 (f : Nat) :
    Ref.shippedAbsorbAux (f + 4) nodeA nodeB2 =
      ⟨.cons (.obj (.cons "a" nodeInt (.cons "b" nodeInt .nil)) (some [])
        ["properties", "required"]) .nil⟩ := by
  rw [Ref.shippedAbsorbAux]
  simp only [nodeB2, Ref.ShippedStratList.toList]
  rw [Ref.shippedAbsorbStrategy]
  dsimp only [nodeA, Ref.ShippedStratList.toList]
  simp only [List.findIdx?, List.findIdx?.go, Ref.ShippedStrat.kind, stratKind_beq_eq,
    decide_true, List.mapIdx, List.mapIdx.go, ↓reduceIte]
  rw [Ref.absorbStratAux]
  · dsimp only
    rw [Ref.absorbProps.eq_def]; dsimp only
    rw [Ref.insertOrAbsorb.eq_def]; dsimp only
    simp only [beq_iff_eq, String.reduceEq, ↓reduceIte]
    rw [Ref.insertOrAbsorb.eq_def]; dsimp only
    rw [eval_absorb_empty_nodeInt f]
    rw [Ref.absorbProps.eq_def]
    simp [Ref.ShippedStratList.ofList, Ref.ShippedStrat.objSchemaKeys, Ref.ShippedStrat.isEmptyProps,
      Ref.ShippedStrat.writesReq, Ref.mergeExtraKw, mergeKeys, reqInter]
  · intro _ h; cases h

private theorem eval_absorb_nodeAB_reqNone (f : Nat) (kw : List String) :
    Ref.shippedAbsorbAux (f + 4)
      ⟨.cons (.obj (.cons "a" nodeInt (.cons "b" nodeInt .nil)) (some ["a", "b"]) kw) .nil⟩
      ⟨.cons (.obj (.cons "a" nodeInt (.cons "b" nodeInt .nil)) none
        ["properties", "required"]) .nil⟩ =
      ⟨.cons (.obj (.cons "a" nodeInt (.cons "b" nodeInt .nil)) (some ["a", "b"])
        (Ref.mergeExtraKw kw ["properties"])) .nil⟩ := by
  rw [Ref.shippedAbsorbAux]
  simp only [Ref.ShippedStratList.toList]
  rw [Ref.shippedAbsorbStrategy]
  dsimp only [Ref.ShippedStratList.toList]
  simp only [List.findIdx?, List.findIdx?.go, Ref.ShippedStrat.kind, stratKind_beq_eq,
    decide_true, List.mapIdx, List.mapIdx.go, ↓reduceIte]
  rw [Ref.absorbStratAux]
  · dsimp only
    rw [Ref.absorbProps.eq_def]; dsimp only
    rw [Ref.insertOrAbsorb.eq_def]; dsimp only
    simp only [beq_self_eq_true, ↓reduceIte]
    rw [eval_absorb_nodeInt_nodeInt f]
    rw [Ref.absorbProps.eq_def]; dsimp only
    rw [Ref.insertOrAbsorb.eq_def]; dsimp only
    simp only [beq_iff_eq, String.reduceEq, ↓reduceIte]
    rw [Ref.insertOrAbsorb.eq_def]; dsimp only
    simp only [beq_self_eq_true, ↓reduceIte]
    rw [eval_absorb_nodeInt_nodeInt f]
    rw [Ref.absorbProps.eq_def]
    simp [Ref.ShippedStratList.ofList, Ref.ShippedStrat.objSchemaKeys, Ref.ShippedStrat.isEmptyProps,
      Ref.ShippedStrat.writesReq]
  · intro _ h; cases h

private theorem eval_absorb_nodeAB_reqEmpty (f : Nat) :
    Ref.shippedAbsorbAux (f + 4) nodeAB
      ⟨.cons (.obj (.cons "a" nodeInt (.cons "b" nodeInt .nil)) (some [])
        ["properties", "required"]) .nil⟩ =
      ⟨.cons (.obj (.cons "a" nodeInt (.cons "b" nodeInt .nil)) (some [])
        ["properties"]) .nil⟩ := by
  rw [Ref.shippedAbsorbAux]
  simp only [Ref.ShippedStratList.toList]
  rw [Ref.shippedAbsorbStrategy]
  dsimp only [nodeAB, Ref.ShippedStratList.toList]
  simp only [List.findIdx?, List.findIdx?.go, Ref.ShippedStrat.kind, stratKind_beq_eq,
    decide_true, List.mapIdx, List.mapIdx.go, ↓reduceIte]
  rw [Ref.absorbStratAux]
  · dsimp only
    rw [Ref.absorbProps.eq_def]; dsimp only
    rw [Ref.insertOrAbsorb.eq_def]; dsimp only
    simp only [beq_self_eq_true, ↓reduceIte]
    rw [eval_absorb_nodeInt_nodeInt f]
    rw [Ref.absorbProps.eq_def]; dsimp only
    rw [Ref.insertOrAbsorb.eq_def]; dsimp only
    simp only [beq_iff_eq, String.reduceEq, ↓reduceIte]
    rw [Ref.insertOrAbsorb.eq_def]; dsimp only
    simp only [beq_self_eq_true, ↓reduceIte]
    rw [eval_absorb_nodeInt_nodeInt f]
    rw [Ref.absorbProps.eq_def]
    simp [Ref.ShippedStratList.ofList, Ref.ShippedStrat.objSchemaKeys, Ref.ShippedStrat.isEmptyProps,
      Ref.ShippedStrat.writesReq, Ref.mergeExtraKw, mergeKeys, reqInter]
  · intro _ h; cases h

private theorem eval_nodeToSchema_nodeInt :
    Ref.shippedNodeToSchema nodeInt = .typeOnly [.integer] := by
  rw [Ref.shippedNodeToSchema.eq_def]
  dsimp only [nodeInt]
  rw [Ref.splitBare.eq_def]
  simp only [Ref.ShippedStrat.bareType, NumKind.toTypeAtom, Option.bind, Ref.typeAtomOfName]
  rw [Ref.splitBare.eq_def]
  rfl

private theorem eval_nodeToSchema_nodeArr1 :
    Ref.shippedNodeToSchema nodeArr1 =
      .array false (.some (.typeOnly [.integer])) (defaultArrayKwOrder true) := by
  rw [Ref.shippedNodeToSchema.eq_def]
  dsimp only [nodeArr1]
  rw [Ref.splitBare.eq_def]
  simp only [Ref.ShippedStrat.bareType, Option.bind]
  rw [Ref.splitBare.eq_def]
  simp only [List.reverse_cons, List.reverse_nil, List.nil_append]
  rw [Ref.shippedStratToSchema.eq_def]
  dsimp only
  rw [eval_nodeToSchema_nodeInt]
  rfl

private theorem objSchemaKeys_nonempty_of_cons (k : String) (v : Ref.ShippedNode)
    (t : Ref.ShippedProps) (req : Option (List String)) (extraKw : List String) :
    (Ref.ShippedStrat.objSchemaKeys (.cons k v t) req extraKw).isEmpty = false := by
  unfold Ref.ShippedStrat.objSchemaKeys Ref.ShippedStrat.isEmptyProps
  simp only [Bool.not_false, Bool.true_and]
  cases hc : extraKw.contains "properties" with
  | false => simp
  | true =>
      have hmem : "properties" ∈ extraKw := List.contains_iff_mem.mp hc
      have hmemF : "properties" ∈ extraKw.filter (fun k => k != "required" || Ref.ShippedStrat.writesReq req) :=
        List.mem_filter.mpr ⟨hmem, by simp⟩
      cases hfk : extraKw.filter (fun k => k != "required" || Ref.ShippedStrat.writesReq req) with
      | nil => rw [hfk] at hmemF; cases hmemF
      | cons x xs => simp

private theorem eval_nodeToSchema_obj (req : Option (List String)) (extraKw : List String) :
    Ref.shippedNodeToSchema
      ⟨.cons (.obj (.cons "a" nodeInt .nil) req extraKw) .nil⟩ =
      Ref.shippedStratToSchema (.obj (.cons "a" nodeInt .nil) req extraKw) := by
  rw [Ref.shippedNodeToSchema.eq_def]
  dsimp only
  rw [Ref.splitBare.eq_def]
  have hbt : (Ref.ShippedStrat.obj (.cons "a" nodeInt .nil) req extraKw).bareType = none := by
    unfold Ref.ShippedStrat.bareType
    rw [objSchemaKeys_nonempty_of_cons]
    rfl
  simp only [hbt, Option.bind]
  rw [Ref.splitBare.eq_def]
  rfl

private theorem eval_nodeToSchema_objAB (req : Option (List String)) (extraKw : List String) :
    Ref.shippedNodeToSchema
      ⟨.cons (.obj (.cons "a" nodeInt (.cons "b" nodeInt .nil)) req extraKw) .nil⟩ =
      Ref.shippedStratToSchema
        (.obj (.cons "a" nodeInt (.cons "b" nodeInt .nil)) req extraKw) := by
  rw [Ref.shippedNodeToSchema.eq_def]
  dsimp only
  rw [Ref.splitBare.eq_def]
  have hbt : (Ref.ShippedStrat.obj (.cons "a" nodeInt (.cons "b" nodeInt .nil)) req extraKw).bareType = none := by
    unfold Ref.ShippedStrat.bareType
    rw [objSchemaKeys_nonempty_of_cons]
    rfl
  simp only [hbt, Option.bind]
  rw [Ref.splitBare.eq_def]
  rfl

private theorem eval_stratToSchema_objA (req : Option (List String)) (extraKw : List String) :
    Ref.shippedStratToSchema (.obj (.cons "a" nodeInt .nil) req extraKw) =
      let hasR := match req with | some (_ :: _) => true | _ => false
      let r : Option (List String) := if hasR then req else none
      let kw :=
        if extraKw.isEmpty then defaultRecordKwOrder true hasR
        else
          let kept := extraKw.filter (fun k => k != "required" || hasR)
          let added := (if !kept.contains "properties" then ["properties"] else []) ++
                       (if hasR && !kept.contains "required" then ["required"] else [])
          (if kept.contains "type" then kept else kept ++ ["type"]) ++ added
      .record false (.some (.cons "a" (.typeOnly [.integer]) .nil)) r kw := by
  rw [Ref.shippedStratToSchema.eq_def]
  dsimp only
  rw [Ref.shippedPropsToSchemaProps.eq_def]
  dsimp only
  rw [eval_nodeToSchema_nodeInt, Ref.shippedPropsToSchemaProps.eq_def]
  rfl

private theorem eval_stratToSchema_objAB (req : Option (List String)) (extraKw : List String) :
    Ref.shippedStratToSchema
      (.obj (.cons "a" nodeInt (.cons "b" nodeInt .nil)) req extraKw) =
      let hasR := match req with | some (_ :: _) => true | _ => false
      let r : Option (List String) := if hasR then req else none
      let kw :=
        if extraKw.isEmpty then defaultRecordKwOrder true hasR
        else
          let kept := extraKw.filter (fun k => k != "required" || hasR)
          let added := (if !kept.contains "properties" then ["properties"] else []) ++
                       (if hasR && !kept.contains "required" then ["required"] else [])
          (if kept.contains "type" then kept else kept ++ ["type"]) ++ added
      .record false (.some (.cons "a" (.typeOnly [.integer])
        (.cons "b" (.typeOnly [.integer]) .nil))) r kw := by
  rw [Ref.shippedStratToSchema.eq_def]
  dsimp only
  rw [Ref.shippedPropsToSchemaProps.eq_def]
  dsimp only
  rw [eval_nodeToSchema_nodeInt, Ref.shippedPropsToSchemaProps.eq_def]
  dsimp only
  rw [eval_nodeToSchema_nodeInt, Ref.shippedPropsToSchemaProps.eq_def]
  rfl

/-! ## 1. `absorb` is not a left identity (keyword order + `Typeless` artifact)

Shipped Rust bug: `genson_rs/node.rs:173-184` and `strategy/object.rs:613-648`.
Absorbing a non-empty object into `.empty` records `["properties", "required"]` in
`extraKeywords` before `"type"` is emitted, yielding keyword order
`["properties", "required", "type"]` instead of `["type", "properties", "required"]`.
Furthermore, absorbing `.empty` into `.empty` injects a `.typeless []` strategy. -/
theorem ce_absorb_not_identity_keywords :
    Ref.shippedNodeToSchema (Ref.shippedAbsorb .empty (Ref.shippedSeqBuild [docA])) =
      .record false (.some (.cons "a" (.typeOnly [.integer]) .nil)) (some ["a"])
        ["properties", "required", "type"] ∧
    Ref.shippedNodeToSchema (Ref.shippedSeqBuild [docA]) =
      .record false (.some (.cons "a" (.typeOnly [.integer]) .nil)) (some ["a"])
        ["type", "properties", "required"] ∧
    Ref.shippedNodeToSchema (Ref.shippedAbsorb .empty (Ref.shippedSeqBuild [docA])) ≠
      Ref.shippedNodeToSchema (Ref.shippedSeqBuild [docA]) ∧
    Ref.shippedAbsorb .empty .empty ≠ .empty := by
  rw [shippedSeqBuild_docA]
  have hAbs : Ref.shippedAbsorb .empty nodeA =
      ⟨.cons (.obj (.cons "a" nodeInt .nil) (some ["a"]) ["properties", "required"]) .nil⟩ :=
    eval_absorb_empty_nodeA 60
  have hL : Ref.shippedNodeToSchema (Ref.shippedAbsorb .empty nodeA) =
      .record false (.some (.cons "a" (.typeOnly [.integer]) .nil)) (some ["a"])
        ["properties", "required", "type"] := by
    rw [hAbs, eval_nodeToSchema_obj, eval_stratToSchema_objA]
    rfl
  have hR : Ref.shippedNodeToSchema nodeA =
      .record false (.some (.cons "a" (.typeOnly [.integer]) .nil)) (some ["a"])
        ["type", "properties", "required"] := by
    have : nodeA = ⟨.cons (.obj (.cons "a" nodeInt .nil) (some ["a"]) []) .nil⟩ := rfl
    rw [this, eval_nodeToSchema_obj, eval_stratToSchema_objA]
    rfl
  have hTypeless : Ref.shippedAbsorb .empty .empty = ⟨.cons (.typeless []) .nil⟩ :=
    eval_absorb_empty_empty 63
  refine ⟨hL, hR, ?_, ?_⟩
  · rw [hL, hR]; decide
  · rw [hTypeless]; decide

/-! ## 2. `absorb` is not associative under `schema_order`

Shipped Rust bug: `genson_rs/node.rs:196-203` (`schema_order`) and `node.rs:399-427`.
Using docs drawn from `[1, {}, [1], {"a": 1}]`:
- `a := shippedSeqBuild [1]`
- `b := shippedSeqBuild [{}, [1]]` (bare `object` followed by non-bare `array`)
- `c := shippedSeqBuild [{"a": 1}]` (upgrades bare `object` to non-bare `record`)

Under `(a ⊕ b) ⊕ c`, `schema_order(b)` moves `array` ahead of bare `object`, so `c`
upgrades `object` in place after `array` (`anyOf [array, record, integer]`).
Under `a ⊕ (b ⊕ c)`, `b ⊕ c` upgrades `object` to non-bare *before* `schema_order`
runs, preserving `[record, array]` (`anyOf [record, array, integer]`). -/
theorem ce_absorb_not_assoc_schema_order :
    let a := Ref.shippedSeqBuild [docInt1]
    let b := Ref.shippedSeqBuild [docEmptyObj, docArr1]
    let c := Ref.shippedSeqBuild [docA]
    Ref.shippedNodeToSchema (Ref.shippedAbsorb (Ref.shippedAbsorb a b) c) ≠
      Ref.shippedNodeToSchema (Ref.shippedAbsorb a (Ref.shippedAbsorb b c)) := by
  dsimp only
  rw [shippedSeqBuild_docInt1, shippedSeqBuild_docEmptyObjArr, shippedSeqBuild_docA]
  have hAB : Ref.shippedAbsorb nodeInt nodeEmptyObjArr =
      ⟨.cons (.num .int []) (.cons (.arr nodeInt []) (.cons (.obj .nil (some []) []) .nil))⟩ :=
    eval_absorb_nodeInt_nodeEmptyObjArr 60
  have hLnode : Ref.shippedAbsorb (Ref.shippedAbsorb nodeInt nodeEmptyObjArr) nodeA =
      ⟨.cons (.num .int [])
        (.cons (.arr nodeInt [])
          (.cons (.obj (.cons "a" nodeInt .nil) (some []) ["properties", "required"]) .nil))⟩ := by
    rw [hAB]; exact eval_absorb_ce2_left 60
  have hBC : Ref.shippedAbsorb nodeEmptyObjArr nodeA =
      ⟨.cons (.obj (.cons "a" nodeInt .nil) (some []) ["properties", "required"])
        (.cons (.arr nodeInt []) .nil)⟩ :=
    eval_absorb_nodeEmptyObjArr_nodeA 60
  have hRnode : Ref.shippedAbsorb nodeInt (Ref.shippedAbsorb nodeEmptyObjArr nodeA) =
      ⟨.cons (.num .int [])
        (.cons (.obj (.cons "a" nodeInt .nil) (some []) ["properties"])
          (.cons (.arr nodeInt []) .nil))⟩ := by
    rw [hBC]; exact eval_absorb_ce2_right 60
  have hLsch : Ref.shippedNodeToSchema (Ref.shippedAbsorb (Ref.shippedAbsorb nodeInt nodeEmptyObjArr) nodeA) =
      .anyOf (.cons (.array false (.some (.typeOnly [.integer])) (defaultArrayKwOrder true))
        (.cons (.record false (.some (.cons "a" (.typeOnly [.integer]) .nil)) none
          ["properties", "type"])
          (.cons (.typeOnly [.integer]) .nil))) := by
    rw [hLnode, Ref.shippedNodeToSchema.eq_def]
    dsimp only
    rw [Ref.splitBare.eq_def]; simp only [Ref.ShippedStrat.bareType, NumKind.toTypeAtom, Option.bind, Ref.typeAtomOfName]
    rw [Ref.splitBare.eq_def]; simp only [Ref.ShippedStrat.bareType, Option.bind]
    rw [Ref.splitBare.eq_def]; simp only [Ref.ShippedStrat.bareType, Ref.ShippedStrat.objSchemaKeys, Ref.ShippedStrat.isEmptyProps, Ref.ShippedStrat.writesReq, Option.bind]
    rw [Ref.splitBare.eq_def]
    simp only [List.reverse_cons, List.reverse_nil, List.nil_append, List.cons_append]
    rw [eval_stratToSchema_objA, Ref.shippedStratToSchema.eq_def]
    dsimp only
    rw [eval_nodeToSchema_nodeInt]
    rfl
  have hRsch : Ref.shippedNodeToSchema (Ref.shippedAbsorb nodeInt (Ref.shippedAbsorb nodeEmptyObjArr nodeA)) =
      .anyOf (.cons (.record false (.some (.cons "a" (.typeOnly [.integer]) .nil)) none
          ["properties", "type"])
        (.cons (.array false (.some (.typeOnly [.integer])) (defaultArrayKwOrder true))
          (.cons (.typeOnly [.integer]) .nil))) := by
    rw [hRnode, Ref.shippedNodeToSchema.eq_def]
    dsimp only
    rw [Ref.splitBare.eq_def]; simp only [Ref.ShippedStrat.bareType, NumKind.toTypeAtom, Option.bind, Ref.typeAtomOfName]
    rw [Ref.splitBare.eq_def]; simp only [Ref.ShippedStrat.bareType, Ref.ShippedStrat.objSchemaKeys, Ref.ShippedStrat.isEmptyProps, Ref.ShippedStrat.writesReq, Option.bind]
    rw [Ref.splitBare.eq_def]; simp only [Ref.ShippedStrat.bareType, Option.bind]
    rw [Ref.splitBare.eq_def]
    simp only [List.reverse_cons, List.reverse_nil, List.nil_append, List.cons_append]
    rw [eval_stratToSchema_objA, Ref.shippedStratToSchema.eq_def]
    dsimp only
    rw [eval_nodeToSchema_nodeInt]
    rfl
  rw [hLsch, hRsch]
  decide

/-! ## 3. `SchemaBuilder::add_builder` under `AUTO` `$schema` is non-associative and unsound

Shipped Rust bug: `genson_rs/builder.rs:21-31, 98-111`.
On `d1 = {"a":1,"b":2}`, `d2 = {"a":1}`, `d3 = {"b":2}`:
- Starting with `uriSet := false`, `(b1 ⊕ b2) ⊕ b3 ≠ b1 ⊕ (b2 ⊕ b3)` (differing
  `extraKeywords`: `["properties", "required"]` vs `["properties"]`).
- When `b1` has adopted `$schema` (via `b1' := bEmpty ⊕ b1` with `bEmpty.uriSet = false`),
  the right-associated merge `b1' ⊕ (b2 ⊕ b3)` falls back to `add_schema(other.to_schema())`,
  stripping `b2 ⊕ b3`'s empty `required: []` to `none`, which preserves `b1'`'s
  `required: ["a", "b"]` and **rejects both `d2` and `d3`** under `Ref.acceptsBase`.
- By contrast, `Summary.fold [d1, d2, d3]` strictly accepts every input document
  via `Summary.fold_sound`. -/
theorem ce_addBuilder_auto_non_assoc_and_unsound :
    let bEmpty : Ref.ShippedBuilder := { uriSet := false, root := .empty }
    let b1 : Ref.ShippedBuilder := { uriSet := false, root := Ref.shippedSeqBuild [docAB] }
    let b2 : Ref.ShippedBuilder := { uriSet := false, root := Ref.shippedSeqBuild [docA1B2_A] }
    let b3 : Ref.ShippedBuilder := { uriSet := false, root := Ref.shippedSeqBuild [docA1B2_B] }
    let b1' := Ref.shippedAddBuilderAuto bEmpty b1
    Ref.shippedAddBuilderAuto (Ref.shippedAddBuilderAuto b1 b2) b3 ≠
      Ref.shippedAddBuilderAuto b1 (Ref.shippedAddBuilderAuto b2 b3) ∧
    Ref.shippedAddBuilderAuto (Ref.shippedAddBuilderAuto b1' b2) b3 ≠
      Ref.shippedAddBuilderAuto b1' (Ref.shippedAddBuilderAuto b2 b3) ∧
    Ref.acceptsBase
      (Ref.shippedNodeToSchema (Ref.shippedAddBuilderAuto b1' (Ref.shippedAddBuilderAuto b2 b3)).root)
      docA1B2_A = false ∧
    Ref.acceptsBase
      (Ref.shippedNodeToSchema (Ref.shippedAddBuilderAuto b1' (Ref.shippedAddBuilderAuto b2 b3)).root)
      docA1B2_B = false ∧
    (∀ d ∈ [docAB, docA1B2_A, docA1B2_B],
      Ref.acceptsBase (Summary.fold [docAB, docA1B2_A, docA1B2_B]).toBaseSchema d = true) := by
  dsimp only
  rw [shippedSeqBuild_docAB, shippedSeqBuild_docA1B2_A, shippedSeqBuild_docA1B2_B]
  have hL3 : Ref.shippedAddBuilderAuto
      (Ref.shippedAddBuilderAuto ⟨false, nodeAB⟩ ⟨false, nodeA⟩) ⟨false, nodeB2⟩ =
      ⟨true, ⟨.cons (.obj (.cons "a" nodeInt (.cons "b" nodeInt .nil)) (some [])
        ["properties", "required"]) .nil⟩⟩ := by
    simp only [Ref.shippedAddBuilderAuto, Bool.not_false, Bool.not_true, ↓reduceIte,
      Bool.false_eq_true]
    congr 1
    simp only [Ref.shippedAbsorb]
    dsimp only [nodeAB]
    rw [eval_absorb_nodeAB_nodeA 60 []]
    have hstrip : Ref.stripEmptyReqNode nodeB2 = nodeB2 := by decide
    rw [hstrip, eval_absorb_ce3_left 60 (Ref.mergeExtraKw [] ["properties", "required"])]
    rfl
  have h23 : Ref.shippedAddBuilderAuto ⟨false, nodeA⟩ ⟨false, nodeB2⟩ =
      ⟨true, ⟨.cons (.obj (.cons "a" nodeInt (.cons "b" nodeInt .nil)) (some [])
        ["properties", "required"]) .nil⟩⟩ := by
    simp only [Ref.shippedAddBuilderAuto, Bool.not_false, ↓reduceIte]
    congr 1
    exact eval_absorb_nodeA_nodeB2 60
  have hR3 : Ref.shippedAddBuilderAuto ⟨false, nodeAB⟩
      (Ref.shippedAddBuilderAuto ⟨false, nodeA⟩ ⟨false, nodeB2⟩) =
      ⟨true, ⟨.cons (.obj (.cons "a" nodeInt (.cons "b" nodeInt .nil)) (some [])
        ["properties"]) .nil⟩⟩ := by
    rw [h23]
    simp only [Ref.shippedAddBuilderAuto, Bool.not_false, ↓reduceIte]
    congr 1
    exact eval_absorb_nodeAB_reqEmpty 60
  have hb1' : Ref.shippedAddBuilderAuto ⟨false, .empty⟩ ⟨false, nodeAB⟩ =
      ⟨true, ⟨.cons (.obj (.cons "a" nodeInt (.cons "b" nodeInt .nil)) (some ["a", "b"])
        ["properties", "required"]) .nil⟩⟩ := by
    simp only [Ref.shippedAddBuilderAuto, Bool.not_false, ↓reduceIte]
    congr 1
    exact eval_absorb_empty_nodeAB 60
  have hL4 : Ref.shippedAddBuilderAuto
      (Ref.shippedAddBuilderAuto (Ref.shippedAddBuilderAuto ⟨false, .empty⟩ ⟨false, nodeAB⟩)
        ⟨false, nodeA⟩) ⟨false, nodeB2⟩ =
      ⟨true, ⟨.cons (.obj (.cons "a" nodeInt (.cons "b" nodeInt .nil)) (some [])
        ["properties", "required"]) .nil⟩⟩ := by
    rw [hb1']
    simp only [Ref.shippedAddBuilderAuto, Bool.not_true, Bool.false_eq_true, ↓reduceIte]
    congr 1
    simp only [Ref.shippedAbsorb]
    have hstripA : Ref.stripEmptyReqNode nodeA = nodeA := by decide
    have hstripB : Ref.stripEmptyReqNode nodeB2 = nodeB2 := by decide
    rw [hstripA, eval_absorb_nodeAB_nodeA 60 ["properties", "required"]]
    rw [hstripB, eval_absorb_ce3_left 60 (Ref.mergeExtraKw ["properties", "required"] ["properties", "required"])]
    rfl
  have hR4 : Ref.shippedAddBuilderAuto
      (Ref.shippedAddBuilderAuto ⟨false, .empty⟩ ⟨false, nodeAB⟩)
      (Ref.shippedAddBuilderAuto ⟨false, nodeA⟩ ⟨false, nodeB2⟩) =
      ⟨true, ⟨.cons (.obj (.cons "a" nodeInt (.cons "b" nodeInt .nil)) (some ["a", "b"])
        ["properties", "required"]) .nil⟩⟩ := by
    rw [hb1', h23]
    simp only [Ref.shippedAddBuilderAuto, Bool.not_true, Bool.false_eq_true, ↓reduceIte]
    congr 1
    simp only [Ref.shippedAbsorb]
    have hstrip : Ref.stripEmptyReqNode
        ⟨.cons (.obj (.cons "a" nodeInt (.cons "b" nodeInt .nil)) (some [])
          ["properties", "required"]) .nil⟩ =
        ⟨.cons (.obj (.cons "a" nodeInt (.cons "b" nodeInt .nil)) none
          ["properties", "required"]) .nil⟩ := by decide
    rw [hstrip, eval_absorb_nodeAB_reqNone 60 ["properties", "required"]]
    rfl
  have hR4sch : Ref.shippedNodeToSchema
      (Ref.shippedAddBuilderAuto
        (Ref.shippedAddBuilderAuto ⟨false, .empty⟩ ⟨false, nodeAB⟩)
        (Ref.shippedAddBuilderAuto ⟨false, nodeA⟩ ⟨false, nodeB2⟩)).root =
      .record false (.some (.cons "a" (.typeOnly [.integer])
        (.cons "b" (.typeOnly [.integer]) .nil))) (some ["a", "b"])
        ["properties", "required", "type"] := by
    rw [hR4, eval_nodeToSchema_objAB, eval_stratToSchema_objAB]
    rfl
  refine ⟨?_, ?_, ?_, ?_, Summary.fold_sound [docAB, docA1B2_A, docA1B2_B]⟩
  · rw [hL3, hR3]; decide
  · rw [hL4, hR4]; decide
  · rw [hR4sch, eval_acceptsBase_record]; decide
  · rw [hR4sch, eval_acceptsBase_record]; decide

/-! ## 4. First-seen property order is not commutative (`SemEq` holds)

Combining `{"a": 1}` and `{"b": 1}` in opposite orders produces distinct `Summary`
values (property order `["a", "b"]` vs `["b", "a"]`), while `Summary.SemEq` holds
by `Summary.combine_comm_semEq`. -/
theorem ce_key_order_not_comm :
    Summary.combine (Summary.ofVal docA) (Summary.ofVal docB) ≠
      Summary.combine (Summary.ofVal docB) (Summary.ofVal docA) ∧
    Summary.SemEq
      (Summary.combine (Summary.ofVal docA) (Summary.ofVal docB))
      (Summary.combine (Summary.ofVal docB) (Summary.ofVal docA)) := by
  refine ⟨?_, Summary.combine_comm_semEq (Summary.wf_ofVal_all docA) (Summary.wf_ofVal_all docB)⟩
  simp only [docA, docB, Summary.ofVal_obj, Summary.ofFieldList_cons, Summary.ofFieldList_nil,
    Summary.ofVal_int, Summary.singletonObj, Summary.singletonNum, Summary.combine_mk,
    PropList.insertOrMerge_nil, PropList.merge_cons, PropList.merge_nil,
    PropList.insertOrMerge_cons, ObjOpt.combine_some, ArrOpt.combine_none_right,
    optNumJoin_none_right]
  decide

/-! ## 5. Dropping the first occurrence changes `Summary.fold`

On `[a, b, a]`, keeping only the last occurrence (`[b, a]`) changes the first-seen
property order compared to `Summary.fold [a, b, a]`. Keeping the first occurrence
(`dedupFirst`) preserves exact equality via `Summary.fold_dedupFirst_eq`. -/
theorem ce_drop_first_not_equal :
    Summary.fold [docB, docA] ≠ Summary.fold [docA, docB, docA] ∧
    Summary.fold (dedupFirst [docA, docB, docA]) = Summary.fold [docA, docB, docA] := by
  refine ⟨?_, Summary.fold_dedupFirst_eq [docA, docB, docA]⟩
  simp only [docA, docB, Summary.fold, List.foldl_cons, List.foldl_nil, Summary.combine_empty_left,
    Summary.ofVal_obj, Summary.ofFieldList_cons, Summary.ofFieldList_nil,
    Summary.ofVal_int, Summary.singletonObj, Summary.singletonNum, Summary.combine_mk,
    PropList.insertOrMerge_nil, PropList.insertOrMerge_cons, beq_iff_eq, String.reduceEq,
    ↓reduceIte, PropList.merge_cons, PropList.merge_nil, ObjOpt.combine_some,
    ObjOpt.combine_none_left, ArrOpt.combine_none_right, optNumJoin, NumKind.join]
  decide

/-! ## 6. Pairwise `unifyRecordPair` is not associative (property order)

Shipped Rust bug: `unification.rs:1352-1459` (`in_both`, `only_a`, `only_b` order).
On `[{a: int, b: int}, {a: int, c: int}, {b: int, c: int}]`, left association emits
property order `["b", "c", "a"]`, whereas right association emits `["a", "b", "c"]`. -/
theorem ce_unify_record_pair_not_assoc_order :
    let ti := JSchema.typeOnly [.integer]
    let rAB := JSchema.record false (.some (.cons "a" ti (.cons "b" ti .nil)))
      (some ["a", "b"]) (defaultRecordKwOrder true true)
    let rAC := JSchema.record false (.some (.cons "a" ti (.cons "c" ti .nil)))
      (some ["a", "c"]) (defaultRecordKwOrder true true)
    let rBC := JSchema.record false (.some (.cons "b" ti (.cons "c" ti .nil)))
      (some ["b", "c"]) (defaultRecordKwOrder true true)
    let step := Ref.unifyPairNoPromo 16
    let left := (Ref.unifyRecordPair {} rAB rAC step).bind (fun ab =>
      Ref.unifyRecordPair {} ab rBC step)
    let right := (Ref.unifyRecordPair {} rAC rBC step).bind (fun bc =>
      Ref.unifyRecordPair {} rAB bc step)
    left = some (.record false
      (.some (.cons "b" (.typeOnly [.null, .integer])
        (.cons "c" (.typeOnly [.null, .integer])
          (.cons "a" (.typeOnly [.null, .integer]) .nil))))
      none (defaultRecordKwOrder true false)) ∧
    right = some (.record false
      (.some (.cons "a" (.typeOnly [.null, .integer])
        (.cons "b" (.typeOnly [.null, .integer])
          (.cons "c" (.typeOnly [.null, .integer]) .nil))))
      none (defaultRecordKwOrder true false)) ∧
    left ≠ right := by
  dsimp only
  have hStepII : ∀ k, Ref.unifyPairNoPromo 16 {} k (.typeOnly [.integer]) (.typeOnly [.integer]) =
      some (.typeOnly [.integer]) := by
    intro k; rw [Ref.unifyPairNoPromo]; simp [Ref.schemasCompatible]
  have hL : (Ref.unifyRecordPair {}
      (.record false (.some (.cons "a" (.typeOnly [.integer])
        (.cons "b" (.typeOnly [.integer]) .nil))) (some ["a", "b"]) (defaultRecordKwOrder true true))
      (.record false (.some (.cons "a" (.typeOnly [.integer])
        (.cons "c" (.typeOnly [.integer]) .nil))) (some ["a", "c"]) (defaultRecordKwOrder true true))
      (Ref.unifyPairNoPromo 16)).bind (fun ab =>
        Ref.unifyRecordPair {} ab
          (.record false (.some (.cons "b" (.typeOnly [.integer])
            (.cons "c" (.typeOnly [.integer]) .nil))) (some ["b", "c"]) (defaultRecordKwOrder true true))
          (Ref.unifyPairNoPromo 16)) =
      some (.record false
        (.some (.cons "b" (.typeOnly [.null, .integer])
          (.cons "c" (.typeOnly [.null, .integer])
            (.cons "a" (.typeOnly [.null, .integer]) .nil))))
        none (defaultRecordKwOrder true false)) := by
    have hL1Step : ∀ step u, step {} "a" (.typeOnly [.integer]) (.typeOnly [.integer]) = some u →
      Ref.unifyRecordPair {}
        (.record false (.some (.cons "a" (.typeOnly [.integer])
          (.cons "b" (.typeOnly [.integer]) .nil))) (some ["a", "b"]) (defaultRecordKwOrder true true))
        (.record false (.some (.cons "a" (.typeOnly [.integer])
          (.cons "c" (.typeOnly [.integer]) .nil))) (some ["a", "c"]) (defaultRecordKwOrder true true))
        step =
      some (.record false
        (.some (.cons "a" u
          (.cons "b" (.typeOnly [.null, .integer])
            (.cons "c" (.typeOnly [.null, .integer]) .nil))))
        (some ["a"]) (defaultRecordKwOrder true true)) := by
      intro step u hu
      unfold Ref.unifyRecordPair
      simp [Ref.isRecordSchema, Ref.isEmptyRecordSchema, Ref.recordPropsList, Ref.recordReqList,
        Ref.nonNullView, SchemaProps.toList, SchemaProps.ofList, defaultRecordKwOrder, hu,
        Ref.makeNullable]
    have hL2Step : ∀ step ub uc,
      step {} "b" (.typeOnly [.integer]) (.typeOnly [.integer]) = some ub →
      step {} "c" (.typeOnly [.integer]) (.typeOnly [.integer]) = some uc →
      Ref.unifyRecordPair {}
        (.record false
          (.some (.cons "a" (.typeOnly [.integer])
            (.cons "b" (.typeOnly [.null, .integer])
              (.cons "c" (.typeOnly [.null, .integer]) .nil))))
          (some ["a"]) (defaultRecordKwOrder true true))
        (.record false (.some (.cons "b" (.typeOnly [.integer])
          (.cons "c" (.typeOnly [.integer]) .nil))) (some ["b", "c"]) (defaultRecordKwOrder true true))
        step =
      some (.record false
        (.some (.cons "b" (Ref.makeNullable ub)
          (.cons "c" (Ref.makeNullable uc)
            (.cons "a" (.typeOnly [.null, .integer]) .nil))))
        none (defaultRecordKwOrder true false)) := by
      intro step ub uc hb hc
      unfold Ref.unifyRecordPair
      simp [Ref.isRecordSchema, Ref.isEmptyRecordSchema, Ref.recordPropsList, Ref.recordReqList,
        Ref.nonNullView, SchemaProps.toList, SchemaProps.ofList, defaultRecordKwOrder, hb, hc,
        Ref.makeNullable]
    rw [hL1Step _ _ (hStepII "a")]; dsimp only [Option.bind]
    rw [hL2Step _ _ _ (hStepII "b") (hStepII "c")]; rfl
  have hR : (Ref.unifyRecordPair {}
      (.record false (.some (.cons "a" (.typeOnly [.integer])
        (.cons "c" (.typeOnly [.integer]) .nil))) (some ["a", "c"]) (defaultRecordKwOrder true true))
      (.record false (.some (.cons "b" (.typeOnly [.integer])
        (.cons "c" (.typeOnly [.integer]) .nil))) (some ["b", "c"]) (defaultRecordKwOrder true true))
      (Ref.unifyPairNoPromo 16)).bind (fun bc =>
        Ref.unifyRecordPair {}
          (.record false (.some (.cons "a" (.typeOnly [.integer])
            (.cons "b" (.typeOnly [.integer]) .nil))) (some ["a", "b"]) (defaultRecordKwOrder true true))
          bc (Ref.unifyPairNoPromo 16)) =
      some (.record false
        (.some (.cons "a" (.typeOnly [.null, .integer])
          (.cons "b" (.typeOnly [.null, .integer])
            (.cons "c" (.typeOnly [.null, .integer]) .nil))))
        none (defaultRecordKwOrder true false)) := by
    have hR1Step : ∀ step u, step {} "c" (.typeOnly [.integer]) (.typeOnly [.integer]) = some u →
      Ref.unifyRecordPair {}
        (.record false (.some (.cons "a" (.typeOnly [.integer])
          (.cons "c" (.typeOnly [.integer]) .nil))) (some ["a", "c"]) (defaultRecordKwOrder true true))
        (.record false (.some (.cons "b" (.typeOnly [.integer])
          (.cons "c" (.typeOnly [.integer]) .nil))) (some ["b", "c"]) (defaultRecordKwOrder true true))
        step =
      some (.record false
        (.some (.cons "c" u
          (.cons "a" (.typeOnly [.null, .integer])
            (.cons "b" (.typeOnly [.null, .integer]) .nil))))
        (some ["c"]) (defaultRecordKwOrder true true)) := by
      intro step u hu
      unfold Ref.unifyRecordPair
      simp [Ref.isRecordSchema, Ref.isEmptyRecordSchema, Ref.recordPropsList, Ref.recordReqList,
        Ref.nonNullView, SchemaProps.toList, SchemaProps.ofList, defaultRecordKwOrder, hu,
        Ref.makeNullable]
    have hR2Step : ∀ step ua ub,
      step {} "a" (.typeOnly [.integer]) (.typeOnly [.integer]) = some ua →
      step {} "b" (.typeOnly [.integer]) (.typeOnly [.integer]) = some ub →
      Ref.unifyRecordPair {}
        (.record false (.some (.cons "a" (.typeOnly [.integer])
          (.cons "b" (.typeOnly [.integer]) .nil))) (some ["a", "b"]) (defaultRecordKwOrder true true))
        (.record false
          (.some (.cons "c" (.typeOnly [.integer])
            (.cons "a" (.typeOnly [.null, .integer])
              (.cons "b" (.typeOnly [.null, .integer]) .nil))))
          (some ["c"]) (defaultRecordKwOrder true true))
        step =
      some (.record false
        (.some (.cons "a" (Ref.makeNullable ua)
          (.cons "b" (Ref.makeNullable ub)
            (.cons "c" (.typeOnly [.null, .integer]) .nil))))
        none (defaultRecordKwOrder true false)) := by
      intro step ua ub ha hb
      unfold Ref.unifyRecordPair
      simp [Ref.isRecordSchema, Ref.isEmptyRecordSchema, Ref.recordPropsList, Ref.recordReqList,
        Ref.nonNullView, SchemaProps.toList, SchemaProps.ofList, defaultRecordKwOrder, ha, hb,
        Ref.makeNullable]
    rw [hR1Step _ _ (hStepII "c")]; dsimp only [Option.bind]
    rw [hR2Step _ _ _ (hStepII "a") (hStepII "b")]; rfl
  refine ⟨hL, hR, ?_⟩
  rw [hL, hR]; decide

/-! ## 7. Mixed scalar promotion is not idempotent & dropped in `unifyPairNoPromo`

Shipped Rust bug: `unification.rs:513-589, 592-607, 770-803`.
- Sequential unification on `[integer, string]` promotes to
  `{x__integer: integer, x__string: string}` (non-nullable).
- Re-introducing `integer` in `[integer, string, integer]` wraps the scalar against the
  promoted record and marks both fields **nullable** (`["null", "integer"]`,
  `["null", "string"]`), proving non-idempotence.
- `Ref.unifyPairNoPromo` returns `none` on `(integer, string)`, dropping mixed scalar
  promotion relative to sequential unification. -/
private theorem eval_unifyPairSeq_int_str (f : Nat) :
    Ref.unifyFieldPairSeq (f + 1) {} "x" (.typeOnly [.integer]) (.typeOnly [.string]) =
      some (.record false
        (.some (.cons "x__integer" (.typeOnly [.integer])
          (.cons "x__string" (.typeOnly [.string]) .nil)))
        none (defaultRecordKwOrder true false)) := by
  rw [Ref.unifyFieldPairSeq.eq_def]
  simp [Ref.schemasCompatible, Ref.isNullSchema, Ref.nonNullView, Ref.isArraySchema,
    Ref.isRecordSchema, Ref.isEmptyRecordSchema, Ref.isScalarSchema,
    Ref.tryMixedScalarPromotion, Ref.baseTypeAtom, Ref.schemaTypes,
    Config.promotedScalarKey, defaultRecordKwOrder, TypeAtom.name, TypeAtom.isScalar]
  decide

private theorem eval_unifySeq_int_str (f : Nat) :
    Ref.unifyFieldSchemasSeq (f + 2) {} "x" [.typeOnly [.integer], .typeOnly [.string]] =
      some (.record false
        (.some (.cons "x__integer" (.typeOnly [.integer])
          (.cons "x__string" (.typeOnly [.string]) .nil)))
        none (defaultRecordKwOrder true false)) := by
  rw [Ref.unifyFieldSchemasSeq.eq_def]
  simp only [List.foldlM_cons, List.foldlM_nil]
  have hne : (JSchema.typeOnly [.integer] == JSchema.typeOnly [.string]) = false := by decide
  simp only [hne, Bool.false_eq_true, ↓reduceIte, eval_unifyPairSeq_int_str f, bind, Option.bind, pure]

private theorem eval_unifySeq_int_str_int (f : Nat) :
    Ref.unifyFieldSchemasSeq (f + 3) {} "x"
      [.typeOnly [.integer], .typeOnly [.string], .typeOnly [.integer]] =
      some (.record false
        (.some (.cons "x__integer" (.typeOnly [.null, .integer])
          (.cons "x__string" (.typeOnly [.null, .string]) .nil)))
        none (defaultRecordKwOrder true false)) := by
  rw [Ref.unifyFieldSchemasSeq.eq_def]
  simp only [List.foldlM_cons, List.foldlM_nil]
  have hne : (JSchema.typeOnly [.integer] == JSchema.typeOnly [.string]) = false := by decide
  simp only [hne, Bool.false_eq_true, ↓reduceIte, eval_unifyPairSeq_int_str (f + 1), bind, Option.bind]
  have hne2 : (JSchema.record false
      (.some (.cons "x__integer" (.typeOnly [.integer])
        (.cons "x__string" (.typeOnly [.string]) .nil)))
      none (defaultRecordKwOrder true false) == JSchema.typeOnly [.integer]) = false := by decide
  simp only [hne2, Bool.false_eq_true, ↓reduceIte]
  rw [Ref.unifyFieldPairSeq.eq_def]
  have hSingleInt : Ref.unifyFieldSchemasSeq (f + 1) {} "x__integer"
      [.typeOnly [.integer], .typeOnly [.integer]] = some (.typeOnly [.integer]) := by
    rw [Ref.unifyFieldSchemasSeq.eq_def]; simp [List.foldlM_cons, List.foldlM_nil]
  have hSingleStr : Ref.unifyFieldSchemasSeq (f + 1) {} "x__string"
      [.typeOnly [.string]] = some (.typeOnly [.string]) := by
    rw [Ref.unifyFieldSchemasSeq.eq_def]; rfl
  have hRec : ∀ uf u1 u2,
      uf {} "x__integer" [.typeOnly [.integer], .typeOnly [.integer]] = some u1 →
      uf {} "x__string" [.typeOnly [.string]] = some u2 →
      Ref.unifyRecordSchemas {}
        [.record false
          (.some (.cons "x__integer" (.typeOnly [.integer])
            (.cons "x__string" (.typeOnly [.string]) .nil)))
          none (defaultRecordKwOrder true false),
         .record false (.some (.cons "x__integer" (.typeOnly [.integer]) .nil))
          none (defaultRecordKwOrder true false)] uf =
      some (.record false
        (.some (.cons "x__integer" (Ref.makeNullable u1)
          (.cons "x__string" (Ref.makeNullable u2) .nil)))
        none (defaultRecordKwOrder true false)) := by
    intro uf u1 u2 h1 h2
    unfold Ref.unifyRecordSchemas
    simp [Ref.isRecordSchema, Ref.isEmptyRecordSchema, Ref.recordPropsList, Ref.recordReqList,
      Ref.addFieldSchema, Ref.incCount, Ref.getCount, Ref.nonNullView, SchemaProps.toList,
      SchemaProps.ofList, defaultRecordKwOrder, h1, h2]
  have hCompat : Ref.schemasCompatible
      (.record false
        (.some (.cons "x__integer" (.typeOnly [.integer])
          (.cons "x__string" (.typeOnly [.string]) .nil)))
        none (defaultRecordKwOrder true false))
      (.typeOnly [.integer]) = none := by decide
  simp only [hCompat, Ref.isArraySchema, Ref.isRecordSchema, Ref.isEmptyRecordSchema,
    Ref.isScalarSchema, Ref.baseTypeAtom, Ref.schemaTypes, Config.promotedScalarKey,
    TypeAtom.name, TypeAtom.isScalar, Bool.false_eq_true, Bool.false_and, Bool.true_and,
    Bool.and_true, Bool.or_false, Bool.not_true, ↓reduceIte]
  change (Ref.unifyRecordSchemas {}
      [.record false
        (.some (.cons "x__integer" (.typeOnly [.integer])
          (.cons "x__string" (.typeOnly [.string]) .nil)))
        none (defaultRecordKwOrder true false),
       .record false (.some (.cons "x__integer" (.typeOnly [.integer]) .nil))
        none (defaultRecordKwOrder true false)]
      (Ref.unifyFieldSchemasSeq (f + 1))).bind pure = _
  rw [hRec _ _ _ hSingleInt hSingleStr]
  rfl

theorem ce_mixed_scalar_promo_not_idempotent :
    let ti := JSchema.typeOnly [.integer]
    let ts := JSchema.typeOnly [.string]
    Ref.unifyFieldSchemasSeqDefault {} "x" [ti, ts] =
      some (.record false
        (.some (.cons "x__integer" ti (.cons "x__string" ts .nil)))
        none (defaultRecordKwOrder true false)) ∧
    Ref.unifyFieldSchemasSeqDefault {} "x" [ti, ts, ti] =
      some (.record false
        (.some (.cons "x__integer" (.typeOnly [.null, .integer])
          (.cons "x__string" (.typeOnly [.null, .string]) .nil)))
        none (defaultRecordKwOrder true false)) ∧
    Ref.unifyFieldSchemasSeqDefault {} "x" [ti, ts] ≠
      Ref.unifyFieldSchemasSeqDefault {} "x" [ti, ts, ti] ∧
    Ref.unifyPairNoPromo 16 {} "x" ti ts = none := by
  dsimp only
  have h2 : Ref.unifyFieldSchemasSeqDefault {} "x" [.typeOnly [.integer], .typeOnly [.string]] =
      some (.record false
        (.some (.cons "x__integer" (.typeOnly [.integer])
          (.cons "x__string" (.typeOnly [.string]) .nil)))
        none (defaultRecordKwOrder true false)) :=
    eval_unifySeq_int_str 14
  have h3 : Ref.unifyFieldSchemasSeqDefault {} "x"
      [.typeOnly [.integer], .typeOnly [.string], .typeOnly [.integer]] =
      some (.record false
        (.some (.cons "x__integer" (.typeOnly [.null, .integer])
          (.cons "x__string" (.typeOnly [.null, .string]) .nil)))
        none (defaultRecordKwOrder true false)) :=
    eval_unifySeq_int_str_int 13
  have hnp : Ref.unifyPairNoPromo 16 {} "x" (.typeOnly [.integer]) (.typeOnly [.string]) = none := by
    rw [Ref.unifyPairNoPromo]; decide
  refine ⟨h2, h3, ?_, hnp⟩
  rw [h2, h3]; decide

/-! ## 8. Early per-row forced-map rewriting diverges from post-merge `finalizeShipped`

Shipped Rust bug: `map_inference.rs:59-164`, `schema.rs:459`.
1. Under `forceFieldTypes := [("m", .map)], noUnify := ["b"]`:
   - Row 1 `{"m": {"a": 1}}` rewrites early to `map(integer)`.
   - Row 2 `{"m": {"b": 1.5}}` rewrites early to `map(number)`.
   - Merging the early map values via `Ref.unifyAnyOfScalars` widens to `number`,
     whereas post-merge `Ref.finalizeShipped` sees `"b" ∈ noUnify` alongside `"a"` and
     emits `map(string)`.
2. Under `forceFieldTypes := [("m", .map)]` (even with `noUnify := []`):
   - Combining early map values `[integer, number]` via `Ref.unifyFieldSchemasSeqDefault`
     promotes to `{m__integer: integer, m__number: number}`, whereas post-merge
     `Ref.finalizeShipped` widens them to `map(number)`. -/
private theorem eval_rewrite_forced_map_scalar (f : Nat) (cfg : Config)
    (k : String) (t : TypeAtom)
    (hforce : cfg.lookupForce "m" = some .map)
    (hnp : cfg.lookupForceParent "m" = none)
    (hnotScalar : cfg.isForcedScalar "m" = false)
    (hThresh : 1 < cfg.mapThreshold)
    (ht : t = .integer ∨ t = .number) :
    Ref.rewriteObjectsAux (f + 3) cfg none true
      (.record false
        (.some (.cons "m"
          (.record false (.some (.cons k (.typeOnly [t]) .nil)) (some [k])
            (defaultRecordKwOrder true true)) .nil))
        (some ["m"]) (defaultRecordKwOrder true true)) =
      .record false (.some (.cons "m" (.map false (.typeOnly [t]) defaultMapKwOrder) .nil))
        (some ["m"]) (defaultRecordKwOrder true true) := by
  have hnot : ¬ (0 + 1 ≥ cfg.mapThreshold) := by omega
  rw [Ref.rewriteObjectsAux.eq_def]
  simp only [Option.bind, Option.isSome_none, SchemaProps.toList, hnp, hnotScalar,
    List.any_cons, List.any_nil, List.length_cons, List.length_nil,
    decide_false, Bool.false_and, Bool.or_false, Bool.false_eq_true,
    ↓reduceIte, hnot]
  have hnsr : (none == some ForceKind.record) = false := rfl
  simp only [hnsr, Bool.false_eq_true, ↓reduceIte]
  rw [Ref.rewriteProps.eq_def]; dsimp only
  rw [Ref.rewriteObjectsAux.eq_def]
  simp only [hnotScalar, Bool.false_eq_true, Bool.false_and, ↓reduceIte,
    Option.bind, hforce, Ref.forcedMapValueSchema, SchemaProps.toList,
    List.map_cons, List.map_nil, Ref.mapValueSchema]
  rcases ht with rfl | rfl
  · simp [Ref.isNullSchema, Ref.nonNullView, Ref.schemaTypes, Ref.rewriteObjectsAux.eq_def,
      Ref.rewriteProps.eq_def]; decide
  · simp [Ref.isNullSchema, Ref.nonNullView, Ref.schemaTypes, Ref.rewriteObjectsAux.eq_def,
      Ref.rewriteProps.eq_def]; decide

private theorem eval_rewrite_forced_map_pair (f : Nat) (cfg : Config) (outAtom : TypeAtom)
    (hforce : cfg.lookupForce "m" = some .map)
    (hnp : cfg.lookupForceParent "m" = none)
    (hnotScalar : cfg.isForcedScalar "m" = false)
    (hThresh : 1 < cfg.mapThreshold)
    (hmapVal : Ref.forcedMapValueSchema cfg (some "m")
      (.record false
        (.some (.cons "a" (.typeOnly [.integer]) (.cons "b" (.typeOnly [.number]) .nil)))
        none (defaultRecordKwOrder true false)) = .typeOnly [outAtom])
    (hout : outAtom = .string ∨ outAtom = .number) :
    Ref.rewriteObjectsAux (f + 3) cfg none true
      (.record false
        (.some (.cons "m"
          (.record false
            (.some (.cons "a" (.typeOnly [.integer]) (.cons "b" (.typeOnly [.number]) .nil)))
            none (defaultRecordKwOrder true false)) .nil))
        (some ["m"]) (defaultRecordKwOrder true true)) =
      .record false (.some (.cons "m" (.map false (.typeOnly [outAtom]) defaultMapKwOrder) .nil))
        (some ["m"]) (defaultRecordKwOrder true true) := by
  have hnot : ¬ (0 + 1 ≥ cfg.mapThreshold) := by omega
  rw [Ref.rewriteObjectsAux.eq_def]
  simp only [Option.bind, Option.isSome_none, SchemaProps.toList, hnp, hnotScalar,
    List.any_cons, List.any_nil, List.length_cons, List.length_nil,
    decide_false, Bool.false_and, Bool.or_false, Bool.false_eq_true,
    ↓reduceIte, hnot]
  have hnsr : (none == some ForceKind.record) = false := rfl
  simp only [hnsr, Bool.false_eq_true, ↓reduceIte]
  rw [Ref.rewriteProps.eq_def]; dsimp only
  rw [Ref.rewriteObjectsAux.eq_def]
  simp only [hnotScalar, Bool.false_eq_true, Bool.false_and, ↓reduceIte,
    Option.bind, hforce, hmapVal, Ref.schemaTypes, List.contains]
  rcases hout with rfl | rfl <;>
    (simp [Ref.rewriteObjectsAux.eq_def, Ref.rewriteProps.eq_def]; try decide)

theorem ce_early_forced_map_diverges :
    let cfgNoUnify : Config := { forceFieldTypes := [("m", .map)], noUnify := ["b"] }
    let cfgPlain : Config := { forceFieldTypes := [("m", .map)] }
    let row1 : JVal := .obj (.cons "m" (.obj (.cons "a" (.int 1) .nil)) .nil)
    let row2 : JVal := .obj (.cons "m" (.obj (.cons "b" (.float "1.5") .nil)) .nil)
    let early1 := Ref.rewriteObjects cfgNoUnify none true (Summary.ofVal row1).toBaseSchema
    let early2 := Ref.rewriteObjects cfgNoUnify none true (Summary.ofVal row2).toBaseSchema
    early1 = .record false (.some (.cons "m" (.map false (.typeOnly [.integer]) defaultMapKwOrder) .nil))
      (some ["m"]) (defaultRecordKwOrder true true) ∧
    early2 = .record false (.some (.cons "m" (.map false (.typeOnly [.number]) defaultMapKwOrder) .nil))
      (some ["m"]) (defaultRecordKwOrder true true) ∧
    Ref.unifyAnyOfScalars cfgNoUnify "m" [.typeOnly [.integer], .typeOnly [.number]] =
      some (.typeOnly [.number]) ∧
    Ref.finalizeShipped cfgNoUnify (Summary.fold [row1, row2]).toBaseSchema =
      .record false (.some (.cons "m" (.map false (.typeOnly [.string]) defaultMapKwOrder) .nil))
        (some ["m"]) (defaultRecordKwOrder true true) ∧
    Ref.finalizeShipped cfgPlain (Summary.fold [row1, row2]).toBaseSchema =
      .record false (.some (.cons "m" (.map false (.typeOnly [.number]) defaultMapKwOrder) .nil))
        (some ["m"]) (defaultRecordKwOrder true true) ∧
    Ref.unifyFieldSchemasSeqDefault cfgPlain "m" [.typeOnly [.integer], .typeOnly [.number]] =
      some (.record false
        (.some (.cons "m__integer" (.typeOnly [.integer])
          (.cons "m__number" (.typeOnly [.number]) .nil)))
        none (defaultRecordKwOrder true false)) := by
  dsimp only
  have hS1 : (Summary.ofVal (.obj (.cons "m" (.obj (.cons "a" (.int 1) .nil)) .nil))).toBaseSchema =
      .record false
        (.some (.cons "m"
          (.record false (.some (.cons "a" (.typeOnly [.integer]) .nil)) (some ["a"])
            (defaultRecordKwOrder true true)) .nil))
        (some ["m"]) (defaultRecordKwOrder true true) := by
    simp only [Summary.ofVal_obj, Summary.ofFieldList_cons, Summary.ofFieldList_nil,
      Summary.ofVal_int, Summary.singletonObj, Summary.singletonNum,
      PropList.insertOrMerge_nil, Summary.toBaseSchema_eq]
    decide
  have hS2 : (Summary.ofVal (.obj (.cons "m" (.obj (.cons "b" (.float "1.5") .nil)) .nil))).toBaseSchema =
      .record false
        (.some (.cons "m"
          (.record false (.some (.cons "b" (.typeOnly [.number]) .nil)) (some ["b"])
            (defaultRecordKwOrder true true)) .nil))
        (some ["m"]) (defaultRecordKwOrder true true) := by
    simp only [Summary.ofVal_obj, Summary.ofFieldList_cons, Summary.ofFieldList_nil,
      Summary.ofVal_float, Summary.singletonObj, Summary.singletonNum,
      PropList.insertOrMerge_nil, Summary.toBaseSchema_eq]
    decide
  have hS12 : (Summary.fold
      [.obj (.cons "m" (.obj (.cons "a" (.int 1) .nil)) .nil),
       .obj (.cons "m" (.obj (.cons "b" (.float "1.5") .nil)) .nil)]).toBaseSchema =
      .record false
        (.some (.cons "m"
          (.record false
            (.some (.cons "a" (.typeOnly [.integer]) (.cons "b" (.typeOnly [.number]) .nil)))
            none (defaultRecordKwOrder true false)) .nil))
        (some ["m"]) (defaultRecordKwOrder true true) := by
    simp only [Summary.fold, List.foldl_cons, List.foldl_nil, Summary.combine_empty_left,
      Summary.ofVal_obj, Summary.ofFieldList_cons, Summary.ofFieldList_nil,
      Summary.ofVal_int, Summary.ofVal_float, Summary.singletonObj, Summary.singletonNum,
      Summary.combine_mk, PropList.insertOrMerge_nil, PropList.insertOrMerge_cons,
      beq_iff_eq, String.reduceEq, ↓reduceIte, PropList.merge_cons, PropList.merge_nil,
      ObjOpt.combine_some, ArrOpt.combine_none_right, optNumJoin, Summary.toBaseSchema_eq]
    decide
  have hE1 : Ref.rewriteObjects { forceFieldTypes := [("m", .map)], noUnify := ["b"] } none true
      (Summary.ofVal (.obj (.cons "m" (.obj (.cons "a" (.int 1) .nil)) .nil))).toBaseSchema =
      .record false (.some (.cons "m" (.map false (.typeOnly [.integer]) defaultMapKwOrder) .nil))
        (some ["m"]) (defaultRecordKwOrder true true) := by
    rw [hS1]
    exact eval_rewrite_forced_map_scalar 13 _ "a" .integer rfl rfl rfl (by decide) (Or.inl rfl)
  have hE2 : Ref.rewriteObjects { forceFieldTypes := [("m", .map)], noUnify := ["b"] } none true
      (Summary.ofVal (.obj (.cons "m" (.obj (.cons "b" (.float "1.5") .nil)) .nil))).toBaseSchema =
      .record false (.some (.cons "m" (.map false (.typeOnly [.number]) defaultMapKwOrder) .nil))
        (some ["m"]) (defaultRecordKwOrder true true) := by
    rw [hS2]
    exact eval_rewrite_forced_map_scalar 13 _ "b" .number rfl rfl rfl (by decide) (Or.inr rfl)
  have hPostNoUnify : Ref.finalizeShipped { forceFieldTypes := [("m", .map)], noUnify := ["b"] }
      (Summary.fold
        [.obj (.cons "m" (.obj (.cons "a" (.int 1) .nil)) .nil),
         .obj (.cons "m" (.obj (.cons "b" (.float "1.5") .nil)) .nil)]).toBaseSchema =
      .record false (.some (.cons "m" (.map false (.typeOnly [.string]) defaultMapKwOrder) .nil))
        (some ["m"]) (defaultRecordKwOrder true true) := by
    rw [Ref.finalizeShipped, hS12, Ref.rewriteObjects,
      eval_rewrite_forced_map_pair 13 _ .string rfl rfl rfl (by decide) (by decide) (Or.inl rfl)]
    decide
  have hPostPlain : Ref.finalizeShipped { forceFieldTypes := [("m", .map)] }
      (Summary.fold
        [.obj (.cons "m" (.obj (.cons "a" (.int 1) .nil)) .nil),
         .obj (.cons "m" (.obj (.cons "b" (.float "1.5") .nil)) .nil)]).toBaseSchema =
      .record false (.some (.cons "m" (.map false (.typeOnly [.number]) defaultMapKwOrder) .nil))
        (some ["m"]) (defaultRecordKwOrder true true) := by
    rw [Ref.finalizeShipped, hS12, Ref.rewriteObjects,
      eval_rewrite_forced_map_pair 13 _ .number rfl rfl rfl (by decide) (by decide) (Or.inr rfl)]
    decide
  have hSeqPromo : Ref.unifyFieldSchemasSeqDefault { forceFieldTypes := [("m", .map)] } "m"
      [.typeOnly [.integer], .typeOnly [.number]] =
      some (.record false
        (.some (.cons "m__integer" (.typeOnly [.integer])
          (.cons "m__number" (.typeOnly [.number]) .nil)))
        none (defaultRecordKwOrder true false)) := by
    rw [Ref.unifyFieldSchemasSeqDefault, Ref.unifyFieldSchemasSeq.eq_def]
    simp only [List.foldlM_cons, List.foldlM_nil]
    have hne : (JSchema.typeOnly [.integer] == JSchema.typeOnly [.number]) = false := by decide
    simp only [hne, Bool.false_eq_true, ↓reduceIte]
    rw [Ref.unifyFieldPairSeq.eq_def]
    simp only [Ref.schemasCompatible, Ref.isArraySchema, Ref.isRecordSchema,
      Ref.isEmptyRecordSchema, Ref.isScalarSchema, Ref.tryMixedScalarPromotion,
      Ref.baseTypeAtom, Ref.schemaTypes, Config.promotedScalarKey, defaultRecordKwOrder,
      Bool.false_eq_true, Bool.and_false, Bool.or_false,
      Bool.not_true, ↓reduceIte]
    decide
  exact ⟨hE1, hE2, by decide, hPostNoUnify, hPostPlain, hSeqPromo⟩

/-! ## 9. Pre-fix `required` unsoundness (`5d32c9ab`) & `normaliseVal` null vs struct-of-nulls

Shipped Rust bugs:
- `5d32c9ab` `unify_record_schemas` (`Ref.unifyRecordSchemas5d32`) marks `"x"` required
  whenever it appears in every input's `properties` (`count == len`), ignoring each
  input's `required` list — rejecting `{}` even though `{}` satisfies `sOptX`.
- `master` `unify_record_schemas` (`Ref.unifyRecordSchemas`) omits `"x"` from `required`
  and makes it nullable, accepting `{}`.
- `normalise.rs:125-132` (`Ref.normaliseVal`): a missing nested field emits a struct of
  nulls against a non-nullable record schema, versus `null` against a nullable one. -/
theorem ce_legacy_required_unsound_5d32c9ab :
    let sReqX := JSchema.record false (.some (.cons "x" (.typeOnly [.integer]) .nil))
      (some ["x"]) (defaultRecordKwOrder true true)
    let sOptX := JSchema.record false (.some (.cons "x" (.typeOnly [.integer]) .nil))
      none (defaultRecordKwOrder true false)
    let legacy := Ref.unifyRecordSchemas5d32 16 {} [sReqX, sOptX] Ref.unifyFieldSchemasSeq
    let master := Ref.unifyRecordSchemas {} [sReqX, sOptX] Ref.unifyFieldSchemasSeqDefault
    legacy = some (.record false (.some (.cons "x" (.typeOnly [.integer]) .nil))
      (some ["x"]) (defaultRecordKwOrder true true)) ∧
    master = some (.record false (.some (.cons "x" (.typeOnly [.null, .integer]) .nil))
      none (defaultRecordKwOrder true false)) ∧
    Ref.acceptsBase sOptX (.obj .nil) = true ∧
    (match legacy with | some s => Ref.acceptsBase s (.obj .nil) | none => true) = false ∧
    (match master with | some s => Ref.acceptsBase s (.obj .nil) | none => false) = true := by
  dsimp only
  have hSameInt : ∀ f, Ref.unifyFieldSchemasSeq (f + 1) {} "x"
      [.typeOnly [.integer], .typeOnly [.integer]] = some (.typeOnly [.integer]) := by
    intro f; rw [Ref.unifyFieldSchemasSeq.eq_def]; simp [List.foldlM_cons, List.foldlM_nil]
  have hLegStep : ∀ uf u, uf 15 {} "x" [.typeOnly [.integer], .typeOnly [.integer]] = some u →
      Ref.unifyRecordSchemas5d32 16 {}
        [.record false (.some (.cons "x" (.typeOnly [.integer]) .nil))
            (some ["x"]) (defaultRecordKwOrder true true),
         .record false (.some (.cons "x" (.typeOnly [.integer]) .nil))
            none (defaultRecordKwOrder true false)] uf =
      some (.record false (.some (.cons "x" u .nil))
        (some ["x"]) (defaultRecordKwOrder true true)) := by
    intro uf u hu
    unfold Ref.unifyRecordSchemas5d32
    simp [Ref.isRecordSchema, Ref.isEmptyRecordSchema, Ref.recordPropsList,
      Ref.addFieldSchema, Ref.incCount, Ref.getCount, Ref.nonNullView, SchemaProps.toList,
      SchemaProps.ofList, defaultRecordKwOrder, hu]
  have hMasStep : ∀ uf u, uf {} "x" [.typeOnly [.integer], .typeOnly [.integer]] = some u →
      Ref.unifyRecordSchemas {}
        [.record false (.some (.cons "x" (.typeOnly [.integer]) .nil))
            (some ["x"]) (defaultRecordKwOrder true true),
         .record false (.some (.cons "x" (.typeOnly [.integer]) .nil))
            none (defaultRecordKwOrder true false)] uf =
      some (.record false (.some (.cons "x" (Ref.makeNullable u) .nil))
        none (defaultRecordKwOrder true false)) := by
    intro uf u hu
    unfold Ref.unifyRecordSchemas
    simp [Ref.isRecordSchema, Ref.isEmptyRecordSchema, Ref.recordPropsList, Ref.recordReqList,
      Ref.addFieldSchema, Ref.incCount, Ref.getCount, Ref.nonNullView, SchemaProps.toList,
      SchemaProps.ofList, defaultRecordKwOrder, hu]
  have hLegacy : Ref.unifyRecordSchemas5d32 16 {}
      [.record false (.some (.cons "x" (.typeOnly [.integer]) .nil))
          (some ["x"]) (defaultRecordKwOrder true true),
       .record false (.some (.cons "x" (.typeOnly [.integer]) .nil))
          none (defaultRecordKwOrder true false)]
      Ref.unifyFieldSchemasSeq =
      some (.record false (.some (.cons "x" (.typeOnly [.integer]) .nil))
        (some ["x"]) (defaultRecordKwOrder true true)) :=
    hLegStep Ref.unifyFieldSchemasSeq (.typeOnly [.integer]) (hSameInt 14)
  have hMaster : Ref.unifyRecordSchemas {}
      [.record false (.some (.cons "x" (.typeOnly [.integer]) .nil))
          (some ["x"]) (defaultRecordKwOrder true true),
       .record false (.some (.cons "x" (.typeOnly [.integer]) .nil))
          none (defaultRecordKwOrder true false)]
      Ref.unifyFieldSchemasSeqDefault =
      some (.record false (.some (.cons "x" (.typeOnly [.null, .integer]) .nil))
        none (defaultRecordKwOrder true false)) :=
    hMasStep Ref.unifyFieldSchemasSeqDefault (.typeOnly [.integer]) (hSameInt 15)
  refine ⟨hLegacy, hMaster, ?_, ?_, ?_⟩
  · rw [eval_acceptsBase_record]; dsimp only; rw [eval_acceptsObjFields_nil]; decide
  · rw [hLegacy]; dsimp only; rw [eval_acceptsBase_record]; decide
  · rw [hMaster]; dsimp only; rw [eval_acceptsBase_record]; dsimp only; rw [eval_acceptsObjFields_nil]; decide

theorem ce_normalise_missing_record_vs_null :
    let innerNonNull := JSchema.record false (.some (.cons "x" (.typeOnly [.string]) .nil))
      none (defaultRecordKwOrder true false)
    let innerNullable := JSchema.record true (.some (.cons "x" (.typeOnly [.string]) .nil))
      none (defaultRecordKwOrder true false)
    let outerNonNull := JSchema.record false (.some (.cons "sub" innerNonNull .nil))
      none (defaultRecordKwOrder true false)
    let outerNullable := JSchema.record false (.some (.cons "sub" innerNullable .nil))
      none (defaultRecordKwOrder true false)
    Ref.normaliseVal {} outerNonNull (.obj .nil) =
      .obj (.cons "sub" (.obj (.cons "x" .null .nil)) .nil) ∧
    Ref.normaliseVal {} outerNullable (.obj .nil) =
      .obj (.cons "sub" .null .nil) ∧
    Ref.normaliseVal {} outerNonNull (.obj .nil) ≠
      Ref.normaliseVal {} outerNullable (.obj .nil) := by
  dsimp only
  have h1 : Ref.normaliseVal {}
      (.record false (.some (.cons "sub"
        (.record false (.some (.cons "x" (.typeOnly [.string]) .nil))
          none (defaultRecordKwOrder true false)) .nil))
        none (defaultRecordKwOrder true false)) (.obj .nil) =
      .obj (.cons "sub" (.obj (.cons "x" .null .nil)) .nil) := by
    rw [Ref.normaliseVal, Ref.normaliseValAux.eq_def]
    simp only [Ref.normaliseValAux.normFields, JFieldList.lookupFirst, Option.getD_none]
    rw [Ref.normaliseValAux.eq_def]
    simp only [Bool.false_eq_true, ↓reduceIte, Ref.normaliseValAux.normFields,
      JFieldList.lookupFirst, Option.getD_none]
    rw [Ref.normaliseValAux.eq_def]
  have h2 : Ref.normaliseVal {}
      (.record false (.some (.cons "sub"
        (.record true (.some (.cons "x" (.typeOnly [.string]) .nil))
          none (defaultRecordKwOrder true false)) .nil))
        none (defaultRecordKwOrder true false)) (.obj .nil) =
      .obj (.cons "sub" .null .nil) := by
    rw [Ref.normaliseVal, Ref.normaliseValAux.eq_def]
    simp only [Ref.normaliseValAux.normFields, JFieldList.lookupFirst, Option.getD_none]
    rw [Ref.normaliseValAux.eq_def]
    rfl
  refine ⟨h1, h2, ?_⟩
  rw [h1, h2]; decide

/-! ## 10. `unified_values` strips nullability via `non_null_view`

Shipped Rust bug: `map_inference.rs:569-629`.
On `[("a", "string"), ("b", ["null", "string"])]`, `Ref.unifiedValues` compares
`nonNullView` and returns non-nullable `"string"`, dropping nullability. -/
theorem ce_unified_values_drops_null :
    let props : List (String × JSchema) :=
      [("a", .typeOnly [.string]), ("b", .typeOnly [.null, .string])]
    Ref.unifiedValues {} none props = some (.typeOnly [.string]) ∧
    Ref.acceptsBase (.typeOnly [.string]) .null = false ∧
    Ref.acceptsBase (.typeOnly [.null, .string]) .null = true := by
  dsimp only
  simp only [eval_acceptsBase_typeOnly]
  decide

/-! ## 11. Heuristic map conversion drops outer `null`

Shipped Rust bug: `map_inference.rs:476`.
When `rewriteObjects` classifies a nullable record `["null", "object"]` as a map via
`unifiedValues`, it overwrites `nullable` with `false` (emitting `"type": "object"`
instead of `["null", "object"]`), rejecting `null`. -/
private theorem eval_rewrite_nullable_map (f : Nat) :
    Ref.rewriteObjectsAux (f + 2) { mapThreshold := 2, noRootMap := false } none true
      (.record true
        (.some (.cons "a" (.typeOnly [.string]) (.cons "b" (.typeOnly [.string]) .nil)))
        none (defaultRecordKwOrder true false)) =
      .map false (.typeOnly [.string]) defaultMapKwOrder := by
  rw [Ref.rewriteObjectsAux.eq_def]
  simp only [Option.bind, Option.isSome_none, Option.map,
    Config.lookupForceParent, Config.isForcedScalar, SchemaProps.toList,
    Ref.identicalRecordValues, Ref.isRecordSchema, Ref.unifiedValues, Ref.nonNullView,
    defaultMapKwOrder, List.find?, List.contains, List.elem, List.any_cons, List.any_nil,
    List.all_cons, List.all_nil, List.length_cons, List.length_nil, beq_iff_eq,
    Bool.false_and, Bool.or_false, Bool.true_and, Bool.and_true, ↓reduceIte]
  rw [Ref.rewriteObjectsAux.eq_def]
  simp

theorem ce_heuristic_map_drops_outer_null :
    let cfg : Config := { mapThreshold := 2, noRootMap := false }
    let s := JSchema.record true
      (.some (.cons "a" (.typeOnly [.string]) (.cons "b" (.typeOnly [.string]) .nil)))
      none (defaultRecordKwOrder true false)
    Ref.rewriteObjects cfg none true s = .map false (.typeOnly [.string]) defaultMapKwOrder ∧
    Ref.acceptsBase s .null = true ∧
    Ref.acceptsBase (Ref.rewriteObjects cfg none true s) .null = false := by
  dsimp only
  have h : Ref.rewriteObjects { mapThreshold := 2, noRootMap := false } none true
      (.record true
        (.some (.cons "a" (.typeOnly [.string]) (.cons "b" (.typeOnly [.string]) .nil)))
        none (defaultRecordKwOrder true false)) =
      .map false (.typeOnly [.string]) defaultMapKwOrder :=
    eval_rewrite_nullable_map 14
  refine ⟨h, ?_, ?_⟩
  · rw [eval_acceptsBase_record]
  · rw [h, eval_acceptsBase_map]

/-! ## 12. Map classification non-monotonicity & absence vs `null`

1. `ce_map_classification_non_monotone`: adding a second document flips classification
   from `.record` to `.map` under both `mapThreshold` and `mapMaxRequiredKeys`.
2. `ce_absence_vs_null`: absent key `{"a": 1}` and explicit null `{"a": 1, "b": null}`
   yield distinct `Summary` values and distinct `toBaseSchema` outputs. -/
private theorem eval_rewrite_single_str_rec (f : Nat) :
    Ref.rewriteObjectsAux (f + 2) { mapThreshold := 2, noRootMap := false } none true
      (.record false (.some (.cons "a" (.typeOnly [.string]) .nil)) (some ["a"])
        (defaultRecordKwOrder true true)) =
      .record false (.some (.cons "a" (.typeOnly [.string]) .nil)) (some ["a"])
        (defaultRecordKwOrder true true) := by
  have hnsr : (none == some ForceKind.record) = false := rfl
  rw [Ref.rewriteObjectsAux.eq_def]
  simp [Option.bind, Config.lookupForceParent, Config.isForcedScalar, SchemaProps.toList, hnsr]
  rw [Ref.rewriteProps.eq_def]; dsimp only
  rw [Ref.rewriteObjectsAux.eq_def]
  simp [Config.lookupForce, Config.isForcedScalar, Option.bind, Ref.rewriteProps.eq_def]

private theorem eval_rewrite_two_str_to_map (f : Nat) (maxR : Option Nat) (req : Option (List String))
    (kw : List String)
    (hfew : (match maxR with
      | none => true
      | some m => decide ((match req with | none => 0 | some rs => rs.length) ≤ m)) = true) :
    Ref.rewriteObjectsAux (f + 2)
      { mapThreshold := 2, mapMaxRequiredKeys := maxR, noRootMap := false } none true
      (.record false
        (.some (.cons "a" (.typeOnly [.string]) (.cons "b" (.typeOnly [.string]) .nil)))
        req kw) =
      .map false (.typeOnly [.string]) defaultMapKwOrder := by
  have hnsr : (none == some ForceKind.record) = false := rfl
  rw [Ref.rewriteObjectsAux.eq_def]
  simp [Option.bind, Config.lookupForceParent, Config.isForcedScalar,
    SchemaProps.toList, Ref.identicalRecordValues, Ref.isRecordSchema, Ref.unifiedValues,
    Ref.nonNullView, defaultMapKwOrder, hnsr]
  cases maxR with
  | none =>
      simp only [↓reduceIte]
      rw [Ref.rewriteObjectsAux.eq_def]; simp
  | some m =>
      dsimp only at hfew
      cases req <;> simp_all
      all_goals (rw [Ref.rewriteObjectsAux.eq_def]; simp)

private theorem eval_rewrite_two_req_stays_rec (f : Nat) :
    Ref.rewriteObjectsAux (f + 2)
      { mapThreshold := 2, mapMaxRequiredKeys := some 1, noRootMap := false } none true
      (.record false
        (.some (.cons "a" (.typeOnly [.string]) (.cons "b" (.typeOnly [.string]) .nil)))
        (some ["a", "b"]) (defaultRecordKwOrder true true)) =
      .record false
        (.some (.cons "a" (.typeOnly [.string]) (.cons "b" (.typeOnly [.string]) .nil)))
        (some ["a", "b"]) (defaultRecordKwOrder true true) := by
  have hnsr : (none == some ForceKind.record) = false := rfl
  rw [Ref.rewriteObjectsAux.eq_def]
  simp [Option.bind, Config.lookupForceParent, Config.isForcedScalar,
    SchemaProps.toList, Ref.identicalRecordValues, Ref.isRecordSchema, hnsr]
  rw [Ref.rewriteProps.eq_def]; dsimp only
  rw [Ref.rewriteObjectsAux.eq_def]
  simp [Config.lookupForce, Config.isForcedScalar, Option.bind]
  rw [Ref.rewriteProps.eq_def]; dsimp only
  rw [Ref.rewriteObjectsAux.eq_def]
  simp [Config.lookupForce, Config.isForcedScalar, Option.bind, Ref.rewriteProps.eq_def]

theorem ce_map_classification_non_monotone :
    let cfgThresh : Config := { mapThreshold := 2, noRootMap := false }
    let cfgMaxReq : Config := { mapThreshold := 2, mapMaxRequiredKeys := some 1, noRootMap := false }
    let dA : JVal := .obj (.cons "a" (.str "x") .nil)
    let dB : JVal := .obj (.cons "b" (.str "y") .nil)
    let dAB : JVal := .obj (.cons "a" (.str "x") (.cons "b" (.str "y") .nil))
    Ref.finalizeShipped cfgThresh (Summary.fold [dA]).toBaseSchema =
      .record false (.some (.cons "a" (.typeOnly [.string]) .nil)) (some ["a"])
        (defaultRecordKwOrder true true) ∧
    Ref.finalizeShipped cfgThresh (Summary.fold [dA, dB]).toBaseSchema =
      .map false (.typeOnly [.string]) defaultMapKwOrder ∧
    Ref.finalizeShipped cfgMaxReq (Summary.fold [dAB]).toBaseSchema =
      .record false
        (.some (.cons "a" (.typeOnly [.string]) (.cons "b" (.typeOnly [.string]) .nil)))
        (some ["a", "b"]) (defaultRecordKwOrder true true) ∧
    Ref.finalizeShipped cfgMaxReq (Summary.fold [dAB, dA]).toBaseSchema =
      .map false (.typeOnly [.string]) defaultMapKwOrder := by
  dsimp only
  have h1 : (Summary.fold [.obj (.cons "a" (.str "x") .nil)]).toBaseSchema =
      .record false (.some (.cons "a" (.typeOnly [.string]) .nil)) (some ["a"])
        (defaultRecordKwOrder true true) := by
    simp only [Summary.fold, List.foldl_cons, List.foldl_nil, Summary.combine_empty_left,
      Summary.ofVal_obj, Summary.ofFieldList_cons, Summary.ofFieldList_nil,
      Summary.ofVal_str, Summary.singletonObj, Summary.singletonStr,
      PropList.insertOrMerge_nil, Summary.toBaseSchema_eq]
    decide
  have h2 : (Summary.fold
      [.obj (.cons "a" (.str "x") .nil), .obj (.cons "b" (.str "y") .nil)]).toBaseSchema =
      .record false
        (.some (.cons "a" (.typeOnly [.string]) (.cons "b" (.typeOnly [.string]) .nil)))
        none (defaultRecordKwOrder true false) := by
    simp only [Summary.fold, List.foldl_cons, List.foldl_nil, Summary.combine_empty_left,
      Summary.ofVal_obj, Summary.ofFieldList_cons, Summary.ofFieldList_nil,
      Summary.ofVal_str, Summary.singletonObj, Summary.singletonStr, Summary.combine_mk,
      PropList.insertOrMerge_nil, PropList.insertOrMerge_cons, beq_iff_eq, String.reduceEq,
      ↓reduceIte, PropList.merge_cons, PropList.merge_nil, ObjOpt.combine_some,
      ArrOpt.combine_none_right, optNumJoin_none_right, Summary.toBaseSchema_eq]
    decide
  have h3 : (Summary.fold
      [.obj (.cons "a" (.str "x") (.cons "b" (.str "y") .nil))]).toBaseSchema =
      .record false
        (.some (.cons "a" (.typeOnly [.string]) (.cons "b" (.typeOnly [.string]) .nil)))
        (some ["a", "b"]) (defaultRecordKwOrder true true) := by
    simp only [Summary.fold, List.foldl_cons, List.foldl_nil, Summary.combine_empty_left,
      Summary.ofVal_obj, Summary.ofFieldList_cons, Summary.ofFieldList_nil,
      Summary.ofVal_str, Summary.singletonObj, Summary.singletonStr,
      PropList.insertOrMerge_nil, PropList.insertOrMerge_cons, beq_iff_eq, String.reduceEq,
      ↓reduceIte, Summary.toBaseSchema_eq]
    decide
  have h4 : (Summary.fold
      [.obj (.cons "a" (.str "x") (.cons "b" (.str "y") .nil)),
       .obj (.cons "a" (.str "x") .nil)]).toBaseSchema =
      .record false
        (.some (.cons "a" (.typeOnly [.string]) (.cons "b" (.typeOnly [.string]) .nil)))
        (some ["a"]) (defaultRecordKwOrder true true) := by
    simp only [Summary.fold, List.foldl_cons, List.foldl_nil, Summary.combine_empty_left,
      Summary.ofVal_obj, Summary.ofFieldList_cons, Summary.ofFieldList_nil,
      Summary.ofVal_str, Summary.singletonObj, Summary.singletonStr, Summary.combine_mk,
      PropList.insertOrMerge_nil, PropList.insertOrMerge_cons, beq_iff_eq, String.reduceEq,
      ↓reduceIte, PropList.merge_cons, PropList.merge_nil, ObjOpt.combine_some,
      ObjOpt.combine_none_left, ArrOpt.combine_none_right, optNumJoin,
      Summary.toBaseSchema_eq]
    decide
  refine ⟨?_, ?_, ?_, ?_⟩
  · rw [Ref.finalizeShipped, h1, Ref.rewriteObjects, eval_rewrite_single_str_rec 14]; decide
  · rw [Ref.finalizeShipped, h2, Ref.rewriteObjects,
      eval_rewrite_two_str_to_map 14 none none _ rfl]; decide
  · rw [Ref.finalizeShipped, h3, Ref.rewriteObjects, eval_rewrite_two_req_stays_rec 14]; decide
  · rw [Ref.finalizeShipped, h4, Ref.rewriteObjects,
      eval_rewrite_two_str_to_map 14 (some 1) (some ["a"]) _ (by decide)]; decide

theorem ce_absence_vs_null :
    let docAbsent : JVal := .obj (.cons "a" (.int 1) .nil)
    let docNull : JVal := .obj (.cons "a" (.int 1) (.cons "b" .null .nil))
    Summary.ofVal docAbsent ≠ Summary.ofVal docNull ∧
    (Summary.ofVal docAbsent).toBaseSchema ≠ (Summary.ofVal docNull).toBaseSchema := by
  dsimp only
  simp only [Summary.ofVal_obj, Summary.ofFieldList_cons, Summary.ofFieldList_nil,
    Summary.ofVal_int, Summary.ofVal_null, Summary.singletonObj, Summary.singletonNum,
    Summary.singletonNull, PropList.insertOrMerge_nil, PropList.insertOrMerge_cons,
    beq_iff_eq, String.reduceEq, ↓reduceIte, Summary.toBaseSchema_eq]
  decide

end Genson.Counterexamples
