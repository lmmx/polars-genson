import Genson.Syntax
import Genson.OrderBand
import Genson.Reference
import Genson.Algebra
import Genson.Counterexamples

/-!
# `Genson.EarlyMap`: Proved-Domain Constructor-First Early Forced-Map Reduction

Extends `Genson.early_map_commit_homogeneous_exact` (which covered a single pre-merged
`JSchema`) to an **end-to-end streaming constructor-first summary** over `docs : List JVal`
(and arbitrary `BinTree JVal` partitions) for explicitly forced map fields:

1. `ScalarTag` (`bool | int | float | str`) and `EarlyMapPolicy`
   (`strictNonEmpty | allowEmptyObjects`).
2. `EarlyMapVal` (`unseen | emptyObj | homogeneous t | rejected`) with commutative
   idempotent monoid laws.
3. `scanFields` (key-free scalar scanner preserving duplicate-key soundness whenever
   all occurrences share the single non-null `ScalarTag t`).
4. `earlyMap_wrapped_exact`: exact end-to-end equivalence with
   `Summary.finalize cfg (Summary.fold (docs.map (wrapDoc fieldName)))`
   (plus direct non-fallback theorems `earlyMap_wrapped_admitted_homogeneous` and
   `earlyMap_wrapped_admitted_empty`).
5. `earlyMap_outerRecord_replace_exact`: exact equivalence for a forced-map field inside
   an outer record (preserving outer sibling key order and outer `required` set).
6. `earlyMap_tree_partition_exact`: arbitrary `BinTree JVal` reduction equivalence.
7. Four new exact counterexamples proving why the admission guards are necessary:
   - `ce_forced_map_dup_key_mixed_vs_distinct`
   - `ce_forced_map_null_same_key_vs_distinct`
   - `ce_forced_map_record_fold_loses_nullability`
   - `ce_forced_map_self_nested_key`

All theorems are proved in pure core Lean 4 (zero `sorry`, zero `admit`, zero
`native_decide`, standard axioms only).
-/

namespace Genson.EarlyMap

open Genson

/-- Non-null scalar tags admissible in the early forced-map fast path. -/
inductive ScalarTag where
  | bool
  | int
  | float
  | str
  deriving DecidableEq, Repr, BEq

def ScalarTag.toTypeAtom : ScalarTag → TypeAtom
  | .bool => .boolean
  | .int => .integer
  | .float => .number
  | .str => .string

theorem ScalarTag.toTypeAtom_not_null (t : ScalarTag) :
    Ref.isNullSchema (.typeOnly [t.toTypeAtom]) = false := by
  cases t <;> rfl

theorem ScalarTag.toTypeAtom_nonNullView (t : ScalarTag) :
    Ref.nonNullView (.typeOnly [t.toTypeAtom]) = .typeOnly [t.toTypeAtom] := by
  cases t <;> rfl

theorem ScalarTag.beq_self (t : ScalarTag) : (t == t) = true := by
  cases t <;> rfl

def ScalarTag.ofVal? : JVal → Option ScalarTag
  | .bool _ => some .bool
  | .int _ => some .int
  | .float _ => some .float
  | .str _ => some .str
  | _ => none

/-- Admission policy for empty objects `{}` inside an explicitly forced map. -/
inductive EarlyMapPolicy where
  | strictNonEmpty
  | allowEmptyObjects
  deriving DecidableEq, Repr, BEq

/-- Compact key-free summary lattice for an explicitly forced map field. -/
inductive EarlyMapVal where
  | unseen
  | emptyObj
  | homogeneous (t : ScalarTag)
  | rejected
  deriving DecidableEq, Repr, BEq

namespace EarlyMapVal

def combine : EarlyMapVal → EarlyMapVal → EarlyMapVal
  | .unseen, b => b
  | a, .unseen => a
  | .rejected, _ => .rejected
  | _, .rejected => .rejected
  | .emptyObj, .emptyObj => .emptyObj
  | .emptyObj, .homogeneous t => .homogeneous t
  | .homogeneous t, .emptyObj => .homogeneous t
  | .homogeneous t1, .homogeneous t2 =>
      if t1 == t2 then .homogeneous t1 else .rejected

@[simp] theorem combine_unseen_left (a : EarlyMapVal) : combine .unseen a = a := rfl

@[simp] theorem combine_unseen_right (a : EarlyMapVal) : combine a .unseen = a := by
  cases a <;> rfl

@[simp] theorem combine_rejected_left (a : EarlyMapVal) : combine .rejected a = .rejected := by
  cases a <;> rfl

@[simp] theorem combine_rejected_right (a : EarlyMapVal) : combine a .rejected = .rejected := by
  cases a <;> rfl

theorem combine_assoc (a b c : EarlyMapVal) :
    combine (combine a b) c = combine a (combine b c) := by
  cases a <;> cases b <;> cases c <;>
    first
    | rfl
    | (rename_i t1 t2 t3; cases t1 <;> cases t2 <;> cases t3 <;> rfl)
    | (rename_i t1 t2; cases t1 <;> cases t2 <;> rfl)
    | (rename_i t1; cases t1 <;> rfl)

theorem combine_comm (a b : EarlyMapVal) : combine a b = combine b a := by
  cases a <;> cases b <;>
    first
    | rfl
    | (rename_i t1 t2; cases t1 <;> cases t2 <;> rfl)
    | (rename_i t1; cases t1 <;> rfl)

theorem combine_idem (a : EarlyMapVal) : combine a a = a := by
  cases a <;> simp [combine, ScalarTag.beq_self]

end EarlyMapVal

/-- Scan an object's field list WITHOUT allocating a `PropList` or tracking key order. -/
def scanFields : JFieldList → EarlyMapVal
  | .nil => .emptyObj
  | .cons _ v rest =>
      match ScalarTag.ofVal? v with
      | none => .rejected
      | some t => EarlyMapVal.combine (.homogeneous t) (scanFields rest)

/-- Scan a single candidate forced-map JSON value under `policy`. -/
def earlyMapScanVal (policy : EarlyMapPolicy) : JVal → EarlyMapVal
  | .obj .nil =>
      match policy with
      | .strictNonEmpty => .rejected
      | .allowEmptyObjects => .emptyObj
  | .obj fs => scanFields fs
  | _ => .rejected

def earlyMapFold (policy : EarlyMapPolicy) (docs : List JVal) : EarlyMapVal :=
  (docs.map (earlyMapScanVal policy)).foldl EarlyMapVal.combine .unseen

/-- Arbitrary binary tree reduction over `EarlyMapVal` equals sequential left-fold. -/
theorem earlyMap_tree_partition_exact (policy : EarlyMapPolicy) (t : BinTree JVal) :
    t.reduce .unseen EarlyMapVal.combine (earlyMapScanVal policy) =
      earlyMapFold policy t.flatten := by
  exact BinTree.reduce_eq_foldl .unseen EarlyMapVal.combine
    EarlyMapVal.combine_unseen_left EarlyMapVal.combine_unseen_right
    EarlyMapVal.combine_assoc (earlyMapScanVal policy) t

/-- Wrap a JSON value under a single root field `fieldName`. -/
def wrapDoc (fieldName : String) (v : JVal) : JVal :=
  .obj (.cons fieldName v .nil)

/-- Direct emitted schema when `earlyMapFold` succeeds (no fallback). -/
def earlyMapDirectSchema (fieldName : String) (valSchema : JSchema) : JSchema :=
  .record false
    (.some (.cons fieldName (.map false valSchema defaultMapKwOrder) .nil))
    (some [fieldName])
    (defaultRecordKwOrder true true)

/-- Constructor-first early forced-map finalize with exact fallback on rejection. -/
def earlyMapWrappedFinalize (policy : EarlyMapPolicy) (cfg : Config)
    (fieldName : String) (docs : List JVal) : JSchema :=
  match earlyMapFold policy docs with
  | .homogeneous t => earlyMapDirectSchema fieldName (.typeOnly [t.toTypeAtom])
  | .emptyObj => earlyMapDirectSchema fieldName (.typeOnly [.null])
  | .unseen | .rejected =>
      Summary.finalize cfg (Summary.fold (docs.map (wrapDoc fieldName)))

/-! ## Key Lemmas Connecting `scanFields` to `Summary.ofVal` and `PropList` -/

theorem combine_ne_unseen_right {a b : EarlyMapVal} (hb : b ≠ .unseen) :
    EarlyMapVal.combine a b ≠ .unseen := by
  cases a <;> cases b <;>
    first
    | exact absurd rfl hb
    | (rename_i t1 t2; cases t1 <;> cases t2 <;> decide)
    | (simp [EarlyMapVal.combine])

theorem combine_eq_emptyObj_iff (a b : EarlyMapVal) :
    EarlyMapVal.combine a b = .emptyObj ↔
      (a = .unseen ∧ b = .emptyObj) ∨ (a = .emptyObj ∧ b = .unseen) ∨
      (a = .emptyObj ∧ b = .emptyObj) := by
  cases a <;> cases b <;>
    first
    | (rename_i t1 t2; cases t1 <;> cases t2 <;> decide)
    | (simp [EarlyMapVal.combine])

theorem combine_eq_homogeneous_iff (a b : EarlyMapVal) (t : ScalarTag) :
    EarlyMapVal.combine a b = .homogeneous t ↔
      (a = .unseen ∧ b = .homogeneous t) ∨
      (a = .homogeneous t ∧ b = .unseen) ∨
      (a = .emptyObj ∧ b = .homogeneous t) ∨
      (a = .homogeneous t ∧ b = .emptyObj) ∨
      (a = .homogeneous t ∧ b = .homogeneous t) := by
  cases a <;> cases b <;>
    first
    | (rename_i t1 t2; cases t <;> cases t1 <;> cases t2 <;> decide)
    | (rename_i t1; cases t <;> cases t1 <;> decide)
    | (simp [EarlyMapVal.combine])

theorem scanFields_not_unseen (fs : JFieldList) : scanFields fs ≠ .unseen := by
  cases fs with
  | nil => simp [scanFields]
  | cons k v rest =>
      simp only [scanFields]
      cases ScalarTag.ofVal? v with
      | none => simp
      | some t => exact combine_ne_unseen_right (scanFields_not_unseen rest)

