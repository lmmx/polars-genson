module

public import Genson.Syntax
public import Genson.OrderBand
public import Genson.Reference
public import Genson.Algebra

/-!
# `Genson.Layer2`: Complete Layer-2 Semantics Beyond Frozen `finalizeShipped`

Extends the frozen `Genson.Reference` baseline (`rewriteObjects` / `finalizeShipped`,
which remain untouched) with the full shipped `genson-core` Layer-2 semantics:

- **D2:** Bare-object map conversion at `map_threshold == 0` (`map_inference.rs:225-233, 377-398`,
  `unification.rs:62-74`).
- **D3:** (added in next checkpoint) Anonymous `__string` array-item promotion & union unification.
- **D4:** (added in next checkpoint) All-array map-value unification (`check_unifiable_item_schemas`).

Zero `sorry`, zero `admit`, zero `native_decide`, zero custom axioms, global
`maxHeartbeats = 200000`.
-/

@[expose] public section

namespace Genson.Layer2

open Genson.Ref

/-! ## D2. Bare-Object Map Conversion at `map_threshold == 0` -/

/-- Exact mirror of `is_object_type` (`genson-core/src/schema/map_inference.rs:225-233`):
    matches `"object"`, `["null", "object"]`, or `["object", "null"]`. -/
def isObjectType : List TypeAtom → Bool
  | [.object] => true
  | [.null, .object] => true
  | [.object, .null] => true
  | _ => false

/-- Returns `some nullable` iff `s` is a bare/empty object schema (no non-empty `properties`),
    matching `is_empty_record_schema` (`unification.rs:62-74`) and the bare-object rule
    (`map_inference.rs:377-384`). -/
def bareObjectNullable? : JSchema → Option Bool
  | .typeOnly [.object] => some false
  | .typeOnly [.null, .object] => some true
  | .typeOnly [.object, .null] => some true
  | .record nb .none _ _ => some nb
  | .record nb (.some .nil) _ _ => some nb
  | _ => none

/-- Extended empty-record predicate fixing `Ref.isEmptyRecordSchema`'s omission of
    `["null", "object"]` and `["object", "null"]`. -/
def isEmptyRecordSchemaFull (s : JSchema) : Bool :=
  (bareObjectNullable? s).isSome

/-- Exact bare-object map rewrite (`map_inference.rs:377-398`): preserves outer `nullable`
    (unlike heuristic non-empty map rewriting, cf. `CE12`). -/
def convertBareObjectToMap (s : JSchema) : Option JSchema :=
  (bareObjectNullable? s).map (fun nb => .map nb (.typeOnly [.null]) defaultMapKwOrder)

/-- Parameterized property rewriter for `rewriteObjectsFullAux`. -/
def rewritePropsFullWith (rwFn : List String → Option String → Bool → JSchema → JSchema)
    (path : List String) : SchemaProps → SchemaProps
  | .nil => .nil
  | .cons k v t => .cons k (rwFn (path ++ [k]) (some k) false v) (rewritePropsFullWith rwFn path t)

/-- Extended Layer-2 `rewrite_objects` (D2 stage: exact bare-object map conversion at
    `map_threshold == 0`). `path` and `cleanNull` are plumbed now for D3/D4 extensions.
    Structurally recursive on `fuel`. -/
