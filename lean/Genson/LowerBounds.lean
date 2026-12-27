module

public import Genson.Syntax
public import Genson.OrderBand
public import Genson.Reference
public import Genson.Algebra

/-!
# `Genson.LowerBounds`: Minimality and Compression Impossibility Lower Bounds

Pure core Lean 4 proofs (zero `sorry`, zero `admit`, zero `native_decide`, zero custom axioms)
establishing that the sufficient-statistics summary algebra `Genson.Summary` is minimal:

1. **Myhill-Nerode minimality of `Summary` (`summary_minimal`):**
   any two distinct well-formed summaries are separated by `toBaseSchema ∘ (· ⊕ u)` for some
   well-formed suffix summary `u`.
2. **Canonical `SemEq`-quotient minimality (`sem_minimal`):**
   any two semantically inequivalent well-formed summaries have distinct canonical base schemas
   `s1.canonicalize.toBaseSchema ≠ s2.canonicalize.toBaseSchema`.
3. **Six concrete compression impossibility witnesses:**
   - `lb_cannot_compress_keys_to_cardinality`
   - `lb_cannot_compress_required_to_count`
   - `lb_cannot_drop_key_order_for_exact_output`
   - `lb_cannot_conflate_empty_obj_and_no_obj`
   - `lb_cannot_conflate_absent_and_null`
   - `lb_cannot_merge_keys_before_commit_general`
   plus `lb_mapMaxRequiredKeys_flip` and `lb_noUnify_prevents_map` for the Layer-2 rewrite flags.
-/

@[expose] public section

namespace Genson.LowerBounds

local instance : LawfulBEq CompoundTag where
  eq_of_beq {a b} h := by cases a <;> cases b <;> first | rfl | cases h
  rfl {a} := by cases a <;> rfl

/-! ## 1. Base-schema extraction and inversion helpers -/

private def isTypeOnly : JSchema → Bool
  | .typeOnly _ => true
  | _ => false

private def isNonBareCompound : JSchema → Bool
  | .array _ _ _ => true
  | .record _ _ _ _ => true
  | _ => false

private def extractBare : JSchema → List TypeAtom
  | .typeOnly ts => ts
  | .anyOf bs =>
      match bs.toList.reverse with
      | .typeOnly ts :: _ => ts
      | _ => []
  | _ => []

private def extractNonBare : JSchema → List JSchema
  | .empty => []
  | .typeOnly _ => []
  | .anyOf bs => bs.toList.filter (fun s => !isTypeOnly s)
  | s => [s]

private theorem schemaList_toList_ofList (xs : List JSchema) :
    (SchemaList.ofList xs).toList = xs := by
  induction xs with
  | nil => rfl
  | cons x xs ih => simp [SchemaList.ofList, SchemaList.toList, ih]

private theorem filter_not_isTypeOnly_of_compound {xs : List JSchema}
    (h : ∀ s ∈ xs, isNonBareCompound s = true) :
    xs.filter (fun s => !isTypeOnly s) = xs := by
  rw [List.filter_eq_self]
  intro s hs
  have hc := h s hs
  cases s <;> simp_all [isNonBareCompound, isTypeOnly]

private theorem extractBare_assembleBaseSchema (nb : List JSchema) (bs : List TypeAtom)
    (hnb : ∀ s ∈ nb, isNonBareCompound s = true) :
    extractBare (assembleBaseSchema nb bs) = bs := by
  cases bs with
  | nil =>
      cases nb with
      | nil => rfl
      | cons s rest =>
          cases rest with
          | nil =>
              have hc := hnb s (by simp)
              cases s <;> simp_all [assembleBaseSchema, extractBare, isNonBareCompound]
          | cons s2 rest2 =>
              simp only [assembleBaseSchema, extractBare, schemaList_toList_ofList]
              cases hrev : (s :: s2 :: rest2).reverse with
              | nil =>
                  have hlen : (s :: s2 :: rest2).reverse.length = 0 := by rw [hrev]; rfl
                  simp at hlen
              | cons last tail =>
                  have hmem : last ∈ s :: s2 :: rest2 := by
                    have : last ∈ (s :: s2 :: rest2).reverse := by rw [hrev]; simp
                    exact List.mem_reverse.mp this
                  have hcl := hnb last hmem
                  cases last <;> simp_all [isNonBareCompound]
  | cons b1 rest =>
      cases rest with
      | nil =>
          cases nb with
          | nil => rfl
          | cons h t =>
              simp [assembleBaseSchema, extractBare, schemaList_toList_ofList]
      | cons b2 rest2 =>
          cases nb with
          | nil => rfl
          | cons h t =>
              simp [assembleBaseSchema, extractBare, schemaList_toList_ofList]

private theorem extractNonBare_assembleBaseSchema (nb : List JSchema) (bs : List TypeAtom)
    (hnb : ∀ s ∈ nb, isNonBareCompound s = true) :
    extractNonBare (assembleBaseSchema nb bs) = nb := by
  have hfilt : nb.filter (fun s => !isTypeOnly s) = nb :=
    filter_not_isTypeOnly_of_compound hnb
  cases bs with
  | nil =>
      cases nb with
      | nil => rfl
      | cons s rest =>
          cases rest with
          | nil =>
              have hc := hnb s (by simp)
              cases s <;> simp_all [assembleBaseSchema, extractNonBare, isNonBareCompound]
          | cons s2 rest2 =>
              simp only [assembleBaseSchema, extractNonBare, schemaList_toList_ofList]
              exact hfilt
  | cons b1 rest =>
      cases rest with
      | nil =>
          cases nb with
          | nil => rfl
          | cons h t =>
              simp only [assembleBaseSchema, extractNonBare, schemaList_toList_ofList,
                List.filter_append]
              rw [hfilt]
              simp [isTypeOnly]
      | cons b2 rest2 =>
          cases nb with
          | nil => rfl
          | cons h t =>
              simp only [assembleBaseSchema, extractNonBare, schemaList_toList_ofList,
                List.filter_append]
              rw [hfilt]
              simp [isTypeOnly]

private def summaryArrSch : ArrOpt → Option JSchema
  | .none => none
  | .some it => some it.toBaseSchema

private def summaryBareObj : ObjOpt → Bool
  | .some .nil _ => true
  | _ => false

private def summaryNormReq : List String → Option (List String)
  | [] => none
  | ks => some ks

private def summaryObjSch : ObjOpt → Option JSchema
  | .none => none
  | .some .nil _ => none
  | .some ps req =>
      let r := summaryNormReq req
      some (.record false (.some ps.toSchemaProps) r (defaultRecordKwOrder true r.isSome))

private def summaryNonBare (a : ArrOpt) (o : ObjOpt) (c : List CompoundTag) : List JSchema :=
  c.filterMap (fun tag => nonBareSchemaOfTag tag (summaryArrSch a) (summaryObjSch o))

private theorem toBaseSchema_eq_parts (n b : Bool) (num : Option NumKind) (st : Bool)
    (a : ArrOpt) (o : ObjOpt) (c : List CompoundTag) :
    Summary.toBaseSchema (.mk n b num st a o c) =
      assembleBaseSchema (summaryNonBare a o c) (bareTypeList n b num st (summaryBareObj o)) := by
  rw [Summary.toBaseSchema_eq]
  cases a <;> cases o with
  | none => rfl
  | some ps req => cases ps <;> rfl

private theorem summaryNonBare_all_compound (a : ArrOpt) (o : ObjOpt) (c : List CompoundTag) :
    ∀ s ∈ summaryNonBare a o c, isNonBareCompound s = true := by
  intro s hs
  simp only [summaryNonBare, List.mem_filterMap] at hs
  obtain ⟨tag, _, htag⟩ := hs
  cases tag with
  | arr =>
      cases a with
      | none => simp [nonBareSchemaOfTag, summaryArrSch] at htag
      | some it =>
          simp only [nonBareSchemaOfTag, summaryArrSch, Option.some.injEq] at htag
          subst htag; rfl
  | obj =>
      cases o with
      | none => simp [nonBareSchemaOfTag, summaryObjSch] at htag
      | some ps req =>
          cases ps with
          | nil => simp [nonBareSchemaOfTag, summaryObjSch] at htag
          | cons k v t =>
              simp only [nonBareSchemaOfTag, summaryObjSch, Option.some.injEq] at htag
              subst htag; rfl

private theorem extractBare_toBaseSchema (n b : Bool) (num : Option NumKind) (st : Bool)
    (a : ArrOpt) (o : ObjOpt) (c : List CompoundTag) :
    extractBare (Summary.toBaseSchema (.mk n b num st a o c)) =
      bareTypeList n b num st (summaryBareObj o) := by
  rw [toBaseSchema_eq_parts]
  exact extractBare_assembleBaseSchema _ _ (summaryNonBare_all_compound a o c)

private theorem extractNonBare_toBaseSchema (n b : Bool) (num : Option NumKind) (st : Bool)
    (a : ArrOpt) (o : ObjOpt) (c : List CompoundTag) :
    extractNonBare (Summary.toBaseSchema (.mk n b num st a o c)) =
      summaryNonBare a o c := by
  rw [toBaseSchema_eq_parts]
  exact extractNonBare_assembleBaseSchema _ _ (summaryNonBare_all_compound a o c)

private def findArr : List JSchema → Option JSchema
  | [] => none
  | .array _ (.some it) _ :: _ => some it
  | _ :: rest => findArr rest

private def findRec : List JSchema → Option (SchemaProps × Option (List String))
  | [] => none
  | .record _ (.some ps) req _ :: _ => some (ps, req)
  | _ :: rest => findRec rest