theorem scanFields_empty_iff (fs : JFieldList) :
    scanFields fs = .emptyObj ↔ fs = .nil := by
  cases fs with
  | nil => simp [scanFields]
  | cons k v rest =>
      constructor
      · intro h
        simp only [scanFields] at h
        cases htag : ScalarTag.ofVal? v with
        | none => rw [htag] at h; cases h
        | some t =>
            rw [htag] at h
            rcases (combine_eq_emptyObj_iff _ _).mp h with ⟨ha, _⟩ | ⟨ha, _⟩ | ⟨ha, _⟩ <;> cases ha
      · intro h; cases h

theorem earlyMapScanVal_not_unseen (policy : EarlyMapPolicy) (v : JVal) :
    earlyMapScanVal policy v ≠ .unseen := by
  cases v with
  | obj fs =>
      cases fs with
      | nil => cases policy <;> simp [earlyMapScanVal]
      | cons k val r => simp only [earlyMapScanVal]; exact scanFields_not_unseen _
  | _ => simp [earlyMapScanVal]

theorem scanFields_homogeneous_head {k : String} {v : JVal} {rest : JFieldList} {t : ScalarTag}
    (h : scanFields (.cons k v rest) = .homogeneous t) :
    ScalarTag.ofVal? v = some t ∧
    (scanFields rest = .emptyObj ∨ scanFields rest = .homogeneous t) := by
  simp only [scanFields] at h
  cases htag : ScalarTag.ofVal? v with
  | none => rw [htag] at h; cases h
  | some t1 =>
      rw [htag] at h
      rcases (combine_eq_homogeneous_iff _ _ t).mp h with
        ⟨ha, _⟩ | ⟨_, hb⟩ | ⟨ha, _⟩ | ⟨ha, hb⟩ | ⟨ha, hb⟩
      · cases ha
      · exact absurd hb (scanFields_not_unseen rest)
      · cases ha
      · cases ha; exact ⟨rfl, Or.inl hb⟩
      · cases ha; exact ⟨rfl, Or.inr hb⟩

/-- Every entry in a `PropList` equals `s`. -/
def AllPropsEq (s : Summary) : PropList → Prop
  | .nil => True
  | .cons _ v tl => v = s ∧ AllPropsEq s tl

theorem allPropsEq_insertOrMerge {s : Summary} (hidem : Summary.combine s s = s)
    (k : String) : ∀ (ps : PropList), AllPropsEq s ps → AllPropsEq s (PropList.insertOrMerge k s ps)
  | .nil, _ => by simp [PropList.insertOrMerge_nil, AllPropsEq]
  | .cons hk hv tl, hps => by
      simp only [PropList.insertOrMerge_cons]
      by_cases heq : k == hk
      · simp only [heq, ↓reduceIte, AllPropsEq]
        exact ⟨by rw [hps.1, hidem], hps.2⟩
      · simp only [heq]
        exact ⟨hps.1, allPropsEq_insertOrMerge hidem k tl hps.2⟩

theorem allPropsEq_merge {s : Summary} (hidem : Summary.combine s s = s) :
    ∀ (p1 p2 : PropList), AllPropsEq s p1 → AllPropsEq s p2 → AllPropsEq s (PropList.merge p1 p2)
  | _, .nil, h1, _ => by simpa [PropList.merge_nil] using h1
  | p1, .cons k v tl, h1, h2 => by
      simp only [PropList.merge_cons]
      rcases h2 with ⟨hv, htl⟩
      subst hv
      exact allPropsEq_merge hidem (PropList.insertOrMerge k v p1) tl
        (allPropsEq_insertOrMerge hidem k p1 h1) htl

theorem insertOrMerge_ne_nil (k : String) (v : Summary) (p : PropList) :
    PropList.insertOrMerge k v p ≠ .nil := by
  cases p with
  | nil => simp [PropList.insertOrMerge_nil]
  | cons pk pv tl =>
      simp only [PropList.insertOrMerge_cons]
      by_cases heq : k == pk <;> simp [heq]

theorem merge_ne_nil_left : ∀ (p1 p2 : PropList), p1 ≠ .nil → PropList.merge p1 p2 ≠ .nil
  | p1, .nil, hne => by simpa [PropList.merge_nil] using hne
  | p1, .cons k v tl, _ => by
      simp only [PropList.merge_cons]
      exact merge_ne_nil_left (PropList.insertOrMerge k v p1) tl (insertOrMerge_ne_nil k v p1)

theorem merge_ne_nil_right : ∀ (p1 p2 : PropList), p2 ≠ .nil → PropList.merge p1 p2 ≠ .nil
  | _, .nil, hne => absurd rfl hne
  | p1, .cons k v tl, _ => by
      simp only [PropList.merge_cons]
      exact merge_ne_nil_left (PropList.insertOrMerge k v p1) tl (insertOrMerge_ne_nil k v p1)

/-- Singleton scalar `Summary` for a `ScalarTag`. -/
def scalarSummary : ScalarTag → Summary
  | .bool => .mk false true none false .none .none []
  | .int => .mk false false (some .int) false .none .none []
  | .float => .mk false false (some .float) false .none .none []
  | .str => .mk false false none true .none .none []

theorem scalarSummary_idem (t : ScalarTag) :
    Summary.combine (scalarSummary t) (scalarSummary t) = scalarSummary t := by
  cases t <;>
    simp [scalarSummary, Summary.combine_mk, ArrOpt.combine_none_right,
          ObjOpt.combine_none_right, optNumJoin, NumKind.join]

theorem scalarSummary_toBaseSchema (t : ScalarTag) :
    (scalarSummary t).toBaseSchema = .typeOnly [t.toTypeAtom] := by
  cases t <;>
    simp [scalarSummary, ScalarTag.toTypeAtom, Summary.toBaseSchema_eq,
          bareTypeList, assembleBaseSchema]

theorem ofVal_eq_scalarSummary {v : JVal} {t : ScalarTag} (h : ScalarTag.ofVal? v = some t) :
    Summary.ofVal v = scalarSummary t := by
  cases v <;> simp only [ScalarTag.ofVal?] at h <;> cases h <;>
    simp [scalarSummary, Summary.ofVal_bool, Summary.ofVal_int, Summary.ofVal_float,
          Summary.ofVal_str, Summary.singletonBool, Summary.singletonNum, Summary.singletonStr]

/-- **Duplicate-key soundness**: scanning a field list yielding `.homogeneous t` guarantees
    every property in `Summary.ofFieldList fs acc` equals `scalarSummary t` (including when
    duplicate keys occur in `fs`). -/
theorem ofFieldList_allPropsEq_scalar {t : ScalarTag} :
    ∀ (fs : JFieldList) (acc : PropList),
      scanFields fs = .homogeneous t →
      AllPropsEq (scalarSummary t) acc →
      AllPropsEq (scalarSummary t) (Summary.ofFieldList fs acc) ∧
      Summary.ofFieldList fs acc ≠ .nil
  | .nil, _, h, _ => by simp [scanFields] at h
  | .cons k v rest, acc, h, hacc => by
      obtain ⟨htag, hrest⟩ := scanFields_homogeneous_head h
      have hvs : Summary.ofVal v = scalarSummary t := ofVal_eq_scalarSummary htag
      rw [Summary.ofFieldList_cons, hvs]
      have hacc' := allPropsEq_insertOrMerge (scalarSummary_idem t) k acc hacc
      have hne' := insertOrMerge_ne_nil k (scalarSummary t) acc
      rcases hrest with hempty | hhom
      · have hnil : rest = .nil := (scanFields_empty_iff rest).mp hempty
        subst hnil
        rw [Summary.ofFieldList_nil]
        exact ⟨hacc', hne'⟩
      · exact ofFieldList_allPropsEq_scalar rest _ hhom hacc'

theorem ofVal_obj_of_scan_homogeneous {t : ScalarTag} {fs : JFieldList}
    (h : scanFields fs = .homogeneous t) :
    ∃ ps req, Summary.ofVal (.obj fs) = .mk false false none false .none (.some ps req) [.obj] ∧
      AllPropsEq (scalarSummary t) ps ∧ ps ≠ .nil := by
  obtain ⟨hps, hne⟩ := ofFieldList_allPropsEq_scalar fs .nil h trivial
  exact ⟨Summary.ofFieldList fs .nil, sortStrings fs.keys, by rw [Summary.ofVal_obj]; rfl, hps, hne⟩

theorem earlyMapFoldFrom_emptyObj_inv (policy : EarlyMapPolicy) (acc : EarlyMapVal)
    (docs : List JVal)
    (h : (docs.map (earlyMapScanVal policy)).foldl EarlyMapVal.combine acc = .emptyObj) :
    (acc = .unseen ∨ acc = .emptyObj) ∧
    (∀ d ∈ docs, earlyMapScanVal policy d = .emptyObj) := by
  induction docs generalizing acc with
  | nil => exact ⟨Or.inr h, by simp⟩
  | cons x xs ih =>
      simp only [List.map_cons, List.foldl_cons] at h
      obtain ⟨hacc', hxs⟩ := ih _ h
      have hne_u := combine_ne_unseen_right (a := acc) (earlyMapScanVal_not_unseen policy x)
      have he := hacc'.resolve_left hne_u
      rcases (combine_eq_emptyObj_iff _ _).mp he with ⟨ha, hx⟩ | ⟨_, hx⟩ | ⟨ha, hx⟩
      · exact ⟨Or.inl ha, fun d hd => by
          rcases List.mem_cons.mp hd with rfl | hrest
          · exact hx
          · exact hxs d hrest⟩
      · exact absurd hx (earlyMapScanVal_not_unseen policy x)
      · exact ⟨Or.inr ha, fun d hd => by
          rcases List.mem_cons.mp hd with rfl | hrest
          · exact hx
          · exact hxs d hrest⟩

