module

public import Mathlib.Algebra.Group.Defs
public import Mathlib.Algebra.BigOperators.Group.List.Basic
public import Mathlib.Data.List.Pairwise
public import Mathlib.Data.List.Sort
public import Mathlib.Data.String.Basic

/-!
# `Genson.OrderBand`: Left-Regular Bands, Canonical Sorted Sets, and Tree Reduction

Reusable algebraic primitives built on Mathlib `v4.37.1` (zero `sorry`, zero custom axioms):
1. `mergeKeys`: first-seen deduplicated union forming a **left-regular band with identity**
   (`[]`, associative, idempotent, `(a ∪ₗ b) ∪ₗ a = a ∪ₗ b`, non-commutative).
2. `strLt` & `SortedLT`: thin aliases over Mathlib's `LinearOrder String` (`<`) and
   `List.Pairwise (· < ·)` forming a **bounded meet-semilattice** under `reqInter`.
3. `dedupFirst` & `dedupFirstBy`: exact invariance under ANY left-regular band fold.
4. `BinTree`: arbitrary binary partition/reduction tree equivalence to Mathlib `List.prod`
   for any `Monoid` (plus the raw `(e, op)` corollary) and exact merge count (`leafCount - 1`).
-/

@[expose] public section

namespace Genson

/-! ## 1. Left-regular band on first-seen key lists -/

def mergeKeys {α : Type} [DecidableEq α] (a b : List α) : List α :=
  a ++ b.filter (fun x => !a.contains x)

@[simp] theorem mergeKeys_nil_left {α : Type} [DecidableEq α] (b : List α) :
    mergeKeys [] b = b := by
  simp [mergeKeys]

@[simp] theorem mergeKeys_nil_right {α : Type} [DecidableEq α] (a : List α) :
    mergeKeys a [] = a := by
  simp [mergeKeys]

