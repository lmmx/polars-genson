module

public import Genson.Syntax
public import Genson.Reference
public import Genson.Layer2

/-!
# `Genson.Avro`: Avro Conversion Boundary (`genson-core` + `avrotize 0.2.0`)

Strictly separates three layers:
1. **Layer A (`prepareForAvro`, kernel-proved):** Exact mirror of shipped
   `genson-core/src/schema/core.rs:209-330` (`type_empty_array_items_as_null` and
   `keep_empty_objects_as_records`), including universal elimination of untyped
   arrays and empty objects, universal idempotence, acceptance preservation,
   scalar-wrap soundness, and two shipped counterexamples:
   - `ce_prepareForAvro_misses_nullable_empty_array` (`core.rs:289` bug on `["null", "array"]`).
   - `ce_prepareForAvro_passes_non_commutative` (`f2 ∘ f1 ≠ f1 ∘ f2`).
2. **Layer B (`toAvroCore` + `avroToArrowType` + `avroToPolarsType`, kernel-proved pure model):**
   Reconciled against `avrotize 0.2.0` source (`integer ↦ int`, `number ↦ float`, optional fields
   prepend `null` without default, `union_members` flattening/dedup, and `GENERIC_TYPE` leading
   prefix `["null", "boolean", ...]`) and `genson-core/src/parquet.rs:525-603`
   (`int|long ↦ Int64`, `float|double ↦ Float64`, union picks first non-null branch).
   Note: `avroGenericType` models the leading primitive prefix (`null, boolean, int, string`)
   of `avrotize 0.2.0`'s 10-element 3-level `GENERIC_TYPE` (`src/common/generic.rs:13-38`),
   whose first non-null branch is `"boolean"`.
3. **Layer C (`AvrotizeExternalContract`, ZERO `axiom` declarations):**
   Explicit structure encoding the external boundary of `avrotize 0.2.0`
   (`genson-core/src/schema/core.rs:219-225`):
   - H1 (`h1_clean_on_prepared`): on clean prepared schemas, `impl` yields `avroClean`.
   - H2 (`h2_shape_agrees_up_to_record_names`): on clean prepared schemas, `impl` agrees
     with `toAvroCore` up to record `name` sanitization (`avroSameShape`).
     (Outside this clean fragment, `avrotize 0.2.0` may emit string `.ref` references for
     duplicate records, which `avro_to_arrow_type` rejects — proved in `avroToArrowType_none_of_ref`.)
   - H3 (`h3_generic_first_non_null_boolean`): untyped `{}` maps to a union whose first
     non-null branch lowers to Arrow `Boolean` (`GENERIC_TYPE` leading `"boolean"`).
   - Documented scope assumptions outside the core model (not encoded as axioms):
     root wrapping for arrays/maps/empty records, ignoring local `base_uri`, and nesting
     depth `< 40` to avoid `avrotize`'s generic cutoff.
   No Lean `axiom` is declared anywhere in this module.
-/

@[expose] public section

namespace Genson.Avro

open Genson.Ref

/-! ## Layer A: Exact `prepareForAvro` (`genson-core/src/schema/core.rs:209-330`) -/

/-- Exact `is_untyped_array` (`core.rs:288-293`):
    **BUG:** checks only string `"type": "array"`, missing nullable `["null", "array"]`. -/
def isUntypedArray : JSchema → Bool
  | .array false (.some .empty) _ => true
  | _ => false

/-- Exact `is_empty_object` (`core.rs:275-285`): handles `"object"` in single or list form
    whenever `properties`, `patternProperties`, and `additionalProperties` are all absent. -/
def isEmptyObject : JSchema → Bool
  | .typeOnly ts => ts.contains .object
  | .record _ .none _ _ => true
  | .multiType ts .none _ _ .none _ => ts.contains .object
  | _ => false

mutual
/-- Recursive absence of any `isUntypedArray` node (mirrors `core.rs:288-293`). -/
def noUntypedArray : JSchema → Bool
  | .empty => true
  | .typeOnly _ => true
  | .array false .none _ => true
  | .array false (.some .empty) _ => false
  | .array false (.some it) _ => noUntypedArray it
  | .array true it _ => noUntypedArraySchemaOpt it
  | .record _ ps _ _ => noUntypedArrayPropsOpt ps
  | .map _ v _ => noUntypedArray v
  | .multiType _ ps _ it ap _ =>
      noUntypedArrayPropsOpt ps && noUntypedArraySchemaOpt it && noUntypedArraySchemaOpt ap
  | .anyOf bs => noUntypedArrayList bs

def noUntypedArraySchemaOpt : JSchemaOpt → Bool
  | .none => true
  | .some s => noUntypedArray s

def noUntypedArrayPropsOpt : SchemaPropsOpt → Bool
  | .none => true
  | .some p => noUntypedArrayProps p

def noUntypedArrayProps : SchemaProps → Bool
  | .nil => true
  | .cons _ v t => noUntypedArray v && noUntypedArrayProps t

def noUntypedArrayList : SchemaList → Bool
  | .nil => true
  | .cons h t => noUntypedArray h && noUntypedArrayList t
end

mutual
/-- Recursive absence of any `isEmptyObject` node (mirrors `core.rs:275-285`). -/
def noEmptyObject : JSchema → Bool
  | .empty => true
  | .typeOnly ts => !ts.contains .object
  | .array _ it _ => noEmptyObjectSchemaOpt it
  | .record _ .none _ _ => false
  | .record _ (.some ps) _ _ => noEmptyObjectProps ps
  | .map _ v _ => noEmptyObject v
  | .multiType ts .none _ it .none _ =>
      !ts.contains .object && noEmptyObjectSchemaOpt it
  | .multiType _ ps _ it ap _ =>
      noEmptyObjectPropsOpt ps && noEmptyObjectSchemaOpt it && noEmptyObjectSchemaOpt ap
  | .anyOf bs => noEmptyObjectList bs

def noEmptyObjectSchemaOpt : JSchemaOpt → Bool
  | .none => true
  | .some s => noEmptyObject s

def noEmptyObjectPropsOpt : SchemaPropsOpt → Bool
  | .none => true
  | .some p => noEmptyObjectProps p

def noEmptyObjectProps : SchemaProps → Bool
  | .nil => true
  | .cons _ v t => noEmptyObject v && noEmptyObjectProps t

def noEmptyObjectList : SchemaList → Bool
  | .nil => true
  | .cons h t => noEmptyObject h && noEmptyObjectList t
end

/-- Extract scalar type atoms from a branch iff it is a single-keyword `{"type": ...}` schema
    (`core.rs:300-316`). -/
def branchScalars : JSchema → List TypeAtom
  | .typeOnly ts => ts.filter TypeAtom.isScalar
  | _ => []

/-- Collect deduplicated first-seen scalar atoms across `anyOf` branches (`core.rs:299-316`). -/
def collectAnyOfScalars (bs : List JSchema) : List TypeAtom :=
  bs.foldl (fun acc b =>
    (branchScalars b).foldl (fun a t => if a.contains t then a else a ++ [t]) acc) []

/-- Exact `type_empty_array_items_by_scalars` (`core.rs:298-329`) on lists. -/
def typeEmptyArrayItemsByScalars (bs : List JSchema) : List JSchema :=
  match collectAnyOfScalars bs with
  | [] => bs
  | scalars =>
      let items := JSchema.typeOnly scalars
      bs.map (fun b =>
        match b with
        | .array false (.some .empty) kw => .array false (.some items) kw
        | other => other)

mutual
/-- Exact `type_empty_array_items_as_null` (`core.rs:238-252`). -/
def typeEmptyArrayItemsAsNull : JSchema → JSchema
  | .empty => .empty
  | .typeOnly ts => .typeOnly ts
  | .array nb .none kw => .array nb .none kw
  | .array false (.some .empty) kw => .array false (.some (.typeOnly [.null])) kw
  | .array false (.some it) kw => .array false (.some (typeEmptyArrayItemsAsNull it)) kw
  | .array true (.some it) kw => .array true (.some (typeEmptyArrayItemsAsNull it)) kw
  | .record nb ps req kw => .record nb (typeEmptyPropsOpt ps) req kw
  | .map nb v kw => .map nb (typeEmptyArrayItemsAsNull v) kw
  | .multiType ts ps req it ap kw =>
      .multiType ts (typeEmptyPropsOpt ps) req (typeEmptySchemaOpt it) (typeEmptySchemaOpt ap) kw
  | .anyOf bs =>
      match collectAnyOfScalars bs.toList with
      | [] => .anyOf (typeEmptyList bs)
      | scalars => .anyOf (typeEmptyListWithScalars (.typeOnly scalars) bs)

def typeEmptySchemaOpt : JSchemaOpt → JSchemaOpt
  | .none => .none
  | .some s => .some (typeEmptyArrayItemsAsNull s)

def typeEmptyPropsOpt : SchemaPropsOpt → SchemaPropsOpt
  | .none => .none
  | .some p => .some (typeEmptyProps p)

def typeEmptyProps : SchemaProps → SchemaProps
  | .nil => .nil
  | .cons k v t => .cons k (typeEmptyArrayItemsAsNull v) (typeEmptyProps t)

def typeEmptyList : SchemaList → SchemaList
  | .nil => .nil
  | .cons h t => .cons (typeEmptyArrayItemsAsNull h) (typeEmptyList t)

def typeEmptyListWithScalars (items : JSchema) : SchemaList → SchemaList
  | .nil => .nil
  | .cons (.array false (.some .empty) kw) t =>
      .cons (.array false (.some items) kw) (typeEmptyListWithScalars items t)
  | .cons h t =>
      .cons (typeEmptyArrayItemsAsNull h) (typeEmptyListWithScalars items t)