theorem earlyMapFoldFrom_homogeneous_inv (policy : EarlyMapPolicy) (acc : EarlyMapVal)
    (docs : List JVal) (t : ScalarTag)
    (h : (docs.map (earlyMapScanVal policy)).foldl EarlyMapVal.combine acc = .homogeneous t) :
    (acc = .unseen ∨ acc = .emptyObj ∨ acc = .homogeneous t) ∧
    (∀ d ∈ docs, earlyMapScanVal policy d = .emptyObj ∨ earlyMapScanVal policy d = .homogeneous t) ∧
    (acc = .homogeneous t ∨ ∃ d ∈ docs, earlyMapScanVal policy d = .homogeneous t) := by
  induction docs generalizing acc with
  | nil => exact ⟨Or.inr (Or.inr h), by simp, Or.inl h⟩
  | cons x xs ih =>
      simp only [List.map_cons, List.foldl_cons] at h
      obtain ⟨hacc', hxs, hex⟩ := ih _ h
      have hne_u := combine_ne_unseen_right (a := acc) (earlyMapScanVal_not_unseen policy x)
      rcases hacc'.resolve_left hne_u with he | hh
      · rcases (combine_eq_emptyObj_iff _ _).mp he with ⟨ha, hx⟩ | ⟨_, hx⟩ | ⟨ha, hx⟩
        · rcases hex with hct | ⟨d, hd, hdt⟩
          · rw [he] at hct; cases hct
          · exact ⟨Or.inl ha, fun d' hd' => by
              rcases List.mem_cons.mp hd' with rfl | hr; exact Or.inl hx; exact hxs d' hr,
              Or.inr ⟨d, List.mem_cons_of_mem x hd, hdt⟩⟩
        · exact absurd hx (earlyMapScanVal_not_unseen policy x)
        · rcases hex with hct | ⟨d, hd, hdt⟩
          · rw [he] at hct; cases hct
          · exact ⟨Or.inr (Or.inl ha), fun d' hd' => by
              rcases List.mem_cons.mp hd' with rfl | hr; exact Or.inl hx; exact hxs d' hr,
              Or.inr ⟨d, List.mem_cons_of_mem x hd, hdt⟩⟩
      · rcases (combine_eq_homogeneous_iff _ _ t).mp hh with
          ⟨ha, hx⟩ | ⟨_, hx⟩ | ⟨ha, hx⟩ | ⟨ha, hx⟩ | ⟨ha, hx⟩
        · exact ⟨Or.inl ha, fun d' hd' => by
            rcases List.mem_cons.mp hd' with rfl | hr; exact Or.inr hx; exact hxs d' hr,
            Or.inr ⟨x, by simp, hx⟩⟩
        · exact absurd hx (earlyMapScanVal_not_unseen policy x)
        · exact ⟨Or.inr (Or.inl ha), fun d' hd' => by
            rcases List.mem_cons.mp hd' with rfl | hr; exact Or.inr hx; exact hxs d' hr,
            Or.inr ⟨x, by simp, hx⟩⟩
        · exact ⟨Or.inr (Or.inr ha), fun d' hd' => by
            rcases List.mem_cons.mp hd' with rfl | hr; exact Or.inl hx; exact hxs d' hr,
            Or.inl ha⟩
        · exact ⟨Or.inr (Or.inr ha), fun d' hd' => by
            rcases List.mem_cons.mp hd' with rfl | hr; exact Or.inr hx; exact hxs d' hr,
            Or.inl ha⟩

theorem toSchemaProps_map_snd (t : ScalarTag) : ∀ (ps : PropList),
    AllPropsEq (scalarSummary t) ps →
    (ps.toSchemaProps).toList.map Prod.snd =
      (ps.toSchemaProps).toList.map (fun _ => JSchema.typeOnly [t.toTypeAtom])
  | .nil, _ => rfl
  | .cons k v tl, h => by
      obtain ⟨hv, htl⟩ := h
      subst hv
      simp only [PropList.toSchemaProps, SchemaProps.toList, List.map_cons,
                 scalarSummary_toBaseSchema]
      rw [toSchemaProps_map_snd t tl htl]

theorem forcedMapValueSchema_all_scalar (cfg : Config) (fieldName : String)
    (t : ScalarTag) (ps : SchemaProps) (hne : ps ≠ .nil)
    (hvals : ps.toList.map Prod.snd = ps.toList.map (fun _ => JSchema.typeOnly [t.toTypeAtom]))
    (req : Option (List String)) (kw : List String) :
    Ref.forcedMapValueSchema cfg (some fieldName) (.record false (.some ps) req kw) =
      .typeOnly [t.toTypeAtom] := by
  have hnotNull : Ref.isNullSchema (.typeOnly [t.toTypeAtom]) = false := t.toTypeAtom_not_null
  have hnn : Ref.nonNullView (.typeOnly [t.toTypeAtom]) = .typeOnly [t.toTypeAtom] :=
    t.toTypeAtom_nonNullView
  simp only [Ref.forcedMapValueSchema, Ref.mapValueSchema, hvals]
  cases ps with
  | nil => exact absurd rfl hne
  | cons k v tl =>
      simp only [SchemaProps.toList, List.map_cons, List.filter_cons, hnotNull,
                 Bool.not_false, ↓reduceIte]
      have hfilt : (tl.toList.map (fun _ => JSchema.typeOnly [t.toTypeAtom])).filter
          (fun s => !Ref.isNullSchema s) =
          tl.toList.map (fun _ => JSchema.typeOnly [t.toTypeAtom]) := by
        rw [List.filter_eq_self]
        intro x hx
        obtain ⟨_, _, rfl⟩ := List.mem_map.mp hx
        simp [hnotNull]
      rw [hfilt]
      simp [hnotNull, hnn]

theorem combine_empty_obj_right (ps : PropList) (req : List String) :
    Summary.combine (.mk false false none false .none (.some ps req) [.obj])
      (.mk false false none false .none (.some .nil []) [.obj]) =
    .mk false false none false .none (.some ps []) [.obj] := by
  have hmk : mergeKeys [CompoundTag.obj] [CompoundTag.obj] = [CompoundTag.obj] := by decide
  simp [Summary.combine_mk, ObjOpt.combine_some, ArrOpt.combine_none_right,
        optNumJoin, PropList.merge_nil, reqInter, hmk]

theorem fold_docs_homogeneous {policy : EarlyMapPolicy} {t : ScalarTag}
    (docs : List JVal)
    (hall : ∀ d ∈ docs, earlyMapScanVal policy d = .emptyObj ∨ earlyMapScanVal policy d = .homogeneous t)
    (hex : ∃ d ∈ docs, earlyMapScanVal policy d = .homogeneous t) :
    ∃ ps req, Summary.fold docs = .mk false false none false .none (.some ps req) [.obj] ∧
      AllPropsEq (scalarSummary t) ps ∧ ps ≠ .nil := by
  have hmk : mergeKeys [CompoundTag.obj] [CompoundTag.obj] = [CompoundTag.obj] := by decide
  have hstep : ∀ (xs : List JVal) (acc : Summary),
      (∀ d ∈ xs, earlyMapScanVal policy d = .emptyObj ∨ earlyMapScanVal policy d = .homogeneous t) →
      (∃ ps req, acc = .mk false false none false .none (.some ps req) [.obj] ∧
                 AllPropsEq (scalarSummary t) ps ∧
                 (ps ≠ .nil ∨ ∃ d ∈ xs, earlyMapScanVal policy d = .homogeneous t)) →
      ∃ ps req, xs.foldl (fun a v => Summary.combine a (Summary.ofVal v)) acc =
                  .mk false false none false .none (.some ps req) [.obj] ∧
                AllPropsEq (scalarSummary t) ps ∧ ps ≠ .nil := by
    intro xs; induction xs with
    | nil =>
        intro acc _ ⟨ps, req, hacc, hps, hne⟩
        rcases hne with hne' | ⟨_, hmem, _⟩
        · exact ⟨ps, req, hacc, hps, hne'⟩
        · cases hmem
    | cons x xs ih =>
        intro acc hall' ⟨ps, req, hacc, hps, hne⟩
        have hxs_all : ∀ d ∈ xs, earlyMapScanVal policy d = .emptyObj ∨ earlyMapScanVal policy d = .homogeneous t :=
          fun d hd => hall' d (List.mem_cons_of_mem x hd)
        have hx := hall' x (by simp)
        cases x with
        | obj fs =>
            rcases hx with he | hh
            · have hnil : fs = .nil := by
                cases fs with
                | nil => rfl
                | cons k v r =>
                    simp only [earlyMapScanVal] at he
                    cases (scanFields_empty_iff (.cons k v r)).mp he
              subst hnil
              have hne_xs : ps ≠ .nil ∨ ∃ d ∈ xs, earlyMapScanVal policy d = .homogeneous t := by
                rcases hne with h1 | ⟨d, hd, hdt⟩
                · exact Or.inl h1
                · rcases List.mem_cons.mp hd with rfl | hrest
                  · simp [earlyMapScanVal] at hdt; cases policy <;> simp at hdt
                  · exact Or.inr ⟨d, hrest, hdt⟩
              refine ih _ hxs_all ⟨ps, [], ?_, hps, hne_xs⟩
              dsimp only
              rw [hacc, Summary.ofVal_obj, Summary.ofFieldList_nil, Summary.singletonObj]
              exact combine_empty_obj_right ps req
            · have hscan_h : scanFields fs = .homogeneous t := by
                cases fs with
                | nil => simp [earlyMapScanVal] at hh; cases policy <;> simp at hh
                | cons k v r => simpa [earlyMapScanVal] using hh
              obtain ⟨ps2, req2, hf2, hps2, hne2⟩ := ofVal_obj_of_scan_homogeneous hscan_h
              refine ih _ hxs_all ⟨PropList.merge ps ps2, reqInter req req2, ?_, ?_,
                Or.inl (merge_ne_nil_right ps ps2 hne2)⟩
              · dsimp only
                rw [hacc, hf2]
                simp [Summary.combine_mk, ObjOpt.combine_some, ArrOpt.combine_none_right,
                      optNumJoin, hmk]
              · exact allPropsEq_merge (scalarSummary_idem t) ps ps2 hps hps2
        | _ => rcases hx with h | h <;> simp [earlyMapScanVal] at h
  cases docs with
  | nil => obtain ⟨_, hmem, _⟩ := hex; cases hmem
  | cons x xs =>
      have hx := hall x (by simp)
      have hxs_all : ∀ d ∈ xs, earlyMapScanVal policy d = .emptyObj ∨ earlyMapScanVal policy d = .homogeneous t :=
        fun d hd => hall d (List.mem_cons_of_mem x hd)
      cases x with
      | obj fs =>
          rcases hx with he | hh
          · have hnil : fs = .nil := by
              cases fs with
              | nil => rfl
              | cons k v r =>
                  simp only [earlyMapScanVal] at he
                  cases (scanFields_empty_iff (.cons k v r)).mp he
            subst hnil
            have hex_xs : ∃ d ∈ xs, earlyMapScanVal policy d = .homogeneous t := by
              obtain ⟨d, hd, hdt⟩ := hex
              rcases List.mem_cons.mp hd with rfl | hrest
              · simp [earlyMapScanVal] at hdt; cases policy <;> simp at hdt
              · exact ⟨d, hrest, hdt⟩
            simp only [Summary.fold, List.foldl_cons, Summary.combine_empty_left]
            exact hstep xs (Summary.ofVal (.obj .nil)) hxs_all
              ⟨.nil, [], by simp [Summary.ofVal_obj, Summary.ofFieldList_nil, Summary.singletonObj,
                                   JFieldList.keys, sortStrings],
               trivial, Or.inr hex_xs⟩
          · have hscan_h : scanFields fs = .homogeneous t := by
              cases fs with
              | nil => simp [earlyMapScanVal] at hh; cases policy <;> simp at hh
              | cons k v r => simpa [earlyMapScanVal] using hh
            obtain ⟨ps1, req1, hf1, hps1, hne1⟩ := ofVal_obj_of_scan_homogeneous hscan_h
            simp only [Summary.fold, List.foldl_cons, Summary.combine_empty_left]
            exact hstep xs (Summary.ofVal (.obj fs)) hxs_all ⟨ps1, req1, hf1, hps1, Or.inl hne1⟩
      | _ => rcases hx with h | h <;> simp [earlyMapScanVal] at h