private theorem findArr_summaryNonBare (a : ArrOpt) (o : ObjOpt) (c : List CompoundTag)
    (harr : CompoundTag.arr ∈ c ↔ a.isSome = true) :
    findArr (summaryNonBare a o c) = summaryArrSch a := by
  have hrec : ∀ (l : List CompoundTag),
      findArr (l.filterMap (fun tag => nonBareSchemaOfTag tag (summaryArrSch a) (summaryObjSch o))) =
        if CompoundTag.arr ∈ l then summaryArrSch a else none := by
    intro l
    induction l with
    | nil => simp [findArr]
    | cons tag rest ih =>
        cases tag with
        | arr =>
            cases a with
            | none => simp [nonBareSchemaOfTag, summaryArrSch] at ih ⊢; exact ih
            | some it => simp [nonBareSchemaOfTag, summaryArrSch, findArr]
        | obj =>
            have hne : (CompoundTag.arr = CompoundTag.obj) ↔ False := by decide
            simp only [List.mem_cons, hne, false_or]
            cases o with
            | none => simp only [List.filterMap_cons, nonBareSchemaOfTag, summaryObjSch]; exact ih
            | some ps req =>
                cases ps with
                | nil => simp only [List.filterMap_cons, nonBareSchemaOfTag, summaryObjSch]; exact ih
                | cons k v t =>
                    simp only [List.filterMap_cons, nonBareSchemaOfTag, summaryObjSch, findArr]
                    exact ih
  unfold summaryNonBare
  rw [hrec c]
  cases a with
  | none =>
      have hna : CompoundTag.arr ∉ c := by simp [harr, ArrOpt.isSome]
      simp [hna, summaryArrSch]
  | some it =>
      have ha : CompoundTag.arr ∈ c := by simp [harr, ArrOpt.isSome]
      simp [ha, summaryArrSch]

private theorem findRec_summaryNonBare (a : ArrOpt) (o : ObjOpt) (c : List CompoundTag)
    (hobj : CompoundTag.obj ∈ c ↔ o.isSome = true) :
    findRec (summaryNonBare a o c) =
      match o with
      | .none => none
      | .some .nil _ => none
      | .some ps req => some (ps.toSchemaProps, summaryNormReq req) := by
  have hrec : ∀ (l : List CompoundTag),
      findRec (l.filterMap (fun tag => nonBareSchemaOfTag tag (summaryArrSch a) (summaryObjSch o))) =
        if CompoundTag.obj ∈ l then
          match o with
          | .none => none
          | .some .nil _ => none
          | .some ps req => some (ps.toSchemaProps, summaryNormReq req)
        else none := by
    intro l
    induction l with
    | nil => simp [findRec]
    | cons tag rest ih =>
        cases tag with
        | arr =>
            have hne : (CompoundTag.obj = CompoundTag.arr) ↔ False := by decide
            simp only [List.mem_cons, hne, false_or]
            cases a with
            | none => simp only [List.filterMap_cons, nonBareSchemaOfTag, summaryArrSch]; exact ih
            | some it => simp only [List.filterMap_cons, nonBareSchemaOfTag, summaryArrSch, findRec]; exact ih
        | obj =>
            cases o with
            | none => simp [nonBareSchemaOfTag, summaryObjSch] at ih ⊢; exact ih
            | some ps req =>
                cases ps with
                | nil => simp [nonBareSchemaOfTag, summaryObjSch] at ih ⊢; exact ih
                | cons k v t => simp [nonBareSchemaOfTag, summaryObjSch, findRec]
  unfold summaryNonBare
  rw [hrec c]
  cases o with
  | none => simp
  | some ps req =>
      have hm : CompoundTag.obj ∈ c := by simp [hobj, ObjOpt.isSome]
      cases ps <;> simp [hm]

private theorem mem_bare_helper {α : Type} [DecidableEq α] (c : Bool) (x y : α) :
    y ∈ (if c then [x] else []) ↔ (c = true ∧ y = x) := by
  cases c <;> simp

private theorem mem_null_bareTypeList (n b : Bool) (num : Option NumKind) (st bo : Bool) :
    .null ∈ bareTypeList n b num st bo ↔ n = true := by
  unfold bareTypeList
  simp only [List.mem_append, mem_bare_helper]
  cases num with
  | none => simp
  | some k => cases k <;> simp

private theorem mem_boolean_bareTypeList (n b : Bool) (num : Option NumKind) (st bo : Bool) :
    .boolean ∈ bareTypeList n b num st bo ↔ b = true := by
  unfold bareTypeList
  simp only [List.mem_append, mem_bare_helper]
  cases num with
  | none => simp
  | some k => cases k <;> simp

private theorem mem_string_bareTypeList (n b : Bool) (num : Option NumKind) (st bo : Bool) :
    .string ∈ bareTypeList n b num st bo ↔ st = true := by
  unfold bareTypeList
  simp only [List.mem_append, mem_bare_helper]
  cases num with
  | none => simp
  | some k => cases k <;> simp

private theorem mem_object_bareTypeList (n b : Bool) (num : Option NumKind) (st bo : Bool) :
    .object ∈ bareTypeList n b num st bo ↔ bo = true := by
  unfold bareTypeList
  simp only [List.mem_append, mem_bare_helper]
  cases num with
  | none => simp
  | some k => cases k <;> simp

private theorem mem_integer_bareTypeList (n b : Bool) (num : Option NumKind) (st bo : Bool) :
    .integer ∈ bareTypeList n b num st bo ↔ num = some .int := by
  unfold bareTypeList
  simp only [List.mem_append, mem_bare_helper]
  cases num with
  | none => simp
  | some k => cases k <;> simp

private theorem mem_number_bareTypeList (n b : Bool) (num : Option NumKind) (st bo : Bool) :
    .number ∈ bareTypeList n b num st bo ↔ num = some .float := by
  unfold bareTypeList
  simp only [List.mem_append, mem_bare_helper]
  cases num with
  | none => simp
  | some k => cases k <;> simp

private theorem bareTypeList_inj {n1 b1 st1 bo1 n2 b2 st2 bo2 : Bool} {num1 num2 : Option NumKind}
    (h : bareTypeList n1 b1 num1 st1 bo1 = bareTypeList n2 b2 num2 st2 bo2) :
    n1 = n2 ∧ b1 = b2 ∧ num1 = num2 ∧ st1 = st2 ∧ bo1 = bo2 := by
  have hn : n1 = true ↔ n2 = true := by
    rw [← mem_null_bareTypeList n1 b1 num1 st1 bo1, ← mem_null_bareTypeList n2 b2 num2 st2 bo2, h]
  have hb : b1 = true ↔ b2 = true := by
    rw [← mem_boolean_bareTypeList n1 b1 num1 st1 bo1, ← mem_boolean_bareTypeList n2 b2 num2 st2 bo2, h]
  have hst : st1 = true ↔ st2 = true := by
    rw [← mem_string_bareTypeList n1 b1 num1 st1 bo1, ← mem_string_bareTypeList n2 b2 num2 st2 bo2, h]
  have hbo : bo1 = true ↔ bo2 = true := by
    rw [← mem_object_bareTypeList n1 b1 num1 st1 bo1, ← mem_object_bareTypeList n2 b2 num2 st2 bo2, h]
  have hi : num1 = some .int ↔ num2 = some .int := by
    rw [← mem_integer_bareTypeList n1 b1 num1 st1 bo1, ← mem_integer_bareTypeList n2 b2 num2 st2 bo2, h]
  have hf : num1 = some .float ↔ num2 = some .float := by
    rw [← mem_number_bareTypeList n1 b1 num1 st1 bo1, ← mem_number_bareTypeList n2 b2 num2 st2 bo2, h]
  refine ⟨Bool.eq_iff_iff.mpr hn, Bool.eq_iff_iff.mpr hb, ?_,
          Bool.eq_iff_iff.mpr hst, Bool.eq_iff_iff.mpr hbo⟩
  cases num1 with
  | none =>
      cases num2 with
      | none => rfl
      | some k2 => cases k2 <;> simp at hi hf
  | some k1 =>
      cases k1 with
      | int => exact (hi.mp rfl).symm
      | float => exact (hf.mp rfl).symm

private theorem toSchemaProps_keys (p : PropList) :
    p.toSchemaProps.keys = p.keys := by
  apply PropList.ind_len (P := fun q => q.toSchemaProps.keys = q.keys) _ _ p
  · rfl
  · intro k v t ih
    simp [PropList.toSchemaProps_cons, SchemaProps.keys, PropList.keys, ih]

private theorem summaryNormReq_inj {r1 r2 : List String}
    (h : summaryNormReq r1 = summaryNormReq r2) : r1 = r2 := by
  cases r1 <;> cases r2 <;> simp [summaryNormReq] at h ⊢
  exact h

private theorem req_nil_of_props_nil {r : List String} (hwf : ObjOpt.WF (.some .nil r)) :
    r = [] := by
  cases r with
  | nil => rfl
  | cons k ks =>
      have hk := hwf.2.2 k (by simp)
      simp [PropList.hasKey] at hk