def rewriteObjectsFullAux (fuel : Nat) (cfg : Config) (path : List String)
    (fieldName : Option String) (isRoot : Bool) (cleanNull : Bool) (s : JSchema) : JSchema :=
  match fuel with
  | 0 => s
  | f + 1 =>
      let rwProps := rewritePropsFullWith (fun p fn ir v => rewriteObjectsFullAux f cfg p fn ir cleanNull v) path
      -- Forced override by field name (`map_inference.rs:285-327`) runs BEFORE bare-object rule.
      match fieldName.bind cfg.lookupForce with
      | some .map =>
          let vals := rewriteObjectsFullAux f cfg (path ++ ["additionalProperties"]) none false cleanNull
            (forcedMapValueSchema cfg fieldName s)
          let nullable := (schemaTypes s).contains .null
          .map nullable vals defaultMapKwOrder
      | some .record =>
          match s with
          | .record nb (.some ps) req kw =>
              .record nb (.some (rwProps ps)) req kw
          | .record nb .none req kw => .record nb .none req kw
          | other => other
      | none =>
          -- `force_scalar_promotion` for scalar values (`map_inference.rs:270-284`).
          let promoted : Option JSchema := match fieldName with
            | some name =>
                if cfg.isForcedScalar name then
                  match baseTypeAtom s with
                  | some t =>
                      if t.isScalar then
                        let wk := Config.promotedScalarKey name t.name
                        some (.record false (.some (.cons wk s .nil)) none (defaultRecordKwOrder true false))
                      else none
                  | none => none
                else none
            | none => none
          match promoted with
          | some p => p
          | none =>
              match s with
              | .anyOf bs =>
                  let bl := bs.toList
                  match unifyAnyOfScalars cfg (fieldName.getD "") bl with
                  | some u => rewriteObjectsFullAux f cfg path fieldName isRoot cleanNull u
                  | none =>
                      -- Note: `anyOf` recurses with `isRoot = false`, bypassing root `no_root_map`!
                      .anyOf (SchemaList.ofList
                        (bl.map (rewriteObjectsFullAux f cfg path fieldName false cleanNull)))
              | other =>
                  -- Bare-object rule (`map_inference.rs:377-398`):
                  -- runs AFTER `force_field_types` and `anyOf`, BEFORE `force_scalar_promotion`
                  -- object-record guard (`map_inference.rs:417`).
                  if cfg.mapThreshold == 0 && !(isRoot && cfg.noRootMap) && isEmptyRecordSchemaFull other then
                    match convertBareObjectToMap other with
                    | some m => m
                    | none => other
                  else
                    match other with
                    | .record nb (.some (.cons k0 v0 rest)) req kw =>
                        let ps := SchemaProps.cons k0 v0 rest
                        let pl := ps.toList
                        let parentForcedRecord := pl.any (fun (k, _) => cfg.lookupForceParent k == some ForceKind.record)
                        let holdsPromoted := pl.any (fun (k, _) => cfg.isForcedScalar k)
                        let isPromoted := fieldName.isSome && cfg.isForcedScalar (fieldName.getD "")
                        if parentForcedRecord || holdsPromoted || isPromoted then
                          .record nb (.some (rwProps ps)) req kw
                        else
                          let mayBeMap := pl.length ≥ cfg.mapThreshold && !(isRoot && cfg.noRootMap)
                          match if mayBeMap then identicalRecordValues pl else none with
                          | some v =>
                              .map nb (rewriteObjectsFullAux f cfg (path ++ ["additionalProperties"]) none false cleanNull v)
                                defaultMapKwOrder
                          | none =>
                              let reqCount := match req with | none => 0 | some rs => rs.length
                              let fewReq := match cfg.mapMaxRequiredKeys with
                                | none => true
                                | some maxR => reqCount ≤ maxR
                              if mayBeMap && fewReq then
                                match unifiedValues cfg fieldName pl with
                                | some v =>
                                    .map false
                                      (rewriteObjectsFullAux f cfg (path ++ ["additionalProperties"]) none false cleanNull v)
                                      defaultMapKwOrder
                                | none => .record nb (.some (rwProps ps)) req kw
                              else .record nb (.some (rwProps ps)) req kw
                    | .array nb (.some it) kw =>
                        .array nb (.some (rewriteObjectsFullAux f cfg (path ++ ["items"]) none false cleanNull it)) kw
                    | .map nb v kw =>
                        .map nb (rewriteObjectsFullAux f cfg (path ++ ["additionalProperties"]) none false cleanNull v) kw
                    | o => o

def rewriteObjectsFull (cfg : Config) (fieldName : Option String) (isRoot : Bool)
    (s : JSchema) (cleanNull : Bool := false) : JSchema :=
  rewriteObjectsFullAux 32 cfg [] fieldName isRoot cleanNull s

def finalizeFull (cfg : Config) (s : JSchema) (cleanNull : Bool := false) : JSchema :=
  reorderUnions (rewriteObjectsFull cfg none true s cleanNull)

/-! ### D2 Contracts -/

/-- A bare-object map `map(null)` accepts `{}` unconditionally and `null` iff `nb = true`. -/
theorem bareObject_map_accepts_empty_and_null (nb : Bool) (kw : List String) :
    acceptsBase (.map nb (.typeOnly [.null]) kw) (.obj .nil) = true ∧
    acceptsBase (.map nb (.typeOnly [.null]) kw) .null = nb := by
  constructor
  · simp [acceptsBase.eq_def, acceptsMapValues.eq_def]
  · simp [acceptsBase.eq_def]

/-- Converting bare `"object"` to `map(null)` strictly narrows acceptance:
    `{"k": 1}` is accepted by `{"type":"object"}` but rejected by `map(null)`. -/
theorem bareObject_map_strict_narrowing :
    acceptsBase (.typeOnly [.object]) (.obj (.cons "k" (.int 1) .nil)) = true ∧
    acceptsBase (.map false (.typeOnly [.null]) defaultMapKwOrder) (.obj (.cons "k" (.int 1) .nil)) = false := by
  constructor
  · simp [acceptsBase.eq_def, matchesTypeAtom]
  · simp [acceptsBase.eq_def, acceptsMapValues.eq_def, matchesTypeAtom]