theorem fold_docs_emptyObj {policy : EarlyMapPolicy} (docs : List JVal) (hne : docs ≠ [])
    (hall : ∀ d ∈ docs, earlyMapScanVal policy d = .emptyObj) :
    Summary.fold docs = .mk false false none false .none (.some .nil []) [.obj] := by
  have hstep : ∀ (xs : List JVal),
      (∀ d ∈ xs, earlyMapScanVal policy d = .emptyObj) →
      xs.foldl (fun a v => Summary.combine a (Summary.ofVal v))
        (.mk false false none false .none (.some .nil []) [.obj]) =
      .mk false false none false .none (.some .nil []) [.obj] := by
    intro xs; induction xs with
    | nil => intro _; rfl
    | cons x xs ih =>
        intro hall'
        have hx := hall' x (by simp)
        have hxs := fun d hd => hall' d (List.mem_cons_of_mem x hd)
        cases x with
        | obj fs =>
            have hnil : fs = .nil := by
              cases fs with
              | nil => rfl
              | cons k v r =>
                  simp only [earlyMapScanVal] at hx
                  cases (scanFields_empty_iff (.cons k v r)).mp hx
            subst hnil
            simp only [List.foldl_cons, Summary.ofVal_obj, Summary.ofFieldList_nil,
                       Summary.singletonObj]
            rw [show sortStrings JFieldList.nil.keys = [] from rfl,
                combine_empty_obj_right .nil []]
            exact ih hxs
        | _ => simp [earlyMapScanVal] at hx
  cases docs with
  | nil => exact absurd rfl hne
  | cons x xs =>
      have hx := hall x (by simp)
      have hxs := fun d hd => hall d (List.mem_cons_of_mem x hd)
      cases x with
      | obj fs =>
          have hnil : fs = .nil := by
            cases fs with
            | nil => rfl
            | cons k v r =>
                simp only [earlyMapScanVal] at hx
                cases (scanFields_empty_iff (.cons k v r)).mp hx
          subst hnil
          simp only [Summary.fold, List.foldl_cons, Summary.combine_empty_left,
                     Summary.ofVal_obj, Summary.ofFieldList_nil, Summary.singletonObj]
          rw [show sortStrings JFieldList.nil.keys = [] from rfl]
          exact hstep xs hxs
      | _ => simp [earlyMapScanVal] at hx

theorem fold_wrapDoc_eq (fieldName : String) (docs : List JVal) (hne : docs ≠ []) :
    Summary.fold (docs.map (wrapDoc fieldName)) =
      .mk false false none false .none
        (.some (.cons fieldName (Summary.fold docs) .nil) [fieldName]) [.obj] := by
  have hmk : mergeKeys [CompoundTag.obj] [CompoundTag.obj] = [CompoundTag.obj] := by decide
  have hsort1 : sortStrings [fieldName] = [fieldName] := by
    simp [sortStrings, insertSorted]
  have hsingle : ∀ v : JVal,
      Summary.ofVal (wrapDoc fieldName v) =
        .mk false false none false .none
          (.some (.cons fieldName (Summary.ofVal v) .nil) [fieldName]) [.obj] := by
    intro v
    simp [wrapDoc, Summary.ofVal_obj, Summary.ofFieldList_cons, Summary.ofFieldList_nil,
          Summary.singletonObj, PropList.insertOrMerge_nil, JFieldList.keys, hsort1]
  have hstep : ∀ (xs : List JVal) (acc : Summary),
      xs.foldl (fun a v => Summary.combine a (Summary.ofVal (wrapDoc fieldName v)))
        (.mk false false none false .none (.some (.cons fieldName acc .nil) [fieldName]) [.obj]) =
      .mk false false none false .none
        (.some (.cons fieldName (xs.foldl (fun a v => Summary.combine a (Summary.ofVal v)) acc) .nil)
          [fieldName]) [.obj] := by
    intro xs; induction xs with
    | nil => intro acc; rfl
    | cons x xs ih =>
        intro acc
        simp only [List.foldl_cons, hsingle x, Summary.combine_mk, ObjOpt.combine_some,
                   ArrOpt.combine_none_right, optNumJoin, PropList.merge_cons, PropList.merge_nil,
                   PropList.insertOrMerge_cons, beq_self_eq_true, ↓reduceIte, hmk]
        have hreq : reqInter [fieldName] [fieldName] = [fieldName] := by
          simp [reqInter, List.filter]
        rw [hreq]
        exact ih (Summary.combine acc (Summary.ofVal x))
  cases docs with
  | nil => exact absurd rfl hne
  | cons x xs =>
      simp only [Summary.fold, List.map_cons, List.foldl_cons, List.foldl_map, Summary.combine_empty_left,
                 hsingle x]
      exact hstep xs (Summary.ofVal x)

/-! ## Layer-2 `rewriteObjectsAux` Congruence & End-to-End Equivalence -/

theorem toBaseSchema_obj_nil (req : List String) :
    (Summary.mk false false none false .none (.some .nil req) [.obj]).toBaseSchema =
      .typeOnly [.object] := by
  rw [Summary.toBaseSchema_eq]
  simp [nonBareSchemaOfTag, bareTypeList, assembleBaseSchema]

theorem toBaseSchema_obj_cons (k : String) (v : Summary) (tl : PropList) (req : List String) :
    (Summary.mk false false none false .none (.some (.cons k v tl) req) [.obj]).toBaseSchema =
      .record false (.some (PropList.cons k v tl).toSchemaProps)
        (match req with | [] => none | ks => some ks)
        (defaultRecordKwOrder true (match req with | [] => false | _ => true)) := by
  rw [Summary.toBaseSchema_eq]
  cases req <;>
    simp [nonBareSchemaOfTag, bareTypeList, assembleBaseSchema, PropList.toSchemaProps,
          defaultRecordKwOrder]

theorem rewriteObjectsAux_root_record (cfg : Config) (hnoRootMap : cfg.noRootMap = true)
    (nb : Bool) (ps : SchemaProps) (req : Option (List String)) (kw : List String)
    (hne : ps ≠ .nil) :
    Ref.rewriteObjectsAux 16 cfg none true (.record nb (.some ps) req kw) =
      .record nb (.some (Ref.rewriteProps 15 cfg ps)) req kw := by
  cases ps with
  | nil => exact absurd rfl hne
  | cons k v tl =>
      rw [Ref.rewriteObjectsAux.eq_def]
      simp only [Option.bind, Bool.false_and, Bool.false_eq_true, ↓reduceIte,
                 hnoRootMap, Bool.true_and, Bool.not_true, Bool.and_false]
      split <;> rfl

theorem rewriteObjectsAux_forced_map_scalar (cfg : Config) (fieldName : String)
    (hforce : cfg.lookupForce fieldName = some .map)
    (hnotPromo : cfg.isForcedScalar fieldName = false)
    (s : JSchema) (valAtom : TypeAtom)
    (hfmv : Ref.forcedMapValueSchema cfg (some fieldName) s = .typeOnly [valAtom])
    (hnotNull : (Ref.schemaTypes s).contains .null = false) :
    Ref.rewriteObjectsAux 15 cfg (some fieldName) false s =
      .map false (.typeOnly [valAtom]) defaultMapKwOrder := by
  rw [Ref.rewriteObjectsAux.eq_def]
  simp only [hnotPromo, Bool.false_and, Bool.false_eq_true, ↓reduceIte,
             Option.bind, hforce, hfmv, hnotNull]
  rw [Ref.rewriteObjectsAux.eq_def]
  simp only [Option.bind]

theorem reorderUnions_single_map (k : String) (a : TypeAtom) (mw : List String)
    (req : Option (List String)) (kw : List String) :
    Ref.reorderUnions (.record false (.some (.cons k (.map false (.typeOnly [a]) mw) .nil)) req kw) =
      .record false (.some (.cons k (.map false (.typeOnly [a]) mw) .nil)) req kw := by
  rw [Ref.reorderUnions.eq_def]
  simp only [Ref.reorderProps.eq_def]
  rw [Ref.reorderUnions.eq_def]
  simp only [Ref.reorderUnions.eq_def]
  cases a <;> rfl