private theorem toBaseSchema_eq_imp_semEqAux : ∀ (d : Nat) (s1 s2 : Summary),
    s1.depth ≤ d → s1.WF → s2.WF →
    s1.toBaseSchema = s2.toBaseSchema →
    Summary.SemEqAux d s1 s2 := by
  intro d
  induction d with
  | zero => intro s1 _ hd; have := s1.depth_pos; omega
  | succ d ih =>
      intro s1 s2 hd hw1 hw2 heq
      cases s1 with | mk n1 b1 num1 st1 a1 o1 c1 =>
      cases s2 with | mk n2 b2 num2 st2 a2 o2 c2 =>
      simp only [Summary.depth_mk] at hd
      simp only [Summary.WF] at hw1 hw2
      have hbare : bareTypeList n1 b1 num1 st1 (summaryBareObj o1) =
          bareTypeList n2 b2 num2 st2 (summaryBareObj o2) := by
        have := congrArg extractBare heq
        rwa [extractBare_toBaseSchema, extractBare_toBaseSchema] at this
      have hnb : summaryNonBare a1 o1 c1 = summaryNonBare a2 o2 c2 := by
        have := congrArg extractNonBare heq
        rwa [extractNonBare_toBaseSchema, extractNonBare_toBaseSchema] at this
      obtain ⟨hn, hb, hnum, hst, hbo⟩ := bareTypeList_inj hbare
      simp only [Summary.SemEqAux]
      refine ⟨hn, hb, hnum, hst, ?_, ?_⟩
      · have ha_eq : summaryArrSch a1 = summaryArrSch a2 := by
          have := congrArg findArr hnb
          rwa [findArr_summaryNonBare a1 o1 c1 hw1.2.1,
               findArr_summaryNonBare a2 o2 c2 hw2.2.1] at this
        cases a1 with
        | none =>
            cases a2 with
            | none => trivial
            | some i2 => simp [summaryArrSch] at ha_eq
        | some i1 =>
            cases a2 with
            | none => simp [summaryArrSch] at ha_eq
            | some i2 =>
                simp only [summaryArrSch, Option.some.injEq] at ha_eq
                exact ih i1 i2 (by simp only [ArrOpt.depth_some] at hd; omega)
                  hw1.2.2.2.1 hw2.2.2.2.1 ha_eq
      · have ho_eq : findRec (summaryNonBare a1 o1 c1) = findRec (summaryNonBare a2 o2 c2) :=
          congrArg findRec hnb
        rw [findRec_summaryNonBare a1 o1 c1 hw1.2.2.1,
            findRec_summaryNonBare a2 o2 c2 hw2.2.2.1] at ho_eq
        cases o1 with
        | none =>
            cases o2 with
            | none => trivial
            | some p2 r2 =>
                cases p2 with
                | nil => simp [summaryBareObj] at hbo
                | cons _ _ _ => simp at ho_eq
        | some p1 r1 =>
            cases p1 with
            | nil =>
                cases o2 with
                | none => simp [summaryBareObj] at hbo
                | some p2 r2 =>
                    cases p2 with
                    | nil =>
                        have hr1 := req_nil_of_props_nil hw1.2.2.2.2
                        have hr2 := req_nil_of_props_nil hw2.2.2.2.2
                        subst hr1; subst hr2
                        exact ⟨rfl, fun _ => rfl, fun _ _ _ hl1 _ => by simp [PropList.lookup] at hl1⟩
                    | cons _ _ _ => simp [summaryBareObj] at hbo
            | cons k1 v1 t1 =>
                cases o2 with
                | none => simp at ho_eq
                | some p2 r2 =>
                    cases p2 with
                    | nil => simp [summaryBareObj] at hbo
                    | cons k2 v2 t2 =>
                        simp only [Option.some.injEq, Prod.mk.injEq] at ho_eq
                        obtain ⟨hprops, hreq⟩ := ho_eq
                        refine ⟨summaryNormReq_inj hreq, ?_, ?_⟩
                        · intro k
                          have hkeys : (PropList.cons k1 v1 t1).keys = (PropList.cons k2 v2 t2).keys := by
                            have := congrArg SchemaProps.keys hprops
                            rwa [toSchemaProps_keys, toSchemaProps_keys] at this
                          apply Bool.eq_iff_iff.mpr
                          rw [PropList.hasKey_iff_mem_keys, PropList.hasKey_iff_mem_keys, hkeys]
                        · intro k w1 w2 hl1 hl2
                          have hval : w1.toBaseSchema = w2.toBaseSchema := by
                            have := congrArg (SchemaProps.lookup k) hprops
                            rw [PropList.lookup_toSchemaProps, PropList.lookup_toSchemaProps,
                                hl1, hl2] at this
                            simpa using this
                          exact ih w1 w2
                            (Nat.le_trans (PropList.depth_le_of_lookup hl1)
                              (by simp only [ObjOpt.depth_some] at hd; omega))
                            (hw1.2.2.2.2.1.lookup_wf hl1)
                            (hw2.2.2.2.2.1.lookup_wf hl2)
                            hval

theorem toBaseSchema_eq_imp_semEq {s1 s2 : Summary} (h1 : s1.WF) (h2 : s2.WF)
    (heq : s1.toBaseSchema = s2.toBaseSchema) : s1.SemEq s2 :=
  toBaseSchema_eq_imp_semEqAux (max s1.depth s2.depth) s1 s2 (Nat.le_max_left _ _) h1 h2 heq

/-! ## 2. Myhill-Nerode minimality of `Summary` (`summary_minimal`) -/

private theorem nodup_compound_cases {c : List CompoundTag} (h : c.Nodup) :
    c = [] ∨ c = [.obj] ∨ c = [.arr] ∨ c = [.obj, .arr] ∨ c = [.arr, .obj] := by
  match c with
  | [] => exact Or.inl rfl
  | [.obj] => exact Or.inr (Or.inl rfl)
  | [.arr] => exact Or.inr (Or.inr (Or.inl rfl))
  | [.obj, .arr] => exact Or.inr (Or.inr (Or.inr (Or.inl rfl)))
  | [.arr, .obj] => exact Or.inr (Or.inr (Or.inr (Or.inr rfl)))
  | .obj :: .obj :: _ => simp [List.nodup_cons, List.mem_cons] at h
  | .arr :: .arr :: _ => simp [List.nodup_cons, List.mem_cons] at h
  | .obj :: .arr :: x :: _ =>
      cases x <;> simp [List.nodup_cons, List.mem_cons] at h
  | .arr :: .obj :: x :: _ =>
      cases x <;> simp [List.nodup_cons, List.mem_cons] at h

private theorem nodup_compound_eq_or_swap {c1 c2 : List CompoundTag}
    (h1 : c1.Nodup) (h2 : c2.Nodup)
    (harr : CompoundTag.arr ∈ c1 ↔ CompoundTag.arr ∈ c2)
    (hobj : CompoundTag.obj ∈ c1 ↔ CompoundTag.obj ∈ c2)
    (hne : c1 ≠ c2) :
    (c1 = [.obj, .arr] ∧ c2 = [.arr, .obj]) ∨ (c1 = [.arr, .obj] ∧ c2 = [.obj, .arr]) := by
  rcases nodup_compound_cases h1 with rfl | rfl | rfl | rfl | rfl <;>
  rcases nodup_compound_cases h2 with rfl | rfl | rfl | rfl | rfl <;>
  first | exact absurd rfl hne | decide | (exfalso; revert harr hobj; decide)