end

mutual
/-- Exact `keep_empty_objects_as_records` (`core.rs:261-272`). -/
def keepEmptyObjectsAsRecords : JSchema → JSchema
  | .empty => .empty
  | .typeOnly ts =>
      if ts.contains .object then
        if ts == [.object] then .record false (.some .nil) none (defaultRecordKwOrder true false)
        else if ts == [.null, .object] || ts == [.object, .null] then
          .record true (.some .nil) none (defaultRecordKwOrder true false)
        else .multiType ts (.some .nil) none .none .none (defaultRecordKwOrder true false)
      else .typeOnly ts
  | .array nb it kw => .array nb (keepEmptySchemaOpt it) kw
  | .record nb .none req kw =>
      let kw' := if kw.contains "properties" then kw else kw ++ ["properties"]
      .record nb (.some .nil) req kw'
  | .record nb (.some ps) req kw => .record nb (.some (keepEmptyProps ps)) req kw
  | .map nb v kw => .map nb (keepEmptyObjectsAsRecords v) kw
  | .multiType ts .none req it .none kw =>
      if ts.contains .object then
        let kw' := if kw.contains "properties" then kw else kw ++ ["properties"]
        .multiType ts (.some .nil) req (keepEmptySchemaOpt it) .none kw'
      else
        .multiType ts .none req (keepEmptySchemaOpt it) .none kw
  | .multiType ts ps req it ap kw =>
      .multiType ts (keepEmptyPropsOpt ps) req (keepEmptySchemaOpt it) (keepEmptySchemaOpt ap) kw
  | .anyOf bs => .anyOf (keepEmptyList bs)

def keepEmptySchemaOpt : JSchemaOpt → JSchemaOpt
  | .none => .none
  | .some s => .some (keepEmptyObjectsAsRecords s)

def keepEmptyPropsOpt : SchemaPropsOpt → SchemaPropsOpt
  | .none => .none
  | .some p => .some (keepEmptyProps p)

def keepEmptyProps : SchemaProps → SchemaProps
  | .nil => .nil
  | .cons k v t => .cons k (keepEmptyObjectsAsRecords v) (keepEmptyProps t)

def keepEmptyList : SchemaList → SchemaList
  | .nil => .nil
  | .cons h t => .cons (keepEmptyObjectsAsRecords h) (keepEmptyList t)
end

/-- Exact shipped `prepareForAvro = f2 ∘ f1` (`core.rs:217-218`). -/
def prepareForAvro (s : JSchema) : JSchema :=
  keepEmptyObjectsAsRecords (typeEmptyArrayItemsAsNull s)

/-! ### Layer A Universal Proofs & Counterexamples -/

theorem typeEmptyArrayItemsAsNull_ne_empty (s : JSchema) (h : s ≠ .empty) :
    typeEmptyArrayItemsAsNull s ≠ .empty := by
  cases s with
  | empty => exact absurd rfl h
  | typeOnly _ => simp [typeEmptyArrayItemsAsNull]
  | array nb it _ =>
      cases nb <;> cases it with
      | none => simp [typeEmptyArrayItemsAsNull]
      | some inner =>
          cases inner <;> simp [typeEmptyArrayItemsAsNull]
  | record _ _ _ _ => simp [typeEmptyArrayItemsAsNull]
  | map _ _ _ => simp [typeEmptyArrayItemsAsNull]
  | multiType _ _ _ _ _ _ => simp [typeEmptyArrayItemsAsNull]
  | anyOf bs =>
      rw [typeEmptyArrayItemsAsNull.eq_def]
      dsimp only
      cases collectAnyOfScalars bs.toList <;> simp

theorem keepEmptyObjectsAsRecords_ne_empty (s : JSchema) (h : s ≠ .empty) :
    keepEmptyObjectsAsRecords s ≠ .empty := by
  cases s with
  | empty => exact absurd rfl h
  | typeOnly ts =>
      rw [keepEmptyObjectsAsRecords.eq_def]
      by_cases ht : ts.contains .object = true
      · simp only [ht, ↓reduceIte]
        split <;> simp
        split <;> simp
      · simp [ht]
  | array _ _ _ => simp [keepEmptyObjectsAsRecords]
  | record _ ps _ _ =>
      cases ps <;> simp [keepEmptyObjectsAsRecords]
  | map _ _ _ => simp [keepEmptyObjectsAsRecords]
  | multiType ts ps _ _ ap _ =>
      cases ps <;> cases ap <;> simp [keepEmptyObjectsAsRecords]
      split <;> simp
  | anyOf _ => simp [keepEmptyObjectsAsRecords]

mutual
theorem noUntypedArray_typeEmptyArrayItemsAsNull : ∀ s : JSchema,
    noUntypedArray (typeEmptyArrayItemsAsNull s) = true
  | .empty => rfl
  | .typeOnly _ => rfl
  | .array nb .none _ => by cases nb <;> rfl
  | .array false (.some .empty) _ => rfl
  | .array true (.some .empty) _ => rfl
  | .array false (.some it) kw => by
      cases it with
      | empty => rfl
      | typeOnly _ => rfl
      | array nb2 it2 kw2 =>
          have ih := noUntypedArray_typeEmptyArrayItemsAsNull (.array nb2 it2 kw2)
          have hne := typeEmptyArrayItemsAsNull_ne_empty (.array nb2 it2 kw2) (by intro h; cases h)
          change noUntypedArray (.array false (.some (typeEmptyArrayItemsAsNull (.array nb2 it2 kw2))) kw) = true
          cases hOut : typeEmptyArrayItemsAsNull (.array nb2 it2 kw2) with
          | empty => exact absurd hOut hne
          | _ => rw [hOut] at ih; exact ih
      | record nb2 ps2 req2 kw2 =>
          simpa [typeEmptyArrayItemsAsNull, noUntypedArray] using
            noUntypedArrayPropsOpt_typeEmptyPropsOpt ps2
      | map nb2 v2 kw2 =>
          simpa [typeEmptyArrayItemsAsNull, noUntypedArray] using
            noUntypedArray_typeEmptyArrayItemsAsNull v2
      | multiType ts2 ps2 req2 it2 ap2 kw2 =>
          simp only [typeEmptyArrayItemsAsNull, noUntypedArray, Bool.and_eq_true]
          exact ⟨⟨noUntypedArrayPropsOpt_typeEmptyPropsOpt ps2,
                  noUntypedArraySchemaOpt_typeEmptySchemaOpt it2⟩,
                 noUntypedArraySchemaOpt_typeEmptySchemaOpt ap2⟩
      | anyOf bs2 =>
          have ih := noUntypedArray_typeEmptyArrayItemsAsNull (.anyOf bs2)
          have hne := typeEmptyArrayItemsAsNull_ne_empty (.anyOf bs2) (by intro h; cases h)
          change noUntypedArray (.array false (.some (typeEmptyArrayItemsAsNull (.anyOf bs2))) kw) = true
          cases hOut : typeEmptyArrayItemsAsNull (.anyOf bs2) with
          | empty => exact absurd hOut hne
          | _ => rw [hOut] at ih; exact ih
  | .array true (.some it) kw => by
      simpa [typeEmptyArrayItemsAsNull, noUntypedArray, noUntypedArraySchemaOpt] using
        noUntypedArray_typeEmptyArrayItemsAsNull it
  | .record _ ps _ _ =>
      by simpa [typeEmptyArrayItemsAsNull, noUntypedArray] using
        noUntypedArrayPropsOpt_typeEmptyPropsOpt ps
  | .map _ v _ =>
      by simpa [typeEmptyArrayItemsAsNull, noUntypedArray] using
        noUntypedArray_typeEmptyArrayItemsAsNull v
  | .multiType _ ps _ it ap _ => by
      simp only [typeEmptyArrayItemsAsNull, noUntypedArray, Bool.and_eq_true]
      exact ⟨⟨noUntypedArrayPropsOpt_typeEmptyPropsOpt ps,
              noUntypedArraySchemaOpt_typeEmptySchemaOpt it⟩,
             noUntypedArraySchemaOpt_typeEmptySchemaOpt ap⟩
  | .anyOf bs => by
      rw [typeEmptyArrayItemsAsNull.eq_def]
      dsimp only
      cases collectAnyOfScalars bs.toList with
      | nil => exact noUntypedArrayList_typeEmptyList bs
      | cons sc scs => exact noUntypedArrayList_typeEmptyListWithScalars (sc :: scs) bs

theorem noUntypedArraySchemaOpt_typeEmptySchemaOpt : ∀ o : JSchemaOpt,
    noUntypedArraySchemaOpt (typeEmptySchemaOpt o) = true
  | .none => rfl
  | .some s => noUntypedArray_typeEmptyArrayItemsAsNull s

theorem noUntypedArrayPropsOpt_typeEmptyPropsOpt : ∀ o : SchemaPropsOpt,
    noUntypedArrayPropsOpt (typeEmptyPropsOpt o) = true
  | .none => rfl
  | .some p => noUntypedArrayProps_typeEmptyProps p

theorem noUntypedArrayProps_typeEmptyProps : ∀ ps : SchemaProps,
    noUntypedArrayProps (typeEmptyProps ps) = true
  | .nil => rfl
  | .cons _ v t => by
      simp [typeEmptyProps, noUntypedArrayProps,
        noUntypedArray_typeEmptyArrayItemsAsNull v,
        noUntypedArrayProps_typeEmptyProps t]