/-- **Direct non-fallback theorem (homogeneous non-null scalar).** -/
theorem earlyMap_wrapped_admitted_homogeneous (policy : EarlyMapPolicy) (cfg : Config)
    (fieldName : String) (docs : List JVal) (t : ScalarTag)
    (hforce : cfg.lookupForce fieldName = some .map)
    (hnotPromo : cfg.isForcedScalar fieldName = false)
    (hnoRootMap : cfg.noRootMap = true)
    (h : earlyMapFold policy docs = .homogeneous t) :
    earlyMapDirectSchema fieldName (.typeOnly [t.toTypeAtom]) =
      Summary.finalize cfg (Summary.fold (docs.map (wrapDoc fieldName))) := by
  have hne : docs ≠ [] := by
    intro hnil; subst hnil; simp [earlyMapFold] at h
  obtain ⟨_, hall, hex⟩ := earlyMapFoldFrom_homogeneous_inv policy .unseen docs t h
  have hex' : ∃ d ∈ docs, earlyMapScanVal policy d = .homogeneous t := hex.resolve_left (by simp)
  obtain ⟨ps, req, hfold, hps, hps_ne⟩ := fold_docs_homogeneous docs hall hex'
  rw [fold_wrapDoc_eq fieldName docs hne, hfold]
  cases ps with
  | nil => exact absurd rfl hps_ne
  | cons pk pv ptl =>
      have hinner_base := toBaseSchema_obj_cons pk pv ptl req
      have hps_s_ne : (PropList.cons pk pv ptl).toSchemaProps ≠ .nil := by
        simp [PropList.toSchemaProps]
      have hfmv : Ref.forcedMapValueSchema cfg (some fieldName)
          (Summary.mk false false none false .none (.some (.cons pk pv ptl) req) [.obj]).toBaseSchema =
          .typeOnly [t.toTypeAtom] := by
        rw [hinner_base]
        exact forcedMapValueSchema_all_scalar cfg fieldName t (PropList.cons pk pv ptl).toSchemaProps
          hps_s_ne (toSchemaProps_map_snd t (.cons pk pv ptl) hps) _ _
      have hnotNullOuter : (Ref.schemaTypes
          (Summary.mk false false none false .none (.some (.cons pk pv ptl) req) [.obj]).toBaseSchema).contains .null = false := by
        rw [hinner_base]; rfl
      simp only [Summary.finalize, Ref.finalizeShipped, Ref.rewriteObjects, earlyMapDirectSchema]
      rw [toBaseSchema_obj_cons fieldName _ .nil [fieldName]]
      simp only [PropList.toSchemaProps]
      rw [rewriteObjectsAux_root_record cfg hnoRootMap false _ _ _ (by intro he; cases he)]
      rw [Ref.rewriteProps.eq_def]; dsimp only
      rw [Ref.rewriteProps.eq_def]
      rw [rewriteObjectsAux_forced_map_scalar cfg fieldName hforce hnotPromo _ t.toTypeAtom hfmv hnotNullOuter]
      exact (reorderUnions_single_map fieldName t.toTypeAtom defaultMapKwOrder (some [fieldName])
        (defaultRecordKwOrder true true)).symm

/-- **Direct non-fallback theorem (all empty `{}` under `allowEmptyObjects`).** -/
theorem earlyMap_wrapped_admitted_empty (policy : EarlyMapPolicy) (cfg : Config)
    (fieldName : String) (docs : List JVal)
    (hforce : cfg.lookupForce fieldName = some .map)
    (hnotPromo : cfg.isForcedScalar fieldName = false)
    (hnoRootMap : cfg.noRootMap = true)
    (h : earlyMapFold policy docs = .emptyObj) :
    earlyMapDirectSchema fieldName (.typeOnly [.null]) =
      Summary.finalize cfg (Summary.fold (docs.map (wrapDoc fieldName))) := by
  have hne : docs ≠ [] := by
    intro hnil; subst hnil; simp [earlyMapFold] at h
  obtain ⟨_, hall⟩ := earlyMapFoldFrom_emptyObj_inv policy .unseen docs h
  rw [fold_wrapDoc_eq fieldName docs hne, fold_docs_emptyObj docs hne hall]
  have hinner_base := toBaseSchema_obj_nil []
  have hfmv : Ref.forcedMapValueSchema cfg (some fieldName)
      (Summary.mk false false none false .none (.some .nil []) [.obj]).toBaseSchema =
      .typeOnly [.null] := by
    rw [hinner_base]; rfl
  have hnotNullOuter : (Ref.schemaTypes
      (Summary.mk false false none false .none (.some .nil []) [.obj]).toBaseSchema).contains .null = false := by
    rw [hinner_base]; decide
  simp only [Summary.finalize, Ref.finalizeShipped, Ref.rewriteObjects, earlyMapDirectSchema]
  rw [toBaseSchema_obj_cons fieldName _ .nil [fieldName]]
  simp only [PropList.toSchemaProps]
  rw [rewriteObjectsAux_root_record cfg hnoRootMap false _ _ _ (by intro he; cases he)]
  rw [Ref.rewriteProps.eq_def]; dsimp only
  rw [Ref.rewriteProps.eq_def]
  rw [rewriteObjectsAux_forced_map_scalar cfg fieldName hforce hnotPromo _ .null hfmv hnotNullOuter]
  exact (reorderUnions_single_map fieldName .null defaultMapKwOrder (some [fieldName])
    (defaultRecordKwOrder true true)).symm

/-- **Unconditional exactness theorem for `earlyMapWrappedFinalize` (admission + fallback).** -/
theorem earlyMap_wrapped_exact (policy : EarlyMapPolicy) (cfg : Config)
    (fieldName : String) (docs : List JVal)
    (hforce : cfg.lookupForce fieldName = some .map)
    (hnotPromo : cfg.isForcedScalar fieldName = false)
    (hnoRootMap : cfg.noRootMap = true) :
    earlyMapWrappedFinalize policy cfg fieldName docs =
      Summary.finalize cfg (Summary.fold (docs.map (wrapDoc fieldName))) := by
  unfold earlyMapWrappedFinalize
  cases h : earlyMapFold policy docs with
  | unseen => rfl
  | rejected => rfl
  | emptyObj => exact earlyMap_wrapped_admitted_empty policy cfg fieldName docs hforce hnotPromo hnoRootMap h
  | homogeneous t => exact earlyMap_wrapped_admitted_homogeneous policy cfg fieldName docs t hforce hnotPromo hnoRootMap h

/-- Replace a single named property's summary inside a `PropList`, preserving exact key order. -/
def replaceProp (fieldName : String) (replacement : Summary) : PropList → PropList
  | .nil => .nil
  | .cons k v tl =>
      .cons k (if k == fieldName then replacement else v) (replaceProp fieldName replacement tl)

theorem rewriteProps_replace_forced_map (cfg : Config) (fieldName : String)
    (hforce : cfg.lookupForce fieldName = some .map)
    (hnotPromo : cfg.isForcedScalar fieldName = false)
    (sFull sCompact : Summary) (valAtom : TypeAtom)
    (hfmv1 : Ref.forcedMapValueSchema cfg (some fieldName) sFull.toBaseSchema = .typeOnly [valAtom])
    (hnn1 : (Ref.schemaTypes sFull.toBaseSchema).contains .null = false)
    (hfmv2 : Ref.forcedMapValueSchema cfg (some fieldName) sCompact.toBaseSchema = .typeOnly [valAtom])
    (hnn2 : (Ref.schemaTypes sCompact.toBaseSchema).contains .null = false) :
    ∀ (ps : PropList),
      Ref.rewriteProps 15 cfg (replaceProp fieldName sFull ps).toSchemaProps =
        Ref.rewriteProps 15 cfg (replaceProp fieldName sCompact ps).toSchemaProps
  | .nil => by simp [replaceProp]
  | .cons k v tl => by
      dsimp only [replaceProp, PropList.toSchemaProps]
      rw [Ref.rewriteProps.eq_def, Ref.rewriteProps.eq_def]; dsimp only
      by_cases hk : k == fieldName
      · simp only [hk, ↓reduceIte]
        have hkeq : k = fieldName := beq_iff_eq.mp hk
        subst hkeq
        rw [rewriteObjectsAux_forced_map_scalar cfg k hforce hnotPromo sFull.toBaseSchema valAtom hfmv1 hnn1,
            rewriteObjectsAux_forced_map_scalar cfg k hforce hnotPromo sCompact.toBaseSchema valAtom hfmv2 hnn2,
            rewriteProps_replace_forced_map cfg k hforce hnotPromo sFull sCompact valAtom hfmv1 hnn1 hfmv2 hnn2 tl]
      · simp only [hk, Bool.false_eq_true, ↓reduceIte]
        rw [rewriteProps_replace_forced_map cfg fieldName hforce hnotPromo sFull sCompact valAtom hfmv1 hnn1 hfmv2 hnn2 tl]

/-- **End-to-end Case B equivalence (outer record containing forced-map field `fieldName`).** -/
theorem earlyMap_outerRecord_replace_exact (cfg : Config) (fieldName : String)
    (hforce : cfg.lookupForce fieldName = some .map)
    (hnotPromo : cfg.isForcedScalar fieldName = false)
    (hnoRootMap : cfg.noRootMap = true)
    (sFull sCompact : Summary) (valAtom : TypeAtom)
    (hfmv1 : Ref.forcedMapValueSchema cfg (some fieldName) sFull.toBaseSchema = .typeOnly [valAtom])
    (hnn1 : (Ref.schemaTypes sFull.toBaseSchema).contains .null = false)
    (hfmv2 : Ref.forcedMapValueSchema cfg (some fieldName) sCompact.toBaseSchema = .typeOnly [valAtom])
    (hnn2 : (Ref.schemaTypes sCompact.toBaseSchema).contains .null = false)
    (ps : PropList) (hne : ps ≠ .nil) (req : Option (List String)) (kw : List String) :
    Ref.finalizeShipped cfg
        (.record false (.some (replaceProp fieldName sFull ps).toSchemaProps) req kw) =
      Ref.finalizeShipped cfg
        (.record false (.some (replaceProp fieldName sCompact ps).toSchemaProps) req kw) := by
  have h1ne : (replaceProp fieldName sFull ps).toSchemaProps ≠ .nil := by
    cases ps with | nil => exact absurd rfl hne | cons _ _ _ => simp [replaceProp]
  have h2ne : (replaceProp fieldName sCompact ps).toSchemaProps ≠ .nil := by
    cases ps with | nil => exact absurd rfl hne | cons _ _ _ => simp [replaceProp]
  simp only [Ref.finalizeShipped, Ref.rewriteObjects]
  rw [rewriteObjectsAux_root_record cfg hnoRootMap false _ req kw h1ne,
      rewriteObjectsAux_root_record cfg hnoRootMap false _ req kw h2ne,
      rewriteProps_replace_forced_map cfg fieldName hforce hnotPromo sFull sCompact valAtom
        hfmv1 hnn1 hfmv2 hnn2 ps]

/-! ## Four New Exact Counterexamples (Justifying Every Guard) -/