private theorem propList_exists_lookup_ne {p1 p2 : PropList}
    (h1 : p1.NoDupKeys) (h2 : p2.NoDupKeys)
    (hkeys : p1.keys = p2.keys) (hne : p1 ≠ p2) :
    ∃ k, p1.lookup k ≠ p2.lookup k := by
  have hP : ∀ (q1 : PropList), q1.NoDupKeys → ∀ (q2 : PropList), q2.NoDupKeys →
      q1.keys = q2.keys → q1 ≠ q2 → ∃ k, q1.lookup k ≠ q2.lookup k := by
    apply PropList.ind_len
    · intro _ q2 _ hk hqne
      cases q2 with
      | nil => exact absurd rfl hqne
      | cons _ _ _ => simp [PropList.keys] at hk
    · intro k1 v1 t1 ih h1' q2 h2' hk hqne
      cases q2 with
      | nil => simp [PropList.keys] at hk
      | cons k2 v2 t2 =>
          simp only [PropList.keys, List.cons.injEq] at hk
          obtain ⟨hkeq, htkeys⟩ := hk
          subst hkeq
          by_cases hv : v1 = v2
          · subst hv
            have htne : t1 ≠ t2 := fun ht => by subst ht; exact hqne rfl
            obtain ⟨k, hkt⟩ := ih h1'.2 t2 h2'.2 htkeys htne
            refine ⟨k, ?_⟩
            by_cases hkk : k = k1
            · subst hkk
              rw [(PropList.lookup_none_iff_hasKey_false k t1).mpr h1'.1,
                  (PropList.lookup_none_iff_hasKey_false k t2).mpr h2'.1] at hkt
              exact absurd rfl hkt
            · simpa [PropList.lookup, beq_false_of_ne hkk] using hkt
          · refine ⟨k1, ?_⟩
            simp [PropList.lookup, hv]
  exact hP p1 h1 p2 h2 hkeys hne

private theorem wf_singletonNull : Summary.singletonNull.WF := by
  simp [Summary.singletonNull, Summary.WF, ArrOpt.WF, ObjOpt.WF, ArrOpt.isSome, ObjOpt.isSome]

private theorem wf_singletonArr {ui : Summary} (hui : ui.WF) :
    (Summary.singletonArr ui).WF := by
  refine ⟨by simp, ?_, ?_, hui, trivial⟩ <;>
    simp [ArrOpt.isSome, ObjOpt.isSome]

private theorem wf_singletonObj_one (k : String) {uv : Summary} (huv : uv.WF) :
    (Summary.singletonObj (.cons k uv .nil) []).WF := by
  refine ⟨by simp, ?_, ?_, trivial,
          ⟨⟨rfl, huv, trivial⟩, List.Pairwise.nil, fun _ h => nomatch h⟩⟩ <;>
    simp [ArrOpt.isSome, ObjOpt.isSome]

private theorem summary_minimal_aux : ∀ (d : Nat) (s1 s2 : Summary),
    s1.depth ≤ d → s1.WF → s2.WF → s1 ≠ s2 →
    ∃ u : Summary, u.WF ∧
      (Summary.combine s1 u).toBaseSchema ≠ (Summary.combine s2 u).toBaseSchema := by
  intro d
  induction d with
  | zero => intro s1 _ hd; have := s1.depth_pos; omega
  | succ d ih =>
      intro s1 s2 hd hw1 hw2 hne
      cases s1 with | mk n1 b1 num1 st1 a1 o1 c1 =>
      cases s2 with | mk n2 b2 num2 st2 a2 o2 c2 =>
      simp only [Summary.depth_mk] at hd
      simp only [Summary.WF] at hw1 hw2
      by_cases hsc : n1 = n2 ∧ b1 = b2 ∧ num1 = num2 ∧ st1 = st2
      · obtain ⟨hn, hb, hnum, hst⟩ := hsc
        subst hn; subst hb; subst hnum; subst hst
        by_cases ha : a1 = a2
        · subst ha
          by_cases ho : o1 = o2
          · subst ho
            -- Must differ in `compoundOrder` (one is `[.obj, .arr]`, the other `[.arr, .obj]`).
            have hcne : c1 ≠ c2 := fun hc => by subst hc; exact hne rfl
            have hswap := nodup_compound_eq_or_swap hw1.1 hw2.1
              (hw1.2.1.trans hw2.2.1.symm) (hw1.2.2.1.trans hw2.2.2.1.symm) hcne
            have hais : a1.isSome = true := by
              rcases hswap with ⟨h1c, _⟩ | ⟨h1c, _⟩ <;> exact hw1.2.1.mp (by rw [h1c]; simp)
            have hois : o1.isSome = true := by
              rcases hswap with ⟨h1c, _⟩ | ⟨h1c, _⟩ <;> exact hw1.2.2.1.mp (by rw [h1c]; simp)
            cases a1 with
            | none => simp [ArrOpt.isSome] at hais
            | some it =>
                cases o1 with
                | none => simp [ObjOpt.isSome] at hois
                | some p r =>
                    let u : Summary := Summary.singletonObj (.cons "k" .singletonNull .nil) []
                    refine ⟨u, wf_singletonObj_one "k" wf_singletonNull, ?_⟩
                    intro heq
                    have hnb := congrArg extractNonBare heq
                    simp only [u, Summary.singletonObj, Summary.combine_mk,
                      ArrOpt.combine_none_right, ObjOpt.combine_some,
                      PropList.merge_cons, PropList.merge_nil, reqInter_nil_right] at hnb
                    rw [extractNonBare_toBaseSchema, extractNonBare_toBaseSchema] at hnb
                    have hmerge1 : mergeKeys c1 [.obj] = c1 := by
                      rcases hswap with ⟨h1c, _⟩ | ⟨h1c, _⟩ <;> rw [h1c] <;> decide
                    have hmerge2 : mergeKeys c2 [.obj] = c2 := by
                      rcases hswap with ⟨_, h2c⟩ | ⟨_, h2c⟩ <;> rw [h2c] <;> decide
                    rw [hmerge1, hmerge2] at hnb
                    have hp_ne_nil : PropList.insertOrMerge "k" .singletonNull p ≠ .nil := by
                      intro hnil
                      have hk : (PropList.insertOrMerge "k" .singletonNull p).hasKey "k" = true := by
                        rw [PropList.hasKey_insertOrMerge]; simp
                      rw [hnil] at hk; simp [PropList.hasKey] at hk
                    cases hp : PropList.insertOrMerge "k" .singletonNull p with
                    | nil => exact absurd hp hp_ne_nil
                    | cons hk hv ht =>
                        rw [hp] at hnb
                        rcases hswap with ⟨h1c, h2c⟩ | ⟨h1c, h2c⟩ <;>
                          simp [h1c, h2c, summaryNonBare, nonBareSchemaOfTag,
                                summaryArrSch, summaryObjSch] at hnb
          · -- Differ in `obj`.
            cases o1 with
            | none =>
                cases o2 with
                | none => exact absurd rfl ho
                | some p2 r2 =>
                    refine ⟨.empty, Summary.wf_empty, ?_⟩
                    rw [Summary.combine_empty_right, Summary.combine_empty_right]
                    intro heq
                    have hbare := congrArg extractBare heq
                    rw [extractBare_toBaseSchema, extractBare_toBaseSchema] at hbare
                    have hbo := (bareTypeList_inj hbare).2.2.2.2
                    have hrec := congrArg (findRec ∘ extractNonBare) heq
                    simp only [Function.comp_apply, extractNonBare_toBaseSchema] at hrec
                    rw [findRec_summaryNonBare a1 .none c1 hw1.2.2.1,
                        findRec_summaryNonBare a1 (.some p2 r2) c2 hw2.2.2.1] at hrec
                    cases p2 with
                    | nil => simp [summaryBareObj] at hbo
                    | cons _ _ _ => simp at hrec
            | some p1 r1 =>
                cases o2 with
                | none =>
                    refine ⟨.empty, Summary.wf_empty, ?_⟩
                    rw [Summary.combine_empty_right, Summary.combine_empty_right]
                    intro heq
                    have hbare := congrArg extractBare heq
                    rw [extractBare_toBaseSchema, extractBare_toBaseSchema] at hbare
                    have hbo := (bareTypeList_inj hbare).2.2.2.2
                    have hrec := congrArg (findRec ∘ extractNonBare) heq
                    simp only [Function.comp_apply, extractNonBare_toBaseSchema] at hrec
                    rw [findRec_summaryNonBare a1 (.some p1 r1) c1 hw1.2.2.1,
                        findRec_summaryNonBare a1 .none c2 hw2.2.2.1] at hrec
                    cases p1 with
                    | nil => simp [summaryBareObj] at hbo
                    | cons _ _ _ => simp at hrec
                | some p2 r2 =>
                    by_cases hr : r1 = r2
                    · subst hr
                      by_cases hk : p1.keys = p2.keys
                      · -- Same `req` and same `keys`, so some key maps to distinct summaries.
                        have hpne : p1 ≠ p2 := fun hp => by subst hp; exact ho rfl
                        obtain ⟨k, hlk_ne⟩ := propList_exists_lookup_ne
                          hw1.2.2.2.2.1.noDupKeys hw2.2.2.2.2.1.noDupKeys hk hpne
                        have hhk : p1.hasKey k = p2.hasKey k :=
                          Bool.eq_iff_iff.mpr (by
                            rw [PropList.hasKey_iff_mem_keys, PropList.hasKey_iff_mem_keys, hk])
                        cases l1 : p1.lookup k with
                        | none =>
                            cases l2 : p2.lookup k with
                            | none => exact absurd (l1.trans l2.symm) hlk_ne
                            | some v2 =>
                                have hf := (PropList.lookup_none_iff_hasKey_false k p1).mp l1
                                rw [hhk, PropList.lookup_some_hasKey l2] at hf; cases hf
                        | some v1 =>
                            cases l2 : p2.lookup k with
                            | none =>
                                have hf := (PropList.lookup_none_iff_hasKey_false k p2).mp l2
                                rw [← hhk, PropList.lookup_some_hasKey l1] at hf; cases hf
                            | some v2 =>
                                have hvne : v1 ≠ v2 := fun hv => by
                                  subst hv; exact hlk_ne (l1.trans l2.symm)
                                have hv1_d : v1.depth ≤ d :=
                                  Nat.le_trans (PropList.depth_le_of_lookup l1)
                                    (by simp only [ObjOpt.depth_some] at hd; omega)
                                obtain ⟨uv, huv_wf, huv_sep⟩ :=
                                  ih v1 v2 hv1_d (hw1.2.2.2.2.1.lookup_wf l1)
                                    (hw2.2.2.2.2.1.lookup_wf l2) hvne
                                let u : Summary := Summary.singletonObj (.cons k uv .nil) []
                                refine ⟨u, wf_singletonObj_one k huv_wf, ?_⟩
                                intro heq
                                have hrec := congrArg (findRec ∘ extractNonBare) heq
                                simp only [Function.comp_apply, u, Summary.singletonObj,
                                  Summary.combine_mk, ArrOpt.combine_none_right, ObjOpt.combine_some,
                                  PropList.merge_cons, PropList.merge_nil, reqInter_nil_right,
                                  extractNonBare_toBaseSchema] at hrec
                                have hobj1 : .obj ∈ mergeKeys c1 [.obj] ↔
                                    (ObjOpt.some (PropList.insertOrMerge k uv p1) []).isSome = true := by
                                  rw [mem_mergeKeys]; simp [ObjOpt.isSome]
                                have hobj2 : .obj ∈ mergeKeys c2 [.obj] ↔
                                    (ObjOpt.some (PropList.insertOrMerge k uv p2) []).isSome = true := by
                                  rw [mem_mergeKeys]; simp [ObjOpt.isSome]
                                rw [findRec_summaryNonBare _ _ _ hobj1,
                                    findRec_summaryNonBare _ _ _ hobj2] at hrec
                                have hp1_ne : PropList.insertOrMerge k uv p1 ≠ .nil := by
                                  intro hnil
                                  have hhk' : (PropList.insertOrMerge k uv p1).hasKey k = true := by
                                    rw [PropList.hasKey_insertOrMerge]; simp
                                  rw [hnil] at hhk'; simp [PropList.hasKey] at hhk'
                                have hp2_ne : PropList.insertOrMerge k uv p2 ≠ .nil := by
                                  intro hnil
                                  have hhk' : (PropList.insertOrMerge k uv p2).hasKey k = true := by
                                    rw [PropList.hasKey_insertOrMerge]; simp
                                  rw [hnil] at hhk'; simp [PropList.hasKey] at hhk'
                                cases hp1 : PropList.insertOrMerge k uv p1 with
                                | nil => exact absurd hp1 hp1_ne
                                | cons a1k a1v a1t =>
                                    cases hp2 : PropList.insertOrMerge k uv p2 with
                                    | nil => exact absurd hp2 hp2_ne
                                    | cons a2k a2v a2t =>
                                        rw [hp1, hp2] at hrec
                                        simp only [Option.some.injEq, Prod.mk.injEq] at hrec
                                        have hl_eq := congrArg (SchemaProps.lookup k) hrec.1
                                        rw [PropList.lookup_toSchemaProps,
                                            PropList.lookup_toSchemaProps,
                                            ← hp1, ← hp2,
                                            PropList.lookup_insertOrMerge_eq,
                                            PropList.lookup_insertOrMerge_eq,
                                            l1, l2] at hl_eq
                                        exact huv_sep (by simpa using hl_eq)
                      · -- Differing `keys` (order or membership): separated by `empty`.
                        refine ⟨.empty, Summary.wf_empty, ?_⟩
                        rw [Summary.combine_empty_right, Summary.combine_empty_right]
                        intro heq
                        have hbare := congrArg extractBare heq
                        rw [extractBare_toBaseSchema, extractBare_toBaseSchema] at hbare
                        have hbo := (bareTypeList_inj hbare).2.2.2.2
                        have hrec := congrArg (findRec ∘ extractNonBare) heq
                        simp only [Function.comp_apply, extractNonBare_toBaseSchema] at hrec
                        rw [findRec_summaryNonBare a1 (.some p1 r1) c1 hw1.2.2.1,
                            findRec_summaryNonBare a1 (.some p2 r1) c2 hw2.2.2.1] at hrec
                        cases p1 with
                        | nil =>
                            cases p2 with
                            | nil => exact hk rfl
                            | cons _ _ _ => simp [summaryBareObj] at hbo
                        | cons _ _ _ =>
                            cases p2 with
                            | nil => simp [summaryBareObj] at hbo
                            | cons _ _ _ =>
                                simp only [Option.some.injEq, Prod.mk.injEq] at hrec
                                have := congrArg SchemaProps.keys hrec.1
                                rw [toSchemaProps_keys, toSchemaProps_keys] at this
                                exact hk this
                    · -- Differing `req`: separated by `empty` (by `WF`, `props = .nil → req = []`).
                      refine ⟨.empty, Summary.wf_empty, ?_⟩
                      rw [Summary.combine_empty_right, Summary.combine_empty_right]
                      intro heq
                      have hbare := congrArg extractBare heq
                      rw [extractBare_toBaseSchema, extractBare_toBaseSchema] at hbare
                      have hbo := (bareTypeList_inj hbare).2.2.2.2
                      have hrec := congrArg (findRec ∘ extractNonBare) heq
                      simp only [Function.comp_apply, extractNonBare_toBaseSchema] at hrec
                      rw [findRec_summaryNonBare a1 (.some p1 r1) c1 hw1.2.2.1,
                          findRec_summaryNonBare a1 (.some p2 r2) c2 hw2.2.2.1] at hrec
                      cases p1 with
                      | nil =>
                          cases p2 with
                          | nil =>
                              exact hr ((req_nil_of_props_nil hw1.2.2.2.2).trans
                                (req_nil_of_props_nil hw2.2.2.2.2).symm)
                          | cons _ _ _ => simp [summaryBareObj] at hbo
                      | cons _ _ _ =>
                          cases p2 with
                          | nil => simp [summaryBareObj] at hbo
                          | cons _ _ _ =>
                              simp only [Option.some.injEq, Prod.mk.injEq] at hrec
                              exact hr (summaryNormReq_inj hrec.2)
        · -- Differ in `arr`.
          cases a1 with
          | none =>
              cases a2 with
              | none => exact absurd rfl ha
              | some i2 =>
                  refine ⟨.empty, Summary.wf_empty, ?_⟩
                  rw [Summary.combine_empty_right, Summary.combine_empty_right]
                  intro heq
                  have harr := congrArg (findArr ∘ extractNonBare) heq
                  simp only [Function.comp_apply, extractNonBare_toBaseSchema] at harr
                  rw [findArr_summaryNonBare .none o1 c1 hw1.2.1,
                      findArr_summaryNonBare (.some i2) o2 c2 hw2.2.1] at harr
                  simp [summaryArrSch] at harr
          | some i1 =>
              cases a2 with
              | none =>
                  refine ⟨.empty, Summary.wf_empty, ?_⟩
                  rw [Summary.combine_empty_right, Summary.combine_empty_right]
                  intro heq
                  have harr := congrArg (findArr ∘ extractNonBare) heq
                  simp only [Function.comp_apply, extractNonBare_toBaseSchema] at harr
                  rw [findArr_summaryNonBare (.some i1) o1 c1 hw1.2.1,
                      findArr_summaryNonBare .none o2 c2 hw2.2.1] at harr
                  simp [summaryArrSch] at harr
              | some i2 =>
                  have hine : i1 ≠ i2 := fun hi => by subst hi; exact ha rfl
                  obtain ⟨ui, hui_wf, hui_sep⟩ :=
                    ih i1 i2 (by simp only [ArrOpt.depth_some] at hd; omega)
                      hw1.2.2.2.1 hw2.2.2.2.1 hine
                  let u : Summary := Summary.singletonArr ui
                  refine ⟨u, wf_singletonArr hui_wf, ?_⟩
                  intro heq
                  have harr := congrArg (findArr ∘ extractNonBare) heq
                  simp only [Function.comp_apply, u, Summary.singletonArr, Summary.combine_mk,
                    ArrOpt.combine_some, ObjOpt.combine_none_right,
                    extractNonBare_toBaseSchema] at harr
                  have ha1' : .arr ∈ mergeKeys c1 [.arr] ↔
                      (ArrOpt.some (Summary.combine i1 ui)).isSome = true := by
                    rw [mem_mergeKeys]; simp [ArrOpt.isSome]
                  have ha2' : .arr ∈ mergeKeys c2 [.arr] ↔
                      (ArrOpt.some (Summary.combine i2 ui)).isSome = true := by
                    rw [mem_mergeKeys]; simp [ArrOpt.isSome]
                  rw [findArr_summaryNonBare _ _ _ ha1',
                      findArr_summaryNonBare _ _ _ ha2'] at harr
                  simp only [summaryArrSch, Option.some.injEq] at harr
                  exact hui_sep harr
      · -- Differ in scalar flags / `seenNum`: separated immediately by `Summary.empty`.
        refine ⟨.empty, Summary.wf_empty, ?_⟩
        rw [Summary.combine_empty_right, Summary.combine_empty_right]
        intro heq
        have hbare := congrArg extractBare heq
        rw [extractBare_toBaseSchema, extractBare_toBaseSchema] at hbare
        obtain ⟨hn, hb, hnum, hst, _⟩ := bareTypeList_inj hbare
        exact hsc ⟨hn, hb, hnum, hst⟩

/-- **Myhill-Nerode minimality of `Summary`:** distinct well-formed summaries are separated by
    merging with some well-formed suffix summary and observing `toBaseSchema`. -/
theorem summary_minimal {s1 s2 : Summary} (h1 : s1.WF) (h2 : s2.WF) (hne : s1 ≠ s2) :
    ∃ u : Summary, u.WF ∧
      (Summary.combine s1 u).toBaseSchema ≠ (Summary.combine s2 u).toBaseSchema :=
  summary_minimal_aux s1.depth s1 s2 (Nat.le_refl _) h1 h2 hne

/-! ## 3. Canonical `SemEq`-quotient minimality (`sem_minimal`) -/

private theorem hasKey_insertSortedProp (k x : String) (v : Summary) (p : PropList) :
    (PropList.insertSortedProp k v p).hasKey x = ((x == k) || p.hasKey x) := by
  apply PropList.ind_len
    (P := fun q => (PropList.insertSortedProp k v q).hasKey x = ((x == k) || q.hasKey x)) _ _ p
  · simp [PropList.insertSortedProp, PropList.hasKey]
  · intro k' v' t ih
    unfold PropList.insertSortedProp
    split
    · simp [PropList.hasKey]
    · split
      · rename_i heq; subst heq; simp only [PropList.hasKey]; cases (x == k) <;> simp
      · simp only [PropList.hasKey, ih]
        cases (x == k') <;> cases (x == k) <;> simp

private theorem canonicalize_hasKey (k : String) (p : PropList) :
    p.canonicalize.hasKey k = p.hasKey k := by
  apply PropList.ind_len (P := fun q => q.canonicalize.hasKey k = q.hasKey k) _ _ p
  · rfl
  · intro k' v' t ih
    rw [PropList.canonicalize_cons, hasKey_insertSortedProp, ih, PropList.hasKey]

private theorem noDupKeys_insertSortedProp {k : String} (v : Summary) {p : PropList}
    (hf : p.hasKey k = false) (h : p.NoDupKeys) :
    (PropList.insertSortedProp k v p).NoDupKeys := by
  have hP : ∀ q : PropList, q.hasKey k = false → q.NoDupKeys →
      (PropList.insertSortedProp k v q).NoDupKeys := by
    apply PropList.ind_len
    · intro _ _; exact ⟨rfl, trivial⟩
    · intro k' v' t ih hfq hq
      simp only [PropList.hasKey, Bool.or_eq_false_iff] at hfq
      have hne : k ≠ k' := fun heq => by subst heq; simp at hfq
      rw [PropList.insertSortedProp]
      by_cases hlt : strLt k k'
      · simp only [hlt, ↓reduceIte]
        exact ⟨by simp [PropList.hasKey, hfq.1, hfq.2], hq⟩
      · simp only [hlt, hne, ↓reduceIte]
        refine ⟨?_, ih hfq.2 hq.2⟩
        rw [hasKey_insertSortedProp, hq.1, Bool.or_false]
        exact beq_false_of_ne hne.symm
  exact hP p hf h

private theorem lookup_insertSortedProp_of_not_hasKey {k : String} (v : Summary) {p : PropList}
    (hf : p.hasKey k = false) (x : String) :
    (PropList.insertSortedProp k v p).lookup x = if x == k then some v else p.lookup x := by
  have hP : ∀ q : PropList, q.hasKey k = false →
      (PropList.insertSortedProp k v q).lookup x = if x == k then some v else q.lookup x := by
    apply PropList.ind_len
    · intro _; simp [PropList.insertSortedProp, PropList.lookup]
    · intro k' v' t ih hq
      simp only [PropList.hasKey, Bool.or_eq_false_iff] at hq
      have hne : k ≠ k' := fun heq => by subst heq; simp at hq
      rw [PropList.insertSortedProp]
      by_cases hlt : strLt k k'
      · simp only [hlt, ↓reduceIte, PropList.lookup]
      · simp only [hlt, hne, ↓reduceIte, PropList.lookup, ih hq.2]
        by_cases hxk' : x = k'
        · subst hxk'; simp [beq_false_of_ne hne.symm]
        · simp [beq_false_of_ne hxk']
  exact hP p hf

private theorem canonicalize_noDupKeys {p : PropList} (hnd : p.NoDupKeys) :
    p.canonicalize.NoDupKeys := by
  have hP : ∀ q : PropList, q.NoDupKeys → q.canonicalize.NoDupKeys := by
    apply PropList.ind_len
    · intro _; trivial
    · intro k v t ih hq
      rw [PropList.canonicalize_cons]
      have hft : t.canonicalize.hasKey k = false := by rw [canonicalize_hasKey]; exact hq.1
      exact noDupKeys_insertSortedProp v.canonicalize hft (ih hq.2)
  exact hP p hnd

private theorem canonicalize_lookup {p : PropList} (hnd : p.NoDupKeys) (k : String) :
    p.canonicalize.lookup k = (p.lookup k).map Summary.canonicalize := by
  have hP : ∀ q : PropList, q.NoDupKeys →
      q.canonicalize.lookup k = (q.lookup k).map Summary.canonicalize := by
    apply PropList.ind_len
    · intro _; rfl
    · intro k' v' t ih hq
      have hft : t.canonicalize.hasKey k' = false := by rw [canonicalize_hasKey]; exact hq.1
      rw [PropList.canonicalize_cons, lookup_insertSortedProp_of_not_hasKey _ hft, ih hq.2]
      simp only [PropList.lookup]
      by_cases hk : k == k' <;> simp [hk]
  exact hP p hnd

theorem canonicalize_wf {s : Summary} (hwf : s.WF) : s.canonicalize.WF := by
  have h : ∀ (d : Nat) (x : Summary), x.depth ≤ d → x.WF → x.canonicalize.WF := by
    intro d
    induction d with
    | zero => intro x hd; have := x.depth_pos; omega
    | succ d ih =>
        intro x hd hx
        cases x with | mk n b num st a o c =>
        simp only [Summary.depth_mk] at hd
        simp only [Summary.WF] at hx
        simp only [Summary.canonicalize_mk, Summary.WF]
        refine ⟨?_, ?_, ?_, ?_, ?_⟩
        · cases a.canonicalize.isSome <;> cases o.canonicalize.isSome <;> simp
        · cases a.canonicalize.isSome <;> cases o.canonicalize.isSome <;> simp
        · cases a.canonicalize.isSome <;> cases o.canonicalize.isSome <;> simp
        · cases a with
          | none => trivial
          | some it =>
              exact ih it (by simp only [ArrOpt.depth_some] at hd; omega) hx.2.2.2.1
        · cases o with
          | none => trivial
          | some p r =>
              simp only [ObjOpt.canonicalize_some, ObjOpt.WF]
              have hnd := hx.2.2.2.2.1.noDupKeys
              refine ⟨?_, hx.2.2.2.2.2.1, ?_⟩
              · apply PropList.wf_of_noDup_lookup (canonicalize_noDupKeys hnd)
                intro k v hl
                rw [canonicalize_lookup hnd k] at hl
                cases l0 : p.lookup k with
                | none => simp [l0] at hl
                | some v0 =>
                    simp only [l0, Option.map_some, Option.some.injEq] at hl
                    subst hl
                    exact ih v0
                      (Nat.le_trans (PropList.depth_le_of_lookup l0)
                        (by simp only [ObjOpt.depth_some] at hd; omega))
                      (hx.2.2.2.2.1.lookup_wf l0)
              · intro k hk
                rw [canonicalize_hasKey]
                exact hx.2.2.2.2.2.2 k hk
  exact h s.depth s (Nat.le_refl _) hwf

theorem semEq_canonicalize {s : Summary} (hwf : s.WF) : s.SemEq s.canonicalize := by
  have h : ∀ (d : Nat) (x : Summary), x.depth ≤ d → x.WF →
      Summary.SemEqAux d x x.canonicalize := by
    intro d
    induction d with
    | zero => intro x hd; have := x.depth_pos; omega
    | succ d ih =>
        intro x hd hx
        cases x with | mk n b num st a o c =>
        simp only [Summary.depth_mk] at hd
        simp only [Summary.WF] at hx
        simp only [Summary.canonicalize_mk, Summary.SemEqAux]
        refine ⟨trivial, trivial, trivial, trivial, ?_, ?_⟩
        · cases a with
          | none => trivial
          | some it =>
              exact ih it (by simp only [ArrOpt.depth_some] at hd; omega) hx.2.2.2.1
        · cases o with
          | none => trivial
          | some p r =>
              have hnd := hx.2.2.2.2.1.noDupKeys
              refine ⟨rfl, fun k => (canonicalize_hasKey k p).symm, fun k v1 v2 hl1 hl2 => ?_⟩
              rw [canonicalize_lookup hnd k, hl1] at hl2
              simp only [Option.map_some, Option.some.injEq] at hl2
              subst hl2
              exact ih v1
                (Nat.le_trans (PropList.depth_le_of_lookup hl1)
                  (by simp only [ObjOpt.depth_some] at hd; omega))
                (hx.2.2.2.2.1.lookup_wf hl1)
  exact h (max s.depth s.canonicalize.depth) s (Nat.le_max_left _ _) hwf

/-- **`SemEq`-quotient minimality:** semantically inequivalent well-formed summaries produce
    distinct canonical base schemas. -/
theorem sem_minimal {s1 s2 : Summary} (h1 : s1.WF) (h2 : s2.WF) (hne : ¬ s1.SemEq s2) :
    s1.canonicalize.toBaseSchema ≠ s2.canonicalize.toBaseSchema := by
  intro heq
  have hc : s1.canonicalize.SemEq s2.canonicalize :=
    toBaseSchema_eq_imp_semEq (canonicalize_wf h1) (canonicalize_wf h2) heq
  exact hne (Summary.semEq_trans (semEq_canonicalize h1)
    (Summary.semEq_trans hc (Summary.semEq_symm (semEq_canonicalize h2))))

/-! ## 4. Six concrete compression impossibility lower bounds -/

/-- `{"a":1}` and `{"b":1}` both have key cardinality 1, yet diverge when merged with `{"a":1}`
    (`required` `["a"]` vs `[]`). -/
theorem lb_cannot_compress_keys_to_cardinality :
    let dA := JVal.obj (.cons "a" (.int 1) .nil)
    let dB := JVal.obj (.cons "b" (.int 1) .nil)
    let sA := Summary.ofVal dA
    let sB := Summary.ofVal dB
    sA.WF ∧ sB.WF ∧
    (match sA.obj, sB.obj with
     | .some pA _, .some pB _ => pA.keys.length = 1 ∧ pB.keys.length = 1
     | _, _ => False) ∧
    (Summary.combine sA sA).toBaseSchema ≠ (Summary.combine sB sA).toBaseSchema := by
  refine ⟨Summary.wf_ofVal_all _, Summary.wf_ofVal_all _,
    by simp [Summary.ofVal, Summary.singletonObj, Summary.obj, PropList.keys], ?_⟩
  simp only [Summary.ofVal_obj, Summary.ofFieldList_cons, Summary.ofFieldList_nil,
    Summary.ofVal_int, Summary.singletonObj, Summary.singletonNum, Summary.combine_mk,
    PropList.insertOrMerge_nil, PropList.insertOrMerge_cons, PropList.merge_cons,
    PropList.merge_nil, ObjOpt.combine_some, ObjOpt.combine_none_left,
    ArrOpt.combine_none_right, optNumJoin, NumKind.join, Summary.toBaseSchema_eq]
  decide

/-- Two well-formed summaries with identical property maps `{"a": int, "b": int}` and identical
    required count `1` (`req = ["a"]` vs `req = ["b"]`) diverge when merged with `{"a":1}`. -/
theorem lb_cannot_compress_required_to_count :
    let pAB : PropList :=
      .cons "a" (.singletonNum .int) (.cons "b" (.singletonNum .int) .nil)
    let s1 : Summary := .singletonObj pAB ["a"]
    let s2 : Summary := .singletonObj pAB ["b"]
    let u : Summary := Summary.ofVal (.obj (.cons "a" (.int 1) .nil))
    s1.WF ∧ s2.WF ∧ u.WF ∧
    (Summary.combine s1 u).toBaseSchema ≠ (Summary.combine s2 u).toBaseSchema := by
  have hwf_int : (Summary.singletonNum .int).WF := by
    simp [Summary.singletonNum, Summary.WF, ArrOpt.WF, ObjOpt.WF, ArrOpt.isSome, ObjOpt.isSome]
  have hwf_pAB :
      PropList.WF (.cons "a" (.singletonNum .int) (.cons "b" (.singletonNum .int) .nil)) :=
    ⟨by simp [PropList.hasKey], hwf_int, ⟨by simp [PropList.hasKey], hwf_int, trivial⟩⟩
  refine ⟨?_, ?_, Summary.wf_ofVal_all _, ?_⟩
  · refine ⟨by simp, by simp [ArrOpt.isSome], by simp [ObjOpt.isSome], trivial,
            ⟨hwf_pAB, List.pairwise_singleton _ _, fun k hk => by simp at hk; subst hk; simp [PropList.hasKey]⟩⟩
  · refine ⟨by simp, by simp [ArrOpt.isSome], by simp [ObjOpt.isSome], trivial,
            ⟨hwf_pAB, List.pairwise_singleton _ _, fun k hk => by simp at hk; subst hk; simp [PropList.hasKey]⟩⟩
  · simp only [Summary.ofVal_obj, Summary.ofFieldList_cons, Summary.ofFieldList_nil,
      Summary.ofVal_int, Summary.singletonObj, Summary.singletonNum, Summary.combine_mk,
      PropList.insertOrMerge_nil, PropList.insertOrMerge_cons, PropList.merge_cons,
      PropList.merge_nil, ObjOpt.combine_some, ObjOpt.combine_none_left,
      ArrOpt.combine_none_right, optNumJoin, NumKind.join, Summary.toBaseSchema_eq]
    decide

/-- `[{"a":1},{"b":1}]` and `[{"b":1},{"a":1}]` are semantically equivalent (`Summary.SemEq`),
    yet produce distinct exact `toBaseSchema` outputs due to property key ordering. -/
theorem lb_cannot_drop_key_order_for_exact_output :
    let dA := JVal.obj (.cons "a" (.int 1) .nil)
    let dB := JVal.obj (.cons "b" (.int 1) .nil)
    (Summary.fold [dA, dB]).SemEq (Summary.fold [dB, dA]) ∧
    (Summary.fold [dA, dB]).toBaseSchema ≠ (Summary.fold [dB, dA]).toBaseSchema := by
  refine ⟨Summary.fold_perm_semEq (List.Perm.swap _ _ _), ?_⟩
  simp only [Summary.fold, List.foldl_cons, List.foldl_nil, Summary.combine_empty_left,
    Summary.ofVal_obj, Summary.ofFieldList_cons, Summary.ofFieldList_nil,
    Summary.ofVal_int, Summary.singletonObj, Summary.singletonNum, Summary.combine_mk,
    PropList.insertOrMerge_nil, PropList.insertOrMerge_cons, PropList.merge_cons,
    PropList.merge_nil, ObjOpt.combine_some, ArrOpt.combine_none_right,
    optNumJoin_none_right, Summary.toBaseSchema_eq]
  decide

/-- `Summary.empty` (no object seen) and `Summary.ofVal (.obj .nil)` (empty object `{}` seen)
    diverge when merged with `{"a":1}` (`required` `["a"]` vs `[]`). -/
theorem lb_cannot_conflate_empty_obj_and_no_obj :
    let sNoObj : Summary := .empty
    let sEmptyObj : Summary := Summary.ofVal (.obj .nil)
    let u : Summary := Summary.ofVal (.obj (.cons "a" (.int 1) .nil))
    sNoObj.WF ∧ sEmptyObj.WF ∧ u.WF ∧
    (Summary.combine sNoObj u).toBaseSchema ≠ (Summary.combine sEmptyObj u).toBaseSchema := by
  refine ⟨Summary.wf_empty, Summary.wf_ofVal_all _, Summary.wf_ofVal_all _, ?_⟩
  simp only [Summary.combine_empty_left, Summary.ofVal_obj, Summary.ofFieldList_cons,
    Summary.ofFieldList_nil, Summary.ofVal_int, Summary.singletonObj, Summary.singletonNum,
    Summary.combine_mk, PropList.insertOrMerge_nil, PropList.merge_cons, PropList.merge_nil,
    ObjOpt.combine_some, ArrOpt.combine_none_right, optNumJoin_none_right,
    Summary.toBaseSchema_eq]
  decide

/-- Absent field vs explicit `null`: `[{"a":1},{"a":1,"b":1}]` yields optional `integer`,
    while `[{"a":1,"b":null},{"a":1,"b":1}]` yields required `["integer","null"]`. -/
theorem lb_cannot_conflate_absent_and_null :
    let docsAbs : List JVal :=
      [JVal.obj (.cons "a" (.int 1) .nil),
       JVal.obj (.cons "a" (.int 1) (.cons "b" (.int 1) .nil))]
    let docsNull : List JVal :=
      [JVal.obj (.cons "a" (.int 1) (.cons "b" .null .nil)),
       JVal.obj (.cons "a" (.int 1) (.cons "b" (.int 1) .nil))]
    (Summary.fold docsAbs).toBaseSchema ≠ (Summary.fold docsNull).toBaseSchema := by
  simp only [Summary.fold, List.foldl_cons, List.foldl_nil, Summary.combine_empty_left,
    Summary.ofVal_obj, Summary.ofFieldList_cons, Summary.ofFieldList_nil,
    Summary.ofVal_int, Summary.ofVal_null, Summary.singletonObj, Summary.singletonNum,
    Summary.singletonNull, Summary.combine_mk, PropList.insertOrMerge_nil,
    PropList.insertOrMerge_cons, ObjOpt.combine_some, ObjOpt.combine_none_left,
    ArrOpt.combine_none_right, optNumJoin, NumKind.join, beq_iff_eq, String.reduceEq,
    ↓reduceIte, PropList.merge_cons, PropList.merge_nil, Summary.toBaseSchema_eq]
  decide

/-! ### Unfolding helpers for well-founded `Ref.rewriteObjectsAux` -/

private theorem rewriteProps_nil (f : Nat) (cfg : Config) :
    Ref.rewriteProps f cfg .nil = .nil := by
  rw [Ref.rewriteProps]

private theorem rewriteProps_cons (f : Nat) (cfg : Config)
    (k : String) (v : JSchema) (t : SchemaProps) :
    Ref.rewriteProps f cfg (.cons k v t) =
      .cons k (Ref.rewriteObjectsAux f cfg (some k) false v) (Ref.rewriteProps f cfg t) := by
  rw [Ref.rewriteProps]

private theorem rewriteObjects_typeOnly (f : Nat) (cfg : Config)
    (fn : Option String) (isRoot : Bool) (ts : List TypeAtom)
    (hnoF : cfg.forceFieldTypes = []) (hnoS : cfg.forceScalarPromotion = []) :
    Ref.rewriteObjectsAux (f + 1) cfg fn isRoot (.typeOnly ts) = .typeOnly ts := by
  rw [Ref.rewriteObjectsAux.eq_def]
  cases fn with
  | none => simp
  | some name => simp [Config.lookupForce, Config.isForcedScalar, hnoF, hnoS]

private theorem rewriteProps_all_typeOnly (f : Nat) (cfg : Config)
    (hnoF : cfg.forceFieldTypes = []) (hnoS : cfg.forceScalarPromotion = [])
    (k : String) (ts : List TypeAtom) (t : SchemaProps) :
    Ref.rewriteProps (f + 1) cfg (.cons k (.typeOnly ts) t) =
      .cons k (.typeOnly ts) (Ref.rewriteProps (f + 1) cfg t) := by
  rw [rewriteProps_cons, rewriteObjects_typeOnly f cfg (some k) false ts hnoF hnoS]

private theorem any_parent_false (cfg : Config) (h : cfg.forceParentFieldTypes = [])
    (xs : List (String × JSchema)) :
    xs.any (fun (k, _) => cfg.lookupForceParent k == some ForceKind.record) = false := by
  induction xs <;> simp [Config.lookupForceParent, *]

private theorem any_scalar_false (cfg : Config) (h : cfg.forceScalarPromotion = [])
    (xs : List (String × JSchema)) :
    xs.any (fun (k, _) => cfg.isForcedScalar k) = false := by
  induction xs <;> simp [Config.isForcedScalar, *]

private theorem rewriteObjects_record_cons_map (f : Nat) (cfg : Config)
    (isRoot nb : Bool) (k0 : String) (v0 : JSchema) (t0 : SchemaProps)
    (req : Option (List String)) (kw : List String) (uv : JSchema)
    (hnoP : cfg.forceParentFieldTypes = [])
    (hnoS : cfg.forceScalarPromotion = [])
    (hmay : (decide ((SchemaProps.cons k0 v0 t0).toList.length ≥ cfg.mapThreshold) &&
             !(isRoot && cfg.noRootMap)) = true)
    (hid : Ref.identicalRecordValues (SchemaProps.cons k0 v0 t0).toList = none)
    (hfew : (match cfg.mapMaxRequiredKeys with
              | none => true
              | some maxR =>
                  decide ((match req with | none => 0 | some rs => rs.length) ≤ maxR)) = true)
    (huniv : Ref.unifiedValues cfg none (SchemaProps.cons k0 v0 t0).toList = some uv) :
    Ref.rewriteObjectsAux (f + 1) cfg none isRoot (.record nb (.some (.cons k0 v0 t0)) req kw) =
      .map false (Ref.rewriteObjectsAux f cfg none false uv) defaultMapKwOrder := by
  rw [Ref.rewriteObjectsAux.eq_def]
  simp only [Option.bind_none, Option.isSome_none, Bool.false_and,
    Bool.or_false, any_parent_false cfg hnoP, any_scalar_false cfg hnoS,
    Bool.false_eq_true, ↓reduceIte]
  rw [hmay, hid]
  simp only [↓reduceIte, Bool.true_and]
  cases hmr : cfg.mapMaxRequiredKeys with
  | none =>
      simp only [↓reduceIte, huniv]
  | some maxR =>
      rw [hmr] at hfew
      cases req <;> simp_all

private theorem rewriteObjects_record_cons_keep (f : Nat) (cfg : Config)
    (isRoot nb : Bool) (k0 : String) (v0 : JSchema) (t0 : SchemaProps)
    (req : Option (List String)) (kw : List String)
    (hnoP : cfg.forceParentFieldTypes = [])
    (hnoS : cfg.forceScalarPromotion = [])
    (hid : Ref.identicalRecordValues (SchemaProps.cons k0 v0 t0).toList = none)
    (hskip : (decide ((SchemaProps.cons k0 v0 t0).toList.length ≥ cfg.mapThreshold) &&
              !(isRoot && cfg.noRootMap)) = false ∨
             (match cfg.mapMaxRequiredKeys with
              | none => true
              | some maxR =>
                  decide ((match req with | none => 0 | some rs => rs.length) ≤ maxR)) = false ∨
             Ref.unifiedValues cfg none (SchemaProps.cons k0 v0 t0).toList = none) :
    Ref.rewriteObjectsAux (f + 1) cfg none isRoot (.record nb (.some (.cons k0 v0 t0)) req kw) =
      .record nb (.some (Ref.rewriteProps f cfg (.cons k0 v0 t0))) req kw := by
  rw [Ref.rewriteObjectsAux.eq_def]
  have hpf := any_parent_false cfg hnoP (SchemaProps.cons k0 v0 t0).toList
  have hhp := any_scalar_false cfg hnoS (SchemaProps.cons k0 v0 t0).toList
  simp only [Option.bind_none, Option.isSome_none, Bool.false_and,
    Bool.or_false, hpf, hhp, Bool.false_eq_true, ↓reduceIte]
  rcases hskip with h1 | h2 | h3
  · rw [h1]; simp
  · rw [hid]
    cases hmr : cfg.mapMaxRequiredKeys with
    | none => rw [hmr] at h2; cases h2
    | some maxR =>
        rw [hmr] at h2
        cases req <;> simp_all
  · rw [hid, h3]; simp

/-- **Early key collapse impossibility (`Ref.rewriteObjects`):**
    Under `cfg := { mapThreshold := 2, noRootMap := false }`, `s1 = {"a":1,"b":1}` and
    `s2 = {"a":1,"c":1}` both rewrite to the **identical** map schema
    `{"type":"object","additionalProperties":{"type":"integer"}}`.
    Yet merging each with a single later document `dLater = {"a":1,"b":1,"d":"x"}`
    breaks homogeneity, flips both back to records, and separates them via `required`
    (`["a","b"]` vs `["a"]`). -/
theorem lb_cannot_merge_keys_before_commit_general :
    let cfg : Config := { mapThreshold := 2, noRootMap := false }
    let s1 := Summary.ofVal (.obj (.cons "a" (.int 1) (.cons "b" (.int 1) .nil)))
    let s2 := Summary.ofVal (.obj (.cons "a" (.int 1) (.cons "c" (.int 1) .nil)))
    let dLater := JVal.obj (.cons "a" (.int 1) (.cons "b" (.int 1) (.cons "d" (.str "x") .nil)))
    s1.WF ∧ s2.WF ∧
    Ref.rewriteObjects cfg none true s1.toBaseSchema =
      .map false (.typeOnly [.integer]) defaultMapKwOrder ∧
    Ref.rewriteObjects cfg none true s2.toBaseSchema =
      .map false (.typeOnly [.integer]) defaultMapKwOrder ∧
    Ref.rewriteObjects cfg none true (Summary.combine s1 (Summary.ofVal dLater)).toBaseSchema ≠
      Ref.rewriteObjects cfg none true (Summary.combine s2 (Summary.ofVal dLater)).toBaseSchema := by
  intro cfg s1 s2 dLater
  have hs1 : s1.toBaseSchema =
      .record false
        (.some (.cons "a" (.typeOnly [.integer]) (.cons "b" (.typeOnly [.integer]) .nil)))
        (some ["a", "b"]) ["type", "properties", "required"] := by
    simp only [s1, Summary.ofVal_obj, Summary.ofFieldList_cons, Summary.ofFieldList_nil,
      Summary.ofVal_int, Summary.singletonObj, Summary.singletonNum,
      PropList.insertOrMerge_nil, PropList.insertOrMerge_cons,
      Summary.toBaseSchema_eq]
    decide
  have hs2 : s2.toBaseSchema =
      .record false
        (.some (.cons "a" (.typeOnly [.integer]) (.cons "c" (.typeOnly [.integer]) .nil)))
        (some ["a", "c"]) ["type", "properties", "required"] := by
    simp only [s2, Summary.ofVal_obj, Summary.ofFieldList_cons, Summary.ofFieldList_nil,
      Summary.ofVal_int, Summary.singletonObj, Summary.singletonNum,
      PropList.insertOrMerge_nil, PropList.insertOrMerge_cons,
      Summary.toBaseSchema_eq]
    decide
  have hs1' : (Summary.combine s1 (Summary.ofVal dLater)).toBaseSchema =
      .record false
        (.some (.cons "a" (.typeOnly [.integer])
               (.cons "b" (.typeOnly [.integer])
               (.cons "d" (.typeOnly [.string]) .nil))))
        (some ["a", "b"]) ["type", "properties", "required"] := by
    simp only [s1, dLater, Summary.ofVal_obj, Summary.ofFieldList_cons, Summary.ofFieldList_nil,
      Summary.ofVal_int, Summary.ofVal_str, Summary.singletonObj, Summary.singletonNum,
      Summary.singletonStr, Summary.combine_mk, PropList.insertOrMerge_nil,
      PropList.insertOrMerge_cons, beq_iff_eq, String.reduceEq, ↓reduceIte,
      PropList.merge_cons, PropList.merge_nil, ObjOpt.combine_some, ObjOpt.combine_none_left,
      ArrOpt.combine_none_right, optNumJoin, NumKind.join, Summary.toBaseSchema_eq]
    decide
  have hs2' : (Summary.combine s2 (Summary.ofVal dLater)).toBaseSchema =
      .record false
        (.some (.cons "a" (.typeOnly [.integer])
               (.cons "c" (.typeOnly [.integer])
               (.cons "b" (.typeOnly [.integer])
               (.cons "d" (.typeOnly [.string]) .nil)))))
        (some ["a"]) ["type", "properties", "required"] := by
    simp only [s2, dLater, Summary.ofVal_obj, Summary.ofFieldList_cons, Summary.ofFieldList_nil,
      Summary.ofVal_int, Summary.ofVal_str, Summary.singletonObj, Summary.singletonNum,
      Summary.singletonStr, Summary.combine_mk, PropList.insertOrMerge_nil,
      PropList.insertOrMerge_cons, beq_iff_eq, String.reduceEq, ↓reduceIte,
      PropList.merge_cons, PropList.merge_nil, ObjOpt.combine_some, ObjOpt.combine_none_left,
      ArrOpt.combine_none_right, optNumJoin, NumKind.join, Summary.toBaseSchema_eq]
    decide
  refine ⟨Summary.wf_ofVal_all _, Summary.wf_ofVal_all _, ?_, ?_, ?_⟩
  · rw [Ref.rewriteObjects, hs1,
        rewriteObjects_record_cons_map 15 cfg true false _ _ _ _ _ (.typeOnly [.integer])
          rfl rfl (by decide) (by decide) rfl (by decide),
        rewriteObjects_typeOnly 14 cfg none false [.integer] rfl rfl]
  · rw [Ref.rewriteObjects, hs2,
        rewriteObjects_record_cons_map 15 cfg true false _ _ _ _ _ (.typeOnly [.integer])
          rfl rfl (by decide) (by decide) rfl (by decide),
        rewriteObjects_typeOnly 14 cfg none false [.integer] rfl rfl]
  · rw [Ref.rewriteObjects, hs1', Ref.rewriteObjects, hs2',
        rewriteObjects_record_cons_keep 15 cfg true false _ _ _ _ _ rfl rfl (by decide)
          (Or.inr (Or.inr (by decide))),
        rewriteObjects_record_cons_keep 15 cfg true false _ _ _ _ _ rfl rfl (by decide)
          (Or.inr (Or.inr (by decide))),
        rewriteProps_all_typeOnly 14 cfg rfl rfl,
        rewriteProps_all_typeOnly 14 cfg rfl rfl,
        rewriteProps_all_typeOnly 14 cfg rfl rfl,
        rewriteProps_nil,
        rewriteProps_all_typeOnly 14 cfg rfl rfl,
        rewriteProps_all_typeOnly 14 cfg rfl rfl,
        rewriteProps_all_typeOnly 14 cfg rfl rfl,
        rewriteProps_all_typeOnly 14 cfg rfl rfl,
        rewriteProps_nil]
    decide

/-- Companion witness for `mapMaxRequiredKeys`: `{"a":1,"b":1}` (`reqCount = 2 > 1`) stays a
    record, then flips to a map once `{"a":1}` lowers `reqCount` to `1 ≤ 1`. -/
theorem lb_mapMaxRequiredKeys_flip :
    let cfg : Config := { mapThreshold := 2, mapMaxRequiredKeys := some 1, noRootMap := false }
    let s1 := Summary.ofVal (.obj (.cons "a" (.int 1) (.cons "b" (.int 1) .nil)))
    let s2 := Summary.combine s1 (Summary.ofVal (.obj (.cons "a" (.int 1) .nil)))
    Ref.rewriteObjects cfg none true s1.toBaseSchema ≠
      Ref.rewriteObjects cfg none true s2.toBaseSchema := by
  intro cfg s1 s2
  have hs1 : s1.toBaseSchema =
      .record false
        (.some (.cons "a" (.typeOnly [.integer]) (.cons "b" (.typeOnly [.integer]) .nil)))
        (some ["a", "b"]) ["type", "properties", "required"] := by
    simp only [s1, Summary.ofVal_obj, Summary.ofFieldList_cons, Summary.ofFieldList_nil,
      Summary.ofVal_int, Summary.singletonObj, Summary.singletonNum,
      PropList.insertOrMerge_nil, PropList.insertOrMerge_cons,
      Summary.toBaseSchema_eq]
    decide
  have hs2 : s2.toBaseSchema =
      .record false
        (.some (.cons "a" (.typeOnly [.integer]) (.cons "b" (.typeOnly [.integer]) .nil)))
        (some ["a"]) ["type", "properties", "required"] := by
    simp only [s1, s2, Summary.ofVal_obj, Summary.ofFieldList_cons, Summary.ofFieldList_nil,
      Summary.ofVal_int, Summary.singletonObj, Summary.singletonNum, Summary.combine_mk,
      PropList.insertOrMerge_nil, PropList.insertOrMerge_cons, beq_iff_eq, String.reduceEq,
      ↓reduceIte, PropList.merge_cons, PropList.merge_nil, ObjOpt.combine_some,
      ObjOpt.combine_none_left, ArrOpt.combine_none_right, optNumJoin, NumKind.join,
      Summary.toBaseSchema_eq]
    decide
  rw [Ref.rewriteObjects, hs1, Ref.rewriteObjects, hs2,
      rewriteObjects_record_cons_keep 15 cfg true false _ _ _ _ _ rfl rfl (by decide)
        (Or.inr (Or.inl (by decide))),
      rewriteObjects_record_cons_map 15 cfg true false _ _ _ _ _ (.typeOnly [.integer])
        rfl rfl (by decide) (by decide) (by decide) (by decide)]
  intro h; cases h

/-- Companion witness for `noUnify`: under `noUnify := ["special"]`, seeing a `"special"` key
    blocks map unification in `Ref.unifiedValues` and keeps the object as a record. -/
theorem lb_noUnify_prevents_map :
    let cfg : Config := { mapThreshold := 2, noRootMap := false, unifyMaps := true, noUnify := ["special"] }
    let s := Summary.ofVal (.obj (.cons "k1" (.obj (.cons "x" (.int 1) .nil))
                                  (.cons "special" (.obj (.cons "y" (.str "hi") .nil)) .nil)))
    ∃ nb ps req kw, Ref.rewriteObjects cfg none true s.toBaseSchema = .record nb ps req kw := by
  intro cfg s
  have hs : s.toBaseSchema =
      .record false
        (.some (.cons "k1" (.record false (.some (.cons "x" (.typeOnly [.integer]) .nil))
                              (some ["x"]) ["type", "properties", "required"])
               (.cons "special" (.record false (.some (.cons "y" (.typeOnly [.string]) .nil))
                              (some ["y"]) ["type", "properties", "required"]) .nil)))
        (some ["k1", "special"]) ["type", "properties", "required"] := by
    simp only [s, Summary.ofVal_obj, Summary.ofFieldList_cons, Summary.ofFieldList_nil,
      Summary.ofVal_int, Summary.ofVal_str, Summary.singletonObj, Summary.singletonNum,
      Summary.singletonStr, PropList.insertOrMerge_nil, PropList.insertOrMerge_cons,
      Summary.toBaseSchema_eq]
    decide
  have hnonHomog :
      (Ref.nonNullView (.record false (.some (.cons "y" (.typeOnly [.string]) .nil))
          (some ["y"]) ["type", "properties", "required"]) ==
       Ref.nonNullView (.record false (.some (.cons "x" (.typeOnly [.integer]) .nil))
          (some ["x"]) ["type", "properties", "required"])) = false := by decide
  have hnoUnif :
      Ref.unifiedValues cfg none
        (SchemaProps.cons "k1" (.record false (.some (.cons "x" (.typeOnly [.integer]) .nil))
                  (some ["x"]) ["type", "properties", "required"])
         (.cons "special" (.record false (.some (.cons "y" (.typeOnly [.string]) .nil))
                  (some ["y"]) ["type", "properties", "required"]) .nil)).toList = none := by
    change Ref.unifiedValues cfg none
        [("k1", .record false (.some (.cons "x" (.typeOnly [.integer]) .nil))
                  (some ["x"]) ["type", "properties", "required"]),
         ("special", .record false (.some (.cons "y" (.typeOnly [.string]) .nil))
                  (some ["y"]) ["type", "properties", "required"])] = none
    unfold Ref.unifiedValues
    simp only [List.all_cons, List.all_nil, Bool.and_true, hnonHomog, Bool.false_eq_true, ↓reduceIte]
    have hu : (!cfg.unifyMaps) = false := rfl
    have hnu : [("k1", JSchema.record false (.some (.cons "x" (.typeOnly [.integer]) .nil))
                  (some ["x"]) ["type", "properties", "required"]),
                ("special", JSchema.record false (.some (.cons "y" (.typeOnly [.string]) .nil))
                  (some ["y"]) ["type", "properties", "required"])].any
               (fun (k, _) => cfg.isNoUnify k) = true := by decide
    simp only [hu, hnu, Bool.false_eq_true, ↓reduceIte]
  rw [Ref.rewriteObjects, hs,
      rewriteObjects_record_cons_keep 15 cfg true false _ _ _ _ _ rfl rfl (by decide)
        (Or.inr (Or.inr hnoUnif))]
  exact ⟨_, _, _, _, rfl⟩

end Genson.LowerBounds
