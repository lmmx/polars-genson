module

public import Genson.Reference

/-!
# `Genson.AbsorbParity`: Exact All-Fuel Equivalence to Frozen `69993b0e` & Drift Witnesses

Reconciles the structurally recursive `Ref.shippedAbsorbAux` / `Ref.shippedAbsorbStrategy`
against:
1. `Frozen`: the verbatim well-founded `mutual` block from `research/genson-lean-foundation`
   at `69993b0e5fd0709099bc516da7bea94d6b5db0e0`.
2. `Drift`: the `97d793f` distilled variant that decremented fuel once per nesting level
   and executed `absorbStratWith (shippedAbsorbAux 0)` at `f = 0`.

All five equivalence theorems hold universally for **every** `f : Nat` (zero `sorry`,
zero `admit`, zero `native_decide`, standard axioms only).
-/

@[expose] public section

namespace Genson.AbsorbParity

open Genson.Ref

/-! ## 1. Verbatim frozen baseline (`69993b0e5fd0709099bc516da7bea94d6b5db0e0`) -/

namespace Frozen

mutual
def absorbStratAux (fuel : Nat) (own other : ShippedStrat) : ShippedStrat :=
  match fuel with
  | 0 => own
  | f + 1 =>
      match own, other with
      | .obj p1 r1 kw1, .obj p2 r2 kw2 =>
          let otherKeys := ShippedStrat.objSchemaKeys p2 r2 kw2
          let kw' := mergeExtraKw kw1 otherKeys
          let r' := match r1, r2 with
            | _, none => r1
            | none, some rs => some rs
            | some rs1, some rs2 => some (reqInter rs1 rs2)
          let p' := absorbProps f p1 p2
          .obj p' r' kw'
      | .arr i1 kw1, .arr i2 _ =>
          .arr (shippedAbsorbAux f i1 i2) kw1
      | .num k1 kw1, .num k2 _ =>
          .num (NumKind.join k1 k2) kw1
      | o, _ => o
termination_by (fuel, 0, 0)

def absorbProps (f : Nat) (p1 p2 : ShippedProps) : ShippedProps :=
  match p2 with
  | .nil => p1
  | .cons k v2 t => absorbProps f (insertOrAbsorb f k v2 p1) t
termination_by (f, 4, sizeOf p2)

def insertOrAbsorb (f : Nat) (k : String) (v2 : ShippedNode) (p : ShippedProps) : ShippedProps :=
  match p with
  | .nil => .cons k (shippedAbsorbAux f .empty v2) .nil
  | .cons k' v1 t =>
      if k == k' then .cons k' (shippedAbsorbAux f v1 v2) t
      else .cons k' v1 (insertOrAbsorb f k v2 t)
termination_by (f, 3, sizeOf p)

def shippedAbsorbStrategy (f : Nat) (n : ShippedNode) (s : ShippedStrat) : ShippedNode :=
  let ss := n.strats.toList
  match ss.findIdx? (fun e => e.kind == s.kind) with
  | some idx =>
      let updated := ss.mapIdx (fun i e =>
        if i == idx then absorbStratAux f e s else e)
      ⟨ShippedStratList.ofList updated⟩
  | none =>
      match s with
      | .typeless _ =>
          match ss with
          | [] => ⟨.cons (.typeless []) .nil⟩
          | _ => n
      | _ =>
          let base := match ss.reverse with
            | .typeless _ :: revRest => revRest.reverse
            | _ => ss
          let created := absorbStratAux f s.newOfSameKind s
          ⟨ShippedStratList.ofList (base ++ [created])⟩
termination_by (f, 1, 0)