private theorem eval_forced_map_final (cfg : Config) (fieldName : String)
    (hnoRootMap : cfg.noRootMap = true)
    (inner out : JSchema)
    (hrew : Ref.rewriteObjectsAux 15 cfg (some fieldName) false inner = out) :
    Ref.rewriteObjects cfg none true
      (.record false (.some (.cons fieldName inner .nil)) (some [fieldName])
        ["type", "properties", "required"]) =
      .record false (.some (.cons fieldName out .nil)) (some [fieldName])
        ["type", "properties", "required"] := by
  rw [Ref.rewriteObjects, rewriteObjectsAux_root_record cfg hnoRootMap false _ _ _ (by simp)]
  rw [Ref.rewriteProps.eq_def]; dsimp only
  rw [Ref.rewriteProps.eq_def, hrew]

/-- **CE13**: Mixed-scalar duplicate key (`{"m":{"a":1,"a":"x"}}`) diverges from distinct keys
    (`{"m":{"a":1,"b":"x"}}`) under `Ref.finalizeShipped`: union `["integer","string"]` vs
    promoted record `{"m__integer":integer,"m__string":string}`. -/
theorem ce_forced_map_dup_key_mixed_vs_distinct :
    let cfg : Config := { forceFieldTypes := [("m", .map)] }
    let dupDoc : JVal := .obj (.cons "m" (.obj (.cons "a" (.int 1) (.cons "a" (.str "x") .nil))) .nil)
    let distDoc : JVal := .obj (.cons "m" (.obj (.cons "a" (.int 1) (.cons "b" (.str "x") .nil))) .nil)
    Summary.finalize cfg (Summary.fold [dupDoc]) ≠ Summary.finalize cfg (Summary.fold [distDoc]) := by
  dsimp only
  let cfg : Config := { forceFieldTypes := [("m", .map)] }
  let innerDup : JSchema :=
    .record false (.some (.cons "a" (.typeOnly [.integer, .string]) .nil)) (some ["a"])
      ["type", "properties", "required"]
  let innerDist : JSchema :=
    .record false
      (.some (.cons "a" (.typeOnly [.integer]) (.cons "b" (.typeOnly [.string]) .nil)))
      (some ["a", "b"]) ["type", "properties", "required"]
  have hsort_m : sortStrings ["m"] = ["m"] := by decide
  have hsort_aa : sortStrings ["a", "a"] = ["a"] := by decide
  have hsort_ab : sortStrings ["a", "b"] = ["a", "b"] := by decide
  have h1 : (Summary.fold [.obj (.cons "m" (.obj (.cons "a" (.int 1) (.cons "a" (.str "x") .nil))) .nil)]).toBaseSchema =
      .record false (.some (.cons "m" innerDup .nil)) (some ["m"]) ["type", "properties", "required"] := by
    simp only [Summary.fold, List.foldl_cons, List.foldl_nil,
          Summary.combine_empty_left, Summary.ofVal_obj, Summary.ofFieldList_cons,
          Summary.ofFieldList_nil, Summary.ofVal_int, Summary.ofVal_str, Summary.singletonObj,
          Summary.singletonNum, Summary.singletonStr, PropList.insertOrMerge_nil,
          PropList.insertOrMerge_cons, Summary.combine_mk, ObjOpt.combine_none_right,
          ArrOpt.combine_none_right, optNumJoin, JFieldList.keys, hsort_m, hsort_aa,
          mergeKeys, beq_self_eq_true, ↓reduceIte]
    rw [toBaseSchema_obj_cons]
    simp only [PropList.toSchemaProps]
    rw [toBaseSchema_obj_cons]
    simp [PropList.toSchemaProps, Summary.toBaseSchema_eq, bareTypeList, assembleBaseSchema,
          defaultRecordKwOrder, innerDup]
  have h2 : (Summary.fold [.obj (.cons "m" (.obj (.cons "a" (.int 1) (.cons "b" (.str "x") .nil))) .nil)]).toBaseSchema =
      .record false (.some (.cons "m" innerDist .nil)) (some ["m"]) ["type", "properties", "required"] := by
    simp only [Summary.fold, List.foldl_cons, List.foldl_nil,
          Summary.combine_empty_left, Summary.ofVal_obj, Summary.ofFieldList_cons,
          Summary.ofFieldList_nil, Summary.ofVal_int, Summary.ofVal_str, Summary.singletonObj,
          Summary.singletonNum, Summary.singletonStr, PropList.insertOrMerge_nil,
          PropList.insertOrMerge_cons, JFieldList.keys, hsort_m, hsort_ab,
          show ("b" == "a") = false from rfl, Bool.false_eq_true, ↓reduceIte]
    rw [toBaseSchema_obj_cons]
    simp only [PropList.toSchemaProps]
    rw [toBaseSchema_obj_cons]
    simp [PropList.toSchemaProps, Summary.toBaseSchema_eq, bareTypeList, assembleBaseSchema,
          defaultRecordKwOrder, innerDist]
  have hfmv1 : Ref.forcedMapValueSchema cfg (some "m") innerDup = .typeOnly [.integer, .string] := by
    simp [innerDup, Ref.forcedMapValueSchema, Ref.mapValueSchema, SchemaProps.toList,
          Ref.isNullSchema, Ref.nonNullView]
  have hurs : Ref.unifyRecordSchemas cfg
      [.record false (.some (.cons "m__integer" (.typeOnly [.integer]) .nil)) none ["type", "properties"],
       .record false (.some (.cons "m__string" (.typeOnly [.string]) .nil)) none ["type", "properties"]]
      (Ref.unifyFieldSchemasSeq 16) =
      some (.record false
        (.some (.cons "m__integer" (.typeOnly [.null, .integer])
                      (.cons "m__string" (.typeOnly [.null, .string]) .nil)))
        none ["type", "properties"]) := by
    have hstep : ∀ uf,
        uf cfg "m__integer" [.typeOnly [.integer]] = some (.typeOnly [.integer]) →
        uf cfg "m__string" [.typeOnly [.string]] = some (.typeOnly [.string]) →
        Ref.unifyRecordSchemas cfg
          [.record false (.some (.cons "m__integer" (.typeOnly [.integer]) .nil)) none ["type", "properties"],
           .record false (.some (.cons "m__string" (.typeOnly [.string]) .nil)) none ["type", "properties"]]
          uf =
          some (.record false
            (.some (.cons "m__integer" (.typeOnly [.null, .integer])
                          (.cons "m__string" (.typeOnly [.null, .string]) .nil)))
            none ["type", "properties"]) := by
      intro uf hu1 hu2
      unfold Ref.unifyRecordSchemas
      simp [Ref.isRecordSchema, Ref.isEmptyRecordSchema, Ref.recordPropsList, Ref.recordReqList,
            Ref.addFieldSchema, Ref.incCount, Ref.getCount, Ref.nonNullView, SchemaProps.toList,
            SchemaProps.ofList, defaultRecordKwOrder, Ref.makeNullable, hu1, hu2]
    refine hstep (Ref.unifyFieldSchemasSeq 16) ?_ ?_
    · rw [Ref.unifyFieldSchemasSeq.eq_def]; simp
    · rw [Ref.unifyFieldSchemasSeq.eq_def]; simp
  have hfmv2 : Ref.forcedMapValueSchema cfg (some "m") innerDist =
      .record false
        (.some (.cons "m__integer" (.typeOnly [.null, .integer])
                      (.cons "m__string" (.typeOnly [.null, .string]) .nil)))
        none (defaultRecordKwOrder true false) := by
    have hneq : (JSchema.typeOnly [.string] == JSchema.typeOnly [.integer]) = false := by decide
    have hsc : Ref.unifyAnyOfScalars cfg "m" [.typeOnly [.integer], .typeOnly [.string]] =
        some (.record false
          (.some (.cons "m__integer" (.typeOnly [.null, .integer])
                        (.cons "m__string" (.typeOnly [.null, .string]) .nil)))
          none ["type", "properties"]) := by
      unfold Ref.unifyAnyOfScalars
      have hcl : Ref.kindsClash cfg [.integer, .string] = true := by decide
      simp only [cfg, List.any_cons, List.any_nil, List.filter_cons, List.filter_nil,
                 Ref.isNullSchema, Ref.isScalarSchema, Ref.isRecordSchema, Ref.isEmptyRecordSchema,
                 Ref.baseTypeAtom, Ref.schemaTypes, List.filterMap_cons, List.filterMap_nil,
                 List.mapM_cons, List.mapM_nil, Config.promotedScalarKey, TypeAtom.name,
                 defaultRecordKwOrder, hcl, Bool.not_false, Bool.not_true,
                 Bool.or_false, Bool.and_true, Bool.and_false, Bool.false_eq_true, ↓reduceIte,
                 List.length_cons, List.length_nil, List.all_cons, List.all_nil,
                 TypeAtom.isScalar, Option.pure_def]
      exact congrArg (Option.map _) hurs
    rw [show innerDist = .record false
        (.some (.cons "a" (.typeOnly [.integer]) (.cons "b" (.typeOnly [.string]) .nil)))
        (some ["a", "b"]) ["type", "properties", "required"] from rfl]
    simp only [Ref.forcedMapValueSchema, Ref.mapValueSchema, SchemaProps.toList,
               List.map_cons, List.map_nil, Ref.isNullSchema, Ref.nonNullView,
               List.filter_cons, List.filter_nil, Bool.not_false, ↓reduceIte,
               List.any_cons, List.any_nil, Bool.or_false,
               show cfg.isNoUnify "a" = false from rfl,
               show cfg.isNoUnify "b" = false from rfl,
               Ref.isRecordSchema, Ref.isEmptyRecordSchema, Ref.isScalarSchema,
               List.all_cons, List.all_nil, Bool.and_true, Bool.and_false,
               hneq, Option.orElse, Option.getD_some, hsc]
    simp only [Ref.baseTypeAtom, Ref.schemaTypes, TypeAtom.isScalar, List.filterMap_cons,
               List.filterMap_nil, List.all_cons, List.all_nil, Bool.and_true, ↓reduceIte,
               show (TypeAtom.string == TypeAtom.integer) = false from rfl, Bool.false_eq_true]
    rfl
  have hr1 : Ref.rewriteObjectsAux 15 cfg (some "m") false innerDup =
      .map false (.typeOnly [.integer, .string]) defaultMapKwOrder := by
    rw [Ref.rewriteObjectsAux.eq_def]
    simp only [show cfg.isForcedScalar "m" = false from rfl, Bool.false_and, Bool.false_eq_true, ↓reduceIte,
               Option.bind, show cfg.lookupForce "m" = some .map from rfl, hfmv1,
               show (Ref.schemaTypes innerDup).contains .null = false from rfl]
    rw [Ref.rewriteObjectsAux.eq_def]
    simp only [Option.bind]
  have hr2 : Ref.rewriteObjectsAux 15 cfg (some "m") false innerDist =
      .map false (.record false
        (.some (.cons "m__integer" (.typeOnly [.null, .integer])
                      (.cons "m__string" (.typeOnly [.null, .string]) .nil)))
        none (defaultRecordKwOrder true false)) defaultMapKwOrder := by
    rw [Ref.rewriteObjectsAux.eq_def]
    simp only [show cfg.isForcedScalar "m" = false from rfl, Bool.false_and, Bool.false_eq_true, ↓reduceIte,
               Option.bind, show cfg.lookupForce "m" = some .map from rfl, hfmv2,
               show (Ref.schemaTypes innerDist).contains .null = false from rfl]
    rw [Ref.rewriteObjectsAux.eq_def]
    simp only [Option.bind,
               SchemaProps.toList, List.any_cons, List.any_nil, Bool.or_false,
               show cfg.lookupForceParent "m__integer" = none from rfl,
               show cfg.lookupForceParent "m__string" = none from rfl,
               show cfg.isForcedScalar "m__integer" = false from rfl,
               show cfg.isForcedScalar "m__string" = false from rfl,
               show ((none : Option ForceKind) == some ForceKind.record) = false from rfl,
               Bool.false_or, Bool.false_and]
    rw [Ref.rewriteProps.eq_def]; dsimp only
    rw [Ref.rewriteProps.eq_def]; dsimp only
    rw [Ref.rewriteProps.eq_def]
    rw [Ref.rewriteObjectsAux.eq_def, Ref.rewriteObjectsAux.eq_def]
    simp [cfg, Config.lookupForce, Config.isForcedScalar]
  simp only [Summary.finalize, Ref.finalizeShipped]
  rw [h1, h2, eval_forced_map_final cfg "m" rfl innerDup _ hr1, eval_forced_map_final cfg "m" rfl innerDist _ hr2]
  have hlhs : Ref.reorderUnions (.record false (.some (.cons "m" (.map false (.typeOnly [.integer, .string]) defaultMapKwOrder) .nil)) (some ["m"]) ["type", "properties", "required"]) =
      .record false (.some (.cons "m" (.map false (.typeOnly [.integer, .string]) defaultMapKwOrder) .nil)) (some ["m"]) ["type", "properties", "required"] := by
    rw [Ref.reorderUnions.eq_def]; simp only [Ref.reorderProps.eq_def]; rw [Ref.reorderUnions.eq_def]; simp only [Ref.reorderUnions.eq_def]; decide
  have hrhs : Ref.reorderUnions (.record false (.some (.cons "m" (.map false (.record false (.some (.cons "m__integer" (.typeOnly [.null, .integer]) (.cons "m__string" (.typeOnly [.null, .string]) .nil))) none (defaultRecordKwOrder true false)) defaultMapKwOrder) .nil)) (some ["m"]) ["type", "properties", "required"]) =
      .record false (.some (.cons "m" (.map false (.record false (.some (.cons "m__integer" (.typeOnly [.null, .integer]) (.cons "m__string" (.typeOnly [.null, .string]) .nil))) none (defaultRecordKwOrder true false)) defaultMapKwOrder) .nil)) (some ["m"]) ["type", "properties", "required"] := by
    rw [Ref.reorderUnions.eq_def]; simp only [Ref.reorderProps.eq_def]
    rw [Ref.reorderUnions.eq_def]; dsimp only
    rw [Ref.reorderUnions.eq_def]; simp only [Ref.reorderProps.eq_def]
    rw [Ref.reorderUnions.eq_def, Ref.reorderUnions.eq_def]; decide
  rw [hlhs, hrhs]; decide