theorem noUntypedArrayList_typeEmptyList : ∀ bs : SchemaList,
    noUntypedArrayList (typeEmptyList bs) = true
  | .nil => rfl
  | .cons h t => by
      simp [typeEmptyList, noUntypedArrayList,
        noUntypedArray_typeEmptyArrayItemsAsNull h,
        noUntypedArrayList_typeEmptyList t]

theorem noUntypedArrayList_typeEmptyListWithScalars (sc : List TypeAtom) : ∀ bs : SchemaList,
    noUntypedArrayList (typeEmptyListWithScalars (.typeOnly sc) bs) = true
  | .nil => rfl
  | .cons (.array false (.some .empty) _) t => by
      simp [typeEmptyListWithScalars, noUntypedArrayList, noUntypedArray,
        noUntypedArrayList_typeEmptyListWithScalars sc t]
  | .cons h t => by
      have hh := noUntypedArray_typeEmptyArrayItemsAsNull h
      have ht := noUntypedArrayList_typeEmptyListWithScalars sc t
      cases h with
      | array nb it kw =>
          cases nb with
          | true => simp [typeEmptyListWithScalars, noUntypedArrayList, hh, ht]
          | false =>
              cases it with
              | none => simp [typeEmptyListWithScalars, noUntypedArrayList, hh, ht]
              | some inner =>
                  cases inner <;> simp [typeEmptyListWithScalars, noUntypedArrayList, noUntypedArray, hh, ht]
      | _ => simp [typeEmptyListWithScalars, noUntypedArrayList, hh, ht]
end

mutual
theorem noUntypedArray_keepEmptyObjectsAsRecords : ∀ s : JSchema,
    noUntypedArray s = true → noUntypedArray (keepEmptyObjectsAsRecords s) = true
  | .empty, _ => rfl
  | .typeOnly ts, _ => by
      rw [keepEmptyObjectsAsRecords.eq_def]
      by_cases ht : ts.contains .object = true
      · simp only [ht, ↓reduceIte]
        split <;> simp [noUntypedArray, noUntypedArrayPropsOpt, noUntypedArrayProps]
        split <;> simp [noUntypedArray, noUntypedArrayPropsOpt, noUntypedArrayProps, noUntypedArraySchemaOpt]
      · simp [ht, noUntypedArray]
  | .array nb .none _, _ => by cases nb <;> rfl
  | .array false (.some .empty) _, h => by simp [noUntypedArray] at h
  | .array true (.some .empty) _, _ => rfl
  | .array nb (.some it) kw, h => by
      cases nb with
      | true =>
          simpa [keepEmptyObjectsAsRecords, keepEmptySchemaOpt, noUntypedArray, noUntypedArraySchemaOpt] using
            noUntypedArray_keepEmptyObjectsAsRecords it (by simpa [noUntypedArray, noUntypedArraySchemaOpt] using h)
      | false =>
          have hne : it ≠ .empty := by
            intro he; subst he; simp [noUntypedArray] at h
          have hIt : noUntypedArray it = true := by
            cases it with
            | empty => exact absurd rfl hne
            | _ => exact h
          have ih := noUntypedArray_keepEmptyObjectsAsRecords it hIt
          have hk := keepEmptyObjectsAsRecords_ne_empty it hne
          rw [keepEmptyObjectsAsRecords.eq_def]
          simp only [keepEmptySchemaOpt]
          cases hOut : keepEmptyObjectsAsRecords it with
          | empty => exact absurd hOut hk
          | _ => rw [hOut] at ih; exact ih
  | .record _ ps _ _, h => by
      cases ps with
      | none => simp [keepEmptyObjectsAsRecords, noUntypedArray, noUntypedArrayPropsOpt, noUntypedArrayProps]
      | some p =>
          simpa [keepEmptyObjectsAsRecords, noUntypedArray, noUntypedArrayPropsOpt] using
            noUntypedArrayProps_keepEmptyProps p (by simpa [noUntypedArray, noUntypedArrayPropsOpt] using h)
  | .map _ v _, h =>
      by simpa [keepEmptyObjectsAsRecords, noUntypedArray] using
        noUntypedArray_keepEmptyObjectsAsRecords v (by simpa [noUntypedArray] using h)
  | .multiType ts ps _ it ap _, h => by
      simp only [noUntypedArray, Bool.and_eq_true] at h
      cases ps <;> cases ap
      · rw [keepEmptyObjectsAsRecords.eq_def]
        by_cases ht : ts.contains .object = true
        · simp [ht, noUntypedArray, noUntypedArrayPropsOpt, noUntypedArrayProps, noUntypedArraySchemaOpt,
            noUntypedArraySchemaOpt_keepEmptySchemaOpt it h.1.2]
        · simp [ht, noUntypedArray, noUntypedArrayPropsOpt, noUntypedArraySchemaOpt,
            noUntypedArraySchemaOpt_keepEmptySchemaOpt it h.1.2]
      · simp [keepEmptyObjectsAsRecords, keepEmptyPropsOpt, keepEmptySchemaOpt,
          noUntypedArray, noUntypedArrayPropsOpt, noUntypedArraySchemaOpt,
          noUntypedArraySchemaOpt_keepEmptySchemaOpt it h.1.2,
          noUntypedArray_keepEmptyObjectsAsRecords _ h.2]
      · simp [keepEmptyObjectsAsRecords, keepEmptyPropsOpt, keepEmptySchemaOpt,
          noUntypedArray, noUntypedArrayPropsOpt, noUntypedArraySchemaOpt,
          noUntypedArrayProps_keepEmptyProps _ h.1.1,
          noUntypedArraySchemaOpt_keepEmptySchemaOpt it h.1.2]
      · simp [keepEmptyObjectsAsRecords, keepEmptyPropsOpt, keepEmptySchemaOpt,
          noUntypedArray, noUntypedArrayPropsOpt, noUntypedArraySchemaOpt,
          noUntypedArrayProps_keepEmptyProps _ h.1.1,
          noUntypedArraySchemaOpt_keepEmptySchemaOpt it h.1.2,
          noUntypedArray_keepEmptyObjectsAsRecords _ h.2]
  | .anyOf bs, h =>
      by simpa [keepEmptyObjectsAsRecords, noUntypedArray] using
        noUntypedArrayList_keepEmptyList bs (by simpa [noUntypedArray] using h)

theorem noUntypedArraySchemaOpt_keepEmptySchemaOpt : ∀ o : JSchemaOpt,
    noUntypedArraySchemaOpt o = true → noUntypedArraySchemaOpt (keepEmptySchemaOpt o) = true
  | .none, _ => rfl
  | .some s, h => noUntypedArray_keepEmptyObjectsAsRecords s h

theorem noUntypedArrayPropsOpt_keepEmptyPropsOpt : ∀ o : SchemaPropsOpt,
    noUntypedArrayPropsOpt o = true → noUntypedArrayPropsOpt (keepEmptyPropsOpt o) = true
  | .none, _ => rfl
  | .some p, h => noUntypedArrayProps_keepEmptyProps p h

theorem noUntypedArrayProps_keepEmptyProps : ∀ ps : SchemaProps,
    noUntypedArrayProps ps = true → noUntypedArrayProps (keepEmptyProps ps) = true
  | .nil, _ => rfl
  | .cons _ v t, h => by
      simp only [noUntypedArrayProps, Bool.and_eq_true] at h
      simp [keepEmptyProps, noUntypedArrayProps,
        noUntypedArray_keepEmptyObjectsAsRecords v h.1,
        noUntypedArrayProps_keepEmptyProps t h.2]

theorem noUntypedArrayList_keepEmptyList : ∀ bs : SchemaList,
    noUntypedArrayList bs = true → noUntypedArrayList (keepEmptyList bs) = true
  | .nil, _ => rfl
  | .cons h t, hh => by
      simp only [noUntypedArrayList, Bool.and_eq_true] at hh
      simp [keepEmptyList, noUntypedArrayList,
        noUntypedArray_keepEmptyObjectsAsRecords h hh.1,
        noUntypedArrayList_keepEmptyList t hh.2]
end

theorem noUntypedArray_prepareForAvro (s : JSchema) :
    noUntypedArray (prepareForAvro s) = true :=
  noUntypedArray_keepEmptyObjectsAsRecords _ (noUntypedArray_typeEmptyArrayItemsAsNull s)

