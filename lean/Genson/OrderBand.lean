/-!
# `Genson.OrderBand`: Left-Regular Bands, Canonical Sorted Sets, and Tree Reduction

Reusable algebraic primitives (zero `sorry`, core Lean 4 only):
1. `mergeKeys`: first-seen deduplicated union forming a **left-regular band with identity**
   (`[]`, associative, idempotent, `(a ∪ₗ b) ∪ₗ a = a ∪ₗ b`, non-commutative).
2. `SortedLT` & `reqInter`: canonical strictly sorted `List String` forming a
   **bounded semilattice** (commutative, associative, idempotent, absorbing `[]`).
3. `dedupFirst` & `dedupFirstBy`: exact invariance under ANY left-regular band fold.
4. `BinTree`: arbitrary binary partition/reduction tree equivalence to left fold for any
   monoid, plus exact merge count identity (`merges = leaves - 1`).
-/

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
  have : x ∉ a := by simpa using hy.2
  exact this hx

theorem mergeKeys_assoc {α : Type} [DecidableEq α] (a b c : List α) :
    mergeKeys (mergeKeys a b) c = mergeKeys a (mergeKeys b c) := by
  simp only [mergeKeys, List.append_assoc, List.filter_append, List.filter_filter]
  congr 1
  congr 1
  apply List.filter_congr
  intro x _
  by_cases ha : x ∈ a <;> by_cases hb : x ∈ b <;> simp [ha, hb]

theorem mergeKeys_idem {α : Type} [DecidableEq α] (a : List α) :
    mergeKeys a a = a := by
  unfold mergeKeys
  have h : a.filter (fun x => !a.contains x) = [] := by
    rw [List.filter_eq_nil_iff]
    intro x hx
    simp [hx]
  rw [h, List.append_nil]

theorem mergeKeys_left_regular {α : Type} [DecidableEq α] (a b : List α) :
    mergeKeys (mergeKeys a b) a = mergeKeys a b := by
  unfold mergeKeys
  have h : a.filter (fun x => !(a ++ b.filter (fun y => !a.contains y)).contains x) = [] := by
    rw [List.filter_eq_nil_iff]
    intro x hx
    simp [hx]
  rw [h, List.append_nil]

theorem mergeKeys_not_comm : mergeKeys ["a"] ["b"] ≠ mergeKeys ["b"] ["a"] := by
  decide

/-! ## 2. Canonical strictly sorted `String` lists (`SortedLT`) -/

/-- Strict lexicographic order on `String` via its character list `Char.val.toNat`. -/
def strLtList : List Char → List Char → Prop
  | [], _ :: _ => True
  | a :: as, b :: bs => a.val.toNat < b.val.toNat ∨ (a = b ∧ strLtList as bs)
  | _, [] => False

instance decStrLtList : (a b : List Char) → Decidable (strLtList a b)
  | [], _ :: _ => isTrue trivial
  | [], [] => isFalse (fun h => h)
  | _ :: _, [] => isFalse (fun h => h)
  | a :: as, b :: bs =>
      letI := decStrLtList as bs
      inferInstanceAs (Decidable (a.val.toNat < b.val.toNat ∨ (a = b ∧ strLtList as bs)))

def strLt (a b : String) : Prop := strLtList a.toList b.toList

instance (a b : String) : Decidable (strLt a b) :=
  decStrLtList a.toList b.toList

def strLtB (a b : String) : Bool := decide (strLt a b)

theorem strLtList_irrefl : ∀ (a : List Char), ¬ strLtList a a
  | [] => fun h => h
  | a :: as => by
      rintro (hlt | ⟨_, hrec⟩)
      · exact Nat.lt_irrefl a.val.toNat hlt
      · exact strLtList_irrefl as hrec

theorem strLtList_trans : ∀ {a b c : List Char},
    strLtList a b → strLtList b c → strLtList a c
  | [], _ :: _, _ :: _, _, _ => trivial
  | _ :: _, [], _, h1, _ => h1.elim
  | _, _ :: _, [], _, h2 => h2.elim
  | a :: as, b :: bs, c :: cs, h1, h2 => by
      rcases h1 with hlt1 | ⟨heq1, hrec1⟩
      · rcases h2 with hlt2 | ⟨heq2, _⟩
        · exact Or.inl (Nat.lt_trans hlt1 hlt2)
        · subst heq2; exact Or.inl hlt1
      · subst heq1
        rcases h2 with hlt2 | ⟨heq2, hrec2⟩
        · exact Or.inl hlt2
        · subst heq2; exact Or.inr ⟨rfl, strLtList_trans hrec1 hrec2⟩

