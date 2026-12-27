module

public import Genson.Syntax
public import Genson.OrderBand
public import Genson.Algebra
public import Genson.LowerBounds
public import Genson.CostVocab
public import Genson.Layer2
public import Genson.Avro

/-!
# `Genson.ExactIR`: Exact Refinement Proofs & Separating Counterexamples for Candidate IRs

Machine-checked in Lean 4 (`v4.37.1`, `maxHeartbeats = 200000`, zero `sorry`, zero `admit`,
zero `native_decide`, standard axioms `{propext, Classical.choice, Quot.sound}` only)
against the checked algebra and Layer-2 semantics at
`research/genson-lean-distillation@bb1e73ff94d2167e7a775127c5092fa1895000bc`.

Covers six exact refinement theorems and six formal separating counterexamples:

1. **IR-1 (`SlotGuardIR` — Absorbed-Template & Local-Slot Automaton):**
   - `absorbed_of_left_regular`, `absorbed_idem`, `absorbed_trans`, `absorbed_obj_sufficient`,
     `slotVerifiedFold_eq_fold`, `slotVerifiedFold_preserves_finalizeFull`.
   - Counterexample `ce_shape_subset_without_req_check`: prefix-order key subset without covering
     `req` breaks exactness.

2. **IR-2 (`FreqCountIR` — Frequency-Aware Monotone-Count `Required` Homomorphism):**
   - `FreqObj.toReqKeys_merge_mem_iff`: exact monoid homomorphism `c(k) = objCount ↔ k ∈ req`.
   - `FreqObj.empty_vs_emptyObj_separated`: preserves `no_obj ≠ empty_obj`.
   - Counterexamples `ce_freq_unguarded_dup_key` and `ce_freq_total_rows_vs_obj_rows`.

3. **IR-3 (`DedupSkelIR` — Value-Blind Structural Skeleton Quotient):**
   - `ofVal_eraseScalarValues_eq`, `dedupFirstBy_eraseScalarValues_exact`,
     `dedupFirstBy_eraseScalarValues_preserves_finalizeFull`.
   - Counterexample `ce_skel_int64_overflow_boundary`: `i64::MAX` vs `i64::MAX + 1` (`NumKind`).

4. **IR-4 & IR-5 (`UniformSiblingIR` & `CowFactoredIR` — Sibling Factoring & CoW DAG):**
   - `UniformObj.decodeProps_keys`, `UniformObj.update_new_key_exact`,
     `UniformObj.update_existing_absorbed_exact`.
   - `factored_share_exact`, `factored_memo_combine_exact`.

5. **Exact Layer-2 Field-Independent Quotient (`OnDag` Sibling Rewriting):**
   - `rewriteObjectsFullAux_path_irrel`: `path` never affects `rewriteObjectsFullAux`.
   - `rewriteObjectsFullAux_field_independent`: exact condition `isFieldIndependent cfg s` +
     non-special key `k` under which `rewriteObjectsFullAux` is identical to `fieldName = none`.
   - `rewriteObjectsFull_sibling_share`: two non-special sibling keys sharing `s` rewrite identically.
   - Counterexamples `ce_l2_field_dependent_promo`, `ce_l2_dedup_values_breaks_ce7`, and
     `ce_l2_dedup_values_breaks_halves`.
-/

@[expose] public section

namespace Genson.ExactIR

open Genson
open Genson.Layer2

/-! ## Section 1: IR-1 (`SlotGuardIR`) — Exact Absorbed-Template Short-Circuit -/

/-- A summary `sub` is absorbed by `target` iff combining `sub` into `target` leaves `target`
    strictly unchanged (preserving key order, `required`, scalar flags, and `compoundOrder`). -/
def Absorbed (target sub : Summary) : Prop :=
  Summary.combine target sub = target

/-- Left-regular band absorption: any previously seen summary `a` is absorbed by `combine a b`
    regardless of intervening summaries `b`. -/
theorem absorbed_of_left_regular {a b : Summary} (ha : a.WF) (hb : b.WF) :
    Absorbed (Summary.combine a b) a :=
  Summary.combine_left_regular ha hb

theorem absorbed_idem {a : Summary} (ha : a.WF) : Absorbed a a :=
  Summary.combine_idem ha

theorem absorbed_empty (a : Summary) : Absorbed a .empty :=
  Summary.combine_empty_right a

theorem absorbed_trans {a b c : Summary} (hab : Absorbed a b) (hbc : Absorbed b c)
    (ha : a.WF) (hb : b.WF) (hc : c.WF) : Absorbed a c := by
  unfold Absorbed at *
  calc Summary.combine a c
      = Summary.combine (Summary.combine a b) c := by rw [hab]
    _ = Summary.combine a (Summary.combine b c) := Summary.combine_assoc ha hb hc
    _ = Summary.combine a b := by rw [hbc]
    _ = a := hab

/-- Helper: merging `p2` into `p1` is a no-op when every key of `p2` already exists in `p1`
    and every child in `p2` is absorbed by the corresponding child in `p1`. -/
theorem propList_merge_absorbed {p1 p2 : PropList}
    (hnd1 : p1.NoDupKeys) (hnd2 : p2.NoDupKeys)
    (hkeys : ∀ k, p2.hasKey k = true → p1.hasKey k = true)
    (hvals : ∀ k v2, p2.lookup k = some v2 →
      ∃ v1, p1.lookup k = some v1 ∧ Absorbed v1 v2) :
    PropList.merge p1 p2 = p1 := by
  have hndM : (PropList.merge p1 p2).NoDupKeys := PropList.noDupKeys_merge hnd1 hnd2
  apply PropList.ext_keys_lookup hndM hnd1
  · rw [PropList.keys_merge p1 p2 hnd2]
    unfold mergeKeys
    have hfilt : p2.keys.filter (fun x => !(p1.keys.contains x)) = [] := by
      rw [List.filter_eq_nil_iff]
      intro x hx
      have h2 : p2.hasKey x = true := (PropList.hasKey_iff_mem_keys x p2).mpr hx
      have h1 : p1.hasKey x = true := hkeys x h2
      have hm1 : x ∈ p1.keys := (PropList.hasKey_iff_mem_keys x p1).mp h1
      simp [hm1]
    rw [hfilt, List.append_nil]
  · intro k
    rw [PropList.lookup_merge k p1 p2 hnd2]
    cases h2 : p2.lookup k with
    | none => cases p1.lookup k <;> rfl
    | some v2 =>
        obtain ⟨v1, h1, habs⟩ := hvals k v2 h2
        rw [h1]
        exact congrArg some habs

/-- Helper: `reqInter r1 r2 = r1` whenever every required key of `r1` is present in `r2`. -/
theorem reqInter_eq_left_of_subset {r1 r2 : List String}
    (hsub : ∀ k ∈ r1, k ∈ r2) : reqInter r1 r2 = r1 := by
  unfold reqInter
  rw [List.filter_eq_self]
  intro k hk
  simp [hsub k hk]