private theorem promoted_eq_none_of_not_scalar (cfg : Config) (fn : Option String) (s : JSchema)
    (h : ∀ t, baseTypeAtom s = some t → t.isScalar = false) :
    (match fn with
      | some name =>
          if cfg.isForcedScalar name then
            match baseTypeAtom s with
            | some t =>
                if t.isScalar then
                  let wk := Config.promotedScalarKey name t.name
                  some (JSchema.record false (.some (.cons wk s .nil)) none (defaultRecordKwOrder true false))
                else none
            | none => none
          else none
      | none => none) = none := by
  cases fn with
  | none => rfl
  | some name =>
      simp only []
      split
      · cases hb : baseTypeAtom s with
        | none => rfl
        | some t => simp [h t hb]
      · rfl

/-- At `map_threshold = 0`, a non-root bare nullable object `["null","object"]` converts to
    nullable `map(null)` (preserving `null`, contrasting `CE12`). -/
theorem rewriteObjectsFull_bareObject_preserves_null
    (f : Nat) (cfg : Config) (path : List String) (fn : Option String) (cleanNull : Bool)
    (hThresh : cfg.mapThreshold = 0)
    (hForce : fn.bind cfg.lookupForce = none) :
    rewriteObjectsFullAux (f + 1) cfg path fn false cleanNull (.typeOnly [.null, .object]) =
    .map true (.typeOnly [.null]) defaultMapKwOrder := by
  simp [rewriteObjectsFullAux, hForce, hThresh, isEmptyRecordSchemaFull,
    bareObjectNullable?, convertBareObjectToMap,
    promoted_eq_none_of_not_scalar cfg fn (.typeOnly [.null, .object])
      (by intro t ht; simp [baseTypeAtom, schemaTypes] at ht; subst ht; rfl)]

/-- At root with `no_root_map = true`, a bare object is NOT converted to `map(null)`. -/
theorem rewriteObjectsFull_bareObject_root_gated
    (f : Nat) (cfg : Config) (path : List String) (cleanNull : Bool)
    (hNoRoot : cfg.noRootMap = true) :
    rewriteObjectsFullAux (f + 1) cfg path none true cleanNull (.typeOnly [.object]) =
    .typeOnly [.object] := by
  simp [rewriteObjectsFullAux, hNoRoot, isEmptyRecordSchemaFull, bareObjectNullable?]

/-- `force_field_types = [(name, .record)]` blocks bare-object map conversion even when
    `map_threshold = 0`. -/
theorem rewriteObjectsFull_bareObject_forceRecord_blocks
    (f : Nat) (cfg : Config) (path : List String) (name : String) (cleanNull : Bool)
    (hForce : cfg.lookupForce name = some .record) :
    rewriteObjectsFullAux (f + 1) cfg path (some name) false cleanNull (.typeOnly [.object]) =
    .typeOnly [.object] := by
  simp [rewriteObjectsFullAux, hForce]

/-- When `map_threshold > 0`, bare objects are never converted to `map(null)`. -/
theorem rewriteObjectsFull_bareObject_threshold_pos_invariant
    (f : Nat) (cfg : Config) (path : List String) (fn : Option String) (isRoot cleanNull : Bool)
    (hPos : cfg.mapThreshold > 0)
    (hForce : fn.bind cfg.lookupForce = none) :
    rewriteObjectsFullAux (f + 1) cfg path fn isRoot cleanNull (.typeOnly [.object]) =
    .typeOnly [.object] := by
  have hne : (cfg.mapThreshold == 0) = false := by
    cases ht : cfg.mapThreshold with
    | zero => omega
    | succ k => rfl
  simp [rewriteObjectsFullAux, hForce, hne,
    promoted_eq_none_of_not_scalar cfg fn (.typeOnly [.object])
      (by intro t ht; simp [baseTypeAtom, schemaTypes] at ht; subst ht; rfl)]

/-- Inside a root `anyOf`, branches recurse with `isRoot = false`, so a bare object branch
    converts to `map(null)` even when `no_root_map = true`. -/
theorem rewriteObjectsFull_bareObject_anyOf_bypasses_noRootMap
    (f : Nat) (cfg : Config) (cleanNull : Bool)
    (hThresh : cfg.mapThreshold = 0)
    (_hNoRoot : cfg.noRootMap = true)
    (hWrap : cfg.wrapScalars = false) :
    rewriteObjectsFullAux (f + 2) cfg [] none true cleanNull
      (.anyOf (.cons (.typeOnly [.object]) (.cons (.typeOnly [.string]) .nil))) =
    .anyOf (.cons (.map false (.typeOnly [.null]) defaultMapKwOrder)
                  (.cons (.typeOnly [.string]) .nil)) := by
  simp [rewriteObjectsFullAux, unifyAnyOfScalars, hWrap, hThresh,
    isEmptyRecordSchemaFull, bareObjectNullable?, convertBareObjectToMap,
    SchemaList.toList, SchemaList.ofList]

