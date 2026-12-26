import Genson.Syntax
import Genson.OrderBand
import Genson.Reference

/-!
# `Genson.Algebra`: Replacement Sufficient-Statistics Algebra for `genson-core`

Defines a pure, order-separating summary algebra `(Summary, empty, combine, toBaseSchema,
finalize)` with zero `Typeless` node, zero `extraKeywords` pollution, and canonical strictly
sorted `required` sets.

All theorems are proved in pure core Lean 4 (zero `sorry`, zero `admit`, standard axioms only):
1. **Invariant preservation:** `Summary.wf_empty`, `Summary.wf_ofVal_all`, `Summary.wf_combine`, `Summary.wf_fold`.
2. **Exact Left-Regular Band with Identity** (including exact property & compound order):
   `Summary.combine_empty_left`, `Summary.combine_empty_right`, `Summary.combine_assoc`,
   `Summary.combine_idem`, `Summary.combine_left_regular`.
3. **Arbitrary partition & tree-reduction exactness:** `Summary.fold_append`, `Summary.fold_partition`,
   `Summary.treeReduce_eq_fold`, `Summary.finalize_partition_exact`.
4. **Exact row/subtree deduplication:** `Summary.fold_dedupFirst_eq`, `Summary.fold_dedupBySummary_eq`,
   `Summary.finalize_dedup_exact`.
5. **Semantic quotient (`SemEq`) — Commutative Idempotent Monoid:**
   `Summary.semEq_refl`, `Summary.semEq_symm`, `Summary.semEq_trans`,
   `Summary.combine_congr_semEq`, `Summary.combine_comm_semEq`, `Summary.fold_perm_semEq`,
   `Summary.canonical_eq_of_semEq`, `Summary.canonical_combine_comm`.
6. **Soundness:** `Summary.fold_sound` (every input document is strictly accepted by `toBaseSchema`).
7. **Exact equivalence to shipped sequential builder (`Ref.shippedSeqBuild`):**
   `Simulates`, `toBaseSchema_fold_eq_shippedSeq`, `finalize_treeReduce_eq_shippedSeq`.
8. **Conditional early-commitment:** `early_map_commit_homogeneous_exact`.
-/

namespace Genson

/-! ## 1. Pure mutual inductive `Summary` types (no nested `Option`/`List`) -/

mutual
/-- Sufficient statistic for schema inference over an ordered sequence of JSON documents.
    Separates order-sensitive presentation metadata (`compoundOrder`, `PropList` order)
    from order-insensitive semantic facts (`seenNull`, `seenBool`, `seenNum`, `seenStr`,
    property key membership, and strictly sorted `req`). -/
inductive Summary where
  | mk (seenNull : Bool) (seenBool : Bool) (seenNum : Option NumKind) (seenStr : Bool)
      (arr : ArrOpt) (obj : ObjOpt) (compoundOrder : List CompoundTag)
  deriving DecidableEq, Repr

inductive ArrOpt where
  | none
  | some (items : Summary)
  deriving DecidableEq, Repr

inductive ObjOpt where
  | none
  | some (props : PropList) (req : List String)
  deriving DecidableEq, Repr

inductive PropList where
  | nil
  | cons (key : String) (val : Summary) (tail : PropList)
  deriving DecidableEq, Repr
end

namespace Summary

def empty : Summary := .mk false false none false .none .none []

def seenNull : Summary → Bool | .mk b _ _ _ _ _ _ => b
def seenBool : Summary → Bool | .mk _ b _ _ _ _ _ => b
def seenNum : Summary → Option NumKind | .mk _ _ n _ _ _ _ => n
def seenStr : Summary → Bool | .mk _ _ _ b _ _ _ => b
def arr : Summary → ArrOpt | .mk _ _ _ _ a _ _ => a
def obj : Summary → ObjOpt | .mk _ _ _ _ _ o _ => o
def compoundOrder : Summary → List CompoundTag | .mk _ _ _ _ _ _ c => c

def singletonNull : Summary := .mk true false none false .none .none []
def singletonBool : Summary := .mk false true none false .none .none []
def singletonNum (k : NumKind) : Summary := .mk false false (some k) false .none .none []
def singletonStr : Summary := .mk false false none true .none .none []
def singletonArr (items : Summary) : Summary := .mk false false none false (.some items) .none [.arr]
def singletonObj (props : PropList) (req : List String) : Summary :=
  .mk false false none false .none (.some props req) [.obj]

end Summary

namespace ArrOpt
def isSome : ArrOpt → Bool | .none => false | .some _ => true
end ArrOpt

namespace ObjOpt
def isSome : ObjOpt → Bool | .none => false | .some _ _ => true
end ObjOpt

namespace PropList

def len : PropList → Nat
  | .nil => 0
  | .cons _ _ t => 1 + len t

def hasKey (k : String) : PropList → Bool
  | .nil => false
  | .cons k' _ t => (k == k') || hasKey k t

def keys : PropList → List String
  | .nil => []
  | .cons k _ t => k :: keys t

def lookup (k : String) : PropList → Option Summary
  | .nil => none
  | .cons k' v t => if k == k' then some v else lookup k t

def isEmpty : PropList → Bool
  | .nil => true
  | .cons _ _ _ => false

def NoDupKeys : PropList → Prop
  | .nil => True
  | .cons k _ t => t.hasKey k = false ∧ NoDupKeys t

def ofList : List (String × Summary) → PropList
  | [] => .nil
  | (k, v) :: t => .cons k v (ofList t)

def toList : PropList → List (String × Summary)
  | .nil => []
  | .cons k v t => (k, v) :: toList t

theorem ind_len {P : PropList → Prop} (hnil : P .nil)
    (hcons : ∀ k v t, P t → P (.cons k v t)) (p : PropList) : P p := by
  have h : ∀ (n : Nat) (q : PropList), q.len ≤ n → P q := by
    intro n; induction n with
    | zero =>
        intro q hq; cases q with
        | nil => exact hnil
        | cons _ _ _ => simp [len] at hq
    | succ n ih =>
        intro q hq; cases q with
        | nil => exact hnil
        | cons k v t => exact hcons k v t (ih t (by simp [len] at hq; omega))
  exact h p.len p (Nat.le_refl _)

theorem hasKey_iff_mem_keys (k : String) (ps : PropList) :
    ps.hasKey k = true ↔ k ∈ ps.keys := by
  apply ind_len (P := fun q => q.hasKey k = true ↔ k ∈ q.keys) _ _ ps
  · simp [hasKey, keys]
  · intro k' _ t ih
    rw [hasKey, keys, Bool.or_eq_true, beq_iff_eq, List.mem_cons, ih]

theorem hasKey_false_iff_not_mem (k : String) (ps : PropList) :
    ps.hasKey k = false ↔ k ∉ ps.keys := by
  rw [← hasKey_iff_mem_keys]
  cases ps.hasKey k <;> simp