theorem strLtList_trichotomy : ∀ (a b : List Char),
    strLtList a b ∨ a = b ∨ strLtList b a
  | [], [] => Or.inr (Or.inl rfl)
  | [], _ :: _ => Or.inl trivial
  | _ :: _, [] => Or.inr (Or.inr trivial)
  | a :: as, b :: bs => by
      by_cases h1 : a.val.toNat < b.val.toNat
      · exact Or.inl (Or.inl h1)
      · by_cases h2 : b.val.toNat < a.val.toNat
        · exact Or.inr (Or.inr (Or.inl h2))
        · have hab : a = b := by
            have hnat : a.val.toNat = b.val.toNat :=
              Nat.le_antisymm (Nat.le_of_not_lt h2) (Nat.le_of_not_lt h1)
            have hv : a.val = b.val := by
              cases ha : a.val; cases hb : b.val
              simp only [ha, hb] at hnat
              congr
              exact BitVec.eq_of_toNat_eq hnat
            exact Char.ext hv
          subst hab
          rcases strLtList_trichotomy as bs with h | h | h
          · exact Or.inl (Or.inr ⟨rfl, h⟩)
          · subst h; exact Or.inr (Or.inl rfl)
          · exact Or.inr (Or.inr (Or.inr ⟨rfl, h⟩))

theorem strLt_irrefl (a : String) : ¬ strLt a a :=
  strLtList_irrefl a.toList

theorem strLt_trans {a b c : String} (h1 : strLt a b) (h2 : strLt b c) : strLt a c :=
  strLtList_trans h1 h2

theorem strLt_trichotomy (a b : String) : strLt a b ∨ a = b ∨ strLt b a := by
  rcases strLtList_trichotomy a.toList b.toList with h | h | h
  · exact Or.inl h
  · exact Or.inr (Or.inl (String.toList_injective h))
  · exact Or.inr (Or.inr h)

/-- Strictly ascending `String` list under `strLt`. -/
def SortedLT : List String → Prop
  | [] => True
  | [_] => True
  | a :: b :: rest => strLt a b ∧ SortedLT (b :: rest)

theorem SortedLT.tail {a : String} {xs : List String} (h : SortedLT (a :: xs)) : SortedLT xs := by
  cases xs with
  | nil => trivial
  | cons b rest => exact h.2