theorem mem_mergeKeys {α : Type} [DecidableEq α] (a b : List α) (x : α) :
    x ∈ mergeKeys a b ↔ x ∈ a ∨ x ∈ b := by
  simp only [mergeKeys, List.mem_append, List.mem_filter, Bool.not_eq_true']
  constructor
  · rintro (h | ⟨h, _⟩)
    · exact Or.inl h
    · exact Or.inr h
  · rintro (h | h)
    · exact Or.inl h
    · by_cases hx : x ∈ a
      · exact Or.inl hx
      · exact Or.inr ⟨h, by simp [hx]⟩

theorem mem_mergeKeys_comm {α : Type} [DecidableEq α] (a b : List α) (x : α) :
    x ∈ mergeKeys a b ↔ x ∈ mergeKeys b a := by
  rw [mem_mergeKeys, mem_mergeKeys, Or.comm]

theorem nodup_mergeKeys {α : Type} [DecidableEq α] {a b : List α}
    (ha : a.Nodup) (hb : b.Nodup) : (mergeKeys a b).Nodup := by
  unfold mergeKeys
  rw [List.nodup_append]
  refine ⟨ha, hb.filter _, ?_⟩
  intro x hx y hy hxy
  subst hxy
  simp only [List.mem_filter, Bool.not_eq_true'] at hy
  exact (by simpa using hy.2 : x ∉ a) hx

theorem mergeKeys_assoc {α : Type} [DecidableEq α] (a b c : List α) :
    mergeKeys (mergeKeys a b) c = mergeKeys a (mergeKeys b c) := by
  simp only [mergeKeys, List.append_assoc, List.filter_append, List.filter_filter]
  congr 2
  apply List.filter_congr
  intro x _
  by_cases ha : x ∈ a <;> by_cases hb : x ∈ b <;> simp [ha, hb]

theorem mergeKeys_idem {α : Type} [DecidableEq α] (a : List α) :
    mergeKeys a a = a := by
  simp [mergeKeys, List.filter_eq_nil_iff]

theorem mergeKeys_left_regular {α : Type} [DecidableEq α] (a b : List α) :
    mergeKeys (mergeKeys a b) a = mergeKeys a b := by
  simp [mergeKeys, List.filter_eq_nil_iff]
  intro _ h hn; exact absurd h hn

theorem mergeKeys_not_comm : mergeKeys ["a"] ["b"] ≠ mergeKeys ["b"] ["a"] := by
  decide

/-! ## 2. Canonical strictly sorted `String` lists via Mathlib `LinearOrder String` & `List.Pairwise` -/

/-- Strict lexicographic order on `String` via `List Char` (kernel-decidable, and
    equivalent to Mathlib's `String.<` via `String.lt_iff_toList_lt`). -/
abbrev strLt (a b : String) : Prop := a.toList < b.toList

theorem strLt_iff_lt (a b : String) : strLt a b ↔ a < b :=
  String.lt_iff_toList_lt.symm

def strLtB (a b : String) : Bool := decide (strLt a b)

theorem strLt_irrefl (a : String) : ¬ strLt a a := lt_irrefl a.toList

theorem strLt_trans {a b c : String} (h1 : strLt a b) (h2 : strLt b c) : strLt a c :=
  lt_trans h1 h2

theorem strLt_trichotomy (a b : String) : strLt a b ∨ a = b ∨ strLt b a := by
  rcases lt_trichotomy a.toList b.toList with h | h | h
  · exact Or.inl h
  · exact Or.inr (Or.inl (String.toList_injective h))
  · exact Or.inr (Or.inr h)

/-- Strictly ascending `String` list under `strLt`, reusing Mathlib's `List.Pairwise`. -/
abbrev SortedLT (xs : List String) : Prop := xs.Pairwise strLt

theorem SortedLT.tail {a : String} {xs : List String} (h : SortedLT (a :: xs)) : SortedLT xs :=
  List.Pairwise.of_cons h

theorem SortedLT.lt_of_mem {a : String} {xs : List String} (h : SortedLT (a :: xs)) :
    ∀ y ∈ xs, strLt a y :=
  fun _ hy => List.rel_of_pairwise_cons h hy

theorem SortedLT.nodup {xs : List String} (h : SortedLT xs) : xs.Nodup :=
  h.imp (fun {a b} hlt heq => by subst heq; exact lt_irrefl a.toList hlt)

theorem SortedLT.ext {a b : List String} (ha : SortedLT a) (hb : SortedLT b)
    (hmem : ∀ x, x ∈ a ↔ x ∈ b) : a = b :=
  List.Perm.eq_of_pairwise' ha hb ((List.perm_ext_iff_of_nodup ha.nodup hb.nodup).mpr hmem)

theorem SortedLT.filter {p : String → Bool} {xs : List String} (h : SortedLT xs) :
    SortedLT (xs.filter p) :=
  List.Pairwise.filter p h

/-- Insert into a strictly sorted deduplicated list. -/
def insertSorted (x : String) : List String → List String
  | [] => [x]
  | a :: as =>
      if strLt x a then x :: a :: as
      else if x = a then a :: as
      else a :: insertSorted x as

theorem mem_insertSorted (x y : String) (xs : List String) :
    y ∈ insertSorted x xs ↔ y = x ∨ y ∈ xs := by
  induction xs with
  | nil => simp [insertSorted]
  | cons a as ih =>
      unfold insertSorted
      split
      · simp
      · split
        · rename_i hxa; subst hxa; simp
        · simp [ih, or_left_comm]

theorem sortedLT_insertSorted (x : String) {xs : List String} (h : SortedLT xs) :
    SortedLT (insertSorted x xs) := by
  induction xs with
  | nil => simp [insertSorted]
  | cons a as ih =>
      unfold insertSorted
      split
      · rename_i hxa
        refine List.Pairwise.cons (fun y hy => ?_) h
        rcases List.mem_cons.mp hy with rfl | hy'
        · exact hxa
        · exact lt_trans hxa (List.rel_of_pairwise_cons h hy')
      · split
        · exact h
        · rename_i hnotlt hne
          have hax : strLt a x :=
            (strLt_trichotomy x a).elim (fun h1 => absurd h1 hnotlt)
              (fun h1 => h1.elim (fun h2 => absurd h2 hne) id)
          refine List.Pairwise.cons (fun y hy => ?_) (ih h.tail)
          rcases (mem_insertSorted x y as).mp hy with rfl | hy'
          · exact hax
          · exact List.rel_of_pairwise_cons h hy'

/-- Canonical sort + dedup for `required` sets. -/
def sortStrings (xs : List String) : List String :=
  xs.foldr insertSorted []

theorem sortedLT_sortStrings (xs : List String) : SortedLT (sortStrings xs) := by
  induction xs with
  | nil => simp [sortStrings]
  | cons a as ih => exact sortedLT_insertSorted a ih

theorem mem_sortStrings (xs : List String) (x : String) :
    x ∈ sortStrings xs ↔ x ∈ xs := by
  induction xs with
  | nil => simp [sortStrings]
  | cons a as ih =>
      change x ∈ insertSorted a (sortStrings as) ↔ x ∈ a :: as
      rw [mem_insertSorted, ih]
      simp

/-- Intersection on `SortedLT` string lists (preserves canonical order). -/
def reqInter (a b : List String) : List String :=
  a.filter (fun k => b.contains k)

@[simp] theorem reqInter_nil_left (b : List String) : reqInter [] b = [] := rfl
@[simp] theorem reqInter_nil_right (a : List String) : reqInter a [] = [] := by
  simp [reqInter]

theorem mem_reqInter (a b : List String) (x : String) :
    x ∈ reqInter a b ↔ x ∈ a ∧ x ∈ b := by
  simp [reqInter, List.mem_filter]

theorem sortedLT_reqInter {a b : List String} (ha : SortedLT a) (_hb : SortedLT b) :
    SortedLT (reqInter a b) :=
  ha.filter

theorem reqInter_comm {a b : List String} (ha : SortedLT a) (hb : SortedLT b) :
    reqInter a b = reqInter b a :=
  SortedLT.ext (sortedLT_reqInter ha hb) (sortedLT_reqInter hb ha) (fun x => by
    rw [mem_reqInter, mem_reqInter, And.comm])

theorem reqInter_assoc {a b c : List String}
    (ha : SortedLT a) (hb : SortedLT b) (hc : SortedLT c) :
    reqInter (reqInter a b) c = reqInter a (reqInter b c) :=
  SortedLT.ext
    (sortedLT_reqInter (sortedLT_reqInter ha hb) hc)
    (sortedLT_reqInter ha (sortedLT_reqInter hb hc))
    (fun x => by simp [mem_reqInter, and_assoc])

theorem reqInter_idem {a : List String} (ha : SortedLT a) :
    reqInter a a = a :=
  SortedLT.ext (sortedLT_reqInter ha ha) ha (fun x => by simp [mem_reqInter])

/-! ## 3. First-occurrence deduplication preserves any left-regular band fold -/

/-- Keep the first occurrence of each distinct key (in order of first appearance). -/
def dedupFirstByAux {α β : Type} [DecidableEq β] (key : α → β) : List β → List α → List α
  | _, [] => []
  | seen, x :: xs =>
      let k := key x
      if seen.contains k then dedupFirstByAux key seen xs
      else x :: dedupFirstByAux key (k :: seen) xs

def dedupFirstBy {α β : Type} [DecidableEq β] (key : α → β) (xs : List α) : List α :=
  dedupFirstByAux key [] xs

def dedupFirst {α : Type} [DecidableEq α] (xs : List α) : List α :=
  dedupFirstBy id xs

theorem band_absorb_of_eq {M : Type} (op : M → M → M)
    (hassoc : ∀ a b c, op (op a b) c = op a (op b c))
    (hlr : ∀ a b, op (op a b) a = op a b)
    (b y : M) (hb : op b y = b) :
    ∀ (zs : List M), op (zs.foldl op b) y = zs.foldl op b := by
  intro zs
  induction zs generalizing b with
  | nil => exact hb
  | cons z zs ih =>
      simp only [List.foldl_cons]
      apply ih
      calc op (op b z) y
          = op (op (op b z) b) y := by rw [hlr]
        _ = op (op b z) (op b y) := by rw [hassoc]
        _ = op (op b z) b := by rw [hb]
        _ = op b z := by rw [hlr]

theorem band_absorb_mem {M : Type} (op : M → M → M)
    (hassoc : ∀ a b c, op (op a b) c = op a (op b c))
    (hidem : ∀ a, op a a = a)
    (hlr : ∀ a b, op (op a b) a = op a b)
    (init : M) (xs : List M) (y : M) (hy : y ∈ xs) :
    op (xs.foldl op init) y = xs.foldl op init := by
  induction xs generalizing init with
  | nil => cases hy
  | cons x xs ih =>
      simp only [List.foldl_cons]
      rcases List.mem_cons.mp hy with rfl | hmem
      · exact band_absorb_of_eq op hassoc hlr (op init y) y (by rw [hassoc, hidem]) xs
      · exact ih (op init x) hmem

theorem dedupFirstByAux_preserves_band_fold {α β M : Type} [DecidableEq β]
    (op : M → M → M)
    (hassoc : ∀ a b c, op (op a b) c = op a (op b c))
    (hidem : ∀ a, op a a = a)
    (hlr : ∀ a b, op (op a b) a = op a b)
    (key : α → β) (f : α → M)
    (hkey : ∀ x y, key x = key y → f x = f y)
    (seen : List β) (xs : List α) (acc : M)
    (hseen : ∀ k ∈ seen, ∃ a, key a = k ∧ op acc (f a) = acc) :
    ((dedupFirstByAux key seen xs).map f).foldl op acc = (xs.map f).foldl op acc := by
  induction xs generalizing seen acc with
  | nil => rfl
  | cons x xs ih =>
      simp only [dedupFirstByAux, List.map_cons, List.foldl_cons]
      by_cases hmem : seen.contains (key x)
      · simp only [hmem, ↓reduceIte]
        obtain ⟨a, ha_key, ha_abs⟩ := hseen (key x) (by simpa [List.contains_iff_mem] using hmem)
        rw [hkey x a ha_key.symm, ha_abs]
        exact ih seen acc hseen
      · simp only [hmem, Bool.false_eq_true, ↓reduceIte, List.map_cons, List.foldl_cons]
        apply ih (key x :: seen) (op acc (f x))
        intro k hk
        rcases List.mem_cons.mp hk with rfl | hk'
        · exact ⟨x, rfl, by rw [hassoc, hidem]⟩
        · obtain ⟨a, ha_key, ha_abs⟩ := hseen k hk'
          refine ⟨a, ha_key, ?_⟩
          calc op (op acc (f x)) (f a)
              = op (op (op acc (f x)) acc) (f a) := by rw [hlr]
            _ = op (op acc (f x)) (op acc (f a)) := by rw [hassoc]
            _ = op (op acc (f x)) acc := by rw [ha_abs]
            _ = op acc (f x) := by rw [hlr]

theorem dedupFirstBy_preserves_band_fold {α β M : Type} [DecidableEq β]
    (e : M) (op : M → M → M)
    (hassoc : ∀ a b c, op (op a b) c = op a (op b c))
    (hidem : ∀ a, op a a = a)
    (hlr : ∀ a b, op (op a b) a = op a b)
    (key : α → β) (f : α → M)
    (hkey : ∀ x y, key x = key y → f x = f y)
    (xs : List α) :
    ((dedupFirstBy key xs).map f).foldl op e = (xs.map f).foldl op e :=
  dedupFirstByAux_preserves_band_fold op hassoc hidem hlr key f hkey [] xs e (by intro _ h; cases h)

theorem dedupFirst_preserves_band_fold {α M : Type} [DecidableEq α]
    (e : M) (op : M → M → M)
    (hassoc : ∀ a b c, op (op a b) c = op a (op b c))
    (hidem : ∀ a, op a a = a)
    (hlr : ∀ a b, op (op a b) a = op a b)
    (f : α → M) (xs : List α) :
    ((dedupFirst xs).map f).foldl op e = (xs.map f).foldl op e :=
  dedupFirstBy_preserves_band_fold e op hassoc hidem hlr id f (fun _ _ h => by subst h; rfl) xs

theorem dedupFirstByAux_length_le {α β : Type} [DecidableEq β]
    (key : α → β) (seen : List β) (xs : List α) :
    (dedupFirstByAux key seen xs).length ≤ xs.length := by
  induction xs generalizing seen with
  | nil => simp [dedupFirstByAux]
  | cons x xs ih =>
      simp only [dedupFirstByAux]
      split
      · exact Nat.le_trans (ih seen) (Nat.le_succ _)
      · exact Nat.succ_le_succ (ih (key x :: seen))

theorem dedupFirstBy_length_le {α β : Type} [DecidableEq β]
    (key : α → β) (xs : List α) :
    (dedupFirstBy key xs).length ≤ xs.length :=
  dedupFirstByAux_length_le key [] xs

/-! ## 4. Arbitrary binary partition/reduction trees -/

inductive BinTree (α : Type) where
  | empty
  | leaf (x : α)
  | node (l r : BinTree α)
  deriving DecidableEq, Repr

namespace BinTree

def flatten {α : Type} : BinTree α → List α
  | .empty => []
  | .leaf x => [x]
  | .node l r => flatten l ++ flatten r

def reduce {α β : Type} (e : β) (op : β → β → β) (f : α → β) : BinTree α → β
  | .empty => e
  | .leaf x => f x
  | .node l r => op (reduce e op f l) (reduce e op f r)

def leafCount {α : Type} : BinTree α → Nat
  | .empty => 0
  | .leaf _ => 1
  | .node l r => leafCount l + leafCount r

def mergeCount {α : Type} : BinTree α → Nat
  | .empty => 0
  | .leaf _ => 0
  | .node l r => 1 + mergeCount l + mergeCount r

def noEmpty {α : Type} : BinTree α → Prop
  | .empty => False
  | .leaf _ => True
  | .node l r => noEmpty l ∧ noEmpty r

/-- Mathlib `Monoid` form: any binary reduction tree computes `(t.flatten.map f).prod`. -/
theorem reduce_eq_prod {α M : Type} [Monoid M] (f : α → M) (t : BinTree α) :
    t.reduce 1 (· * ·) f = (t.flatten.map f).prod := by
  induction t with
  | empty => simp [reduce, flatten]
  | leaf x => simp [reduce, flatten]
  | node l r ihl ihr => simp [reduce, flatten, List.map_append, List.prod_append, ihl, ihr]

/-- Compatibility corollary for any explicit monoid `(β, e, op)`. -/
theorem reduce_eq_foldl {α β : Type} (e : β) (op : β → β → β)
    (he_left : ∀ a, op e a = a)
    (he_right : ∀ a, op a e = a)
    (hassoc : ∀ a b c, op (op a b) c = op a (op b c))
    (f : α → β) (t : BinTree α) :
    t.reduce e op f = (t.flatten.map f).foldl op e := by
  let _ : Monoid β :=
    { mul := op
      one := e
      mul_assoc := hassoc
      one_mul := he_left
      mul_one := he_right }
  have h1 : t.reduce e op f = (t.flatten.map f).prod := reduce_eq_prod f t
  rw [h1, List.prod_eq_foldl]
  rfl

/-- Every non-empty binary reduction tree with no empty subtrees performs exact
    `leafCount - 1` merge operations regardless of tree shape. -/
theorem mergeCount_add_one_eq_leafCount {α : Type} (t : BinTree α) (hne : t.noEmpty) :
    t.mergeCount + 1 = t.leafCount := by
  induction t with
  | empty => cases hne
  | leaf _ => rfl
  | node l r ihl ihr =>
      have := ihl hne.1; have := ihr hne.2
      simp only [mergeCount, leafCount]; omega

theorem leafCount_eq_flatten_length {α : Type} (t : BinTree α) :
    t.leafCount = t.flatten.length := by
  induction t with
  | empty => rfl
  | leaf _ => rfl
  | node l r ihl ihr => simp [leafCount, flatten, List.length_append, ihl, ihr]

end BinTree

end Genson