theorem lookup_some_hasKey {k : String} {v : Summary} {ps : PropList}
    (h : ps.lookup k = some v) : ps.hasKey k = true := by
  have hP : ∀ q : PropList, q.lookup k = some v → q.hasKey k = true := by
    apply ind_len
    · intro h'; simp [lookup] at h'
    · intro k' v' t ih h'
      simp only [lookup] at h'
      by_cases hk : k == k'
      · simp [hasKey, hk]
      · simp only [hk, Bool.false_eq_true, ↓reduceIte] at h'
        simp [hasKey, hk, ih h']
  exact hP ps h

theorem lookup_none_iff_hasKey_false (k : String) (ps : PropList) :
    ps.lookup k = none ↔ ps.hasKey k = false := by
  apply ind_len (P := fun q => q.lookup k = none ↔ q.hasKey k = false) _ _ ps
  · simp [lookup, hasKey]
  · intro k' v' t ih
    simp only [lookup, hasKey]
    by_cases hk : k == k' <;> simp [hk, ih]

theorem lookup_isSome_iff_hasKey (k : String) (ps : PropList) :
    (ps.lookup k).isSome = true ↔ ps.hasKey k = true := by
  cases h : ps.lookup k with
  | none => simp [(lookup_none_iff_hasKey_false k ps).mp h]
  | some _ => simp [lookup_some_hasKey h]

theorem lookup_some_mem_keys {k : String} {v : Summary} {ps : PropList}
    (h : ps.lookup k = some v) : k ∈ ps.keys :=
  (hasKey_iff_mem_keys k ps).mp (lookup_some_hasKey h)

end PropList

/-! ## 2. `combine` and `ofVal` (structurally recursive, zero fuel) -/

mutual
/-- Left-regular band combination `s₁ ⊕ s₂` preserving first-seen property & compound order. -/
def Summary.combine : Summary → Summary → Summary
  | .mk n1 b1 num1 st1 a1 o1 c1, .mk n2 b2 num2 st2 a2 o2 c2 =>
      .mk (n1 || n2) (b1 || b2) (optNumJoin num1 num2) (st1 || st2)
          (ArrOpt.combine a1 a2) (ObjOpt.combine o1 o2) (mergeKeys c1 c2)

def ArrOpt.combine : ArrOpt → ArrOpt → ArrOpt
  | .none, a => a
  | a, .none => a
  | .some i1, .some i2 => .some (Summary.combine i1 i2)

def ObjOpt.combine : ObjOpt → ObjOpt → ObjOpt
  | .none, o => o
  | o, .none => o
  | .some p1 r1, .some p2 r2 =>
      .some (PropList.merge p1 p2) (reqInter r1 r2)

def PropList.insertOrMerge (k : String) (v : Summary) : PropList → PropList
  | .nil => .cons k v .nil
  | .cons k' v' t =>
      if k == k' then .cons k' (Summary.combine v' v) t
      else .cons k' v' (PropList.insertOrMerge k v t)

def PropList.merge (p1 p2 : PropList) : PropList :=
  match p2 with
  | .nil => p1
  | .cons k v t => PropList.merge (PropList.insertOrMerge k v p1) t
end

@[simp] theorem ArrOpt.combine_none_left (a : ArrOpt) : ArrOpt.combine .none a = a := by
  rw [ArrOpt.combine]
@[simp] theorem ArrOpt.combine_none_right (a : ArrOpt) : ArrOpt.combine a .none = a := by
  cases a <;> simp [ArrOpt.combine]
@[simp] theorem ArrOpt.combine_some (i1 i2 : Summary) :
    ArrOpt.combine (.some i1) (.some i2) = .some (Summary.combine i1 i2) := by
  rw [ArrOpt.combine]

@[simp] theorem ObjOpt.combine_none_left (o : ObjOpt) : ObjOpt.combine .none o = o := by
  rw [ObjOpt.combine]
@[simp] theorem ObjOpt.combine_none_right (o : ObjOpt) : ObjOpt.combine o .none = o := by
  cases o <;> simp [ObjOpt.combine]
@[simp] theorem ObjOpt.combine_some (p1 p2 : PropList) (r1 r2 : List String) :
    ObjOpt.combine (.some p1 r1) (.some p2 r2) = .some (PropList.merge p1 p2) (reqInter r1 r2) := by
  rw [ObjOpt.combine]

@[simp] theorem Summary.combine_mk (n1 b1 : Bool) (num1 : Option NumKind) (st1 : Bool)
    (a1 : ArrOpt) (o1 : ObjOpt) (c1 : List CompoundTag)
    (n2 b2 : Bool) (num2 : Option NumKind) (st2 : Bool)
    (a2 : ArrOpt) (o2 : ObjOpt) (c2 : List CompoundTag) :
    Summary.combine (.mk n1 b1 num1 st1 a1 o1 c1) (.mk n2 b2 num2 st2 a2 o2 c2) =
      .mk (n1 || n2) (b1 || b2) (optNumJoin num1 num2) (st1 || st2)
          (ArrOpt.combine a1 a2) (ObjOpt.combine o1 o2) (mergeKeys c1 c2) := by
  rw [Summary.combine]

@[simp] theorem PropList.merge_nil (p : PropList) : PropList.merge p .nil = p := by
  rw [PropList.merge]
@[simp] theorem PropList.merge_cons (p1 : PropList) (k : String) (v : Summary) (t : PropList) :
    PropList.merge p1 (.cons k v t) = PropList.merge (PropList.insertOrMerge k v p1) t := by
  rw [PropList.merge]

@[simp] theorem PropList.insertOrMerge_nil (k : String) (v : Summary) :
    PropList.insertOrMerge k v .nil = .cons k v .nil := by
  rw [PropList.insertOrMerge]
@[simp] theorem PropList.insertOrMerge_cons (k : String) (v : Summary)
    (k' : String) (v' : Summary) (t : PropList) :
    PropList.insertOrMerge k v (.cons k' v' t) =
      if k == k' then .cons k' (Summary.combine v' v) t
      else .cons k' v' (PropList.insertOrMerge k v t) := by
  rw [PropList.insertOrMerge]

mutual
/-- Construct the exact singleton `Summary` of a single JSON value.
    Duplicate keys within an object merge into the first occurrence in document order. -/
def Summary.ofVal : JVal → Summary
  | .null => .singletonNull
  | .bool _ => .singletonBool
  | .int _ => .singletonNum .int
  | .float _ => .singletonNum .float
  | .str _ => .singletonStr
  | .arr items => .singletonArr (Summary.ofValList items)
  | .obj fields =>
      let props := Summary.ofFieldList fields .nil
      let req := sortStrings fields.keys
      .singletonObj props req

def Summary.ofValList : JValList → Summary
  | .nil => .empty
  | .cons h t => Summary.combine (Summary.ofVal h) (Summary.ofValList t)

def Summary.ofFieldList (fs : JFieldList) (acc : PropList) : PropList :=
  match fs with
  | .nil => acc
  | .cons k v t => Summary.ofFieldList t (PropList.insertOrMerge k (Summary.ofVal v) acc)
end

@[simp] theorem Summary.ofVal_null : Summary.ofVal .null = .singletonNull := by rw [Summary.ofVal]
@[simp] theorem Summary.ofVal_bool (b : Bool) : Summary.ofVal (.bool b) = .singletonBool := by rw [Summary.ofVal]
@[simp] theorem Summary.ofVal_int (n : Int) : Summary.ofVal (.int n) = .singletonNum .int := by rw [Summary.ofVal]
@[simp] theorem Summary.ofVal_float (r : String) : Summary.ofVal (.float r) = .singletonNum .float := by rw [Summary.ofVal]
@[simp] theorem Summary.ofVal_str (s : String) : Summary.ofVal (.str s) = .singletonStr := by rw [Summary.ofVal]
@[simp] theorem Summary.ofVal_arr (items : JValList) :
    Summary.ofVal (.arr items) = .singletonArr (Summary.ofValList items) := by rw [Summary.ofVal]
@[simp] theorem Summary.ofVal_obj (fs : JFieldList) :
    Summary.ofVal (.obj fs) = .singletonObj (Summary.ofFieldList fs .nil) (sortStrings fs.keys) := by
  rw [Summary.ofVal]

@[simp] theorem Summary.ofValList_nil : Summary.ofValList .nil = .empty := by rw [Summary.ofValList]
@[simp] theorem Summary.ofValList_cons (h : JVal) (t : JValList) :
    Summary.ofValList (.cons h t) = Summary.combine (Summary.ofVal h) (Summary.ofValList t) := by
  rw [Summary.ofValList]

@[simp] theorem Summary.ofFieldList_nil (acc : PropList) :
    Summary.ofFieldList .nil acc = acc := by rw [Summary.ofFieldList]
@[simp] theorem Summary.ofFieldList_cons (k : String) (v : JVal) (t : JFieldList) (acc : PropList) :
    Summary.ofFieldList (.cons k v t) acc =
      Summary.ofFieldList t (PropList.insertOrMerge k (Summary.ofVal v) acc) := by
  rw [Summary.ofFieldList]

/-- Left fold over an ordered sequence of JSON documents. -/
def Summary.fold (docs : List JVal) : Summary :=
  docs.foldl (fun acc v => Summary.combine acc (Summary.ofVal v)) .empty

/-! ## 3. Well-Formedness Invariant `WF` -/

mutual
def Summary.WF : Summary → Prop
  | .mk _ _ _ _ a o c =>
      c.Nodup ∧
      (.arr ∈ c ↔ a.isSome = true) ∧
      (.obj ∈ c ↔ o.isSome = true) ∧
      ArrOpt.WF a ∧
      ObjOpt.WF o

def ArrOpt.WF : ArrOpt → Prop
  | .none => True
  | .some items => Summary.WF items

def ObjOpt.WF : ObjOpt → Prop
  | .none => True
  | .some props req =>
      PropList.WF props ∧
      SortedLT req ∧
      (∀ k ∈ req, props.hasKey k = true)

def PropList.WF : PropList → Prop
  | .nil => True
  | .cons k v t =>
      t.hasKey k = false ∧ Summary.WF v ∧ PropList.WF t
end

/-! ## 4. Key-order and lookup lemmas for `insertOrMerge` and `merge` -/

theorem PropList.hasKey_insertOrMerge (k x : String) (v : Summary) (p : PropList) :
    (PropList.insertOrMerge k v p).hasKey x = ((x == k) || p.hasKey x) := by
  apply ind_len (P := fun q => (PropList.insertOrMerge k v q).hasKey x = ((x == k) || q.hasKey x)) _ _ p
  · simp [hasKey]
  · intro k' v' t ih
    simp only [insertOrMerge_cons]
    by_cases hkk' : k == k'
    · have hk : k = k' := beq_iff_eq.mp hkk'; subst hk
      simp only [beq_self_eq_true, ↓reduceIte, hasKey]
      cases (x == k) <;> simp
    · simp only [hkk', Bool.false_eq_true, ↓reduceIte, hasKey, ih]
      cases (x == k') <;> cases (x == k) <;> simp

theorem PropList.keys_insertOrMerge_of_hasKey_false {k : String} (v : Summary) {p : PropList}
    (hf : p.hasKey k = false) :
    (PropList.insertOrMerge k v p).keys = p.keys ++ [k] := by
  have hP : ∀ q : PropList, q.hasKey k = false → (PropList.insertOrMerge k v q).keys = q.keys ++ [k] := by
    apply ind_len
    · intro _; simp [keys]
    · intro k' v' t ih h
      simp only [hasKey, Bool.or_eq_false_iff] at h
      simp [h.1, keys, ih h.2]
  exact hP p hf

theorem PropList.keys_insertOrMerge_of_hasKey_true {k : String} (v : Summary) {p : PropList}
    (ht : p.hasKey k = true) :
    (PropList.insertOrMerge k v p).keys = p.keys := by
  have hP : ∀ q : PropList, q.hasKey k = true → (PropList.insertOrMerge k v q).keys = q.keys := by
    apply ind_len
    · intro h; simp [hasKey] at h
    · intro k' v' t ih h
      simp only [insertOrMerge_cons]
      by_cases hkk' : k == k'
      · simp [hkk', keys]
      · simp only [hasKey, hkk', Bool.false_or] at h
        simp [hkk', keys, ih h]
  exact hP p ht

theorem PropList.keys_insertOrMerge (k : String) (v : Summary) (p : PropList) :
    (PropList.insertOrMerge k v p).keys = mergeKeys p.keys [k] := by
  cases h : p.hasKey k with
  | false =>
      rw [keys_insertOrMerge_of_hasKey_false v h]
      have hnm : k ∉ p.keys := (hasKey_false_iff_not_mem k p).mp h
      simp [mergeKeys, hnm]
  | true =>
      rw [keys_insertOrMerge_of_hasKey_true v h]
      have hm : k ∈ p.keys := (hasKey_iff_mem_keys k p).mp h
      simp [mergeKeys, hm]

/-- Under `p2.NoDupKeys`, `PropList.merge` preserves the exact first-seen `mergeKeys` order. -/
theorem PropList.keys_merge (p1 p2 : PropList) (hnd2 : p2.NoDupKeys) :
    (PropList.merge p1 p2).keys = mergeKeys p1.keys p2.keys := by
  have hP : ∀ (q2 : PropList), q2.NoDupKeys → ∀ (q1 : PropList),
      (PropList.merge q1 q2).keys = mergeKeys q1.keys q2.keys := by
    apply ind_len
    · intro _ q1; simp [keys]
    · intro k v t ih hnd q1
      have hnm : k ∉ t.keys := (hasKey_false_iff_not_mem k t).mp hnd.1
      simp only [merge_cons, keys]
      rw [ih hnd.2 (PropList.insertOrMerge k v q1), keys_insertOrMerge, mergeKeys_assoc]
      have hmk : mergeKeys [k] t.keys = k :: t.keys := by
        unfold mergeKeys
        have hfilt : t.keys.filter (fun x => !([k].contains x)) = t.keys := by
          rw [List.filter_eq_self]
          intro x hx
          have hne : x ≠ k := fun heq => hnm (heq ▸ hx)
          simp [hne]
        rw [hfilt]; rfl
      rw [hmk]
  exact hP p2 hnd2 p1

theorem PropList.hasKey_merge (k : String) (p1 p2 : PropList) (hnd2 : p2.NoDupKeys) :
    (PropList.merge p1 p2).hasKey k = (p1.hasKey k || p2.hasKey k) := by
  cases h : (PropList.merge p1 p2).hasKey k with
  | true =>
      have hm := (hasKey_iff_mem_keys k _).mp h
      rw [keys_merge p1 p2 hnd2, mem_mergeKeys] at hm
      rcases hm with h1 | h2
      · simp [(hasKey_iff_mem_keys k p1).mpr h1]
      · simp [(hasKey_iff_mem_keys k p2).mpr h2]
  | false =>
      have hnm := (hasKey_false_iff_not_mem k _).mp h
      rw [keys_merge p1 p2 hnd2, mem_mergeKeys] at hnm
      have h1 : p1.hasKey k = false :=
        (hasKey_false_iff_not_mem k p1).mpr (fun hm => hnm (Or.inl hm))
      have h2 : p2.hasKey k = false :=
        (hasKey_false_iff_not_mem k p2).mpr (fun hm => hnm (Or.inr hm))
      simp [h1, h2]

theorem PropList.lookup_insertOrMerge_eq (k : String) (v : Summary) (p : PropList) :
    (PropList.insertOrMerge k v p).lookup k =
      match p.lookup k with
      | none => some v
      | some v' => some (Summary.combine v' v) := by
  apply ind_len (P := fun q => (PropList.insertOrMerge k v q).lookup k =
      match q.lookup k with | none => some v | some v' => some (Summary.combine v' v)) _ _ p
  · simp [lookup]
  · intro k' v' t ih
    simp only [insertOrMerge_cons, lookup]
    cases hkk' : (k == k')
    · simp only [Bool.false_eq_true, ↓reduceIte, lookup, hkk', ih]
    · have hk : k = k' := beq_iff_eq.mp hkk'; subst hk
      simp [lookup]

theorem PropList.lookup_insertOrMerge_ne {k x : String} (hne : x ≠ k) (v : Summary) (p : PropList) :
    (PropList.insertOrMerge k v p).lookup x = p.lookup x := by
  apply ind_len (P := fun q => (PropList.insertOrMerge k v q).lookup x = q.lookup x) _ _ p
  · simp [lookup, beq_false_of_ne hne]
  · intro k' v' t ih
    simp only [insertOrMerge_cons]
    by_cases hkk' : k == k'
    · have hk : k = k' := beq_iff_eq.mp hkk'; subst hk
      simp [lookup, beq_false_of_ne hne]
    · simp only [hkk', Bool.false_eq_true, ↓reduceIte, lookup]
      by_cases hxk' : x == k' <;> simp [hxk', ih]

theorem PropList.lookup_merge (k : String) (p1 p2 : PropList) (hnd2 : p2.NoDupKeys) :
    (PropList.merge p1 p2).lookup k =
      match p1.lookup k, p2.lookup k with
      | none, v2 => v2
      | v1, none => v1
      | some v1, some v2 => some (Summary.combine v1 v2) := by
  have hP : ∀ (q2 : PropList), q2.NoDupKeys → ∀ (q1 : PropList),
      (PropList.merge q1 q2).lookup k =
        match q1.lookup k, q2.lookup k with
        | none, v2 => v2
        | v1, none => v1
        | some v1, some v2 => some (Summary.combine v1 v2) := by
    apply ind_len
    · intro _ q1; simp only [merge_nil, lookup]; cases q1.lookup k <;> rfl
    · intro k2 v2 t ih hnd q1
      simp only [merge_cons]
      rw [ih hnd.2 (PropList.insertOrMerge k2 v2 q1)]
      by_cases hk : k == k2
      · have hkeq : k = k2 := beq_iff_eq.mp hk; subst hkeq
        have hnone : t.lookup k = none := (lookup_none_iff_hasKey_false k t).mpr hnd.1
        rw [lookup_insertOrMerge_eq, hnone]
        simp only [lookup, beq_self_eq_true, ↓reduceIte]
        cases q1.lookup k <;> rfl
      · have hne : k ≠ k2 := fun heq => by subst heq; simp at hk
        rw [lookup_insertOrMerge_ne hne]
        simp only [lookup, hk, Bool.false_eq_true, ↓reduceIte]
  exact hP p2 hnd2 p1

theorem PropList.ext_keys_lookup {p1 p2 : PropList}
    (h1 : p1.NoDupKeys) (h2 : p2.NoDupKeys)
    (hkeys : p1.keys = p2.keys)
    (hlook : ∀ k, p1.lookup k = p2.lookup k) : p1 = p2 := by
  have hP : ∀ (q1 : PropList), q1.NoDupKeys → ∀ (q2 : PropList), q2.NoDupKeys →
      q1.keys = q2.keys → (∀ k, q1.lookup k = q2.lookup k) → q1 = q2 := by
    apply ind_len
    · intro _ q2 _ hk _
      cases q2 with | nil => rfl | cons _ _ _ => simp [keys] at hk
    · intro k1 v1 t1 ih h1' q2 h2' hk hl
      cases q2 with
      | nil => simp [keys] at hk
      | cons k2 v2 t2 =>
          simp only [keys, List.cons.injEq] at hk
          obtain ⟨hkeq, htkeys⟩ := hk; subst hkeq
          have hv : v1 = v2 := by have := hl k1; simp [lookup] at this; exact this
          subst hv; congr 1
          apply ih h1'.2 t2 h2'.2 htkeys
          intro k
          by_cases hkk : k == k1
          · have heq : k = k1 := beq_iff_eq.mp hkk; subst heq
            rw [(lookup_none_iff_hasKey_false k t1).mpr h1'.1,
                (lookup_none_iff_hasKey_false k t2).mpr h2'.1]
          · have := hl k; simp [lookup, hkk] at this; exact this
  exact hP p1 h1 p2 h2 hkeys hlook

theorem PropList.WF.noDupKeys {p : PropList} (hwf : p.WF) : p.NoDupKeys := by
  have hP : ∀ q : PropList, q.WF → q.NoDupKeys := by
    apply ind_len
    · intro _; trivial
    · intro k v t ih h; exact ⟨h.1, ih h.2.2⟩
  exact hP p hwf

theorem PropList.WF.lookup_wf {p : PropList} (hwf : p.WF) {k : String} {v : Summary}
    (h : p.lookup k = some v) : v.WF := by
  have hP : ∀ q : PropList, q.WF → q.lookup k = some v → v.WF := by
    apply ind_len
    · intro _ hl; simp [lookup] at hl
    · intro k' v' t ih hq hl
      simp only [lookup] at hl
      by_cases hk : k == k'
      · simp [hk] at hl; subst hl; exact hq.2.1
      · simp [hk] at hl; exact ih hq.2.2 hl
  exact hP p hwf h

theorem PropList.wf_of_noDup_lookup {p : PropList} (hnd : p.NoDupKeys)
    (hval : ∀ k v, p.lookup k = some v → v.WF) : p.WF := by
  have hP : ∀ q : PropList, q.NoDupKeys → (∀ k v, q.lookup k = some v → v.WF) → q.WF := by
    apply ind_len
    · intro _ _; trivial
    · intro k v t ih hnd' hval'
      refine ⟨hnd'.1, hval' k v (by simp [lookup]), ih hnd'.2 ?_⟩
      intro k' v' hl
      have hne : k' ≠ k := fun heq => by
        subst heq; rw [(lookup_none_iff_hasKey_false k' t).mpr hnd'.1] at hl; cases hl
      exact hval' k' v' (by simp [lookup, beq_false_of_ne hne, hl])
  exact hP p hnd hval

theorem PropList.noDupKeys_insertOrMerge (k : String) (v : Summary) {p : PropList}
    (h : p.NoDupKeys) : (PropList.insertOrMerge k v p).NoDupKeys := by
  have hP : ∀ q : PropList, q.NoDupKeys → (PropList.insertOrMerge k v q).NoDupKeys := by
    apply ind_len
    · intro _; simp [insertOrMerge_nil, NoDupKeys, hasKey]
    · intro k' v' t ih hq
      simp only [insertOrMerge_cons]
      by_cases hk : k == k'
      · simp only [hk, ↓reduceIte]; exact ⟨hq.1, hq.2⟩
      · simp only [hk, Bool.false_eq_true, ↓reduceIte]
        refine ⟨?_, ih hq.2⟩
        rw [hasKey_insertOrMerge, hq.1, Bool.or_false]
        exact beq_false_of_ne (fun heq => by subst heq; simp at hk)
  exact hP p h

theorem PropList.noDupKeys_merge {p1 p2 : PropList}
    (h1 : p1.NoDupKeys) (h2 : p2.NoDupKeys) : (PropList.merge p1 p2).NoDupKeys := by
  have hP : ∀ q2 : PropList, q2.NoDupKeys → ∀ q1 : PropList, q1.NoDupKeys →
      (PropList.merge q1 q2).NoDupKeys := by
    apply ind_len
    · intro _ q1 hq1; simpa using hq1
    · intro k v t ih hq2 q1 hq1
      rw [merge_cons]; exact ih hq2.2 _ (noDupKeys_insertOrMerge k v hq1)
  exact hP p2 h2 p1 h1

theorem PropList.insertOrMerge_wf_gen {k : String} {v : Summary} {p : PropList}
    (hv : v.WF) (hp : p.WF) (hc : ∀ v', v'.WF → (Summary.combine v' v).WF) :
    (PropList.insertOrMerge k v p).WF := by
  apply wf_of_noDup_lookup (noDupKeys_insertOrMerge k v hp.noDupKeys)
  intro x w hl
  by_cases hx : x = k
  · subst hx; rw [lookup_insertOrMerge_eq] at hl
    cases hpl : p.lookup x with
    | none => simp [hpl] at hl; subst hl; exact hv
    | some v' => simp [hpl] at hl; subst hl; exact hc v' (hp.lookup_wf hpl)
  · rw [lookup_insertOrMerge_ne hx] at hl; exact hp.lookup_wf hl

/-! ## 5. Depth measure & `WF` preservation -/

mutual
def Summary.depth : Summary → Nat
  | .mk _ _ _ _ a o _ => 1 + max (ArrOpt.depth a) (ObjOpt.depth o)

def ArrOpt.depth : ArrOpt → Nat
  | .none => 0
  | .some i => 1 + Summary.depth i

def ObjOpt.depth : ObjOpt → Nat
  | .none => 0
  | .some p _ => 1 + PropList.depth p

def PropList.depth : PropList → Nat
  | .nil => 0
  | .cons _ v t => max (Summary.depth v) (PropList.depth t)
end

@[simp] theorem Summary.depth_mk (n b : Bool) (num : Option NumKind) (st : Bool)
    (a : ArrOpt) (o : ObjOpt) (c : List CompoundTag) :
    Summary.depth (.mk n b num st a o c) = 1 + max (ArrOpt.depth a) (ObjOpt.depth o) := by
  rw [Summary.depth]
@[simp] theorem ArrOpt.depth_none : ArrOpt.depth .none = 0 := by rw [ArrOpt.depth]
@[simp] theorem ArrOpt.depth_some (i : Summary) : ArrOpt.depth (.some i) = 1 + i.depth := by
  rw [ArrOpt.depth]
@[simp] theorem ObjOpt.depth_none : ObjOpt.depth .none = 0 := by rw [ObjOpt.depth]
@[simp] theorem ObjOpt.depth_some (p : PropList) (r : List String) :
    ObjOpt.depth (.some p r) = 1 + p.depth := by rw [ObjOpt.depth]
@[simp] theorem PropList.depth_nil : PropList.depth .nil = 0 := by rw [PropList.depth]
@[simp] theorem PropList.depth_cons (k : String) (v : Summary) (t : PropList) :
    PropList.depth (.cons k v t) = max v.depth t.depth := by rw [PropList.depth]

theorem PropList.depth_le_of_lookup {p : PropList} {k : String} {v : Summary}
    (h : p.lookup k = some v) : v.depth ≤ p.depth := by
  have hP : ∀ q : PropList, q.lookup k = some v → v.depth ≤ q.depth := by
    apply ind_len
    · intro hl; simp [lookup] at hl
    · intro k' v' t ih hl
      simp only [lookup] at hl
      by_cases hk : k == k'
      · simp [hk] at hl; subst hl; simp only [depth_cons]; exact Nat.le_max_left _ _
      · simp [hk] at hl
        simp only [depth_cons]
        exact Nat.le_trans (ih hl) (Nat.le_max_right _ _)
  exact hP p h

theorem Summary.depth_pos (s : Summary) : 0 < s.depth := by
  cases s; simp only [depth_mk]; omega

theorem Summary.wf_empty : Summary.empty.WF := by
  simp [Summary.empty, Summary.WF, ArrOpt.WF, ObjOpt.WF, ArrOpt.isSome, ObjOpt.isSome]

theorem Summary.combine_empty_left (s : Summary) : Summary.combine .empty s = s := by
  cases s; simp [Summary.empty, optNumJoin, mergeKeys]

theorem Summary.combine_empty_right (s : Summary) : Summary.combine s .empty = s := by
  cases s; simp [Summary.empty, optNumJoin_none_right, mergeKeys]

/-- **Invariant preservation:** `combine` preserves `WF`. -/
theorem Summary.wf_combine_of_depth : ∀ (d : Nat) (s1 s2 : Summary),
    s1.depth ≤ d → s1.WF → s2.WF → (Summary.combine s1 s2).WF := by
  intro d; induction d with
  | zero => intro s1 _ hd; have := s1.depth_pos; omega
  | succ d ih =>
      intro s1 s2 hd hw1 hw2
      cases s1 with | mk n1 b1 num1 st1 a1 o1 c1 =>
      cases s2 with | mk n2 b2 num2 st2 a2 o2 c2 =>
      simp only [Summary.depth_mk] at hd
      simp only [Summary.combine_mk, Summary.WF] at hw1 hw2 ⊢
      refine ⟨nodup_mergeKeys hw1.1 hw2.1, ?_, ?_, ?_, ?_⟩
      · rw [mem_mergeKeys, hw1.2.1, hw2.2.1]
        cases a1 <;> cases a2 <;> simp [ArrOpt.isSome]
      · rw [mem_mergeKeys, hw1.2.2.1, hw2.2.2.1]
        cases o1 <;> cases o2 <;> simp [ObjOpt.isSome]
      · cases a1 with
        | none => simpa using hw2.2.2.2.1
        | some i1 =>
            cases a2 with
            | none => simpa using hw1.2.2.2.1
            | some i2 =>
                simp only [ArrOpt.combine_some, ArrOpt.WF] at hw1 hw2 ⊢
                exact ih i1 i2 (by simp only [ArrOpt.depth_some] at hd; omega)
                  hw1.2.2.2.1 hw2.2.2.2.1
      · cases o1 with
        | none => simpa using hw2.2.2.2.2
        | some p1 r1 =>
            cases o2 with
            | none => simpa using hw1.2.2.2.2
            | some p2 r2 =>
                simp only [ObjOpt.combine_some, ObjOpt.WF] at hw1 hw2 ⊢
                have hdp : p1.depth ≤ d := by simp only [ObjOpt.depth_some] at hd; omega
                have hnd2 := hw2.2.2.2.2.1.noDupKeys
                refine ⟨?_, sortedLT_reqInter hw1.2.2.2.2.2.1 hw2.2.2.2.2.2.1, ?_⟩
                · apply PropList.wf_of_noDup_lookup
                    (PropList.noDupKeys_merge hw1.2.2.2.2.1.noDupKeys hnd2)
                  intro k v hl
                  rw [PropList.lookup_merge k p1 p2 hnd2] at hl
                  cases h1l : p1.lookup k with
                  | none =>
                      simp only [h1l] at hl
                      exact hw2.2.2.2.2.1.lookup_wf hl
                  | some v1 =>
                      cases h2l : p2.lookup k with
                      | none =>
                          simp only [h1l, h2l] at hl; injection hl with heq; subst heq
                          exact hw1.2.2.2.2.1.lookup_wf h1l
                      | some v2 =>
                          simp only [h1l, h2l] at hl; injection hl with heq; subst heq
                          exact ih v1 v2
                            (Nat.le_trans (PropList.depth_le_of_lookup h1l) hdp)
                            (hw1.2.2.2.2.1.lookup_wf h1l)
                            (hw2.2.2.2.2.1.lookup_wf h2l)
                · intro k hk
                  rw [mem_reqInter] at hk
                  rw [PropList.hasKey_merge k p1 p2 hnd2, hw1.2.2.2.2.2.2 k hk.1, Bool.true_or]

theorem Summary.wf_combine {s1 s2 : Summary} (h1 : s1.WF) (h2 : s2.WF) :
    (Summary.combine s1 s2).WF :=
  Summary.wf_combine_of_depth s1.depth s1 s2 (Nat.le_refl _) h1 h2

private theorem hasKey_ofFieldList (k : String) (gs : JFieldList) (acc : PropList) :
    (Summary.ofFieldList gs acc).hasKey k = (acc.hasKey k || gs.hasKey k) := by
  have h : ∀ (n : Nat) (fs : JFieldList) (a : PropList), fs.toList.length ≤ n →
      (Summary.ofFieldList fs a).hasKey k = (a.hasKey k || fs.hasKey k) := by
    intro n; induction n with
    | zero =>
        intro fs a hlen; cases fs with
        | nil => simp [JFieldList.hasKey]
        | cons _ _ _ => simp [JFieldList.toList] at hlen
    | succ n ih =>
        intro fs a hlen; cases fs with
        | nil => simp [JFieldList.hasKey]
        | cons k' v' t =>
            simp only [JFieldList.toList, List.length_cons] at hlen
            rw [Summary.ofFieldList_cons, ih t _ (by omega),
              PropList.hasKey_insertOrMerge, JFieldList.hasKey]
            cases (a.hasKey k) <;> cases (k == k') <;> cases (t.hasKey k) <;> simp
  exact h gs.toList.length gs acc (Nat.le_refl _)

private theorem mem_keys_imp_hasKey (k : String) (fs : JFieldList) (hm : k ∈ fs.keys) :
    fs.hasKey k = true := by
  have h : ∀ (n : Nat) (gs : JFieldList), gs.toList.length ≤ n → k ∈ gs.keys → gs.hasKey k = true := by
    intro n; induction n with
    | zero =>
        intro gs hlen hmem; cases gs with
        | nil => cases hmem
        | cons _ _ _ => simp [JFieldList.toList] at hlen
    | succ n ih =>
        intro gs hlen hmem; cases gs with
        | nil => cases hmem
        | cons k' v' t =>
            simp only [JFieldList.toList, List.length_cons] at hlen
            simp only [JFieldList.keys, List.mem_cons] at hmem
            rcases hmem with rfl | hmt
            · simp [JFieldList.hasKey]
            · simp [JFieldList.hasKey, ih t (by omega) hmt]
  exact h fs.toList.length fs (Nat.le_refl _) hm

theorem Summary.wf_ofVal_all (v : JVal) : (Summary.ofVal v).WF := by
  have hS : ∀ (n : Nat),
      (∀ (x : JVal), sizeOf x ≤ n → (Summary.ofVal x).WF) ∧
      (∀ (vs : JValList), sizeOf vs ≤ n → (Summary.ofValList vs).WF) ∧
      (∀ (fs : JFieldList), sizeOf fs ≤ n → ∀ acc : PropList, acc.WF → (Summary.ofFieldList fs acc).WF) := by
    intro n; induction n with
    | zero =>
        refine ⟨fun x hx => by cases x <;> simp at hx,
                fun vs hv => by cases vs <;> simp at hv,
                fun fs hf => by cases fs <;> simp at hf⟩
    | succ n ih =>
        refine ⟨?_, ?_, ?_⟩
        · intro x hx
          cases x with
          | null => simp [singletonNull, WF, ArrOpt.WF, ObjOpt.WF, ArrOpt.isSome, ObjOpt.isSome]
          | bool _ => simp [singletonBool, WF, ArrOpt.WF, ObjOpt.WF, ArrOpt.isSome, ObjOpt.isSome]
          | int _ => simp [singletonNum, WF, ArrOpt.WF, ObjOpt.WF, ArrOpt.isSome, ObjOpt.isSome]
          | float _ => simp [singletonNum, WF, ArrOpt.WF, ObjOpt.WF, ArrOpt.isSome, ObjOpt.isSome]
          | str _ => simp [singletonStr, WF, ArrOpt.WF, ObjOpt.WF, ArrOpt.isSome, ObjOpt.isSome]
          | arr items =>
              simp only [ofVal_arr, singletonArr, WF, ArrOpt.WF, ObjOpt.WF, ArrOpt.isSome, ObjOpt.isSome]
              exact ⟨by simp, by simp, by simp, ih.2.1 items (by simp at hx; omega), trivial⟩
          | obj fs =>
              simp only [ofVal_obj, singletonObj, WF, ArrOpt.WF, ObjOpt.WF, ArrOpt.isSome, ObjOpt.isSome]
              refine ⟨by simp, by simp, by simp, trivial, ih.2.2 fs (by simp at hx; omega) .nil trivial,
                      sortedLT_sortStrings fs.keys, ?_⟩
              intro k hk
              rw [mem_sortStrings] at hk
              rw [hasKey_ofFieldList, mem_keys_imp_hasKey k fs hk]; simp
        · intro vs hv
          cases vs with
          | nil => exact Summary.wf_empty
          | cons h t =>
              simp only [ofValList_cons]
              exact Summary.wf_combine (ih.1 h (by simp at hv; omega)) (ih.2.1 t (by simp at hv; omega))
        · intro fs hf acc hacc
          cases fs with
          | nil => exact hacc
          | cons k val t =>
              simp only [ofFieldList_cons]
              have hvwf := ih.1 val (by simp at hf; omega)
              exact ih.2.2 t (by simp at hf; omega) _
                (PropList.insertOrMerge_wf_gen hvwf hacc (fun v' hv' => Summary.wf_combine hv' hvwf))
  exact (hS (sizeOf v)).1 v (Nat.le_refl _)

theorem Summary.wf_fold (docs : List JVal) : (Summary.fold docs).WF := by
  unfold Summary.fold
  have haux : ∀ (xs : List JVal) (acc : Summary), acc.WF →
      (xs.foldl (fun a v => Summary.combine a (Summary.ofVal v)) acc).WF := by
    intro xs; induction xs with
    | nil => intro acc h; exact h
    | cons x xs ih => intro acc h; exact ih _ (Summary.wf_combine h (Summary.wf_ofVal_all x))
  exact haux docs .empty Summary.wf_empty

/-! ## 6. Exact Left-Regular Band Laws (including presentation order!) -/

theorem Summary.combine_assoc_of_depth : ∀ (d : Nat) (s1 s2 s3 : Summary),
    s1.depth ≤ d → s1.WF → s2.WF → s3.WF →
    Summary.combine (Summary.combine s1 s2) s3 = Summary.combine s1 (Summary.combine s2 s3) := by
  intro d; induction d with
  | zero => intro s1 _ _ hd; have := s1.depth_pos; omega
  | succ d ih =>
      intro s1 s2 s3 hd h1 h2 h3
      cases s1 with | mk n1 b1 num1 st1 a1 o1 c1 =>
      cases s2 with | mk n2 b2 num2 st2 a2 o2 c2 =>
      cases s3 with | mk n3 b3 num3 st3 a3 o3 c3 =>
      simp only [Summary.depth_mk] at hd
      simp only [Summary.combine_mk, Summary.WF] at h1 h2 h3 ⊢
      congr 1
      · exact Bool.or_assoc n1 n2 n3
      · exact Bool.or_assoc b1 b2 b3
      · exact optNumJoin_assoc num1 num2 num3
      · exact Bool.or_assoc st1 st2 st3
      · cases a1 with
        | none => simp
        | some i1 =>
            cases a2 with
            | none => simp
            | some i2 =>
                cases a3 with
                | none => simp
                | some i3 =>
                    simp only [ArrOpt.combine_some]; congr 1
                    exact ih i1 i2 i3 (by simp only [ArrOpt.depth_some] at hd; omega)
                      h1.2.2.2.1 h2.2.2.2.1 h3.2.2.2.1
      · cases o1 with
        | none => simp
        | some p1 r1 =>
            cases o2 with
            | none => simp
            | some p2 r2 =>
                cases o3 with
                | none => simp
                | some p3 r3 =>
                    simp only [ObjOpt.combine_some, ObjOpt.WF] at h1 h2 h3 ⊢
                    have hnd1 := h1.2.2.2.2.1.noDupKeys
                    have hnd2 := h2.2.2.2.2.1.noDupKeys
                    have hnd3 := h3.2.2.2.2.1.noDupKeys
                    congr 1
                    · apply PropList.ext_keys_lookup
                        (PropList.noDupKeys_merge (PropList.noDupKeys_merge hnd1 hnd2) hnd3)
                        (PropList.noDupKeys_merge hnd1 (PropList.noDupKeys_merge hnd2 hnd3))
                      · rw [PropList.keys_merge _ _ hnd3,
                            PropList.keys_merge _ _ hnd2,
                            PropList.keys_merge _ _ (PropList.noDupKeys_merge hnd2 hnd3),
                            PropList.keys_merge _ _ hnd3, mergeKeys_assoc]
                      · intro k
                        rw [PropList.lookup_merge k _ p3 hnd3,
                            PropList.lookup_merge k p1 p2 hnd2,
                            PropList.lookup_merge k p1 _ (PropList.noDupKeys_merge hnd2 hnd3),
                            PropList.lookup_merge k p2 p3 hnd3]
                        cases l1 : p1.lookup k <;> cases l2 : p2.lookup k <;>
                          cases l3 : p3.lookup k <;> simp only
                        rename_i v1 v2 v3
                        congr 1
                        exact ih v1 v2 v3
                          (Nat.le_trans (PropList.depth_le_of_lookup l1)
                            (by simp only [ObjOpt.depth_some] at hd; omega))
                          (h1.2.2.2.2.1.lookup_wf l1)
                          (h2.2.2.2.2.1.lookup_wf l2)
                          (h3.2.2.2.2.1.lookup_wf l3)
                    · exact reqInter_assoc h1.2.2.2.2.2.1 h2.2.2.2.2.2.1 h3.2.2.2.2.2.1
      · exact mergeKeys_assoc c1 c2 c3

theorem Summary.combine_assoc {s1 s2 s3 : Summary} (h1 : s1.WF) (h2 : s2.WF) (h3 : s3.WF) :
    Summary.combine (Summary.combine s1 s2) s3 = Summary.combine s1 (Summary.combine s2 s3) :=
  Summary.combine_assoc_of_depth s1.depth s1 s2 s3 (Nat.le_refl _) h1 h2 h3

theorem Summary.combine_idem_of_depth : ∀ (d : Nat) (s : Summary),
    s.depth ≤ d → s.WF → Summary.combine s s = s := by
  intro d; induction d with
  | zero => intro s hd; have := s.depth_pos; omega
  | succ d ih =>
      intro s hd h
      cases s with | mk n b num st a o c =>
      simp only [Summary.depth_mk] at hd
      simp only [Summary.combine_mk, Summary.WF, Bool.or_self, optNumJoin_idem, mergeKeys_idem] at h ⊢
      congr 1
      · cases a with
        | none => simp
        | some i =>
            simp only [ArrOpt.combine_some]; congr 1
            exact ih i (by simp only [ArrOpt.depth_some] at hd; omega) h.2.2.2.1
      · cases o with
        | none => simp
        | some p r =>
            simp only [ObjOpt.combine_some, ObjOpt.WF] at h ⊢
            have hnd := h.2.2.2.2.1.noDupKeys
            congr 1
            · apply PropList.ext_keys_lookup (PropList.noDupKeys_merge hnd hnd) hnd
              · rw [PropList.keys_merge p p hnd, mergeKeys_idem]
              · intro k
                rw [PropList.lookup_merge k p p hnd]
                cases hl : p.lookup k with
                | none => rfl
                | some v =>
                    dsimp only; congr 1
                    exact ih v
                      (Nat.le_trans (PropList.depth_le_of_lookup hl)
                        (by simp only [ObjOpt.depth_some] at hd; omega))
                      (h.2.2.2.2.1.lookup_wf hl)
            · exact reqInter_idem h.2.2.2.2.2.1

theorem Summary.combine_idem {s : Summary} (h : s.WF) : Summary.combine s s = s :=
  Summary.combine_idem_of_depth s.depth s (Nat.le_refl _) h

theorem Summary.combine_left_regular_of_depth : ∀ (d : Nat) (s1 s2 : Summary),
    s1.depth ≤ d → s1.WF → s2.WF →
    Summary.combine (Summary.combine s1 s2) s1 = Summary.combine s1 s2 := by
  intro d; induction d with
  | zero => intro s1 _ hd; have := s1.depth_pos; omega
  | succ d ih =>
      intro s1 s2 hd h1 h2
      cases s1 with | mk n1 b1 num1 st1 a1 o1 c1 =>
      cases s2 with | mk n2 b2 num2 st2 a2 o2 c2 =>
      simp only [Summary.depth_mk] at hd
      simp only [Summary.combine_mk, Summary.WF] at h1 h2 ⊢
      congr 1
      · cases n1 <;> cases n2 <;> rfl
      · cases b1 <;> cases b2 <;> rfl
      · cases num1 with
        | none => cases num2 <;> rfl
        | some k1 =>
            cases num2 with
            | none => cases k1 <;> rfl
            | some k2 => cases k1 <;> cases k2 <;> rfl
      · cases st1 <;> cases st2 <;> rfl
      · cases a1 with
        | none => simp
        | some i1 =>
            cases a2 with
            | none =>
                simp only [ArrOpt.combine_none_right, ArrOpt.combine_some]; congr 1
                exact Summary.combine_idem h1.2.2.2.1
            | some i2 =>
                simp only [ArrOpt.combine_some]; congr 1
                exact ih i1 i2 (by simp only [ArrOpt.depth_some] at hd; omega)
                  h1.2.2.2.1 h2.2.2.2.1
      · cases o1 with
        | none => simp
        | some p1 r1 =>
            cases o2 with
            | none =>
                simp only [ObjOpt.combine_none_right, ObjOpt.combine_some, ObjOpt.WF] at h1 ⊢
                have hnd1 := h1.2.2.2.2.1.noDupKeys
                congr 1
                · apply PropList.ext_keys_lookup (PropList.noDupKeys_merge hnd1 hnd1) hnd1
                  · rw [PropList.keys_merge p1 p1 hnd1, mergeKeys_idem]
                  · intro k
                    rw [PropList.lookup_merge k p1 p1 hnd1]
                    cases hl : p1.lookup k with
                    | none => rfl
                    | some v1 =>
                        dsimp only; congr 1
                        exact Summary.combine_idem (h1.2.2.2.2.1.lookup_wf hl)
                · exact reqInter_idem h1.2.2.2.2.2.1
            | some p2 r2 =>
                simp only [ObjOpt.combine_some, ObjOpt.WF] at h1 h2 ⊢
                have hnd1 := h1.2.2.2.2.1.noDupKeys
                have hnd2 := h2.2.2.2.2.1.noDupKeys
                congr 1
                · apply PropList.ext_keys_lookup
                    (PropList.noDupKeys_merge (PropList.noDupKeys_merge hnd1 hnd2) hnd1)
                    (PropList.noDupKeys_merge hnd1 hnd2)
                  · rw [PropList.keys_merge _ p1 hnd1, PropList.keys_merge p1 p2 hnd2, mergeKeys_left_regular]
                  · intro k
                    rw [PropList.lookup_merge k _ p1 hnd1, PropList.lookup_merge k p1 p2 hnd2]
                    cases l1 : p1.lookup k with
                    | none => cases p2.lookup k <;> rfl
                    | some v1 =>
                        cases l2 : p2.lookup k with
                        | none =>
                            dsimp only; congr 1
                            exact Summary.combine_idem (h1.2.2.2.2.1.lookup_wf l1)
                        | some v2 =>
                            dsimp only; congr 1
                            exact ih v1 v2
                              (Nat.le_trans (PropList.depth_le_of_lookup l1)
                                (by simp only [ObjOpt.depth_some] at hd; omega))
                              (h1.2.2.2.2.1.lookup_wf l1)
                              (h2.2.2.2.2.1.lookup_wf l2)
                · exact SortedLT.ext
                    (sortedLT_reqInter (sortedLT_reqInter h1.2.2.2.2.2.1 h2.2.2.2.2.2.1) h1.2.2.2.2.2.1)
                    (sortedLT_reqInter h1.2.2.2.2.2.1 h2.2.2.2.2.2.1)
                    (fun x => by
                      simp only [mem_reqInter]
                      exact ⟨fun h => h.1, fun h => ⟨h, h.1⟩⟩)
      · exact mergeKeys_left_regular c1 c2

theorem Summary.combine_left_regular {s1 s2 : Summary} (h1 : s1.WF) (h2 : s2.WF) :
    Summary.combine (Summary.combine s1 s2) s1 = Summary.combine s1 s2 :=
  Summary.combine_left_regular_of_depth s1.depth s1 s2 (Nat.le_refl _) h1 h2

/-! ## 7. Subtype of Well-Formed Summaries & Partition / Dedup Theorems -/

abbrev WFSummary := { s : Summary // s.WF }

def WFSummary.empty : WFSummary := ⟨.empty, Summary.wf_empty⟩
def WFSummary.combine (a b : WFSummary) : WFSummary :=
  ⟨Summary.combine a.1 b.1, Summary.wf_combine a.2 b.2⟩
def WFSummary.ofVal (v : JVal) : WFSummary := ⟨Summary.ofVal v, Summary.wf_ofVal_all v⟩

theorem WFSummary.combine_empty_left (a : WFSummary) : WFSummary.combine .empty a = a :=
  Subtype.ext (Summary.combine_empty_left a.1)
theorem WFSummary.combine_empty_right (a : WFSummary) : WFSummary.combine a .empty = a :=
  Subtype.ext (Summary.combine_empty_right a.1)
theorem WFSummary.combine_assoc (a b c : WFSummary) :
    WFSummary.combine (WFSummary.combine a b) c = WFSummary.combine a (WFSummary.combine b c) :=
  Subtype.ext (Summary.combine_assoc a.2 b.2 c.2)
theorem WFSummary.combine_idem (a : WFSummary) : WFSummary.combine a a = a :=
  Subtype.ext (Summary.combine_idem a.2)
theorem WFSummary.combine_left_regular (a b : WFSummary) :
    WFSummary.combine (WFSummary.combine a b) a = WFSummary.combine a b :=
  Subtype.ext (Summary.combine_left_regular a.2 b.2)

private theorem wf_foldl_val (xs : List JVal) (acc : WFSummary) :
    ((xs.map WFSummary.ofVal).foldl WFSummary.combine acc).1 =
    xs.foldl (fun a v => Summary.combine a (Summary.ofVal v)) acc.1 := by
  induction xs generalizing acc with
  | nil => rfl
  | cons x xs ih => exact ih (WFSummary.combine acc (WFSummary.ofVal x))

/-- **Arbitrary binary partition/reduction tree exactness!** -/
theorem Summary.treeReduce_eq_fold (t : BinTree JVal) :
    t.reduce .empty Summary.combine Summary.ofVal = Summary.fold t.flatten := by
  have h := BinTree.reduce_eq_foldl WFSummary.empty WFSummary.combine
    WFSummary.combine_empty_left WFSummary.combine_empty_right WFSummary.combine_assoc
    WFSummary.ofVal t
  have hval := congrArg Subtype.val h
  have hred : ∀ (u : BinTree JVal),
      (u.reduce WFSummary.empty WFSummary.combine WFSummary.ofVal).1 =
      u.reduce Summary.empty Summary.combine Summary.ofVal := by
    intro u; induction u with
    | empty => rfl
    | leaf _ => rfl
    | node l r ihl ihr => simp [BinTree.reduce, WFSummary.combine, ihl, ihr]
  rw [hred, wf_foldl_val] at hval
  exact hval

theorem Summary.fold_append (xs ys : List JVal) :
    Summary.fold (xs ++ ys) = Summary.combine (Summary.fold xs) (Summary.fold ys) := by
  have hflat : ∀ (zs : List JVal),
      (zs.foldr (fun z acc => BinTree.node (.leaf z) acc) .empty).flatten = zs := by
    intro zs; induction zs with | nil => rfl | cons z zs ih => simp [BinTree.flatten, ih]
  have hred : ∀ (zs : List JVal),
      (zs.foldr (fun z acc => BinTree.node (.leaf z) acc) .empty).reduce
        .empty Summary.combine Summary.ofVal = Summary.fold zs := by
    intro zs; rw [Summary.treeReduce_eq_fold, hflat]
  have := Summary.treeReduce_eq_fold
    (.node (xs.foldr (fun x acc => .node (.leaf x) acc) .empty)
           (ys.foldr (fun y acc => .node (.leaf y) acc) .empty))
  simpa [BinTree.flatten, BinTree.reduce, hflat, hred] using this.symm

theorem Summary.fold_partition (chunks : List (List JVal)) :
    Summary.fold chunks.flatten =
    (chunks.map Summary.fold).foldl Summary.combine .empty := by
  have hsh : ∀ (xs : List WFSummary) (a : WFSummary),
      xs.foldl WFSummary.combine a = WFSummary.combine a (xs.foldl WFSummary.combine .empty) := by
    intro xs; induction xs with
    | nil => intro a; simp [WFSummary.combine_empty_right]
    | cons x xs ih =>
        intro a; simp only [List.foldl_cons]
        rw [ih, ih (WFSummary.combine .empty x), WFSummary.combine_empty_left,
            WFSummary.combine_assoc]
  have hwf : ∀ (ds : List (List JVal)) (acc : WFSummary),
      (ds.flatten.map WFSummary.ofVal).foldl WFSummary.combine acc =
      (ds.map (fun d => (d.map WFSummary.ofVal).foldl WFSummary.combine .empty)).foldl
        WFSummary.combine acc := by
    intro ds; induction ds with
    | nil => intro acc; rfl
    | cons d ds ihd =>
        intro acc
        simp only [List.flatten_cons, List.map_append, List.foldl_append, List.map_cons,
          List.foldl_cons]
        rw [hsh (d.map WFSummary.ofVal) acc]
        exact ihd _
  have hfl2 : ∀ (xs : List (List JVal)) (acc : WFSummary),
      ((xs.map (fun d => (d.map WFSummary.ofVal).foldl WFSummary.combine .empty)).foldl
        WFSummary.combine acc).1 =
      (xs.map Summary.fold).foldl Summary.combine acc.1 := by
    intro xs; induction xs with
    | nil => intro acc; rfl
    | cons d ds ih =>
        intro acc; simp only [List.map_cons, List.foldl_cons]
        rw [ih]; simp [WFSummary.combine, wf_foldl_val, Summary.fold, WFSummary.empty]
  have hval := congrArg Subtype.val (hwf chunks .empty)
  rw [wf_foldl_val, hfl2] at hval
  exact hval

/-- **Exact row deduplication (justifies `seen_hashes` and `absorbed`):**
    keeping only the first occurrence of each distinct summary preserves the exact fold! -/
theorem Summary.fold_dedupBySummary_eq (docs : List JVal) :
    Summary.fold (dedupFirstBy Summary.ofVal docs) = Summary.fold docs := by
  have h := dedupFirstBy_preserves_band_fold WFSummary.empty WFSummary.combine
    WFSummary.combine_assoc WFSummary.combine_idem WFSummary.combine_left_regular
    Summary.ofVal WFSummary.ofVal (fun _ _ heq => Subtype.ext heq) docs
  have hval := congrArg Subtype.val h
  rw [wf_foldl_val, wf_foldl_val] at hval
  exact hval

theorem Summary.fold_dedupFirst_eq (docs : List JVal) :
    Summary.fold (dedupFirst docs) = Summary.fold docs := by
  have h := dedupFirst_preserves_band_fold WFSummary.empty WFSummary.combine
    WFSummary.combine_assoc WFSummary.combine_idem WFSummary.combine_left_regular
    WFSummary.ofVal docs
  have hval := congrArg Subtype.val h
  rw [wf_foldl_val, wf_foldl_val] at hval
  exact hval

/-! ## 8. Emission (`toBaseSchema`) and Layer-2 Finalization (`finalize`) -/

def nonBareSchemaOfTag (tag : CompoundTag) (arrSch : Option JSchema)
    (objSch : Option JSchema) : Option JSchema :=
  match tag, arrSch, objSch with
  | .arr, some it, _ => some (.array false (.some it) (defaultArrayKwOrder true))
  | .obj, _, some sch => some sch
  | _, _, _ => none

def bareTypeList (n b : Bool) (num : Option NumKind) (st bareObj : Bool) : List TypeAtom :=
  (if b then [.boolean] else []) ++
  (match num with | some .int => [.integer] | _ => []) ++
  (if n then [.null] else []) ++
  (match num with | some .float => [.number] | _ => []) ++
  (if bareObj then [.object] else []) ++
  (if st then [.string] else [])

def assembleBaseSchema (nonBare : List JSchema) (bare : List TypeAtom) : JSchema :=
  match bare with
  | [] =>
      match nonBare with
      | [] => .empty
      | [s] => s
      | xs => .anyOf (SchemaList.ofList xs)
  | [bt] =>
      match nonBare with
      | [] => .typeOnly [bt]
      | xs => .anyOf (SchemaList.ofList (xs ++ [.typeOnly [bt]]))
  | bts =>
      let btSchema := .typeOnly bts
      match nonBare with
      | [] => btSchema
      | xs => .anyOf (SchemaList.ofList (xs ++ [btSchema]))

mutual
def PropList.toSchemaProps : PropList → SchemaProps
  | .nil => .nil
  | .cons k v t => .cons k (Summary.toBaseSchema v) (PropList.toSchemaProps t)

/-- Emit the exact canonical base JSON Schema (matching `SchemaNode::to_schema` with no
    `extra_keywords` and no `Typeless` strategy). -/
def Summary.toBaseSchema : Summary → JSchema
  | .mk n b num st a o c =>
      let arrSch : Option JSchema := match a with
        | .none => none
        | .some it => some (Summary.toBaseSchema it)
      let (bareObj, objSch) : Bool × Option JSchema := match o with
        | .none => (false, none)
        | .some .nil _ => (true, none)
        | .some ps req =>
            let r := match req with | [] => none | ks => some ks
            (false, some (.record false (.some (PropList.toSchemaProps ps)) r
              (defaultRecordKwOrder true r.isSome)))
      let nonBare := c.filterMap (fun tag => nonBareSchemaOfTag tag arrSch objSch)
      let bare := bareTypeList n b num st bareObj
      assembleBaseSchema nonBare bare
end

theorem Summary.toBaseSchema_eq (n b : Bool) (num : Option NumKind) (st : Bool)
    (a : ArrOpt) (o : ObjOpt) (c : List CompoundTag) :
    Summary.toBaseSchema (.mk n b num st a o c) =
      assembleBaseSchema
        (c.filterMap (fun tag =>
          nonBareSchemaOfTag tag
            (match a with | .none => none | .some it => some (Summary.toBaseSchema it))
            (match o with
             | .none => none
             | .some .nil _ => none
             | .some ps req =>
                 let r := match req with | [] => none | ks => some ks
                 some (.record false (.some (PropList.toSchemaProps ps)) r
                   (defaultRecordKwOrder true r.isSome)))))
        (bareTypeList n b num st (match o with | .some .nil _ => true | _ => false)) := by
  cases a <;> cases o with
  | none => rw [Summary.toBaseSchema]
  | some ps req =>
      cases ps with
      | nil => rw [Summary.toBaseSchema]
      | cons _ _ _ => cases req <;> (rw [Summary.toBaseSchema]; simp; try (intro h; cases h))

@[simp] theorem PropList.toSchemaProps_nil : PropList.toSchemaProps .nil = .nil := by
  rw [PropList.toSchemaProps]
@[simp] theorem PropList.toSchemaProps_cons (k : String) (v : Summary) (t : PropList) :
    PropList.toSchemaProps (.cons k v t) = .cons k v.toBaseSchema (PropList.toSchemaProps t) := by
  rw [PropList.toSchemaProps]

theorem PropList.lookup_toSchemaProps (k : String) (ps : PropList) :
    (PropList.toSchemaProps ps).lookup k = (ps.lookup k).map Summary.toBaseSchema := by
  apply ind_len (P := fun q => (PropList.toSchemaProps q).lookup k = (q.lookup k).map Summary.toBaseSchema) _ _ ps
  · rfl
  · intro k' v' t ih
    simp only [toSchemaProps_cons, SchemaProps.lookup, lookup]
    by_cases hk : k == k' <;> simp [hk, ih]

/-- Complete replacement finalization: `finalizeShipped cfg ∘ toBaseSchema`. -/
def Summary.finalize (cfg : Config) (s : Summary) : JSchema :=
  Ref.finalizeShipped cfg (Summary.toBaseSchema s)

theorem Summary.finalize_partition_exact (cfg : Config) (t : BinTree JVal) :
    Summary.finalize cfg (t.reduce .empty Summary.combine Summary.ofVal) =
    Summary.finalize cfg (Summary.fold t.flatten) := by
  rw [Summary.treeReduce_eq_fold]

theorem Summary.finalize_dedup_exact (cfg : Config) (docs : List JVal) :
    Summary.finalize cfg (Summary.fold (dedupFirstBy Summary.ofVal docs)) =
    Summary.finalize cfg (Summary.fold docs) := by
  rw [Summary.fold_dedupBySummary_eq]

/-! ## 9. Semantic Quotient (`SemEq`) & Canonicalization (Commutative Idempotent Monoid) -/

def PropList.SemEqAt (p1 p2 : PropList) (rel : Summary → Summary → Prop) : Prop :=
  (∀ k, p1.hasKey k = p2.hasKey k) ∧
  (∀ k v1 v2, p1.lookup k = some v1 → p2.lookup k = some v2 → rel v1 v2)

/-- Depth-indexed order-insensitive semantic equivalence: ignores `compoundOrder` and
    `PropList` key order, while preserving all scalar flags, `seenNum`, `arr` items,
    property key membership + schemas, and `req`. -/
def Summary.SemEqAux : Nat → Summary → Summary → Prop
  | 0, _, _ => True
  | d + 1, .mk n1 b1 num1 st1 a1 o1 _, .mk n2 b2 num2 st2 a2 o2 _ =>
      n1 = n2 ∧ b1 = b2 ∧ num1 = num2 ∧ st1 = st2 ∧
      (match a1, a2 with
       | .none, .none => True
       | .some i1, .some i2 => Summary.SemEqAux d i1 i2
       | _, _ => False) ∧
      (match o1, o2 with
       | .none, .none => True
       | .some p1 r1, .some p2 r2 => r1 = r2 ∧ PropList.SemEqAt p1 p2 (Summary.SemEqAux d)
       | _, _ => False)

def Summary.SemEq (s1 s2 : Summary) : Prop :=
  Summary.SemEqAux (max s1.depth s2.depth) s1 s2

private theorem semEqAux_refl (d : Nat) (z : Summary) : Summary.SemEqAux d z z := by
  induction d generalizing z with
  | zero => trivial
  | succ d ih =>
      cases z with | mk nb bb numb stb ab ob cb =>
      refine ⟨rfl, rfl, rfl, rfl, ?_, ?_⟩
      · cases ab <;> simp [ih]
      · cases ob with
        | none => trivial
        | some p r =>
            refine ⟨rfl, fun _ => rfl, fun k u1 u2 hu1 hu2 => ?_⟩
            rw [hu1] at hu2; injection hu2 with heq; subst heq; exact ih u1

theorem Summary.semEqAux_mono : ∀ (d1 d2 : Nat) (s1 s2 : Summary),
    s1.depth ≤ d1 → s1.depth ≤ d2 → (Summary.SemEqAux d1 s1 s2 ↔ Summary.SemEqAux d2 s1 s2) := by
  intro d1; induction d1 with
  | zero => intro _ s1 _ h1 _; have := s1.depth_pos; omega
  | succ d1 ih =>
      intro d2 s1 s2 h1 h2
      cases d2 with
      | zero => have := s1.depth_pos; omega
      | succ d2 =>
          cases s1 with | mk n1 b1 num1 st1 a1 o1 c1 =>
          cases s2 with | mk n2 b2 num2 st2 a2 o2 c2 =>
          simp only [Summary.depth_mk] at h1 h2
          simp only [Summary.SemEqAux]
          refine and_congr_right (fun _ => and_congr_right (fun _ =>
            and_congr_right (fun _ => and_congr_right (fun _ => and_congr ?_ ?_))))
          · cases a1 <;> cases a2 <;> simp only
            exact ih d2 _ _ (by simp only [ArrOpt.depth_some] at h1; omega)
              (by simp only [ArrOpt.depth_some] at h2; omega)
          · cases o1 <;> cases o2 <;> simp only
            refine and_congr_right (fun _ => ?_)
            simp only [PropList.SemEqAt]
            refine and_congr_right (fun _ =>
              forall_congr' (fun k => forall_congr' (fun v1 => forall_congr' (fun v2 =>
                imp_congr_right (fun hl1 => imp_congr_right (fun _ => ?_))))))
            have hdp := PropList.depth_le_of_lookup hl1
            exact ih d2 v1 v2
              (by simp only [ObjOpt.depth_some] at h1; omega)
              (by simp only [ObjOpt.depth_some] at h2; omega)

theorem Summary.semEq_iff_aux (d : Nat) (s1 s2 : Summary) (hd : max s1.depth s2.depth ≤ d) :
    Summary.SemEq s1 s2 ↔ Summary.SemEqAux d s1 s2 :=
  Summary.semEqAux_mono _ d s1 s2 (Nat.le_max_left _ _) (Nat.le_trans (Nat.le_max_left _ _) hd)

theorem Summary.semEq_refl (s : Summary) : s.SemEq s := semEqAux_refl _ s

theorem Summary.semEq_symm {s1 s2 : Summary} (he : s1.SemEq s2) : s2.SemEq s1 := by
  have h : ∀ (d : Nat) (x y : Summary), Summary.SemEqAux d x y → Summary.SemEqAux d y x := by
    intro d; induction d with
    | zero => intro _ _ _; trivial
    | succ d ih =>
        intro x y hxy
        cases x with | mk n1 b1 num1 st1 a1 o1 c1 =>
        cases y with | mk n2 b2 num2 st2 a2 o2 c2 =>
        rcases hxy with ⟨hn, hb, hnum, hst, ha, ho⟩
        refine ⟨hn.symm, hb.symm, hnum.symm, hst.symm, ?_, ?_⟩
        · cases a1 <;> cases a2 <;> simp at ha ⊢; exact ih _ _ ha
        · cases o1 <;> cases o2 <;> simp at ho ⊢
          exact ⟨ho.1.symm, fun k => (ho.2.1 k).symm,
            fun k v2 v1 h2 h1 => ih v1 v2 (ho.2.2 k v1 v2 h1 h2)⟩
  unfold Summary.SemEq at he ⊢
  rw [Nat.max_comm]
  exact h _ s1 s2 he

theorem Summary.semEq_trans {s1 s2 s3 : Summary} (h12 : s1.SemEq s2) (h23 : s2.SemEq s3) :
    s1.SemEq s3 := by
  have h : ∀ (d : Nat) (x y z : Summary),
      Summary.SemEqAux d x y → Summary.SemEqAux d y z → Summary.SemEqAux d x z := by
    intro d; induction d with
    | zero => intro _ _ _ _ _; trivial
    | succ d ih =>
        intro x y z hxy hyz
        cases x with | mk n1 b1 num1 st1 a1 o1 c1 =>
        cases y with | mk n2 b2 num2 st2 a2 o2 c2 =>
        cases z with | mk n3 b3 num3 st3 a3 o3 c3 =>
        rcases hxy with ⟨hn1, hb1, hnum1, hst1, ha1, ho1⟩
        rcases hyz with ⟨hn2, hb2, hnum2, hst2, ha2, ho2⟩
        refine ⟨hn1.trans hn2, hb1.trans hb2, hnum1.trans hnum2, hst1.trans hst2, ?_, ?_⟩
        · cases a1 <;> cases a2 <;> cases a3 <;> simp at ha1 ha2 ⊢; exact ih _ _ _ ha1 ha2
        · cases o1 with
          | none =>
              cases o2 <;> cases o3 <;> simp at ho1 ho2 ⊢
          | some p1 r1 =>
              cases o2 with
              | none => simp at ho1
              | some p2 r2 =>
                  cases o3 with
                  | none => simp at ho2
                  | some p3 r3 =>
                      simp only at ho1 ho2 ⊢
                      refine ⟨ho1.1.trans ho2.1, fun k => (ho1.2.1 k).trans (ho2.2.1 k),
                              fun k v1 v3 hl1 hl3 => ?_⟩
                      have hk2 := PropList.lookup_some_hasKey hl1
                      rw [ho1.2.1 k] at hk2
                      cases hl2 : p2.lookup k with
                      | none =>
                          have hf := (PropList.lookup_none_iff_hasKey_false k p2).mp hl2
                          rw [hf] at hk2; cases hk2
                      | some v2 => exact ih v1 v2 v3 (ho1.2.2 k v1 v2 hl1 hl2) (ho2.2.2 k v2 v3 hl2 hl3)
  let d := max s1.depth (max s2.depth s3.depth)
  rw [Summary.semEq_iff_aux d s1 s3 (by omega)]
  exact h d s1 s2 s3
    ((Summary.semEq_iff_aux d s1 s2 (by omega)).mp h12)
    ((Summary.semEq_iff_aux d s2 s3 (by omega)).mp h23)

/-- **Order-insensitive commutativity!** -/
theorem Summary.combine_comm_semEq {s1 s2 : Summary} (h1 : s1.WF) (h2 : s2.WF) :
    Summary.SemEq (Summary.combine s1 s2) (Summary.combine s2 s1) := by
  have h : ∀ (d : Nat) (x y : Summary), x.WF → y.WF →
      Summary.SemEqAux d (Summary.combine x y) (Summary.combine y x) := by
    intro d; induction d with
    | zero => intro _ _ _ _; trivial
    | succ d ih =>
        intro x y hx hy
        cases x with | mk n1 b1 num1 st1 a1 o1 c1 =>
        cases y with | mk n2 b2 num2 st2 a2 o2 c2 =>
        simp only [Summary.combine_mk, Summary.SemEqAux, Summary.WF] at hx hy ⊢
        refine ⟨Bool.or_comm n1 n2, Bool.or_comm b1 b2, optNumJoin_comm num1 num2,
                Bool.or_comm st1 st2, ?_, ?_⟩
        · cases a1 with
          | none => cases a2 <;> simp [semEqAux_refl]
          | some i1 =>
              cases a2 with
              | none => simp [semEqAux_refl]
              | some i2 =>
                  simp only [ArrOpt.combine_some]
                  exact ih i1 i2 hx.2.2.2.1 hy.2.2.2.1
        · cases o1 with
          | none =>
              cases o2 with
              | none => simp
              | some p2 r2 =>
                  simp only [ObjOpt.combine_none_left, ObjOpt.combine_none_right, PropList.SemEqAt]
                  exact ⟨trivial, fun _ => trivial, fun k v1 v2 h1l h2l => by
                    rw [h1l] at h2l; injection h2l with e; subst e; exact semEqAux_refl d _⟩
          | some p1 r1 =>
              cases o2 with
              | none =>
                  simp only [ObjOpt.combine_none_left, ObjOpt.combine_none_right, PropList.SemEqAt]
                  exact ⟨trivial, fun _ => trivial, fun k v1 v2 h1l h2l => by
                    rw [h1l] at h2l; injection h2l with e; subst e; exact semEqAux_refl d _⟩
              | some p2 r2 =>
                  simp only [ObjOpt.combine_some, ObjOpt.WF, PropList.SemEqAt] at hx hy ⊢
                  have hnd1 := hx.2.2.2.2.1.noDupKeys
                  have hnd2 := hy.2.2.2.2.1.noDupKeys
                  refine ⟨reqInter_comm hx.2.2.2.2.2.1 hy.2.2.2.2.2.1,
                          fun k => by rw [PropList.hasKey_merge k p1 p2 hnd2,
                                          PropList.hasKey_merge k p2 p1 hnd1, Bool.or_comm],
                          fun k v1 v2 hl1 hl2 => ?_⟩
                  rw [PropList.lookup_merge k p1 p2 hnd2] at hl1
                  rw [PropList.lookup_merge k p2 p1 hnd1] at hl2
                  cases l1 : p1.lookup k <;> cases l2 : p2.lookup k <;>
                    simp only [l1, l2] at hl1 hl2
                  · cases hl1
                  · injection hl1 with e1; injection hl2 with e2; subst e1; subst e2
                    exact semEqAux_refl d _
                  · injection hl1 with e1; injection hl2 with e2; subst e1; subst e2
                    exact semEqAux_refl d _
                  · injection hl1 with e1; injection hl2 with e2; subst e1; subst e2
                    exact ih _ _ (hx.2.2.2.2.1.lookup_wf l1) (hy.2.2.2.2.1.lookup_wf l2)
  exact h _ s1 s2 h1 h2

theorem Summary.combine_congr_semEq {s1 s1' s2 s2' : Summary}
    (h1 : s1.WF) (h1' : s1'.WF) (h2 : s2.WF) (h2' : s2'.WF)
    (he1 : s1.SemEq s1') (he2 : s2.SemEq s2') :
    (Summary.combine s1 s2).SemEq (Summary.combine s1' s2') := by
  have h : ∀ (d : Nat) (x x' y y' : Summary),
      x.WF → x'.WF → y.WF → y'.WF →
      Summary.SemEqAux d x x' → Summary.SemEqAux d y y' →
      Summary.SemEqAux d (Summary.combine x y) (Summary.combine x' y') := by
    intro d; induction d with
    | zero => intro _ _ _ _ _ _ _ _ _ _; trivial
    | succ d ih =>
        intro x x' y y' hx hx' hy hy' hxx hyy
        cases x with | mk n1 b1 num1 st1 a1 o1 c1 =>
        cases x' with | mk n1' b1' num1' st1' a1' o1' c1' =>
        cases y with | mk n2 b2 num2 st2 a2 o2 c2 =>
        cases y' with | mk n2' b2' num2' st2' a2' o2' c2' =>
        rcases hxx with ⟨hn1, hb1, hnum1, hst1, ha1, ho1⟩
        rcases hyy with ⟨hn2, hb2, hnum2, hst2, ha2, ho2⟩
        subst hn1; subst hb1; subst hnum1; subst hst1
        subst hn2; subst hb2; subst hnum2; subst hst2
        simp only [Summary.combine_mk, Summary.SemEqAux, Summary.WF, true_and] at hx hx' hy hy' ⊢
        refine ⟨?_, ?_⟩
        · cases a1 <;> cases a1' <;> cases a2 <;> cases a2' <;> simp at ha1 ha2 ⊢
          · exact ha2
          · exact ha1
          · exact ih _ _ _ _ hx.2.2.2.1 hx'.2.2.2.1 hy.2.2.2.1 hy'.2.2.2.1 ha1 ha2
        · cases o1 with
          | none =>
              cases o1' with
              | some _ _ => cases ho1
              | none =>
                  cases o2 with
                  | none => cases o2' with | none => simp | some _ _ => cases ho2
                  | some p2 r2 =>
                      cases o2' with
                      | none => cases ho2
                      | some p2' r2' =>
                          simp only [ObjOpt.combine_none_left]
                          exact ho2
          | some p1 r1 =>
              cases o1' with
              | none => cases ho1
              | some p1' r1' =>
                  cases o2 with
                  | none =>
                      cases o2' with
                      | some _ _ => cases ho2
                      | none =>
                          simp only [ObjOpt.combine_none_right]
                          exact ho1
                  | some p2 r2 =>
                      cases o2' with
                      | none => cases ho2
                      | some p2' r2' =>
                          simp only [ObjOpt.combine_some, ObjOpt.WF, PropList.SemEqAt] at hx hx' hy hy' ho1 ho2 ⊢
                          rcases ho1 with ⟨hr1, hhk1, hl1⟩
                          rcases ho2 with ⟨hr2, hhk2, hl2⟩
                          subst hr1; subst hr2
                          have hnd2 := hy.2.2.2.2.1.noDupKeys
                          have hnd2' := hy'.2.2.2.2.1.noDupKeys
                          refine ⟨rfl, fun k => by rw [PropList.hasKey_merge k _ _ hnd2,
                                                       PropList.hasKey_merge k _ _ hnd2', hhk1 k, hhk2 k],
                                  fun k va vb hka hkb => ?_⟩
                          rw [PropList.lookup_merge k _ _ hnd2] at hka
                          rw [PropList.lookup_merge k _ _ hnd2'] at hkb
                          have hk1_eq : (p1.lookup k).isSome = (p1'.lookup k).isSome := by
                            cases hA : p1.lookup k <;> cases hB : p1'.lookup k
                            · rfl
                            · have := hhk1 k
                              rw [(PropList.lookup_none_iff_hasKey_false k p1).mp hA,
                                  PropList.lookup_some_hasKey hB] at this; cases this
                            · have := hhk1 k
                              rw [(PropList.lookup_none_iff_hasKey_false k p1').mp hB,
                                  PropList.lookup_some_hasKey hA] at this; cases this
                            · rfl
                          have hk2_eq : (p2.lookup k).isSome = (p2'.lookup k).isSome := by
                            cases hA : p2.lookup k <;> cases hB : p2'.lookup k
                            · rfl
                            · have := hhk2 k
                              rw [(PropList.lookup_none_iff_hasKey_false k p2).mp hA,
                                  PropList.lookup_some_hasKey hB] at this; cases this
                            · have := hhk2 k
                              rw [(PropList.lookup_none_iff_hasKey_false k p2').mp hB,
                                  PropList.lookup_some_hasKey hA] at this; cases this
                            · rfl
                          cases l1 : p1.lookup k with
                          | none =>
                              cases l1' : p1'.lookup k with
                              | some _ => rw [l1, l1'] at hk1_eq; cases hk1_eq
                              | none =>
                                  cases l2 : p2.lookup k with
                                  | none => simp only [l1, l2] at hka; cases hka
                                  | some v2 =>
                                      cases l2' : p2'.lookup k with
                                      | none => rw [l2, l2'] at hk2_eq; cases hk2_eq
                                      | some v2' =>
                                          simp only [l1, l2, l1', l2', Option.some.injEq] at hka hkb
                                          subst hka; subst hkb
                                          exact hl2 k v2 v2' l2 l2'
                          | some v1 =>
                              cases l1' : p1'.lookup k with
                              | none => rw [l1, l1'] at hk1_eq; cases hk1_eq
                              | some v1' =>
                                  cases l2 : p2.lookup k with
                                  | none =>
                                      cases l2' : p2'.lookup k with
                                      | some _ => rw [l2, l2'] at hk2_eq; cases hk2_eq
                                      | none =>
                                          simp only [l1, l2, l1', l2', Option.some.injEq] at hka hkb
                                          subst hka; subst hkb
                                          exact hl1 k v1 v1' l1 l1'
                                  | some v2 =>
                                      cases l2' : p2'.lookup k with
                                      | none => rw [l2, l2'] at hk2_eq; cases hk2_eq
                                      | some v2' =>
                                          simp only [l1, l2, l1', l2', Option.some.injEq] at hka hkb
                                          subst hka; subst hkb
                                          exact ih v1 v1' v2 v2'
                                            (hx.2.2.2.2.1.lookup_wf l1) (hx'.2.2.2.2.1.lookup_wf l1')
                                            (hy.2.2.2.2.1.lookup_wf l2) (hy'.2.2.2.2.1.lookup_wf l2')
                                            (hl1 k v1 v1' l1 l1') (hl2 k v2 v2' l2 l2')
  let d := max (max s1.depth s1'.depth) (max (max s2.depth s2'.depth)
    (max (Summary.combine s1 s2).depth (Summary.combine s1' s2').depth))
  rw [Summary.semEq_iff_aux d _ _ (by omega)]
  exact h d s1 s1' s2 s2' h1 h1' h2 h2'
    ((Summary.semEq_iff_aux d s1 s1' (by omega)).mp he1)
    ((Summary.semEq_iff_aux d s2 s2' (by omega)).mp he2)

/-- **Any permutation of input documents preserves all order-insensitive semantic facts!** -/
theorem Summary.fold_perm_semEq {xs ys : List JVal} (hp : xs.Perm ys) :
    Summary.SemEq (Summary.fold xs) (Summary.fold ys) := by
  have hcongr_list : ∀ (ws : List JVal) (a b : Summary),
      a.WF → b.WF → a.SemEq b →
      (ws.foldl (fun acc v => Summary.combine acc (Summary.ofVal v)) a).SemEq
      (ws.foldl (fun acc v => Summary.combine acc (Summary.ofVal v)) b) := by
    intro ws; induction ws with
    | nil => intro _ _ _ _ hab; exact hab
    | cons w ws ihw =>
        intro a b ha hb hab
        have hw := Summary.wf_ofVal_all w
        exact ihw _ _ (Summary.wf_combine ha hw) (Summary.wf_combine hb hw)
          (Summary.combine_congr_semEq ha hb hw hw hab (Summary.semEq_refl _))
  have hfold : ∀ (zs ws : List JVal) (acc1 acc2 : Summary),
      acc1.WF → acc2.WF → acc1.SemEq acc2 → zs.Perm ws →
      (zs.foldl (fun a v => Summary.combine a (Summary.ofVal v)) acc1).SemEq
      (ws.foldl (fun a v => Summary.combine a (Summary.ofVal v)) acc2) := by
    intro zs ws acc1 acc2 h1 h2 he hp'
    induction hp' generalizing acc1 acc2 with
    | nil => exact he
    | cons x _ ih =>
        exact ih _ _
          (Summary.wf_combine h1 (Summary.wf_ofVal_all x))
          (Summary.wf_combine h2 (Summary.wf_ofVal_all x))
          (Summary.combine_congr_semEq h1 h2 (Summary.wf_ofVal_all x) (Summary.wf_ofVal_all x)
            he (Summary.semEq_refl _))
    | swap x y zs =>
        simp only [List.foldl_cons]
        have hx := Summary.wf_ofVal_all x
        have hy := Summary.wf_ofVal_all y
        have hstep :
            (Summary.combine (Summary.combine acc1 (Summary.ofVal y)) (Summary.ofVal x)).SemEq
            (Summary.combine (Summary.combine acc2 (Summary.ofVal x)) (Summary.ofVal y)) := by
          rw [Summary.combine_assoc h1 hy hx, Summary.combine_assoc h2 hx hy]
          exact Summary.combine_congr_semEq h1 h2
            (Summary.wf_combine hy hx) (Summary.wf_combine hx hy)
            he (Summary.combine_comm_semEq hy hx)
        exact hcongr_list zs _ _
          (Summary.wf_combine (Summary.wf_combine h1 hy) hx)
          (Summary.wf_combine (Summary.wf_combine h2 hx) hy) hstep
    | trans _ _ ih1 ih2 =>
        exact Summary.semEq_trans (ih1 acc1 acc2 h1 h2 he) (ih2 acc2 acc2 h2 h2 (Summary.semEq_refl _))
  exact hfold xs ys .empty .empty Summary.wf_empty Summary.wf_empty (Summary.semEq_refl _) hp

/-! ### Canonicalized Summary: strictly commutative idempotent monoid -/

def PropList.insertSortedProp (k : String) (v : Summary) : PropList → PropList
  | .nil => .cons k v .nil
  | .cons k' v' t =>
      if strLt k k' then .cons k v (.cons k' v' t)
      else if k = k' then .cons k' (Summary.combine v' v) t
      else .cons k' v' (PropList.insertSortedProp k v t)

mutual
def Summary.canonicalize : Summary → Summary
  | .mk n b num st a o _ =>
      let a' := ArrOpt.canonicalize a
      let o' := ObjOpt.canonicalize o
      let c' := (if o'.isSome then [.obj] else []) ++ (if a'.isSome then [.arr] else [])
      .mk n b num st a' o' c'

def ArrOpt.canonicalize : ArrOpt → ArrOpt
  | .none => .none
  | .some i => .some (Summary.canonicalize i)

def ObjOpt.canonicalize : ObjOpt → ObjOpt
  | .none => .none
  | .some p r => .some (PropList.canonicalize p) r

def PropList.canonicalize : PropList → PropList
  | .nil => .nil
  | .cons k v t => PropList.insertSortedProp k (Summary.canonicalize v) (PropList.canonicalize t)
end

@[simp] theorem Summary.canonicalize_mk (n b : Bool) (num : Option NumKind) (st : Bool)
    (a : ArrOpt) (o : ObjOpt) (c : List CompoundTag) :
    Summary.canonicalize (.mk n b num st a o c) =
      let a' := ArrOpt.canonicalize a
      let o' := ObjOpt.canonicalize o
      .mk n b num st a' o' ((if o'.isSome then [.obj] else []) ++ (if a'.isSome then [.arr] else [])) := by
  rw [Summary.canonicalize]
@[simp] theorem ArrOpt.canonicalize_none : ArrOpt.canonicalize .none = .none := by
  rw [ArrOpt.canonicalize]
@[simp] theorem ArrOpt.canonicalize_some (i : Summary) :
    ArrOpt.canonicalize (.some i) = .some i.canonicalize := by rw [ArrOpt.canonicalize]
@[simp] theorem ObjOpt.canonicalize_none : ObjOpt.canonicalize .none = .none := by
  rw [ObjOpt.canonicalize]
@[simp] theorem ObjOpt.canonicalize_some (p : PropList) (r : List String) :
    ObjOpt.canonicalize (.some p r) = .some p.canonicalize r := by rw [ObjOpt.canonicalize]
@[simp] theorem PropList.canonicalize_nil : PropList.canonicalize .nil = .nil := by
  rw [PropList.canonicalize]
@[simp] theorem PropList.canonicalize_cons (k : String) (v : Summary) (t : PropList) :
    PropList.canonicalize (.cons k v t) = PropList.insertSortedProp k v.canonicalize t.canonicalize := by
  rw [PropList.canonicalize]

def PropList.SortedLT : PropList → Prop
  | .nil => True
  | .cons _ _ .nil => True
  | .cons k1 _ (.cons k2 v2 t) => strLt k1 k2 ∧ PropList.SortedLT (.cons k2 v2 t)

private theorem sortedLT_insertSortedProp (k : String) (v : Summary) (p : PropList)
    (h : p.SortedLT) : (PropList.insertSortedProp k v p).SortedLT := by
  have hP : ∀ q : PropList, q.SortedLT → (PropList.insertSortedProp k v q).SortedLT := by
    apply PropList.ind_len
    · intro _; trivial
    · intro k' v' t ih hq
      unfold PropList.insertSortedProp
      split
      · rename_i hlt; exact ⟨hlt, hq⟩
      · split
        · cases t <;> exact hq
        · rename_i hnlt hne
          have hgt : strLt k' k := by
            rcases strLt_trichotomy k k' with h1 | h1 | h1
            · exact absurd h1 hnlt
            · exact absurd h1 hne
            · exact h1
          have ht : t.SortedLT := by cases t with | nil => trivial | cons _ _ _ => exact hq.2
          have hins := ih ht
          cases hres : PropList.insertSortedProp k v t with
          | nil =>
              cases t with
              | nil => simp [PropList.insertSortedProp] at hres
              | cons k2 v2 t2 =>
                  simp only [PropList.insertSortedProp] at hres
                  split at hres <;> try cases hres
                  split at hres <;> cases hres
          | cons kb vb tb =>
              rw [hres] at hins
              refine ⟨?_, hins⟩
              cases t with
              | nil =>
                  simp only [PropList.insertSortedProp] at hres
                  injection hres with hk; subst hk; exact hgt
              | cons k2 v2 t2 =>
                  have hk'k2 : strLt k' k2 := hq.1
                  simp only [PropList.insertSortedProp] at hres
                  split at hres
                  · injection hres with hk; subst hk; exact hgt
                  · split at hres
                    · injection hres with hk; subst hk; exact hk'k2
                    · injection hres with hk; subst hk; exact hk'k2
  exact hP p h

private theorem sortedLT_propList_hasKey_false {k : String} {p : PropList}
    (h : (PropList.cons k .empty p).SortedLT) : p.hasKey k = false := by
  have hlt : ∀ (q : PropList) (a : String), (PropList.cons a .empty q).SortedLT →
      ∀ x ∈ q.keys, strLt a x := by
    apply PropList.ind_len
    · intro _ _ x hx; simp [PropList.keys] at hx
    · intro k' v' t ih a ha x hx
      simp only [PropList.keys, List.mem_cons] at hx
      rcases hx with rfl | hxt
      · exact ha.1
      · have hsub : (PropList.cons k' .empty t).SortedLT := by
          cases t with | nil => trivial | cons k2 v2 t2 => exact ha.2
        exact strLt_trans ha.1 (ih k' hsub x hxt)
  rw [PropList.hasKey_false_iff_not_mem]
  intro hm
  exact strLt_irrefl k (hlt p k h k hm)

private theorem sortedLT_propList_noDupKeys {p : PropList} (h : p.SortedLT) : p.NoDupKeys := by
  have hP : ∀ q : PropList, q.SortedLT → q.NoDupKeys := by
    apply PropList.ind_len
    · intro _; trivial
    · intro k v t ih hq
      have hhead : (PropList.cons k .empty t).SortedLT := by
        cases t with | nil => trivial | cons _ _ _ => exact hq
      have ht : t.SortedLT := by
        cases t with | nil => trivial | cons _ _ _ => exact hq.2
      exact ⟨sortedLT_propList_hasKey_false hhead, ih ht⟩
  exact hP p h

private theorem sortedLT_propList_ext {p1 p2 : PropList}
    (h1 : p1.SortedLT) (h2 : p2.SortedLT)
    (hhk : ∀ k, p1.hasKey k = p2.hasKey k)
    (hlook : ∀ k, p1.lookup k = p2.lookup k) : p1 = p2 := by
  have hkeys : p1.keys = p2.keys := by
    have hs : ∀ q : PropList, q.SortedLT → SortedLT q.keys := by
      apply PropList.ind_len
      · intro _; trivial
      · intro k v t ih hq
        cases t with
        | nil => trivial
        | cons k2 v2 t2 => exact ⟨hq.1, ih hq.2⟩
    exact SortedLT.ext (hs p1 h1) (hs p2 h2) (fun x => by
      rw [← PropList.hasKey_iff_mem_keys, ← PropList.hasKey_iff_mem_keys, hhk x])
  exact PropList.ext_keys_lookup (sortedLT_propList_noDupKeys h1)
    (sortedLT_propList_noDupKeys h2) hkeys hlook

private theorem hasKey_insertSortedProp (k x : String) (v : Summary) (p : PropList) :
    (PropList.insertSortedProp k v p).hasKey x = ((x == k) || p.hasKey x) := by
  apply PropList.ind_len (P := fun q => (PropList.insertSortedProp k v q).hasKey x = ((x == k) || q.hasKey x)) _ _ p
  · simp [PropList.insertSortedProp, PropList.hasKey]
  · intro k' v' t ih
    unfold PropList.insertSortedProp
    split
    · simp [PropList.hasKey]
    · split
      · rename_i heq; subst heq; simp only [PropList.hasKey]; cases (x == k) <;> simp
      · simp only [PropList.hasKey, ih]
        cases (x == k') <;> cases (x == k) <;> simp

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
      unfold PropList.insertSortedProp
      by_cases hlt : strLt k k'
      · simp [hlt, PropList.lookup]
      · by_cases heq : k = k'
        · exact absurd heq hne
        · simp only [hlt, heq, ↓reduceIte, PropList.lookup, ih hq.2]
          by_cases hxk' : x = k'
          · subst hxk'; simp [beq_false_of_ne hne.symm]
          · simp [beq_false_of_ne hxk']
  exact hP p hf

private theorem canonicalize_sorted (p : PropList) : p.canonicalize.SortedLT := by
  apply PropList.ind_len (P := fun q => q.canonicalize.SortedLT) _ _ p
  · trivial
  · intro k v t ih; exact sortedLT_insertSortedProp k v.canonicalize t.canonicalize ih

private theorem canonicalize_hasKey (k : String) (p : PropList) :
    p.canonicalize.hasKey k = p.hasKey k := by
  apply PropList.ind_len (P := fun q => q.canonicalize.hasKey k = q.hasKey k) _ _ p
  · rfl
  · intro k' v' t ih
    rw [PropList.canonicalize_cons, hasKey_insertSortedProp, ih, PropList.hasKey]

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

private theorem canonicalize_isSome_arr (a : ArrOpt) : a.canonicalize.isSome = a.isSome := by
  cases a <;> simp [ArrOpt.isSome]
private theorem canonicalize_isSome_obj (o : ObjOpt) : o.canonicalize.isSome = o.isSome := by
  cases o <;> simp [ObjOpt.isSome]

/-- **Exact canonicalization:** semantically equivalent well-formed summaries produce
    syntactically identical canonical summaries! -/
theorem Summary.canonical_eq_of_semEq {s1 s2 : Summary} (h1 : s1.WF) (h2 : s2.WF)
    (he : s1.SemEq s2) : s1.canonicalize = s2.canonicalize := by
  have h : ∀ (d : Nat) (x y : Summary), x.WF → y.WF → Summary.SemEqAux d x y →
      x.depth ≤ d → x.canonicalize = y.canonicalize := by
    intro d; induction d with
    | zero => intro x _ _ _ _ hd; have := x.depth_pos; omega
    | succ d ih =>
        intro x y hx hy hxy hd
        cases x with | mk n1 b1 num1 st1 a1 o1 c1 =>
        cases y with | mk n2 b2 num2 st2 a2 o2 c2 =>
        simp only [Summary.depth_mk] at hd
        rcases hxy with ⟨hn, hb, hnum, hst, ha, ho⟩
        subst hn; subst hb; subst hnum; subst hst
        simp only [Summary.WF] at hx hy
        have haeq : a1.canonicalize = a2.canonicalize := by
          cases a1 with
          | none => cases a2 with | none => simp | some _ => cases ha
          | some i1 =>
              cases a2 with
              | none => cases ha
              | some i2 =>
                  simp only [ArrOpt.canonicalize_some]; congr 1
                  exact ih i1 i2 hx.2.2.2.1 hy.2.2.2.1 ha (by simp only [ArrOpt.depth_some] at hd; omega)
        have hoeq : o1.canonicalize = o2.canonicalize := by
          cases o1 with
          | none => cases o2 with | none => simp | some _ _ => cases ho
          | some p1 r1 =>
              cases o2 with
              | none => cases ho
              | some p2 r2 =>
                  rcases ho with ⟨hr, hhk, hlk⟩; subst hr
                  simp only [ObjOpt.canonicalize_some]; congr 1
                  have hnd1 := hx.2.2.2.2.1.noDupKeys
                  have hnd2 := hy.2.2.2.2.1.noDupKeys
                  apply sortedLT_propList_ext (canonicalize_sorted p1) (canonicalize_sorted p2)
                  · intro k; rw [canonicalize_hasKey, canonicalize_hasKey, hhk k]
                  · intro k
                    rw [canonicalize_lookup hnd1, canonicalize_lookup hnd2]
                    cases l1 : p1.lookup k with
                    | none =>
                        have hf := (PropList.lookup_none_iff_hasKey_false k p1).mp l1
                        rw [hhk k] at hf
                        rw [(PropList.lookup_none_iff_hasKey_false k p2).mpr hf]
                    | some v1 =>
                        have ht := PropList.lookup_some_hasKey l1
                        rw [hhk k] at ht
                        cases l2 : p2.lookup k with
                        | none =>
                            have hf := (PropList.lookup_none_iff_hasKey_false k p2).mp l2
                            rw [hf] at ht; cases ht
                        | some v2 =>
                            simp only [Option.map_some]; congr 1
                            exact ih v1 v2
                              (hx.2.2.2.2.1.lookup_wf l1) (hy.2.2.2.2.1.lookup_wf l2)
                              (hlk k v1 v2 l1 l2)
                              (Nat.le_trans (PropList.depth_le_of_lookup l1)
                                (by simp only [ObjOpt.depth_some] at hd; omega))
        simp only [Summary.canonicalize_mk, haeq, hoeq]
  exact h _ s1 s2 h1 h2 he (Nat.le_max_left _ _)

/-- **Canonicalized merge is strictly commutative!** -/
theorem Summary.canonical_combine_comm {s1 s2 : Summary} (h1 : s1.WF) (h2 : s2.WF) :
    (Summary.combine s1 s2).canonicalize = (Summary.combine s2 s1).canonicalize :=
  Summary.canonical_eq_of_semEq (Summary.wf_combine h1 h2) (Summary.wf_combine h2 h1)
    (Summary.combine_comm_semEq h1 h2)

/-! ## 10. Soundness (`acceptsBase`) -/

private theorem accepts_assemble_of_mem_bare (nb : List JSchema) (bs : List TypeAtom)
    (t : TypeAtom) (v : JVal) (hm : t ∈ bs) (hmt : Ref.matchesTypeAtom t v = true) :
    Ref.acceptsBase (assembleBaseSchema nb bs) v = true := by
  have hmem_any : ∀ (xs : List JSchema) (s : JSchema),
      s ∈ xs → Ref.acceptsBase s v = true →
      Ref.acceptsAnyOf (SchemaList.ofList xs) v = true := by
    intro xs; induction xs with
    | nil => intro _ h; cases h
    | cons x xs ih =>
        intro s hs hacc; simp only [List.mem_cons] at hs
        rcases hs with rfl | hrest
        · simp [SchemaList.ofList, Ref.acceptsAnyOf, hacc]
        · simp [SchemaList.ofList, Ref.acceptsAnyOf, ih s hrest hacc]
  have htype : Ref.acceptsBase (.typeOnly bs) v = true := by
    simp only [Ref.acceptsBase, List.any_eq_true]; exact ⟨t, hm, hmt⟩
  cases bs with
  | nil => cases hm
  | cons b1 rest =>
      cases rest with
      | nil =>
          simp only [List.mem_singleton] at hm; subst hm
          cases nb with
          | nil => exact htype
          | cons h tl =>
              simp only [assembleBaseSchema, Ref.acceptsBase]
              exact hmem_any ((h :: tl) ++ [.typeOnly [t]]) (.typeOnly [t]) (by simp) htype
      | cons b2 rest2 =>
          cases nb with
          | nil => exact htype
          | cons h tl =>
              simp only [assembleBaseSchema, Ref.acceptsBase]
              exact hmem_any ((h :: tl) ++ [.typeOnly (b1 :: b2 :: rest2)])
                (.typeOnly (b1 :: b2 :: rest2)) (by simp) htype

private theorem accepts_assemble_of_mem_nonBare (nb : List JSchema) (bs : List TypeAtom)
    (s : JSchema) (v : JVal) (hm : s ∈ nb) (hacc : Ref.acceptsBase s v = true) :
    Ref.acceptsBase (assembleBaseSchema nb bs) v = true := by
  have hmem_any : ∀ (xs : List JSchema),
      s ∈ xs → Ref.acceptsAnyOf (SchemaList.ofList xs) v = true := by
    intro xs; induction xs with
    | nil => intro h; cases h
    | cons x xs ih =>
        intro hs; simp only [List.mem_cons] at hs
        rcases hs with rfl | hrest
        · simp [SchemaList.ofList, Ref.acceptsAnyOf, hacc]
        · simp [SchemaList.ofList, Ref.acceptsAnyOf, ih hrest]
  cases bs with
  | nil =>
      cases nb with
      | nil => cases hm
      | cons h tl =>
          cases tl with
          | nil => simp at hm; subst hm; exact hacc
          | cons h2 tl2 => simp only [assembleBaseSchema, Ref.acceptsBase]; exact hmem_any _ hm
  | cons b1 rest =>
      cases rest with
      | nil =>
          cases nb with
          | nil => cases hm
          | cons nh nt =>
              simp only [assembleBaseSchema, Ref.acceptsBase]
              exact hmem_any ((nh :: nt) ++ [.typeOnly [b1]]) (List.mem_append_left _ hm)
      | cons b2 rest2 =>
          cases nb with
          | nil => cases hm
          | cons nh nt =>
              simp only [assembleBaseSchema, Ref.acceptsBase]
              exact hmem_any ((nh :: nt) ++ [.typeOnly (b1 :: b2 :: rest2)]) (List.mem_append_left _ hm)

/-- Depth-indexed `Summary.FitsAt d s v`: holds when `v`'s shape (including every present
    object key) is recorded in `s` down to depth `d`. -/
def Summary.FitsAt : Nat → Summary → JVal → Prop
  | 0, _, _ => True
  | _ + 1, .mk n _ _ _ _ _ _, .null => n = true
  | _ + 1, .mk _ b _ _ _ _ _, .bool _ => b = true
  | _ + 1, .mk _ _ num _ _ _ _, .int _ => num.isSome = true
  | _ + 1, .mk _ _ num _ _ _ _, .float _ => num = some .float
  | _ + 1, .mk _ _ _ st _ _ _, .str _ => st = true
  | d + 1, .mk _ _ _ _ a _ _, .arr vs =>
      match a with
      | .none => False
      | .some it => ∀ x ∈ vs.toList, Summary.FitsAt d it x
  | d + 1, .mk _ _ _ _ _ o _, .obj fs =>
      match o with
      | .none => False
      | .some ps req =>
          (∀ k ∈ req, fs.hasKey k = true) ∧
          (∀ k v, (k, v) ∈ fs.toList → ∃ sv, ps.lookup k = some sv ∧ Summary.FitsAt d sv v)

def Summary.Fits (s : Summary) (v : JVal) : Prop := Summary.FitsAt s.depth s v

def Summary.SubsumedBy : Nat → Summary → Summary → Prop
  | 0, _, _ => True
  | d + 1, .mk n1 b1 num1 st1 a1 o1 _, .mk n2 b2 num2 st2 a2 o2 _ =>
      (n1 = true → n2 = true) ∧
      (b1 = true → b2 = true) ∧
      (match num1, num2 with
       | none, _ => True
       | some .int, some _ => True
       | some .float, some .float => True
       | _, _ => False) ∧
      (st1 = true → st2 = true) ∧
      (match a1, a2 with
       | .none, _ => True
       | .some i1, .some i2 => Summary.SubsumedBy d i1 i2
       | .some _, .none => False) ∧
      (match o1, o2 with
       | .none, _ => True
       | .some p1 r1, .some p2 r2 =>
           (∀ k ∈ r2, k ∈ r1) ∧
           (∀ k v1, p1.lookup k = some v1 →
             ∃ v2, p2.lookup k = some v2 ∧ Summary.SubsumedBy d v1 v2)
       | .some _ _, .none => False)

private theorem subsumedBy_refl (d : Nat) (s : Summary) : Summary.SubsumedBy d s s := by
  induction d generalizing s with
  | zero => trivial
  | succ d ih =>
      cases s with | mk n b num st a o c =>
      refine ⟨id, id, ?_, id, ?_, ?_⟩
      · cases num with | none => trivial | some k => cases k <;> trivial
      · cases a <;> simp [ih]
      · cases o with
        | none => trivial
        | some p r => exact ⟨fun _ h => h, fun k v hl => ⟨v, hl, ih v⟩⟩

theorem Summary.subsumedBy_combine_left (d : Nat) (s1 s2 : Summary) (h1 : s1.WF) (h2 : s2.WF) :
    Summary.SubsumedBy d s1 (Summary.combine s1 s2) := by
  induction d generalizing s1 s2 with
  | zero => trivial
  | succ d ih =>
      cases s1 with | mk n1 b1 num1 st1 a1 o1 c1 =>
      cases s2 with | mk n2 b2 num2 st2 a2 o2 c2 =>
      simp only [Summary.combine_mk, Summary.SubsumedBy, Summary.WF] at h1 h2 ⊢
      refine ⟨fun h => by simp [h], fun h => by simp [h], ?_, fun h => by simp [h], ?_, ?_⟩
      · cases num1 with
        | none => trivial
        | some k1 =>
            cases num2 with
            | none => cases k1 <;> simp [optNumJoin]
            | some k2 => cases k1 <;> cases k2 <;> simp [optNumJoin, NumKind.join]
      · cases a1 with
        | none => trivial
        | some i1 =>
            cases a2 with
            | none => simp only [ArrOpt.combine_none_right]; exact subsumedBy_refl d i1
            | some i2 => simp only [ArrOpt.combine_some]; exact ih i1 i2 h1.2.2.2.1 h2.2.2.2.1
      · cases o1 with
        | none => trivial
        | some p1 r1 =>
            cases o2 with
            | none =>
                simp only [ObjOpt.combine_none_right]
                exact ⟨fun _ h => h, fun k v hl => ⟨v, hl, subsumedBy_refl d v⟩⟩
            | some p2 r2 =>
                simp only [ObjOpt.combine_some]
                have hnd2 := h2.2.2.2.2.1.noDupKeys
                refine ⟨fun k hk => ((mem_reqInter r1 r2 k).mp hk).1, fun k v1 hl1 => ?_⟩
                rw [PropList.lookup_merge k p1 p2 hnd2, hl1]
                cases l2 : p2.lookup k with
                | none => exact ⟨v1, rfl, subsumedBy_refl d v1⟩
                | some v2 =>
                    exact ⟨Summary.combine v1 v2, rfl,
                      ih v1 v2 (h1.2.2.2.2.1.lookup_wf hl1) (h2.2.2.2.2.1.lookup_wf l2)⟩

theorem Summary.subsumedBy_combine_right (d : Nat) (s1 s2 : Summary) (h1 : s1.WF) (h2 : s2.WF) :
    Summary.SubsumedBy d s2 (Summary.combine s1 s2) := by
  induction d generalizing s1 s2 with
  | zero => trivial
  | succ d ih =>
      cases s1 with | mk n1 b1 num1 st1 a1 o1 c1 =>
      cases s2 with | mk n2 b2 num2 st2 a2 o2 c2 =>
      simp only [Summary.combine_mk, Summary.SubsumedBy, Summary.WF] at h1 h2 ⊢
      refine ⟨fun h => by simp [h], fun h => by simp [h], ?_, fun h => by simp [h], ?_, ?_⟩
      · cases num2 with
        | none => trivial
        | some k2 =>
            cases num1 with
            | none => cases k2 <;> simp [optNumJoin]
            | some k1 => cases k1 <;> cases k2 <;> simp [optNumJoin, NumKind.join]
      · cases a2 with
        | none => trivial
        | some i2 =>
            cases a1 with
            | none => simp only [ArrOpt.combine_none_left]; exact subsumedBy_refl d i2
            | some i1 => simp only [ArrOpt.combine_some]; exact ih i1 i2 h1.2.2.2.1 h2.2.2.2.1
      · cases o2 with
        | none => trivial
        | some p2 r2 =>
            cases o1 with
            | none =>
                simp only [ObjOpt.combine_none_left]
                exact ⟨fun _ h => h, fun k v hl => ⟨v, hl, subsumedBy_refl d v⟩⟩
            | some p1 r1 =>
                simp only [ObjOpt.combine_some]
                have hnd2 := h2.2.2.2.2.1.noDupKeys
                refine ⟨fun k hk => ((mem_reqInter r1 r2 k).mp hk).2, fun k v2 hl2 => ?_⟩
                rw [PropList.lookup_merge k p1 p2 hnd2, hl2]
                cases l1 : p1.lookup k with
                | none => exact ⟨v2, rfl, subsumedBy_refl d v2⟩
                | some v1 =>
                    exact ⟨Summary.combine v1 v2, rfl,
                      ih v1 v2 (h1.2.2.2.2.1.lookup_wf l1) (h2.2.2.2.2.1.lookup_wf hl2)⟩

theorem Summary.fitsAt_mono : ∀ (d1 d2 : Nat) (s : Summary) (v : JVal),
    s.depth ≤ d1 → s.depth ≤ d2 → (Summary.FitsAt d1 s v ↔ Summary.FitsAt d2 s v) := by
  intro d1; induction d1 with
  | zero => intro _ s _ h1 _; have := s.depth_pos; omega
  | succ d1 ih =>
      intro d2 s v h1 h2
      cases d2 with
      | zero => have := s.depth_pos; omega
      | succ d2 =>
          cases s with | mk n b num st a o c =>
          simp only [Summary.depth_mk] at h1 h2
          cases v with
          | null | bool _ | int _ | float _ | str _ => rfl
          | arr vs =>
              cases a with
              | none => rfl
              | some it =>
                  simp only [Summary.FitsAt]
                  exact forall_congr' (fun x => imp_congr_right (fun _ =>
                    ih d2 it x (by simp only [ArrOpt.depth_some] at h1; omega)
                      (by simp only [ArrOpt.depth_some] at h2; omega)))
          | obj fs =>
              cases o with
              | none => rfl
              | some ps req =>
                  simp only [Summary.FitsAt]
                  refine and_congr_right (fun _ =>
                    forall_congr' (fun k => forall_congr' (fun w => imp_congr_right (fun _ =>
                      exists_congr (fun sv => and_congr_right (fun hl =>
                        ih d2 sv w
                          (Nat.le_trans (PropList.depth_le_of_lookup hl)
                            (by simp only [ObjOpt.depth_some] at h1; omega))
                          (Nat.le_trans (PropList.depth_le_of_lookup hl)
                            (by simp only [ObjOpt.depth_some] at h2; omega))))))))

theorem Summary.fitsAt_of_subsumedBy (d : Nat) (sv s : Summary) (v : JVal)
    (hf : Summary.FitsAt d sv v) (hsub : Summary.SubsumedBy d sv s) :
    Summary.FitsAt d s v := by
  induction d generalizing sv s v with
  | zero => trivial
  | succ d ih =>
      cases sv with | mk n1 b1 num1 st1 a1 o1 c1 =>
      cases s with | mk n2 b2 num2 st2 a2 o2 c2 =>
      rcases hsub with ⟨hn, hb, hnum, hst, ha, ho⟩
      cases v with
      | null => exact hn hf
      | bool _ => exact hb hf
      | int _ =>
          cases num1 with
          | none => simp [Summary.FitsAt] at hf
          | some k1 =>
              cases num2 with
              | none => cases k1 <;> simp at hnum
              | some _ => rfl
      | float _ =>
          simp only [Summary.FitsAt] at hf; subst hf
          cases num2 with
          | none => simp at hnum
          | some k2 => cases k2 with | int => simp at hnum | float => rfl
      | str _ => exact hst hf
      | arr vs =>
          cases a1 with
          | none => simp [Summary.FitsAt] at hf
          | some i1 =>
              cases a2 with
              | none => simp at ha
              | some i2 =>
                  intro x hx
                  exact ih i1 i2 x (hf x hx) ha
      | obj fs =>
          cases o1 with
          | none => simp [Summary.FitsAt] at hf
          | some p1 r1 =>
              cases o2 with
              | none => simp at ho
              | some p2 r2 =>
                  refine ⟨fun k hk => hf.1 k (ho.1 k hk), fun k w hkw => ?_⟩
                  obtain ⟨v1, hl1, hf1⟩ := hf.2 k w hkw
                  obtain ⟨v2, hl2, hsub'⟩ := ho.2 k v1 hl1
                  exact ⟨v2, hl2, ih v1 v2 w hf1 hsub'⟩

theorem Summary.fits_of_subsumedBy_any {sv s : Summary} {v : JVal}
    (hf : Summary.Fits sv v)
    (hsub : ∀ d, Summary.SubsumedBy d sv s) :
    Summary.Fits s v := by
  let d := max sv.depth s.depth
  have h1 : Summary.FitsAt d sv v :=
    (Summary.fitsAt_mono sv.depth d sv v (Nat.le_refl _) (Nat.le_max_left _ _)).mp hf
  have h2 : Summary.FitsAt d s v := Summary.fitsAt_of_subsumedBy d sv s v h1 (hsub d)
  exact (Summary.fitsAt_mono s.depth d s v (Nat.le_refl _) (Nat.le_max_right _ _)).mpr h2

private theorem accepts_of_fitsAt : ∀ (d : Nat) (s : Summary) (v : JVal),
    s.depth ≤ d → s.WF → Summary.FitsAt d s v → Ref.acceptsBase s.toBaseSchema v = true := by
  intro d; induction d with
  | zero => intro s _ hd; have := s.depth_pos; omega
  | succ d ih =>
      intro s v hd hwf hf
      cases s with | mk n b num st a o c =>
      rw [Summary.toBaseSchema_eq]
      simp only [Summary.depth_mk] at hd
      simp only [Summary.WF] at hwf
      cases v with
      | null =>
          exact accepts_assemble_of_mem_bare _ _ .null .null
            (by simp only [Summary.FitsAt] at hf; subst hf; simp [bareTypeList]) rfl
      | bool bv =>
          exact accepts_assemble_of_mem_bare _ _ .boolean (.bool bv)
            (by simp only [Summary.FitsAt] at hf; subst hf; simp [bareTypeList]) rfl
      | int nv =>
          cases num with
          | none => simp [Summary.FitsAt] at hf
          | some nk =>
              cases nk with
              | int => exact accepts_assemble_of_mem_bare _ _ .integer (.int nv) (by simp [bareTypeList]) rfl
              | float => exact accepts_assemble_of_mem_bare _ _ .number (.int nv) (by simp [bareTypeList]) rfl
      | float rv =>
          simp only [Summary.FitsAt] at hf; subst hf
          exact accepts_assemble_of_mem_bare _ _ .number (.float rv) (by simp [bareTypeList]) rfl
      | str sv =>
          exact accepts_assemble_of_mem_bare _ _ .string (.str sv)
            (by simp only [Summary.FitsAt] at hf; subst hf; simp [bareTypeList]) rfl
      | arr vs =>
          cases a with
          | none => simp [Summary.FitsAt] at hf
          | some it =>
              have hmem_c : CompoundTag.arr ∈ c := hwf.2.1.mpr rfl
              apply accepts_assemble_of_mem_nonBare _ _
                (JSchema.array false (.some it.toBaseSchema) (defaultArrayKwOrder true))
                (.arr vs) (List.mem_filterMap.mpr ⟨.arr, hmem_c, rfl⟩)
              simp only [Ref.acceptsBase]
              have hlist : ∀ (m : Nat) (l : JValList), l.toList.length ≤ m →
                  (∀ x ∈ l.toList, Summary.FitsAt d it x) →
                  Ref.acceptsAllList it.toBaseSchema l = true := by
                intro m; induction m with
                | zero =>
                    intro l hlen _; cases l with
                    | nil => simp [Ref.acceptsAllList]
                    | cons _ _ => simp [JValList.toList] at hlen
                | succ m ihm =>
                    intro l hlen hl; cases l with
                    | nil => simp [Ref.acceptsAllList]
                    | cons h t =>
                        simp only [JValList.toList, List.length_cons] at hlen
                        simp only [Ref.acceptsAllList, Bool.and_eq_true]
                        exact ⟨ih it h (by simp only [ArrOpt.depth_some] at hd; omega)
                                 hwf.2.2.2.1 (hl h (by simp [JValList.toList])),
                               ihm t (by omega) (fun x hx => hl x (by simp [JValList.toList, hx]))⟩
              exact hlist vs.toList.length vs (Nat.le_refl _) hf
      | obj fs =>
          cases o with
          | none => simp [Summary.FitsAt] at hf
          | some ps req =>
              cases ps with
              | nil =>
                  exact accepts_assemble_of_mem_bare _ _ .object (.obj fs)
                    (by simp [bareTypeList]) rfl
              | cons k0 v0 t0 =>
                  have hmem_c : CompoundTag.obj ∈ c := hwf.2.2.1.mpr rfl
                  let r := match req with | [] => none | ks => some ks
                  let recSch := JSchema.record false
                    (.some (PropList.toSchemaProps (.cons k0 v0 t0))) r
                    (defaultRecordKwOrder true r.isSome)
                  apply accepts_assemble_of_mem_nonBare _ _ recSch (.obj fs)
                    (List.mem_filterMap.mpr ⟨.obj, hmem_c, by rfl⟩)
                  have hobj_ok :
                      Ref.acceptsObjFields (PropList.toSchemaProps (.cons k0 v0 t0)) fs = true := by
                    have hfields : ∀ (m : Nat) (gs : JFieldList), gs.toList.length ≤ m →
                        (∀ k v, (k, v) ∈ gs.toList →
                          ∃ sv, (PropList.cons k0 v0 t0).lookup k = some sv ∧ Summary.FitsAt d sv v) →
                        Ref.acceptsObjFields (PropList.toSchemaProps (.cons k0 v0 t0)) gs = true := by
                      intro m; induction m with
                      | zero =>
                          intro gs hlen _; cases gs with
                          | nil => simp [Ref.acceptsObjFields]
                          | cons _ _ _ => simp [JFieldList.toList] at hlen
                      | succ m ihm =>
                          intro gs hlen hgs; cases gs with
                          | nil => simp [Ref.acceptsObjFields]
                          | cons fk fv ft =>
                              simp only [JFieldList.toList, List.length_cons] at hlen
                              simp only [Ref.acceptsObjFields, Bool.and_eq_true]
                              obtain ⟨sv, hl, hfsv⟩ := hgs fk fv (by simp [JFieldList.toList])
                              refine ⟨?_, ihm ft (by omega)
                                (fun k v hkv => hgs k v (by simp [JFieldList.toList, hkv]))⟩
                              rw [PropList.lookup_toSchemaProps, hl]
                              exact ih sv fv
                                (Nat.le_trans (PropList.depth_le_of_lookup hl)
                                  (by simp only [ObjOpt.depth_some] at hd; omega))
                                (hwf.2.2.2.2.1.lookup_wf hl) hfsv
                    exact hfields fs.toList.length fs (Nat.le_refl _) hf.2
                  cases req with
                  | nil =>
                      dsimp only [recSch, r]
                      rw [Ref.acceptsBase]
                      simpa [PropList.toSchemaProps_cons] using hobj_ok
                  | cons rk rks =>
                      dsimp only [recSch, r]
                      rw [Ref.acceptsBase]
                      simp only [Bool.and_eq_true, List.all_eq_true]
                      exact ⟨hf.1, hobj_ok⟩

private theorem wf_ofValList (l : JValList) : (Summary.ofValList l).WF := by
  have h : ∀ (m : Nat) (xs : JValList), xs.toList.length ≤ m → (Summary.ofValList xs).WF := by
    intro m; induction m with
    | zero =>
        intro xs hlen; cases xs with
        | nil => exact Summary.wf_empty
        | cons _ _ => simp [JValList.toList] at hlen
    | succ m ih =>
        intro xs hlen; cases xs with
        | nil => exact Summary.wf_empty
        | cons h t =>
            simp only [JValList.toList, List.length_cons] at hlen
            simp only [Summary.ofValList_cons]
            exact Summary.wf_combine (Summary.wf_ofVal_all h) (ih t (by omega))
  exact h l.toList.length l (Nat.le_refl _)

theorem Summary.fits_ofVal (v : JVal) : Summary.Fits (Summary.ofVal v) v := by
  have hS : ∀ (n : Nat),
      (∀ (x : JVal), sizeOf x ≤ n → Summary.Fits (Summary.ofVal x) x) ∧
      (∀ (vs : JValList), sizeOf vs ≤ n → ∀ z ∈ vs.toList, Summary.Fits (Summary.ofValList vs) z) ∧
      (∀ (fs : JFieldList), sizeOf fs ≤ n → ∀ acc : PropList, acc.WF →
        ∀ k w, (k, w) ∈ fs.toList →
        ∃ sv, (Summary.ofFieldList fs acc).lookup k = some sv ∧ Summary.Fits sv w) := by
    intro n; induction n with
    | zero =>
        refine ⟨fun x hx => by cases x <;> simp at hx,
                fun vs hv => by cases vs <;> simp at hv,
                fun fs hf => by cases fs <;> simp at hf⟩
    | succ n ih =>
        refine ⟨?_, ?_, ?_⟩
        · intro x hx; cases x with
          | null => simp [Summary.Fits, Summary.FitsAt, Summary.singletonNull]
          | bool _ => simp [Summary.Fits, Summary.FitsAt, Summary.singletonBool]
          | int _ => simp [Summary.Fits, Summary.FitsAt, Summary.singletonNum]
          | float _ => simp [Summary.Fits, Summary.FitsAt, Summary.singletonNum]
          | str _ => simp [Summary.Fits, Summary.FitsAt, Summary.singletonStr]
          | arr items =>
              have hit := ih.2.1 items (by simp at hx; omega)
              unfold Summary.Fits
              rw [Summary.ofVal_arr]
              simp only [Summary.singletonArr, Summary.depth_mk, ArrOpt.depth_some, ObjOpt.depth_none,
                Nat.max_zero]
              rw [Nat.add_comm 1 (1 + (Summary.ofValList items).depth)]
              simp only [Summary.FitsAt]
              intro z hz
              exact (Summary.fitsAt_mono (Summary.ofValList items).depth _ _ z
                (Nat.le_refl _) (by omega)).mp (hit z hz)
          | obj fs =>
              have hfs := ih.2.2 fs (by simp at hx; omega) .nil trivial
              unfold Summary.Fits
              rw [Summary.ofVal_obj]
              simp only [Summary.singletonObj, Summary.depth_mk, ArrOpt.depth_none, ObjOpt.depth_some,
                Nat.zero_max]
              rw [Nat.add_comm 1 (1 + (Summary.ofFieldList fs .nil).depth)]
              simp only [Summary.FitsAt]
              refine ⟨fun k hk => mem_keys_imp_hasKey k fs ((mem_sortStrings fs.keys k).mp hk), ?_⟩
              intro k w hkw
              obtain ⟨sv, hl, hfsv⟩ := hfs k w hkw
              have hdp := PropList.depth_le_of_lookup hl
              exact ⟨sv, hl, (Summary.fitsAt_mono sv.depth _ sv w (Nat.le_refl _) (by omega)).mp hfsv⟩
        · intro vs hv z hz; cases vs with
          | nil => simp [JValList.toList] at hz
          | cons h t =>
              simp only [JValList.toList, List.mem_cons] at hz
              simp only [Summary.ofValList_cons]
              have hwh := Summary.wf_ofVal_all h
              have hwt := wf_ofValList t
              rcases hz with rfl | hzt
              · exact Summary.fits_of_subsumedBy_any (ih.1 z (by simp at hv; omega))
                  (fun d => Summary.subsumedBy_combine_left d _ _ hwh hwt)
              · exact Summary.fits_of_subsumedBy_any (ih.2.1 t (by simp at hv; omega) z hzt)
                  (fun d => Summary.subsumedBy_combine_right d _ _ hwh hwt)
        · intro fs hf acc hacc k' w' hmem; cases fs with
          | nil => simp [JFieldList.toList] at hmem
          | cons k w t =>
              simp only [JFieldList.toList, List.mem_cons] at hmem
              simp only [Summary.ofFieldList_cons]
              have hwwf := Summary.wf_ofVal_all w
              have hacc' := PropList.insertOrMerge_wf_gen (k := k) hwwf hacc
                (fun v' hv' => Summary.wf_combine hv' hwwf)
              rcases hmem with heq | hmt
              · obtain ⟨hk', hw'⟩ := Prod.mk.inj heq
                rw [hk', hw']
                have hstep : ∃ sv, (PropList.insertOrMerge k (Summary.ofVal w) acc).lookup k = some sv ∧
                    Summary.Fits sv w := by
                  rw [PropList.lookup_insertOrMerge_eq]
                  cases hpl : acc.lookup k with
                  | none => exact ⟨Summary.ofVal w, rfl, ih.1 w (by simp at hf; omega)⟩
                  | some v' =>
                      exact ⟨Summary.combine v' (Summary.ofVal w), rfl,
                        Summary.fits_of_subsumedBy_any (ih.1 w (by simp at hf; omega))
                          (fun d => Summary.subsumedBy_combine_right d v' _ (hacc.lookup_wf hpl) hwwf)⟩
                obtain ⟨sv0, hl0, hf0⟩ := hstep
                have hmono : ∀ (m : Nat) (gs : JFieldList) (a : PropList) (sv : Summary),
                    gs.toList.length ≤ m → a.WF → a.lookup k = some sv → Summary.Fits sv w →
                    ∃ sv', (Summary.ofFieldList gs a).lookup k = some sv' ∧ Summary.Fits sv' w := by
                  intro m; induction m with
                  | zero =>
                      intro gs a sv hlen _ hl hfw; cases gs with
                      | nil => exact ⟨sv, hl, hfw⟩
                      | cons _ _ _ => simp [JFieldList.toList] at hlen
                  | succ m ihm =>
                      intro gs a sv hlen ha hl hfw; cases gs with
                      | nil => exact ⟨sv, hl, hfw⟩
                      | cons gk gv gt =>
                          simp only [JFieldList.toList, List.length_cons] at hlen
                          have hgvwf := Summary.wf_ofVal_all gv
                          have ha' := PropList.insertOrMerge_wf_gen (k := gk) hgvwf ha
                            (fun x hx => Summary.wf_combine hx hgvwf)
                          by_cases hkeq : k = gk
                          · rw [← hkeq] at ha' ⊢
                            have hl' : (PropList.insertOrMerge k (Summary.ofVal gv) a).lookup k =
                                some (Summary.combine sv (Summary.ofVal gv)) := by
                              rw [PropList.lookup_insertOrMerge_eq, hl]
                            exact ihm gt _ _ (by omega) ha' hl'
                              (Summary.fits_of_subsumedBy_any hfw
                                (fun d => Summary.subsumedBy_combine_left d sv _ (ha.lookup_wf hl) hgvwf))
                          · have hl' : (PropList.insertOrMerge gk (Summary.ofVal gv) a).lookup k = some sv := by
                              rw [PropList.lookup_insertOrMerge_ne hkeq, hl]
                            exact ihm gt _ _ (by omega) ha' hl' hfw
                exact hmono t.toList.length t _ sv0 (Nat.le_refl _) hacc' hl0 hf0
              · exact ih.2.2 t (by simp at hf; omega) _ hacc' k' w' hmt
  exact (hS (sizeOf v)).1 v (Nat.le_refl _)

/-- **Soundness of `Summary.fold`:** every document in `docs` is strictly accepted by
    `(Summary.fold docs).toBaseSchema`! -/
theorem Summary.fold_sound (docs : List JVal) :
    ∀ d ∈ docs, Ref.acceptsBase (Summary.fold docs).toBaseSchema d = true := by
  have hkeep : ∀ (ys : List JVal) (b : Summary) (d : JVal),
      b.WF → Summary.Fits b d →
      Summary.Fits (ys.foldl (fun a v => Summary.combine a (Summary.ofVal v)) b) d := by
    intro ys; induction ys with
    | nil => intro _ _ _ h; exact h
    | cons y ys ihy =>
        intro b d hb hfd
        have hy := Summary.wf_ofVal_all y
        exact ihy (Summary.combine b (Summary.ofVal y)) d (Summary.wf_combine hb hy)
          (Summary.fits_of_subsumedBy_any hfd (fun dep => Summary.subsumedBy_combine_left dep b _ hb hy))
  have hsub : ∀ (xs : List JVal) (acc : Summary) (d : JVal),
      acc.WF → d ∈ xs →
      Summary.Fits (xs.foldl (fun a v => Summary.combine a (Summary.ofVal v)) acc) d := by
    intro xs; induction xs with
    | nil => intro _ _ _ h; cases h
    | cons x xs ih =>
        intro acc d hacc hmem
        simp only [List.foldl_cons]
        have hx := Summary.wf_ofVal_all x
        rcases List.mem_cons.mp hmem with rfl | hrest
        · exact hkeep xs (Summary.combine acc (Summary.ofVal d)) d (Summary.wf_combine hacc hx)
            (Summary.fits_of_subsumedBy_any (Summary.fits_ofVal d)
              (fun dep => Summary.subsumedBy_combine_right dep acc _ hacc hx))
        · exact ih (Summary.combine acc (Summary.ofVal x)) d (Summary.wf_combine hacc hx) hrest
  intro d hd
  exact accepts_of_fitsAt _ _ d (Nat.le_refl _) (Summary.wf_fold docs)
    (hsub docs .empty d Summary.wf_empty hd)

/-! ## 11. Conditional Early-Commitment Theorem (Homogeneous Forced Map) -/

/-- Collapsing all properties of a map-typed object into a single value summary yields the
    exact same `forcedMapValueSchema` whenever every key already shares the same non-null
    scalar summary and none of the keys appear in `noUnify`. -/
theorem early_map_commit_homogeneous_exact (cfg : Config) (fieldName : String)
    (k0 : String) (ks : List String) (t : TypeAtom)
    (ht : t = .string ∨ t = .integer ∨ t = .number ∨ t = .boolean)
    (_hnoUnify : ∀ k ∈ k0 :: ks, cfg.isNoUnify k = false) :
    let ps := SchemaProps.ofList ((k0 :: ks).map (fun k => (k, JSchema.typeOnly [t])))
    let fullObj := JSchema.record false (.some ps) none (defaultRecordKwOrder true false)
    Ref.forcedMapValueSchema cfg (some fieldName) fullObj = JSchema.typeOnly [t] := by
  intro ps fullObj
  have htoList : ps.toList = (k0 :: ks).map (fun k => (k, JSchema.typeOnly [t])) := by
    have haux : ∀ (ls : List String),
        (SchemaProps.ofList (ls.map (fun k => (k, JSchema.typeOnly [t])))).toList =
        ls.map (fun k => (k, JSchema.typeOnly [t])) := by
      intro ls; induction ls with
      | nil => rfl
      | cons l ls ih => simp [SchemaProps.ofList, SchemaProps.toList, ih]
    exact haux (k0 :: ks)
  have hnn : Ref.nonNullView (.typeOnly [t]) = .typeOnly [t] := by
    rcases ht with rfl | rfl | rfl | rfl <;> rfl
  have hnotNull : Ref.isNullSchema (.typeOnly [t]) = false := by
    rcases ht with rfl | rfl | rfl | rfl <;> rfl
  simp only [fullObj, Ref.forcedMapValueSchema, Ref.mapValueSchema, htoList,
    List.map_cons, List.map_map, Function.comp_def]
  have hfilt : (JSchema.typeOnly [t] :: ks.map (fun _ => JSchema.typeOnly [t])).filter
      (fun s => !Ref.isNullSchema s) =
      JSchema.typeOnly [t] :: ks.map (fun _ => JSchema.typeOnly [t]) := by
    rw [List.filter_eq_self]
    intro x hx; rcases List.mem_cons.mp hx with rfl | hx'
    · simp [hnotNull]
    · obtain ⟨_, _, rfl⟩ := List.mem_map.mp hx'; simp [hnotNull]
  rw [hfilt]
  simp [hnotNull, hnn]

/-! ## 12. Exact Equivalence with Shipped Sequential Builder (`Ref.shippedSeqBuild`) -/

mutual
/-- Maximum nesting depth of a JSON value (scalars have depth 1). -/
def JVal.maxDepth : JVal → Nat
  | .null | .bool _ | .int _ | .float _ | .str _ => 1
  | .arr vs => 1 + JValList.maxDepth vs
  | .obj fs => 1 + JFieldList.maxDepth fs

def JValList.maxDepth : JValList → Nat
  | .nil => 0
  | .cons h t => max (JVal.maxDepth h) (JValList.maxDepth t)

def JFieldList.maxDepth : JFieldList → Nat
  | .nil => 0
  | .cons _ v t => max (JVal.maxDepth v) (JFieldList.maxDepth t)
end

@[simp] theorem JVal.maxDepth_null : JVal.maxDepth .null = 1 := by rw [JVal.maxDepth]
@[simp] theorem JVal.maxDepth_bool (b : Bool) : JVal.maxDepth (.bool b) = 1 := by rw [JVal.maxDepth]
@[simp] theorem JVal.maxDepth_int (n : Int) : JVal.maxDepth (.int n) = 1 := by rw [JVal.maxDepth]
@[simp] theorem JVal.maxDepth_float (r : String) : JVal.maxDepth (.float r) = 1 := by rw [JVal.maxDepth]
@[simp] theorem JVal.maxDepth_str (s : String) : JVal.maxDepth (.str s) = 1 := by rw [JVal.maxDepth]
@[simp] theorem JVal.maxDepth_arr (vs : JValList) :
    JVal.maxDepth (.arr vs) = 1 + JValList.maxDepth vs := by rw [JVal.maxDepth]
@[simp] theorem JVal.maxDepth_obj (fs : JFieldList) :
    JVal.maxDepth (.obj fs) = 1 + JFieldList.maxDepth fs := by rw [JVal.maxDepth]
@[simp] theorem JValList.maxDepth_nil : JValList.maxDepth .nil = 0 := by rw [JValList.maxDepth]
@[simp] theorem JValList.maxDepth_cons (h : JVal) (t : JValList) :
    JValList.maxDepth (.cons h t) = max h.maxDepth t.maxDepth := by rw [JValList.maxDepth]
@[simp] theorem JFieldList.maxDepth_nil : JFieldList.maxDepth .nil = 0 := by rw [JFieldList.maxDepth]
@[simp] theorem JFieldList.maxDepth_cons (k : String) (v : JVal) (t : JFieldList) :
    JFieldList.maxDepth (.cons k v t) = max v.maxDepth t.maxDepth := by rw [JFieldList.maxDepth]

/-- Structural correspondence between `PropList` and `Ref.ShippedProps` preserving exact key order. -/
def PropsSim (rel : Summary → Ref.ShippedNode → Prop) : PropList → Ref.ShippedProps → Prop
  | .nil, .nil => True
  | .cons k1 v1 t1, .cons k2 v2 t2 => k1 = k2 ∧ rel v1 v2 ∧ PropsSim rel t1 t2
  | _, _ => False

/-- Exact structural simulation between a clean `Summary` and a `Ref.ShippedNode` with
    empty `extraKw` and no `Typeless` strategy. -/
def Simulates : Nat → Summary → Ref.ShippedNode → Prop
  | 0, _, _ => True
  | d + 1, .mk n b num st a o c, node =>
      let ss := node.strats.toList
      (∀ st' ∈ ss, st'.extraKw = [] ∧ st'.kind ≠ .typeless) ∧
      (ss.map Ref.ShippedStrat.kind).Nodup ∧
      (n = true ↔ Ref.ShippedStrat.null [] ∈ ss) ∧
      (b = true ↔ Ref.ShippedStrat.bool [] ∈ ss) ∧
      (match num with
       | none => ∀ k, Ref.ShippedStrat.num k [] ∉ ss
       | some k => Ref.ShippedStrat.num k [] ∈ ss) ∧
      (st = true ↔ Ref.ShippedStrat.str [] ∈ ss) ∧
      (match a with
       | .none => ∀ it, Ref.ShippedStrat.arr it [] ∉ ss
       | .some it => ∃ sn, Ref.ShippedStrat.arr sn [] ∈ ss ∧ Simulates d it sn) ∧
      (match o with
       | .none => ∀ ps req, Ref.ShippedStrat.obj ps req [] ∉ ss
       | .some ps req => ∃ sp, Ref.ShippedStrat.obj sp (some req) [] ∈ ss ∧
           PropsSim (Simulates d) ps sp) ∧
      (ss.filterMap (fun s => match s.kind with
        | .arr => some CompoundTag.arr
        | .obj => some CompoundTag.obj
        | _ => none) = c)

def SimulatesAll (s : Summary) (node : Ref.ShippedNode) : Prop :=
  ∀ d, Simulates d s node

/-! ### Bridge lemmas for field & array folding -/

private theorem ofFieldList_wf (fs : JFieldList) {acc : PropList} (hacc : acc.WF) :
    (Summary.ofFieldList fs acc).WF := by
  have hgen : ∀ (n : Nat) (gs : JFieldList) (a : PropList), gs.toList.length ≤ n →
      a.WF → (Summary.ofFieldList gs a).WF := by
    intro n; induction n with
    | zero =>
        intro gs a h ha
        cases gs with
        | nil => rw [Summary.ofFieldList_nil]; exact ha
        | cons _ _ _ => simp [JFieldList.toList] at h
    | succ n ihn =>
        intro gs a h ha
        cases gs with
        | nil => rw [Summary.ofFieldList_nil]; exact ha
        | cons gk gv gt =>
            simp only [JFieldList.toList, List.length_cons] at h
            have hgv := Summary.wf_ofVal_all gv
            rw [Summary.ofFieldList_cons]
            exact ihn gt _ (by omega)
              (PropList.insertOrMerge_wf_gen (k := gk) hgv ha
                (fun x hx => Summary.wf_combine hx hgv))
  exact hgen fs.toList.length fs acc (Nat.le_refl _) hacc

private theorem ofFieldList_eq_merge_aux (m : Nat) :
    ∀ (fs : JFieldList) (ps : PropList), fs.toList.length ≤ m → ps.WF →
      Summary.ofFieldList fs ps = PropList.merge ps (Summary.ofFieldList fs .nil) := by
  induction m with
  | zero =>
      intro fs ps hlen _
      cases fs with
      | nil => simp
      | cons _ _ _ => simp [JFieldList.toList] at hlen
  | succ m ih =>
      intro fs ps hlen hps
      cases fs with
      | nil => simp
      | cons k v t =>
          simp only [JFieldList.toList, List.length_cons] at hlen
          have hvwf := Summary.wf_ofVal_all v
          have hps' := PropList.insertOrMerge_wf_gen (k := k) hvwf hps
            (fun x hx => Summary.wf_combine hx hvwf)
          have hnil' : (PropList.insertOrMerge k (Summary.ofVal v) .nil).WF :=
            PropList.insertOrMerge_wf_gen (k := k) hvwf trivial (fun x hx => Summary.wf_combine hx hvwf)
          rw [Summary.ofFieldList_cons, Summary.ofFieldList_cons,
              ih t _ (by omega) hps', ih t _ (by omega) hnil']
          have ht_wf : (Summary.ofFieldList t .nil).WF := ofFieldList_wf t trivial
          have hnd_ps := hps.noDupKeys
          have hnd_k : (PropList.insertOrMerge k (Summary.ofVal v) .nil).NoDupKeys :=
            PropList.noDupKeys_insertOrMerge k (Summary.ofVal v) trivial
          have hnd_t := ht_wf.noDupKeys
          have hnd_l : (PropList.merge (PropList.insertOrMerge k (Summary.ofVal v) ps)
              (Summary.ofFieldList t .nil)).NoDupKeys :=
            PropList.noDupKeys_merge (PropList.noDupKeys_insertOrMerge k _ hnd_ps) hnd_t
          have hnd_r : (PropList.merge ps
              (PropList.merge (PropList.insertOrMerge k (Summary.ofVal v) .nil)
                (Summary.ofFieldList t .nil))).NoDupKeys :=
            PropList.noDupKeys_merge hnd_ps (PropList.noDupKeys_merge hnd_k hnd_t)
          apply PropList.ext_keys_lookup hnd_l hnd_r
          · rw [PropList.keys_merge _ _ hnd_t,
                PropList.keys_insertOrMerge,
                PropList.keys_merge _ _ (PropList.noDupKeys_merge hnd_k hnd_t),
                PropList.keys_merge _ _ hnd_t,
                mergeKeys_assoc]
            simp [PropList.insertOrMerge_nil, PropList.keys]
          · intro x
            rw [PropList.lookup_merge x _ _ hnd_t,
                PropList.lookup_merge x _ _ (PropList.noDupKeys_merge hnd_k hnd_t),
                PropList.lookup_merge x _ _ hnd_t]
            by_cases hxk : x = k
            · subst hxk
              rw [PropList.lookup_insertOrMerge_eq, PropList.insertOrMerge_nil]
              simp only [PropList.lookup, beq_self_eq_true, ↓reduceIte]
              cases lp : ps.lookup x <;> cases lt : (Summary.ofFieldList t .nil).lookup x
              · rfl
              · rfl
              · rfl
              · rename_i vp vt
                dsimp only; congr 1
                exact Summary.combine_assoc (hps.lookup_wf lp) hvwf (ht_wf.lookup_wf lt)
            · rw [PropList.lookup_insertOrMerge_ne hxk, PropList.insertOrMerge_nil]
              simp only [PropList.lookup, beq_false_of_ne hxk, Bool.false_eq_true, ↓reduceIte]

theorem PropList.ofFieldList_eq_merge (fs : JFieldList) {ps : PropList} (hps : ps.WF) :
    Summary.ofFieldList fs ps = PropList.merge ps (Summary.ofFieldList fs .nil) :=
  ofFieldList_eq_merge_aux fs.toList.length fs ps (Nat.le_refl _) hps

/-! ### `LawfulBEq` & nodup/list helpers for `Ref.shippedAddObjectAux` -/

private theorem stratKind_beq_iff (a b : Ref.ShippedStratKind) : (a == b) = true ↔ a = b := by
  cases a <;> cases b <;> decide

private theorem stratKind_beq_false_of_ne {a b : Ref.ShippedStratKind} (h : a ≠ b) :
    (a == b) = false := by
  cases hab : (a == b)
  · rfl
  · exact absurd ((stratKind_beq_iff a b).mp hab) h

private theorem typeAtom_beq_iff (a b : TypeAtom) : (a == b) = true ↔ a = b := by
  cases a <;> cases b <;> decide

private theorem ofList_toList_shipped (ss : List Ref.ShippedStrat) :
    (Ref.ShippedStratList.ofList ss).toList = ss := by
  induction ss with
  | nil => rfl
  | cons h t ih => simp [Ref.ShippedStratList.ofList, Ref.ShippedStratList.toList, ih]

private theorem toList_ofList_shipped (sl : Ref.ShippedStratList) :
    Ref.ShippedStratList.ofList sl.toList = sl := by
  have h : ∀ (m : Nat) (l : Ref.ShippedStratList), l.toList.length ≤ m →
      Ref.ShippedStratList.ofList l.toList = l := by
    intro m; induction m with
    | zero =>
        intro l hlen; cases l with
        | nil => rfl
        | cons _ _ => simp [Ref.ShippedStratList.toList] at hlen
    | succ m ih =>
        intro l hlen; cases l with
        | nil => rfl
        | cons hd tl =>
            simp only [Ref.ShippedStratList.toList, List.length_cons] at hlen
            simp [Ref.ShippedStratList.toList, Ref.ShippedStratList.ofList, ih tl (by omega)]
  exact h sl.toList.length sl (Nat.le_refl _)

private theorem index_eq_of_nodup_getElem {α : Type} (xs : List α) (hnd : xs.Nodup)
    (i j : Nat) (hi : i < xs.length) (hj : j < xs.length) (heq : xs[i] = xs[j]) : i = j := by
  induction xs generalizing i j with
  | nil => simp at hi
  | cons x xs ih =>
      simp only [List.nodup_cons] at hnd
      cases i with
      | zero =>
          cases j with
          | zero => rfl
          | succ j =>
              simp only [List.getElem_cons_zero, List.getElem_cons_succ] at heq
              exact absurd (heq ▸ List.getElem_mem (by simpa using hj)) hnd.1
      | succ i =>
          cases j with
          | zero =>
              simp only [List.getElem_cons_zero, List.getElem_cons_succ] at heq
              exact absurd (heq.symm ▸ List.getElem_mem (by simpa using hi)) hnd.1
          | succ j =>
              simp only [List.getElem_cons_succ] at heq
              exact congrArg Nat.succ (ih hnd.2 i j (by simpa using hi) (by simpa using hj) heq)

private theorem mem_eq_of_nodup_kind {ss : List Ref.ShippedStrat}
    (hnd : (ss.map Ref.ShippedStrat.kind).Nodup)
    {s1 s2 : Ref.ShippedStrat} (h1 : s1 ∈ ss) (h2 : s2 ∈ ss) (hk : s1.kind = s2.kind) :
    s1 = s2 := by
  obtain ⟨i, hi, rfl⟩ := List.mem_iff_getElem.mp h1
  obtain ⟨j, hj, rfl⟩ := List.mem_iff_getElem.mp h2
  have hij := index_eq_of_nodup_getElem (ss.map Ref.ShippedStrat.kind) hnd i j
    (by simpa using hi) (by simpa using hj) (by simpa using hk)
  subst hij; rfl

private theorem findIdx_eq_some_of_first {α : Type} (p : α → Bool) (xs : List α)
    (i : Nat) (hi : i < xs.length) (hp : p xs[i] = true)
    (hfirst : ∀ j, (hj : j < i) → p (xs[j]'(Nat.lt_trans hj hi)) = false) :
    xs.findIdx? p = some i := by
  induction xs generalizing i with
  | nil => simp at hi
  | cons x xs ih =>
      simp only [List.findIdx?_cons]
      cases i with
      | zero => simp at hp; simp [hp]
      | succ i =>
          have h0 : p x = false := by
            have := hfirst 0 (Nat.zero_lt_succ i); simpa using this
          simp only [h0, Bool.false_eq_true, ↓reduceIte]
          have hrec := ih i (by simpa using hi) (by simpa using hp)
            (fun j hj => by
              have := hfirst (j + 1) (Nat.succ_lt_succ hj)
              simpa using this)
          simp [hrec]

private theorem exists_unique_idx_of_nodup_kind (ss : List Ref.ShippedStrat)
    (hnd : (ss.map Ref.ShippedStrat.kind).Nodup) (s0 : Ref.ShippedStrat) (hm : s0 ∈ ss) :
    ∃ (idx : Nat) (h : idx < ss.length),
      ss[idx] = s0 ∧
      ss.findIdx? (fun s => s.kind == s0.kind) = some idx ∧
      ∀ (f : Ref.ShippedStrat → Ref.ShippedStrat),
        ss.mapIdx (fun i s => if i == idx then f s else s) = ss.set idx (f s0) := by
  obtain ⟨idx, hidx, heq⟩ := List.mem_iff_getElem.mp hm
  have hfirst : ∀ j, (hj : j < idx) → ((ss[j]'(Nat.lt_trans hj hidx)).kind == s0.kind) = false := by
    intro j hj
    cases h : ((ss[j]'(Nat.lt_trans hj hidx)).kind == s0.kind)
    · rfl
    · have hkeq : (ss[j]'(Nat.lt_trans hj hidx)).kind = (ss[idx]'hidx).kind := by
        rw [heq]; exact (stratKind_beq_iff _ _).mp h
      have hij := index_eq_of_nodup_getElem (ss.map Ref.ShippedStrat.kind) hnd j idx
        (by simp; omega) (by simpa using hidx) (by simpa using hkeq)
      omega
  refine ⟨idx, hidx, heq,
    findIdx_eq_some_of_first _ ss idx hidx
      (by simp [heq, (stratKind_beq_iff _ _).mpr rfl]) hfirst, ?_⟩
  intro f
  apply List.ext_getElem
  · simp
  · intro i hi1 hi2
    simp only [List.getElem_mapIdx]
    by_cases hieq : i = idx
    · subst hieq; simp [heq]
    · simp [beq_false_of_ne hieq, List.getElem_set_ne (Ne.symm hieq)]

private theorem mem_set_iff {α : Type} (xs : List α) (idx : Nat) (hidx : idx < xs.length)
    (y z : α) :
    z ∈ xs.set idx y ↔ z = y ∨ ∃ (i : Nat) (hi : i < xs.length), i ≠ idx ∧ xs[i] = z := by
  rw [List.mem_iff_getElem]
  constructor
  · rintro ⟨i, hi, rfl⟩
    simp only [List.length_set] at hi
    by_cases hieq : i = idx
    · subst hieq; left; simp
    · right; exact ⟨i, hi, hieq, by rw [List.getElem_set_ne (Ne.symm hieq)]⟩
  · rintro (rfl | ⟨i, hi, hne, rfl⟩)
    · exact ⟨idx, by simpa using hidx, by simp⟩
    · exact ⟨i, by simpa using hi, by rw [List.getElem_set_ne (Ne.symm hne)]⟩

private theorem mem_set_of_ne_kind {ss : List Ref.ShippedStrat} {idx : Nat} (hidx : idx < ss.length)
    {y : Ref.ShippedStrat} (hkind : y.kind = ss[idx].kind)
    {s : Ref.ShippedStrat} (hs : s.kind ≠ ss[idx].kind) :
    s ∈ ss.set idx y ↔ s ∈ ss := by
  rw [mem_set_iff ss idx hidx]
  constructor
  · rintro (rfl | ⟨i, hi, _, rfl⟩)
    · exact absurd hkind hs
    · exact List.getElem_mem hi
  · intro hm
    obtain ⟨i, hi, rfl⟩ := List.mem_iff_getElem.mp hm
    right; refine ⟨i, hi, ?_, rfl⟩
    intro heq; subst heq; exact hs rfl

private theorem map_kind_set {ss : List Ref.ShippedStrat} {idx : Nat} (hidx : idx < ss.length)
    (y : Ref.ShippedStrat) (hkind : y.kind = ss[idx].kind) :
    (ss.set idx y).map Ref.ShippedStrat.kind = ss.map Ref.ShippedStrat.kind := by
  apply List.ext_getElem
  · simp
  · intro i hi1 hi2
    simp only [List.getElem_map]
    by_cases hieq : i = idx
    · subst hieq; simp [hkind]
    · simp [List.getElem_set_ne (Ne.symm hieq)]

private theorem findIdx_none_of_not_mem_kind (ss : List Ref.ShippedStrat) (vk : Ref.ShippedStratKind)
    (h : ∀ s ∈ ss, s.kind ≠ vk) :
    ss.findIdx? (fun s => s.kind == vk) = none := by
  induction ss with
  | nil => rfl
  | cons x xs ih =>
      have hx : (x.kind == vk) = false := stratKind_beq_false_of_ne (h x (by simp))
      simp only [List.findIdx?_cons, hx, Bool.false_eq_true, ↓reduceIte,
        ih (fun s hs => h s (by simp [hs])), Option.map_none]

private theorem drop_typeless_eq_self (ss : List Ref.ShippedStrat)
    (h : ∀ s ∈ ss, s.kind ≠ .typeless) :
    (match ss.reverse with
     | .typeless _ :: revRest => revRest.reverse
     | _ => ss) = ss := by
  cases hr : ss.reverse with
  | nil => rfl
  | cons hd tl =>
      cases hd with
      | typeless kw =>
          have hmem : Ref.ShippedStrat.typeless kw ∈ ss := by
            rw [← List.mem_reverse, hr]; simp
          exact absurd rfl (h _ hmem)
      | obj _ _ _ | arr _ _ | null _ | bool _ | num _ _ | str _ => rfl

private theorem shippedAddObjectAux_succ_none (f : Nat) (node : Ref.ShippedNode) (v : JVal)
    (hfind : node.strats.toList.findIdx? (fun s => s.kind == Ref.valStratKind v) = none)
    (hnt : ∀ s ∈ node.strats.toList, s.kind ≠ .typeless) :
    Ref.shippedAddObjectAux (f + 1) node v =
      ⟨Ref.ShippedStratList.ofList
        (node.strats.toList ++
          [Ref.shippedAddObjectAux.addValToStrat f (Ref.newStratForVal v) v])⟩ := by
  rw [Ref.shippedAddObjectAux]
  dsimp only
  rw [hfind]
  dsimp only
  have hbase :
      (match node.strats.toList.reverse with
       | .typeless _ :: revRest => revRest.reverse
       | _ => node.strats.toList) = node.strats.toList := by
    split
    · rename_i kw revRest hrev
      have hmem : Ref.ShippedStrat.typeless kw ∈ node.strats.toList := by
        rw [← List.mem_reverse, hrev]; simp
      exact absurd rfl (hnt _ hmem)
    · rfl
  congr 2
  exact congrArg (· ++ _) hbase

private theorem shippedAddObjectAux_succ_some (f : Nat) (node : Ref.ShippedNode) (v : JVal)
    (idx : Nat) (s0 : Ref.ShippedStrat)
    (hfind : node.strats.toList.findIdx? (fun s => s.kind == Ref.valStratKind v) = some idx)
    (hmap : ∀ (g : Ref.ShippedStrat → Ref.ShippedStrat),
      node.strats.toList.mapIdx (fun i s => if i == idx then g s else s) =
        node.strats.toList.set idx (g s0)) :
    Ref.shippedAddObjectAux (f + 1) node v =
      ⟨Ref.ShippedStratList.ofList
        (node.strats.toList.set idx (Ref.shippedAddObjectAux.addValToStrat f s0 v))⟩ := by
  rw [Ref.shippedAddObjectAux]
  dsimp only
  rw [hfind]
  dsimp only
  rw [hmap]

private theorem addValToStrat_null (f : Nat) (kw : List String) :
    Ref.shippedAddObjectAux.addValToStrat f (.null kw) .null = .null kw := by
  unfold Ref.shippedAddObjectAux.addValToStrat; rfl

private theorem addValToStrat_bool (f : Nat) (kw : List String) (bv : Bool) :
    Ref.shippedAddObjectAux.addValToStrat f (.bool kw) (.bool bv) = .bool kw := by
  unfold Ref.shippedAddObjectAux.addValToStrat; rfl

private theorem addValToStrat_str (f : Nat) (kw : List String) (sv : String) :
    Ref.shippedAddObjectAux.addValToStrat f (.str kw) (.str sv) = .str kw := by
  unfold Ref.shippedAddObjectAux.addValToStrat; rfl

private theorem addValToStrat_num_int (f : Nat) (k : NumKind) (kw : List String) (nv : Int) :
    Ref.shippedAddObjectAux.addValToStrat f (.num k kw) (.int nv) = .num k kw := by
  unfold Ref.shippedAddObjectAux.addValToStrat; rfl

private theorem addValToStrat_num_float (f : Nat) (k : NumKind) (kw : List String) (rv : String) :
    Ref.shippedAddObjectAux.addValToStrat f (.num k kw) (.float rv) = .num .float kw := by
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

private theorem filterMap_compound_map_kind (l : List Ref.ShippedStrat) :
    l.filterMap (fun s => match s.kind with
      | .arr => some CompoundTag.arr | .obj => some CompoundTag.obj | _ => none) =
    (l.map Ref.ShippedStrat.kind).filterMap (fun k => match k with
      | .arr => some CompoundTag.arr | .obj => some CompoundTag.obj | _ => none) := by
  induction l with
  | nil => rfl
  | cons x xs ih =>
      simp only [List.map_cons, List.filterMap_cons, ih]

private theorem filterMap_compound_set {ss : List Ref.ShippedStrat} {idx : Nat}
    (hidx : idx < ss.length) (y : Ref.ShippedStrat) (hkind : y.kind = ss[idx].kind) :
    (ss.set idx y).filterMap (fun s => match s.kind with
      | .arr => some CompoundTag.arr | .obj => some CompoundTag.obj | _ => none) =
    ss.filterMap (fun s => match s.kind with
      | .arr => some CompoundTag.arr | .obj => some CompoundTag.obj | _ => none) := by
  rw [filterMap_compound_map_kind, filterMap_compound_map_kind, map_kind_set hidx y hkind]

private theorem propsSim_mono {rel1 rel2 : Summary → Ref.ShippedNode → Prop}
    (hm : ∀ s n, rel1 s n → rel2 s n) {ps : PropList} {sp : Ref.ShippedProps}
    (h : PropsSim rel1 ps sp) : PropsSim rel2 ps sp := by
  have hP : ∀ (q : PropList) (sq : Ref.ShippedProps), PropsSim rel1 q sq → PropsSim rel2 q sq := by
    apply PropList.ind_len
    · intro sq hsq; cases sq with | nil => trivial | cons _ _ _ => cases hsq
    · intro k1 v1 t1 ih sq hsq
      cases sq with
      | nil => cases hsq
      | cons k2 v2 t2 =>
          rcases hsq with ⟨hk, hr, hrest⟩
          exact ⟨hk, hm v1 v2 hr, ih t2 hrest⟩
  exact hP ps sp h

private theorem simulates_depth_mono (d1 d2 : Nat) (hle : d2 ≤ d1) :
    ∀ (s : Summary) (n : Ref.ShippedNode), Simulates d1 s n → Simulates d2 s n := by
  induction d1 generalizing d2 with
  | zero => intro _ _ _; cases Nat.eq_zero_of_le_zero hle; trivial
  | succ d1 ih =>
      intro s n hs
      cases d2 with
      | zero => trivial
      | succ d2 =>
          cases s with | mk nb bb numb stb ab ob cb =>
          rcases hs with ⟨hclean, hnd, hnull, hbool, hnum, hstr, harr, hobj, hcomp⟩
          refine ⟨hclean, hnd, hnull, hbool, hnum, hstr, ?_, ?_, hcomp⟩
          · cases ab with
            | none => exact harr
            | some it =>
                obtain ⟨sn, hmem, hsim⟩ := harr
                exact ⟨sn, hmem, ih d2 (Nat.le_of_succ_le_succ hle) it sn hsim⟩
          · cases ob with
            | none => exact hobj
            | some ps req =>
                obtain ⟨sp, hmem, hps⟩ := hobj
                exact ⟨sp, hmem, propsSim_mono (ih d2 (Nat.le_of_succ_le_succ hle)) hps⟩

private theorem simulates_empty : SimulatesAll .empty .empty := by
  intro d; cases d with
  | zero => trivial
  | succ d =>
      simp [Simulates, Summary.empty, Ref.ShippedNode.empty, Ref.ShippedStratList.toList]

private theorem addObjToProps_sim (f : Nat)
    (hstep : ∀ (s : Summary) (node : Ref.ShippedNode) (v : JVal),
      s.WF → SimulatesAll s node → v.maxDepth ≤ f →
      SimulatesAll (Summary.combine s (Summary.ofVal v)) (Ref.shippedAddObjectAux f node v))
    (k : String) (v : JVal) (hv : v.maxDepth ≤ f)
    (ps : PropList) (sp : Ref.ShippedProps)
    (hps : ps.WF) (hsim : PropsSim SimulatesAll ps sp) :
    PropsSim SimulatesAll (PropList.insertOrMerge k (Summary.ofVal v) ps)
      (Ref.addObjToProps k v (Ref.shippedAddObjectAux f) sp) := by
  have hnil_case : PropsSim SimulatesAll (PropList.insertOrMerge k (Summary.ofVal v) .nil)
      (Ref.addObjToProps k v (Ref.shippedAddObjectAux f) .nil) := by
    simp only [PropList.insertOrMerge_nil, Ref.addObjToProps, PropsSim]
    have h0 := hstep .empty .empty v Summary.wf_empty simulates_empty hv
    rw [Summary.combine_empty_left] at h0
    exact ⟨trivial, h0, trivial⟩
  have h : ∀ (m : Nat) (q : PropList) (sq : Ref.ShippedProps),
      q.len ≤ m → q.WF → PropsSim SimulatesAll q sq →
      PropsSim SimulatesAll (PropList.insertOrMerge k (Summary.ofVal v) q)
        (Ref.addObjToProps k v (Ref.shippedAddObjectAux f) sq) := by
    intro m; induction m with
    | zero =>
        intro q sq hlen _ hsim'
        cases q with
        | nil => cases sq with | nil => exact hnil_case | cons _ _ _ => cases hsim'
        | cons _ _ _ => simp [PropList.len] at hlen
    | succ m ihm =>
        intro q sq hlen hq' hsim'
        cases q with
        | nil => cases sq with | nil => exact hnil_case | cons _ _ _ => cases hsim'
        | cons k' v' t' =>
            cases sq with
            | nil => cases hsim'
            | cons k2 n2 t2 =>
                simp only [PropList.len] at hlen
                rcases hsim' with ⟨hk, hsn, hrest⟩
                subst hk
                simp only [PropList.insertOrMerge_cons, Ref.addObjToProps]
                by_cases hkk' : k == k'
                · simp only [hkk', ↓reduceIte, PropsSim]
                  exact ⟨trivial, hstep v' n2 v hq'.2.1 hsn hv, hrest⟩
                · simp only [hkk', Bool.false_eq_true, ↓reduceIte, PropsSim]
                  exact ⟨trivial, hsn, ihm t' t2 (by omega) hq'.2.2 hrest⟩
  exact h ps.len ps sp (Nat.le_refl _) hps hsim

private theorem addFieldsToProps_sim (f : Nat)
    (hstep : ∀ (s : Summary) (node : Ref.ShippedNode) (v : JVal),
      s.WF → SimulatesAll s node → v.maxDepth ≤ f →
      SimulatesAll (Summary.combine s (Summary.ofVal v)) (Ref.shippedAddObjectAux f node v))
    (fs : JFieldList) (hfs : fs.maxDepth ≤ f) (ps : PropList) (sp : Ref.ShippedProps)
    (hps : ps.WF) (hsim : PropsSim SimulatesAll ps sp) :
    PropsSim SimulatesAll (Summary.ofFieldList fs ps)
      (Ref.addFieldsToProps fs (Ref.shippedAddObjectAux f) sp) := by
  have h : ∀ (m : Nat) (gs : JFieldList) (q : PropList) (sq : Ref.ShippedProps),
      gs.toList.length ≤ m → gs.maxDepth ≤ f → q.WF → PropsSim SimulatesAll q sq →
      PropsSim SimulatesAll (Summary.ofFieldList gs q)
        (Ref.addFieldsToProps gs (Ref.shippedAddObjectAux f) sq) := by
    intro m; induction m with
    | zero =>
        intro gs q sq hlen _ _ hsim'
        cases gs with
        | nil => simpa [Ref.addFieldsToProps] using hsim'
        | cons _ _ _ => simp [JFieldList.toList] at hlen
    | succ m ih =>
        intro gs q sq hlen hd hq hsim'
        cases gs with
        | nil => simpa [Ref.addFieldsToProps] using hsim'
        | cons k v t =>
            simp only [JFieldList.toList, List.length_cons] at hlen
            simp only [JFieldList.maxDepth_cons] at hd
            have hvwf := Summary.wf_ofVal_all v
            have hq' := PropList.insertOrMerge_wf_gen (k := k) hvwf hq
              (fun x hx => Summary.wf_combine hx hvwf)
            rw [Summary.ofFieldList_cons, Ref.addFieldsToProps]
            exact ih t _ _ (by omega) (by omega) hq'
              (addObjToProps_sim f hstep k v (by omega) q sq hq hsim')
  exact h fs.toList.length fs ps sp (Nat.le_refl _) hfs hps hsim

private theorem addItemsToNode_sim (f : Nat)
    (hstep : ∀ (s : Summary) (node : Ref.ShippedNode) (v : JVal),
      s.WF → SimulatesAll s node → v.maxDepth ≤ f →
      SimulatesAll (Summary.combine s (Summary.ofVal v)) (Ref.shippedAddObjectAux f node v))
    (vs : JValList) (hvs : vs.maxDepth ≤ f) (s : Summary) (node : Ref.ShippedNode)
    (hs : s.WF) (hsim : SimulatesAll s node) :
    SimulatesAll (Summary.combine s (Summary.ofValList vs))
      (Ref.addItemsToNode vs (Ref.shippedAddObjectAux f) node) := by
  have h : ∀ (m : Nat) (xs : JValList) (acc : Summary) (n : Ref.ShippedNode),
      xs.toList.length ≤ m → xs.maxDepth ≤ f → acc.WF → SimulatesAll acc n →
      SimulatesAll (Summary.combine acc (Summary.ofValList xs))
        (Ref.addItemsToNode xs (Ref.shippedAddObjectAux f) n) := by
    intro m; induction m with
    | zero =>
        intro xs acc n hlen _ _ hsim'
        cases xs with
        | nil => simpa [Summary.combine_empty_right, Ref.addItemsToNode] using hsim'
        | cons _ _ => simp [JValList.toList] at hlen
    | succ m ih =>
        intro xs acc n hlen hd hacc hsim'
        cases xs with
        | nil => simpa [Summary.combine_empty_right, Ref.addItemsToNode] using hsim'
        | cons x t =>
            simp only [JValList.toList, List.length_cons] at hlen
            simp only [JValList.maxDepth_cons] at hd
            have hxwf := Summary.wf_ofVal_all x
            rw [Summary.ofValList_cons, Ref.addItemsToNode,
                ← Summary.combine_assoc hacc hxwf (wf_ofValList t)]
            exact ih t _ _ (by omega) (by omega) (Summary.wf_combine hacc hxwf)
              (hstep acc n x hacc hsim' (by omega))
  exact h vs.toList.length vs s node (Nat.le_refl _) hvs hs hsim

private theorem simulatesAll_of_arr_exists {n b : Bool} {num : Option NumKind} {st : Bool}
    {it : Summary} {o : ObjOpt} {c : List CompoundTag} {node : Ref.ShippedNode}
    (hsim : SimulatesAll (.mk n b num st (.some it) o c) node) :
    ∃ sn, Ref.ShippedStrat.arr sn [] ∈ node.strats.toList ∧ SimulatesAll it sn := by
  obtain ⟨sn, hmem, _⟩ := (hsim 1).2.2.2.2.2.2.1
  refine ⟨sn, hmem, fun d => ?_⟩
  have hd := hsim (d + 2)
  obtain ⟨sn', hmem', hsim'⟩ := hd.2.2.2.2.2.2.1
  have heq := mem_eq_of_nodup_kind hd.2.1 hmem' hmem rfl
  injection heq with hsn
  rw [← hsn]
  exact simulates_depth_mono (d + 1) d (Nat.le_succ _) it sn' hsim'

private theorem simulatesAll_of_obj_exists {n b : Bool} {num : Option NumKind} {st : Bool}
    {a : ArrOpt} {ps : PropList} {req : List String} {c : List CompoundTag} {node : Ref.ShippedNode}
    (hsim : SimulatesAll (.mk n b num st a (.some ps req) c) node) :
    ∃ sp, Ref.ShippedStrat.obj sp (some req) [] ∈ node.strats.toList ∧
      PropsSim SimulatesAll ps sp := by
  obtain ⟨sp, hmem, _⟩ := (hsim 1).2.2.2.2.2.2.2.1
  have hall : ∀ d, PropsSim (Simulates d) ps sp := by
    intro d
    have hd := hsim (d + 1)
    obtain ⟨sp', hmem', hps'⟩ := hd.2.2.2.2.2.2.2.1
    have heq := mem_eq_of_nodup_kind hd.2.1 hmem' hmem rfl
    injection heq with hsp _; subst hsp
    exact hps'
  have hpush : ∀ (q : PropList) (sq : Ref.ShippedProps),
      (∀ d, PropsSim (Simulates d) q sq) → PropsSim SimulatesAll q sq := by
    apply PropList.ind_len
    · intro sq hsq; cases sq with | nil => trivial | cons _ _ _ => exact absurd (hsq 0) (by simp [PropsSim])
    · intro k1 v1 t1 ih sq hsq
      cases sq with
      | nil => exact absurd (hsq 0) (by simp [PropsSim])
      | cons k2 n2 t2 =>
          exact ⟨(hsq 0).1, fun d => (hsq d).2.1, ih t2 (fun d => (hsq d).2.2)⟩
  exact ⟨sp, hmem, hpush ps sp hall⟩

/-- Shared helper for appending a fresh clean strategy `created` to `ss`. -/
private theorem sim_append_clean {ss : List Ref.ShippedStrat} {created : Ref.ShippedStrat}
    (hclean : ∀ s' ∈ ss, s'.extraKw = [] ∧ s'.kind ≠ .typeless)
    (hnd : (ss.map Ref.ShippedStrat.kind).Nodup)
    (hcr_clean : created.extraKw = [] ∧ created.kind ≠ .typeless)
    (hfresh : ∀ s' ∈ ss, s'.kind ≠ created.kind) :
    (∀ s' ∈ ss ++ [created], s'.extraKw = [] ∧ s'.kind ≠ .typeless) ∧
    ((ss ++ [created]).map Ref.ShippedStrat.kind).Nodup := by
  refine ⟨?_, ?_⟩
  · intro s' hs'
    rcases List.mem_append.mp hs' with h | h
    · exact hclean s' h
    · simp at h; subst h; exact hcr_clean
  · rw [List.map_append, List.nodup_append]
    refine ⟨hnd, by simp, ?_⟩
    intro x hx y hy; simp at hy; subst hy
    intro hxy; subst hxy
    obtain ⟨s', hs', hk'⟩ := List.mem_map.mp hx
    exact hfresh s' hs' hk'

/-- Shared helper for replacing `ss[idx]` with a clean strategy of the same kind. -/
private theorem sim_set_clean {ss : List Ref.ShippedStrat} {idx : Nat} (hidx : idx < ss.length)
    {y : Ref.ShippedStrat}
    (hclean : ∀ s' ∈ ss, s'.extraKw = [] ∧ s'.kind ≠ .typeless)
    (hnd : (ss.map Ref.ShippedStrat.kind).Nodup)
    (hy_clean : y.extraKw = [] ∧ y.kind ≠ .typeless)
    (hkind : y.kind = ss[idx].kind) :
    (∀ s' ∈ ss.set idx y, s'.extraKw = [] ∧ s'.kind ≠ .typeless) ∧
    ((ss.set idx y).map Ref.ShippedStrat.kind).Nodup := by
  refine ⟨?_, by rw [map_kind_set hidx y hkind]; exact hnd⟩
  intro s' hs'
  rw [mem_set_iff ss idx hidx] at hs'
  rcases hs' with rfl | ⟨i, hi, _, rfl⟩
  · exact hy_clean
  · exact hclean _ (List.getElem_mem hi)

/-- **Exact step simulation:** `Summary.combine s (ofVal v)` simulates
    `Ref.shippedAddObjectAux fuel node v` whenever `v.maxDepth ≤ fuel` and `s.WF`. -/
theorem simulates_step (fuel : Nat) :
    ∀ (s : Summary) (node : Ref.ShippedNode) (v : JVal),
      s.WF → SimulatesAll s node → v.maxDepth ≤ fuel →
      SimulatesAll (Summary.combine s (Summary.ofVal v)) (Ref.shippedAddObjectAux fuel node v) := by
  induction fuel with
  | zero =>
      intro _ _ v _ _ hv; cases v <;> simp at hv
  | succ f ih =>
      intro s node v hs hsim hv d
      cases d with
      | zero => trivial
      | succ d =>
          have h1 := hsim (d + 1)
          cases s with | mk n b num st a o c =>
          rcases h1 with ⟨hclean, hnd, hnull, hbool, hnum, hstr, harr, hobj, hcomp⟩
          have hnt : ∀ s' ∈ node.strats.toList, s'.kind ≠ .typeless := fun s' hs' => (hclean s' hs').2
          have hset_self_node : ∀ (idx : Nat) (hidx : idx < node.strats.toList.length)
              (s0 : Ref.ShippedStrat), node.strats.toList[idx] = s0 →
              Ref.ShippedNode.mk (Ref.ShippedStratList.ofList (node.strats.toList.set idx s0)) = node := by
            intro idx hidx s0 heq
            rw [← heq, List.set_getElem_self hidx]
            cases node with | mk sl => congr 1; exact toList_ofList_shipped sl
          cases v with
          | null =>
              simp only [Summary.ofVal_null, Summary.singletonNull, Summary.combine_mk,
                Bool.or_true, Bool.or_false, optNumJoin_none_right, ArrOpt.combine_none_right,
                ObjOpt.combine_none_right, mergeKeys_nil_right]
              by_cases hn : n = true
              · have hm : Ref.ShippedStrat.null [] ∈ node.strats.toList := hnull.mp hn
                obtain ⟨idx, hidx, heq, hfind, hmap⟩ := exists_unique_idx_of_nodup_kind node.strats.toList hnd _ hm
                rw [shippedAddObjectAux_succ_some f node .null idx (.null []) hfind hmap,
                    addValToStrat_null, hset_self_node idx hidx (.null []) heq]
                exact ⟨hclean, hnd, by simp [hm], hbool, hnum, hstr, harr, hobj, hcomp⟩
              · have hnk : ∀ s' ∈ node.strats.toList, s'.kind ≠ .null := fun s' hs' hk => by
                  have := (hclean s' hs').1
                  cases s' with | null kw => simp [Ref.ShippedStrat.extraKw] at this; subst this; exact hn (hnull.mpr hs') | _ => cases hk
                rw [shippedAddObjectAux_succ_none f node .null (findIdx_none_of_not_mem_kind _ .null hnk) hnt]
                simp only [Ref.newStratForVal, addValToStrat_null]
                have ⟨hcl', hnd'⟩ := sim_append_clean (created := .null []) hclean hnd ⟨rfl, by simp [Ref.ShippedStrat.kind]⟩ hnk
                simp only [Simulates, ofList_toList_shipped]
                refine ⟨hcl', hnd', by simp, by simp [hbool], ?_,
                  by simp [hstr], ?_, ?_,
                  by rw [List.filterMap_append, hcomp]; simp [Ref.ShippedStrat.kind]⟩
                · cases num with
                  | none => intro k hk; rcases List.mem_append.mp hk with h | h; exact hnum k h; simp at h
                  | some k => exact List.mem_append_left _ hnum
                · cases a with
                  | none => intro it hi; rcases List.mem_append.mp hi with h | h; exact harr it h; simp at h
                  | some it => obtain ⟨sn, hm, hs'⟩ := harr; exact ⟨sn, List.mem_append_left _ hm, hs'⟩
                · cases o with
                  | none => intro ps req hp; rcases List.mem_append.mp hp with h | h; exact hobj ps req h; simp at h
                  | some ps req => obtain ⟨sp, hm, hs'⟩ := hobj; exact ⟨sp, List.mem_append_left _ hm, hs'⟩
          | bool bv =>
              simp only [Summary.ofVal_bool, Summary.singletonBool, Summary.combine_mk,
                Bool.or_true, Bool.or_false, optNumJoin_none_right, ArrOpt.combine_none_right,
                ObjOpt.combine_none_right, mergeKeys_nil_right]
              by_cases hb : b = true
              · have hm : Ref.ShippedStrat.bool [] ∈ node.strats.toList := hbool.mp hb
                obtain ⟨idx, hidx, heq, hfind, hmap⟩ := exists_unique_idx_of_nodup_kind node.strats.toList hnd _ hm
                rw [shippedAddObjectAux_succ_some f node (.bool bv) idx (.bool []) hfind hmap,
                    addValToStrat_bool, hset_self_node idx hidx (.bool []) heq]
                exact ⟨hclean, hnd, hnull, by simp [hm], hnum, hstr, harr, hobj, hcomp⟩
              · have hnk : ∀ s' ∈ node.strats.toList, s'.kind ≠ .bool := fun s' hs' hk => by
                  have := (hclean s' hs').1
                  cases s' with | bool kw => simp [Ref.ShippedStrat.extraKw] at this; subst this; exact hb (hbool.mpr hs') | _ => cases hk
                rw [shippedAddObjectAux_succ_none f node (.bool bv) (findIdx_none_of_not_mem_kind _ .bool hnk) hnt]
                simp only [Ref.newStratForVal, addValToStrat_bool]
                have ⟨hcl', hnd'⟩ := sim_append_clean (created := .bool []) hclean hnd ⟨rfl, by simp [Ref.ShippedStrat.kind]⟩ hnk
                simp only [Simulates, ofList_toList_shipped]
                refine ⟨hcl', hnd', by simp [hnull], by simp, ?_,
                  by simp [hstr], ?_, ?_,
                  by rw [List.filterMap_append, hcomp]; simp [Ref.ShippedStrat.kind]⟩
                · cases num with
                  | none => intro k hk; rcases List.mem_append.mp hk with h | h; exact hnum k h; simp at h
                  | some k => exact List.mem_append_left _ hnum
                · cases a with
                  | none => intro it hi; rcases List.mem_append.mp hi with h | h; exact harr it h; simp at h
                  | some it => obtain ⟨sn, hm, hs'⟩ := harr; exact ⟨sn, List.mem_append_left _ hm, hs'⟩
                · cases o with
                  | none => intro ps req hp; rcases List.mem_append.mp hp with h | h; exact hobj ps req h; simp at h
                  | some ps req => obtain ⟨sp, hm, hs'⟩ := hobj; exact ⟨sp, List.mem_append_left _ hm, hs'⟩
          | str sv =>
              simp only [Summary.ofVal_str, Summary.singletonStr, Summary.combine_mk,
                Bool.or_true, Bool.or_false, optNumJoin_none_right, ArrOpt.combine_none_right,
                ObjOpt.combine_none_right, mergeKeys_nil_right]
              by_cases hst : st = true
              · have hm : Ref.ShippedStrat.str [] ∈ node.strats.toList := hstr.mp hst
                obtain ⟨idx, hidx, heq, hfind, hmap⟩ := exists_unique_idx_of_nodup_kind node.strats.toList hnd _ hm
                rw [shippedAddObjectAux_succ_some f node (.str sv) idx (.str []) hfind hmap,
                    addValToStrat_str, hset_self_node idx hidx (.str []) heq]
                exact ⟨hclean, hnd, hnull, hbool, hnum, by simp [hm], harr, hobj, hcomp⟩
              · have hnk : ∀ s' ∈ node.strats.toList, s'.kind ≠ .str := fun s' hs' hk => by
                  have := (hclean s' hs').1
                  cases s' with | str kw => simp [Ref.ShippedStrat.extraKw] at this; subst this; exact hst (hstr.mpr hs') | _ => cases hk
                rw [shippedAddObjectAux_succ_none f node (.str sv) (findIdx_none_of_not_mem_kind _ .str hnk) hnt]
                simp only [Ref.newStratForVal, addValToStrat_str]
                have ⟨hcl', hnd'⟩ := sim_append_clean (created := .str []) hclean hnd ⟨rfl, by simp [Ref.ShippedStrat.kind]⟩ hnk
                simp only [Simulates, ofList_toList_shipped]
                refine ⟨hcl', hnd', by simp [hnull],
                  by simp [hbool], ?_, by simp, ?_, ?_,
                  by rw [List.filterMap_append, hcomp]; simp [Ref.ShippedStrat.kind]⟩
                · cases num with
                  | none => intro k hk; rcases List.mem_append.mp hk with h | h; exact hnum k h; simp at h
                  | some k => exact List.mem_append_left _ hnum
                · cases a with
                  | none => intro it hi; rcases List.mem_append.mp hi with h | h; exact harr it h; simp at h
                  | some it => obtain ⟨sn, hm, hs'⟩ := harr; exact ⟨sn, List.mem_append_left _ hm, hs'⟩
                · cases o with
                  | none => intro ps req hp; rcases List.mem_append.mp hp with h | h; exact hobj ps req h; simp at h
                  | some ps req => obtain ⟨sp, hm, hs'⟩ := hobj; exact ⟨sp, List.mem_append_left _ hm, hs'⟩
          | int nv =>
              simp only [Summary.ofVal_int, Summary.singletonNum, Summary.combine_mk,
                Bool.or_false, ArrOpt.combine_none_right, ObjOpt.combine_none_right, mergeKeys_nil_right]
              cases num with
              | none =>
                  have hnk : ∀ s' ∈ node.strats.toList, s'.kind ≠ .num := fun s' hs' hk => by
                    have := (hclean s' hs').1
                    cases s' with | num k kw => simp [Ref.ShippedStrat.extraKw] at this; subst this; exact hnum k hs' | _ => cases hk
                  rw [shippedAddObjectAux_succ_none f node (.int nv) (findIdx_none_of_not_mem_kind _ .num hnk) hnt]
                  simp only [Ref.newStratForVal, addValToStrat_num_int]
                  have ⟨hcl', hnd'⟩ := sim_append_clean (created := .num .int []) hclean hnd ⟨rfl, by simp [Ref.ShippedStrat.kind]⟩ hnk
                  simp only [optNumJoin_none_left, Simulates, ofList_toList_shipped]
                  refine ⟨hcl', hnd', by simp [hnull],
                    by simp [hbool], by simp,
                    by simp [hstr], ?_, ?_,
                    by rw [List.filterMap_append, hcomp]; simp [Ref.ShippedStrat.kind]⟩
                  · cases a with
                    | none => intro it hi; rcases List.mem_append.mp hi with h | h; exact harr it h; simp at h
                    | some it => obtain ⟨sn, hm, hs'⟩ := harr; exact ⟨sn, List.mem_append_left _ hm, hs'⟩
                  · cases o with
                    | none => intro ps req hp; rcases List.mem_append.mp hp with h | h; exact hobj ps req h; simp at h
                    | some ps req => obtain ⟨sp, hm, hs'⟩ := hobj; exact ⟨sp, List.mem_append_left _ hm, hs'⟩
              | some k =>
                  obtain ⟨idx, hidx, heq, hfind, hmap⟩ := exists_unique_idx_of_nodup_kind node.strats.toList hnd _ hnum
                  rw [shippedAddObjectAux_succ_some f node (.int nv) idx (.num k []) hfind hmap,
                      addValToStrat_num_int, hset_self_node idx hidx (.num k []) heq]
                  simp only [optNumJoin, NumKind.join_int_right, Simulates]
                  exact ⟨hclean, hnd, hnull, hbool, hnum, hstr, harr, hobj, hcomp⟩
          | float rv =>
              simp only [Summary.ofVal_float, Summary.singletonNum, Summary.combine_mk,
                Bool.or_false, ArrOpt.combine_none_right, ObjOpt.combine_none_right, mergeKeys_nil_right]
              cases num with
              | none =>
                  have hnk : ∀ s' ∈ node.strats.toList, s'.kind ≠ .num := fun s' hs' hk => by
                    have := (hclean s' hs').1
                    cases s' with | num k kw => simp [Ref.ShippedStrat.extraKw] at this; subst this; exact hnum k hs' | _ => cases hk
                  rw [shippedAddObjectAux_succ_none f node (.float rv) (findIdx_none_of_not_mem_kind _ .num hnk) hnt]
                  simp only [Ref.newStratForVal, addValToStrat_num_float]
                  have ⟨hcl', hnd'⟩ := sim_append_clean (created := .num .float []) hclean hnd ⟨rfl, by simp [Ref.ShippedStrat.kind]⟩ hnk
                  simp only [optNumJoin_none_left, Simulates, ofList_toList_shipped]
                  refine ⟨hcl', hnd', by simp [hnull],
                    by simp [hbool], by simp,
                    by simp [hstr], ?_, ?_,
                    by rw [List.filterMap_append, hcomp]; simp [Ref.ShippedStrat.kind]⟩
                  · cases a with
                    | none => intro it hi; rcases List.mem_append.mp hi with h | h; exact harr it h; simp at h
                    | some it => obtain ⟨sn, hm, hs'⟩ := harr; exact ⟨sn, List.mem_append_left _ hm, hs'⟩
                  · cases o with
                    | none => intro ps req hp; rcases List.mem_append.mp hp with h | h; exact hobj ps req h; simp at h
                    | some ps req => obtain ⟨sp, hm, hs'⟩ := hobj; exact ⟨sp, List.mem_append_left _ hm, hs'⟩
              | some k =>
                  obtain ⟨idx, hidx, heq, hfind, hmap⟩ := exists_unique_idx_of_nodup_kind node.strats.toList hnd _ hnum
                  have hkind_eq : (Ref.ShippedStrat.num .float []).kind = node.strats.toList[idx].kind := by rw [heq]; rfl
                  have hne_kind : ∀ (s' : Ref.ShippedStrat), s'.kind ≠ .num → s'.kind ≠ node.strats.toList[idx].kind := by
                    intro s' h; rw [heq]; exact h
                  rw [shippedAddObjectAux_succ_some f node (.float rv) idx (.num k []) hfind hmap]
                  simp only [addValToStrat_num_float]
                  have ⟨hcl', hnd'⟩ := sim_set_clean (y := .num .float []) hidx hclean hnd ⟨rfl, by simp [Ref.ShippedStrat.kind]⟩ hkind_eq
                  simp only [optNumJoin, NumKind.join, Simulates, ofList_toList_shipped]
                  refine ⟨hcl', hnd',
                    by rw [mem_set_of_ne_kind (s := .null []) hidx hkind_eq (hne_kind (.null []) (by simp [Ref.ShippedStrat.kind]))]; exact hnull,
                    by rw [mem_set_of_ne_kind (s := .bool []) hidx hkind_eq (hne_kind (.bool []) (by simp [Ref.ShippedStrat.kind]))]; exact hbool,
                    (mem_set_iff _ idx hidx _ _).mpr (Or.inl rfl),
                    by rw [mem_set_of_ne_kind (s := .str []) hidx hkind_eq (hne_kind (.str []) (by simp [Ref.ShippedStrat.kind]))]; exact hstr,
                    ?_, ?_,
                    by rw [filterMap_compound_set hidx _ hkind_eq]; exact hcomp⟩
                  · cases a with
                    | none => intro it; rw [mem_set_of_ne_kind (s := .arr it []) hidx hkind_eq (hne_kind (.arr it []) (by simp [Ref.ShippedStrat.kind]))]; exact harr it
                    | some it =>
                        obtain ⟨sn, hm, hsim'⟩ := harr
                        exact ⟨sn, (mem_set_of_ne_kind (s := .arr sn []) hidx hkind_eq (hne_kind (.arr sn []) (by simp [Ref.ShippedStrat.kind]))).mpr hm, hsim'⟩
                  · cases o with
                    | none => intro ps req; rw [mem_set_of_ne_kind (s := .obj ps req []) hidx hkind_eq (hne_kind (.obj ps req []) (by simp [Ref.ShippedStrat.kind]))]; exact hobj ps req
                    | some ps req =>
                        obtain ⟨sp, hm, hsim'⟩ := hobj
                        exact ⟨sp, (mem_set_of_ne_kind (s := .obj sp (some req) []) hidx hkind_eq (hne_kind (.obj sp (some req) []) (by simp [Ref.ShippedStrat.kind]))).mpr hm, hsim'⟩
          | arr vs =>
              simp only [JVal.maxDepth_arr] at hv
              have hvs : vs.maxDepth ≤ f := by omega
              simp only [Summary.ofVal_arr, Summary.singletonArr, Summary.combine_mk,
                Bool.or_false, optNumJoin_none_right, ObjOpt.combine_none_right]
              cases a with
              | none =>
                  have hnk : ∀ s' ∈ node.strats.toList, s'.kind ≠ .arr := fun s' hs' hk => by
                    have := (hclean s' hs').1
                    cases s' with | arr it kw => simp [Ref.ShippedStrat.extraKw] at this; subst this; exact harr it hs' | _ => cases hk
                  have hitems_sim := addItemsToNode_sim f ih vs hvs .empty .empty Summary.wf_empty simulates_empty
                  rw [Summary.combine_empty_left] at hitems_sim
                  have hc_not : CompoundTag.arr ∉ c := by
                    have := hs.2.1; simp [ArrOpt.isSome] at this; exact this
                  rw [shippedAddObjectAux_succ_none f node (.arr vs) (findIdx_none_of_not_mem_kind _ .arr hnk) hnt]
                  simp only [Ref.newStratForVal, addValToStrat_arr]
                  have ⟨hcl', hnd'⟩ := sim_append_clean (created := .arr (Ref.addItemsToNode vs (Ref.shippedAddObjectAux f) .empty) []) hclean hnd ⟨rfl, by simp [Ref.ShippedStrat.kind]⟩ hnk
                  simp only [ArrOpt.combine_none_left, Simulates, ofList_toList_shipped]
                  refine ⟨hcl', hnd',
                    by simp [hnull],
                    by simp [hbool],
                    ?_,
                    by simp [hstr],
                    ⟨_, by simp, hitems_sim d⟩,
                    ?_,
                    by rw [List.filterMap_append, hcomp]; simp [Ref.ShippedStrat.kind, mergeKeys, hc_not]⟩
                  · cases num with
                    | none => intro k hk; rcases List.mem_append.mp hk with h | h; exact hnum k h; simp at h
                    | some k => exact List.mem_append_left _ hnum
                  · cases o with
                    | none => intro ps req hp; rcases List.mem_append.mp hp with h | h; exact hobj ps req h; simp at h
                    | some ps req => obtain ⟨sp, hm, hs'⟩ := hobj; exact ⟨sp, List.mem_append_left _ hm, hs'⟩
              | some it =>
                  obtain ⟨sn, hm, hsn_all⟩ := simulatesAll_of_arr_exists hsim
                  have hitems_sim := addItemsToNode_sim f ih vs hvs it sn hs.2.2.2.1 hsn_all
                  obtain ⟨idx, hidx, heq, hfind, hmap⟩ := exists_unique_idx_of_nodup_kind node.strats.toList hnd _ hm
                  let sn' := Ref.addItemsToNode vs (Ref.shippedAddObjectAux f) sn
                  have hkind_eq : (Ref.ShippedStrat.arr sn' []).kind = node.strats.toList[idx].kind := by rw [heq]; rfl
                  have hne_kind : ∀ (s' : Ref.ShippedStrat), s'.kind ≠ .arr → s'.kind ≠ node.strats.toList[idx].kind := by
                    intro s' h; rw [heq]; exact h
                  have hc_in : CompoundTag.arr ∈ c := hs.2.1.mpr rfl
                  rw [shippedAddObjectAux_succ_some f node (.arr vs) idx (.arr sn []) hfind hmap]
                  simp only [addValToStrat_arr]
                  have ⟨hcl', hnd'⟩ := sim_set_clean (y := .arr sn' []) hidx hclean hnd ⟨rfl, by simp [Ref.ShippedStrat.kind]⟩ hkind_eq
                  simp only [ArrOpt.combine_some, Simulates, ofList_toList_shipped]
                  refine ⟨hcl', hnd',
                    by rw [mem_set_of_ne_kind (s := .null []) hidx hkind_eq (hne_kind (.null []) (by simp [Ref.ShippedStrat.kind]))]; exact hnull,
                    by rw [mem_set_of_ne_kind (s := .bool []) hidx hkind_eq (hne_kind (.bool []) (by simp [Ref.ShippedStrat.kind]))]; exact hbool,
                    ?_,
                    by rw [mem_set_of_ne_kind (s := .str []) hidx hkind_eq (hne_kind (.str []) (by simp [Ref.ShippedStrat.kind]))]; exact hstr,
                    ⟨sn', (mem_set_iff _ idx hidx _ _).mpr (Or.inl rfl), hitems_sim d⟩,
                    ?_,
                    by rw [filterMap_compound_set hidx _ hkind_eq, hcomp]; simp [mergeKeys, hc_in]⟩
                  · cases num with
                    | none => intro k; rw [mem_set_of_ne_kind (s := .num k []) hidx hkind_eq (hne_kind (.num k []) (by simp [Ref.ShippedStrat.kind]))]; exact hnum k
                    | some k => exact (mem_set_of_ne_kind (s := .num k []) hidx hkind_eq (hne_kind (.num k []) (by simp [Ref.ShippedStrat.kind]))).mpr hnum
                  · cases o with
                    | none => intro ps req; rw [mem_set_of_ne_kind (s := .obj ps req []) hidx hkind_eq (hne_kind (.obj ps req []) (by simp [Ref.ShippedStrat.kind]))]; exact hobj ps req
                    | some ps req =>
                        obtain ⟨sp, hm', hs'⟩ := hobj
                        exact ⟨sp, (mem_set_of_ne_kind (s := .obj sp (some req) []) hidx hkind_eq (hne_kind (.obj sp (some req) []) (by simp [Ref.ShippedStrat.kind]))).mpr hm', hs'⟩
          | obj fs =>
              simp only [JVal.maxDepth_obj] at hv
              have hfs : fs.maxDepth ≤ f := by omega
              simp only [Summary.ofVal_obj, Summary.singletonObj, Summary.combine_mk,
                Bool.or_false, optNumJoin_none_right, ArrOpt.combine_none_right]
              cases o with
              | none =>
                  have hnk : ∀ s' ∈ node.strats.toList, s'.kind ≠ .obj := fun s' hs' hk => by
                    have := (hclean s' hs').1
                    cases s' with | obj ps req kw => simp [Ref.ShippedStrat.extraKw] at this; subst this; exact hobj ps req hs' | _ => cases hk
                  have hps_sim := addFieldsToProps_sim f ih fs hfs .nil .nil trivial trivial
                  have hc_not : CompoundTag.obj ∉ c := by
                    have := hs.2.2.1; simp [ObjOpt.isSome] at this; exact this
                  rw [shippedAddObjectAux_succ_none f node (.obj fs) (findIdx_none_of_not_mem_kind _ .obj hnk) hnt]
                  simp only [Ref.newStratForVal, addValToStrat_obj]
                  have ⟨hcl', hnd'⟩ := sim_append_clean (created := .obj (Ref.addFieldsToProps fs (Ref.shippedAddObjectAux f) .nil) (some (sortStrings fs.keys)) []) hclean hnd ⟨rfl, by simp [Ref.ShippedStrat.kind]⟩ hnk
                  simp only [ObjOpt.combine_none_left, Simulates, ofList_toList_shipped]
                  refine ⟨hcl', hnd',
                    by simp [hnull],
                    by simp [hbool],
                    ?_,
                    by simp [hstr],
                    ?_,
                    ⟨_, by simp, propsSim_mono (fun _ _ h => h d) hps_sim⟩,
                    by rw [List.filterMap_append, hcomp]; simp [Ref.ShippedStrat.kind, mergeKeys, hc_not]⟩
                  · cases num with
                    | none => intro k hk; rcases List.mem_append.mp hk with h | h; exact hnum k h; simp at h
                    | some k => exact List.mem_append_left _ hnum
                  · cases a with
                    | none => intro it hi; rcases List.mem_append.mp hi with h | h; exact harr it h; simp at h
                    | some it => obtain ⟨sn, hm, hs'⟩ := harr; exact ⟨sn, List.mem_append_left _ hm, hs'⟩
              | some ps req =>
                  obtain ⟨sp, hm, hsp_all⟩ := simulatesAll_of_obj_exists hsim
                  have hps_sim := addFieldsToProps_sim f ih fs hfs ps sp hs.2.2.2.2.1 hsp_all
                  rw [PropList.ofFieldList_eq_merge fs hs.2.2.2.2.1] at hps_sim
                  obtain ⟨idx, hidx, heq, hfind, hmap⟩ := exists_unique_idx_of_nodup_kind node.strats.toList hnd _ hm
                  let sp' := Ref.addFieldsToProps fs (Ref.shippedAddObjectAux f) sp
                  let req' := reqInter req (sortStrings fs.keys)
                  have hkind_eq : (Ref.ShippedStrat.obj sp' (some req') []).kind = node.strats.toList[idx].kind := by rw [heq]; rfl
                  have hne_kind : ∀ (s' : Ref.ShippedStrat), s'.kind ≠ .obj → s'.kind ≠ node.strats.toList[idx].kind := by
                    intro s' h; rw [heq]; exact h
                  have hc_in : CompoundTag.obj ∈ c := hs.2.2.1.mpr rfl
                  rw [shippedAddObjectAux_succ_some f node (.obj fs) idx (.obj sp (some req) []) hfind hmap]
                  simp only [addValToStrat_obj]
                  have ⟨hcl', hnd'⟩ := sim_set_clean (y := .obj sp' (some req') []) hidx hclean hnd ⟨rfl, by simp [Ref.ShippedStrat.kind]⟩ hkind_eq
                  simp only [ObjOpt.combine_some, Simulates, ofList_toList_shipped]
                  refine ⟨hcl', hnd',
                    by rw [mem_set_of_ne_kind (s := .null []) hidx hkind_eq (hne_kind (.null []) (by simp [Ref.ShippedStrat.kind]))]; exact hnull,
                    by rw [mem_set_of_ne_kind (s := .bool []) hidx hkind_eq (hne_kind (.bool []) (by simp [Ref.ShippedStrat.kind]))]; exact hbool,
                    ?_,
                    by rw [mem_set_of_ne_kind (s := .str []) hidx hkind_eq (hne_kind (.str []) (by simp [Ref.ShippedStrat.kind]))]; exact hstr,
                    ?_,
                    ⟨sp', (mem_set_iff _ idx hidx _ _).mpr (Or.inl rfl),
                      propsSim_mono (fun _ _ h => h d) hps_sim⟩,
                    by rw [filterMap_compound_set hidx _ hkind_eq, hcomp]; simp [mergeKeys, hc_in]⟩
                  · cases num with
                    | none => intro k; rw [mem_set_of_ne_kind (s := .num k []) hidx hkind_eq (hne_kind (.num k []) (by simp [Ref.ShippedStrat.kind]))]; exact hnum k
                    | some k => exact (mem_set_of_ne_kind (s := .num k []) hidx hkind_eq (hne_kind (.num k []) (by simp [Ref.ShippedStrat.kind]))).mpr hnum
                  · cases a with
                    | none => intro it; rw [mem_set_of_ne_kind (s := .arr it []) hidx hkind_eq (hne_kind (.arr it []) (by simp [Ref.ShippedStrat.kind]))]; exact harr it
                    | some it =>
                        obtain ⟨sn, hm', hs'⟩ := harr
                        exact ⟨sn, (mem_set_of_ne_kind (s := .arr sn []) hidx hkind_eq (hne_kind (.arr sn []) (by simp [Ref.ShippedStrat.kind]))).mpr hm', hs'⟩

/-! ### `splitBare` and `sortTypeAtomsByName` agreement -/

private theorem list_map_inj {α β : Type} {f : α → β} (hf : Function.Injective f) :
    ∀ {xs ys : List α}, xs.map f = ys.map f → xs = ys
  | [], [], _ => rfl
  | x :: xs, y :: ys, h => by
      simp only [List.map_cons, List.cons.injEq] at h
      rw [hf h.1, list_map_inj hf h.2]

private theorem list_filterMap_congr {α β : Type} {f g : α → Option β} :
    ∀ {xs : List α}, (∀ x ∈ xs, f x = g x) → xs.filterMap f = xs.filterMap g
  | [], _ => rfl
  | x :: xs, h => by
      have hx : f x = g x := h x (by simp)
      have hxs : xs.filterMap f = xs.filterMap g :=
        list_filterMap_congr (fun y hy => h y (by simp [hy]))
      simp only [List.filterMap_cons, hx, hxs]

private theorem nodup_of_map_list {α β : Type} (f : α → β) :
    ∀ {xs : List α}, (xs.map f).Nodup → xs.Nodup
  | [], _ => List.nodup_nil
  | x :: xs, h => by
      simp only [List.map_cons, List.nodup_cons] at h ⊢
      exact ⟨fun hx => h.1 (List.mem_map.mpr ⟨x, hx, rfl⟩), nodup_of_map_list f h.2⟩

private theorem bareType_kind_eq_of_eq (s1 s2 : Ref.ShippedStrat) (t : TypeAtom)
    (h1 : s1.bareType.bind Ref.typeAtomOfName = some t)
    (h2 : s2.bareType.bind Ref.typeAtomOfName = some t) :
    s1.kind = s2.kind := by
  have h1' : (s1.kind = .null ∧ t = .null) ∨ (s1.kind = .bool ∧ t = .boolean) ∨
      (s1.kind = .num ∧ (t = .integer ∨ t = .number)) ∨ (s1.kind = .str ∧ t = .string) ∨
      (s1.kind = .obj ∧ t = .object) := by
    cases s1 with
    | typeless _ | arr _ _ => simp [Ref.ShippedStrat.bareType] at h1
    | null kw => cases kw <;> simp [Ref.ShippedStrat.bareType, Ref.typeAtomOfName] at h1; exact Or.inl ⟨rfl, h1.symm⟩
    | bool kw => cases kw <;> simp [Ref.ShippedStrat.bareType, Ref.typeAtomOfName] at h1; exact Or.inr (Or.inl ⟨rfl, h1.symm⟩)
    | str kw => cases kw <;> simp [Ref.ShippedStrat.bareType, Ref.typeAtomOfName] at h1; exact Or.inr (Or.inr (Or.inr (Or.inl ⟨rfl, h1.symm⟩)))
    | num k kw =>
        cases kw
        · cases k <;> simp [Ref.ShippedStrat.bareType, Ref.typeAtomOfName, NumKind.toTypeAtom] at h1
          · exact Or.inr (Or.inr (Or.inl ⟨rfl, Or.inl h1.symm⟩))
          · exact Or.inr (Or.inr (Or.inl ⟨rfl, Or.inr h1.symm⟩))
        · simp [Ref.ShippedStrat.bareType] at h1
    | obj p r kw =>
        simp only [Ref.ShippedStrat.bareType] at h1
        split at h1
        · simp [Ref.typeAtomOfName] at h1; exact Or.inr (Or.inr (Or.inr (Or.inr ⟨rfl, h1.symm⟩)))
        · simp at h1
  have h2' : (s2.kind = .null ∧ t = .null) ∨ (s2.kind = .bool ∧ t = .boolean) ∨
      (s2.kind = .num ∧ (t = .integer ∨ t = .number)) ∨ (s2.kind = .str ∧ t = .string) ∨
      (s2.kind = .obj ∧ t = .object) := by
    cases s2 with
    | typeless _ | arr _ _ => simp [Ref.ShippedStrat.bareType] at h2
    | null kw => cases kw <;> simp [Ref.ShippedStrat.bareType, Ref.typeAtomOfName] at h2; exact Or.inl ⟨rfl, h2.symm⟩
    | bool kw => cases kw <;> simp [Ref.ShippedStrat.bareType, Ref.typeAtomOfName] at h2; exact Or.inr (Or.inl ⟨rfl, h2.symm⟩)
    | str kw => cases kw <;> simp [Ref.ShippedStrat.bareType, Ref.typeAtomOfName] at h2; exact Or.inr (Or.inr (Or.inr (Or.inl ⟨rfl, h2.symm⟩)))
    | num k kw =>
        cases kw
        · cases k <;> simp [Ref.ShippedStrat.bareType, Ref.typeAtomOfName, NumKind.toTypeAtom] at h2
          · exact Or.inr (Or.inr (Or.inl ⟨rfl, Or.inl h2.symm⟩))
          · exact Or.inr (Or.inr (Or.inl ⟨rfl, Or.inr h2.symm⟩))
        · simp [Ref.ShippedStrat.bareType] at h2
    | obj p r kw =>
        simp only [Ref.ShippedStrat.bareType] at h2
        split at h2
        · simp [Ref.typeAtomOfName] at h2; exact Or.inr (Or.inr (Or.inr (Or.inr ⟨rfl, h2.symm⟩)))
        · simp at h2
  rcases h1' with ⟨k1, t1⟩ | ⟨k1, t1⟩ | ⟨k1, t1 | t1⟩ | ⟨k1, t1⟩ | ⟨k1, t1⟩ <;>
    rcases h2' with ⟨k2, t2⟩ | ⟨k2, t2⟩ | ⟨k2, t2 | t2⟩ | ⟨k2, t2⟩ | ⟨k2, t2⟩ <;>
    rw [t1] at t2 <;> try cases t2 <;> rw [k1, k2]

private theorem splitBare_acc (ss : Ref.ShippedStratList) (nb : List JSchema) (b : List TypeAtom) :
    Ref.splitBare ss nb b =
      (nb.reverse ++ (Ref.splitBare ss [] []).1, b.reverse ++ (Ref.splitBare ss [] []).2) := by
  have h : ∀ (m : Nat) (l : Ref.ShippedStratList) (an : List JSchema) (ab : List TypeAtom),
      l.toList.length ≤ m →
      Ref.splitBare l an ab =
        (an.reverse ++ (Ref.splitBare l [] []).1, ab.reverse ++ (Ref.splitBare l [] []).2) := by
    intro m; induction m with
    | zero =>
        intro l an ab hlen
        cases l with
        | nil => rw [Ref.splitBare, Ref.splitBare]; simp
        | cons _ _ => simp [Ref.ShippedStratList.toList] at hlen
    | succ m ih =>
        intro l an ab hlen
        cases l with
        | nil => rw [Ref.splitBare, Ref.splitBare]; simp
        | cons hd tl =>
            simp only [Ref.ShippedStratList.toList, List.length_cons] at hlen
            rw [Ref.splitBare, Ref.splitBare]
            cases hbt : hd.bareType.bind Ref.typeAtomOfName with
            | some t =>
                dsimp only
                rw [ih tl an (t :: ab) (by omega), ih tl [] [t] (by omega)]
                simp [List.reverse_cons, List.append_assoc]
            | none =>
                dsimp only
                rw [ih tl (Ref.shippedStratToSchema hd :: an) ab (by omega),
                    ih tl [Ref.shippedStratToSchema hd] [] (by omega)]
                simp [List.reverse_cons, List.append_assoc]
  exact h ss.toList.length ss nb b (Nat.le_refl _)

private theorem splitBare_eq_filterMap (ss : Ref.ShippedStratList) :
    (Ref.splitBare ss [] []).1 =
      ss.toList.filterMap (fun s => match s.bareType.bind Ref.typeAtomOfName with
        | some _ => none
        | none => some (Ref.shippedStratToSchema s)) ∧
    (Ref.splitBare ss [] []).2 =
      ss.toList.filterMap (fun s => s.bareType.bind Ref.typeAtomOfName) := by
  have h : ∀ (m : Nat) (l : Ref.ShippedStratList), l.toList.length ≤ m →
      (Ref.splitBare l [] []).1 =
        l.toList.filterMap (fun s => match s.bareType.bind Ref.typeAtomOfName with
          | some _ => none
          | none => some (Ref.shippedStratToSchema s)) ∧
      (Ref.splitBare l [] []).2 =
        l.toList.filterMap (fun s => s.bareType.bind Ref.typeAtomOfName) := by
    intro m; induction m with
    | zero =>
        intro l hlen
        cases l with
        | nil => rw [Ref.splitBare]; simp [Ref.ShippedStratList.toList]
        | cons _ _ => simp [Ref.ShippedStratList.toList] at hlen
    | succ m ih =>
        intro l hlen
        cases l with
        | nil => rw [Ref.splitBare]; simp [Ref.ShippedStratList.toList]
        | cons hd tl =>
            simp only [Ref.ShippedStratList.toList, List.length_cons] at hlen
            rw [Ref.splitBare]
            have ⟨h1, h2⟩ := ih tl (by omega)
            cases hbt : hd.bareType.bind Ref.typeAtomOfName with
            | some t =>
                dsimp only
                rw [splitBare_acc tl [] [t], h1, h2]
                simp [Ref.ShippedStratList.toList, hbt]
            | none =>
                dsimp only
                rw [splitBare_acc tl [Ref.shippedStratToSchema hd] [], h1, h2]
                simp [Ref.ShippedStratList.toList, hbt]
  exact h ss.toList.length ss (Nat.le_refl _)

private theorem typeAtom_name_injective : Function.Injective TypeAtom.name := by
  intro a b h; cases a <;> cases b <;> simp [TypeAtom.name] at h ⊢

private theorem sortedLT_map_name_insert (t : TypeAtom) (xs : List TypeAtom)
    (h : SortedLT (xs.map TypeAtom.name)) :
    SortedLT ((Ref.insertTypeAtomSorted t xs).map TypeAtom.name) := by
  induction xs with
  | nil => simp [Ref.insertTypeAtomSorted, SortedLT]
  | cons x xs ih =>
      simp only [Ref.insertTypeAtomSorted]
      by_cases hlt : strLt t.name x.name
      · simp only [hlt, ↓reduceIte, List.map_cons]; exact ⟨hlt, h⟩
      · by_cases heq : t == x
        · simp only [hlt, heq, ↓reduceIte, List.map_cons]; exact h
        · have hne : t.name ≠ x.name := fun hn =>
            heq ((typeAtom_beq_iff t x).mpr (typeAtom_name_injective hn))
          have hgt : strLt x.name t.name := by
            rcases strLt_trichotomy t.name x.name with h1 | h1 | h1
            · exact absurd h1 hlt
            · exact absurd h1 hne
            · exact h1
          simp only [hlt, heq, ↓reduceIte]
          have hrec := ih h.tail
          cases hres : Ref.insertTypeAtomSorted t xs with
          | nil =>
              cases xs with
              | nil => simp [Ref.insertTypeAtomSorted] at hres
              | cons y ys =>
                  simp only [Ref.insertTypeAtomSorted] at hres
                  by_cases hlt' : strLt t.name y.name <;> by_cases heq' : t == y <;>
                    simp [hlt', heq'] at hres
          | cons hd tl =>
              rw [hres, List.map_cons] at hrec
              simp only [Bool.false_eq_true, ↓reduceIte, List.map_cons]
              refine ⟨?_, hrec⟩
              cases xs with
              | nil =>
                  simp only [Ref.insertTypeAtomSorted] at hres
                  injection hres with eh; subst eh; exact hgt
              | cons y ys =>
                  have hxy : strLt x.name y.name := h.1
                  simp only [Ref.insertTypeAtomSorted] at hres
                  by_cases hlt' : strLt t.name y.name
                  · simp [hlt'] at hres; exact hres.1 ▸ hgt
                  · by_cases heq' : t == y
                    · simp [hlt', heq'] at hres; exact hres.1 ▸ hxy
                    · simp [hlt', heq'] at hres; exact hres.1 ▸ hxy

private theorem mem_insertTypeAtomSorted (t : TypeAtom) (xs : List TypeAtom) (z : TypeAtom) :
    z ∈ Ref.insertTypeAtomSorted t xs ↔ z = t ∨ z ∈ xs := by
  induction xs with
  | nil => simp [Ref.insertTypeAtomSorted]
  | cons x xs ih =>
      simp only [Ref.insertTypeAtomSorted]
      by_cases h1 : strLt t.name x.name
      · simp [h1]
      · by_cases h2 : t == x
        · have htx : t = x := (typeAtom_beq_iff t x).mp h2
          subst htx
          simp only [h1, h2, ↓reduceIte, List.mem_cons]
          constructor
          · intro hm; exact Or.inr hm
          · rintro (rfl | hm)
            · exact Or.inl rfl
            · exact hm
        · have h2f : (t == x) = false := Bool.eq_false_iff.mpr h2
          simp [h1, h2f, ih, or_left_comm]

private theorem sortTypeAtomsByName_eq_of_mem {a b : List TypeAtom}
    (hb : SortedLT (b.map TypeAtom.name))
    (hmem : ∀ z, z ∈ a ↔ z ∈ b) :
    Ref.sortTypeAtomsByName a = b := by
  have hsort : SortedLT ((Ref.sortTypeAtomsByName a).map TypeAtom.name) := by
    clear hb hmem
    induction a with
    | nil => simp [Ref.sortTypeAtomsByName, SortedLT]
    | cons x xs ih =>
        have hstep : Ref.sortTypeAtomsByName (x :: xs) =
            Ref.insertTypeAtomSorted x (Ref.sortTypeAtomsByName xs) := by
          simp [Ref.sortTypeAtomsByName]
        rw [hstep]
        exact sortedLT_map_name_insert x _ ih
  have hmem_s : ∀ z, z ∈ Ref.sortTypeAtomsByName a ↔ z ∈ a := by
    clear hb hmem hsort
    induction a with
    | nil => intro z; simp [Ref.sortTypeAtomsByName]
    | cons x xs ih =>
        intro z
        have hstep : Ref.sortTypeAtomsByName (x :: xs) =
            Ref.insertTypeAtomSorted x (Ref.sortTypeAtomsByName xs) := by
          simp [Ref.sortTypeAtomsByName]
        rw [hstep, mem_insertTypeAtomSorted, ih z, List.mem_cons]
  have hmap : (Ref.sortTypeAtomsByName a).map TypeAtom.name = b.map TypeAtom.name := by
    apply SortedLT.ext hsort hb
    intro s; simp only [List.mem_map]
    exact ⟨fun ⟨z, hz, e⟩ => ⟨z, (hmem z).mp ((hmem_s z).mp hz), e⟩,
           fun ⟨z, hz, e⟩ => ⟨z, (hmem_s z).mpr ((hmem z).mpr hz), e⟩⟩
  exact list_map_inj typeAtom_name_injective hmap

private theorem sortedLT_sublist {xs : List String} :
    ∀ {ys : List String}, ys.Sublist xs → SortedLT xs → SortedLT ys := by
  intro ys hsub hs
  induction hsub with
  | slnil => exact trivial
  | cons a _ ih => exact ih hs.tail
  | cons_cons a h' ih =>
      rename_i l1 l2
      cases l1 with
      | nil => exact trivial
      | cons b bs =>
          have hmem : b ∈ l2 := h'.subset (by simp)
          have hall : ∀ y ∈ l2, strLt a y := by
            clear ih h' hmem
            induction l2 generalizing a with
            | nil => intro y hy; cases hy
            | cons c cs ihc =>
                intro y hy
                rcases List.mem_cons.mp hy with rfl | hy'
                · exact hs.1
                · exact strLt_trans hs.1 (ihc c hs.tail y hy')
          exact ⟨hall b hmem, ih hs.tail⟩

private theorem bareTypeList_sorted (n b : Bool) (num : Option NumKind) (st bareObj : Bool) :
    SortedLT ((bareTypeList n b num st bareObj).map TypeAtom.name) := by
  have hall : SortedLT ["boolean", "integer", "null", "number", "object", "string"] := by
    refine ⟨?_, ?_, ?_, ?_, ?_, trivial⟩ <;> decide
  have hb : ((if b then [TypeAtom.boolean] else []).map TypeAtom.name).Sublist ["boolean"] := by
    cases b <;> simp [TypeAtom.name]
  have hi : ((match num with | some .int => [TypeAtom.integer] | _ => []).map TypeAtom.name).Sublist ["integer"] := by
    cases num with
    | none => simp
    | some k => cases k <;> simp [TypeAtom.name]
  have hn : ((if n then [TypeAtom.null] else []).map TypeAtom.name).Sublist ["null"] := by
    cases n <;> simp [TypeAtom.name]
  have hf : ((match num with | some .float => [TypeAtom.number] | _ => []).map TypeAtom.name).Sublist ["number"] := by
    cases num with
    | none => simp
    | some k => cases k <;> simp [TypeAtom.name]
  have ho : ((if bareObj then [TypeAtom.object] else []).map TypeAtom.name).Sublist ["object"] := by
    cases bareObj <;> simp [TypeAtom.name]
  have hs : ((if st then [TypeAtom.string] else []).map TypeAtom.name).Sublist ["string"] := by
    cases st <;> simp [TypeAtom.name]
  have hsub : ((bareTypeList n b num st bareObj).map TypeAtom.name).Sublist
      ["boolean", "integer", "null", "number", "object", "string"] := by
    simp only [bareTypeList, List.map_append]
    exact ((((hb.append hi).append hn).append hf).append ho).append hs
  exact sortedLT_sublist hsub hall

private theorem mem_bareTypeList (n b : Bool) (num : Option NumKind) (st bareObj : Bool)
    (t : TypeAtom) :
    t ∈ bareTypeList n b num st bareObj ↔
      (t = .boolean ∧ b = true) ∨
      (t = .integer ∧ num = some .int) ∨
      (t = .null ∧ n = true) ∨
      (t = .number ∧ num = some .float) ∨
      (t = .object ∧ bareObj = true) ∨
      (t = .string ∧ st = true) := by
  cases b <;> cases num with
  | none => cases n <;> cases bareObj <;> cases st <;> cases t <;> simp [bareTypeList]
  | some k => cases k <;> cases n <;> cases bareObj <;> cases st <;> cases t <;> simp [bareTypeList]

private def arrSchOf (a : ArrOpt) : Option JSchema :=
  match a with | .none => none | .some it => some it.toBaseSchema

private def bareObjOf (o : ObjOpt) : Bool :=
  match o with | .some .nil _ => true | _ => false

private def objSchOf (o : ObjOpt) : Option JSchema :=
  match o with
  | .none => none
  | .some .nil _ => none
  | .some ps req =>
      let r := match req with | [] => none | ks => some ks
      some (.record false (.some ps.toSchemaProps) r (defaultRecordKwOrder true r.isSome))

private theorem toBaseSchema_eq_helpers (n b : Bool) (num : Option NumKind) (st : Bool)
    (a : ArrOpt) (o : ObjOpt) (c : List CompoundTag) :
    Summary.toBaseSchema (.mk n b num st a o c) =
      assembleBaseSchema
        (c.filterMap (fun tag => nonBareSchemaOfTag tag (arrSchOf a) (objSchOf o)))
        (bareTypeList n b num st (bareObjOf o)) := by
  rw [Summary.toBaseSchema_eq]
  cases a <;> cases o with
  | none => rfl
  | some ps req => cases ps <;> rfl

/-- **Exact emission equivalence:** if `s` simulates `node` down to depth `d ≥ s.depth`,
    then `s.toBaseSchema` equals `Ref.shippedNodeToSchema node` byte-for-byte. -/
theorem simulates_toBaseSchema : ∀ (d : Nat) (s : Summary) (node : Ref.ShippedNode),
    s.depth ≤ d → s.WF → Simulates d s node →
    s.toBaseSchema = Ref.shippedNodeToSchema node := by
  intro d; induction d with
  | zero => intro s _ hd; have := s.depth_pos; omega
  | succ d ih =>
      intro s node hd hwf hsim
      cases s with | mk n b num st a o c =>
      cases node with | mk ss =>
      simp only [Summary.depth_mk] at hd
      rcases hsim with ⟨hclean, hnd, hnull, hbool, hnum, hstr, harr, hobj, hcomp⟩
      have hsb := splitBare_eq_filterMap ss
      rw [toBaseSchema_eq_helpers, Ref.shippedNodeToSchema]
      have hprops_eq : ∀ (ps : PropList) (sp : Ref.ShippedProps),
          ps.depth ≤ d → ps.WF → PropsSim (Simulates d) ps sp →
          PropList.toSchemaProps ps = Ref.shippedPropsToSchemaProps sp := by
        intro ps sp hpd hp_wf hp_sim
        have hP : ∀ (q : PropList) (sq : Ref.ShippedProps),
            q.depth ≤ d → q.WF → PropsSim (Simulates d) q sq →
            PropList.toSchemaProps q = Ref.shippedPropsToSchemaProps sq := by
          apply PropList.ind_len
          · intro sq _ _ hs'
            cases sq with
            | nil => rw [PropList.toSchemaProps_nil, Ref.shippedPropsToSchemaProps]
            | cons _ _ _ => cases hs'
          · intro k1 v1 t1 iht sq hqd hqwf hqs
            cases sq with
            | nil => cases hqs
            | cons k2 n2 t2 =>
                rcases hqs with ⟨rfl, hsv, hst'⟩
                simp only [PropList.depth_cons] at hqd
                rw [PropList.toSchemaProps_cons, Ref.shippedPropsToSchemaProps,
                    ih v1 n2 (by omega) hqwf.2.1 hsv,
                    iht t2 (by omega) hqwf.2.2 hst']
        exact hP ps sp hpd hp_wf hp_sim
      have hnonBare :
          c.filterMap (fun tag => nonBareSchemaOfTag tag (arrSchOf a) (objSchOf o)) = (Ref.splitBare ss [] []).1 := by
        rw [← hcomp, hsb.1, List.filterMap_filterMap]
        apply list_filterMap_congr
        intro s' hs'
        rcases hclean s' hs' with ⟨hkw, hne⟩
        cases s' with
        | typeless _ => exact absurd rfl hne
        | null kw =>
            simp only [Ref.ShippedStrat.extraKw] at hkw; subst hkw
            simp [Ref.ShippedStrat.kind, Ref.ShippedStrat.bareType, Ref.typeAtomOfName]
        | bool kw =>
            simp only [Ref.ShippedStrat.extraKw] at hkw; subst hkw
            simp [Ref.ShippedStrat.kind, Ref.ShippedStrat.bareType, Ref.typeAtomOfName]
        | num k kw =>
            simp only [Ref.ShippedStrat.extraKw] at hkw; subst hkw
            cases k <;> simp [Ref.ShippedStrat.kind, Ref.ShippedStrat.bareType, Ref.typeAtomOfName, NumKind.toTypeAtom]
        | str kw =>
            simp only [Ref.ShippedStrat.extraKw] at hkw; subst hkw
            simp [Ref.ShippedStrat.kind, Ref.ShippedStrat.bareType, Ref.typeAtomOfName]
        | arr sn kw =>
            simp only [Ref.ShippedStrat.extraKw] at hkw; subst hkw
            cases a with
            | none => exact absurd hs' (harr sn)
            | some it =>
                obtain ⟨sn', hm', hsim'⟩ := harr
                have hsn_eq : sn = sn' := by
                  have := mem_eq_of_nodup_kind hnd hs' hm' rfl; injection this
                subst hsn_eq
                have heq := ih it sn (by simp only [ArrOpt.depth_some] at hd; omega) hwf.2.2.2.1 hsim'
                simp [Ref.ShippedStrat.kind, Ref.ShippedStrat.bareType, nonBareSchemaOfTag, arrSchOf, heq]
                rw [Ref.shippedStratToSchema]; simp
        | obj sp rq kw =>
            simp only [Ref.ShippedStrat.extraKw] at hkw; subst hkw
            cases o with
            | none => exact absurd hs' (hobj sp rq)
            | some ps req =>
                obtain ⟨sp', hm', hps_sim⟩ := hobj
                have hobj_eq := mem_eq_of_nodup_kind hnd hs' hm' rfl
                injection hobj_eq with hsp_eq hrq_eq
                subst hsp_eq; subst hrq_eq
                cases ps with
                | nil =>
                    cases sp with
                    | cons _ _ _ => cases hps_sim
                    | nil =>
                        have hreq_nil : req = [] := by
                          cases req with
                          | nil => rfl
                          | cons rk _ =>
                              have := hwf.2.2.2.2.2.2 rk (by simp)
                              simp [PropList.hasKey] at this
                        subst hreq_nil
                        simp [Ref.ShippedStrat.kind, Ref.ShippedStrat.bareType,
                          Ref.ShippedStrat.objSchemaKeys, Ref.ShippedStrat.isEmptyProps,
                          Ref.ShippedStrat.writesReq, Ref.typeAtomOfName, nonBareSchemaOfTag, objSchOf]
                | cons k0 v0 t0 =>
                    cases sp with
                    | nil => cases hps_sim
                    | cons k2 n2 t2 =>
                        have hpeq := hprops_eq (.cons k0 v0 t0) (.cons k2 n2 t2)
                          (by simp only [ObjOpt.depth_some] at hd; omega)
                          hwf.2.2.2.2.1 hps_sim
                        have hbt_none : (Ref.ShippedStrat.obj (.cons k2 n2 t2) (some req) []).bareType = none := by
                          cases req <;> simp [Ref.ShippedStrat.bareType, Ref.ShippedStrat.objSchemaKeys,
                            Ref.ShippedStrat.isEmptyProps, Ref.ShippedStrat.writesReq]
                        simp only [Ref.ShippedStrat.kind, hbt_none, Option.bind_none, nonBareSchemaOfTag, objSchOf]
                        cases req <;> (rw [Ref.shippedStratToSchema]; simp [Ref.ShippedStrat.isEmptyProps, hpeq]; try (intro _ _ h; cases h))
      have hbare_mem : ∀ t, t ∈ (Ref.splitBare ss [] []).2 ↔ t ∈ bareTypeList n b num st (bareObjOf o) := by
        intro t
        rw [hsb.2, List.mem_filterMap, mem_bareTypeList]
        constructor
        · rintro ⟨s', hs', hbt⟩
          rcases hclean s' hs' with ⟨hkw, hne⟩
          cases s' with
          | typeless _ => exact absurd rfl hne
          | null kw =>
              simp only [Ref.ShippedStrat.extraKw] at hkw; subst hkw
              simp [Ref.ShippedStrat.bareType, Ref.typeAtomOfName] at hbt; subst hbt
              exact Or.inr (Or.inr (Or.inl ⟨rfl, hnull.mpr hs'⟩))
          | bool kw =>
              simp only [Ref.ShippedStrat.extraKw] at hkw; subst hkw
              simp [Ref.ShippedStrat.bareType, Ref.typeAtomOfName] at hbt; subst hbt
              exact Or.inl ⟨rfl, hbool.mpr hs'⟩
          | num k kw =>
              simp only [Ref.ShippedStrat.extraKw] at hkw; subst hkw
              cases k <;> simp [Ref.ShippedStrat.bareType, Ref.typeAtomOfName, NumKind.toTypeAtom] at hbt <;> subst hbt
              · cases num with
                | none => exact absurd hs' (hnum .int)
                | some k' =>
                    have heq := mem_eq_of_nodup_kind hnd hs' hnum rfl
                    injection heq with hk'; subst hk'
                    exact Or.inr (Or.inl ⟨rfl, rfl⟩)
              · cases num with
                | none => exact absurd hs' (hnum .float)
                | some k' =>
                    have heq := mem_eq_of_nodup_kind hnd hs' hnum rfl
                    injection heq with hk'; subst hk'
                    exact Or.inr (Or.inr (Or.inr (Or.inl ⟨rfl, rfl⟩)))
          | str kw =>
              simp only [Ref.ShippedStrat.extraKw] at hkw; subst hkw
              simp [Ref.ShippedStrat.bareType, Ref.typeAtomOfName] at hbt; subst hbt
              exact Or.inr (Or.inr (Or.inr (Or.inr (Or.inr ⟨rfl, hstr.mpr hs'⟩))))
          | arr _ kw =>
              simp only [Ref.ShippedStrat.extraKw] at hkw; subst hkw
              simp [Ref.ShippedStrat.bareType] at hbt
          | obj sp rq kw =>
              simp only [Ref.ShippedStrat.extraKw] at hkw; subst hkw
              cases o with
              | none => exact absurd hs' (hobj sp rq)
              | some ps req =>
                  obtain ⟨sp', hm', hps_sim⟩ := hobj
                  have heq := mem_eq_of_nodup_kind hnd hs' hm' rfl
                  injection heq with hsp_eq hrq_eq; subst hsp_eq; subst hrq_eq
                  cases ps with
                  | nil =>
                      cases sp with
                      | cons _ _ _ => cases hps_sim
                      | nil =>
                          have hreq_nil : req = [] := by
                            cases req with
                            | nil => rfl
                            | cons rk _ =>
                                have := hwf.2.2.2.2.2.2 rk (by simp)
                                simp [PropList.hasKey] at this
                          subst hreq_nil
                          simp [Ref.ShippedStrat.bareType, Ref.ShippedStrat.objSchemaKeys,
                            Ref.ShippedStrat.isEmptyProps, Ref.ShippedStrat.writesReq,
                            Ref.typeAtomOfName] at hbt
                          subst hbt
                          exact Or.inr (Or.inr (Or.inr (Or.inr (Or.inl ⟨rfl, rfl⟩))))
                  | cons _ _ _ =>
                      cases sp with
                      | nil => cases hps_sim
                      | cons _ _ _ =>
                          simp [Ref.ShippedStrat.bareType, Ref.ShippedStrat.objSchemaKeys,
                            Ref.ShippedStrat.isEmptyProps] at hbt
        · rintro (⟨rfl, hb⟩ | ⟨rfl, hni⟩ | ⟨rfl, hn⟩ | ⟨rfl, hnf⟩ | ⟨rfl, hbo⟩ | ⟨rfl, hst⟩)
          · exact ⟨.bool [], hbool.mp hb, rfl⟩
          · subst hni; exact ⟨.num .int [], hnum, rfl⟩
          · exact ⟨.null [], hnull.mp hn, rfl⟩
          · subst hnf; exact ⟨.num .float [], hnum, rfl⟩
          · dsimp only [bareObjOf] at hbo
            cases o with
            | none => cases hbo
            | some ps req =>
                cases ps with
                | cons _ _ _ => cases hbo
                | nil =>
                    obtain ⟨sp, hm, hps_sim⟩ := hobj
                    cases sp with
                    | cons _ _ _ => cases hps_sim
                    | nil =>
                        have hreq_nil : req = [] := by
                          cases req with
                          | nil => rfl
                          | cons rk _ =>
                              have := hwf.2.2.2.2.2.2 rk (by simp)
                              simp [PropList.hasKey] at this
                        subst hreq_nil
                        exact ⟨.obj .nil (some []) [], hm, rfl⟩
          · exact ⟨.str [], hstr.mp hst, rfl⟩
      have hbare_nodup : (Ref.splitBare ss [] []).2.Nodup := by
        rw [hsb.2]
        have : ∀ (l : List Ref.ShippedStrat),
            (l.map Ref.ShippedStrat.kind).Nodup →
            (l.filterMap (fun s => s.bareType.bind Ref.typeAtomOfName)).Nodup := by
          intro l; induction l with
          | nil => intro _; exact List.nodup_nil
          | cons hd tl ih =>
              intro hndl
              simp only [List.map_cons, List.nodup_cons] at hndl
              simp only [List.filterMap_cons]
              cases hb : hd.bareType.bind Ref.typeAtomOfName with
              | none => exact ih hndl.2
              | some t =>
                  refine List.nodup_cons.mpr ⟨?_, ih hndl.2⟩
                  intro hmem
                  obtain ⟨s2, hs2, hb2⟩ := List.mem_filterMap.mp hmem
                  have hk_eq := bareType_kind_eq_of_eq hd s2 t hb hb2
                  exact hndl.1 (List.mem_map.mpr ⟨s2, hs2, hk_eq.symm⟩)
        exact this ss.toList hnd
      have hsorted := sortTypeAtomsByName_eq_of_mem (bareTypeList_sorted n b num st (bareObjOf o)) hbare_mem
      have hlen_eq : (Ref.splitBare ss [] []).2.length = (bareTypeList n b num st (bareObjOf o)).length := by
        have hsub : (Ref.splitBare ss [] []).2.Perm (bareTypeList n b num st (bareObjOf o)) :=
          (List.perm_ext_iff_of_nodup hbare_nodup
            (nodup_of_map_list TypeAtom.name (bareTypeList_sorted n b num st (bareObjOf o)).nodup)).mpr hbare_mem
        exact hsub.length_eq
      rw [hnonBare]
      cases hsp : Ref.splitBare ss [] [] with
      | mk nb br =>
          rw [hsp] at hsorted hlen_eq hbare_mem
          dsimp only at hsorted hlen_eq hbare_mem ⊢
          cases br with
          | nil =>
              have hb_nil : bareTypeList n b num st (bareObjOf o) = [] :=
                List.eq_nil_of_length_eq_zero hlen_eq.symm
              rw [hb_nil]
              cases nb with
              | nil => rfl
              | cons x xs => cases xs <;> rfl
          | cons t1 trest =>
              cases trest with
              | nil =>
                  have hmem1 : t1 ∈ bareTypeList n b num st (bareObjOf o) :=
                    (hbare_mem t1).mp (by simp)
                  have hb_single : bareTypeList n b num st (bareObjOf o) = [t1] := by
                    cases hbl : bareTypeList n b num st (bareObjOf o) with
                    | nil => rw [hbl] at hlen_eq; cases hlen_eq
                    | cons x xs =>
                        rw [hbl] at hlen_eq hmem1
                        cases xs with
                        | cons _ _ => simp at hlen_eq
                        | nil => simp at hmem1; subst hmem1; rfl
                  rw [hb_single]
                  cases nb with
                  | nil => rfl
                  | cons x xs => cases xs <;> rfl
              | cons t2 trest2 =>
                  rw [← hsorted]
                  cases hbl : Ref.sortTypeAtomsByName (t1 :: t2 :: trest2) with
                  | nil => rw [hbl] at hsorted; rw [← hsorted] at hlen_eq; simp at hlen_eq
                  | cons u1 urest =>
                      cases urest with
                      | nil => rw [hbl] at hsorted; rw [← hsorted] at hlen_eq; simp at hlen_eq
                      | cons u2 urest2 =>
                          simp only [assembleBaseSchema]
                          rw [← hbl]
                          cases nb with
                          | nil => rfl
                          | cons x xs => cases xs <;> rfl

/-- **Main Equivalence Theorem (parameterized by fuel):** for any document list whose
    nesting depth is bounded by `fuel`, `Summary.fold` produces the exact same base JSON
    Schema (including key order, `anyOf` order, `required`, and `type` union order) as
    the shipped sequential builder `Ref.shippedAddObjectAux fuel`. -/
theorem toBaseSchema_fold_eq_shippedSeqFuel (fuel : Nat) (docs : List JVal)
    (hd : ∀ d ∈ docs, d.maxDepth ≤ fuel) :
    (Summary.fold docs).toBaseSchema =
    Ref.shippedNodeToSchema (docs.foldl (Ref.shippedAddObjectAux fuel) .empty) := by
  have hsim : ∀ (xs : List JVal) (s : Summary) (node : Ref.ShippedNode),
      (∀ d ∈ xs, d.maxDepth ≤ fuel) → s.WF → SimulatesAll s node →
      SimulatesAll (xs.foldl (fun a v => Summary.combine a (Summary.ofVal v)) s)
        (xs.foldl (Ref.shippedAddObjectAux fuel) node) := by
    intro xs; induction xs with
    | nil => intro _ _ _ _ h; exact h
    | cons x xs ih =>
        intro s node hds hs hsim'
        exact ih _ _ (fun d hd' => hds d (List.mem_cons_of_mem x hd'))
          (Summary.wf_combine hs (Summary.wf_ofVal_all x))
          (simulates_step fuel s node x hs hsim' (hds x (by simp)))
  have hres := hsim docs .empty .empty hd Summary.wf_empty simulates_empty
  exact simulates_toBaseSchema (Summary.fold docs).depth (Summary.fold docs)
    (docs.foldl (Ref.shippedAddObjectAux fuel) .empty) (Nat.le_refl _)
    (Summary.wf_fold docs) (hres (Summary.fold docs).depth)

/-- **Exact equivalence to `Ref.shippedSeqBuild`** (fuel = 64). -/
theorem toBaseSchema_fold_eq_shippedSeq (docs : List JVal)
    (hd : ∀ d ∈ docs, d.maxDepth ≤ 64) :
    (Summary.fold docs).toBaseSchema = Ref.shippedNodeToSchema (Ref.shippedSeqBuild docs) :=
  toBaseSchema_fold_eq_shippedSeqFuel 64 docs hd

/-- **End-to-end equivalence across arbitrary partition trees and Layer-2 finalization!** -/
theorem finalize_treeReduce_eq_shippedSeq (cfg : Config) (t : BinTree JVal)
    (hd : ∀ d ∈ t.flatten, d.maxDepth ≤ 64) :
    Summary.finalize cfg (t.reduce .empty Summary.combine Summary.ofVal) =
    Ref.finalizeShipped cfg (Ref.shippedNodeToSchema (Ref.shippedSeqBuild t.flatten)) := by
  simp only [Summary.finalize, Summary.treeReduce_eq_fold]
  rw [toBaseSchema_fold_eq_shippedSeq t.flatten hd]

/-- Computational check confirming exact base-schema agreement with `Ref.shippedSeqBuild`
    on the empty document list. -/
theorem toBaseSchema_fold_eq_shippedSeq_empty :
    (Summary.fold []).toBaseSchema = Ref.shippedNodeToSchema (Ref.shippedSeqBuild []) :=
  toBaseSchema_fold_eq_shippedSeq [] (by simp)

end Genson