theorem SortedLT.lt_of_mem {a : String} {xs : List String} (h : SortedLT (a :: xs)) :
    ∀ y ∈ xs, strLt a y := by
  induction xs generalizing a with
  | nil => intro y hy; cases hy
  | cons b rest ih =>
      intro y hy
      rcases List.mem_cons.mp hy with rfl | hy'
      · exact h.1
      · exact strLt_trans h.1 (ih h.2 y hy')

theorem SortedLT.nodup {xs : List String} (h : SortedLT xs) : xs.Nodup := by
  induction xs with
  | nil => exact List.nodup_nil
  | cons a rest ih =>
      refine List.nodup_cons.mpr ⟨?_, ih h.tail⟩
      intro ha
      exact strLt_irrefl a (h.lt_of_mem a ha)

theorem SortedLT.ext {a b : List String} (ha : SortedLT a) (hb : SortedLT b)
    (hmem : ∀ x, x ∈ a ↔ x ∈ b) : a = b := by
  induction a generalizing b with
  | nil =>
      cases b with
      | nil => rfl
      | cons y ys =>
          have : y ∈ ([] : List String) := (hmem y).mpr (by simp)
          cases this
  | cons x xs ih =>
      cases b with
      | nil =>
          have : x ∈ ([] : List String) := (hmem x).mp (by simp)
          cases this
      | cons y ys =>
          have hx : x ∈ y :: ys := (hmem x).mp (by simp)
          have hy : y ∈ x :: xs := (hmem y).mpr (by simp)
          have hxy : x = y := by
            rcases List.mem_cons.mp hx with h1 | h1
            · exact h1
            · rcases List.mem_cons.mp hy with h2 | h2
              · exact h2.symm
              · exact (strLt_irrefl x (strLt_trans (ha.lt_of_mem y h2) (hb.lt_of_mem x h1))).elim
          subst hxy
          congr 1
          apply ih ha.tail hb.tail
          intro z
          constructor
          · intro hz
            have hz' : z ∈ x :: ys := (hmem z).mp (List.mem_cons_of_mem x hz)
            rcases List.mem_cons.mp hz' with rfl | hzy
            · exact (strLt_irrefl z (ha.lt_of_mem z hz)).elim
            · exact hzy
          · intro hz
            have hz' : z ∈ x :: xs := (hmem z).mpr (List.mem_cons_of_mem x hz)
            rcases List.mem_cons.mp hz' with rfl | hzx
            · exact (strLt_irrefl z (hb.lt_of_mem z hz)).elim
            · exact hzx

theorem SortedLT.filter {p : String → Bool} {xs : List String} (h : SortedLT xs) :
    SortedLT (xs.filter p) := by
  induction xs with
  | nil => trivial
  | cons a rest ih =>
      simp only [List.filter_cons]
      split
      · cases hrest : rest.filter p with
        | nil => trivial
        | cons b bs =>
            refine ⟨?_, ?_⟩
            · have hb : b ∈ rest := by
                have : b ∈ rest.filter p := by rw [hrest]; simp
                exact (List.mem_filter.mp this).1
              exact h.lt_of_mem b hb
            · have h' := ih h.tail
              rw [hrest] at h'
              exact h'
      · exact ih h.tail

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
  | nil => trivial
  | cons a as ih =>
      unfold insertSorted
      split
      · rename_i hxa; exact ⟨hxa, h⟩
      · split
        · exact h
        · rename_i hnotlt hne
          have hax : strLt a x := by
            rcases strLt_trichotomy x a with h1 | h1 | h1
            · exact absurd h1 hnotlt
            · exact absurd h1 hne
            · exact h1
          have hrec := ih h.tail
          cases hins : insertSorted x as with
          | nil =>
              have : x ∈ insertSorted x as := (mem_insertSorted x x as).mpr (Or.inl rfl)
              rw [hins] at this; cases this
          | cons b bs =>
              rw [hins] at hrec
              refine ⟨?_, hrec⟩
              have hb : b ∈ insertSorted x as := by rw [hins]; simp
              rcases (mem_insertSorted x b as).mp hb with rfl | hbas
              · exact hax
              · exact h.lt_of_mem b hbas

/-- Canonical sort + dedup for `required` sets. -/
def sortStrings (xs : List String) : List String :=
  xs.foldr insertSorted []

theorem sortedLT_sortStrings (xs : List String) : SortedLT (sortStrings xs) := by
  induction xs with
  | nil => trivial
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

/-- Any left-regular band absorbs an element whose summary is already in the accumulator's
    left fold (`acc = ... ⊕ y ⊕ ...` implies `acc ⊕ y = acc`). -/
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
        have hk : key x ∈ seen := by
          simpa [List.contains_iff_mem] using hmem
        obtain ⟨a, ha_key, ha_abs⟩ := hseen (key x) hk
        have hfx : f x = f a := hkey x a ha_key.symm
        rw [hfx, ha_abs]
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

/-- For any monoid `(β, e, op)`, any binary partition/reduction tree computes the exact same
    value as the left fold over its flattened document sequence. -/
theorem reduce_eq_foldl {α β : Type} (e : β) (op : β → β → β)
    (he_left : ∀ a, op e a = a)
    (he_right : ∀ a, op a e = a)
    (hassoc : ∀ a b c, op (op a b) c = op a (op b c))
    (f : α → β) (t : BinTree α) :
    t.reduce e op f = (t.flatten.map f).foldl op e := by
  have hshift : ∀ (xs : List β) (acc : β), xs.foldl op acc = op acc (xs.foldl op e) := by
    intro xs
    induction xs with
    | nil => intro acc; simp [he_right]
    | cons x xs ih =>
        intro acc
        simp only [List.foldl_cons]
        rw [ih (op acc x), ih (op e x), he_left, hassoc]
  induction t with
  | empty => rfl
  | leaf x => simp [reduce, flatten, he_left]
  | node l r ihl ihr =>
      simp only [reduce, flatten, List.map_append, List.foldl_append]
      rw [ihl, ihr, hshift (List.map f r.flatten) (List.foldl op e (List.map f l.flatten))]

/-- Every non-empty binary reduction tree with no empty subtrees performs exactly
    `leafCount - 1` merge operations regardless of tree shape. -/
theorem mergeCount_add_one_eq_leafCount {α : Type} (t : BinTree α) (hne : t.noEmpty) :
    t.mergeCount + 1 = t.leafCount := by
  induction t with
  | empty => cases hne
  | leaf _ => rfl
  | node l r ihl ihr =>
      have hl := ihl hne.1
      have hr := ihr hne.2
      simp only [mergeCount, leafCount]
      omega

theorem leafCount_eq_flatten_length {α : Type} (t : BinTree α) :
    t.leafCount = t.flatten.length := by
  induction t with
  | empty => rfl
  | leaf _ => rfl
  | node l r ihl ihr =>
      simp [leafCount, flatten, List.length_append, ihl, ihr]

end BinTree

end Genson