def shippedAbsorbAux (f : Nat) (a b : ShippedNode) : ShippedNode :=
  match f with
  | 0 => a
  | f' + 1 =>
      let bs := b.strats.toList
      match bs with
      | [] => shippedAbsorbStrategy f' a (.typeless [])
      | [s] => shippedAbsorbStrategy f' a s
      | _ => (schemaOrder bs).foldl (shippedAbsorbStrategy f') a
termination_by (f, 2, 0)
end

end Frozen

/-! ## 2. Exact all-fuel equivalence proofs (`∀ f : Nat`) -/

private theorem insertOrAbsorb_congr {f : Nat} {g : ShippedNode → ShippedNode → ShippedNode}
    (hnode : ∀ a b, g a b = Frozen.shippedAbsorbAux f a b)
    (k : String) (v2 : ShippedNode) :
    ∀ (p : ShippedProps),
      insertOrAbsorbWith g k v2 p = Frozen.insertOrAbsorb f k v2 p
  | .nil => by
      rw [insertOrAbsorbWith, Frozen.insertOrAbsorb.eq_def, hnode]
  | .cons k' v1 t => by
      rw [insertOrAbsorbWith, Frozen.insertOrAbsorb.eq_def]
      by_cases h : (k == k') = true
      · simp only [h, ↓reduceIte, hnode]
      · simp only [h, Bool.false_eq_true, ↓reduceIte, insertOrAbsorb_congr hnode k v2 t]

private theorem absorbProps_congr {f : Nat} {g : ShippedNode → ShippedNode → ShippedNode}
    (hnode : ∀ a b, g a b = Frozen.shippedAbsorbAux f a b)
    (p1 : ShippedProps) :
    ∀ (p2 : ShippedProps),
      absorbPropsWith g p1 p2 = Frozen.absorbProps f p1 p2
  | .nil => by
      rw [absorbPropsWith, Frozen.absorbProps.eq_def]
  | .cons k v2 t => by
      rw [absorbPropsWith, Frozen.absorbProps.eq_def, insertOrAbsorb_congr hnode]
      exact absorbProps_congr hnode _ t

private theorem absorbStrat_congr {f : Nat} {g : ShippedNode → ShippedNode → ShippedNode}
    (hnode : ∀ a b, g a b = Frozen.shippedAbsorbAux f a b)
    (own other : ShippedStrat) :
    absorbStratWith g own other = Frozen.absorbStratAux (f + 1) own other := by
  rw [Frozen.absorbStratAux.eq_def]
  cases own <;> cases other <;>
    simp [absorbStratWith, absorbProps_congr hnode, hnode]; rfl

private theorem shippedAbsorbStrategy_congr {f : Nat}
    {sf : ShippedStrat → ShippedStrat → ShippedStrat}
    (hstrat : ∀ own other, sf own other = Frozen.absorbStratAux f own other)
    (n : ShippedNode) (s : ShippedStrat) :
    shippedAbsorbStrategyStep sf n s = Frozen.shippedAbsorbStrategy f n s := by
  rw [shippedAbsorbStrategyStep.eq_def, Frozen.shippedAbsorbStrategy.eq_def]
  have hfun : sf = Frozen.absorbStratAux f := funext fun o => funext fun s' => hstrat o s'
  subst hfun
  rfl

theorem shippedAbsorbAux_eq_frozen :
    ∀ (f : Nat) (a b : ShippedNode),
      Ref.shippedAbsorbAux f a b = Frozen.shippedAbsorbAux f a b := by
  intro f
  refine Nat.strongRecOn f fun n ih => ?_
  intro a b
  match n with
  | 0 =>
      rw [Ref.shippedAbsorbAux, Frozen.shippedAbsorbAux.eq_def]
  | 1 =>
      rw [Ref.shippedAbsorbAux, Frozen.shippedAbsorbAux.eq_def]
      have hstep : shippedAbsorbStrategyStep (fun own _ => own) = Frozen.shippedAbsorbStrategy 0 :=
        funext fun x => funext fun s =>
          shippedAbsorbStrategy_congr (fun o s' => by rw [Frozen.absorbStratAux.eq_def]) x s
      simp only [hstep]
      cases b.strats.toList with
      | nil => rfl
      | cons s ss => cases ss <;> rfl
  | f'' + 2 =>
      rw [Ref.shippedAbsorbAux, Frozen.shippedAbsorbAux.eq_def]
      have hnode : ∀ x y, Ref.shippedAbsorbAux f'' x y = Frozen.shippedAbsorbAux f'' x y :=
        ih f'' (by omega)
      have hstep :
          shippedAbsorbStrategyStep (absorbStratWith (Ref.shippedAbsorbAux f'')) =
          Frozen.shippedAbsorbStrategy (f'' + 1) :=
        funext fun x => funext fun s =>
          shippedAbsorbStrategy_congr (absorbStrat_congr hnode) x s
      simp only [hstep]
      cases b.strats.toList with
      | nil => rfl
      | cons s ss => cases ss <;> rfl

theorem insertOrAbsorb_eq_frozen (f : Nat) (k : String) (v2 : ShippedNode) (p : ShippedProps) :
    Ref.insertOrAbsorb f k v2 p = Frozen.insertOrAbsorb f k v2 p :=
  insertOrAbsorb_congr (shippedAbsorbAux_eq_frozen f) k v2 p

theorem absorbProps_eq_frozen (f : Nat) (p1 p2 : ShippedProps) :
    Ref.absorbProps f p1 p2 = Frozen.absorbProps f p1 p2 :=
  absorbProps_congr (shippedAbsorbAux_eq_frozen f) p1 p2

theorem absorbStratAux_eq_frozen (f : Nat) (own other : ShippedStrat) :
    Ref.absorbStratAux f own other = Frozen.absorbStratAux f own other := by
  cases f with
  | zero => rw [Ref.absorbStratAux, Frozen.absorbStratAux.eq_def]
  | succ f' => exact absorbStrat_congr (shippedAbsorbAux_eq_frozen f') own other

theorem shippedAbsorbStrategy_eq_frozen (f : Nat) (n : ShippedNode) (s : ShippedStrat) :
    Ref.shippedAbsorbStrategy f n s = Frozen.shippedAbsorbStrategy f n s :=
  shippedAbsorbStrategy_congr (absorbStratAux_eq_frozen f) n s

/-! ## 3. Preserved `97d793f` drift variant & boundary counterexamples -/

namespace Drift

/-- Verbatim `97d793f` variant that decremented fuel once per nesting level
    and ran `absorbStratWith (shippedAbsorbAux 0)` even at `f = 0`. -/
def shippedAbsorbAux (f : Nat) (a b : ShippedNode) : ShippedNode :=
  match f with
  | 0 => a
  | f' + 1 =>
      let step := shippedAbsorbStrategyStep (absorbStratWith (shippedAbsorbAux f'))
      let bs := b.strats.toList
      match bs with
      | [] => step a (.typeless [])
      | [s] => step a s
      | _ => (schemaOrder bs).foldl step a

def shippedAbsorbStrategy (f : Nat) (n : ShippedNode) (s : ShippedStrat) : ShippedNode :=
  shippedAbsorbStrategyStep (absorbStratWith (shippedAbsorbAux f)) n s

end Drift

def nodeIntW : ShippedNode :=
  ⟨.cons (.num .int []) .nil⟩

def nodeAW : ShippedNode :=
  ⟨.cons (.obj (.cons "a" nodeIntW .nil) (some ["a"]) []) .nil⟩

def stratB2W : ShippedStrat :=
  .obj (.cons "b" nodeIntW .nil) (some ["b"]) []

/-- Boundary witness 1: at `fuel = 0`, `Frozen` and restored `Ref.shippedAbsorbStrategy`
    leave `nodeAW` untouched, whereas the `97d793f` `Drift` variant mutates `props`, `req`,
    and `extraKw`. -/
theorem ce_absorb_fuel_zero_strategy_drift :
    Ref.shippedAbsorbStrategy 0 nodeAW stratB2W = Frozen.shippedAbsorbStrategy 0 nodeAW stratB2W ∧
    Ref.shippedAbsorbStrategy 0 nodeAW stratB2W = nodeAW ∧
    Drift.shippedAbsorbStrategy 0 nodeAW stratB2W ≠ Ref.shippedAbsorbStrategy 0 nodeAW stratB2W := by
  refine ⟨shippedAbsorbStrategy_eq_frozen 0 nodeAW stratB2W, rfl, ?_⟩
  decide

/-- Boundary witness 2: at `fuel = 2`, absorbing `{"a": int}` into `.empty` takes two
    decrements (`2 → 1 → 0`), leaving inner `"a"` as `.empty` in both `Frozen` and restored
    `Ref.shippedAbsorbAux`, whereas the `97d793f` `Drift` variant decrements once (`2 → 1`)
    and populates `"a": nodeIntW`. -/
theorem ce_absorb_fuel_two_nesting_drift :
    Ref.shippedAbsorbAux 2 .empty nodeAW = Frozen.shippedAbsorbAux 2 .empty nodeAW ∧
    Ref.shippedAbsorbAux 2 .empty nodeAW =
      ⟨.cons (.obj (.cons "a" .empty .nil) (some ["a"]) ["properties", "required"]) .nil⟩ ∧
    Drift.shippedAbsorbAux 2 .empty nodeAW =
      ⟨.cons (.obj (.cons "a" nodeIntW .nil) (some ["a"]) ["properties", "required"]) .nil⟩ ∧
    Drift.shippedAbsorbAux 2 .empty nodeAW ≠ Ref.shippedAbsorbAux 2 .empty nodeAW := by
  refine ⟨shippedAbsorbAux_eq_frozen 2 .empty nodeAW, rfl, rfl, ?_⟩
  decide

/-- Combined boundary counterexample demonstrating exact parity with frozen `69993b0e`
    and divergence from the `97d793f` single-decrement variant at both `f = 0` and `f = 2`. -/
theorem ce_absorb_fuel_boundary_drift :
    (∀ f a b, Ref.shippedAbsorbAux f a b = Frozen.shippedAbsorbAux f a b) ∧
    (∀ f n s, Ref.shippedAbsorbStrategy f n s = Frozen.shippedAbsorbStrategy f n s) ∧
    Drift.shippedAbsorbStrategy 0 nodeAW stratB2W ≠ Ref.shippedAbsorbStrategy 0 nodeAW stratB2W ∧
    Drift.shippedAbsorbAux 2 .empty nodeAW ≠ Ref.shippedAbsorbAux 2 .empty nodeAW :=
  ⟨shippedAbsorbAux_eq_frozen, shippedAbsorbStrategy_eq_frozen,
   ce_absorb_fuel_zero_strategy_drift.2.2, ce_absorb_fuel_two_nesting_drift.2.2.2⟩

end Genson.AbsorbParity