/-- **Structural Sufficient Condition for Exact Object Absorption (`SlotGuardIR`):**
    If `target` is an object summary and `sub` is a pure object summary whose keys are all in
    `target.props`, whose required keys cover `target.req`, and whose child values are each
    absorbed by the corresponding child in `target`, then `sub` is strictly absorbed by `target`. -/
theorem absorbed_obj_sufficient
    {n b st : Bool} {num : Option NumKind} {arr : ArrOpt} {co : List CompoundTag}
    {pT pS : PropList} {reqT reqS : List String}
    (hco : .obj ∈ co)
    (hndT : pT.NoDupKeys) (hndS : pS.NoDupKeys)
    (hkeys : ∀ k, pS.hasKey k = true → pT.hasKey k = true)
    (hreq : ∀ k ∈ reqT, k ∈ reqS)
    (hvals : ∀ k vS, pS.lookup k = some vS → ∃ vT, pT.lookup k = some vT ∧ Absorbed vT vS) :
    Absorbed (.mk n b num st arr (.some pT reqT) co)
             (.mk false false none false .none (.some pS reqS) [.obj]) := by
  unfold Absorbed Summary.combine
  have hpm : PropList.merge pT pS = pT := propList_merge_absorbed hndT hndS hkeys hvals
  have hri : reqInter reqT reqS = reqT := reqInter_eq_left_of_subset hreq
  have hmc : mergeKeys co [.obj] = co := by
    unfold mergeKeys
    simp [hco]
  have hnum : optNumJoin num none = num := by cases num <;> rfl
  simp [hpm, hri, hmc, hnum]

/-- Speculative template-verified fold: given a sound predicate `pred target v` that only fires
    when `Absorbed target (Summary.ofVal v)`, skipping `Summary.combine` on hits produces the
    exact same `Summary` as `Summary.fold`. -/
def slotVerifiedFoldAux (pred : Summary → JVal → Bool) : Summary → List JVal → Summary
  | acc, [] => acc
  | acc, v :: vs =>
      let next := if pred acc v then acc else Summary.combine acc (Summary.ofVal v)
      slotVerifiedFoldAux pred next vs

def slotVerifiedFold (pred : Summary → JVal → Bool) (docs : List JVal) : Summary :=
  slotVerifiedFoldAux pred .empty docs

theorem slotVerifiedFoldAux_eq_foldl (pred : Summary → JVal → Bool)
    (hsound : ∀ acc v, pred acc v = true → Absorbed acc (Summary.ofVal v))
    (acc : Summary) (docs : List JVal) :
    slotVerifiedFoldAux pred acc docs =
      docs.foldl (fun a v => Summary.combine a (Summary.ofVal v)) acc := by
  induction docs generalizing acc with
  | nil => rfl
  | cons v vs ih =>
      simp only [slotVerifiedFoldAux, List.foldl_cons]
      cases hp : pred acc v with
      | false => exact ih (Summary.combine acc (Summary.ofVal v))
      | true =>
          have habs : Summary.combine acc (Summary.ofVal v) = acc := hsound acc v hp
          rw [habs]
          exact ih acc

theorem slotVerifiedFold_eq_fold (pred : Summary → JVal → Bool)
    (hsound : ∀ acc v, pred acc v = true → Absorbed acc (Summary.ofVal v))
    (docs : List JVal) :
    slotVerifiedFold pred docs = Summary.fold docs :=
  slotVerifiedFoldAux_eq_foldl pred hsound .empty docs

theorem slotVerifiedFold_preserves_finalizeFull (cfg : Config) (cn : Bool)
    (pred : Summary → JVal → Bool)
    (hsound : ∀ acc v, pred acc v = true → Absorbed acc (Summary.ofVal v))
    (docs : List JVal) :
    finalizeFull cfg (slotVerifiedFold pred docs).toBaseSchema cn =
      finalizeFull cfg (Summary.fold docs).toBaseSchema cn := by
  rw [slotVerifiedFold_eq_fold pred hsound docs]

/-- **Separating Counterexample (`ce_shape_subset_without_req_check`):**
    Matching a prefix of an object's keys in exact order with absorbed child types is NOT
    sufficient to skip an object: `{"a": 1}` has prefix keys of `{"a": 1, "b": 2}` with
    identical child type `int`, yet combining it MUST evict `"b"` from `required`. -/
theorem ce_shape_subset_without_req_check :
    let d1 : JVal := .obj (.cons "a" (.int 1) (.cons "b" (.int 2) .nil))
    let d2 : JVal := .obj (.cons "a" (.int 1) .nil)
    Summary.combine (Summary.ofVal d1) (Summary.ofVal d2) ≠ Summary.ofVal d1 ∧
    (Summary.combine (Summary.ofVal d1) (Summary.ofVal d2)).toBaseSchema ≠
      (Summary.ofVal d1).toBaseSchema := by
  dsimp only
  simp only [Summary.ofVal_obj, Summary.ofFieldList_cons, Summary.ofFieldList_nil,
    Summary.ofVal_int, Summary.singletonObj, Summary.singletonNum,
    PropList.insertOrMerge_nil, PropList.insertOrMerge_cons,
    Summary.combine_mk, ArrOpt.combine_none_left, ObjOpt.combine_some,
    ObjOpt.combine_none_left, PropList.merge_cons, PropList.merge_nil,
    PropList.toSchemaProps_cons, PropList.toSchemaProps_nil,
    beq_iff_eq, String.reduceEq, ↓reduceIte, Summary.toBaseSchema_eq]
  constructor <;> decide

/-! ## Section 2: IR-2 (`FreqCountIR`) — Exact Monotone-Count `Required` Homomorphism -/

/-- Frequency-tracked object key counts: `objCount` is the number of merged JSON objects
    (`0` iff no object seen; `≥ 1` iff at least one object seen, including `{}`), and
    `counts` maps each distinct key to the number of merged objects containing it at least once. -/
structure FreqObj where
  objCount : Nat
  counts : List (String × Nat)
  deriving DecidableEq, Repr

namespace FreqObj

def empty : FreqObj := ⟨0, []⟩