/-- **CE14**: Inner `null` on the SAME key (`[{"m":{"a":1}},{"m":{"a":null}}]`) yields
    `additionalProperties: {"type":"integer"}`, whereas on a DISTINCT key
    (`[{"m":{"a":1}},{"m":{"b":null}}]`) yields `additionalProperties: {"type":["null","integer"]}`. -/
theorem ce_forced_map_null_same_key_vs_distinct :
    let cfg : Config := { forceFieldTypes := [("m", .map)] }
    let d1 : JVal := .obj (.cons "m" (.obj (.cons "a" (.int 1) .nil)) .nil)
    let dSame : JVal := .obj (.cons "m" (.obj (.cons "a" .null .nil)) .nil)
    let dDist : JVal := .obj (.cons "m" (.obj (.cons "b" .null .nil)) .nil)
    Summary.finalize cfg (Summary.fold [d1, dSame]) ≠ Summary.finalize cfg (Summary.fold [d1, dDist]) := by
  dsimp only
  let cfg : Config := { forceFieldTypes := [("m", .map)] }
  let innerSame : JSchema :=
    .record false (.some (.cons "a" (.typeOnly [.integer, .null]) .nil)) (some ["a"])
      ["type", "properties", "required"]
  let innerDist : JSchema :=
    .record false
      (.some (.cons "a" (.typeOnly [.integer]) (.cons "b" (.typeOnly [.null]) .nil)))
      none ["type", "properties"]
  have hmk : mergeKeys [CompoundTag.obj] [CompoundTag.obj] = [CompoundTag.obj] := by decide
  have hsort_m : sortStrings ["m"] = ["m"] := by decide
  have hsort_a : sortStrings ["a"] = ["a"] := by decide
  have hsort_b : sortStrings ["b"] = ["b"] := by decide
  have h1 : (Summary.fold [.obj (.cons "m" (.obj (.cons "a" (.int 1) .nil)) .nil),
                           .obj (.cons "m" (.obj (.cons "a" .null .nil)) .nil)]).toBaseSchema =
      .record false (.some (.cons "m" innerSame .nil)) (some ["m"]) ["type", "properties", "required"] := by
    simp only [Summary.fold, List.foldl_cons, List.foldl_nil,
          Summary.combine_empty_left, Summary.ofVal_obj, Summary.ofFieldList_cons,
          Summary.ofFieldList_nil, Summary.ofVal_int, Summary.ofVal_null, Summary.singletonObj,
          Summary.singletonNum, Summary.singletonNull, PropList.insertOrMerge_nil,
          PropList.insertOrMerge_cons, PropList.merge_nil, PropList.merge_cons,
          JFieldList.keys, hsort_m, hsort_a, reqInter, hmk,
          Summary.combine_mk, ObjOpt.combine_some, ObjOpt.combine_none_right,
          ArrOpt.combine_none_right, optNumJoin, beq_self_eq_true, ↓reduceIte,
          List.filter_cons, List.filter_nil, List.contains_cons, List.contains_nil,
          Bool.or_false]
    rw [toBaseSchema_obj_cons]
    simp only [PropList.toSchemaProps]
    rw [toBaseSchema_obj_cons]
    simp [PropList.toSchemaProps, Summary.toBaseSchema_eq, bareTypeList, assembleBaseSchema,
          defaultRecordKwOrder, innerSame]
  have h2 : (Summary.fold [.obj (.cons "m" (.obj (.cons "a" (.int 1) .nil)) .nil),
                           .obj (.cons "m" (.obj (.cons "b" .null .nil)) .nil)]).toBaseSchema =
      .record false (.some (.cons "m" innerDist .nil)) (some ["m"]) ["type", "properties", "required"] := by
    simp only [Summary.fold, List.foldl_cons, List.foldl_nil,
          Summary.combine_empty_left, Summary.ofVal_obj, Summary.ofFieldList_cons,
          Summary.ofFieldList_nil, Summary.ofVal_int, Summary.ofVal_null, Summary.singletonObj,
          Summary.singletonNum, Summary.singletonNull, PropList.insertOrMerge_nil,
          PropList.insertOrMerge_cons, PropList.merge_nil, PropList.merge_cons,
          JFieldList.keys, hsort_m, hsort_a, hsort_b, reqInter, hmk,
          Summary.combine_mk, ObjOpt.combine_some,
          ArrOpt.combine_none_right, optNumJoin, beq_self_eq_true,
          show ("b" == "a") = false from rfl, Bool.false_eq_true, ↓reduceIte,
          List.filter_cons, List.filter_nil, List.contains_cons, List.contains_nil,
          Bool.or_false]
    rw [toBaseSchema_obj_cons]
    simp only [PropList.toSchemaProps]
    rw [toBaseSchema_obj_cons]
    simp [PropList.toSchemaProps, Summary.toBaseSchema_eq, bareTypeList, assembleBaseSchema,
          defaultRecordKwOrder, innerDist]
  have hr1 : Ref.rewriteObjectsAux 15 cfg (some "m") false innerSame =
      .map false (.typeOnly [.integer]) defaultMapKwOrder :=
    rewriteObjectsAux_forced_map_scalar cfg "m" rfl rfl innerSame .integer (by decide) rfl
  have hfmv2 : Ref.forcedMapValueSchema cfg (some "m") innerDist = .typeOnly [.null, .integer] := by decide
  have hr2 : Ref.rewriteObjectsAux 15 cfg (some "m") false innerDist =
      .map false (.typeOnly [.null, .integer]) defaultMapKwOrder := by
    rw [Ref.rewriteObjectsAux.eq_def]
    simp only [show cfg.isForcedScalar "m" = false from rfl, Bool.false_and, Bool.false_eq_true, ↓reduceIte,
               Option.bind, show cfg.lookupForce "m" = some .map from rfl, hfmv2,
               show (Ref.schemaTypes innerDist).contains .null = false from rfl]
    rw [Ref.rewriteObjectsAux.eq_def]
    simp only [Option.bind]
  simp only [Summary.finalize, Ref.finalizeShipped]
  rw [h1, h2, eval_forced_map_final cfg "m" rfl innerSame _ hr1, eval_forced_map_final cfg "m" rfl innerDist _ hr2]
  have hlhs := reorderUnions_single_map "m" .integer defaultMapKwOrder (some ["m"]) ["type", "properties", "required"]
  have hrhs : Ref.reorderUnions (.record false (.some (.cons "m" (.map false (.typeOnly [.null, .integer]) defaultMapKwOrder) .nil)) (some ["m"]) ["type", "properties", "required"]) =
      .record false (.some (.cons "m" (.map false (.typeOnly [.null, .integer]) defaultMapKwOrder) .nil)) (some ["m"]) ["type", "properties", "required"] := by
    rw [Ref.reorderUnions.eq_def]; simp only [Ref.reorderProps.eq_def]; rw [Ref.reorderUnions.eq_def]; simp only [Ref.reorderUnions.eq_def]; decide
  rw [hlhs, hrhs]; decide

