import Genson.Syntax
import Genson.OrderBand
import Genson.Algebra
import Genson.LowerBounds
import Genson.CostVocab

/-!
# `Genson.InPlaceMerge`: Refinement & Lower-Bound Proofs for In-Place Block Merge

Pure core Lean 4 formalization (zero `sorry`, zero `admit`, zero `native_decide`,
zero custom axioms; depends only on standard axioms `{propext, Classical.choice, Quot.sound}`).

Covers five machine-checked obligations against `research/genson-lean-foundation@69993b0`:

1. **Block-local fold + block merge exact refinement**:
   - `blockFoldMerge_eq_fold`: folding each block locally with `Summary.fold` and
     combining the block summaries left-to-right equals `Summary.fold blocks.flatten`.
   - `blockTreeMerge_eq_fold`: for any binary tree of blocks, folding each block locally
     and reducing block summaries via `BinTree.reduce` equals `Summary.fold t.flatten.flatten`.
   - `blockTreeMerge_nonempty_eq_fold`: non-empty tree variant with exact merge count
     `t.mergeCount + 1 = t.leafCount`.
   - `blockFoldMerge_preserves_baseSchema`, `blockFoldMerge_preserves_finalize`,
     `blockTreeMerge_preserves_baseSchema`, `blockTreeMerge_preserves_finalize`.

2. **Bitmask (`≤ 64` props) & epoch-stamped monotone `required` intersection refinement**:
   - `bitsetReqIntersect`: `Nat` bitmask intersection indexed by a duplicate-free property
     table `table : List String`. Proves `bitsetReqIntersect_testBit_iff`,
     `bitsetReqIntersect_eq_reqInter`, `bitsetReqIntersect_obj_eq_reqInter` (exact
     equivalence to `reqInter` even when incoming JSON objects contain duplicate keys),
     `maskOfKeys_dedupFirst_eq` (duplicate-key idempotence), and the 64-bit word bound
     `bitsetReqIntersect_fits_u64` whenever `table.length ≤ 64`.
   - `epochStep` / `epochFold`: monotone epoch counter `epoch : Nat`, `lastSeen : String → Nat`
     (no per-object clearing), fast-path skip when `seenReq == req.length`, retain entries
     with `lastSeen k == epoch` on miss. Proves `epochStep_req_eq_reqInter` (even with
     duplicate keys), `epochStep_obj_eq_reqInter`, `epochStep_preserves_valid`,
     `epochStep_preserves_sortedLT`, and the telescoping amortized eviction bound
     `total_req_evictions_le` (`≤ req₀.length` across any sequence of `n` objects).

3. **Per-block `KeyId` interning + cross-block injective remap refinement**:
   - `IndexedSummary` / `IndexedProps` indexed by `KeyId := Nat`.
   - `remapSummary` / `remapProps` and `decodeSummary` / `decodeProps`.
   - `remap_preserves_summary` (and `remap_preserves_props`): decoding remapped ids through
     a compatible target table yields the exact same `Summary` as decoding through the
     source table.
   - Injectivity genuinely used in `remapProps_hasKey_of_injective`,
     `remapProps_noDup_of_injective`, `remapSummary_combine_of_injective`, and
     `decodeSummary_combine_of_injective`.

4. **Constructor lower bound**:
   - `constructor_must_distinguish_key_sets`,
     `no_exact_constructor_factors_through_keyCard`, and
     `no_obs_exact_constructor_factors_through_keyCard`, derived directly from
     `Genson.LowerBounds.lb_cannot_compress_keys_to_cardinality`.

5. **Negative-control formal refutation (`S4a`)**:
   - `tracedBlockFold` / `tracedBlockFoldMerge` with exact refinement proofs
     `tracedBlockFold_result_eq` and `tracedBlockFoldMerge_result_eq`.
   - `per_row_tree_merge_more_work_than_block_fold`: concrete 4-document witness showing
     per-row leaf construction + balanced binary tree merge (`tracedTreeReduce`) produces
     the exact same `Summary` as block-local sequential fold (`tracedBlockFoldMerge`) while
     incurring strictly more `propInserts` (2 vs 1), strictly more `propLookups` (4 vs 3),
     strictly more `treeMerges` (3 vs 0), and strictly more `leafConstructions` (4 vs 1).
   - `per_row_tree_merge_more_work_than_dedup`: concrete 4-identical-document witness
     comparing `tracedTreeReduce` against `tracedDedupReduce`.
-/

namespace Genson.InPlaceMerge

open Genson
open Genson.Cost

/-! ## 1. Block-Local Fold + Block Merge Exact Refinement -/

/-- Fold each block locally with `Summary.fold`, then combine block summaries left-to-right. -/
def blockFoldMerge (blocks : List (List JVal)) : Summary :=
  (blocks.map Summary.fold).foldl Summary.combine .empty

/-- Fold each block in a binary tree locally with `Summary.fold`, then reduce via `BinTree.reduce`. -/
def blockTreeMerge (t : BinTree (List JVal)) : Summary :=
  t.reduce .empty Summary.combine Summary.fold

theorem blockFoldMerge_eq_fold (blocks : List (List JVal)) :
    blockFoldMerge blocks = Summary.fold blocks.flatten :=
  (Summary.fold_partition blocks).symm

theorem blockFoldMerge_wf (blocks : List (List JVal)) :
    (blockFoldMerge blocks).WF := by
  rw [blockFoldMerge_eq_fold]
  exact Summary.wf_fold blocks.flatten

private theorem wf_block_reduce_val (t : BinTree (List JVal)) :
    (t.reduce WFSummary.empty WFSummary.combine
      (fun b => (⟨Summary.fold b, Summary.wf_fold b⟩ : WFSummary))).1 =
    blockTreeMerge t := by
  induction t with
  | empty => rfl
  | leaf b => rfl
  | node l r ihl ihr =>
      simp only [BinTree.reduce, WFSummary.combine, blockTreeMerge] at ihl ihr ⊢
      rw [ihl, ihr]

private theorem wf_block_foldl_val (bs : List (List JVal)) (acc : WFSummary) :
    ((bs.map (fun b => (⟨Summary.fold b, Summary.wf_fold b⟩ : WFSummary))).foldl
      WFSummary.combine acc).1 =
    (bs.map Summary.fold).foldl Summary.combine acc.1 := by
  induction bs generalizing acc with
  | nil => rfl
  | cons b bs ih =>
      simp only [List.map_cons, List.foldl_cons]
      exact ih (WFSummary.combine acc ⟨Summary.fold b, Summary.wf_fold b⟩)

theorem blockTreeMerge_eq_fold (t : BinTree (List JVal)) :
    blockTreeMerge t = Summary.fold t.flatten.flatten := by
  have h := BinTree.reduce_eq_foldl WFSummary.empty WFSummary.combine
    WFSummary.combine_empty_left WFSummary.combine_empty_right WFSummary.combine_assoc
    (fun b => (⟨Summary.fold b, Summary.wf_fold b⟩ : WFSummary)) t
  have hval := congrArg Subtype.val h
  rw [wf_block_reduce_val, wf_block_foldl_val] at hval
  change blockTreeMerge t = blockFoldMerge t.flatten at hval
  rw [hval, blockFoldMerge_eq_fold]

theorem blockTreeMerge_nonempty_eq_fold (t : BinTree (List JVal)) (hne : t.noEmpty) :
    blockTreeMerge t = Summary.fold t.flatten.flatten ∧
    t.mergeCount + 1 = t.leafCount :=
  ⟨blockTreeMerge_eq_fold t, t.mergeCount_add_one_eq_leafCount hne⟩

theorem blockFoldMerge_preserves_baseSchema (blocks : List (List JVal)) :
    (blockFoldMerge blocks).toBaseSchema = (Summary.fold blocks.flatten).toBaseSchema := by
  rw [blockFoldMerge_eq_fold]

theorem blockFoldMerge_preserves_finalize (cfg : Config) (blocks : List (List JVal)) :
    Summary.finalize cfg (blockFoldMerge blocks) =
      Summary.finalize cfg (Summary.fold blocks.flatten) := by
  rw [blockFoldMerge_eq_fold]

theorem blockTreeMerge_preserves_baseSchema (t : BinTree (List JVal)) :
    (blockTreeMerge t).toBaseSchema = (Summary.fold t.flatten.flatten).toBaseSchema := by
  rw [blockTreeMerge_eq_fold]

theorem blockTreeMerge_preserves_finalize (cfg : Config) (t : BinTree (List JVal)) :
    Summary.finalize cfg (blockTreeMerge t) =
      Summary.finalize cfg (Summary.fold t.flatten.flatten) := by
  rw [blockTreeMerge_eq_fold]

/-! ## 2. Bitmask (`≤ 64` props) & Epoch-Stamped Monotone `required` Intersection -/

/-! ### 2A. Bitmask `required` intersection -/

/-- Index of the first occurrence of `k` in property table `table`, if present. -/
def findKeyIdx : List String → String → Option Nat
  | [], _ => none
  | x :: xs, k => if k == x then some 0 else (findKeyIdx xs k).map (· + 1)