mutual
theorem noEmptyObject_keepEmptyObjectsAsRecords : ∀ s : JSchema,
    noEmptyObject (keepEmptyObjectsAsRecords s) = true
  | .empty => rfl
  | .typeOnly ts => by
      rw [keepEmptyObjectsAsRecords.eq_def]
      by_cases ht : ts.contains .object = true
      · simp only [ht, ↓reduceIte]
        split <;> simp [noEmptyObject, noEmptyObjectProps]
        split <;> simp [noEmptyObject, noEmptyObjectProps, noEmptyObjectPropsOpt, noEmptyObjectSchemaOpt]
      · simp [ht, noEmptyObject]
  | .array _ it _ =>
      by simpa [keepEmptyObjectsAsRecords, noEmptyObject] using
        noEmptyObjectSchemaOpt_keepEmptySchemaOpt it
  | .record _ .none _ _ => by simp [keepEmptyObjectsAsRecords, noEmptyObject, noEmptyObjectProps]
  | .record _ (.some ps) _ _ =>
      by simpa [keepEmptyObjectsAsRecords, noEmptyObject] using
        noEmptyObjectProps_keepEmptyProps ps
  | .map _ v _ =>
      by simpa [keepEmptyObjectsAsRecords, noEmptyObject] using
        noEmptyObject_keepEmptyObjectsAsRecords v
  | .multiType ts ps _ it ap _ => by
      cases ps <;> cases ap
      · rw [keepEmptyObjectsAsRecords.eq_def]
        by_cases ht : ts.contains .object = true
        · simp [ht, noEmptyObject, noEmptyObjectPropsOpt, noEmptyObjectProps, noEmptyObjectSchemaOpt,
            noEmptyObjectSchemaOpt_keepEmptySchemaOpt it]
        · simp [ht, noEmptyObject, noEmptyObjectSchemaOpt_keepEmptySchemaOpt it]
      · simp [keepEmptyObjectsAsRecords, keepEmptyPropsOpt, keepEmptySchemaOpt,
          noEmptyObject, noEmptyObjectPropsOpt, noEmptyObjectSchemaOpt,
          noEmptyObjectSchemaOpt_keepEmptySchemaOpt it,
          noEmptyObject_keepEmptyObjectsAsRecords _]
      · simp [keepEmptyObjectsAsRecords, keepEmptyPropsOpt, keepEmptySchemaOpt,
          noEmptyObject, noEmptyObjectPropsOpt, noEmptyObjectSchemaOpt,
          noEmptyObjectProps_keepEmptyProps _,
          noEmptyObjectSchemaOpt_keepEmptySchemaOpt it]
      · simp [keepEmptyObjectsAsRecords, keepEmptyPropsOpt, keepEmptySchemaOpt,
          noEmptyObject, noEmptyObjectPropsOpt, noEmptyObjectSchemaOpt,
          noEmptyObjectProps_keepEmptyProps _,
          noEmptyObjectSchemaOpt_keepEmptySchemaOpt it,
          noEmptyObject_keepEmptyObjectsAsRecords _]
  | .anyOf bs =>
      by simpa [keepEmptyObjectsAsRecords, noEmptyObject] using
        noEmptyObjectList_keepEmptyList bs

theorem noEmptyObjectSchemaOpt_keepEmptySchemaOpt : ∀ o : JSchemaOpt,
    noEmptyObjectSchemaOpt (keepEmptySchemaOpt o) = true
  | .none => rfl
  | .some s => noEmptyObject_keepEmptyObjectsAsRecords s

theorem noEmptyObjectPropsOpt_keepEmptyPropsOpt : ∀ o : SchemaPropsOpt,
    noEmptyObjectPropsOpt (keepEmptyPropsOpt o) = true
  | .none => rfl
  | .some p => noEmptyObjectProps_keepEmptyProps p

theorem noEmptyObjectProps_keepEmptyProps : ∀ ps : SchemaProps,
    noEmptyObjectProps (keepEmptyProps ps) = true
  | .nil => rfl
  | .cons _ v t => by
      simp [keepEmptyProps, noEmptyObjectProps,
        noEmptyObject_keepEmptyObjectsAsRecords v,
        noEmptyObjectProps_keepEmptyProps t]

theorem noEmptyObjectList_keepEmptyList : ∀ bs : SchemaList,
    noEmptyObjectList (keepEmptyList bs) = true
  | .nil => rfl
  | .cons h t => by
      simp [keepEmptyList, noEmptyObjectList,
        noEmptyObject_keepEmptyObjectsAsRecords h,
        noEmptyObjectList_keepEmptyList t]
end

theorem noEmptyObject_prepareForAvro (s : JSchema) :
    noEmptyObject (prepareForAvro s) = true :=
  noEmptyObject_keepEmptyObjectsAsRecords _

mutual
theorem typeEmptyArrayItemsAsNull_eq_self_of_noUntypedArray : ∀ s : JSchema,
    noUntypedArray s = true → typeEmptyArrayItemsAsNull s = s
  | .empty, _ => rfl
  | .typeOnly _, _ => rfl
  | .array nb .none _, _ => by cases nb <;> rfl
  | .array false (.some .empty) _, h => by simp [noUntypedArray] at h
  | .array true (.some .empty) _, _ => rfl
  | .array false (.some it) _, h => by
      cases it with
      | empty => simp [noUntypedArray] at h
      | typeOnly _ => rfl
      | array nb2 it2 kw2 =>
          have ih := typeEmptyArrayItemsAsNull_eq_self_of_noUntypedArray (.array nb2 it2 kw2) h
          simp [typeEmptyArrayItemsAsNull, ih]
      | record nb2 ps2 req2 kw2 =>
          simp [typeEmptyArrayItemsAsNull,
            typeEmptyPropsOpt_eq_self_of_noUntypedArray ps2 (by simpa [noUntypedArray] using h)]
      | map nb2 v2 kw2 =>
          simp [typeEmptyArrayItemsAsNull,
            typeEmptyArrayItemsAsNull_eq_self_of_noUntypedArray v2 (by simpa [noUntypedArray] using h)]
      | multiType ts2 ps2 req2 it2 ap2 kw2 =>
          simp only [noUntypedArray, Bool.and_eq_true] at h
          simp [typeEmptyArrayItemsAsNull,
            typeEmptyPropsOpt_eq_self_of_noUntypedArray ps2 h.1.1,
            typeEmptySchemaOpt_eq_self_of_noUntypedArray it2 h.1.2,
            typeEmptySchemaOpt_eq_self_of_noUntypedArray ap2 h.2]
      | anyOf bs2 =>
          have ih := typeEmptyArrayItemsAsNull_eq_self_of_noUntypedArray (.anyOf bs2) h
          exact congrArg (fun x => JSchema.array false (.some x) _) ih
  | .array true (.some it) _, h => by
      have ih := typeEmptyArrayItemsAsNull_eq_self_of_noUntypedArray it (by simpa [noUntypedArray, noUntypedArraySchemaOpt] using h)
      simp [typeEmptyArrayItemsAsNull, ih]
  | .record _ ps _ _, h => by
      simp [typeEmptyArrayItemsAsNull,
        typeEmptyPropsOpt_eq_self_of_noUntypedArray ps (by simpa [noUntypedArray] using h)]
  | .map _ v _, h => by
      simp [typeEmptyArrayItemsAsNull,
        typeEmptyArrayItemsAsNull_eq_self_of_noUntypedArray v (by simpa [noUntypedArray] using h)]
  | .multiType _ ps _ it ap _, h => by
      simp only [noUntypedArray, Bool.and_eq_true] at h
      simp [typeEmptyArrayItemsAsNull,
        typeEmptyPropsOpt_eq_self_of_noUntypedArray ps h.1.1,
        typeEmptySchemaOpt_eq_self_of_noUntypedArray it h.1.2,
        typeEmptySchemaOpt_eq_self_of_noUntypedArray ap h.2]
  | .anyOf bs, h => by
      rw [typeEmptyArrayItemsAsNull.eq_def]
      dsimp only
      cases collectAnyOfScalars bs.toList with
      | nil =>
          exact congrArg JSchema.anyOf (typeEmptyList_eq_self_of_noUntypedArray bs (by simpa [noUntypedArray] using h))
      | cons sc scs =>
          exact congrArg JSchema.anyOf (typeEmptyListWithScalars_eq_self_of_noUntypedArray (.typeOnly (sc :: scs)) bs (by simpa [noUntypedArray] using h))

theorem typeEmptySchemaOpt_eq_self_of_noUntypedArray : ∀ o : JSchemaOpt,
    noUntypedArraySchemaOpt o = true → typeEmptySchemaOpt o = o
  | .none, _ => rfl
  | .some s, h => by
      simp [typeEmptySchemaOpt, typeEmptyArrayItemsAsNull_eq_self_of_noUntypedArray s h]

theorem typeEmptyPropsOpt_eq_self_of_noUntypedArray : ∀ o : SchemaPropsOpt,
    noUntypedArrayPropsOpt o = true → typeEmptyPropsOpt o = o
  | .none, _ => rfl
  | .some p, h => by
      simp [typeEmptyPropsOpt, typeEmptyProps_eq_self_of_noUntypedArray p h]

theorem typeEmptyProps_eq_self_of_noUntypedArray : ∀ ps : SchemaProps,
    noUntypedArrayProps ps = true → typeEmptyProps ps = ps
  | .nil, _ => rfl
  | .cons _ v t, h => by
      simp only [noUntypedArrayProps, Bool.and_eq_true] at h
      simp [typeEmptyProps,
        typeEmptyArrayItemsAsNull_eq_self_of_noUntypedArray v h.1,
        typeEmptyProps_eq_self_of_noUntypedArray t h.2]

theorem typeEmptyList_eq_self_of_noUntypedArray : ∀ bs : SchemaList,
    noUntypedArrayList bs = true → typeEmptyList bs = bs
  | .nil, _ => rfl
  | .cons h t, hh => by
      simp only [noUntypedArrayList, Bool.and_eq_true] at hh
      simp [typeEmptyList,
        typeEmptyArrayItemsAsNull_eq_self_of_noUntypedArray h hh.1,
        typeEmptyList_eq_self_of_noUntypedArray t hh.2]

theorem typeEmptyListWithScalars_eq_self_of_noUntypedArray (items : JSchema) : ∀ bs : SchemaList,
    noUntypedArrayList bs = true → typeEmptyListWithScalars items bs = bs
  | .nil, _ => rfl
  | .cons (.array false (.some .empty) _) _, hh => by
      simp [noUntypedArrayList, noUntypedArray] at hh
  | .cons h t, hh => by
      simp only [noUntypedArrayList, Bool.and_eq_true] at hh
      have h1 := typeEmptyArrayItemsAsNull_eq_self_of_noUntypedArray h hh.1
      have h2 := typeEmptyListWithScalars_eq_self_of_noUntypedArray items t hh.2
      cases h with
      | array nb it kw =>
          cases nb with
          | true => simp [typeEmptyListWithScalars, h1, h2]
          | false =>
              cases it with
              | none => simp [typeEmptyListWithScalars, h1, h2]
              | some inner =>
                  cases inner with
                  | empty => simp [noUntypedArray] at hh
                  | _ => simp [typeEmptyListWithScalars, h1, h2]
      | _ => simp [typeEmptyListWithScalars, h1, h2]