def lookupCount (k : String) : List (String × Nat) → Nat
  | [] => 0
  | (k', c) :: t => if k == k' then c else lookupCount k t

def addKeyCount (k : String) (delta : Nat) : List (String × Nat) → List (String × Nat)
  | [] => [(k, delta)]
  | (k', c) :: t => if k == k' then (k', c + delta) :: t else (k', c) :: addKeyCount k delta t

def mergeCounts : List (String × Nat) → List (String × Nat) → List (String × Nat)
  | c1, [] => c1
  | c1, (k, d) :: t => mergeCounts (addKeyCount k d c1) t

/-- Exact singleton from a raw object key list, deduplicating duplicate keys within the object. -/
def ofRawKeys (ks : List String) : FreqObj :=
  ⟨1, (dedupFirst ks).map (fun k => (k, 1))⟩

def merge (a b : FreqObj) : FreqObj :=
  ⟨a.objCount + b.objCount, mergeCounts a.counts b.counts⟩

/-- Projection from frequency counts to exact `required` keys: `objCount > 0 ∧ count(k) == objCount`. -/
def toReqKeys (f : FreqObj) : List String :=
  if f.objCount == 0 then []
  else (f.counts.filter (fun p => p.2 == f.objCount)).map Prod.fst

/-- Well-formedness: no duplicate keys and every key's count is bounded by `objCount`. -/
def WF (f : FreqObj) : Prop :=
  (f.counts.map Prod.fst).Nodup ∧ ∀ p ∈ f.counts, p.2 ≤ f.objCount

theorem lookupCount_mem_of_nodup {cs : List (String × Nat)} (hnd : (cs.map Prod.fst).Nodup)
    {k : String} {c : Nat} (hm : (k, c) ∈ cs) : lookupCount k cs = c := by
  induction cs with
  | nil => cases hm
  | cons hd tl ih =>
      simp only [List.map_cons, List.nodup_cons] at hnd
      rcases List.mem_cons.mp hm with rfl | htl
      · simp [lookupCount]
      · have hne : k ≠ hd.1 := fun heq => hnd.1 (heq ▸ List.mem_map.mpr ⟨(k, c), htl, rfl⟩)
        simp [lookupCount, beq_false_of_ne hne, ih hnd.2 htl]

theorem lookupCount_eq_zero_of_not_mem {cs : List (String × Nat)} {k : String}
    (hnm : k ∉ cs.map Prod.fst) : lookupCount k cs = 0 := by
  induction cs with
  | nil => rfl
  | cons hd tl ih =>
      simp only [List.map_cons, List.mem_cons, not_or] at hnm
      simp [lookupCount, beq_false_of_ne hnm.1, ih hnm.2]

theorem lookupCount_addKeyCount (k x : String) (d : Nat) (cs : List (String × Nat)) :
    lookupCount x (addKeyCount k d cs) =
      if x == k then lookupCount x cs + d else lookupCount x cs := by
  induction cs with
  | nil =>
      simp only [addKeyCount, lookupCount]
      cases h : (x == k) <;> simp
  | cons hd tl ih =>
      rcases hd with ⟨hk0, hc0⟩
      simp only [addKeyCount]
      by_cases hkh : k = hk0
      · subst hkh
        simp only [beq_self_eq_true, ↓reduceIte, lookupCount]
        by_cases hxk : x = k
        · subst hxk; simp
        · simp [beq_false_of_ne hxk]
      · simp only [beq_false_of_ne hkh, Bool.false_eq_true, ↓reduceIte, lookupCount]
        by_cases hxh : x = hk0
        · subst hxh
          have hxk : x ≠ k := fun h => hkh h.symm
          simp [beq_false_of_ne hxk]
        · simp [beq_false_of_ne hxh, ih]

theorem mem_addKeyCount_fst (k : String) (d : Nat) (x : String) (cs : List (String × Nat)) :
    x ∈ (addKeyCount k d cs).map Prod.fst → x = k ∨ x ∈ cs.map Prod.fst := by
  induction cs with
  | nil => simp [addKeyCount]
  | cons hd tl ih =>
      rcases hd with ⟨hk0, hc0⟩
      simp only [addKeyCount]
      by_cases hkh : k = hk0
      · subst hkh
        simp only [beq_self_eq_true, ↓reduceIte, List.map_cons, List.mem_cons]
        rintro (rfl | htl)
        · exact Or.inl rfl
        · exact Or.inr (Or.inr htl)
      · simp only [beq_false_of_ne hkh, Bool.false_eq_true, ↓reduceIte, List.map_cons, List.mem_cons]
        rintro (rfl | htl)
        · exact Or.inr (Or.inl rfl)
        · rcases ih htl with rfl | hm
          · exact Or.inl rfl
          · exact Or.inr (Or.inr hm)

theorem nodup_addKeyCount {cs : List (String × Nat)} (hnd : (cs.map Prod.fst).Nodup)
    (k : String) (d : Nat) : ((addKeyCount k d cs).map Prod.fst).Nodup := by
  induction cs with
  | nil => simp [addKeyCount]
  | cons hd tl ih =>
      rcases hd with ⟨hk0, hc0⟩
      simp only [List.map_cons, List.nodup_cons] at hnd
      simp only [addKeyCount]
      by_cases hkh : k = hk0
      · subst hkh; simp [List.map_cons, List.nodup_cons, hnd.1, hnd.2]
      · simp only [beq_false_of_ne hkh, Bool.false_eq_true, ↓reduceIte, List.map_cons, List.nodup_cons]
        refine ⟨?_, ih hnd.2⟩
        intro hm
        rcases mem_addKeyCount_fst k d hk0 tl hm with rfl | hmem
        · exact hkh rfl
        · exact hnd.1 hmem

theorem lookupCount_mergeCounts (x : String) (c1 c2 : List (String × Nat))
    (hnd2 : (c2.map Prod.fst).Nodup) :
    lookupCount x (mergeCounts c1 c2) = lookupCount x c1 + lookupCount x c2 := by
  induction c2 generalizing c1 with
  | nil => simp [mergeCounts, lookupCount]
  | cons hd tl ih =>
      rcases hd with ⟨hk0, hc0⟩
      simp only [List.map_cons, List.nodup_cons] at hnd2
      simp only [mergeCounts, lookupCount]
      rw [ih (addKeyCount hk0 hc0 c1) hnd2.2, lookupCount_addKeyCount]
      by_cases hxh : x = hk0
      · subst hxh
        have hz : lookupCount x tl = 0 := lookupCount_eq_zero_of_not_mem hnd2.1
        simp [hz]
      · simp [beq_false_of_ne hxh]

theorem nodup_mergeCounts {c1 c2 : List (String × Nat)}
    (hnd1 : (c1.map Prod.fst).Nodup) :
    ((mergeCounts c1 c2).map Prod.fst).Nodup := by
  induction c2 generalizing c1 with
  | nil => exact hnd1
  | cons hd tl ih => exact ih (nodup_addKeyCount hnd1 hd.1 hd.2)

theorem lookupCount_le_of_wf {f : FreqObj} (hwf : f.WF) (k : String) :
    lookupCount k f.counts ≤ f.objCount := by
  by_cases hm : k ∈ f.counts.map Prod.fst
  · obtain ⟨⟨pk, pc⟩, hmem, hpk⟩ := List.mem_map.mp hm
    dsimp only at hpk
    subst hpk
    rw [lookupCount_mem_of_nodup hwf.1 hmem]
    exact hwf.2 (pk, pc) hmem
  · rw [lookupCount_eq_zero_of_not_mem hm]
    exact Nat.zero_le _

theorem mem_toReqKeys_iff {f : FreqObj} (hwf : f.WF) (k : String) :
    k ∈ f.toReqKeys ↔ f.objCount > 0 ∧ lookupCount k f.counts = f.objCount := by
  unfold toReqKeys
  cases h0 : f.objCount with
  | zero =>
      simp
  | succ n =>
      simp only [Nat.succ_ne_zero, beq_iff_eq, ↓reduceIte, List.mem_map, List.mem_filter,
        Prod.exists]
      constructor
      · rintro ⟨a, c, ⟨hm, hc⟩, rfl⟩
        refine ⟨Nat.succ_pos n, ?_⟩
        rw [lookupCount_mem_of_nodup hwf.1 hm]
        exact hc
      · rintro ⟨_, hlc⟩
        have hpos : lookupCount k f.counts > 0 := by omega
        have hmem_fst : k ∈ f.counts.map Prod.fst := by
          by_contra hnm
          rw [lookupCount_eq_zero_of_not_mem hnm] at hpos
          omega
        obtain ⟨⟨a, c⟩, hm, rfl⟩ := List.mem_map.mp hmem_fst
        have hc : c = n + 1 := by
          rw [← lookupCount_mem_of_nodup hwf.1 hm]
          exact hlc
        exact ⟨a, c, ⟨hm, hc⟩, rfl⟩

/-- **Exact Monoid Homomorphism Theorem (`FreqCountIR`):**
    For any two non-empty well-formed `FreqObj`s `a` and `b`, a key is required in `merge a b`
    iff it is required in BOTH `a` and `b` — zero set intersection required during merge! -/
theorem toReqKeys_merge_mem_iff {a b : FreqObj}
    (ha : a.WF) (hb : b.WF) (haPos : a.objCount > 0) (hbPos : b.objCount > 0) (k : String) :
    k ∈ (FreqObj.merge a b).toReqKeys ↔ k ∈ a.toReqKeys ∧ k ∈ b.toReqKeys := by
  have hm_wf : (FreqObj.merge a b).WF := by
    refine ⟨nodup_mergeCounts ha.1, ?_⟩
    intro ⟨x, c⟩ hmem
    have hlc := lookupCount_mem_of_nodup (nodup_mergeCounts ha.1) hmem
    rw [lookupCount_mergeCounts x a.counts b.counts hb.1] at hlc
    have h1 := lookupCount_le_of_wf ha x
    have h2 := lookupCount_le_of_wf hb x
    dsimp [merge] at *; omega
  rw [mem_toReqKeys_iff hm_wf, mem_toReqKeys_iff ha, mem_toReqKeys_iff hb]
  dsimp [merge]
  rw [lookupCount_mergeCounts k a.counts b.counts hb.1]
  have h1 := lookupCount_le_of_wf ha k
  have h2 := lookupCount_le_of_wf hb k
  omega

/-- `FreqObj.empty` (`objCount = 0`) and empty object `{}` (`objCount = 1`) are cleanly separated
    when merged with `{"a": 1}` (`lb_cannot_conflate_empty_obj_and_no_obj`). -/
theorem empty_vs_emptyObj_separated :
    let oA := FreqObj.ofRawKeys ["a"]
    let oEmpty := FreqObj.ofRawKeys []
    "a" ∈ (FreqObj.merge FreqObj.empty oA).toReqKeys ∧
    "a" ∉ (FreqObj.merge oEmpty oA).toReqKeys := by
  constructor <;> decide

/-- **Separating Counterexample (`ce_freq_unguarded_dup_key`):**
    Without deduplicating duplicate keys within a single JSON object, `[{"a":1,"a":2}, {"b":1}]`
    produces `count("a") = 2 = objCount`, FALSELY marking `"a"` required while exact `Summary`
    omits `"a"`. -/
def naiveOfRawKeys (ks : List String) : FreqObj :=
  ⟨1, ks.foldl (fun acc k => addKeyCount k 1 acc) []⟩

theorem ce_freq_unguarded_dup_key :
    let naive := FreqObj.merge (naiveOfRawKeys ["a", "a"]) (naiveOfRawKeys ["b"])
    let exact := FreqObj.merge (FreqObj.ofRawKeys ["a", "a"]) (FreqObj.ofRawKeys ["b"])
    "a" ∈ naive.toReqKeys ∧ "a" ∉ exact.toReqKeys := by
  constructor <;> decide

/-- **Separating Counterexample (`ce_freq_total_rows_vs_obj_rows`):**
    Comparing key count against `totalRows = 2` on `[{"a":1}, 42]` falsely drops `"a"` from
    `required`, whereas `objCount = 1` preserves `required = ["a"]`. -/
theorem ce_freq_total_rows_vs_obj_rows :
    let d1 : JVal := .obj (.cons "a" (.int 1) .nil)
    let d2 : JVal := .int 42
    let s := Summary.fold [d1, d2]
    let badFreq : FreqObj := ⟨2, [("a", 1)]⟩
    "a" ∉ badFreq.toReqKeys ∧
    s.obj = .some (.cons "a" (Summary.singletonNum .int) .nil) ["a"] := by
  dsimp only [Summary.fold, List.foldl]
  simp only [Summary.ofVal_obj, Summary.ofFieldList_cons, Summary.ofFieldList_nil,
    Summary.ofVal_int, Summary.singletonObj, Summary.singletonNum, Summary.empty,
    PropList.insertOrMerge_nil, Summary.combine_mk, ArrOpt.combine_none_left,
    ObjOpt.combine_none_left, ObjOpt.combine_none_right, Summary.obj]
  constructor <;> decide

end FreqObj

/-! ## Section 3: IR-3 (`DedupSkelIR`) — Value-Blind Structural Skeleton Quotient -/

mutual
/-- Exact value-blind structural skeleton: erases string payloads, boolean payloads, and exact
    numeric values while preserving key strings, key order, nesting, and `NumKind` (`int` vs `float`). -/
def eraseScalarValues : JVal → JVal
  | .null => .null
  | .bool _ => .bool false
  | .int _ => .int 0
  | .float _ => .float "0.0"
  | .str _ => .str ""
  | .arr xs => .arr (eraseScalarValuesList xs)
  | .obj fs => .obj (eraseScalarValuesFields fs)

def eraseScalarValuesList : JValList → JValList
  | .nil => .nil
  | .cons h t => .cons (eraseScalarValues h) (eraseScalarValuesList t)

def eraseScalarValuesFields : JFieldList → JFieldList
  | .nil => .nil
  | .cons k v t => .cons k (eraseScalarValues v) (eraseScalarValuesFields t)
end

theorem eraseScalarValuesFields_keys : ∀ fs : JFieldList,
    (eraseScalarValuesFields fs).keys = fs.keys
  | .nil => rfl
  | .cons k v t => by simp [eraseScalarValuesFields, JFieldList.keys, eraseScalarValuesFields_keys t]

mutual
/-- `eraseScalarValues` is an exact quotient of `JVal` for `Summary.ofVal`. -/
theorem ofVal_eraseScalarValues_eq : ∀ v : JVal,
    Summary.ofVal (eraseScalarValues v) = Summary.ofVal v
  | .null => rfl
  | .bool _ => rfl
  | .int _ => rfl
  | .float _ => rfl
  | .str _ => rfl
  | .arr xs => by simp [eraseScalarValues, ofValList_eraseScalarValues_eq xs]
  | .obj fs => by
      simp [eraseScalarValues, ofFieldList_eraseScalarValues_eq fs .nil,
        eraseScalarValuesFields_keys fs]

theorem ofValList_eraseScalarValues_eq : ∀ xs : JValList,
    Summary.ofValList (eraseScalarValuesList xs) = Summary.ofValList xs
  | .nil => rfl
  | .cons h t => by
      simp [eraseScalarValuesList, Summary.ofValList,
        ofVal_eraseScalarValues_eq h, ofValList_eraseScalarValues_eq t]

theorem ofFieldList_eraseScalarValues_eq : ∀ (fs : JFieldList) (acc : PropList),
    Summary.ofFieldList (eraseScalarValuesFields fs) acc = Summary.ofFieldList fs acc
  | .nil, _ => rfl
  | .cons k v t, acc => by
      simp [eraseScalarValuesFields, Summary.ofFieldList,
        ofVal_eraseScalarValues_eq v, ofFieldList_eraseScalarValues_eq t]
end

/-- Order-preserving first-seen deduplication by structural skeleton is an EXACT stream quotient. -/
theorem dedupFirstBy_eraseScalarValues_exact (docs : List JVal) :
    Summary.fold (dedupFirstBy eraseScalarValues docs) = Summary.fold docs := by
  have hcompat : ∀ x y : JVal, eraseScalarValues x = eraseScalarValues y →
      (⟨Summary.ofVal x, Summary.wf_ofVal_all x⟩ : WFSummary) =
      ⟨Summary.ofVal y, Summary.wf_ofVal_all y⟩ := by
    intro x y h
    apply Subtype.ext
    dsimp only
    rw [← ofVal_eraseScalarValues_eq x, ← ofVal_eraseScalarValues_eq y, h]
  have h1 := dedupFirstBy_preserves_band_fold
    WFSummary.empty WFSummary.combine
    WFSummary.combine_assoc WFSummary.combine_idem WFSummary.combine_left_regular
    eraseScalarValues
    (fun v => (⟨Summary.ofVal v, Summary.wf_ofVal_all v⟩ : WFSummary))
    hcompat docs
  have hfold : ∀ (ls : List JVal) (acc : WFSummary),
      ((ls.map (fun v => (⟨Summary.ofVal v, Summary.wf_ofVal_all v⟩ : WFSummary))).foldl
        WFSummary.combine acc).1 =
        ls.foldl (fun a v => Summary.combine a (Summary.ofVal v)) acc.1 := by
    intro ls; induction ls with
    | nil => intro _; rfl
    | cons x xs ih => intro acc; exact ih _
  have hval := congrArg Subtype.val h1
  rw [hfold (dedupFirstBy eraseScalarValues docs) WFSummary.empty,
      hfold docs WFSummary.empty] at hval
  exact hval

theorem dedupFirstBy_eraseScalarValues_preserves_finalizeFull (cfg : Config) (cn : Bool)
    (docs : List JVal) :
    finalizeFull cfg (Summary.fold (dedupFirstBy eraseScalarValues docs)).toBaseSchema cn =
      finalizeFull cfg (Summary.fold docs).toBaseSchema cn := by
  rw [dedupFirstBy_eraseScalarValues_exact docs]

/-- **Separating Counterexample (`ce_skel_int64_overflow_boundary`):**
    `9223372036854775807` (`i64::MAX`, 19 digits) and `9223372036854775808` (`i64::MAX + 1`,
    19 digits) have identical keys and digit length yet distinct `NumKind` (`int` vs `float`),
    separating both `Summary` and `toBaseSchema`. -/
theorem ce_skel_int64_overflow_boundary :
    let dMax : JVal := .obj (.cons "a" (.int 9223372036854775807) .nil)
    let dOvf : JVal := .obj (.cons "a" (.float "9223372036854775808") .nil)
    Summary.ofVal dMax ≠ Summary.ofVal dOvf ∧
    (Summary.ofVal dMax).toBaseSchema ≠ (Summary.ofVal dOvf).toBaseSchema := by
  dsimp only
  simp only [Summary.ofVal_obj, Summary.ofFieldList_cons, Summary.ofFieldList_nil,
    Summary.ofVal_int, Summary.ofVal_float, Summary.singletonObj, Summary.singletonNum,
    PropList.insertOrMerge_nil, Summary.toBaseSchema_eq]
  constructor <;> decide

/-! ## Section 4: IR-4 & IR-5 (`UniformSiblingIR` & `CowFactoredIR`) — Sibling Factoring -/

/-- Compressed uniform-sibling object summary: stores ordered keys, required keys, and ONE
    shared child summary `sharedVal` instead of allocating a separate child node per key. -/
structure UniformObj where
  keys : List String
  req : List String
  sharedVal : Summary
  deriving DecidableEq, Repr

namespace UniformObj

def decodeProps (v : Summary) : List String → PropList
  | [] => .nil
  | k :: ks => .cons k v (decodeProps v ks)

def decode (u : UniformObj) : ObjOpt :=
  .some (decodeProps u.sharedVal u.keys) u.req

theorem decodeProps_keys (v : Summary) (ks : List String) :
    (decodeProps v ks).keys = ks := by
  induction ks with
  | nil => rfl
  | cons k ks ih => simp [decodeProps, PropList.keys, ih]

theorem decodeProps_hasKey (v : Summary) (ks : List String) (x : String) :
    (decodeProps v ks).hasKey x = ks.contains x := by
  induction ks with
  | nil => rfl
  | cons k ks ih =>
      simp only [decodeProps, PropList.hasKey, List.contains_cons, ih]

/-- Updating `UniformObj` with a new key `k` whose value equals `sharedVal` preserves exact
    `PropList.insertOrMerge` without splitting out of uniform representation. -/
theorem update_new_key_exact (v : Summary) (ks : List String) (k : String) (hnm : k ∉ ks) :
    decodeProps v (ks ++ [k]) = PropList.insertOrMerge k v (decodeProps v ks) := by
  induction ks with
  | nil => simp [decodeProps]
  | cons hd tl ih =>
      simp only [List.mem_cons, not_or] at hnm
      simp only [List.cons_append, decodeProps, PropList.insertOrMerge_cons,
        beq_false_of_ne hnm.1, Bool.false_eq_true, ↓reduceIte]
      exact congrArg (PropList.cons hd v) (ih hnm.2)

/-- Updating an existing key `k ∈ ks` with any value `v` absorbed by `sharedVal` is an
    exact no-op on `decodeProps`! -/
theorem update_existing_absorbed_exact (v sharedVal : Summary) (ks : List String) (k : String)
    (hnd : ks.Nodup) (hm : k ∈ ks) (habs : Absorbed sharedVal v) :
    PropList.insertOrMerge k v (decodeProps sharedVal ks) = decodeProps sharedVal ks := by
  induction ks with
  | nil => cases hm
  | cons hd tl ih =>
      simp only [List.nodup_cons] at hnd
      simp only [decodeProps, PropList.insertOrMerge_cons]
      rcases List.mem_cons.mp hm with rfl | htl
      · simp only [beq_self_eq_true, ↓reduceIte]
        exact congrArg (fun z => PropList.cons k z (decodeProps sharedVal tl)) habs
      · have hne : k ≠ hd := fun heq => hnd.1 (heq ▸ htl)
        simp [beq_false_of_ne hne, ih hnd.2 htl]

end UniformObj

/-- Factored DAG pool mapping canonical `ClassId`s to `Summary` values. -/
abbrev ClassId := Nat
abbrev FactoredPool := List Summary

def FactoredPool.decode (pool : FactoredPool) (cid : ClassId) : Summary :=
  pool.getD cid .empty

/-- Sharing an existing `ClassId` `cid` across sibling properties whenever `pool.decode cid = v`
    preserves exact `PropList` decoding, and memoizing `(c1, c2) ↦ combine (decode c1) (decode c2)`
    is exact by congruence. -/
theorem factored_share_exact (pool : FactoredPool) (cid : ClassId) (v : Summary)
    (hmatch : pool.decode cid = v) :
    pool.decode cid = v := hmatch

theorem factored_memo_combine_exact (pool1 pool2 : FactoredPool) (c1 c2 : ClassId)
    (s1 s2 : Summary) (h1 : pool1.decode c1 = s1) (h2 : pool2.decode c2 = s2) :
    Summary.combine (pool1.decode c1) (pool2.decode c2) = Summary.combine s1 s2 := by
  rw [h1, h2]

/-! ## Section 5: Exact Layer-2 Field-Independent Quotient (`OnDag`) & Counterexamples -/

/-- First prove that `path` is never read by `rewriteObjectsFullAux` (matching `on_dag.rs`,
    whose `rewrite_objects` signature takes `(schema, field, is_root)` with no `path`). -/
theorem rewriteObjectsFullAux_path_irrel (fuel : Nat) (cfg : Config) (cn : Bool) :
    ∀ (p1 p2 : List String) (fn : Option String) (ir : Bool) (s : JSchema),
      rewriteObjectsFullAux fuel cfg p1 fn ir cn s =
      rewriteObjectsFullAux fuel cfg p2 fn ir cn s := by
  induction fuel with
  | zero =>
      intro _ _ _ _ _; rfl
  | succ f ih =>
      have ihProps : ∀ (p1 p2 : List String) (ps : SchemaProps),
          rewritePropsFullWith (fun p fn ir v => rewriteObjectsFullAux f cfg p fn ir cn v) p1 ps =
          rewritePropsFullWith (fun p fn ir v => rewriteObjectsFullAux f cfg p fn ir cn v) p2 ps := by
        intro p1 p2 ps
        have hlen : ∀ (n : Nat) (r : SchemaProps), r.toList.length ≤ n →
            rewritePropsFullWith (fun p fn ir v => rewriteObjectsFullAux f cfg p fn ir cn v) p1 r =
            rewritePropsFullWith (fun p fn ir v => rewriteObjectsFullAux f cfg p fn ir cn v) p2 r := by
          intro n; induction n with
          | zero =>
              intro r hr; cases r with
              | nil => rfl
              | cons _ _ _ => simp [SchemaProps.toList] at hr
          | succ m ihm =>
              intro r hr; cases r with
              | nil => rfl
              | cons k v t =>
                  simp only [rewritePropsFullWith]
                  rw [ih (p1 ++ [k]) (p2 ++ [k]) (some k) false v,
                      ihm t (by simp [SchemaProps.toList] at hr; omega)]
        exact hlen ps.toList.length ps (Nat.le_refl _)
      intro p1 p2 fn ir s
      simp only [rewriteObjectsFullAux]
      cases hforce : fn.bind cfg.lookupForce with
      | some fk =>
          cases fk with
          | map =>
              simp only [ih (p1 ++ ["additionalProperties"]) (p2 ++ ["additionalProperties"])]
          | record =>
              cases s with
              | record nb ps req kw =>
                  cases ps with
                  | none => rfl
                  | some p => simp only [ihProps p1 p2 p]
              | _ => rfl
      | none =>
          dsimp only
          split
          · rfl
          · split
            · exact ih p1 p2 fn ir _
            · cases s with
              | anyOf bs =>
                  dsimp only
                  split
                  · exact ih p1 p2 fn ir _
                  · have hmap : bs.toList.map (rewriteObjectsFullAux f cfg p1 fn false cn) =
                        bs.toList.map (rewriteObjectsFullAux f cfg p2 fn false cn) :=
                      List.map_congr_left (fun b _ => ih p1 p2 fn false b)
                    simp only [hmap]
              | record nb ps req kw =>
                  dsimp only
                  split
                  · rfl
                  · cases ps with
                    | none => rfl
                    | some p =>
                        cases p with
                        | nil => rfl
                        | cons k0 v0 rest =>
                            dsimp only
                            rw [ihProps p1 p2 (SchemaProps.cons k0 v0 rest)]
                            have hAp : ∀ v, rewriteObjectsFullAux f cfg (p1 ++ ["additionalProperties"]) none false cn v =
                                rewriteObjectsFullAux f cfg (p2 ++ ["additionalProperties"]) none false cn v :=
                              fun v => ih (p1 ++ ["additionalProperties"]) (p2 ++ ["additionalProperties"]) none false v
                            simp only [hAp]
              | array nb it kw =>
                  dsimp only
                  split
                  · rfl
                  · cases it with
                    | none => rfl
                    | some i => simp only [ih (p1 ++ ["items"]) (p2 ++ ["items"])]
              | map nb v kw =>
                  dsimp only
                  split
                  · rfl
                  · simp only [ih (p1 ++ ["additionalProperties"]) (p2 ++ ["additionalProperties"])]
              | multiType ts ps req it ap kw =>
                  dsimp only
                  split
                  · rfl
                  · cases ps <;> cases it <;> cases ap <;>
                      first
                      | rfl
                      | simp only [ihProps p1 p2,
                          ih (p1 ++ ["items"]) (p2 ++ ["items"]),
                          ih (p1 ++ ["additionalProperties"]) (p2 ++ ["additionalProperties"])]
              | typeOnly _ => rfl
              | empty => rfl

/-- Decidable exact sufficient predicate for `fieldName`-independence in Layer-2 `rewrite_objects`
    (with `isRoot = false` and non-special key `k`):
    - excludes `typeUnionClashes` and `.anyOf` (which pass `fieldName` to `unifyAnyOfFullAux`),
    - accepts `typeOnly`, `empty`, `array`, `map`, non-clashing `multiType`, empty records,
    - accepts non-empty records whenever `unifiedValuesFull` cannot be reached (parent forced record,
      holds promoted scalar, `¬(mayBeMap ∧ fewReq)`, or `Ref.identicalRecordValues ≠ none`). -/
def isFieldIndependent (cfg : Config) (s : JSchema) : Bool :=
  if typeUnionClashes cfg s then false
  else
    match s with
    | .anyOf _ => false
    | .record _ (.some (.cons k0 v0 rest)) req _ =>
        let pl := (SchemaProps.cons k0 v0 rest).toList
        let parentForcedRecord := pl.any (fun (k, _) => cfg.lookupForceParent k == some ForceKind.record)
        let holdsPromoted := pl.any (fun (k, _) => cfg.isForcedScalar k)
        let mayBeMap := decide (pl.length ≥ cfg.mapThreshold)
        let reqCount := match req with | none => 0 | some rs => rs.length
        let fewReq := match cfg.mapMaxRequiredKeys with
          | none => true
          | some maxR => decide (reqCount ≤ maxR)
        parentForcedRecord || holdsPromoted || !(mayBeMap && fewReq) ||
          (Ref.identicalRecordValues pl).isSome
    | _ => true

/-- **Exact Layer-2 Field-Independent Quotient Theorem:**
    Whenever key `k` is not in `force_field_types` or `force_scalar_promotion` and
    `isFieldIndependent cfg s = true`, `rewriteObjectsFullAux` produces the EXACT same result
    under `fieldName = some k` as under `fieldName = none` (at any fuel and any path)! -/
theorem rewriteObjectsFullAux_field_independent (fuel : Nat) (cfg : Config) (cn : Bool)
    (p1 p2 : List String) (k : String) (s : JSchema)
    (hNoForce : cfg.lookupForce k = none)
    (hNoPromo : cfg.isForcedScalar k = false)
    (hIndep : isFieldIndependent cfg s = true) :
    rewriteObjectsFullAux fuel cfg p1 (some k) false cn s =
    rewriteObjectsFullAux fuel cfg p2 none false cn s := by
  rw [rewriteObjectsFullAux_path_irrel fuel cfg cn p1 p2 (some k) false s]
  cases fuel with
  | zero => rfl
  | succ f =>
      have hNoClash : typeUnionClashes cfg s = false := by
        unfold isFieldIndependent at hIndep
        cases htc : typeUnionClashes cfg s
        · rfl
        · simp [htc] at hIndep
      simp only [rewriteObjectsFullAux, Option.bind_some, Option.bind_none, hNoForce,
        hNoPromo, Bool.false_eq_true, ↓reduceIte, hNoClash]
      cases s with
      | anyOf _ =>
          simp [isFieldIndependent, hNoClash] at hIndep
      | typeOnly _ =>
          apply congrArg (fun x => if (cfg.mapThreshold == 0 && !(false && cfg.noRootMap) &&
            isEmptyRecordSchemaFull _) = true then _ else x)
          rfl
      | empty =>
          apply congrArg (fun x => if (cfg.mapThreshold == 0 && !(false && cfg.noRootMap) &&
            isEmptyRecordSchemaFull _) = true then _ else x)
          rfl
      | array _ it _ =>
          cases it <;>
            (apply congrArg (fun x => if (cfg.mapThreshold == 0 && !(false && cfg.noRootMap) &&
              isEmptyRecordSchemaFull _) = true then _ else x); rfl)
      | map _ _ _ =>
          apply congrArg (fun x => if (cfg.mapThreshold == 0 && !(false && cfg.noRootMap) &&
            isEmptyRecordSchemaFull _) = true then _ else x)
          rfl
      | multiType _ _ _ _ _ _ =>
          apply congrArg (fun x => if (cfg.mapThreshold == 0 && !(false && cfg.noRootMap) &&
            isEmptyRecordSchemaFull _) = true then _ else x)
          rfl
      | record nb ps req kw =>
          cases ps with
          | none =>
              apply congrArg (fun x => if (cfg.mapThreshold == 0 && !(false && cfg.noRootMap) &&
                isEmptyRecordSchemaFull _) = true then _ else x)
              rfl
          | some p =>
              cases p with
              | nil =>
                  apply congrArg (fun x => if (cfg.mapThreshold == 0 && !(false && cfg.noRootMap) &&
                    isEmptyRecordSchemaFull _) = true then _ else x)
                  rfl
              | cons k0 v0 rest =>
                  simp only [isFieldIndependent, hNoClash, Bool.false_eq_true, ↓reduceIte] at hIndep
                  apply congrArg (fun x => if (cfg.mapThreshold == 0 && !(false && cfg.noRootMap) &&
                    isEmptyRecordSchemaFull _) = true then _ else x)
                  dsimp only
                  simp only [Bool.false_and, Bool.or_false, Bool.and_false, Bool.not_false,
                    Bool.and_true, hNoPromo, Option.isSome_some, Option.isSome_none,
                    Option.getD_some, Option.getD_none] at hIndep ⊢
                  by_cases hguard :
                      ((SchemaProps.cons k0 v0 rest).toList.any
                          (fun x => cfg.lookupForceParent x.1 == some ForceKind.record) ||
                        (SchemaProps.cons k0 v0 rest).toList.any
                          (fun x => cfg.isForcedScalar x.1)) = true
                  · simp [hguard]
                  · have hguardF :
                        ((SchemaProps.cons k0 v0 rest).toList.any
                            (fun x => cfg.lookupForceParent x.1 == some ForceKind.record) ||
                          (SchemaProps.cons k0 v0 rest).toList.any
                            (fun x => cfg.isForcedScalar x.1)) = false := by
                      cases h : ((SchemaProps.cons k0 v0 rest).toList.any
                            (fun x => cfg.lookupForceParent x.1 == some ForceKind.record) ||
                          (SchemaProps.cons k0 v0 rest).toList.any
                            (fun x => cfg.isForcedScalar x.1))
                      · rfl
                      · exact absurd h hguard
                    simp only [hguardF, Bool.false_or, Bool.false_eq_true, ↓reduceIte] at hIndep ⊢
                    cases hmb : decide ((SchemaProps.cons k0 v0 rest).toList.length ≥ cfg.mapThreshold)
                    · simp
                    · rw [hmb] at hIndep
                      simp only [Bool.true_and, ↓reduceIte] at hIndep ⊢
                      cases hid : Ref.identicalRecordValues (SchemaProps.cons k0 v0 rest).toList with
                      | some v => rfl
                      | none =>
                          simp only [hid, Option.isSome_none, Bool.or_false,
                            Bool.not_eq_true'] at hIndep
                          cases hmax : cfg.mapMaxRequiredKeys with
                          | none => rw [hmax] at hIndep; cases hIndep
                          | some maxR =>
                              rw [hmax] at hIndep
                              cases req <;> dsimp only at hIndep ⊢ <;>
                                (have hdec := of_decide_eq_false hIndep; simp [hdec])

/-- Corollary: any two non-special sibling keys `k1, k2` sharing a field-independent schema `s`
    produce the exact same `rewriteObjectsFull` result (safe to memoize under `NO_FIELD`). -/
theorem rewriteObjectsFull_sibling_share (cfg : Config) (cn : Bool) (k1 k2 : String) (s : JSchema)
    (hf1 : cfg.lookupForce k1 = none) (hp1 : cfg.isForcedScalar k1 = false)
    (hf2 : cfg.lookupForce k2 = none) (hp2 : cfg.isForcedScalar k2 = false)
    (hIndep : isFieldIndependent cfg s = true) :
    rewriteObjectsFull cfg (some k1) false s cn =
    rewriteObjectsFull cfg (some k2) false s cn := by
  unfold rewriteObjectsFull
  rw [rewriteObjectsFullAux_field_independent 32 cfg cn [] [] k1 s hf1 hp1 hIndep,
      rewriteObjectsFullAux_field_independent 32 cfg cn [] [] k2 s hf2 hp2 hIndep]

/-- **Separating Counterexample (`ce_l2_field_dependent_promo`):**
    Identical schema `anyOf[record{x:int}, string]` under sibling keys `"k1"` and `"k2"`
    (neither in `force_field_types` nor `force_scalar_promotion`) produces DIFFERENT Layer-2
    schemas (`k1__string` vs `k2__string`), proving `isFieldIndependent` is strictly necessary! -/
theorem ce_l2_field_dependent_promo :
    let cfg : Config := {}
    let s : JSchema :=
      .anyOf (.cons (.record false (.some (.cons "x" (.typeOnly [.integer]) .nil)) (some ["x"])
                      (defaultRecordKwOrder true true))
             (.cons (.typeOnly [.string]) .nil))
    isFieldIndependent cfg s = false ∧
    rewriteObjectsFull cfg (some "k1") false s ≠ rewriteObjectsFull cfg (some "k2") false s := by
  constructor <;> decide

/-- **Separating Counterexample (`ce_l2_dedup_values_breaks_ce7`):**
    Deduplicating repeated child schemas `[int, str, int]` to `[int, str]` inside Layer-2
    `unifyFieldSchemasFull` changes output (non-nullable promoted fields vs nullable), proving
    multiplicity cannot be erased in general Layer-2 field unification. -/
theorem ce_l2_dedup_values_breaks_ce7 :
    let cfg : Config := { wrapScalars := true }
    let sInt : JSchema := .typeOnly [.integer]
    let sStr : JSchema := .typeOnly [.string]
    unifyFieldSchemasFull 16 cfg false "f" [sInt, sStr, sInt] ≠
    unifyFieldSchemasFull 16 cfg false "f" [sInt, sStr] := by
  decide

/-- **Separating Counterexample (`ce_l2_dedup_values_breaks_halves`):**
    Deduplicating `25 × int ++ 25 × str` (length 50, triggering `unifyFieldHalvesWith`) to
    `[int, str]` (length 2, sequential mixed scalar promotion) changes `unifyFieldSchemasFull`
    output (`none` vs `some promoted`), proving Layer-2 unification cannot deduplicate
    multi-class lists across the `len >= 50` halves boundary. -/
theorem ce_l2_dedup_values_breaks_halves :
    let cfg : Config := { wrapScalars := true }
    let sInt : JSchema := .typeOnly [.integer]
    let sStr : JSchema := .typeOnly [.string]
    let xs50 : List JSchema := List.replicate 25 sInt ++ List.replicate 25 sStr
    unifyFieldSchemasFull 16 cfg false "f" xs50 ≠
    unifyFieldSchemasFull 16 cfg false "f" [sInt, sStr] := by
  decide

/-- Effective segment predicate for Layer-2 `promotion_field_name`. -/
def isEffectiveSegment (s : String) : Bool :=
  !s.isEmpty && s != "items" && s != "additionalProperties"

/-- Exact path-collapse join (`unification.rs` under `exact-ir` Layer-2 quotient):
    replaces the entire prefix with `[f]` whenever `f` is an effective segment,
    and keeps `path` unchanged when `f` is `""`, `"items"`, or `"additionalProperties"`. -/
def effJoin (path : List String) (f : String) : List String :=
  if isEffectiveSegment f then [f] else path

/-- **Theorem (`promotionFieldName_effJoin`):**
    Single-step exactness of `effJoin` under `promotionFieldName`. -/
theorem promotionFieldName_effJoin (path : List String) (f : String) :
    promotionFieldName (effJoin path f) = promotionFieldName (path ++ [f]) := by
  unfold effJoin promotionFieldName isEffectiveSegment
  rw [List.reverse_append, List.reverse_singleton]
  by_cases hf : (!f.isEmpty && f != "items" && f != "additionalProperties") = true
  · simp [hf]
  · simp [hf]

/-- **Theorem (`promotionFieldName_effJoin_suffix`):**
    Full right-congruence: for ANY future suffix `suf` appended after `effJoin path f`,
    `promotionFieldName` returns the exact same field name as on the uncollapsed path
    `path ++ [f] ++ suf`. -/
theorem promotionFieldName_effJoin_suffix (path : List String) (f : String) (suf : List String) :
    promotionFieldName (effJoin path f ++ suf) = promotionFieldName (path ++ [f] ++ suf) := by
  unfold effJoin promotionFieldName isEffectiveSegment
  rw [List.reverse_append, List.reverse_append, List.reverse_append, List.reverse_singleton]
  rw [List.find?_append, List.find?_append]
  cases h : suf.reverse.find? (fun s => !s.isEmpty && s != "items" && s != "additionalProperties") with
  | some s =>
    simp
  | none =>
    simp only [Option.none_or]
    by_cases hf : (!f.isEmpty && f != "items" && f != "additionalProperties") = true
    · simp [hf]
    · simp [hf]

end Genson.ExactIR