theorem findKeyIdx_some_lt {table : List String} {k : String} {i : Nat}
    (h : findKeyIdx table k = some i) : i < table.length := by
  induction table generalizing i with
  | nil => simp [findKeyIdx] at h
  | cons x xs ih =>
      simp only [findKeyIdx] at h
      split at h
      · simp only [Option.some.injEq] at h
        subst h
        exact Nat.zero_lt_succ _
      · cases hf : findKeyIdx xs k with
        | none => simp [hf] at h
        | some j =>
            simp only [hf, Option.map_some, Option.some.injEq] at h
            subst h
            exact Nat.succ_lt_succ (ih hf)

theorem findKeyIdx_some_getElem {table : List String} {k : String} {i : Nat}
    (h : findKeyIdx table k = some i) :
    ∃ (hi : i < table.length), table[i]'hi = k := by
  induction table generalizing i with
  | nil => simp [findKeyIdx] at h
  | cons x xs ih =>
      simp only [findKeyIdx] at h
      split at h
      · rename_i heq
        simp only [Option.some.injEq] at h
        subst h
        refine ⟨Nat.zero_lt_succ _, ?_⟩
        simpa using (eq_of_beq heq).symm
      · cases hf : findKeyIdx xs k with
        | none => simp [hf] at h
        | some j =>
            simp only [hf, Option.map_some, Option.some.injEq] at h
            subst h
            obtain ⟨hj, hget⟩ := ih hf
            refine ⟨Nat.succ_lt_succ hj, ?_⟩
            simpa using hget

theorem findKeyIdx_none_iff_not_mem (table : List String) (k : String) :
    findKeyIdx table k = none ↔ k ∉ table := by
  induction table with
  | nil => simp [findKeyIdx]
  | cons x xs ih =>
      simp only [findKeyIdx]
      split
      · rename_i heq
        have hkx : k = x := eq_of_beq heq
        subst hkx
        simp
      · rename_i hne
        have hkx : k ≠ x := fun h => hne (by simp [h])
        cases hf : findKeyIdx xs k with
        | none =>
            have hnot : k ∉ xs := ih.mp hf
            simp [hkx, hnot]
        | some j =>
            have hmem : k ∈ xs := by
              obtain ⟨hj, hget⟩ := findKeyIdx_some_getElem hf
              rw [← hget]
              exact List.getElem_mem hj
            simp [hkx, hmem]

theorem findKeyIdx_isSome_iff_mem (table : List String) (k : String) :
    (findKeyIdx table k).isSome = true ↔ k ∈ table := by
  cases hf : findKeyIdx table k with
  | none =>
      simp only [Option.isSome_none, Bool.false_eq_true, false_iff]
      exact (findKeyIdx_none_iff_not_mem table k).mp hf
  | some i =>
      simp only [Option.isSome_some, true_iff]
      obtain ⟨hi, hget⟩ := findKeyIdx_some_getElem hf
      rw [← hget]
      exact List.getElem_mem hi