/-- Because the bare-object rule runs BEFORE `force_scalar_promotion`'s object guard (`:417`),
    a `force_scalar_promotion` field holding bare `{}` still converts to `map(null)` at
    `map_threshold = 0`. -/
theorem rewriteObjectsFull_bareObject_forceScalarPromotion_precedence
    (f : Nat) (cfg : Config) (path : List String) (name : String) (cleanNull : Bool)
    (hThresh : cfg.mapThreshold = 0)
    (hForce : cfg.lookupForce name = none)
    (hProm : cfg.isForcedScalar name = true) :
    rewriteObjectsFullAux (f + 1) cfg path (some name) false cleanNull (.typeOnly [.object]) =
    .map false (.typeOnly [.null]) defaultMapKwOrder := by
  simp [rewriteObjectsFullAux, hForce, hProm, hThresh,
    isEmptyRecordSchemaFull, bareObjectNullable?, convertBareObjectToMap,
    baseTypeAtom, schemaTypes, TypeAtom.isScalar]

private theorem rewriteObjectsFullAux_null
    (f : Nat) (cfg : Config) (path : List String) (cleanNull : Bool) :
    rewriteObjectsFullAux f cfg path none false cleanNull (.typeOnly [.null]) =
    .typeOnly [.null] := by
  cases f <;> simp [rewriteObjectsFullAux, isEmptyRecordSchemaFull, bareObjectNullable?]

/-- Applying `rewriteObjectsFullAux` again to a converted bare-object map is idempotent. -/
theorem rewriteObjectsFull_bareObject_idempotent
    (f : Nat) (cfg : Config) (path : List String) (fn : Option String) (isRoot cleanNull : Bool)
    (s : JSchema) (nb : Bool)
    (hThresh : cfg.mapThreshold = 0)
    (hForce : fn.bind cfg.lookupForce = none)
    (hBare : bareObjectNullable? s = some nb) :
    let m := rewriteObjectsFullAux (f + 2) cfg path fn isRoot cleanNull s
    (isRoot = false ∨ cfg.noRootMap = false) →
    rewriteObjectsFullAux (f + 1) cfg path fn isRoot cleanNull m = m := by
  intro m hNotGated
  have hNotScalar : ∀ t, baseTypeAtom s = some t → t.isScalar = false := by
    intro t ht
    cases s with
    | typeOnly ts =>
        match ts, hBare with
        | [.object], _ => simp [baseTypeAtom, schemaTypes] at ht; subst ht; rfl
        | [.null, .object], _ => simp [baseTypeAtom, schemaTypes] at ht; subst ht; rfl
        | [.object, .null], _ => simp [baseTypeAtom, schemaTypes] at ht; subst ht; rfl
    | record nbR ps _ _ =>
        cases ps with
        | none => cases nbR <;> simp [baseTypeAtom, schemaTypes] at ht <;> subst ht <;> rfl
        | some p =>
            cases p with
            | nil => cases nbR <;> simp [baseTypeAtom, schemaTypes] at ht <;> subst ht <;> rfl
            | cons _ _ _ => simp [bareObjectNullable?] at hBare
    | _ => simp [bareObjectNullable?] at hBare
  have hm : m = .map nb (.typeOnly [.null]) defaultMapKwOrder := by
    have hp := promoted_eq_none_of_not_scalar cfg fn s hNotScalar
    unfold m rewriteObjectsFullAux
    rw [hForce]
    dsimp only []
    rw [hp]
    dsimp only []
    cases s with
    | anyOf _ => simp [bareObjectNullable?] at hBare
    | empty => simp [bareObjectNullable?] at hBare
    | array _ _ _ => simp [bareObjectNullable?] at hBare
    | map _ _ _ => simp [bareObjectNullable?] at hBare
    | multiType _ _ _ _ _ _ => simp [bareObjectNullable?] at hBare
    | typeOnly ts =>
        rcases hNotGated with rfl | hnr <;>
          simp [isEmptyRecordSchemaFull, convertBareObjectToMap, *]
    | record _ _ _ _ =>
        rcases hNotGated with rfl | hnr <;>
          simp [isEmptyRecordSchemaFull, convertBareObjectToMap, *]
  rw [hm]
  have hp2 := promoted_eq_none_of_not_scalar cfg fn (.map nb (.typeOnly [.null]) defaultMapKwOrder)
    (by intro t ht; cases nb <;> simp [baseTypeAtom, schemaTypes] at ht <;> subst ht <;> rfl)
  unfold rewriteObjectsFullAux
  rw [hForce]
  dsimp only []
  rw [hp2]
  dsimp only []
  simp [isEmptyRecordSchemaFull, bareObjectNullable?, rewriteObjectsFullAux_null]

end Genson.Layer2
