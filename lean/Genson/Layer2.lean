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
- **D3:** Anonymous `__string` array-item promotion, `type_union_clashes`/`union_branches`,
  `unify_into_array`, `unify_rewritten_into_array`, `unified_anyofs` deferral,
  `process_anyof_unions`, shipped `make_nullable` bug vs `makeNullableClean`, and
  `normaliseValFull`.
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

/-! ## D3. `make_nullable` (Shipped vs Clean), Union Flattening & Array-Item Promotion -/

/-- Exact shipped `make_nullable` (`unification.rs:754-767`, `on_dag/unification.rs:564`):
    **BUG:** returns multi-type arrays (`["integer", "string"]`, `multiType`) unchanged
    without prepending `"null"`. -/
def makeNullableShipped : JSchema → JSchema
  | .typeOnly [.null] => .typeOnly [.null]
  | .typeOnly [t] => .typeOnly [.null, t]
  | .typeOnly ts => .typeOnly ts
  | .array _ it kw => .array true it kw
  | .record _ ps req kw => .record true ps req kw
  | .map _ v kw => .map true v kw
  | .multiType ts ps req it ap kw => .multiType ts ps req it ap kw
  | s => .anyOf (.cons (.typeOnly [.null]) (.cons s .nil))

/-- Clean intended `make_nullable`: prepends `.null` on multi-type arrays when absent. -/
def makeNullableClean : JSchema → JSchema
  | .typeOnly [.null] => .typeOnly [.null]
  | .typeOnly [t] => .typeOnly [.null, t]
  | .typeOnly ts => if ts.contains .null then .typeOnly ts else .typeOnly (.null :: ts)
  | .array _ it kw => .array true it kw
  | .record _ ps req kw => .record true ps req kw
  | .map _ v kw => .map true v kw
  | .multiType ts ps req it ap kw =>
      if ts.contains .null then .multiType ts ps req it ap kw
      else .multiType (.null :: ts) ps req it ap kw
  | s => .anyOf (.cons (.typeOnly [.null]) (.cons s .nil))

def makeNullableWith (cleanNull : Bool) (s : JSchema) : JSchema :=
  if cleanNull then makeNullableClean s else makeNullableShipped s

/-- Mirrors `normalise_nullable` (`unification.rs:16-25`): only unwraps legacy JSON array
    wrappers `["null", <schema>]` (already normalized in `JSchema` via `nullable : Bool`),
    and does NOT unwrap `{"anyOf": [{"type": "null"}, T]}` objects! -/
def normaliseNullable (s : JSchema) : JSchema := s

/-- Exact `is_null_values` (`unification.rs:306-310`). -/
def isNullValues : JSchema → Bool
  | .typeOnly [.null] => true
  | _ => false

/-- Exact `type_union_clashes` (`unification.rs:827-835`). -/
def typeUnionClashes (cfg : Config) : JSchema → Bool
  | .typeOnly ts => ts.length ≥ 2 && kindsClash cfg ts
  | .multiType ts _ _ _ _ _ => ts.length ≥ 2 && kindsClash cfg ts
  | _ => false

/-- Exact `type_union_branches` (`unification.rs:842-867`), sorted by `TypeAtom.rank`. -/
def typeUnionBranches (s : JSchema) : Option (List JSchema) :=
  let mk (ts : List TypeAtom) (ps : SchemaPropsOpt) (req : Option (List String))
      (it : JSchemaOpt) (ap : JSchemaOpt) : Option (List JSchema) :=
    if (ts.filter (· != .null)).length < 2 then none
    else
      let sorted := ts.foldr insertTypeByRank []
      some (sorted.map fun t =>
        match t with
        | .object =>
            match ap with
            | .some v => .map false v defaultMapKwOrder
            | .none =>
                match ps with
                | .none => .typeOnly [.object]
                | .some p =>
                    .record false (.some p) req (defaultRecordKwOrder true req.isSome)
        | .array =>
            match it with
            | .none => .typeOnly [.array]
            | .some i => .array false (.some i) (defaultArrayKwOrder true)
        | other => .typeOnly [other])
  match s with
  | .typeOnly ts => mk ts .none none .none .none
  | .multiType ts ps req it ap _ => mk ts ps req it ap
  | _ => none

/-- Exact `union_branches` (`unification.rs:985-1000`), structurally bounded by `fuel`. -/
def unionBranchesAux (fuel : Nat) (cfg : Config) (s : JSchema) : List JSchema :=
  match fuel with
  | 0 => [s]
  | f + 1 =>
      match s with
      | .anyOf bs => bs.toList.flatMap (unionBranchesAux f cfg)
      | other =>
          if typeUnionClashes cfg other then
            match typeUnionBranches other with
            | some brs => brs
            | none => [other]
          else [other]

def propsOptIsSome : SchemaPropsOpt → Bool
  | .none => false
  | .some _ => true

def schemaOptIsSome : JSchemaOpt → Bool
  | .none => false
  | .some _ => true

/-- Exact `without_null` (`unification.rs:1016-1034`). -/
def withoutNull (s : JSchema) : Option JSchema × Bool :=
  let orig := s
  let inner := normaliseNullable s
  let wrapped := inner != orig
  match inner with
  | .typeOnly [.null] => (none, true)
  | .typeOnly ts =>
      if ts.contains .null then
        let rest := ts.filter (· != .null)
        match rest with
        | [] => (none, true)
        | rs => (some (.typeOnly rs), true)
      else (some inner, wrapped)
  | .array nb it kw =>
      if nb then (some (.array false it kw), true) else (some inner, wrapped)
  | .record nb ps req kw =>
      if nb then (some (.record false ps req kw), true) else (some inner, wrapped)
  | .map nb v kw =>
      if nb then (some (.map false v kw), true) else (some inner, wrapped)
  | .multiType ts ps req it ap kw =>
      if ts.contains .null then
        let rest := ts.filter (· != .null)
        match rest with
        | [] => (none, true)
        | [t] =>
            match t with
            | .object =>
                match ap with
                | .some v => (some (.map false v defaultMapKwOrder), true)
                | .none => (some (.record false ps req (defaultRecordKwOrder (propsOptIsSome ps) req.isSome)), true)
            | .array => (some (.array false it (defaultArrayKwOrder (schemaOptIsSome it))), true)
            | other => (some (.typeOnly [other]), true)
        | rs => (some (.multiType rs ps req it ap kw), true)
      else (some inner, wrapped)
  | _ => (some inner, wrapped)

/-- Helper: whether `s` has a single JSON Schema string `"type"` (`unification.rs:1050`). -/
def hasSingleType (s : JSchema) : Bool :=
  (schemaTypes s).length == 1

/-- Helper: `is_array_schema` on normalized single-type branch. -/
def isArrayLike : JSchema → Bool
  | .array _ _ _ => true
  | .typeOnly [.array] => true
  | _ => false

/-- Helper: `is_empty_array_items` (`unification.rs:362, 1065`). -/
def nonEmptyArrayItems : JSchema → Option JSchema
  | .array _ (.some .empty) _ => none
  | .array _ (.some it) _ => some it
  | _ => none

mutual
/-- Helper: `contains_anyof` (`map_inference.rs:621`). -/
def containsAnyOf : JSchema → Bool
  | .anyOf _ => true
  | .array _ (.some it) _ => containsAnyOf it
  | .record _ (.some ps) _ _ => propsContainAnyOf ps
  | .map _ v _ => containsAnyOf v
  | .multiType _ ps _ it ap _ =>
      (match ps with | .none => false | .some p => propsContainAnyOf p) ||
      (match it with | .none => false | .some i => containsAnyOf i) ||
      (match ap with | .none => false | .some a => containsAnyOf a)
  | _ => false

def propsContainAnyOf : SchemaProps → Bool
  | .nil => false
  | .cons _ v t => containsAnyOf v || propsContainAnyOf t
end

/-- Helper: whether a schema has `null` inside its `type` array (excluding bare `null`). -/
def hasTypedNull (s : JSchema) : Bool :=
  let ts := schemaTypes s
  ts.length ≥ 2 && ts.contains .null