theorem findKeyIdx_getElem_of_nodup {table : List String} (hnd : table.Nodup)
    (i : Nat) (hi : i < table.length) :
    findKeyIdx table (table[i]'hi) = some i := by
  induction table generalizing i with
  | nil => cases hi
  | cons x xs ih =>
      rw [List.nodup_cons] at hnd
      cases i with
      | zero => simp [findKeyIdx]
      | succ j =>
          have hj : j < xs.length := Nat.lt_of_succ_lt_succ hi
          have hmem : xs[j]'hj ∈ xs := List.getElem_mem hj
          have hne : xs[j]'hj ≠ x := fun h => hnd.1 (h ▸ hmem)
          have hbeq : (xs[j]'hj == x) = false := beq_false_of_ne hne
          simp only [List.getElem_cons_succ, findKeyIdx, hbeq, Bool.false_eq_true, ↓reduceIte]
          rw [ih hnd.2 j hj]
          rfl

/-- Single-bit contribution of key `k` in property table `table`. -/
def keyBit (table : List String) (k : String) : Nat :=
  match findKeyIdx table k with
  | some i => 1 <<< i
  | none => 0

theorem testBit_keyBit (table : List String) (k : String) (i : Nat) :
    (keyBit table k).testBit i = (findKeyIdx table k == some i) := by
  unfold keyBit
  cases hf : findKeyIdx table k with
  | none => simp
  | some j =>
      simp only [Nat.shiftLeft_eq, Nat.one_mul, Nat.testBit_two_pow]
      by_cases hij : j = i
      · subst hij; simp
      · have : (some j == some i) = false := by
          cases h : (some j == some i)
          · rfl
          · exfalso; exact hij (Option.some.inj (eq_of_beq h))
        simp [this, hij]

theorem keyBit_lt_pow2 (table : List String) (k : String) :
    keyBit table k < 2 ^ table.length := by
  unfold keyBit
  cases hf : findKeyIdx table k with
  | none =>
      simp only
      exact Nat.two_pow_pos table.length
  | some i =>
      simp only
      have hi : i < table.length := findKeyIdx_some_lt hf
      rw [Nat.shiftLeft_eq, Nat.one_mul]
      exact Nat.pow_lt_pow_right (by decide) hi

private theorem or_lt_pow2 {a b n : Nat} (ha : a < 2 ^ n) (hb : b < 2 ^ n) :
    a ||| b < 2 ^ n := by
  induction n generalizing a b with
  | zero =>
      simp only [Nat.pow_zero] at ha hb ⊢
      have ha0 : a = 0 := by omega
      have hb0 : b = 0 := by omega
      subst ha0 hb0
      simp
  | succ n ih =>
      have ha_div : a / 2 < 2 ^ n := by
        rw [Nat.pow_succ] at ha
        omega
      have hb_div : b / 2 < 2 ^ n := by
        rw [Nat.pow_succ] at hb
        omega
      have hdiv_or : (a ||| b) / 2 = (a / 2) ||| (b / 2) := by
        apply Nat.eq_of_testBit_eq
        intro i
        rw [Nat.testBit_div_two, Nat.testBit_or, Nat.testBit_or,
            Nat.testBit_div_two, Nat.testBit_div_two]
      have hrec : (a ||| b) / 2 < 2 ^ n := by
        rw [hdiv_or]
        exact ih ha_div hb_div
      rw [Nat.pow_succ]
      omega

/-- Accumulate a `Nat` bitmask of all keys present in `ks` (duplicate keys are idempotent
    under bitwise OR). -/
def maskOfKeys (table : List String) (ks : List String) : Nat :=
  ks.foldl (fun m k => m ||| keyBit table k) 0

private theorem testBit_maskFold (table : List String) (ks : List String) (acc i : Nat) :
    (ks.foldl (fun m k => m ||| keyBit table k) acc).testBit i =
      (acc.testBit i || ks.any (fun k => findKeyIdx table k == some i)) := by
  induction ks generalizing acc with
  | nil => simp
  | cons k ks ih =>
      simp only [List.foldl_cons, List.any_cons]
      rw [ih (acc ||| keyBit table k), Nat.testBit_or, testBit_keyBit]
      cases acc.testBit i <;> cases (findKeyIdx table k == some i) <;>
        cases ks.any (fun k => findKeyIdx table k == some i) <;> rfl

theorem testBit_maskOfKeys (table : List String) (ks : List String) (i : Nat) :
    (maskOfKeys table ks).testBit i = ks.any (fun k => findKeyIdx table k == some i) := by
  unfold maskOfKeys
  rw [testBit_maskFold]
  simp

theorem testBit_maskOfKeys_getElem {table : List String} (hnd : table.Nodup)
    (ks : List String) (i : Nat) (hi : i < table.length) :
    (maskOfKeys table ks).testBit i = ks.contains (table[i]'hi) := by
  rw [testBit_maskOfKeys]
  apply Bool.eq_iff_iff.mpr
  simp only [List.any_eq_true, List.contains_iff_mem]
  constructor
  · rintro ⟨k, hk, heq⟩
    have hf : findKeyIdx table k = some i := eq_of_beq heq
    obtain ⟨hi', hget⟩ := findKeyIdx_some_getElem hf
    have : k = table[i]'hi := hget.symm
    subst this
    exact hk
  · intro hmem
    refine ⟨table[i]'hi, hmem, ?_⟩
    rw [findKeyIdx_getElem_of_nodup hnd i hi]
    simp

theorem maskOfKeys_lt_pow2 (table ks : List String) :
    maskOfKeys table ks < 2 ^ table.length := by
  have hfold : ∀ (ls : List String) (acc : Nat),
      acc < 2 ^ table.length →
      ls.foldl (fun m k => m ||| keyBit table k) acc < 2 ^ table.length := by
    intro ls
    induction ls with
    | nil => intro acc hacc; exact hacc
    | cons k ls ih =>
        intro acc hacc
        exact ih (acc ||| keyBit table k) (or_lt_pow2 hacc (keyBit_lt_pow2 table k))
  exact hfold ks 0 (Nat.two_pow_pos table.length)

/-- Bitwise OR duplicate-key idempotence: deduplicating `ks` yields the exact same bitmask. -/
theorem maskOfKeys_dedupFirst_eq (table ks : List String) :
    maskOfKeys table (dedupFirst ks) = maskOfKeys table ks := by
  have hmem : ∀ (seen xs : List String) (k : String),
      k ∈ dedupFirstByAux id seen xs ∨ k ∈ seen ↔ k ∈ xs ∨ k ∈ seen := by
    intro seen xs
    induction xs generalizing seen with
    | nil => intro k; simp [dedupFirstByAux]
    | cons x xs ih =>
        intro k
        simp only [dedupFirstByAux, id_eq]
        split
        · rename_i hseen
          have hx : x ∈ seen := by simpa [List.contains_iff_mem] using hseen
          rw [ih seen k]
          constructor
          · rintro (h | h)
            · exact Or.inl (List.mem_cons_of_mem x h)
            · exact Or.inr h
          · rintro (h | h)
            · rcases List.mem_cons.mp h with rfl | h'
              · exact Or.inr hx
              · exact Or.inl h'
            · exact Or.inr h
        · have hrec := ih (x :: seen) k
          simp only [List.mem_cons] at hrec ⊢
          constructor
          · rintro ((rfl | h) | h)
            · exact Or.inl (Or.inl rfl)
            · rcases hrec.mp (Or.inl h) with h1 | (rfl | h2)
              · exact Or.inl (Or.inr h1)
              · exact Or.inl (Or.inl rfl)
              · exact Or.inr h2
            · exact Or.inr h
          · rintro ((rfl | h) | h)
            · exact Or.inl (Or.inl rfl)
            · rcases hrec.mpr (Or.inl h) with h1 | (rfl | h2)
              · exact Or.inl (Or.inr h1)
              · exact Or.inl (Or.inl rfl)
              · exact Or.inr h2
            · exact Or.inr h
  apply Nat.eq_of_testBit_eq
  intro i
  rw [testBit_maskOfKeys, testBit_maskOfKeys]
  apply Bool.eq_iff_iff.mpr
  simp only [List.any_eq_true]
  constructor
  · rintro ⟨k, hk, heq⟩
    have hk' : k ∈ ks := by
      have := (hmem [] ks k).mp (Or.inl hk)
      simpa using this
    exact ⟨k, hk', heq⟩
  · rintro ⟨k, hk, heq⟩
    have hk' : k ∈ dedupFirst ks := by
      have := (hmem [] ks k).mpr (Or.inl hk)
      simpa [dedupFirst, dedupFirstBy] using this
    exact ⟨k, hk', heq⟩

/-- Bitmask intersection of a required-property mask with an incoming object's keys
    (possibly containing duplicate or unknown keys). -/
def bitsetReqIntersect (reqMask : Nat) (table : List String) (incomingKeys : List String) : Nat :=
  reqMask &&& maskOfKeys table incomingKeys

theorem bitsetReqIntersect_testBit_iff {table : List String} (hnd : table.Nodup)
    (reqMask : Nat) (incomingKeys : List String) (i : Nat) (hi : i < table.length) :
    (bitsetReqIntersect reqMask table incomingKeys).testBit i =
      (reqMask.testBit i && incomingKeys.contains (table[i]'hi)) := by
  unfold bitsetReqIntersect
  rw [Nat.testBit_and, testBit_maskOfKeys_getElem hnd incomingKeys i hi]

/-- Decode a bitmask back to a `List String` in the order of `req`. -/
def decodeMaskInOrder (table : List String) (mask : Nat) (req : List String) : List String :=
  req.filter (fun k =>
    match findKeyIdx table k with
    | some i => mask.testBit i
    | none => false)

/-- **Exact bitmask refinement:** decoding `bitsetReqIntersect` against any duplicate-free
    property table covering `req` equals `reqInter req incomingKeys`, even when
    `incomingKeys` contains duplicate keys or keys absent from `table`. -/
theorem bitsetReqIntersect_eq_reqInter {table req : List String}
    (hnd : table.Nodup) (hsub : ∀ k ∈ req, k ∈ table) (incomingKeys : List String) :
    decodeMaskInOrder table
      (bitsetReqIntersect (maskOfKeys table req) table incomingKeys) req =
      reqInter req incomingKeys := by
  unfold decodeMaskInOrder reqInter
  apply List.filter_congr
  intro k hk
  have hk_mem : k ∈ table := hsub k hk
  have hsome : (findKeyIdx table k).isSome = true := (findKeyIdx_isSome_iff_mem table k).mpr hk_mem
  cases hf : findKeyIdx table k with
  | none => simp [hf] at hsome
  | some i =>
      dsimp only
      obtain ⟨hi, hget⟩ := findKeyIdx_some_getElem hf
      have hreq_bit : (maskOfKeys table req).testBit i = true := by
        rw [testBit_maskOfKeys_getElem hnd req i hi, hget]
        simpa [List.contains_iff_mem] using hk
      rw [bitsetReqIntersect_testBit_iff hnd (maskOfKeys table req) incomingKeys i hi,
          hreq_bit, hget]
      simp

/-- Exact bitmask refinement for a raw `JFieldList` (duplicate keys handled identically to
    `sortStrings fields.keys` used in `Summary.ofVal`). -/
theorem bitsetReqIntersect_obj_eq_reqInter {table req : List String}
    (hnd : table.Nodup) (hsub : ∀ k ∈ req, k ∈ table) (fields : JFieldList) :
    decodeMaskInOrder table
      (bitsetReqIntersect (maskOfKeys table req) table fields.keys) req =
      reqInter req (sortStrings fields.keys) := by
  rw [bitsetReqIntersect_eq_reqInter hnd hsub fields.keys]
  unfold reqInter
  apply List.filter_congr
  intro k _
  apply Bool.eq_iff_iff.mpr
  simp [mem_sortStrings]

/-- Whenever the property table has at most 64 properties, `bitsetReqIntersect` fits in a
    single 64-bit word (`< 2 ^ 64`). -/
theorem bitsetReqIntersect_fits_u64 (table : List String) (hlen : table.length ≤ 64)
    (reqMask : Nat) (incomingKeys : List String) :
    bitsetReqIntersect reqMask table incomingKeys < 2 ^ 64 := by
  have hm : maskOfKeys table incomingKeys < 2 ^ 64 :=
    Nat.lt_of_lt_of_le (maskOfKeys_lt_pow2 table incomingKeys)
      (Nat.pow_le_pow_right (by decide) hlen)
  exact Nat.lt_of_le_of_lt Nat.and_le_right hm

/-! ### 2B. Epoch-stamped monotone `required` intersection -/

/-- State for epoch-stamped `required` intersection: monotone `epoch`, per-key `lastSeen`
    stamp table (never cleared between objects), and current `req` list. -/
structure EpochState where
  epoch : Nat
  lastSeen : String → Nat
  req : List String

/-- Validity invariant: `req` is duplicate-free and no key has a stamp ahead of `epoch`. -/
def EpochState.Valid (s : EpochState) : Prop :=
  s.req.Nodup ∧ ∀ k : String, s.lastSeen k ≤ s.epoch

/-- Initialize an `EpochState` from an initial required key list. -/
def EpochState.init (req₀ : List String) : EpochState :=
  { epoch := 0, lastSeen := fun _ => 0, req := req₀ }

theorem EpochState.init_valid {req₀ : List String} (hnd : req₀.Nodup) :
    (EpochState.init req₀).Valid :=
  ⟨hnd, fun _ => Nat.le_refl 0⟩

/-- Stamp a single incoming key `k` at `newEpoch`, incrementing `seenReq` iff `k` has not
    yet been seen in `newEpoch` and `isReq k = true`. -/
def stampStep (newEpoch : Nat) (isReq : String → Bool)
    (st : (String → Nat) × Nat) (k : String) : (String → Nat) × Nat :=
  let (ls, seenReq) := st
  if ls k == newEpoch then (ls, seenReq)
  else
    let ls' := fun x => if x == k then newEpoch else ls x
    let seenReq' := if isReq k then seenReq + 1 else seenReq
    (ls', seenReq')

/-- Process one incoming JSON object's keys (possibly containing duplicates):
    increment `epoch`, stamp each key once, fast-path skip filtering when
    `seenReq == req.length`, otherwise retain entries with `lastSeen k == newEpoch`. -/
def epochStep (s : EpochState) (incomingKeys : List String) : EpochState :=
  let newEpoch := s.epoch + 1
  let isReq : String → Bool := fun k => s.req.contains k
  let (ls', seenReq) :=
    incomingKeys.foldl (fun acc k => stampStep newEpoch isReq acc k) (s.lastSeen, 0)
  let req' :=
    if seenReq == s.req.length then s.req
    else s.req.filter (fun k => ls' k == newEpoch)
  { epoch := newEpoch, lastSeen := ls', req := req' }

private theorem filter_append_singleton_length {req seen : List String} {k : String}
    (hnd : req.Nodup) (hk_not : k ∉ seen) :
    (req.filter (fun x => (seen ++ [k]).contains x)).length =
      (req.filter (fun x => seen.contains x)).length + (if req.contains k then 1 else 0) := by
  induction req with
  | nil => simp
  | cons a as ih =>
      rw [List.nodup_cons] at hnd
      have hsub := ih hnd.2
      simp only [List.filter_cons, List.contains_cons]
      by_cases hak : k = a
      · subst hak
        have hnot_as : k ∉ as := hnd.1
        have hcont_as : as.contains k = false := by
          cases h : as.contains k
          · rfl
          · exfalso; exact hnot_as (by simpa [List.contains_iff_mem] using h)
        have hnot_seen_b : seen.contains k = false := by
          cases h : seen.contains k
          · rfl
          · exfalso; exact hk_not (by simpa [List.contains_iff_mem] using h)
        have hmem_app : (seen ++ [k]).contains k = true := by
          simp
        simp only [hmem_app, hnot_seen_b, Bool.false_eq_true, ↓reduceIte, beq_self_eq_true,
          Bool.true_or, List.length_cons]
        have : (as.filter (fun x => (seen ++ [k]).contains x)).length =
               (as.filter (fun x => seen.contains x)).length := by
          rw [hsub, hcont_as]
          simp
        omega
      · have hbeq : (k == a) = false := beq_false_of_ne hak
        have hcont_eq : (seen ++ [k]).contains a = seen.contains a := by
          apply Bool.eq_iff_iff.mpr
          simp [Ne.symm hak]
        simp only [hbeq, Bool.false_or, hcont_eq]
        cases ha : seen.contains a
        · simp only [Bool.false_eq_true, ↓reduceIte]
          exact hsub
        · simp only [↓reduceIte, List.length_cons]
          omega

private theorem stampFold_invariant (newEpoch : Nat) (req : List String)
    (hnd : req.Nodup)
    (keys seen : List String) (ls : String → Nat) (cnt : Nat)
    (hle : ∀ k, ls k ≤ newEpoch)
    (hiff : ∀ k, (ls k == newEpoch) = seen.contains k)
    (hcnt : cnt = (req.filter (fun k => seen.contains k)).length) :
    let (ls', cnt') :=
      keys.foldl (fun acc k => stampStep newEpoch (fun x => req.contains x) acc k) (ls, cnt)
    (∀ k, ls' k ≤ newEpoch) ∧
    (∀ k, (ls' k == newEpoch) = (seen ++ keys).contains k) ∧
    (cnt' = (req.filter (fun k => (seen ++ keys).contains k)).length) := by
  induction keys generalizing seen ls cnt with
  | nil =>
      simp only [List.foldl_nil, List.append_nil]
      exact ⟨hle, hiff, hcnt⟩
  | cons k ks ih =>
      simp only [List.foldl_cons, stampStep]
      by_cases hseen : (ls k == newEpoch) = true
      · simp only [hseen, ↓reduceIte]
        have hk_mem : k ∈ seen := by
          have := (hiff k).symm.trans hseen
          simpa [List.contains_iff_mem] using this
        have hcont_eq : ∀ x : String, (seen ++ [k]).contains x = seen.contains x := by
          intro x
          apply Bool.eq_iff_iff.mpr
          simp only [List.contains_iff_mem, List.mem_append, List.mem_singleton]
          constructor
          · rintro (h | rfl)
            · exact h
            · exact hk_mem
          · intro h; exact Or.inl h
        have hstep := ih (seen ++ [k]) ls cnt hle
          (fun x => by rw [hiff x, hcont_eq x])
          (by rw [hcnt]; congr 1; apply List.filter_congr; intro x _; rw [hcont_eq x])
        have hassoc : (seen ++ [k]) ++ ks = seen ++ (k :: ks) := by simp
        rw [hassoc] at hstep
        exact hstep
      · have hseen_false : (ls k == newEpoch) = false := by
          cases h : (ls k == newEpoch)
          · rfl
          · exact absurd h hseen
        simp only [hseen_false, Bool.false_eq_true, ↓reduceIte]
        have hk_not : k ∉ seen := by
          intro hm
          have : seen.contains k = true := by simpa [List.contains_iff_mem] using hm
          rw [← hiff k, hseen_false] at this
          cases this
        let ls1 : String → Nat := fun x => if x == k then newEpoch else ls x
        let cnt1 : Nat := if req.contains k then cnt + 1 else cnt
        have hle1 : ∀ x, ls1 x ≤ newEpoch := by
          intro x; simp only [ls1]; split
          · exact Nat.le_refl _
          · exact hle x
        have hiff1 : ∀ x, (ls1 x == newEpoch) = (seen ++ [k]).contains x := by
          intro x
          simp only [ls1]
          apply Bool.eq_iff_iff.mpr
          by_cases hxk : x = k
          · subst hxk; simp
          · have hbx : (x == k) = false := beq_false_of_ne hxk
            simp only [hbx, Bool.false_eq_true, ↓reduceIte, hiff x,
              List.contains_iff_mem, List.mem_append, List.mem_singleton, hxk, or_false]
        have hcnt1 : cnt1 = (req.filter (fun x => (seen ++ [k]).contains x)).length := by
          rw [filter_append_singleton_length hnd hk_not, ← hcnt]
          simp only [cnt1]
          cases req.contains k <;> simp
        have hstep := ih (seen ++ [k]) ls1 cnt1 hle1 hiff1 hcnt1
        have hassoc : (seen ++ [k]) ++ ks = seen ++ (k :: ks) := by simp
        rw [hassoc] at hstep
        exact hstep

private theorem filter_eq_self_of_length_eq {α : Type} (l : List α) (p : α → Bool)
    (hlen : (l.filter p).length = l.length) :
    l.filter p = l := by
  induction l with
  | nil => rfl
  | cons a as ih =>
      simp only [List.filter_cons, List.length_cons] at hlen ⊢
      have hle : (as.filter p).length ≤ as.length := List.length_filter_le p as
      cases hp : p a with
      | true =>
          simp only [hp, ↓reduceIte, List.length_cons] at hlen
          have hsub : (as.filter p).length = as.length := by omega
          simp [ih hsub]
      | false =>
          simp only [hp, Bool.false_eq_true, ↓reduceIte] at hlen
          omega

/-- **Exact epoch-stamped `required` intersection refinement:** on any valid `EpochState`
    and any incoming key list (including duplicate keys), `epochStep` produces the exact
    same `required` list as `reqInter s.req incomingKeys` (including the fast-path skip). -/
theorem epochStep_req_eq_reqInter {s : EpochState} (hv : s.Valid) (incomingKeys : List String) :
    (epochStep s incomingKeys).req = reqInter s.req incomingKeys := by
  unfold epochStep
  have hle0 : ∀ k, s.lastSeen k ≤ s.epoch + 1 := fun k => Nat.le_trans (hv.2 k) (Nat.le_succ _)
  have hiff0 : ∀ k, (s.lastSeen k == s.epoch + 1) = ([] : List String).contains k := by
    intro k
    have hlt : s.lastSeen k < s.epoch + 1 := Nat.lt_succ_of_le (hv.2 k)
    have hne : s.lastSeen k ≠ s.epoch + 1 := Nat.ne_of_lt hlt
    simp [beq_false_of_ne hne]
  have h0 : 0 = (s.req.filter (fun k => ([] : List String).contains k)).length := by
    induction s.req with
    | nil => rfl
    | cons _ _ ih => exact ih
  have hinv := stampFold_invariant (s.epoch + 1) s.req hv.1 incomingKeys [] s.lastSeen 0
    hle0 hiff0 h0
  let res := incomingKeys.foldl
    (fun acc k => stampStep (s.epoch + 1) (fun x => s.req.contains x) acc k)
    (s.lastSeen, 0)
  have hiff' : ∀ k, (res.1 k == s.epoch + 1) = incomingKeys.contains k := by
    intro k
    have := hinv.2.1 k
    simpa [res] using this
  have hcnt' : res.2 = (reqInter s.req incomingKeys).length := by
    have := hinv.2.2
    simpa [res, reqInter] using this
  change (if res.2 == s.req.length then s.req
          else s.req.filter (fun k => res.1 k == s.epoch + 1)) =
         reqInter s.req incomingKeys
  by_cases hfast : (res.2 == s.req.length) = true
  · simp only [hfast, ↓reduceIte]
    have hlen : (reqInter s.req incomingKeys).length = s.req.length := by
      rw [← hcnt']
      exact eq_of_beq hfast
    exact (filter_eq_self_of_length_eq s.req (fun k => incomingKeys.contains k) hlen).symm
  · have hfast_f : (res.2 == s.req.length) = false := by
      cases h : (res.2 == s.req.length)
      · rfl
      · exact absurd h hfast
    simp only [hfast_f, Bool.false_eq_true, ↓reduceIte, reqInter]
    apply List.filter_congr
    intro k _
    exact hiff' k

theorem epochStep_obj_eq_reqInter {s : EpochState} (hv : s.Valid) (fields : JFieldList) :
    (epochStep s fields.keys).req = reqInter s.req (sortStrings fields.keys) := by
  rw [epochStep_req_eq_reqInter hv fields.keys]
  unfold reqInter
  apply List.filter_congr
  intro k _
  apply Bool.eq_iff_iff.mpr
  simp [mem_sortStrings]

theorem epochStep_preserves_valid {s : EpochState} (hv : s.Valid) (incomingKeys : List String) :
    (epochStep s incomingKeys).Valid := by
  refine ⟨?_, ?_⟩
  · rw [epochStep_req_eq_reqInter hv incomingKeys]
    exact hv.1.filter _
  · unfold epochStep
    have hle0 : ∀ k, s.lastSeen k ≤ s.epoch + 1 := fun k => Nat.le_trans (hv.2 k) (Nat.le_succ _)
    have hiff0 : ∀ k, (s.lastSeen k == s.epoch + 1) = ([] : List String).contains k := by
      intro k
      have hlt : s.lastSeen k < s.epoch + 1 := Nat.lt_succ_of_le (hv.2 k)
      simp [beq_false_of_ne (Nat.ne_of_lt hlt)]
    have h0 : 0 = (s.req.filter (fun k => ([] : List String).contains k)).length := by
      induction s.req with
      | nil => rfl
      | cons _ _ ih => exact ih
    exact (stampFold_invariant (s.epoch + 1) s.req hv.1 incomingKeys [] s.lastSeen 0
      hle0 hiff0 h0).1

theorem epochStep_preserves_sortedLT {s : EpochState} (hv : s.Valid) (hs : SortedLT s.req)
    (incomingKeys : List String) :
    SortedLT (epochStep s incomingKeys).req := by
  rw [epochStep_req_eq_reqInter hv incomingKeys]
  exact hs.filter

theorem epochStep_req_length_le {s : EpochState} (hv : s.Valid) (incomingKeys : List String) :
    (epochStep s incomingKeys).req.length ≤ s.req.length := by
  rw [epochStep_req_eq_reqInter hv incomingKeys]
  exact List.length_filter_le _ _

/-- Fold `epochStep` across a sequence of incoming objects' key lists. -/
def epochFold : EpochState → List (List String) → EpochState
  | s, [] => s
  | s, ks :: rest => epochFold (epochStep s ks) rest

/-- Number of keys evicted from `req` during one step. -/
def evictedCount (s : EpochState) (incomingKeys : List String) : Nat :=
  s.req.length - (epochStep s incomingKeys).req.length

/-- Sum of keys evicted from `req` across a sequence of incoming objects. -/
def totalEvictions : EpochState → List (List String) → Nat
  | _, [] => 0
  | s, ks :: rest => evictedCount s ks + totalEvictions (epochStep s ks) rest

theorem total_req_evictions_eq (s : EpochState) (hv : s.Valid) (seq : List (List String)) :
    totalEvictions s seq = s.req.length - (epochFold s seq).req.length := by
  induction seq generalizing s with
  | nil => simp [totalEvictions, epochFold]
  | cons ks rest ih =>
      simp only [totalEvictions, epochFold, evictedCount]
      have hv' : (epochStep s ks).Valid := epochStep_preserves_valid hv ks
      have hle1 : (epochStep s ks).req.length ≤ s.req.length := epochStep_req_length_le hv ks
      have hle2 : ∀ (t : EpochState) (sq : List (List String)),
          t.Valid → (epochFold t sq).req.length ≤ t.req.length := by
        intro t sq ht
        induction sq generalizing t with
        | nil => exact Nat.le_refl _
        | cons k' r' ih' =>
            simp only [epochFold]
            exact Nat.le_trans (ih' (epochStep t k') (epochStep_preserves_valid ht k'))
              (epochStep_req_length_le ht k')
      have h2 := hle2 (epochStep s ks) rest hv'
      rw [ih (epochStep s ks) hv']
      omega

/-- **Amortized eviction bound:** across any sequence of `n` incoming objects (regardless
    of length or duplicate keys), total evictions from `req` are at most `s.req.length`. -/
theorem total_req_evictions_le (s : EpochState) (hv : s.Valid) (seq : List (List String)) :
    totalEvictions s seq ≤ s.req.length := by
  rw [total_req_evictions_eq s hv seq]
  exact Nat.sub_le _ _

/-! ## 3. Per-Block `KeyId` Interning + Cross-Block Injective Remap Refinement -/

/-- Block-local or global interned property key identifier. -/
abbrev KeyId := Nat

/-- Key table mapping `KeyId` indices to property names. -/
abbrev KeyTable := KeyId → String

mutual
/-- Summary indexed by integer `KeyId` instead of heap-allocated `String` keys. -/
inductive IndexedSummary where
  | mk (seenNull seenBool : Bool) (seenNum : Option NumKind) (seenStr : Bool)
       (arr : IndexedArrOpt) (obj : IndexedObjOpt) (compoundOrder : List CompoundTag)
  deriving DecidableEq, Repr

inductive IndexedArrOpt where
  | none
  | some (items : IndexedSummary)
  deriving DecidableEq, Repr

inductive IndexedObjOpt where
  | none
  | some (props : IndexedProps) (req : List KeyId)
  deriving DecidableEq, Repr

inductive IndexedProps where
  | nil
  | cons (id : KeyId) (val : IndexedSummary) (tail : IndexedProps)
  deriving DecidableEq, Repr
end

def IndexedProps.hasKey (k : KeyId) : IndexedProps → Bool
  | .nil => false
  | .cons k' _ t => (k == k') || IndexedProps.hasKey k t

def IndexedProps.NoDupKeys : IndexedProps → Prop
  | .nil => True
  | .cons k _ t => t.hasKey k = false ∧ IndexedProps.NoDupKeys t

def reqInterId (a b : List KeyId) : List KeyId :=
  a.filter (fun k => b.contains k)

mutual
def remapSummary (r : KeyId → KeyId) : IndexedSummary → IndexedSummary
  | .mk n b num st a o c =>
      .mk n b num st (remapArrOpt r a) (remapObjOpt r o) c

def remapArrOpt (r : KeyId → KeyId) : IndexedArrOpt → IndexedArrOpt
  | .none => .none
  | .some it => .some (remapSummary r it)

def remapObjOpt (r : KeyId → KeyId) : IndexedObjOpt → IndexedObjOpt
  | .none => .none
  | .some ps req => .some (remapProps r ps) (req.map r)

def remapProps (r : KeyId → KeyId) : IndexedProps → IndexedProps
  | .nil => .nil
  | .cons k v t => .cons (r k) (remapSummary r v) (remapProps r t)
end

mutual
def decodeSummary (tbl : KeyTable) : IndexedSummary → Summary
  | .mk n b num st a o c =>
      .mk n b num st (decodeArrOpt tbl a) (decodeObjOpt tbl o) c

def decodeArrOpt (tbl : KeyTable) : IndexedArrOpt → ArrOpt
  | .none => .none
  | .some it => .some (decodeSummary tbl it)

def decodeObjOpt (tbl : KeyTable) : IndexedObjOpt → ObjOpt
  | .none => .none
  | .some ps req => .some (decodeProps tbl ps) (req.map tbl)

def decodeProps (tbl : KeyTable) : IndexedProps → PropList
  | .nil => .nil
  | .cons k v t => .cons (tbl k) (decodeSummary tbl v) (decodeProps tbl t)
end

mutual
def IndexedSummary.combine : IndexedSummary → IndexedSummary → IndexedSummary
  | .mk n1 b1 num1 st1 a1 o1 c1, .mk n2 b2 num2 st2 a2 o2 c2 =>
      .mk (n1 || n2) (b1 || b2) (optNumJoin num1 num2) (st1 || st2)
          (IndexedArrOpt.combine a1 a2) (IndexedObjOpt.combine o1 o2) (mergeKeys c1 c2)

def IndexedArrOpt.combine : IndexedArrOpt → IndexedArrOpt → IndexedArrOpt
  | .none, a => a
  | a, .none => a
  | .some i1, .some i2 => .some (IndexedSummary.combine i1 i2)

def IndexedObjOpt.combine : IndexedObjOpt → IndexedObjOpt → IndexedObjOpt
  | .none, o => o
  | o, .none => o
  | .some p1 r1, .some p2 r2 =>
      .some (IndexedProps.merge p1 p2) (reqInterId r1 r2)

def IndexedProps.insertOrMerge (k : KeyId) (v : IndexedSummary) : IndexedProps → IndexedProps
  | .nil => .cons k v .nil
  | .cons k' v' t =>
      if k == k' then .cons k' (IndexedSummary.combine v' v) t
      else .cons k' v' (IndexedProps.insertOrMerge k v t)

def IndexedProps.merge (p1 p2 : IndexedProps) : IndexedProps :=
  match p2 with
  | .nil => p1
  | .cons k v t => IndexedProps.merge (IndexedProps.insertOrMerge k v p1) t
end

mutual
/-- **Remap exact refinement:** decoding remapped `KeyId`s through a compatible target key
    table yields the exact same `Summary` as decoding through the source key table. -/
theorem remap_preserves_summary (srcTbl tgtTbl : KeyTable) (r : KeyId → KeyId)
    (hcompat : ∀ i : KeyId, tgtTbl (r i) = srcTbl i) (s : IndexedSummary) :
    decodeSummary tgtTbl (remapSummary r s) = decodeSummary srcTbl s := by
  cases s with
  | mk n b num st a o c =>
      simp only [remapSummary, decodeSummary]
      congr 1
      · exact remap_preserves_arrOpt srcTbl tgtTbl r hcompat a
      · exact remap_preserves_objOpt srcTbl tgtTbl r hcompat o

theorem remap_preserves_arrOpt (srcTbl tgtTbl : KeyTable) (r : KeyId → KeyId)
    (hcompat : ∀ i : KeyId, tgtTbl (r i) = srcTbl i) (a : IndexedArrOpt) :
    decodeArrOpt tgtTbl (remapArrOpt r a) = decodeArrOpt srcTbl a := by
  cases a with
  | none => rfl
  | some it =>
      simp only [remapArrOpt, decodeArrOpt]
      congr 1
      exact remap_preserves_summary srcTbl tgtTbl r hcompat it

theorem remap_preserves_objOpt (srcTbl tgtTbl : KeyTable) (r : KeyId → KeyId)
    (hcompat : ∀ i : KeyId, tgtTbl (r i) = srcTbl i) (o : IndexedObjOpt) :
    decodeObjOpt tgtTbl (remapObjOpt r o) = decodeObjOpt srcTbl o := by
  cases o with
  | none => rfl
  | some ps req =>
      simp only [remapObjOpt, decodeObjOpt, List.map_map]
      congr 1
      · exact remap_preserves_props srcTbl tgtTbl r hcompat ps
      · apply List.map_congr_left
        intro i _
        exact hcompat i

theorem remap_preserves_props (srcTbl tgtTbl : KeyTable) (r : KeyId → KeyId)
    (hcompat : ∀ i : KeyId, tgtTbl (r i) = srcTbl i) (p : IndexedProps) :
    decodeProps tgtTbl (remapProps r p) = decodeProps srcTbl p := by
  cases p with
  | nil => rfl
  | cons k v t =>
      simp only [remapProps, decodeProps]
      rw [hcompat k, remap_preserves_summary srcTbl tgtTbl r hcompat v,
          remap_preserves_props srcTbl tgtTbl r hcompat t]
end

/-- Injectivity of `remap` preserves `hasKey` lookups without false collisions. -/
theorem remapProps_hasKey_of_injective {r : KeyId → KeyId} (hinj : Function.Injective r)
    (k : KeyId) (p : IndexedProps) :
    (remapProps r p).hasKey (r k) = p.hasKey k := by
  cases p with
  | nil => rfl
  | cons k' v t =>
      simp only [remapProps, IndexedProps.hasKey, remapProps_hasKey_of_injective hinj k t]
      have hbeq : (r k == r k') = (k == k') := by
        apply Bool.eq_iff_iff.mpr
        simp only [beq_iff_eq]
        exact ⟨fun h => hinj h, fun h => congrArg r h⟩
      rw [hbeq]

/-- Injectivity of `remap` preserves duplicate-free property tables (`NoDupKeys`). -/
theorem remapProps_noDup_of_injective {r : KeyId → KeyId} (hinj : Function.Injective r)
    {p : IndexedProps} (hnd : p.NoDupKeys) :
    (remapProps r p).NoDupKeys := by
  cases p with
  | nil => trivial
  | cons k v t =>
      simp only [remapProps, IndexedProps.NoDupKeys] at hnd ⊢
      refine ⟨?_, remapProps_noDup_of_injective hinj hnd.2⟩
      rw [remapProps_hasKey_of_injective hinj k t]
      exact hnd.1

/-- Injectivity makes `reqInterId` commute with `List.map r`. -/
theorem map_reqInterId_of_injective {α β : Type} [DecidableEq α] [DecidableEq β]
    {f : α → β} (hinj : Function.Injective f) (a b : List α) :
    (a.filter (fun k => b.contains k)).map f =
      (a.map f).filter (fun k => (b.map f).contains k) := by
  induction a with
  | nil => rfl
  | cons x xs ih =>
      simp only [List.filter_cons, List.map_cons]
      have hcont : (b.map f).contains (f x) = b.contains x := by
        apply Bool.eq_iff_iff.mpr
        simp only [List.contains_iff_mem, List.mem_map]
        constructor
        · rintro ⟨y, hy, hfy⟩
          have : y = x := hinj hfy
          subst this
          exact hy
        · intro hx
          exact ⟨x, hx, rfl⟩
      rw [hcont]
      cases hb : b.contains x
      · simp only [Bool.false_eq_true, ↓reduceIte]
        exact ih
      · simp only [↓reduceIte, List.map_cons]
        exact congrArg (List.cons (f x)) ih

private theorem beq_of_injective {α β : Type} [DecidableEq α] [DecidableEq β]
    {f : α → β} (hinj : Function.Injective f) (a b : α) :
    (f a == f b) = (a == b) := by
  apply Bool.eq_iff_iff.mpr
  simp only [beq_iff_eq]
  exact ⟨fun h => hinj h, fun h => congrArg f h⟩

mutual
/-- **Injective remap is a `combine` homomorphism.** -/
theorem remapSummary_combine_of_injective {r : KeyId → KeyId} (hinj : Function.Injective r)
    (a b : IndexedSummary) :
    remapSummary r (IndexedSummary.combine a b) =
      IndexedSummary.combine (remapSummary r a) (remapSummary r b) := by
  cases a with | mk n1 b1 num1 st1 a1 o1 c1 =>
  cases b with | mk n2 b2 num2 st2 a2 o2 c2 =>
    simp only [IndexedSummary.combine, remapSummary]
    congr 1
    · exact remapArrOpt_combine_of_injective hinj a1 a2
    · exact remapObjOpt_combine_of_injective hinj o1 o2

theorem remapArrOpt_combine_of_injective {r : KeyId → KeyId} (hinj : Function.Injective r)
    (a b : IndexedArrOpt) :
    remapArrOpt r (IndexedArrOpt.combine a b) =
      IndexedArrOpt.combine (remapArrOpt r a) (remapArrOpt r b) := by
  cases a <;> cases b <;> simp only [IndexedArrOpt.combine, remapArrOpt]
  exact congrArg IndexedArrOpt.some (remapSummary_combine_of_injective hinj _ _)

theorem remapObjOpt_combine_of_injective {r : KeyId → KeyId} (hinj : Function.Injective r)
    (a b : IndexedObjOpt) :
    remapObjOpt r (IndexedObjOpt.combine a b) =
      IndexedObjOpt.combine (remapObjOpt r a) (remapObjOpt r b) := by
  cases a <;> cases b <;> simp only [IndexedObjOpt.combine, remapObjOpt]
  congr 1
  · exact remapProps_merge_of_injective hinj _ _
  · exact map_reqInterId_of_injective hinj _ _

theorem remapProps_insertOrMerge_of_injective {r : KeyId → KeyId} (hinj : Function.Injective r)
    (k : KeyId) (v : IndexedSummary) (p : IndexedProps) :
    remapProps r (IndexedProps.insertOrMerge k v p) =
      IndexedProps.insertOrMerge (r k) (remapSummary r v) (remapProps r p) := by
  cases p with
  | nil => simp [IndexedProps.insertOrMerge, remapProps]
  | cons k' v' t =>
      simp only [IndexedProps.insertOrMerge, remapProps, beq_of_injective hinj k k']
      split
      · simp only [remapProps]
        congr 1
        exact remapSummary_combine_of_injective hinj v' v
      · simp only [remapProps]
        congr 1
        exact remapProps_insertOrMerge_of_injective hinj k v t

theorem remapProps_merge_of_injective {r : KeyId → KeyId} (hinj : Function.Injective r)
    (p1 p2 : IndexedProps) :
    remapProps r (IndexedProps.merge p1 p2) =
      IndexedProps.merge (remapProps r p1) (remapProps r p2) := by
  cases p2 with
  | nil => simp [IndexedProps.merge, remapProps]
  | cons k v t =>
      simp only [IndexedProps.merge, remapProps]
      rw [remapProps_merge_of_injective hinj (IndexedProps.insertOrMerge k v p1) t,
          remapProps_insertOrMerge_of_injective hinj k v p1]
end

mutual
/-- **Injective decoding is a `combine` homomorphism** into `Summary.combine`. -/
theorem decodeSummary_combine_of_injective {tbl : KeyTable} (hinj : Function.Injective tbl)
    (a b : IndexedSummary) :
    decodeSummary tbl (IndexedSummary.combine a b) =
      Summary.combine (decodeSummary tbl a) (decodeSummary tbl b) := by
  cases a with | mk n1 b1 num1 st1 a1 o1 c1 =>
  cases b with | mk n2 b2 num2 st2 a2 o2 c2 =>
    simp only [IndexedSummary.combine, decodeSummary, Summary.combine]
    congr 1
    · exact decodeArrOpt_combine_of_injective hinj a1 a2
    · exact decodeObjOpt_combine_of_injective hinj o1 o2

theorem decodeArrOpt_combine_of_injective {tbl : KeyTable} (hinj : Function.Injective tbl)
    (a b : IndexedArrOpt) :
    decodeArrOpt tbl (IndexedArrOpt.combine a b) =
      ArrOpt.combine (decodeArrOpt tbl a) (decodeArrOpt tbl b) := by
  cases a <;> cases b <;> simp only [IndexedArrOpt.combine, decodeArrOpt, ArrOpt.combine]
  exact congrArg ArrOpt.some (decodeSummary_combine_of_injective hinj _ _)

theorem decodeObjOpt_combine_of_injective {tbl : KeyTable} (hinj : Function.Injective tbl)
    (a b : IndexedObjOpt) :
    decodeObjOpt tbl (IndexedObjOpt.combine a b) =
      ObjOpt.combine (decodeObjOpt tbl a) (decodeObjOpt tbl b) := by
  cases a <;> cases b <;> simp only [IndexedObjOpt.combine, decodeObjOpt, ObjOpt.combine]
  congr 1
  · exact decodeProps_merge_of_injective hinj _ _
  · exact map_reqInterId_of_injective hinj _ _

theorem decodeProps_insertOrMerge_of_injective {tbl : KeyTable} (hinj : Function.Injective tbl)
    (k : KeyId) (v : IndexedSummary) (p : IndexedProps) :
    decodeProps tbl (IndexedProps.insertOrMerge k v p) =
      PropList.insertOrMerge (tbl k) (decodeSummary tbl v) (decodeProps tbl p) := by
  cases p with
  | nil => simp [IndexedProps.insertOrMerge, decodeProps]
  | cons k' v' t =>
      simp only [IndexedProps.insertOrMerge, decodeProps, PropList.insertOrMerge,
        beq_of_injective hinj k k']
      split
      · simp only [decodeProps]
        congr 1
        exact decodeSummary_combine_of_injective hinj v' v
      · simp only [decodeProps]
        congr 1
        exact decodeProps_insertOrMerge_of_injective hinj k v t

theorem decodeProps_merge_of_injective {tbl : KeyTable} (hinj : Function.Injective tbl)
    (p1 p2 : IndexedProps) :
    decodeProps tbl (IndexedProps.merge p1 p2) =
      PropList.merge (decodeProps tbl p1) (decodeProps tbl p2) := by
  cases p2 with
  | nil => simp [IndexedProps.merge, decodeProps]
  | cons k v t =>
      simp only [IndexedProps.merge, decodeProps, PropList.merge]
      rw [decodeProps_merge_of_injective hinj (IndexedProps.insertOrMerge k v p1) t,
          decodeProps_insertOrMerge_of_injective hinj k v p1]
end

/-! ## 4. Constructor Lower Bound -/

/-- Object key-set cardinality (0 for non-objects). -/
def keyCard : JVal → Nat
  | .obj fs => (sortStrings fs.keys).length
  | _ => 0

/-- **Constructor lower bound:** any exact summary constructor `ctor : JVal → α`
    (`decode ∘ ctor = Summary.ofVal`) must distinguish distinct key sets of the same
    cardinality (`{"a":1}` vs `{"b":1}`). -/
theorem constructor_must_distinguish_key_sets
    {α : Type} (ctor : JVal → α) (decode : α → Summary)
    (hexact : ∀ v : JVal, decode (ctor v) = Summary.ofVal v) :
    ∃ (dA dB : JVal),
      keyCard dA = 1 ∧ keyCard dB = 1 ∧ ctor dA ≠ ctor dB := by
  refine ⟨.obj (.cons "a" (.int 1) .nil), .obj (.cons "b" (.int 1) .nil), rfl, rfl, ?_⟩
  intro heq
  have hsum : Summary.ofVal (.obj (.cons "a" (.int 1) .nil)) =
      Summary.ofVal (.obj (.cons "b" (.int 1) .nil)) := by
    rw [← hexact, ← hexact, heq]
  have hlb := Genson.LowerBounds.lb_cannot_compress_keys_to_cardinality.2.2.2
  exact hlb (by rw [hsum])

/-- No exact constructor can factor through object key cardinality alone. -/
theorem no_exact_constructor_factors_through_keyCard
    {α : Type} (f : Nat → α) (decode : α → Summary) :
    ¬ (∀ v : JVal, decode (f (keyCard v)) = Summary.ofVal v) := by
  intro hexact
  obtain ⟨dA, dB, hA, hB, hne⟩ :=
    constructor_must_distinguish_key_sets (fun v => f (keyCard v)) decode hexact
  exact hne (by rw [hA, hB])

/-- Even under suffix-observational equivalence (requiring only that merging with any
    well-formed suffix yields the right `toBaseSchema`), no constructor can factor through
    key cardinality alone. -/
theorem no_obs_exact_constructor_factors_through_keyCard
    {α : Type} (f : Nat → α) (decode : α → Summary) :
    ¬ (∀ (v : JVal) (u : Summary), u.WF →
        (Summary.combine (decode (f (keyCard v))) u).toBaseSchema =
          (Summary.combine (Summary.ofVal v) u).toBaseSchema) := by
  intro hobs
  let dA : JVal := .obj (.cons "a" (.int 1) .nil)
  let dB : JVal := .obj (.cons "b" (.int 1) .nil)
  have hu : (Summary.ofVal dA).WF := Summary.wf_ofVal_all dA
  have hcard : keyCard dA = keyCard dB := rfl
  have h1 := hobs dA (Summary.ofVal dA) hu
  have h2 := hobs dB (Summary.ofVal dA) hu
  rw [hcard] at h1
  have hlb := Genson.LowerBounds.lb_cannot_compress_keys_to_cardinality.2.2.2
  exact hlb (h1.symm.trans h2)

/-! ## 5. Negative-Control Formal Refutation (`S4a`) -/

/-- Traced sequential left-fold inside a single block: maintains one block summary
    accumulator (`leafConstructions = 1` per non-empty block, `0` inter-row tree merges). -/
def tracedBlockFold (block : List JVal) : Summary × WorkMetrics :=
  match block with
  | [] => (.empty, {})
  | d :: ds =>
      ds.foldl (fun (acc, m) v =>
        let (acc', mc) := tracedCombine acc (Summary.ofVal v)
        (acc', WorkMetrics.add m
          { docs := 1
            nonEmptyDocs := 1
            propLookups := mc.propLookups
            propInserts := mc.propInserts
            reqIntersections := mc.reqIntersections
            numWidens := mc.numWidens
            listMerges := mc.listMerges }))
      (Summary.ofVal d, { docs := 1, nonEmptyDocs := 1, leafConstructions := 1 })

/-- Traced block-local fold followed by left-to-right merge of block summaries. -/
def tracedBlockFoldMerge (blocks : List (List JVal)) : Summary × WorkMetrics :=
  match blocks with
  | [] => (.empty, {})
  | b :: bs =>
      bs.foldl (fun (acc, m) blk =>
        let (sb, mb) := tracedBlockFold blk
        let (acc', mc) := tracedCombine acc sb
        (acc', WorkMetrics.add (WorkMetrics.add m mb) mc))
      (tracedBlockFold b)

theorem tracedBlockFold_result_eq (block : List JVal) :
    (tracedBlockFold block).1 = Summary.fold block := by
  have hloop : ∀ (ds : List JVal) (acc : Summary) (m : WorkMetrics),
      (ds.foldl (fun (p : Summary × WorkMetrics) v =>
        let (acc', mc) := tracedCombine p.1 (Summary.ofVal v)
        (acc', WorkMetrics.add p.2
          { docs := 1
            nonEmptyDocs := 1
            propLookups := mc.propLookups
            propInserts := mc.propInserts
            reqIntersections := mc.reqIntersections
            numWidens := mc.numWidens
            listMerges := mc.listMerges })) (acc, m)).1 =
      ds.foldl (fun a v => Summary.combine a (Summary.ofVal v)) acc := by
    intro ds
    induction ds with
    | nil => intro acc m; rfl
    | cons v ds ih =>
        intro acc m
        simp only [List.foldl_cons, tracedCombine_result_eq]
        exact ih (Summary.combine acc (Summary.ofVal v)) _
  cases block with
  | nil => rfl
  | cons d ds =>
      unfold tracedBlockFold Summary.fold
      simp only [List.foldl_cons, Summary.combine_empty_left]
      exact hloop ds (Summary.ofVal d) _

theorem tracedBlockFoldMerge_result_eq (blocks : List (List JVal)) :
    (tracedBlockFoldMerge blocks).1 = Summary.fold blocks.flatten := by
  let step : Summary × WorkMetrics → List JVal → Summary × WorkMetrics :=
    fun p blk =>
      let (sb, mb) := tracedBlockFold blk
      let (acc', mc) := tracedCombine p.1 sb
      (acc', WorkMetrics.add (WorkMetrics.add p.2 mb) mc)
  have hstep : ∀ (acc : Summary) (m : WorkMetrics) (blk : List JVal),
      step (acc, m) blk =
        (Summary.combine acc (Summary.fold blk), (step (acc, m) blk).2) := by
    intro acc m blk
    simp only [step, tracedCombine_result_eq, tracedBlockFold_result_eq]
  have hloop : ∀ (bs : List (List JVal)) (acc : Summary) (m : WorkMetrics),
      (bs.foldl step (acc, m)).1 = (bs.map Summary.fold).foldl Summary.combine acc := by
    intro bs
    induction bs with
    | nil => intro acc m; rfl
    | cons blk bs ih =>
        intro acc m
        rw [List.foldl_cons, hstep acc m blk, List.map_cons, List.foldl_cons]
        exact ih (Summary.combine acc (Summary.fold blk)) _
  rw [← blockFoldMerge_eq_fold]
  unfold tracedBlockFoldMerge blockFoldMerge
  cases blocks with
  | nil => rfl
  | cons b bs =>
      have hb : tracedBlockFold b = (Summary.fold b, (tracedBlockFold b).2) := by
        cases h : tracedBlockFold b with
        | mk fst snd =>
            have hf : fst = Summary.fold b := by
              have := tracedBlockFold_result_eq b
              simpa [h] using this
            simp [hf]
      simp only [List.map_cons, List.foldl_cons, Summary.combine_empty_left]
      change (bs.foldl step (tracedBlockFold b)).1 = _
      rw [hb]
      exact hloop bs (Summary.fold b) (tracedBlockFold b).2

private def witnessO1 : JVal := .obj (.cons "a" (.int 1) .nil)
private def witnessO2 : JVal := .obj (.cons "b" (.int 1) .nil)
private def witnessO3 : JVal := .obj (.cons "a" (.int 2) .nil)
private def witnessO4 : JVal := .obj (.cons "b" (.int 2) .nil)

private def witnessBalTree : BinTree JVal :=
  .node (.node (.leaf witnessO1) (.leaf witnessO2))
        (.node (.leaf witnessO3) (.leaf witnessO4))

private def witnessSingleBlock : List (List JVal) :=
  [[witnessO1, witnessO2, witnessO3, witnessO4]]

/-- **Negative-control formal refutation (`S4a`):** on the 4-document witness
    `[{"a":1}, {"b":1}, {"a":2}, {"b":2}]`, per-row leaf construction with balanced binary
    tree merge (`tracedTreeReduce`) produces the exact same `Summary` as block-local
    sequential fold (`tracedBlockFoldMerge`), while incurring strictly more:
    - `propInserts` (`2` vs `1`),
    - `propLookups` (`4` vs `3`),
    - `treeMerges` (`3` vs `0`), and
    - `leafConstructions` (`4` vs `1`).

    Note: `tracedBlockFold` still performs 3 per-row sequential property merges inside the
    single block (`reqIntersections = 3` in both arms), so `treeMerges` counts only
    inter-block/inter-leaf binary merge steps whereas `propInserts` and `propLookups`
    directly measure strictly extra property-table work caused by per-row balanced tree
    merging. -/
theorem per_row_tree_merge_more_work_than_block_fold :
    ∃ (tBal : BinTree JVal) (blocks : List (List JVal)),
      tBal.flatten = blocks.flatten ∧
      (tracedTreeReduce tBal).1 = (tracedBlockFoldMerge blocks).1 ∧
      (tracedBlockFoldMerge blocks).2.propInserts < (tracedTreeReduce tBal).2.propInserts ∧
      (tracedBlockFoldMerge blocks).2.propLookups < (tracedTreeReduce tBal).2.propLookups ∧
      (tracedBlockFoldMerge blocks).2.treeMerges < (tracedTreeReduce tBal).2.treeMerges ∧
      (tracedBlockFoldMerge blocks).2.leafConstructions <
        (tracedTreeReduce tBal).2.leafConstructions := by
  refine ⟨witnessBalTree, witnessSingleBlock, rfl, ?_, ?_, ?_, ?_, ?_⟩
  · rw [tracedTreeReduce_result_eq, tracedBlockFoldMerge_result_eq]
    rfl
  · simp [witnessBalTree, witnessSingleBlock, witnessO1, witnessO2, witnessO3, witnessO4,
      tracedTreeReduce, tracedBlockFoldMerge, tracedBlockFold, tracedCombine, WorkMetrics.add,
      Summary.ofVal, Summary.ofFieldList, Summary.singletonObj, Summary.obj,
      PropList.keys, PropList.hasKey]
  · simp [witnessBalTree, witnessSingleBlock, witnessO1, witnessO2, witnessO3, witnessO4,
      tracedTreeReduce, tracedBlockFoldMerge, tracedBlockFold, tracedCombine, WorkMetrics.add,
      Summary.ofVal, Summary.ofFieldList, Summary.singletonObj, Summary.obj,
      PropList.keys, PropList.hasKey]
  · simp [witnessBalTree, witnessSingleBlock, witnessO1, witnessO2, witnessO3, witnessO4,
      tracedTreeReduce, tracedBlockFoldMerge, tracedBlockFold, tracedCombine, WorkMetrics.add,
      Summary.ofVal, Summary.ofFieldList, Summary.singletonObj, Summary.obj,
      PropList.keys, PropList.hasKey]
  · simp [witnessBalTree, witnessSingleBlock, witnessO1, witnessO2, witnessO3, witnessO4,
      tracedTreeReduce, tracedBlockFoldMerge, tracedBlockFold, tracedCombine, WorkMetrics.add,
      Summary.ofVal, Summary.ofFieldList, Summary.singletonObj, Summary.obj,
      PropList.keys, PropList.hasKey]

/-- **Repeated-row negative control (`S4a`):** on 4 identical documents `[{"a":1}] × 4`,
    per-row balanced tree merge (`tracedTreeReduce`) produces the exact same `Summary` as
    dedup-first reduction (`tracedDedupReduce`) while performing strictly more
    `leafConstructions` (`4` vs `1`), `treeMerges` (`3` vs `0`), `reqIntersections` (`3` vs `0`),
    and `propLookups` (`4` vs `0`). -/
theorem per_row_tree_merge_more_work_than_dedup :
    let tDup : BinTree JVal :=
      .node (.node (.leaf witnessO1) (.leaf witnessO1))
            (.node (.leaf witnessO1) (.leaf witnessO1))
    let docs : List JVal := [witnessO1, witnessO1, witnessO1, witnessO1]
    tDup.flatten = docs ∧
    (tracedTreeReduce tDup).1 = (tracedDedupReduce docs).1 ∧
    (tracedDedupReduce docs).2.leafConstructions < (tracedTreeReduce tDup).2.leafConstructions ∧
    (tracedDedupReduce docs).2.treeMerges < (tracedTreeReduce tDup).2.treeMerges ∧
    (tracedDedupReduce docs).2.reqIntersections < (tracedTreeReduce tDup).2.reqIntersections ∧
    (tracedDedupReduce docs).2.propLookups < (tracedTreeReduce tDup).2.propLookups := by
  refine ⟨rfl, ?_, ?_, ?_, ?_, ?_⟩
  · rw [tracedTreeReduce_result_eq, tracedDedupReduce_result_eq]
    rfl
  · simp [witnessO1, tracedTreeReduce, tracedDedupReduce, listToTree, dedupFirstBy,
      dedupFirstByAux, tracedCombine, WorkMetrics.add, Summary.ofVal, Summary.ofFieldList,
      Summary.singletonObj, Summary.obj, PropList.keys, PropList.hasKey]
  · simp [witnessO1, tracedTreeReduce, tracedDedupReduce, listToTree, dedupFirstBy,
      dedupFirstByAux, tracedCombine, WorkMetrics.add, Summary.ofVal, Summary.ofFieldList,
      Summary.singletonObj, Summary.obj, PropList.keys, PropList.hasKey]
  · simp [witnessO1, tracedTreeReduce, tracedDedupReduce, listToTree, dedupFirstBy,
      dedupFirstByAux, tracedCombine, WorkMetrics.add, Summary.ofVal, Summary.ofFieldList,
      Summary.singletonObj, Summary.obj, PropList.keys, PropList.hasKey]
  · simp [witnessO1, tracedTreeReduce, tracedDedupReduce, listToTree, dedupFirstBy,
      dedupFirstByAux, tracedCombine, WorkMetrics.add, Summary.ofVal, Summary.ofFieldList,
      Summary.singletonObj, Summary.obj, PropList.keys, PropList.hasKey]

end Genson.InPlaceMerge