end

mutual
theorem keepEmptyObjectsAsRecords_eq_self_of_noEmptyObject : ∀ s : JSchema,
    noEmptyObject s = true → keepEmptyObjectsAsRecords s = s
  | .empty, _ => rfl
  | .typeOnly ts, h => by
      have hno : ts.contains .object = false := by simpa [noEmptyObject] using h
      simp [keepEmptyObjectsAsRecords, hno]
  | .array _ it _, h => by
      simp [keepEmptyObjectsAsRecords,
        keepEmptySchemaOpt_eq_self_of_noEmptyObject it (by simpa [noEmptyObject] using h)]
  | .record _ .none _ _, h => by simp [noEmptyObject] at h
  | .record _ (.some ps) _ _, h => by
      simp [keepEmptyObjectsAsRecords,
        keepEmptyProps_eq_self_of_noEmptyObject ps (by simpa [noEmptyObject] using h)]
  | .map _ v _, h => by
      simp [keepEmptyObjectsAsRecords,
        keepEmptyObjectsAsRecords_eq_self_of_noEmptyObject v (by simpa [noEmptyObject] using h)]
  | .multiType ts ps _ it ap _, h => by
      cases ps <;> cases ap
      · simp only [noEmptyObject, Bool.and_eq_true, Bool.not_eq_true'] at h
        rw [keepEmptyObjectsAsRecords.eq_def]
        simp [h.1, keepEmptySchemaOpt_eq_self_of_noEmptyObject it h.2]
      · simp only [noEmptyObject, Bool.and_eq_true] at h
        simp [keepEmptyObjectsAsRecords, keepEmptyPropsOpt,
          keepEmptySchemaOpt_eq_self_of_noEmptyObject it h.1.2,
          keepEmptySchemaOpt_eq_self_of_noEmptyObject _ h.2]
      · simp only [noEmptyObject, Bool.and_eq_true] at h
        simp [keepEmptyObjectsAsRecords,
          keepEmptyPropsOpt_eq_self_of_noEmptyObject _ h.1.1,
          keepEmptySchemaOpt_eq_self_of_noEmptyObject it h.1.2,
          keepEmptySchemaOpt]
      · simp only [noEmptyObject, Bool.and_eq_true] at h
        simp [keepEmptyObjectsAsRecords,
          keepEmptyPropsOpt_eq_self_of_noEmptyObject _ h.1.1,
          keepEmptySchemaOpt_eq_self_of_noEmptyObject it h.1.2,
          keepEmptySchemaOpt_eq_self_of_noEmptyObject _ h.2]
  | .anyOf bs, h => by
      simp [keepEmptyObjectsAsRecords,
        keepEmptyList_eq_self_of_noEmptyObject bs (by simpa [noEmptyObject] using h)]

theorem keepEmptySchemaOpt_eq_self_of_noEmptyObject : ∀ o : JSchemaOpt,
    noEmptyObjectSchemaOpt o = true → keepEmptySchemaOpt o = o
  | .none, _ => rfl
  | .some s, h => by
      simp [keepEmptySchemaOpt, keepEmptyObjectsAsRecords_eq_self_of_noEmptyObject s h]

theorem keepEmptyPropsOpt_eq_self_of_noEmptyObject : ∀ o : SchemaPropsOpt,
    noEmptyObjectPropsOpt o = true → keepEmptyPropsOpt o = o
  | .none, _ => rfl
  | .some p, h => by
      simp [keepEmptyPropsOpt, keepEmptyProps_eq_self_of_noEmptyObject p h]

theorem keepEmptyProps_eq_self_of_noEmptyObject : ∀ ps : SchemaProps,
    noEmptyObjectProps ps = true → keepEmptyProps ps = ps
  | .nil, _ => rfl
  | .cons _ v t, h => by
      simp only [noEmptyObjectProps, Bool.and_eq_true] at h
      simp [keepEmptyProps,
        keepEmptyObjectsAsRecords_eq_self_of_noEmptyObject v h.1,
        keepEmptyProps_eq_self_of_noEmptyObject t h.2]

theorem keepEmptyList_eq_self_of_noEmptyObject : ∀ bs : SchemaList,
    noEmptyObjectList bs = true → keepEmptyList bs = bs
  | .nil, _ => rfl
  | .cons h t, hh => by
      simp only [noEmptyObjectList, Bool.and_eq_true] at hh
      simp [keepEmptyList,
        keepEmptyObjectsAsRecords_eq_self_of_noEmptyObject h hh.1,
        keepEmptyList_eq_self_of_noEmptyObject t hh.2]
end

theorem keepEmptyObjectsAsRecords_idempotent (s : JSchema) :
    keepEmptyObjectsAsRecords (keepEmptyObjectsAsRecords s) = keepEmptyObjectsAsRecords s :=
  keepEmptyObjectsAsRecords_eq_self_of_noEmptyObject _ (noEmptyObject_keepEmptyObjectsAsRecords s)

/-- Universal idempotence of `prepareForAvro` across all `JSchema` values. -/
theorem prepareForAvro_idempotent (s : JSchema) :
    prepareForAvro (prepareForAvro s) = prepareForAvro s := by
  change keepEmptyObjectsAsRecords (typeEmptyArrayItemsAsNull (prepareForAvro s)) = prepareForAvro s
  rw [typeEmptyArrayItemsAsNull_eq_self_of_noUntypedArray _ (noUntypedArray_prepareForAvro s)]
  exact keepEmptyObjectsAsRecords_idempotent _

theorem prepareForAvro_eliminates_empty_object (s : JSchema) (h : isEmptyObject s = true) :
    isEmptyObject (prepareForAvro s) = false := by
  cases s with
  | typeOnly ts =>
      have hObj : ts.contains .object = true := h
      rw [prepareForAvro, typeEmptyArrayItemsAsNull.eq_def, keepEmptyObjectsAsRecords.eq_def]
      simp only [hObj, ↓reduceIte]
      split
      · rfl
      · split <;> rfl
  | record nb ps req kw =>
      cases ps with
      | none =>
          simp [prepareForAvro, typeEmptyArrayItemsAsNull, typeEmptyPropsOpt,
            keepEmptyObjectsAsRecords, isEmptyObject]
      | some _ => simp [isEmptyObject] at h
  | multiType ts ps req it ap kw =>
      cases ps with
      | some _ => simp [isEmptyObject] at h
      | none =>
          cases ap with
          | some _ => simp [isEmptyObject] at h
          | none =>
              have hObj : ts.contains .object = true := h
              simp [prepareForAvro, typeEmptyArrayItemsAsNull, typeEmptyPropsOpt,
                typeEmptySchemaOpt, keepEmptyObjectsAsRecords, hObj, isEmptyObject]
  | _ => simp [isEmptyObject] at h

theorem prepareForAvro_preserves_empty_array_and_empty_obj_accepts :
    let arrEmpty := JSchema.array false (.some .empty) (defaultArrayKwOrder true)
    let objEmpty := JSchema.typeOnly [.object]
    acceptsBase (prepareForAvro arrEmpty) (.arr .nil) = true ∧
    acceptsBase (prepareForAvro objEmpty) (.obj .nil) = true := by
  constructor
  · change acceptsBase (.array false (.some (.typeOnly [.null])) (defaultArrayKwOrder true)) (.arr .nil) = true
    rw [acceptsBase.eq_def]
    simp [acceptsAllList.eq_def]
  · change acceptsBase (.record false (.some .nil) none (defaultRecordKwOrder true false)) (.obj .nil) = true
    rw [acceptsBase.eq_def]
    simp [acceptsObjFields.eq_def]

theorem typeEmptyArrayItems_scalar_wrap_sound (s : String) :
    let bs := [JSchema.array false (.some .empty) (defaultArrayKwOrder true), .typeOnly [.string]]
    let typed := typeEmptyArrayItemsByScalars bs
    (match typed with
     | .array _ (.some it) _ :: _ =>
         acceptsBase (.array false (.some it) (defaultArrayKwOrder true)) (.arr (.cons (.str s) .nil)) = true
     | _ => False) := by
  change acceptsBase (.array false (.some (.typeOnly [.string])) (defaultArrayKwOrder true))
    (.arr (.cons (.str s) .nil)) = true
  rw [acceptsBase.eq_def]
  simp only [acceptsAllList.eq_def, Bool.and_eq_true, and_true]
  rw [acceptsBase.eq_def]
  simp [matchesTypeAtom]

/-- **CONFIRMED BUG (`core.rs:289`):** `is_untyped_array` checks only string `"type": "array"`,
    missing nullable empty arrays `{"type": ["null", "array"], "items": {}}`. -/
theorem ce_prepareForAvro_misses_nullable_empty_array :
    let s := JSchema.array true (.some .empty) (defaultArrayKwOrder true)
    isUntypedArray s = false ∧
    prepareForAvro s = s := by
  constructor <;> rfl

/-- **Non-commutativity (`f2 ∘ f1 ≠ f1 ∘ f2`):** on `anyOf([array({}), ["object","string"]])`,
    running `f1` first extracts `"string"` (single-keyword branch), whereas running `f2` first
    adds `"properties": {}` (making it `multiType`), blocking extraction so `items` becomes `"null"`. -/
theorem ce_prepareForAvro_passes_non_commutative :
    let s := JSchema.anyOf (.cons (.array false (.some .empty) (defaultArrayKwOrder true))
      (.cons (.typeOnly [.object, .string]) .nil))
    keepEmptyObjectsAsRecords (typeEmptyArrayItemsAsNull s) ≠
    typeEmptyArrayItemsAsNull (keepEmptyObjectsAsRecords s) := by
  intro s h
  have h1 : keepEmptyObjectsAsRecords (typeEmptyArrayItemsAsNull s) =
      .anyOf (.cons (.array false (.some (.typeOnly [.string])) (defaultArrayKwOrder true))
        (.cons (.multiType [.object, .string] (.some .nil) none .none .none (defaultRecordKwOrder true false)) .nil)) := by
    rfl
  have h2 : typeEmptyArrayItemsAsNull (keepEmptyObjectsAsRecords s) =
      .anyOf (.cons (.array false (.some (.typeOnly [.null])) (defaultArrayKwOrder true))
        (.cons (.multiType [.object, .string] (.some .nil) none .none .none (defaultRecordKwOrder true false)) .nil)) := by
    rfl
  rw [h1, h2] at h
  injection h with hlist
  injection hlist with harr _
  injection harr with _ hopt _
  injection hopt with hty
  injection hty with hts
  injection hts with hatom _
  cases hatom

/-! ## Layer B: Pure Model of `avrotize 0.2.0` Core + Arrow / Polars Lowering -/

/-- Avro primitive types (`avrotize 0.2.0`: `integer ↦ int`, `number ↦ float`). -/
inductive AvroPrim where
  | null
  | boolean
  | int
  | long
  | float
  | double
  | string
  deriving DecidableEq, Repr, BEq

theorem avroPrim_beq_eq {a b : AvroPrim} (h : (a == b) = true) : a = b := by
  cases a <;> cases b <;> first | rfl | cases h

mutual
inductive ArrowType where
  | null
  | boolean
  | int64
  | float64
  | utf8
  | list (item : ArrowType)
  | struct_ (fields : ArrowFields)
  | map (value : ArrowType) (native : Bool)
  deriving DecidableEq, Repr

inductive ArrowFields where
  | nil
  | cons (name : String) (ty : ArrowType) (tail : ArrowFields)
  deriving DecidableEq, Repr
end

mutual
inductive PolarsType where
  | null
  | boolean
  | int64
  | float64
  | string
  | list (item : PolarsType)
  | struct_ (fields : PolarsFields)
  | map (value : PolarsType) (native : Bool)
  deriving DecidableEq, Repr

inductive PolarsFields where
  | nil
  | cons (name : String) (ty : PolarsType) (tail : PolarsFields)
  deriving DecidableEq, Repr
end

mutual
def arrowToPolars : ArrowType → PolarsType
  | .null => .null
  | .boolean => .boolean
  | .int64 => .int64
  | .float64 => .float64
  | .utf8 => .string
  | .list t => .list (arrowToPolars t)
  | .struct_ fs => .struct_ (arrowFieldsToPolars fs)
  | .map v nat => .map (arrowToPolars v) nat

def arrowFieldsToPolars : ArrowFields → PolarsFields
  | .nil => .nil
  | .cons k v t => .cons k (arrowToPolars v) (arrowFieldsToPolars t)
end

mutual
inductive AvroSchema where
  | prim (p : AvroPrim)
  | union (branches : AvroList)
  | array (items : AvroSchema)
  | map (values : AvroSchema)
  | record (name : String) (fields : AvroFields)
  | ref (fullName : String)
  deriving DecidableEq, Repr

inductive AvroList where
  | nil
  | cons (head : AvroSchema) (tail : AvroList)
  deriving DecidableEq, Repr

inductive AvroFields where
  | nil
  | cons (name : String) (ty : AvroSchema) (tail : AvroFields)
  deriving DecidableEq, Repr
end

/-- Leading primitive prefix modeling `avrotize 0.2.0`'s 10-element 3-level `GENERIC_TYPE`
    (`src/common/generic.rs:13-38`: `["null","boolean","int","long","float","double","bytes",
    "string", array(l2), map(l2)]`), capturing its first non-null branch `"boolean"`. -/
def avroGenericType : AvroSchema :=
  .union (.cons (.prim .null) (.cons (.prim .boolean) (.cons (.prim .int) (.cons (.prim .string) .nil))))

def avroListToList : AvroList → List AvroSchema
  | .nil => []
  | .cons h t => h :: avroListToList t

def avroListOfList : List AvroSchema → AvroList
  | [] => .nil
  | h :: t => .cons h (avroListOfList t)

def avroFieldsToList : AvroFields → List (String × AvroSchema)
  | .nil => []
  | .cons k v t => (k, v) :: avroFieldsToList t

def avroFieldsOfList : List (String × AvroSchema) → AvroFields
  | [] => .nil
  | (k, v) :: t => .cons k v (avroFieldsOfList t)

/-- `union_members` flattening and deduplication (preserves first-seen order). -/
def unionMembers (bs : List AvroSchema) : List AvroSchema :=
  let flat := bs.flatMap (fun b => match b with | .union inner => avroListToList inner | x => [x])
  flat.foldl (fun acc x => if acc.contains x then acc else acc ++ [x]) []

def makeAvroUnion (bs : List AvroSchema) : AvroSchema :=
  match unionMembers bs with
  | [] => .prim .null
  | [only] => only
  | ms => .union (avroListOfList ms)

/-- Prepend `null` for optional record fields with NO default (`avrotize 0.2.0`). -/
def makeAvroOptional (s : AvroSchema) : AvroSchema :=
  match s with
  | .prim .null => .prim .null
  | .union bs =>
      let l := avroListToList bs
      if l.contains (.prim .null) then s else .union (.cons (.prim .null) bs)
  | other => .union (.cons (.prim .null) (.cons other .nil))

def typeAtomToAvroPrim : TypeAtom → AvroPrim
  | .null => .null
  | .boolean => .boolean
  | .integer => .int
  | .number => .float
  | .string => .string
  | _ => .string

mutual
/-- Pure core translation mirroring `avrotize 0.2.0` on clean JSON Schema fragments
    (`integer ↦ int`, `number ↦ float`, optional fields prepend `null` without default). -/
def toAvroCoreAux (fuel : Nat) (nameHint : String) (s : JSchema) : AvroSchema :=
  match fuel with
  | 0 => avroGenericType
  | f + 1 =>
      match s with
      | .empty => avroGenericType
      | .typeOnly ts =>
          makeAvroUnion (ts.map (fun t =>
            match t with
            | .object => .record nameHint .nil
            | .array => .array (.prim .null)
            | other => .prim (typeAtomToAvroPrim other)))
      | .array nb .none _ =>
          let a := AvroSchema.array (.prim .null)
          if nb then makeAvroOptional a else a
      | .array nb (.some it) _ =>
          let a := AvroSchema.array (toAvroCoreAux f nameHint it)
          if nb then makeAvroOptional a else a
      | .map nb v _ =>
          let m := AvroSchema.map (toAvroCoreAux f nameHint v)
          if nb then makeAvroOptional m else m
      | .record nb .none _ _ =>
          let r := AvroSchema.record nameHint .nil
          if nb then makeAvroOptional r else r
      | .record nb (.some ps) req _ =>
          let reqList := req.getD []
          let r := AvroSchema.record nameHint (toAvroFieldsAux f reqList ps)
          if nb then makeAvroOptional r else r
      | .multiType ts _ _ _ _ _ =>
          makeAvroUnion (ts.map (fun t =>
            match t with
            | .object => .record nameHint .nil
            | .array => .array (.prim .null)
            | other => .prim (typeAtomToAvroPrim other)))
      | .anyOf bs =>
          makeAvroUnion (toAvroListAux f nameHint bs)

def toAvroFieldsAux (fuel : Nat) (req : List String) : SchemaProps → AvroFields
  | .nil => .nil
  | .cons k v t =>
      let av := toAvroCoreAux fuel k v
      let fv := if req.contains k then av else makeAvroOptional av
      .cons k fv (toAvroFieldsAux fuel req t)

def toAvroListAux (fuel : Nat) (nameHint : String) : SchemaList → List AvroSchema
  | .nil => []
  | .cons h t => toAvroCoreAux fuel nameHint h :: toAvroListAux fuel nameHint t
end

def toAvroCore (s : JSchema) : AvroSchema :=
  toAvroCoreAux 32 "document" s

mutual
/-- Clean Avro schema fragment accepted by `avro_to_arrow_type` (`parquet.rs:525-603`):
    no unresolved `.ref`, no nested unions, no empty unions. -/
def avroClean : AvroSchema → Bool
  | .prim _ => true
  | .ref _ => false
  | .array it => avroClean it
  | .map v => avroClean v
  | .record _ fs => avroCleanFields fs
  | .union bs =>
      match bs with
      | .nil => false
      | .cons _ _ => avroCleanUnionList bs

def avroCleanUnionList : AvroList → Bool
  | .nil => true
  | .cons (.union _) _ => false
  | .cons h t => avroClean h && avroCleanUnionList t

def avroCleanFields : AvroFields → Bool
  | .nil => true
  | .cons _ ty t => avroClean ty && avroCleanFields t
end

def avroPrimToArrow : AvroPrim → ArrowType
  | .null => .null
  | .boolean => .boolean
  | .int | .long => .int64
  | .float | .double => .float64
  | .string => .utf8

def avroPrimToPolars : AvroPrim → PolarsType
  | .null => .null
  | .boolean => .boolean
  | .int | .long => .int64
  | .float | .double => .float64
  | .string => .string

mutual
/-- Structurally recursive exact mirror of `genson-core/src/parquet.rs:525-603`:
    widens `int|long ↦ Int64`, `float|double ↦ Float64`, union picks first non-null branch. -/
def avroToArrowType (nativeMap : Bool) : AvroSchema → Option ArrowType
  | .prim p => some (avroPrimToArrow p)
  | .ref _ => none
  | .array it => (avroToArrowType nativeMap it).map ArrowType.list
  | .map v => (avroToArrowType nativeMap v).map (fun t => ArrowType.map t nativeMap)
  | .record _ fs => (avroToArrowTypeFields nativeMap fs).map ArrowType.struct_
  | .union bs => avroToArrowTypeUnion nativeMap bs

def avroToArrowTypeUnion (nativeMap : Bool) : AvroList → Option ArrowType
  | .nil => some .null
  | .cons (.prim .null) t => avroToArrowTypeUnion nativeMap t
  | .cons h _ => avroToArrowType nativeMap h

def avroToArrowTypeFields (nativeMap : Bool) : AvroFields → Option ArrowFields
  | .nil => some .nil
  | .cons k ty t =>
      match avroToArrowType nativeMap ty, avroToArrowTypeFields nativeMap t with
      | some a, some rest => some (.cons k a rest)
      | _, _ => none
end

mutual
/-- Structurally recursive exact mirror of `polars_jsonschema_bridge::avro_type_to_polars_type`. -/
def avroToPolarsType (nativeMap : Bool) : AvroSchema → Option PolarsType
  | .prim p => some (avroPrimToPolars p)
  | .ref _ => none
  | .array it => (avroToPolarsType nativeMap it).map PolarsType.list
  | .map v => (avroToPolarsType nativeMap v).map (fun t => PolarsType.map t nativeMap)
  | .record _ fs => (avroToPolarsTypeFields nativeMap fs).map PolarsType.struct_
  | .union bs => avroToPolarsTypeUnion nativeMap bs

def avroToPolarsTypeUnion (nativeMap : Bool) : AvroList → Option PolarsType
  | .nil => some .null
  | .cons (.prim .null) t => avroToPolarsTypeUnion nativeMap t
  | .cons h _ => avroToPolarsType nativeMap h

def avroToPolarsTypeFields (nativeMap : Bool) : AvroFields → Option PolarsFields
  | .nil => some .nil
  | .cons k ty t =>
      match avroToPolarsType nativeMap ty, avroToPolarsTypeFields nativeMap t with
      | some a, some rest => some (.cons k a rest)
      | _, _ => none
end

/-- Simple Avro value acceptance on the clean fragment. -/
def avroPrimAccepts : AvroPrim → JVal → Bool
  | .null, .null => true
  | .boolean, .bool _ => true
  | .int, .int _ => true
  | .long, .int _ => true
  | .float, .int _ => true
  | .float, .float _ => true
  | .double, .int _ => true
  | .double, .float _ => true
  | .string, .str _ => true
  | _, _ => false

def avroAcceptsAux (fuel : Nat) (s : AvroSchema) (v : JVal) : Bool :=
  match fuel with
  | 0 => false
  | f + 1 =>
      match s with
      | .prim p => avroPrimAccepts p v
      | .ref _ => false
      | .union bs => (avroListToList bs).any (fun b => avroAcceptsAux f b v)
      | .array it =>
          match v with
          | .arr xs => xs.toList.all (fun x => avroAcceptsAux f it x)
          | _ => false
      | .map val =>
          match v with
          | .obj fs => fs.toList.all (fun (_, x) => avroAcceptsAux f val x)
          | _ => false
      | .record _ _ =>
          match v with
          | .obj _ => true
          | _ => false

/-! ### Layer B Universal Proofs -/

theorem toAvroCore_prim_int_and_float :
    toAvroCore (.typeOnly [.integer]) = .prim .int ∧
    toAvroCore (.typeOnly [.number]) = .prim .float := ⟨rfl, rfl⟩

theorem avroGenericType_first_non_null_boolean :
    avroToArrowType false avroGenericType = some .boolean := rfl

theorem toAvroCore_clean_of_prepared_examples :
    avroClean (toAvroCore (prepareForAvro (.array false (.some .empty) (defaultArrayKwOrder true)))) = true ∧
    avroClean (toAvroCore (prepareForAvro (.typeOnly [.object]))) = true := ⟨rfl, rfl⟩

theorem avroToArrowType_none_of_ref (nat : Bool) (nm : String) :
    avroToArrowType nat (.ref nm) = none := rfl

theorem avroToArrowType_union_picks_first_non_null (nat : Bool) (a b : AvroSchema)
    (h : a ≠ .prim .null) :
    avroToArrowType nat (.union (.cons (.prim .null) (.cons a (.cons b .nil)))) =
    avroToArrowType nat a := by
  cases a with
  | prim p =>
      cases p with
      | null => exact absurd rfl h
      | _ => rfl
  | _ => rfl

mutual
theorem avroToArrowType_isSome_of_clean (nat : Bool) : ∀ s : AvroSchema,
    avroClean s = true → (avroToArrowType nat s).isSome = true
  | .prim _, _ => rfl
  | .ref _, h => by simp [avroClean] at h
  | .array it, h => by
      have ih := avroToArrowType_isSome_of_clean nat it (by simpa [avroClean] using h)
      cases hA : avroToArrowType nat it with
      | none => simp [hA] at ih
      | some _ => simp [avroToArrowType, hA]
  | .map v, h => by
      have ih := avroToArrowType_isSome_of_clean nat v (by simpa [avroClean] using h)
      cases hA : avroToArrowType nat v with
      | none => simp [hA] at ih
      | some _ => simp [avroToArrowType, hA]
  | .record _ fs, h => by
      have ih := avroToArrowTypeFields_isSome_of_clean nat fs (by simpa [avroClean] using h)
      cases hA : avroToArrowTypeFields nat fs with
      | none => simp [hA] at ih
      | some _ => simp [avroToArrowType, hA]
  | .union .nil, h => by simp [avroClean] at h
  | .union (.cons hd tl), h =>
      avroToArrowTypeUnion_isSome_of_clean nat (.cons hd tl) (by simpa [avroClean] using h)

theorem avroToArrowTypeUnion_isSome_of_clean (nat : Bool) : ∀ bs : AvroList,
    avroCleanUnionList bs = true → (avroToArrowTypeUnion nat bs).isSome = true
  | .nil, _ => rfl
  | .cons (.union _) _, h => by simp [avroCleanUnionList] at h
  | .cons (.prim .null) t, h => by
      simp only [avroCleanUnionList, Bool.and_eq_true] at h
      exact avroToArrowTypeUnion_isSome_of_clean nat t h.2
  | .cons (.prim .boolean) _, _ => rfl
  | .cons (.prim .int) _, _ => rfl
  | .cons (.prim .long) _, _ => rfl
  | .cons (.prim .float) _, _ => rfl
  | .cons (.prim .double) _, _ => rfl
  | .cons (.prim .string) _, _ => rfl
  | .cons (.ref _) _, h => by simp [avroCleanUnionList, avroClean] at h
  | .cons (.array it) _, h => by
      simp only [avroCleanUnionList, Bool.and_eq_true] at h
      exact avroToArrowType_isSome_of_clean nat (.array it) h.1
  | .cons (.map v) _, h => by
      simp only [avroCleanUnionList, Bool.and_eq_true] at h
      exact avroToArrowType_isSome_of_clean nat (.map v) h.1
  | .cons (.record nm fs) _, h => by
      simp only [avroCleanUnionList, Bool.and_eq_true] at h
      exact avroToArrowType_isSome_of_clean nat (.record nm fs) h.1

theorem avroToArrowTypeFields_isSome_of_clean (nat : Bool) : ∀ fs : AvroFields,
    avroCleanFields fs = true → (avroToArrowTypeFields nat fs).isSome = true
  | .nil, _ => rfl
  | .cons _ ty t, h => by
      simp only [avroCleanFields, Bool.and_eq_true] at h
      have ih1 := avroToArrowType_isSome_of_clean nat ty h.1
      have ih2 := avroToArrowTypeFields_isSome_of_clean nat t h.2
      simp only [avroToArrowTypeFields]
      cases h1 : avroToArrowType nat ty with
      | none => simp [h1] at ih1
      | some _ =>
          cases h2 : avroToArrowTypeFields nat t with
          | none => simp [h2] at ih2
          | some _ => rfl
end

mutual
theorem avroToArrowType_polars_agree (nat : Bool) : ∀ s : AvroSchema,
    (avroToArrowType nat s).map arrowToPolars = avroToPolarsType nat s
  | .prim p => by
      cases p <;> simp [avroToArrowType, avroToPolarsType, avroPrimToArrow, avroPrimToPolars, arrowToPolars]
  | .ref _ => rfl
  | .array it => by
      have ih := avroToArrowType_polars_agree nat it
      simp only [avroToArrowType, avroToPolarsType]
      rw [← ih]
      cases avroToArrowType nat it <;> simp [arrowToPolars]
  | .map v => by
      have ih := avroToArrowType_polars_agree nat v
      simp only [avroToArrowType, avroToPolarsType]
      rw [← ih]
      cases avroToArrowType nat v <;> simp [arrowToPolars]
  | .record _ fs => by
      have ih := avroToArrowTypeFields_polars_agree nat fs
      simp only [avroToArrowType, avroToPolarsType]
      rw [← ih]
      cases avroToArrowTypeFields nat fs <;> simp [arrowToPolars]
  | .union bs => avroToArrowTypeUnion_polars_agree nat bs

theorem avroToArrowTypeUnion_polars_agree (nat : Bool) : ∀ bs : AvroList,
    (avroToArrowTypeUnion nat bs).map arrowToPolars = avroToPolarsTypeUnion nat bs
  | .nil => rfl
  | .cons (.prim .null) t => by
      simpa [avroToArrowTypeUnion, avroToPolarsTypeUnion] using
        avroToArrowTypeUnion_polars_agree nat t
  | .cons (.prim .boolean) _ => rfl
  | .cons (.prim .int) _ => rfl
  | .cons (.prim .long) _ => rfl
  | .cons (.prim .float) _ => rfl
  | .cons (.prim .double) _ => rfl
  | .cons (.prim .string) _ => rfl
  | .cons (.union bs) _ => avroToArrowType_polars_agree nat (.union bs)
  | .cons (.array it) _ => avroToArrowType_polars_agree nat (.array it)
  | .cons (.map v) _ => avroToArrowType_polars_agree nat (.map v)
  | .cons (.record nm fs) _ => avroToArrowType_polars_agree nat (.record nm fs)
  | .cons (.ref _) _ => rfl

theorem avroToArrowTypeFields_polars_agree (nat : Bool) : ∀ fs : AvroFields,
    (avroToArrowTypeFields nat fs).map arrowFieldsToPolars =
    avroToPolarsTypeFields nat fs
  | .nil => rfl
  | .cons k ty t => by
      have ih1 := avroToArrowType_polars_agree nat ty
      have ih2 := avroToArrowTypeFields_polars_agree nat t
      simp only [avroToArrowTypeFields, avroToPolarsTypeFields]
      rw [← ih1, ← ih2]
      cases avroToArrowType nat ty <;> cases avroToArrowTypeFields nat t <;> simp [arrowFieldsToPolars]
end

theorem toAvroCore_accepts_sound_scalars (t : TypeAtom) (v : JVal)
    (hScalar : t.isScalar = true)
    (hAcc : acceptsBase (.typeOnly [t]) v = true) :
    avroAcceptsAux 4 (toAvroCore (.typeOnly [t])) v = true := by
  cases t <;> simp [TypeAtom.isScalar] at hScalar <;>
    cases v <;>
    simp [acceptsBase.eq_def, matchesTypeAtom, toAvroCore, toAvroCoreAux, makeAvroUnion,
      unionMembers, typeAtomToAvroPrim, avroAcceptsAux, avroPrimAccepts] at hAcc ⊢

/-! ## Layer C: Explicit External Contract for `avrotize 0.2.0` (ZERO `axiom` declarations!) -/

mutual
/-- Structural equality of Avro schemas modulo record `name` strings (which `avrotize` may sanitize). -/
def avroSameShape : AvroSchema → AvroSchema → Bool
  | .prim p1, .prim p2 => p1 == p2
  | .ref r1, .ref r2 => r1 == r2
  | .array i1, .array i2 => avroSameShape i1 i2
  | .map v1, .map v2 => avroSameShape v1 v2
  | .record _ f1, .record _ f2 => avroSameShapeFields f1 f2
  | .union b1, .union b2 => avroSameShapeList b1 b2
  | _, _ => false

def avroSameShapeList : AvroList → AvroList → Bool
  | .nil, .nil => true
  | .cons h1 t1, .cons h2 t2 => avroSameShape h1 h2 && avroSameShapeList t1 t2
  | _, _ => false

def avroSameShapeFields : AvroFields → AvroFields → Bool
  | .nil, .nil => true
  | .cons k1 ty1 t1, .cons k2 ty2 t2 =>
      (k1 == k2) && avroSameShape ty1 ty2 && avroSameShapeFields t1 t2
  | _, _ => false
end

mutual
theorem avroToArrowType_eq_of_sameShape (nat : Bool) : ∀ s1 s2 : AvroSchema,
    avroSameShape s1 s2 = true → avroToArrowType nat s1 = avroToArrowType nat s2
  | .prim p1, .prim p2, h => by
      have hp : p1 = p2 := avroPrim_beq_eq h
      rw [hp]
  | .ref _, .ref _, _ => rfl
  | .array i1, .array i2, h => by
      simp [avroToArrowType, avroToArrowType_eq_of_sameShape nat i1 i2 h]
  | .map v1, .map v2, h => by
      simp [avroToArrowType, avroToArrowType_eq_of_sameShape nat v1 v2 h]
  | .record _ f1, .record _ f2, h => by
      simp [avroToArrowType, avroToArrowTypeFields_eq_of_sameShape nat f1 f2 h]
  | .union b1, .union b2, h => by
      simp [avroToArrowType, avroToArrowTypeUnion_eq_of_sameShape nat b1 b2 h]
  | .prim _, .ref _, h | .prim _, .array _, h | .prim _, .map _, h
  | .prim _, .record _ _, h | .prim _, .union _, h
  | .ref _, .prim _, h | .ref _, .array _, h | .ref _, .map _, h
  | .ref _, .record _ _, h | .ref _, .union _, h
  | .array _, .prim _, h | .array _, .ref _, h | .array _, .map _, h
  | .array _, .record _ _, h | .array _, .union _, h
  | .map _, .prim _, h | .map _, .ref _, h | .map _, .array _, h
  | .map _, .record _ _, h | .map _, .union _, h
  | .record _ _, .prim _, h | .record _ _, .ref _, h | .record _ _, .array _, h
  | .record _ _, .map _, h | .record _ _, .union _, h
  | .union _, .prim _, h | .union _, .ref _, h | .union _, .array _, h
  | .union _, .map _, h | .union _, .record _ _, h => by
      simp [avroSameShape] at h

theorem avroToArrowTypeUnion_eq_of_sameShape (nat : Bool) : ∀ b1 b2 : AvroList,
    avroSameShapeList b1 b2 = true → avroToArrowTypeUnion nat b1 = avroToArrowTypeUnion nat b2
  | .nil, .nil, _ => rfl
  | .nil, .cons _ _, h | .cons _ _, .nil, h => by simp [avroSameShapeList] at h
  | .cons h1 t1, .cons h2 t2, h => by
      simp only [avroSameShapeList, Bool.and_eq_true] at h
      cases h1 with
      | prim p1 =>
          cases h2 with
          | prim p2 =>
              have hp : p1 = p2 := avroPrim_beq_eq h.1
              subst hp
              cases p1 with
              | null => exact avroToArrowTypeUnion_eq_of_sameShape nat t1 t2 h.2
              | _ => rfl
          | _ => simp [avroSameShape] at h
      | _ =>
          cases h2 with
          | prim _ => simp [avroSameShape] at h
          | _ => exact avroToArrowType_eq_of_sameShape nat _ _ h.1

theorem avroToArrowTypeFields_eq_of_sameShape (nat : Bool) : ∀ f1 f2 : AvroFields,
    avroSameShapeFields f1 f2 = true → avroToArrowTypeFields nat f1 = avroToArrowTypeFields nat f2
  | .nil, .nil, _ => rfl
  | .nil, .cons _ _ _, h | .cons _ _ _, .nil, h => by simp [avroSameShapeFields] at h
  | .cons k1 ty1 t1, .cons k2 ty2 t2, h => by
      simp only [avroSameShapeFields, Bool.and_eq_true, beq_iff_eq] at h
      rcases h with ⟨⟨hk, hty⟩, ht⟩
      rw [hk]
      simp [avroToArrowTypeFields,
        avroToArrowType_eq_of_sameShape nat ty1 ty2 hty,
        avroToArrowTypeFields_eq_of_sameShape nat t1 t2 ht]
end

/-- Concrete, load-bearing external contract for `avrotize 0.2.0`
    (`genson-core/src/schema/core.rs:219-225`). No Lean `axiom` is declared. -/
structure AvrotizeExternalContract (impl : JSchema → AvroSchema) where
  /-- H1: On clean prepared schemas, `impl` yields an `avroClean` schema. -/
  h1_clean_on_prepared : ∀ s, avroClean (toAvroCore (prepareForAvro s)) = true →
    avroClean (impl (prepareForAvro s)) = true
  /-- H2: On clean prepared schemas, `impl` matches `toAvroCore` up to record `name` sanitization. -/
  h2_shape_agrees_up_to_record_names : ∀ s, avroClean (toAvroCore (prepareForAvro s)) = true →
    avroSameShape (impl (prepareForAvro s)) (toAvroCore (prepareForAvro s)) = true
  /-- H3: Untyped `{}` expands to a union whose first non-null branch lowers to Arrow `Boolean`
      (`avrotize 0.2.0` `GENERIC_TYPE`). -/
  h3_generic_first_non_null_boolean :
    avroToArrowType false (impl .empty) = some .boolean

/-- Conditional end-to-end totality, agreement, and Arrow/Polars parity theorem under
    `AvrotizeExternalContract`: parameterized by `h`, with ZERO Lean axioms. -/
theorem endToEnd_avro_arrow_total_under_contract
    (impl : JSchema → AvroSchema)
    (h : AvrotizeExternalContract impl)
    (nat : Bool)
    (s : JSchema)
    (hClean : avroClean (toAvroCore (prepareForAvro s)) = true) :
    (avroToArrowType nat (impl (prepareForAvro s))).isSome = true ∧
    avroToArrowType nat (impl (prepareForAvro s)) =
      avroToArrowType nat (toAvroCore (prepareForAvro s)) ∧
    (avroToArrowType nat (impl (prepareForAvro s))).map arrowToPolars =
      avroToPolarsType nat (impl (prepareForAvro s)) ∧
    avroToArrowType false (impl .empty) = some .boolean :=
  ⟨avroToArrowType_isSome_of_clean nat _ (h.h1_clean_on_prepared s hClean),
   avroToArrowType_eq_of_sameShape nat _ _ (h.h2_shape_agrees_up_to_record_names s hClean),
   avroToArrowType_polars_agree nat _,
   h.h3_generic_first_non_null_boolean⟩

end Genson.Avro