/-- `unify_scalar_schemas` (`unification.rs:400-425`). -/
def unifyScalarSchemasFull (cleanNull : Bool) (schemas : List JSchema) : Option JSchema :=
  match schemas with
  | [] => none
  | _ =>
      let bts := schemas.filterMap baseTypeAtom
      if bts.length != schemas.length then none
      else
        match bts with
        | [] => none
        | b :: bs =>
            if bs.all (· == b) then
              some (makeNullableWith cleanNull (.typeOnly [b]))
            else none

/-- Helper: collect fields across record schemas WITH `unified_anyofs` deferral
    (`unification.rs:648-683`). -/
def collectRecordFieldsD3 (anyOfUnify : String → List JSchema → Option JSchema)
    (schemas : List JSchema) :
    Option (List (String × List JSchema) × List (String × Nat) × List (String × Nat)) :=
  let step := schemas.foldlM (fun (fs, cs, rs, deferred) s =>
    let rs1 := (recordReqList s).foldl (fun r k => incCount k r) rs
    let propsOpt := match normaliseNullable s with
      | .record _ (.some ps) _ _ => some ps.toList
      | other => if isEmptyRecordSchemaFull other then some [] else none
    match propsOpt with
    | none => none
    | some pl =>
        let (fs', cs', def') := pl.foldl (fun (fa, ca, da) (k, v) =>
          let ca' := incCount k ca
          let vn := normaliseNullable v
          match vn with
          | .anyOf bs =>
              match anyOfUnify k bs.toList with
              | some u => (fa, ca', da ++ [(k, u)])
              | none => (addFieldSchema k vn fa, ca', da)
          | _ => (addFieldSchema k vn fa, ca', da)) (fs, cs, deferred)
        some (fs', cs', rs1, def')) ([], [], [], [])
  step.map fun (fs, cs, rs, deferred) =>
    let fs' := deferred.foldl (fun fa (k, u) => addFieldSchema k u fa) fs
    (fs', cs, rs)

/-- Helper: assemble unified record properties in exact `unification.rs:702-749` order
    (`in_all` first, then `in_some`, `required` iff `required_in == n`). -/
def finishUnifiedRecord (cleanNull : Bool) (n : Nat)
    (entries : List (String × Nat × Nat × JSchema)) : JSchema :=
  let (inAll, inSome) := entries.partition (fun (_, c, _, _) => c == n)
  let req := inAll.filterMap (fun (k, _, rc, _) => if rc == n then some k else none)
  let props :=
    inAll.map (fun (k, _, rc, u) => (k, if rc == n then u else makeNullableWith cleanNull u)) ++
    inSome.map (fun (k, _, _, u) => (k, makeNullableWith cleanNull u))
  let hasR := !req.isEmpty
  .record false (.some (SchemaProps.ofList props)) (if hasR then some req else none)
    (defaultRecordKwOrder true hasR)

/-- Helper: check if `s` is a non-empty record (with `properties`). -/
def isObjectSchemaFull : JSchema → Bool
  | .record _ (.some _) _ _ => true
  | _ => false

/-- D3 mutual unification kernel, structurally recursive on `fuel : Nat`. -/
def unifyRecordWith (cleanNull : Bool)
    (anyOfFn : String → List JSchema → Option JSchema)
    (fieldFn : String → List JSchema → Option JSchema)
    (schemas : List JSchema) : Option JSchema :=
  let n := schemas.length
  if n == 0 then none
  else if !schemas.all (fun s => isObjectSchemaFull (normaliseNullable s) || isEmptyRecordSchemaFull (normaliseNullable s)) then none
  else do
    let (fields, counts, reqIn) ← collectRecordFieldsD3 anyOfFn schemas
    let entries ← fields.mapM (fun (k, vs) => do
      let u ← fieldFn k vs
      pure (k, getCount k counts, getCount k reqIn, u))
    pure (finishUnifiedRecord cleanNull n entries)

/-- `try_mixed_scalar_promotion` helper parameterized by `fieldName`. -/
def tryMixedScalarPromoFull (a b : JSchema) (fieldName : String) : Option JSchema :=
  match baseTypeAtom a, baseTypeAtom b with
  | some ta, some tb =>
      if ta.isScalar && tb.isScalar && ta != tb then
        let k1 := Config.promotedScalarKey fieldName ta.name
        let k2 := Config.promotedScalarKey fieldName tb.name
        some (.record false (.some (.cons k1 a (.cons k2 b .nil))) none
          (defaultRecordKwOrder true false))
      else none
  | _, _ => none

/-- Full `schemas_compatible` parameterized by `cleanNull`. -/
def schemasCompatibleFull (cleanNull : Bool) (a b : JSchema) : Option JSchema :=
  if a == b then some a
  else if isNullSchema a then
    match b with
    | .typeOnly [.null] => some b
    | _ => some (makeNullableWith cleanNull b)
  else if isNullSchema b then
    match a with
    | .typeOnly [.null] => some a
    | _ => some (makeNullableWith cleanNull a)
  else if nonNullView a == nonNullView b then
    some (makeNullableWith cleanNull (nonNullView a))
  else none

/-- Exact `promotion_field_name` (`unification.rs:247-251`): rightmost path segment
    not in `["", "items", "additionalProperties"]`, defaulting to `"value"`. -/
def promotionFieldName (path : List String) : String :=
  (path.reverse.find? (fun s => !s.isEmpty && s != "items" && s != "additionalProperties")).getD "value"

/-- Whether `s` is a map schema (object with `additionalProperties`, `unification.rs:56-58`). -/
def isMapSchemaFull : JSchema → Bool
  | .map _ _ _ => true
  | _ => false

/-- Strict `"type" == "array"` check used by `unified_values` (`map_inference.rs:595`),
    rejecting nullable `["null", "array"]`. -/
def hasStrictArrayType : JSchema → Bool
  | .array false _ _ => true
  | .typeOnly [.array] => true
  | _ => false

/-- Extracts `items` for `unified_values` (`map_inference.rs:598`): returns `none` if omitted
    (NOTE: keeps `.empty` unlike `unify_array_schemas`). -/
def strictArrayItems? : JSchema → Option JSchema
  | .array false (.some it) _ => some it
  | _ => none

/-- Exact `needs_scalar_promo` predicate (`unification.rs:617-621`). -/
def needsScalarPromo (cfg : Config) (schemas : List JSchema) : Bool :=
  cfg.wrapScalars &&
    ((schemas.any isScalarSchema && schemas.any isObjectSchemaFull) ||
     (schemas.any isArrayLike && schemas.any (fun s => !isArrayLike s)))

/-- Exact `unify_map_schemas` (`unification.rs:453-509`). -/
def unifyMapSchemasWith (cleanNull : Bool)
    (checkFn : List JSchema → Option JSchema)
    (schemas : List JSchema) : Option JSchema :=
  if schemas.isEmpty then none
  else do
    let aps ← schemas.mapM (fun s =>
      match normaliseNullable s with
      | .map _ v _ => some v
      | _ => none)
    let (nulls, typed) := aps.partition isNullValues
    let valOpt := match typed with
      | [] => some (JSchema.typeOnly [.null])
      | _ => (checkFn typed).map (fun v =>
          if nulls.isEmpty then v else makeNullableWith cleanNull v)
    valOpt.map (fun v => .map false v defaultMapKwOrder)

/-- Exact `unify_maps_beside_null_values` (`unification.rs:316-338`). -/
def unifyMapsBesideNullValuesWith (cleanNull : Bool)
    (checkFn : List JSchema → Option JSchema)
    (a b : JSchema) : Option JSchema :=
  match normaliseNullable a, normaliseNullable b with
  | .map nba va _, .map nbb vb _ =>
      if !(isNullValues va || isNullValues vb || nonNullView va == nonNullView vb) then none
      else
        (unifyMapSchemasWith cleanNull checkFn [a, b]).map (fun m =>
          if nba || nbb then makeNullableWith cleanNull m else m)
  | _, _ => none

/-- Exact `unify_forced_maps` (`unification.rs:432-450`). -/
def unifyForcedMapsWith (cfg : Config) (cleanNull : Bool) (fieldName : String)
    (a b : JSchema) : Option JSchema :=
  if cfg.lookupForce fieldName != some .map then none
  else
    match normaliseNullable a, normaliseNullable b with
    | .map nba va _, .map nbb vb _ =>
        let vals := mapValueSchema cfg (some fieldName) [va, vb] false
        let m := JSchema.map false vals defaultMapKwOrder
        some (if nba || nbb then makeNullableWith cleanNull m else m)
    | _, _ => none

/-- Unify one field's schemas by binary halves (`len < 10` base, `unification.rs:592-607`),
    structurally bounded by `fuel`. Does NOT promote scalars across halves. -/
def unifyFieldHalvesWith (seqFn : String → List JSchema → Option JSchema)
    (pairCheck : String → List JSchema → Option JSchema) :
    Nat → String → List JSchema → Option JSchema
  | 0, _, _ => none
  | f + 1, fieldName, schemas =>
      if schemas.length < 10 then seqFn fieldName schemas
      else
        let mid := schemas.length / 2
        match unifyFieldHalvesWith seqFn pairCheck f fieldName (schemas.take mid),
              unifyFieldHalvesWith seqFn pairCheck f fieldName (schemas.drop mid) with
        | some l, some r => pairCheck fieldName [l, r]
        | _, _ => none

structure UnifyOps where
  checkUnifiable : String → List JSchema → Option JSchema
  checkUnifiableItem : String → List JSchema → Option JSchema
  unifyFieldSeq : String → List JSchema → Option JSchema
  unifyIntoArray : List JSchema → Option JSchema
  unifyAnyOf : String → List JSchema → Option JSchema

/-- Structurally recursive D3+D4 unification bundle (zero `WellFounded.fix`). -/
def unifyOps (cfg : Config) (cleanNull : Bool) : Nat → UnifyOps
  | 0 =>
      { checkUnifiable := fun _ _ => none
        checkUnifiableItem := fun _ _ => none
        unifyFieldSeq := fun _ _ => none
        unifyIntoArray := fun _ => none
        unifyAnyOf := fun _ _ => none }
  | f + 1 =>
      let prev := unifyOps cfg cleanNull f
      let checkUnifiable (fieldName : String) (schemas : List JSchema) : Option JSchema :=
        if schemas.isEmpty then none
        -- 1. All arrays (`unification.rs:1139-1145`, drops outer nullability, filters `{}`/missing items)
        else if schemas.all (fun s => isArrayLike (normaliseNullable s)) then
          let nonEmpty := schemas.filterMap (fun s => nonEmptyArrayItems (normaliseNullable s))
          match nonEmpty with
          | [] => some (.array false .none (defaultArrayKwOrder false))
          | [only] => some (.array false (.some only) (defaultArrayKwOrder true))
          | its =>
              (prev.checkUnifiableItem fieldName its).map (fun u =>
                .array false (.some u) (defaultArrayKwOrder true))
        -- 2. All maps or empty records (`unification.rs:1148-1180`: all empty records → `map(string)`!)
        else if schemas.all (fun s =>
            isMapSchemaFull (normaliseNullable s) || isEmptyRecordSchemaFull (normaliseNullable s)) then
          let maps := schemas.filter (fun s => isMapSchemaFull (normaliseNullable s))
          if maps.isEmpty then
            some (.map false (.typeOnly [.string]) defaultMapKwOrder)
          else
            unifyMapSchemasWith cleanNull (prev.checkUnifiable fieldName) maps
        -- 3. All records or empty records (`unification.rs:1183-1192`)
        else if schemas.all (fun s =>
            isObjectSchemaFull (normaliseNullable s) || isEmptyRecordSchemaFull (normaliseNullable s)) then
          let fieldFn (fn : String) (ss : List JSchema) : Option JSchema :=
            if needsScalarPromo cfg ss || ss.length < 50 then
              prev.unifyFieldSeq fn ss
            else
              unifyFieldHalvesWith prev.unifyFieldSeq prev.checkUnifiable 16 fn ss
          unifyRecordWith cleanNull prev.unifyAnyOf fieldFn schemas
        -- 4. All scalars (`unification.rs:1195-1201`)
        else if schemas.all (fun s => isScalarSchema (normaliseNullable s)) then
          unifyScalarSchemasFull cleanNull (schemas.map normaliseNullable)
        else none
      let checkUnifiableItem (fieldName : String) (schemas : List JSchema) : Option JSchema :=
        match prev.checkUnifiable fieldName schemas with
        | some u => some u
        | none =>
            let recsAndScalars := schemas.all (fun s =>
              isScalarSchema s || isObjectSchemaFull s || isEmptyRecordSchemaFull s)
            let arrsAndOthers := schemas.any isArrayLike && schemas.any (fun s => !isArrayLike s)
            if !(cfg.wrapScalars && (recsAndScalars || arrsAndOthers)) then none
            else prev.unifyAnyOf fieldName schemas
      let unifyFieldSeq (fieldName : String) (schemas : List JSchema) : Option JSchema :=
        match schemas with
        | [] => none
        | first :: rest =>
            rest.foldlM (fun acc s =>
              if acc == s then some acc
              else match schemasCompatibleFull cleanNull acc s with
                | some u => some u
                | none =>
                    match unifyMapsBesideNullValuesWith cleanNull (prev.checkUnifiable fieldName) acc s with
                    | some m => some m
                    | none =>
                        match unifyForcedMapsWith cfg cleanNull fieldName acc s with
                        | some m => some m
                        | none =>
                            let recLike (x : JSchema) := isObjectSchemaFull x || isEmptyRecordSchemaFull x
                            if (isArrayLike acc && isArrayLike s) || (recLike acc && recLike s) then
                              prev.checkUnifiable fieldName [acc, s]
                            else if !cfg.wrapScalars then none
                            else if isObjectSchemaFull acc && isScalarSchema s then
                              match baseTypeAtom s with
                              | some tb =>
                                  let wk := Config.promotedScalarKey fieldName tb.name
                                  let prom := .record false (.some (.cons wk s .nil)) none (defaultRecordKwOrder true false)
                                  match prev.checkUnifiable fieldName [acc, prom] with
                                  | some (.record nb ps _ _) =>
                                      some (.record nb ps none (defaultRecordKwOrder (propsOptIsSome ps) false))
                                  | other => other
                              | none => none
                            else if isObjectSchemaFull s && isScalarSchema acc then
                              match baseTypeAtom acc with
                              | some ta =>
                                  let wk := Config.promotedScalarKey fieldName ta.name
                                  let prom := .record false (.some (.cons wk acc .nil)) none (defaultRecordKwOrder true false)
                                  match prev.checkUnifiable fieldName [s, prom] with
                                  | some (.record nb ps _ _) =>
                                      some (.record nb ps none (defaultRecordKwOrder (propsOptIsSome ps) false))
                                  | other => other
                              | none => none
                            else if isScalarSchema acc && isScalarSchema s then
                              tryMixedScalarPromoFull acc s fieldName
                            else prev.unifyAnyOf fieldName [acc, s]) first
      let unifyIntoArray (schemas : List JSchema) : Option JSchema :=
        let splitRes := schemas.foldlM (fun (arrs, oth, nb) s =>
          let (sw, hasN) := withoutNull s
          let nb' := nb || hasN
          match sw with
          | none => some (arrs, oth, nb')
          | some s' =>
              -- Single-type gate (`unification.rs:1050`)
              if !hasSingleType s' then none
              else if isArrayLike s' then some (arrs ++ [s'], oth, nb')
              else some (arrs, oth ++ [s'], nb')) ([], [], false)
        match splitRes with
        | none => none
        | some (arrs, oth, nullable) =>
            if arrs.isEmpty || oth.isEmpty then none
            else
              let (arrItems, nullItems) := arrs.foldl (fun (acc, ni) a =>
                match nonEmptyArrayItems a with
                | none => (acc, ni)
                | some it =>
                    if isNullSchema it then (acc, true)
                    else (acc ++ [it], ni)) ([], false)
              let items := arrItems ++ oth
              let unifiedOpt := match items with
                | [only] => some only
                | _ =>
                    match prev.checkUnifiable "" items with
                    | some u => some u
                    | none => prev.unifyAnyOf "" items
              unifiedOpt.map fun u =>
                let it' := if nullItems then makeNullableWith cleanNull u else u
                let arr := JSchema.array false (.some it') (defaultArrayKwOrder true)
                if nullable then
                  .anyOf (.cons arr (.cons (.typeOnly [.null]) .nil))
                else arr
      let unifyAnyOf (fieldName : String) (schemas : List JSchema) : Option JSchema :=
        if !cfg.wrapScalars then none
        else
          let flat :=
            if schemas.any (fun s => match s with | .anyOf _ => true | o => typeUnionClashes cfg o)
            then schemas.flatMap (unionBranchesAux (f + 1) cfg)
            else schemas
          match prev.unifyIntoArray flat with
          | some arr => some arr
          | none =>
              let nullable := flat.any isNullSchema
              let nonNull := flat.filter (fun s => !isNullSchema s)
              -- `unification.rs:920-924`: `null` beside ≥2 unifiable schemas (non-monotone in null!).
              let nullUnified :=
                if nullable && nonNull.length ≥ 2 then
                  (prev.checkUnifiable fieldName nonNull).map (makeNullableWith cleanNull)
                else none
              match nullUnified with
              | some u => some u
              | none =>
                  let allNumeric := nonNull.length ≥ 2 && nonNull.all (fun s =>
                    match baseTypeAtom s with | some .integer | some .number => true | _ => false)
                  if allNumeric then
                    let anyNull := nullable || nonNull.any hasTypedNull
                    some (if anyNull then makeNullableWith cleanNull (.typeOnly [.number])
                          else .typeOnly [.number])
                  else
                    let hasScalars := flat.any isScalarSchema
                    let hasObjects := flat.any (fun s => isObjectSchemaFull s || isEmptyRecordSchemaFull s)
                    let scalarKinds := flat.filterMap (fun s =>
                      match baseTypeAtom (normaliseNullable s) with
                      | some t => if t.isScalar then some t else none
                      | none => none)
                    if !hasScalars || !(hasObjects || kindsClash cfg scalarKinds) then none
                    else
                      let promotedOpt := nonNull.mapM (fun s =>
                        if !isScalarSchema s then some s
                        else match baseTypeAtom s with
                          | some t =>
                              let wk := Config.promotedScalarKey fieldName t.name
                              some (.record false (.some (.cons wk s .nil)) none (defaultRecordKwOrder true false))
                          | none => none)
                      match promotedOpt with
                      | none => none
                      | some ps =>
                          (prev.checkUnifiable fieldName ps).map (fun u =>
                            if nullable then makeNullableWith cleanNull u else u)
      { checkUnifiable, checkUnifiableItem, unifyFieldSeq, unifyIntoArray, unifyAnyOf }

def checkUnifiableD3 (fuel : Nat) (cfg : Config) (cleanNull : Bool) (fieldName : String)
    (schemas : List JSchema) : Option JSchema :=
  (unifyOps cfg cleanNull fuel).checkUnifiable fieldName schemas

def checkUnifiableFull (fuel : Nat) (cfg : Config) (cleanNull : Bool) (path : List String)
    (schemas : List JSchema) : Option JSchema :=
  checkUnifiableD3 fuel cfg cleanNull (promotionFieldName path) schemas

def checkUnifiableItemD3 (fuel : Nat) (cfg : Config) (cleanNull : Bool) (fieldName : String)
    (schemas : List JSchema) : Option JSchema :=
  (unifyOps cfg cleanNull fuel).checkUnifiableItem fieldName schemas

def checkUnifiableItemFull (fuel : Nat) (cfg : Config) (cleanNull : Bool) (path : List String)
    (schemas : List JSchema) : Option JSchema :=
  checkUnifiableItemD3 fuel cfg cleanNull (promotionFieldName path) schemas

def unifyFieldSeqD3 (fuel : Nat) (cfg : Config) (cleanNull : Bool) (fieldName : String)
    (schemas : List JSchema) : Option JSchema :=
  (unifyOps cfg cleanNull fuel).unifyFieldSeq fieldName schemas

/-- Exact `unify_field_schemas` (`unification.rs:611-627`): switches to binary halves split
    when `schemas.length ≥ 50 && !needsScalarPromo cfg schemas`. -/
def unifyFieldSchemasFull (fuel : Nat) (cfg : Config) (cleanNull : Bool) (fieldName : String)
    (schemas : List JSchema) : Option JSchema :=
  if needsScalarPromo cfg schemas || schemas.length < 50 then
    unifyFieldSeqD3 fuel cfg cleanNull fieldName schemas
  else
    unifyFieldHalvesWith
      (unifyFieldSeqD3 fuel cfg cleanNull)
      (checkUnifiableD3 fuel cfg cleanNull)
      16 fieldName schemas

def unifyIntoArrayAux (fuel : Nat) (cfg : Config) (cleanNull : Bool)
    (schemas : List JSchema) : Option JSchema :=
  (unifyOps cfg cleanNull fuel).unifyIntoArray schemas

def unifyAnyOfFullAux (fuel : Nat) (cfg : Config) (cleanNull : Bool) (fieldName : String)
    (schemas : List JSchema) : Option JSchema :=
  (unifyOps cfg cleanNull fuel).unifyAnyOf fieldName schemas

/-- Exact `unify_rewritten_into_array` (`unification.rs:1004-1012`). -/
def unifyRewrittenIntoArray (cfg : Config) (cleanNull : Bool) (branches : List JSchema) :
    Option JSchema :=
  if !cfg.wrapScalars then none
  else unifyIntoArrayAux 16 cfg cleanNull branches

/-- Hoisted property mapper for `processAnyOfUnionsAux` (zero `WellFounded.fix`). -/
def processAnyOfUnionsPropsWith (fn : String → JSchema → JSchema) : SchemaProps → SchemaProps
  | .nil => .nil
  | .cons k v t => .cons k (fn k v) (processAnyOfUnionsPropsWith fn t)

/-- Exact `process_anyof_unions` (`map_inference.rs:167-222`):
    NOTE the shipped bug: for non-`properties` children (`items`, `additionalProperties`),
    it keeps the enclosing `fieldName` rather than clearing it! -/
def processAnyOfUnionsAux (fuel : Nat) (cfg : Config) (cleanNull : Bool)
    (fieldName : String) (s : JSchema) : JSchema :=
  match fuel with
  | 0 => s
  | f + 1 =>
      match s with
      | .anyOf bs =>
          match unifyAnyOfFullAux 16 cfg cleanNull fieldName bs.toList with
          | some u => processAnyOfUnionsAux f cfg cleanNull fieldName u
          | none =>
              .anyOf (SchemaList.ofList (bs.toList.map (processAnyOfUnionsAux f cfg cleanNull fieldName)))
      | .record nb (.some ps) req kw =>
          .record nb (.some (processAnyOfUnionsPropsWith (processAnyOfUnionsAux f cfg cleanNull) ps)) req kw
      | .array nb (.some it) kw =>
          -- Shipped bug (`map_inference.rs:202-208`): retains `fieldName`!
          .array nb (.some (processAnyOfUnionsAux f cfg cleanNull fieldName it)) kw
      | .map nb v kw =>
          -- Shipped bug (`map_inference.rs:202-208`): retains `fieldName`!
          .map nb (processAnyOfUnionsAux f cfg cleanNull fieldName v) kw
      | other => other

/-- Exact `unified_values` (`map_inference.rs:569-629`):
    - Homogeneous check via `nonNullView` (retains `CE11` null-stripping).
    - Strict all-array check (`hasStrictArrayType`: `"type" == "array"` only, requires `items`).
    - General fallback `checkUnifiableFull`.
    - Post-unification `processAnyOfUnionsAux` (retains `map_inference.rs:626` field-name leak). -/
def unifiedValuesFull (cfg : Config) (cleanNull : Bool) (fieldName : Option String)
    (props : List (String × JSchema)) : Option JSchema :=
  match props with
  | [] => none
  | (_, first) :: rest =>
      let fv := nonNullView first
      let fname := fieldName.getD ""
      let raw : Option JSchema :=
        if rest.all (fun (_, v) => nonNullView v == fv) then
          some fv
        else if !cfg.unifyMaps then none
        else if props.any (fun (k, _) => cfg.isNoUnify k) then none
        else
          let children := props.map Prod.snd
          if children.all hasStrictArrayType then
            match children.mapM strictArrayItems? with
            | none => none
            | some items =>
                (checkUnifiableItemFull 16 cfg cleanNull [fname] items).map (fun u =>
                  .array false (.some u) (defaultArrayKwOrder true))
          else
            checkUnifiableFull 16 cfg cleanNull [fname] children
      raw.map (fun v =>
        if containsAnyOf v then processAnyOfUnionsAux 8 cfg cleanNull fname v else v)

/-- Parameterized property rewriter for `rewriteObjectsFullAux`. -/
def rewritePropsFullWith (rwFn : List String → Option String → Bool → JSchema → JSchema)
    (path : List String) : SchemaProps → SchemaProps
  | .nil => .nil
  | .cons k v t => .cons k (rwFn (path ++ [k]) (some k) false v) (rewritePropsFullWith rwFn path t)

/-- Extended Layer-2 `rewrite_objects` (D3 stage: bare-object conversion + full `anyOf` /
    `type_union_clashes` / `unify_rewritten_into_array` / `.multiType` recursion).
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
              -- `type_union_clashes` (`map_inference.rs:330-341`).
              let clashUnified : Option JSchema :=
                if typeUnionClashes cfg s then
                  match typeUnionBranches s with
                  | some brs => unifyAnyOfFullAux 16 cfg cleanNull (fieldName.getD "") brs
                  | none => none
                else none
              match clashUnified with
              | some u => rewriteObjectsFullAux f cfg path fieldName isRoot cleanNull u
              | none =>
                  match s with
                  | .anyOf bs =>
                      let bl := bs.toList
                      match unifyAnyOfFullAux 16 cfg cleanNull (fieldName.getD "") bl with
                      | some u => rewriteObjectsFullAux f cfg path fieldName isRoot cleanNull u
                      | none =>
                          -- Note: `anyOf` recurses with `isRoot = false`, bypassing root `no_root_map`!
                          let rwBranches := bl.map (rewriteObjectsFullAux f cfg path fieldName false cleanNull)
                          match unifyRewrittenIntoArray cfg cleanNull rwBranches with
                          | some arr => arr
                          | none => .anyOf (SchemaList.ofList rwBranches)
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
                                    match unifiedValuesFull cfg cleanNull fieldName pl with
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
                        | .multiType ts ps req it ap kw =>
                            let ps' := match ps with
                              | .none => .none
                              | .some p => .some (rwProps p)
                            let it' := match it with
                              | .none => .none
                              | .some i => .some (rewriteObjectsFullAux f cfg (path ++ ["items"]) none false cleanNull i)
                            let ap' := match ap with
                              | .none => .none
                              | .some a => .some (rewriteObjectsFullAux f cfg (path ++ ["additionalProperties"]) none false cleanNull a)
                            .multiType ts ps' req it' ap' kw
                        | o => o

def rewriteObjectsFull (cfg : Config) (fieldName : Option String) (isRoot : Bool)
    (s : JSchema) (cleanNull : Bool := false) : JSchema :=
  rewriteObjectsFullAux 32 cfg [] fieldName isRoot cleanNull s

def finalizeFull (cfg : Config) (s : JSchema) (cleanNull : Bool := false) : JSchema :=
  reorderUnions (rewriteObjectsFull cfg none true s cleanNull)

/-- Extended normalization (`normaliseValFull`): routes scalars into promoted record
    keys (`<prefix>__<type>`) and wraps non-arrays into singleton arrays. -/
def normaliseValFullAux (fuel : Nat) (cfg : NormCfg) (fieldPrefix : String)
    (s : JSchema) (v : JVal) : JVal :=
  match fuel with
  | 0 => v
  | f + 1 =>
      match s with
      | .record nb (.some ps) _ _ =>
          match v with
          | .null =>
              if nb then .null
              else .obj (normFieldsFull f cfg ps .nil)
          | .obj fs => .obj (normFieldsFull f cfg ps fs)
          | scalar =>
              let scalarAtom? : Option TypeAtom := match scalar with
                | .bool _ => some .boolean
                | .int _ => some .integer
                | .float _ => some .number
                | .str _ => some .string
                | _ => none
              match scalarAtom? with
              | some t =>
                  let wk := Config.promotedScalarKey fieldPrefix t.name
                  if (ps.lookup wk).isSome then
                    let fields := ps.toList.map (fun (k, sch) =>
                      if k == wk then (k, normaliseValFullAux f cfg k sch scalar)
                      else (k, .null))
                    .obj (JFieldList.ofList fields)
                  else .null
              | none => .null
      | .array _ (.some it) _ =>
          match v with
          | .null => .null
          | .arr .nil => if cfg.emptyAsNull then .null else .arr .nil
          | .arr xs => .arr (normListFull f cfg it xs)
          | other => .arr (.cons (normaliseValFullAux f cfg "" it other) .nil)
      | other => Ref.normaliseValAux f cfg other v
where
  normFieldsFull (f : Nat) (cfg : NormCfg) (ps : SchemaProps) (fs : JFieldList) : JFieldList :=
    match ps with
    | .nil => .nil
    | .cons k sch rest =>
        let fv := (fs.lookupFirst k).getD .null
        .cons k (normaliseValFullAux f cfg k sch fv) (normFieldsFull f cfg rest fs)
  normListFull (f : Nat) (cfg : NormCfg) (it : JSchema) (vs : JValList) : JValList :=
    match vs with
    | .nil => .nil
    | .cons h t => .cons (normaliseValFullAux f cfg "" it h) (normListFull f cfg it t)

def normaliseValFull (cfg : NormCfg) (fieldPrefix : String) (s : JSchema) (v : JVal) : JVal :=
  normaliseValFullAux 16 cfg fieldPrefix s v

/-! ## D2 Contracts (All 9 Preserved) -/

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

private theorem typeUnionClashes_bareObject_false (cfg : Config) (s : JSchema) (nb : Bool)
    (hBare : bareObjectNullable? s = some nb) :
    typeUnionClashes cfg s = false := by
  cases s with
  | typeOnly ts =>
      cases ts with
      | nil => simp [bareObjectNullable?] at hBare
      | cons t1 rest =>
          cases rest with
          | nil =>
              cases t1 <;> simp [bareObjectNullable?] at hBare
              rfl
          | cons t2 rest2 =>
              cases rest2 with
              | nil =>
                  match t1, t2, hBare with
                  | .null, .object, _ => cases hc : cfg.coerceStrings <;> simp [typeUnionClashes, kindsClash, hc] <;> decide
                  | .object, .null, _ => cases hc : cfg.coerceStrings <;> simp [typeUnionClashes, kindsClash, hc] <;> decide
              | cons _ _ => simp [bareObjectNullable?] at hBare
  | record _ _ _ _ => rfl
  | _ => simp [bareObjectNullable?] at hBare

/-- At `map_threshold = 0`, a non-root bare nullable object `["null","object"]` converts to
    nullable `map(null)` (preserving `null`, contrasting `CE12`). -/
theorem rewriteObjectsFull_bareObject_preserves_null
    (f : Nat) (cfg : Config) (path : List String) (fn : Option String) (cleanNull : Bool)
    (hThresh : cfg.mapThreshold = 0)
    (hForce : fn.bind cfg.lookupForce = none) :
    rewriteObjectsFullAux (f + 1) cfg path fn false cleanNull (.typeOnly [.null, .object]) =
    .map true (.typeOnly [.null]) defaultMapKwOrder := by
  have hp := promoted_eq_none_of_not_scalar cfg fn (.typeOnly [.null, .object])
    (by intro t ht; simp [baseTypeAtom, schemaTypes] at ht; subst ht; rfl)
  have hc : typeUnionClashes cfg (.typeOnly [.null, .object]) = false :=
    typeUnionClashes_bareObject_false cfg _ true rfl
  unfold rewriteObjectsFullAux
  rw [hForce]; dsimp only []
  rw [hp]; dsimp only []
  simp [hc, hThresh, isEmptyRecordSchemaFull, bareObjectNullable?, convertBareObjectToMap]

/-- At root with `no_root_map = true`, a bare object is NOT converted to `map(null)`. -/
theorem rewriteObjectsFull_bareObject_root_gated
    (f : Nat) (cfg : Config) (path : List String) (cleanNull : Bool)
    (hNoRoot : cfg.noRootMap = true) :
    rewriteObjectsFullAux (f + 1) cfg path none true cleanNull (.typeOnly [.object]) =
    .typeOnly [.object] := by
  have hc : typeUnionClashes cfg (.typeOnly [.object]) = false :=
    typeUnionClashes_bareObject_false cfg _ false rfl
  unfold rewriteObjectsFullAux
  simp [hc, hNoRoot, isEmptyRecordSchemaFull, bareObjectNullable?]

/-- `force_field_types = [(name, .record)]` blocks bare-object map conversion even when
    `map_threshold = 0`. -/
theorem rewriteObjectsFull_bareObject_forceRecord_blocks
    (f : Nat) (cfg : Config) (path : List String) (name : String) (cleanNull : Bool)
    (hForce : cfg.lookupForce name = some .record) :
    rewriteObjectsFullAux (f + 1) cfg path (some name) false cleanNull (.typeOnly [.object]) =
    .typeOnly [.object] := by
  unfold rewriteObjectsFullAux
  simp [hForce]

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
  have hp := promoted_eq_none_of_not_scalar cfg fn (.typeOnly [.object])
    (by intro t ht; simp [baseTypeAtom, schemaTypes] at ht; subst ht; rfl)
  have hc : typeUnionClashes cfg (.typeOnly [.object]) = false :=
    typeUnionClashes_bareObject_false cfg _ false rfl
  unfold rewriteObjectsFullAux
  rw [hForce]; dsimp only []
  rw [hp]; dsimp only []
  simp [hc, hne]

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
  have h1 : unifyAnyOfFullAux 16 cfg cleanNull "" [.typeOnly [.object], .typeOnly [.string]] = none := by
    simp [unifyAnyOfFullAux, unifyOps, hWrap]
  have hObj : rewriteObjectsFullAux (f + 1) cfg [] none false cleanNull (.typeOnly [.object]) =
      .map false (.typeOnly [.null]) defaultMapKwOrder := by
    unfold rewriteObjectsFullAux
    simp [typeUnionClashes, hThresh, isEmptyRecordSchemaFull, bareObjectNullable?, convertBareObjectToMap]
  have hStr : rewriteObjectsFullAux (f + 1) cfg [] none false cleanNull (.typeOnly [.string]) =
      .typeOnly [.string] := by
    unfold rewriteObjectsFullAux
    simp [typeUnionClashes, isEmptyRecordSchemaFull, bareObjectNullable?]
  have h2 : unifyRewrittenIntoArray cfg cleanNull
      [.map false (.typeOnly [.null]) defaultMapKwOrder, .typeOnly [.string]] = none := by
    simp [unifyRewrittenIntoArray, hWrap]
  unfold rewriteObjectsFullAux
  simp [typeUnionClashes, SchemaList.toList, SchemaList.ofList, h1, hObj, hStr, h2]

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
  have hc : typeUnionClashes cfg (.typeOnly [.object]) = false :=
    typeUnionClashes_bareObject_false cfg _ false rfl
  unfold rewriteObjectsFullAux
  simp [hForce, hProm, hc, hThresh, isEmptyRecordSchemaFull, bareObjectNullable?,
    convertBareObjectToMap, baseTypeAtom, schemaTypes, TypeAtom.isScalar]

private theorem rewriteObjectsFullAux_null
    (f : Nat) (cfg : Config) (path : List String) (cleanNull : Bool) :
    rewriteObjectsFullAux f cfg path none false cleanNull (.typeOnly [.null]) =
    .typeOnly [.null] := by
  cases f <;> simp [rewriteObjectsFullAux, typeUnionClashes, isEmptyRecordSchemaFull, bareObjectNullable?]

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
  have hc := typeUnionClashes_bareObject_false cfg s nb hBare
  have hm : m = .map nb (.typeOnly [.null]) defaultMapKwOrder := by
    have hp := promoted_eq_none_of_not_scalar cfg fn s hNotScalar
    unfold m rewriteObjectsFullAux
    rw [hForce]; dsimp only []
    rw [hp]; dsimp only []
    simp only [hc, Bool.false_eq_true, ↓reduceIte]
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
  rw [hForce]; dsimp only []
  rw [hp2]; dsimp only []
  simp [typeUnionClashes, isEmptyRecordSchemaFull, bareObjectNullable?, rewriteObjectsFullAux_null]

/-! ## D3. Positive Contracts & Shipped-Bug Counterexamples -/

theorem kindsClash_int_num_false (cfg : Config) :
    kindsClash cfg [.integer, .number] = false := by
  cases hc : cfg.coerceStrings <;> simp [kindsClash, hc] <;> decide

theorem kindsClash_coerceStrings_int_str (cfg : Config) (hc : cfg.coerceStrings = true) :
    kindsClash cfg [.integer, .string] = false := by
  simp [kindsClash, hc]; decide

theorem kindsClash_coerceStrings_obj_str (cfg : Config) (hc : cfg.coerceStrings = true) :
    kindsClash cfg [.object, .string] = true := by
  simp [kindsClash, hc]; decide

theorem unifyAnyOfFull_wrapScalars_false
    (f : Nat) (cfg : Config) (cleanNull : Bool) (fn : String) (ss : List JSchema)
    (hWrap : cfg.wrapScalars = false) :
    unifyAnyOfFullAux (f + 1) cfg cleanNull fn ss = none := by
  simp [unifyAnyOfFullAux, unifyOps, hWrap]

theorem unifyRewrittenIntoArray_wrapScalars_false
    (cfg : Config) (cleanNull : Bool) (bs : List JSchema)
    (hWrap : cfg.wrapScalars = false) :
    unifyRewrittenIntoArray cfg cleanNull bs = none := by
  simp [unifyRewrittenIntoArray, hWrap]

theorem anonymous_promoted_key_prefix (scalarType : String) :
    Config.promotedScalarKey "" scalarType = "__" ++ scalarType := rfl

theorem unifyIntoArray_uses_anonymous_prefix :
    unifyIntoArrayAux 6 {} false
      [.array false (.some (.record false (.some (.cons "a" (.typeOnly [.integer]) .nil)) (some ["a"])
        (defaultRecordKwOrder true true))) (defaultArrayKwOrder true),
       .typeOnly [.string]] =
    some (.array false (.some (.record false
      (.some (.cons "a" (.typeOnly [.null, .integer])
              (.cons "__string" (.typeOnly [.null, .string]) .nil)))
      none (defaultRecordKwOrder true false))) (defaultArrayKwOrder true)) := by
  rfl

theorem normaliseValFull_promoted_scalar_sound_and_lossless
    (cfg : NormCfg) (prefix_ s : String) :
    let sch := JSchema.record false
      (.some (.cons "a" (.typeOnly [.null, .integer])
              (.cons (Config.promotedScalarKey prefix_ "string") (.typeOnly [.null, .string]) .nil)))
      none (defaultRecordKwOrder true false)
    let out := normaliseValFull cfg prefix_ sch (.str s)
    acceptsBase sch out = true ∧
    (match out with
     | .obj fs => fs.lookupFirst (Config.promotedScalarKey prefix_ "string") = some (.str s)
     | _ => False) := by
  intro sch out
  have hne : Config.promotedScalarKey prefix_ "string" ≠ "a" := fun h => by
    have hlen := congrArg String.length h
    have h2 : ("__" : String).length = 2 := rfl
    have h6 : ("string" : String).length = 6 := rfl
    have h1 : ("a" : String).length = 1 := rfl
    simp [Config.promotedScalarKey, String.length_append, h2, h6, h1] at hlen
  have hbeq : (Config.promotedScalarKey prefix_ "string" == "a") = false :=
    beq_eq_false_iff_ne.mpr hne
  have hout : out = .obj (.cons "a" .null (.cons (Config.promotedScalarKey prefix_ "string") (.str s) .nil)) := by
    have hne_prop : ¬(prefix_ ++ "__" ++ "string" = "a") := hne
    simp [out, normaliseValFull, normaliseValFullAux,
      sch, SchemaProps.lookup, SchemaProps.toList, Ref.normaliseValAux,
      Config.promotedScalarKey, TypeAtom.name, hne_prop, JFieldList.ofList]
  constructor
  · rw [hout]
    dsimp only [sch]
    rw [acceptsBase.eq_def]
    simp only [Bool.true_and]
    rw [acceptsObjFields.eq_def]
    simp only [SchemaProps.lookup, beq_self_eq_true, ↓reduceIte]
    have ha : acceptsBase (.typeOnly [.null, .integer]) .null = true := by
      rw [acceptsBase.eq_def]; rfl
    rw [ha, Bool.true_and, acceptsObjFields.eq_def]
    simp only [SchemaProps.lookup, hbeq, Bool.false_eq_true, ↓reduceIte, beq_self_eq_true]
    have hs : acceptsBase (.typeOnly [.null, .string]) (.str s) = true := by
      rw [acceptsBase.eq_def]; rfl
    rw [hs, Bool.true_and, acceptsObjFields.eq_def]
  · rw [hout]
    simp [JFieldList.lookupFirst, hbeq]

theorem normaliseValFull_array_wrap_sound (cfg : NormCfg) (s : String) :
    let sch := JSchema.array false (.some (.typeOnly [.string])) (defaultArrayKwOrder true)
    let out := normaliseValFull cfg "" sch (.str s)
    out = .arr (.cons (.str s) .nil) ∧ acceptsBase sch out = true := by
  constructor
  · simp [normaliseValFull, normaliseValFullAux, Ref.normaliseValAux]
  · simp [normaliseValFull, normaliseValFullAux, Ref.normaliseValAux,
      acceptsBase.eq_def, acceptsAllList.eq_def, matchesTypeAtom]

/-- Base schema emitted by `Summary.fold` on `genson-cli/tests/data/prune_sensors.jsonl`
    (verified equal to `(Summary.fold docs).toBaseSchema` and live `genson-core` in
    `Layer2Vectors.lean` and `semantics_check/src/layer2.rs`). -/
def pruneSensorsBase : JSchema :=
  .record false (.some (.cons "sensor" (.typeOnly [.string])
    (.cons "readings" (.array false (.some (.anyOf (.cons
      (.record false (.some (.cons "t" (.typeOnly [.integer])
        (.cons "value" (.typeOnly [.number])
          (.cons "calibration" (.anyOf (.cons
            (.record false (.some (.cons "offset" (.typeOnly [.number]) .nil))
              (some ["offset"]) (defaultRecordKwOrder true true))
            (.cons (.typeOnly [.string]) .nil)))
            (.cons "error" (.typeOnly [.string]) .nil)))))
        (some ["t"]) (defaultRecordKwOrder true true))
      (.cons (.typeOnly [.string]) .nil))))
      (defaultArrayKwOrder true)) .nil)))
    (some ["readings", "sensor"]) (defaultRecordKwOrder true true)

/-- Exact end-to-end Layer-2 verification of `genson-cli/tests/data/prune_sensors.jsonl`
    (`calibration` deferred after `__string` via `unified_anyofs`). -/
theorem prune_sensors_finalizeFull_exact :
    finalizeFull {} pruneSensorsBase false =
      .record false (.some (.cons "sensor" (.typeOnly [.string])
        (.cons "readings" (.array false (.some (.record false
          (.some (.cons "t" (.typeOnly [.null, .integer])
            (.cons "value" (.typeOnly [.null, .number])
              (.cons "error" (.typeOnly [.null, .string])
                (.cons "__string" (.typeOnly [.null, .string])
                  (.cons "calibration" (.record true
                    (.some (.cons "offset" (.typeOnly [.null, .number])
                      (.cons "calibration__string" (.typeOnly [.null, .string]) .nil)))
                    none (defaultRecordKwOrder true false)) .nil))))))
          none (defaultRecordKwOrder true false))) (defaultArrayKwOrder true)) .nil)))
        (some ["readings", "sensor"]) (defaultRecordKwOrder true true) := by
  rfl

/-! ### D3 Shipped-Bug Counterexamples -/

/-- Bug (`unification.rs:761`, `on_dag/unification.rs:564`): `make_nullable` leaves
    multi-type arrays unchanged instead of prepending `"null"`, whereas `makeNullableClean`
    prepends `"null"`. -/
theorem ce_makeNullable_shipped_drops_null_on_multitype :
    let mt := JSchema.typeOnly [.integer, .string]
    makeNullableShipped mt = mt ∧
    makeNullableClean mt = .typeOnly [.null, .integer, .string] ∧
    acceptsBase (makeNullableShipped mt) .null = false ∧
    acceptsBase (makeNullableClean mt) .null = true := by
  refine ⟨rfl, rfl, ?_, ?_⟩
  · simp [makeNullableShipped, acceptsBase.eq_def, matchesTypeAtom]
  · change acceptsBase (.typeOnly [.null, .integer, .string]) .null = true
    rw [acceptsBase.eq_def]; rfl

/-- Bug (`map_inference.rs:202-208`): `process_anyof_unions` leaks the enclosing field name
    `"m"` through `additionalProperties`, promoting `"x"` to `"m__string"` instead of `"__string"`. -/
theorem ce_processAnyOfUnions_leaks_field_name :
    let inner := JSchema.map false
      (.anyOf (.cons (.record false (.some (.cons "a" (.typeOnly [.integer]) .nil)) (some ["a"])
                        (defaultRecordKwOrder true true))
                     (.cons (.typeOnly [.string]) .nil)))
      defaultMapKwOrder
    processAnyOfUnionsAux 4 {} false "m" inner ≠ processAnyOfUnionsAux 4 {} false "" inner := by
  intro inner h
  have hL : processAnyOfUnionsAux 4 {} false "m" inner =
      .map false (.record false (.some (.cons "a" (.typeOnly [.null, .integer])
        (.cons "m__string" (.typeOnly [.null, .string]) .nil))) none
        (defaultRecordKwOrder true false)) defaultMapKwOrder := rfl
  have hR : processAnyOfUnionsAux 4 {} false "" inner =
      .map false (.record false (.some (.cons "a" (.typeOnly [.null, .integer])
        (.cons "__string" (.typeOnly [.null, .string]) .nil))) none
        (defaultRecordKwOrder true false)) defaultMapKwOrder := rfl
  rw [hL, hR] at h
  injection h with _ hr
  injection hr with _ hp
  injection hp with hps
  injection hps with _ _ hps2
  injection hps2 with hkey
  exact absurd hkey (by decide)

/-- Bug (`unification.rs:920-924`): `unify_anyof_schemas` fails on `[array(int), array(str)]`
    but succeeds when `null` is added (returning nullable `array(...)`). -/
theorem ce_unifyAnyOf_non_monotone_in_null :
    let aInt := JSchema.array false (.some (.typeOnly [.integer])) (defaultArrayKwOrder true)
    let aStr := JSchema.array false (.some (.typeOnly [.string])) (defaultArrayKwOrder true)
    unifyAnyOfFullAux 8 {} false "f" [aInt, aStr] = none ∧
    (unifyAnyOfFullAux 8 {} false "f" [aInt, aStr, .typeOnly [.null]]).isSome = true := by
  constructor <;> rfl

/-- Residual promotion under `coerce_strings = true`: `["integer","string"]` does not clash,
    but `["boolean","integer","string"]` still clashes (because `boolean` and `integer` clash). -/
theorem ce_coerceStrings_residual_string_promotion :
    let cfg : Config := { coerceStrings := true }
    kindsClash cfg [.integer, .string] = false ∧
    kindsClash cfg [.boolean, .integer, .string] = true ∧
    typeUnionClashes cfg (.typeOnly [.boolean, .integer, .string]) = true := by
  refine ⟨rfl, rfl, rfl⟩

/-! ## D4. All-Array Map-Value Unification Contracts & Counterexamples -/

theorem promotionFieldName_ignores_items :
    promotionFieldName ["claims", "P31", "items"] = "P31" := rfl

theorem promotionFieldName_ignores_addProps :
    promotionFieldName ["m", "additionalProperties"] = "m" := rfl

theorem promotionFieldName_empty :
    promotionFieldName [] = "value" ∧
    promotionFieldName ["", "items", "additionalProperties"] = "value" := ⟨rfl, rfl⟩

theorem unifiedValuesFull_noUnify_blocks_heterogeneous
    (cfg : Config) (cleanNull : Bool) (fn : Option String) :
    let props : List (String × JSchema) :=
      [("qualifiers", .typeOnly [.integer]), ("other", .typeOnly [.string])]
    cfg.isNoUnify "qualifiers" = true →
    unifiedValuesFull cfg cleanNull fn props = none := by
  intro props hNoU
  simp [unifiedValuesFull, props, nonNullView, hNoU]

theorem unifiedValuesFull_unifyMaps_false_blocks_heterogeneous
    (cfg : Config) (cleanNull : Bool) (fn : Option String)
    (hNoMapUnify : cfg.unifyMaps = false) :
    let props : List (String × JSchema) :=
      [("a", .typeOnly [.integer]), ("b", .typeOnly [.string])]
    unifiedValuesFull cfg cleanNull fn props = none := by
  intro props
  simp [unifiedValuesFull, props, nonNullView, hNoMapUnify]

theorem unifiedValuesFull_allArray_missing_items_fails :
    let cfg : Config := { unifyMaps := true }
    let props : List (String × JSchema) :=
      [("a", .array false .none (defaultArrayKwOrder false)),
       ("b", .array false (.some (.typeOnly [.integer])) (defaultArrayKwOrder true))]
    unifiedValuesFull cfg false (some "m") props = none := by
  rfl

theorem unifyArraySchemasFull_empty_array_identity :
    checkUnifiableFull 6 {} false ["m"]
      [.array false .none (defaultArrayKwOrder false),
       .array false (.some (.typeOnly [.integer])) (defaultArrayKwOrder true)] =
    some (.array false (.some (.typeOnly [.integer])) (defaultArrayKwOrder true)) := by
  rfl

theorem checkUnifiableItemSchemasFull_extends_checkUnifiable
    (f : Nat) (cfg : Config) (cleanNull : Bool) (path : List String)
    (schemas : List JSchema) (u : JSchema)
    (h : checkUnifiableFull f cfg cleanNull path schemas = some u) :
    checkUnifiableItemFull (f + 1) cfg cleanNull path schemas = some u := by
  simp only [checkUnifiableItemFull, checkUnifiableItemD3, unifyOps]
  change (match checkUnifiableFull f cfg cleanNull path schemas with | some x => some x | none => _) = some u
  rw [h]

theorem checkUnifiableItemSchemasFull_wrapScalars_false_eq
    (f : Nat) (cfg : Config) (cleanNull : Bool) (path : List String) (schemas : List JSchema)
    (hWrap : cfg.wrapScalars = false) :
    checkUnifiableItemFull (f + 1) cfg cleanNull path schemas =
    checkUnifiableFull f cfg cleanNull path schemas := by
  simp only [checkUnifiableItemFull, checkUnifiableItemD3, unifyOps, hWrap]
  change (match checkUnifiableFull f cfg cleanNull path schemas with | some x => some x | none => none) =
    checkUnifiableFull f cfg cleanNull path schemas
  cases checkUnifiableFull f cfg cleanNull path schemas <;> rfl

theorem unifyFieldSchemasFull_eq_seq_below_50
    (f : Nat) (cfg : Config) (cleanNull : Bool) (fn : String) (schemas : List JSchema)
    (hLt : schemas.length < 50) :
    unifyFieldSchemasFull f cfg cleanNull fn schemas =
    unifyFieldSeqD3 f cfg cleanNull fn schemas := by
  simp [unifyFieldSchemasFull, hLt]

theorem unifyArraySchemasFull_sound_of_item_sound
    (it : JSchema) (xs : JValList)
    (hItems : acceptsAllList it xs = true) :
    acceptsBase (.array false (.some it) (defaultArrayKwOrder true)) (.arr xs) = true := by
  rw [acceptsBase.eq_def]
  exact hItems

/-! ### D4 Shipped-Bug Counterexamples -/

/-- Bug (`unification.rs:341-397`): `unify_array_schemas` drops outer array nullability
    when unifying `["null","array"]` with `"array"`. -/
theorem ce_unifyArraySchemas_drops_outer_null :
    let a1 := JSchema.array true (.some (.typeOnly [.integer])) (defaultArrayKwOrder true)
    let a2 := JSchema.array false (.some (.typeOnly [.string])) (defaultArrayKwOrder true)
    checkUnifiableFull 8 {} false ["m"] [a1, a2] =
      some (.array false (.some (.record false
        (.some (.cons "m__integer" (.typeOnly [.null, .integer])
                (.cons "m__string" (.typeOnly [.null, .string]) .nil)))
        none (defaultRecordKwOrder true false))) (defaultArrayKwOrder true)) ∧
    acceptsBase a1 .null = true ∧
    (match checkUnifiableFull 8 {} false ["m"] [a1, a2] with
     | some u => acceptsBase u .null = false
     | none => False) := by
  have hU : checkUnifiableFull 8 {} false ["m"]
      [.array true (.some (.typeOnly [.integer])) (defaultArrayKwOrder true),
       .array false (.some (.typeOnly [.string])) (defaultArrayKwOrder true)] =
      some (.array false (.some (.record false
        (.some (.cons "m__integer" (.typeOnly [.null, .integer])
                (.cons "m__string" (.typeOnly [.null, .string]) .nil)))
        none (defaultRecordKwOrder true false))) (defaultArrayKwOrder true)) := rfl
  refine ⟨hU, ?_, ?_⟩
  · rw [acceptsBase.eq_def]
  · rw [hU]; dsimp only []; rw [acceptsBase.eq_def]

/-- Asymmetry (`map_inference.rs:595-604` vs `unification.rs:361-375`):
    missing `items` fails `unified_values` strict all-array branch, whereas making one array
    nullable drops out of the strict branch into `check_unifiable_schemas`, which treats
    missing `items` as an identity! -/
theorem ce_unifiedValues_missing_items_vs_nullable_asymmetry :
    let cfg : Config := { unifyMaps := true }
    let aEmpty := JSchema.array false .none (defaultArrayKwOrder false)
    let aInt := JSchema.array false (.some (.typeOnly [.integer])) (defaultArrayKwOrder true)
    let aIntNull := JSchema.array true (.some (.typeOnly [.integer])) (defaultArrayKwOrder true)
    unifiedValuesFull cfg false (some "m") [("a", aEmpty), ("b", aInt)] = none ∧
    unifiedValuesFull cfg false (some "m") [("a", aEmpty), ("b", aIntNull)] =
      some (.array false (.some (.typeOnly [.integer])) (defaultArrayKwOrder true)) := by
  constructor <;> rfl

/-- Divergence (`unification.rs:592-627`): on 25 `integer` + 25 `string`, sequential
    promotes mixed scalars, whereas the `len ≥ 50` binary halves split returns `none`! -/
theorem ce_unifyFieldSchemas_seq_vs_halves_mixed_scalars :
    let ss := List.replicate 25 (.typeOnly [.integer]) ++ List.replicate 25 (.typeOnly [.string])
    needsScalarPromo {} ss = false ∧
    ss.length = 50 ∧
    (unifyFieldSeqD3 8 {} false "f" ss).isSome = true ∧
    unifyFieldSchemasFull 8 {} false "f" ss = none := by
  refine ⟨rfl, rfl, rfl, rfl⟩

/-- Divergence (`unification.rs:592-627`): on 25 `map(recA)` + 25 `map(recB)`,
    sequential returns `none`, whereas the `len ≥ 50` halves split unifies them to `map(recAB)`! -/
theorem ce_unifyFieldSchemas_seq_vs_halves_maps :
    let mA := JSchema.map false
      (.record false (.some (.cons "a" (.typeOnly [.integer]) .nil)) (some ["a"])
        (defaultRecordKwOrder true true)) defaultMapKwOrder
    let mB := JSchema.map false
      (.record false (.some (.cons "b" (.typeOnly [.string]) .nil)) (some ["b"])
        (defaultRecordKwOrder true true)) defaultMapKwOrder
    let ss := List.replicate 25 mA ++ List.replicate 25 mB
    unifyFieldSeqD3 8 {} false "f" ss = none ∧
    (unifyFieldSchemasFull 8 {} false "f" ss).isSome = true := by
  constructor <;> rfl

/-- Quirk (`unification.rs:1160-1170`): unifying all empty records yields
    `{"type":"object","additionalProperties":{"type":"string"}}` (NOT `map(null)`!). -/
theorem ce_checkUnifiableSchemas_all_empty_records_map_string :
    checkUnifiableFull 6 {} false ["m"]
      [.record false .none none (defaultRecordKwOrder false false),
       .typeOnly [.object]] =
    some (.map false (.typeOnly [.string]) defaultMapKwOrder) := by
  rfl

end Genson.Layer2