/-- **CE15**: Naive Layer-1 `Summary.combine` folding of record-valued forced-map entries loses
    optional-field nullability (`"b": {"type":"string"}`), whereas `forcedMapValueSchema`
    (`unifyRecordSchemas`) preserves `"b": {"type":["null","string"]}`. -/
theorem ce_forced_map_record_fold_loses_nullability :
    let cfg : Config := { forceFieldTypes := [("m", .map)] }
    let r1 : JVal := .obj (.cons "a" (.int 1) (.cons "b" (.str "x") .nil))
    let r2 : JVal := .obj (.cons "a" (.int 2) .nil)
    (Summary.fold [r1, r2]).toBaseSchema ≠
      Ref.forcedMapValueSchema cfg (some "m") (Summary.ofVal (.obj (.cons "k1" r1 (.cons "k2" r2 .nil)))).toBaseSchema := by
  dsimp only
  let cfg : Config := { forceFieldTypes := [("m", .map)] }
  have hmk : mergeKeys [CompoundTag.obj] [CompoundTag.obj] = [CompoundTag.obj] := by decide
  have hsort_a : sortStrings ["a"] = ["a"] := by decide
  have hsort_ab : sortStrings ["a", "b"] = ["a", "b"] := by decide
  have hsort_k12 : sortStrings ["k1", "k2"] = ["k1", "k2"] := by decide
  have hlhs : (Summary.fold [.obj (.cons "a" (.int 1) (.cons "b" (.str "x") .nil)),
                             .obj (.cons "a" (.int 2) .nil)]).toBaseSchema =
      .record false
        (.some (.cons "a" (.typeOnly [.integer]) (.cons "b" (.typeOnly [.string]) .nil)))
        (some ["a"]) ["type", "properties", "required"] := by
    simp only [Summary.fold, List.foldl_cons, List.foldl_nil,
          Summary.combine_empty_left, Summary.ofVal_obj, Summary.ofFieldList_cons,
          Summary.ofFieldList_nil, Summary.ofVal_int, Summary.ofVal_str, Summary.singletonObj,
          Summary.singletonNum, Summary.singletonStr, PropList.insertOrMerge_nil,
          PropList.insertOrMerge_cons, PropList.merge_nil, PropList.merge_cons,
          JFieldList.keys, hsort_a, hsort_ab, reqInter, hmk,
          Summary.combine_mk, ObjOpt.combine_some, ObjOpt.combine_none_right,
          ArrOpt.combine_none_right, optNumJoin, beq_self_eq_true,
          show ("b" == "a") = false from rfl, Bool.false_eq_true, ↓reduceIte,
          List.filter_cons, List.filter_nil, List.contains_cons, List.contains_nil,
          Bool.or_false]
    rw [toBaseSchema_obj_cons]
    simp [PropList.toSchemaProps, Summary.toBaseSchema_eq, bareTypeList, assembleBaseSchema,
          defaultRecordKwOrder]
  have hbase_r : (Summary.ofVal (.obj (.cons "k1" (.obj (.cons "a" (.int 1) (.cons "b" (.str "x") .nil)))
                                     (.cons "k2" (.obj (.cons "a" (.int 2) .nil)) .nil)))).toBaseSchema =
      .record false
        (.some (.cons "k1" (.record false
                (.some (.cons "a" (.typeOnly [.integer]) (.cons "b" (.typeOnly [.string]) .nil)))
                (some ["a", "b"]) ["type", "properties", "required"])
               (.cons "k2" (.record false
                (.some (.cons "a" (.typeOnly [.integer]) .nil))
                (some ["a"]) ["type", "properties", "required"]) .nil)))
        (some ["k1", "k2"]) ["type", "properties", "required"] := by
    simp only [Summary.ofVal_obj, Summary.ofFieldList_cons, Summary.ofFieldList_nil,
          Summary.ofVal_int, Summary.ofVal_str, Summary.singletonObj, Summary.singletonNum,
          Summary.singletonStr, PropList.insertOrMerge_nil, PropList.insertOrMerge_cons,
          JFieldList.keys, hsort_a, hsort_ab, hsort_k12,
          show ("b" == "a") = false from rfl, show ("k2" == "k1") = false from rfl,
          Bool.false_eq_true, ↓reduceIte]
    rw [toBaseSchema_obj_cons]
    simp only [PropList.toSchemaProps]
    rw [toBaseSchema_obj_cons, toBaseSchema_obj_cons]
    simp [PropList.toSchemaProps, Summary.toBaseSchema_eq, bareTypeList, assembleBaseSchema,
          defaultRecordKwOrder]
  rw [hlhs, hbase_r]
  have hrhs : Ref.forcedMapValueSchema cfg (some "m")
      (.record false
        (.some (.cons "k1" (.record false
                (.some (.cons "a" (.typeOnly [.integer]) (.cons "b" (.typeOnly [.string]) .nil)))
                (some ["a", "b"]) ["type", "properties", "required"])
               (.cons "k2" (.record false
                (.some (.cons "a" (.typeOnly [.integer]) .nil))
                (some ["a"]) ["type", "properties", "required"]) .nil)))
        (some ["k1", "k2"]) ["type", "properties", "required"]) =
      .record false
        (.some (.cons "a" (.typeOnly [.integer]) (.cons "b" (.typeOnly [.null, .string]) .nil)))
        (some ["a"]) ["type", "properties", "required"] := by
    have hurs : Ref.unifyRecordSchemas cfg
        [.record false (.some (.cons "a" (.typeOnly [.integer]) (.cons "b" (.typeOnly [.string]) .nil)))
            (some ["a", "b"]) ["type", "properties", "required"],
         .record false (.some (.cons "a" (.typeOnly [.integer]) .nil))
            (some ["a"]) ["type", "properties", "required"]]
        (Ref.unifyFieldSchemasSeq 16) =
        some (.record false
          (.some (.cons "a" (.typeOnly [.integer]) (.cons "b" (.typeOnly [.null, .string]) .nil)))
          (some ["a"]) ["type", "properties", "required"]) := by
      have hstep : ∀ uf,
          uf cfg "a" [.typeOnly [.integer], .typeOnly [.integer]] = some (.typeOnly [.integer]) →
          uf cfg "b" [.typeOnly [.string]] = some (.typeOnly [.string]) →
          Ref.unifyRecordSchemas cfg
            [.record false (.some (.cons "a" (.typeOnly [.integer]) (.cons "b" (.typeOnly [.string]) .nil)))
                (some ["a", "b"]) ["type", "properties", "required"],
             .record false (.some (.cons "a" (.typeOnly [.integer]) .nil))
                (some ["a"]) ["type", "properties", "required"]]
            uf =
            some (.record false
              (.some (.cons "a" (.typeOnly [.integer]) (.cons "b" (.typeOnly [.null, .string]) .nil)))
              (some ["a"]) ["type", "properties", "required"]) := by
        intro uf hu1 hu2
        unfold Ref.unifyRecordSchemas
        simp [Ref.isRecordSchema, Ref.isEmptyRecordSchema, Ref.recordPropsList, Ref.recordReqList,
              Ref.addFieldSchema, Ref.incCount, Ref.getCount, Ref.nonNullView, SchemaProps.toList,
              SchemaProps.ofList, defaultRecordKwOrder, Ref.makeNullable, hu1, hu2]
      refine hstep (Ref.unifyFieldSchemasSeq 16) ?_ ?_
      · rw [Ref.unifyFieldSchemasSeq.eq_def]; simp
      · rw [Ref.unifyFieldSchemasSeq.eq_def]; simp
    have hneq : (JSchema.record false (.some (.cons "a" (.typeOnly [.integer]) .nil))
                    (some ["a"]) ["type", "properties", "required"] ==
                 JSchema.record false (.some (.cons "a" (.typeOnly [.integer]) (.cons "b" (.typeOnly [.string]) .nil)))
                    (some ["a", "b"]) ["type", "properties", "required"]) = false := by decide
    simp only [Ref.forcedMapValueSchema, Ref.mapValueSchema, SchemaProps.toList,
               List.map_cons, List.map_nil, Ref.isNullSchema, Ref.nonNullView,
               List.filter_cons, List.filter_nil, Bool.not_false, ↓reduceIte,
               List.any_cons, List.any_nil, Bool.or_false,
               show cfg.isNoUnify "k1" = false from rfl,
               show cfg.isNoUnify "k2" = false from rfl,
               Ref.isRecordSchema, List.all_cons, List.all_nil, Bool.and_true, Bool.true_or,
               hneq, Bool.false_eq_true, hurs, Option.orElse]
  rw [hrhs]
  decide

/-- **CE16**: Self-nested key-vs-field (`{"a":{"a":0}}` with `forceFieldTypes=[("a",.map)]`):
    the inner `"a"` is a map **key**, NOT a forced field, so the schema is `map<integer>`,
    NOT `map<map<...>>`. -/
theorem ce_forced_map_self_nested_key :
    let cfg : Config := { forceFieldTypes := [("a", .map)] }
    let doc : JVal := .obj (.cons "a" (.obj (.cons "a" (.int 0) .nil)) .nil)
    Summary.finalize cfg (Summary.fold [doc]) =
      .record false
        (.some (.cons "a" (.map false (.typeOnly [.integer]) defaultMapKwOrder) .nil))
        (some ["a"]) (defaultRecordKwOrder true true) := by
  exact (earlyMap_wrapped_admitted_homogeneous .strictNonEmpty
    { forceFieldTypes := [("a", .map)] } "a" [.obj (.cons "a" (.int 0) .nil)] .int
    rfl rfl rfl rfl).symm

end Genson.EarlyMap
