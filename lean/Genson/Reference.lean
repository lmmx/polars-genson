module

public import Genson.Syntax
public import Genson.OrderBand

/-!
# `Genson.Reference`: Executable Reference of Shipped `genson-core` Semantics

Models the shipped Rust implementation at `master` (`7b97888a734f96d6ccd568a9b6c2d59821e59be3`)
and the pre-fix requiredness behavior documented in `research/perf-archaeology`
(`5d32c9ab970462992be551eefe953068c4bda643`):

1. **Shipped Layer-1 builder (`genson_rs/node.rs`, `strategy/*.rs`, `builder.rs`):**
   - `ShippedNode` / `ShippedStrat` (including `typeless`, `extraKeywords`, `bare_type`,
     `schema_order`, `absorb`, and `SchemaBuilder::add_builder` under `AUTO` `$schema`).
   - `shippedAddObject` & `shippedSeqBuild`: exact sequential `add_object` model.
2. **Shipped Layer-2 rewrite & unification (`map_inference.rs`, `unification.rs`, `schema.rs`):**
   - `preprocessForceFieldTypes` & `applyForceFieldTypesPerRow` (parallel mode `schema.rs:459`).
   - `unifyRecordSchemas` (`master` `required_in` version) vs `unifyRecordSchemas5d32`
     (pre-fix `count == len` version).
   - `unifyRecordPair` (`in_both`, `only_a`, `only_b` ordering).
   - `unifyFieldSchemasSeq` (with `tryMixedScalarPromotion`) vs `unifyFieldSchemasPar`
     (halves without mixed scalar promotion).
   - `rewriteObjects` (including `identical_record_values` bypassing `map_max_required_keys`,
     `unified_values` `non_null_view` stripping nullability, and line 476 overwriting
     `["null", "object"]` with `"object"`).
   - `reorderUnions` (`schema.rs:85-157`, preserving 2-element `["null", T]`).
3. **Validation & normalization semantics (`normalise.rs`):**
   - `acceptsBase`: strict JSON Schema membership predicate.
   - `normaliseVal`: absence vs null (missing field against non-nullable record produces a
     struct of nulls; against nullable record produces `null`), promoted scalar routing,
     and `emptyAsNull`.

Note: Fuel-bounded recursion is used for Layer-2 rewrite/unification/normalization functions
that perform non-structural rewrites (e.g. `rewriteObjects` after `unifyAnyOf` or
`tryScalarPromotion`), keeping every definition total and executable in core Lean 4.
-/

@[expose] public section

namespace Genson.Ref

/-! ## 1. Shipped Layer-1 Builder (`genson_rs/node.rs`, `strategy/*.rs`) -/

inductive ShippedStratKind where
  | obj
  | arr
  | null
  | bool
  | num
  | str
  | typeless
  deriving DecidableEq, Repr, BEq

mutual
inductive ShippedStrat where
  | obj (props : ShippedProps) (req : Option (List String)) (extraKw : List String)
  | arr (items : ShippedNode) (extraKw : List String)
  | null (extraKw : List String)
  | bool (extraKw : List String)
  | num (kind : NumKind) (extraKw : List String)
  | str (extraKw : List String)
  | typeless (extraKw : List String)
  deriving DecidableEq, Repr

inductive ShippedStratList where
  | nil
  | cons (head : ShippedStrat) (tail : ShippedStratList)
  deriving DecidableEq, Repr

structure ShippedNode where
  strats : ShippedStratList
  deriving DecidableEq, Repr

inductive ShippedProps where
  | nil
  | cons (key : String) (val : ShippedNode) (tail : ShippedProps)
  deriving DecidableEq, Repr
end

namespace ShippedStrat

def kind : ShippedStrat → ShippedStratKind
  | .obj _ _ _ => .obj
  | .arr _ _ => .arr
  | .null _ => .null
  | .bool _ => .bool
  | .num _ _ => .num
  | .str _ => .str
  | .typeless _ => .typeless

def newOfSameKind : ShippedStrat → ShippedStrat
  | .obj _ _ _ => .obj .nil none []
  | .arr _ _ => .arr ⟨.nil⟩ []
  | .null _ => .null []
  | .bool _ => .bool []
  | .num _ _ => .num .int []
  | .str _ => .str []
  | .typeless _ => .typeless []

def extraKw : ShippedStrat → List String
  | .obj _ _ kw => kw
  | .arr _ kw => kw
  | .null kw => kw
  | .bool kw => kw
  | .num _ kw => kw
  | .str kw => kw
  | .typeless kw => kw

def isEmptyProps : ShippedProps → Bool
  | .nil => true
  | .cons _ _ _ => false

def writesReq : Option (List String) → Bool
  | none => false
  | some [] => false
  | some (_ :: _) => true

/-- `ObjectStrategy::schema_keys` (`strategy/object.rs:401-419`). -/
def objSchemaKeys (props : ShippedProps) (req : Option (List String)) (extraKw : List String) :
    List String :=
  let hasP := !isEmptyProps props
  let hasR := writesReq req
  let kept := extraKw.filter (fun k => k != "required" || hasR)
  let written := (if hasP && !extraKw.contains "properties" then ["properties"] else []) ++
                 (if hasR && !extraKw.contains "required" then ["required"] else [])
  kept ++ written

/-- `BasicSchemaStrategy::bare_type` (`strategy/mod.rs:130-150`). -/
def bareType : ShippedStrat → Option String
  | .obj props req kw =>
      if (objSchemaKeys props req kw).isEmpty then some "object" else none
  | .arr _ _ => none
  | .typeless _ => none
  | .null [] => some "null"
  | .bool [] => some "boolean"
  | .num k [] => some k.toTypeAtom
  | .str [] => some "string"
  | _ => none

end ShippedStrat

def ShippedNode.empty : ShippedNode := ⟨.nil⟩

def ShippedNode.isEmpty : ShippedNode → Bool
  | ⟨.nil⟩ => true
  | _ => false

def ShippedStratList.toList : ShippedStratList → List ShippedStrat
  | .nil => []
  | .cons h t => h :: toList t

def ShippedStratList.ofList : List ShippedStrat → ShippedStratList
  | [] => .nil
  | h :: t => .cons h (ofList t)

def ShippedProps.toList : ShippedProps → List (String × ShippedNode)
  | .nil => []
  | .cons k v t => (k, v) :: toList t

def ShippedProps.ofList : List (String × ShippedNode) → ShippedProps
  | [] => .nil
  | (k, v) :: t => .cons k v (ofList t)

def ShippedProps.keys : ShippedProps → List String
  | .nil => []
  | .cons k _ t => k :: keys t

/-- `SchemaNode::schema_order` (`node.rs:196-203`): non-bare strategies in existing order,
    then bare strategies sorted alphabetically by type name. -/
def insertByBareType (s : ShippedStrat) : List ShippedStrat → List ShippedStrat
  | [] => [s]
  | x :: xs =>
      let bs := s.bareType.getD ""
      let bx := x.bareType.getD ""
      if strLt bs bx then s :: x :: xs else x :: insertByBareType s xs

def sortByBareType (xs : List ShippedStrat) : List ShippedStrat :=
  xs.foldr insertByBareType []

def schemaOrder (ss : List ShippedStrat) : List ShippedStrat :=
  let nonBare := ss.filter (fun s => s.bareType.isNone)
  let bare := ss.filter (fun s => s.bareType.isSome)
  nonBare ++ sortByBareType bare

/-! ### Converting `ShippedNode` to `JSchema` -/

def typeAtomOfName : String → Option TypeAtom
  | "null" => some .null
  | "map" => some .map
  | "array" => some .array
  | "object" => some .object
  | "boolean" => some .boolean
  | "integer" => some .integer
  | "number" => some .number
  | "string" => some .string
  | _ => none

def insertTypeAtomSorted (t : TypeAtom) : List TypeAtom → List TypeAtom
  | [] => [t]
  | x :: xs =>
      if strLt t.name x.name then t :: x :: xs
      else if t == x then x :: xs
      else x :: insertTypeAtomSorted t xs

def sortTypeAtomsByName (ts : List TypeAtom) : List TypeAtom :=
  ts.foldr insertTypeAtomSorted []

mutual
def shippedStratToSchema : ShippedStrat → JSchema
  | .obj props req extraKw =>
      let hasP := !ShippedStrat.isEmptyProps props
      let hasR := match req with | some (_ :: _) => true | _ => false
      let ps : SchemaPropsOpt := if hasP then .some (shippedPropsToSchemaProps props) else .none
      let r : Option (List String) := if hasR then req else none
      let kw :=
        if extraKw.isEmpty then defaultRecordKwOrder hasP hasR
        else
          let kept := extraKw.filter (fun k => k != "required" || hasR)
          let added := (if hasP && !kept.contains "properties" then ["properties"] else []) ++
                       (if hasR && !kept.contains "required" then ["required"] else [])
          (if kept.contains "type" then kept else kept ++ ["type"]) ++ added
      .record false ps r kw
  | .arr items extraKw =>
      let it : JSchemaOpt := .some (shippedNodeToSchema items)
      let kw := if extraKw.isEmpty then defaultArrayKwOrder true else extraKw ++ ["type", "items"]
      .array false it kw
  | .null _ => .typeOnly [.null]
  | .bool _ => .typeOnly [.boolean]
  | .num .int _ => .typeOnly [.integer]
  | .num .float _ => .typeOnly [.number]
  | .str _ => .typeOnly [.string]
  | .typeless _ => .empty
termination_by s => sizeOf s

def shippedPropsToSchemaProps : ShippedProps → SchemaProps
  | .nil => .nil
  | .cons k v t => .cons k (shippedNodeToSchema v) (shippedPropsToSchemaProps t)
termination_by p => sizeOf p

def shippedNodeToSchema : ShippedNode → JSchema
  | ⟨ss⟩ =>
      let (nonBare, bare) := splitBare ss [] []
      match bare with
      | [] =>
          match nonBare with
          | [] => .empty
          | [s] => s
          | xs => .anyOf (SchemaList.ofList xs)
      | [b] =>
          match nonBare with
          | [] => .typeOnly [b]
          | xs => .anyOf (SchemaList.ofList (xs ++ [.typeOnly [b]]))
      | bs =>
          let sorted := sortTypeAtomsByName bs
          let bt := .typeOnly sorted
          match nonBare with
          | [] => bt
          | xs => .anyOf (SchemaList.ofList (xs ++ [bt]))
termination_by n => sizeOf n

def splitBare : ShippedStratList → List JSchema → List TypeAtom →
    List JSchema × List TypeAtom
  | .nil, nb, b => (nb.reverse, b.reverse)
  | .cons s rest, nb, b =>
      match s.bareType.bind typeAtomOfName with
      | some t => splitBare rest nb (t :: b)
      | none => splitBare rest (shippedStratToSchema s :: nb) b
termination_by ss _ _ => sizeOf ss
end

/-! ### Shipped `add_object` (sequential ground truth) -/

def addObjToProps (k : String) (v : JVal) (addNode : ShippedNode → JVal → ShippedNode) :
    ShippedProps → ShippedProps
  | .nil => .cons k (addNode .empty v) .nil
  | .cons k' n t =>
      if k == k' then .cons k' (addNode n v) t
      else .cons k' n (addObjToProps k v addNode t)

def addFieldsToProps (fs : JFieldList) (addNode : ShippedNode → JVal → ShippedNode)
    (props : ShippedProps) : ShippedProps :=
  match fs with
  | .nil => props
  | .cons k v t => addFieldsToProps t addNode (addObjToProps k v addNode props)

def addItemsToNode (items : JValList) (addNode : ShippedNode → JVal → ShippedNode)
    (n : ShippedNode) : ShippedNode :=
  match items with
  | .nil => n
  | .cons v t => addItemsToNode t addNode (addNode n v)

def valStratKind : JVal → ShippedStratKind
  | .null => .null
  | .bool _ => .bool
  | .int _ => .num
  | .float _ => .num
  | .str _ => .str
  | .arr _ => .arr
  | .obj _ => .obj

def newStratForVal : JVal → ShippedStrat
  | .null => .null []
  | .bool _ => .bool []
  | .int _ => .num .int []
  | .float _ => .num .float []
  | .str _ => .str []
  | .arr _ => .arr .empty []
  | .obj _ => .obj .nil none []

def shippedAddObjectAux (fuel : Nat) (n : ShippedNode) (v : JVal) : ShippedNode :=
  match fuel with
  | 0 => n
  | f + 1 =>
      let vk := valStratKind v
      let ss := n.strats.toList
      match ss.findIdx? (fun s => s.kind == vk) with
      | some idx =>
          let updated := ss.mapIdx (fun i s =>
            if i == idx then addValToStrat f s v else s)
          ⟨ShippedStratList.ofList updated⟩
      | none =>
          -- Drop trailing typeless if any (node.rs:732-739)
          let base := match ss.reverse with
            | .typeless _ :: revRest => revRest.reverse
            | _ => ss
          let created := addValToStrat f (newStratForVal v) v
          ⟨ShippedStratList.ofList (base ++ [created])⟩
where
  addValToStrat (f : Nat) (s : ShippedStrat) (v : JVal) : ShippedStrat :=
    match s, v with
    | .obj props req kw, .obj fs =>
        let props' := addFieldsToProps fs (shippedAddObjectAux f) props
        let fkeys := sortStrings fs.keys
        let req' := match req with
          | none => some fkeys
          | some r => some (reqInter r fkeys)
        .obj props' req' kw
    | .arr items kw, .arr vs =>
        let items' := addItemsToNode vs (shippedAddObjectAux f) items
        .arr items' kw
    | .num k kw, .int _ => .num k kw
    | .num _ kw, .float _ => .num .float kw
    | other, _ => other

def shippedAddObject (n : ShippedNode) (v : JVal) : ShippedNode :=
  shippedAddObjectAux 64 n v

def shippedSeqBuild (docs : List JVal) : ShippedNode :=
  docs.foldl shippedAddObject .empty

/-! ### Shipped `SchemaNode::absorb` (faithful model of `node.rs:173-184, 399-427`, `object.rs:613-648`) -/

def mergeExtraKw (own : List String) (otherKeys : List String) : List String :=
  mergeKeys own otherKeys

def insertOrAbsorbWith (absorbNode : ShippedNode → ShippedNode → ShippedNode)
    (k : String) (v2 : ShippedNode) : ShippedProps → ShippedProps
  | .nil => .cons k (absorbNode .empty v2) .nil
  | .cons k' v1 t =>
      if k == k' then .cons k' (absorbNode v1 v2) t
      else .cons k' v1 (insertOrAbsorbWith absorbNode k v2 t)

def absorbPropsWith (absorbNode : ShippedNode → ShippedNode → ShippedNode)
    (p1 : ShippedProps) : ShippedProps → ShippedProps
  | .nil => p1
  | .cons k v2 t => absorbPropsWith absorbNode (insertOrAbsorbWith absorbNode k v2 p1) t

def absorbStratWith (absorbNode : ShippedNode → ShippedNode → ShippedNode)
    (own other : ShippedStrat) : ShippedStrat :=
  match own, other with
  | .obj p1 r1 kw1, .obj p2 r2 kw2 =>
      -- `absorb_keywords_and_required` (object.rs:613-648)
      let otherKeys := ShippedStrat.objSchemaKeys p2 r2 kw2
      let kw' := mergeExtraKw kw1 otherKeys
      let r' := match r1, r2 with
        | _, none => r1
        | none, some rs => some rs
        | some rs1, some rs2 => some (reqInter rs1 rs2)
      let p' := absorbPropsWith absorbNode p1 p2
      .obj p' r' kw'
  | .arr i1 kw1, .arr i2 _ =>
      .arr (absorbNode i1 i2) kw1
  | .num k1 kw1, .num k2 _ =>
      .num (NumKind.join k1 k2) kw1
  | o, _ => o

def shippedAbsorbStrategyStep (stratFn : ShippedStrat → ShippedStrat → ShippedStrat)
    (n : ShippedNode) (s : ShippedStrat) : ShippedNode :=
  let ss := n.strats.toList
  match ss.findIdx? (fun e => e.kind == s.kind) with
  | some idx =>
      let updated := ss.mapIdx (fun i e =>
        if i == idx then stratFn e s else e)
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
          let created := stratFn s.newOfSameKind s
          ⟨ShippedStratList.ofList (base ++ [created])⟩

/-- Structurally recursive exact model of frozen `shippedAbsorbAux` (`69993b0e`):
    decrements fuel by 2 per nesting level (`shippedAbsorbAux` → `absorbStratAux`)
    and leaves strategies untouched when inner strategy fuel hits `0`. -/
def shippedAbsorbAux : Nat → ShippedNode → ShippedNode → ShippedNode
  | 0, a, _ => a
  | 1, a, b =>
      let step := shippedAbsorbStrategyStep (fun own _ => own)
      let bs := b.strats.toList
      match bs with
      | [] => step a (.typeless [])
      | [s] => step a s
      | _ => (schemaOrder bs).foldl step a
  | f'' + 2, a, b =>
      let step := shippedAbsorbStrategyStep (absorbStratWith (shippedAbsorbAux f''))
      let bs := b.strats.toList
      match bs with
      | [] => step a (.typeless [])
      | [s] => step a s
      | _ => (schemaOrder bs).foldl step a

def absorbStratAux : Nat → ShippedStrat → ShippedStrat → ShippedStrat
  | 0, own, _ => own
  | f + 1, own, other => absorbStratWith (shippedAbsorbAux f) own other

def absorbProps (f : Nat) (p1 p2 : ShippedProps) : ShippedProps :=
  absorbPropsWith (shippedAbsorbAux f) p1 p2

def insertOrAbsorb (f : Nat) (k : String) (v2 : ShippedNode) (p : ShippedProps) : ShippedProps :=
  insertOrAbsorbWith (shippedAbsorbAux f) k v2 p

def shippedAbsorbStrategy (f : Nat) (n : ShippedNode) (s : ShippedStrat) : ShippedNode :=
  shippedAbsorbStrategyStep (absorbStratAux f) n s

def shippedAbsorb (a b : ShippedNode) : ShippedNode :=
  shippedAbsorbAux 64 a b

/-- `SchemaBuilder` model for `schema_uri = Some("AUTO")` (`builder.rs:21-31, 98-111`).
    In `add_builder`, when `self` has already adopted `$schema` (i.e. `uriSet = true`) and
    `other` emits `$schema`, `add_builder` falls back to `self.add_schema(other.to_schema())`,
    which DROPS empty `required` (because `to_schema` omits empty `required: []`). -/
structure ShippedBuilder where
  uriSet : Bool
  root : ShippedNode
  deriving DecidableEq, Repr

def stripEmptyReqNode : ShippedNode → ShippedNode
  | ⟨ss⟩ => ⟨stripList ss⟩
where
  stripList : ShippedStratList → ShippedStratList
    | .nil => .nil
    | .cons s t => .cons (stripStrat s) (stripList t)
  stripStrat : ShippedStrat → ShippedStrat
    | .obj p (some []) kw => .obj (stripProps p) none kw
    | .obj p r kw => .obj (stripProps p) r kw
    | .arr i kw => .arr (stripNode i) kw
    | s => s
  stripProps : ShippedProps → ShippedProps
    | .nil => .nil
    | .cons k v t => .cons k (stripNode v) (stripProps t)
  stripNode : ShippedNode → ShippedNode
    | ⟨ss⟩ => ⟨stripList ss⟩

def shippedAddBuilderAuto (a b : ShippedBuilder) : ShippedBuilder :=
  if !a.uriSet then
    { uriSet := true, root := shippedAbsorb a.root b.root }
  else
    -- `other.emitted_schema_uri()` is always `Some(_)` under AUTO, so it falls back
    -- to `self.add_schema(other.to_schema())`, dropping empty `required`!
    { uriSet := true, root := shippedAbsorb a.root (stripEmptyReqNode b.root) }

/-! ## 2. Layer-2 Rewrite & Unification (`map_inference.rs`, `unification.rs`, `schema.rs`) -/

def isNullSchema : JSchema → Bool
  | .typeOnly [.null] => true
  | _ => false

def schemaTypes : JSchema → List TypeAtom
  | .empty => []
  | .typeOnly ts => ts
  | .array true _ _ => [.null, .array]
  | .array false _ _ => [.array]
  | .record true _ _ _ => [.null, .object]
  | .record false _ _ _ => [.object]
  | .map true _ _ => [.null, .object]
  | .map false _ _ => [.object]
  | .multiType ts _ _ _ _ _ => ts
  | .anyOf _ => []

def baseTypeAtom (s : JSchema) : Option TypeAtom :=
  match schemaTypes s with
  | [t] => some t
  | [.null, t] => some t
  | [t, .null] => some t
  | _ => none

def isScalarSchema (s : JSchema) : Bool :=
  match baseTypeAtom s with
  | some t => t.isScalar
  | none => false

def isArraySchema : JSchema → Bool
  | .array _ _ _ => true
  | _ => false

def isRecordSchema : JSchema → Bool
  | .record _ (.some _) _ _ => true
  | _ => false

def isEmptyRecordSchema : JSchema → Bool
  | .record _ .none _ _ => true
  | .record _ (.some .nil) _ _ => true
  | .typeOnly [.object] => true
  | _ => false

def isMapSchema : JSchema → Bool
  | .map _ _ _ => true
  | _ => false

/-- `non_null_view` (`unification.rs:93-140`): strips `null` from `["null", T]`. -/
def nonNullView : JSchema → JSchema
  | .typeOnly [.null, t] => .typeOnly [t]
  | .typeOnly [t, .null] => .typeOnly [t]
  | .array true it kw => .array false it kw
  | .record true ps req kw => .record false ps req kw
  | .map true v kw => .map false v kw
  | s => s

/-- `make_nullable` (`unification.rs:754-767`). -/
def makeNullable : JSchema → JSchema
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

/-- `kinds_clash` (`unification.rs:809-823`). -/
def kindsClash (cfg : Config) (kinds : List TypeAtom) : Bool :=
  let hasNumOrBool := kinds.any (fun t => t == .integer || t == .number || t == .boolean)
  let coerced := cfg.coerceStrings && hasNumOrBool
  let filtered := kinds.filter (fun t => t != .null && !(coerced && t == .string))
  let deduped := filtered.foldl (fun acc t => if acc.contains t then acc else acc ++ [t]) []
  deduped.length ≥ 2 && !deduped.all (fun t => t == .integer || t == .number)

/-- `schemas_compatible_unequal` (`unification.rs:167-192`). -/
def schemasCompatible (a b : JSchema) : Option JSchema :=
  if a == b then some a
  else if isNullSchema a then
    match b with
    | .typeOnly [.null] => some b
    | _ => some (makeNullable b)
  else if isNullSchema b then
    match a with
    | .typeOnly [.null] => some a
    | _ => some (makeNullable a)
  else if nonNullView a == nonNullView b then
    some (makeNullable (nonNullView a))
  else none

/-- `reorder_unions` (`schema.rs:85-157`): sorts type union arrays by `TypeAtom.rank`,
    preserving 2-element `["null", T]` intact. -/
def insertTypeByRank (t : TypeAtom) : List TypeAtom → List TypeAtom
  | [] => [t]
  | x :: xs => if t.rank < x.rank then t :: x :: xs else x :: insertTypeByRank t xs

def sortTypesByRank (ts : List TypeAtom) : List TypeAtom :=
  if ts.length == 2 && ts.contains .null then ts
  else ts.foldr insertTypeByRank []

mutual
def reorderUnions : JSchema → JSchema
  | .empty => .empty
  | .typeOnly ts => .typeOnly (sortTypesByRank ts)
  | .array nb .none kw => .array nb .none kw
  | .array nb (.some it) kw => .array nb (.some (reorderUnions it)) kw
  | .record nb .none req kw => .record nb .none req kw
  | .record nb (.some ps) req kw => .record nb (.some (reorderProps ps)) req kw
  | .map nb v kw => .map nb (reorderUnions v) kw
  | .multiType ts ps req it ap kw =>
      let ps' := match ps with | .none => .none | .some p => .some (reorderProps p)
      let it' := match it with | .none => .none | .some i => .some (reorderUnions i)
      let ap' := match ap with | .none => .none | .some a => .some (reorderUnions a)
      .multiType (sortTypesByRank ts) ps' req it' ap' kw
  | .anyOf bs => .anyOf (reorderList bs)

def reorderProps : SchemaProps → SchemaProps
  | .nil => .nil
  | .cons k v t => .cons k (reorderUnions v) (reorderProps t)

def reorderList : SchemaList → SchemaList
  | .nil => .nil
  | .cons h t => .cons (reorderUnions h) (reorderList t)
end

/-- Helper to collect field entries across a list of record schemas. -/
def addFieldSchema (name : String) (sch : JSchema)
    (acc : List (String × List JSchema)) : List (String × List JSchema) :=
  match acc with
  | [] => [(name, [sch])]
  | (k, vs) :: rest =>
      if k == name then (k, vs ++ [sch]) :: rest
      else (k, vs) :: addFieldSchema name sch rest

def incCount (name : String) (acc : List (String × Nat)) : List (String × Nat) :=
  match acc with
  | [] => [(name, 1)]
  | (k, n) :: rest => if k == name then (k, n + 1) :: rest else (k, n) :: incCount name rest

def getCount (name : String) (acc : List (String × Nat)) : Nat :=
  match acc.find? (fun p => p.1 == name) with
  | some (_, n) => n
  | none => 0

def recordPropsList : JSchema → List (String × JSchema)
  | .record _ (.some ps) _ _ => ps.toList
  | _ => []

def recordReqList : JSchema → List String
  | .record _ _ (some rs) _ => rs
  | _ => []

/-- `try_mixed_scalar_promotion` (`unification.rs:770-803`): wraps two clashing scalars
    into `{field__t1: s1, field__t2: s2}` with NO `required` and NON-NULLABLE fields! -/
def tryMixedScalarPromotion (a b : JSchema) (fieldName : String) : Option JSchema :=
  match baseTypeAtom a, baseTypeAtom b with
  | some ta, some tb =>
      if ta.isScalar && tb.isScalar && ta != tb then
        let k1 := Config.promotedScalarKey fieldName ta.name
        let k2 := Config.promotedScalarKey fieldName tb.name
        some (.record false (.some (.cons k1 a (.cons k2 b .nil))) none
          (defaultRecordKwOrder true false))
      else none
  | _, _ => none

/-- **Pre-fix `unify_record_schemas` from `research/perf-archaeology` (`5d32c9ab`).**
    Marks a field required iff `count == schemas.length` (present in `properties` of every
    input schema), IGNORING each input's own `required` list! -/
def unifyRecordSchemas5d32 (fuel : Nat) (cfg : Config) (schemas : List JSchema)
    (unifyField : Nat → Config → String → List JSchema → Option JSchema) : Option JSchema :=
  match fuel with
  | 0 => none
  | f + 1 =>
      let n := schemas.length
      if n == 0 then none
      else if !schemas.all (fun s => isRecordSchema s || isEmptyRecordSchema s) then none
      else
        let (fields, counts) := schemas.foldl (fun (fs, cs) s =>
          (recordPropsList s).foldl (fun (fs', cs') (k, v) =>
            (addFieldSchema k (nonNullView v) fs', incCount k cs')) (fs, cs)) ([], [])
        let unifiedOpt := fields.mapM (fun (k, vs) => do
          let u ← unifyField f cfg k vs
          pure (k, getCount k counts, u))
        match unifiedOpt with
        | none => none
        | some entries =>
            let (inAll, inSome) := entries.partition (fun (_, c, _) => c == n)
            -- BUG at 5d32c9ab: `required` uses `inAll` (presence in `properties`), NOT `required_in`!
            let req := inAll.map (fun (k, _, _) => k)
            let props := inAll.map (fun (k, _, u) => (k, u)) ++
                         inSome.map (fun (k, _, u) => (k, makeNullable u))
            let hasP := !props.isEmpty
            let hasR := !req.isEmpty
            some (.record false (if hasP then .some (SchemaProps.ofList props) else .none)
              (if hasR then some req else none) (defaultRecordKwOrder hasP hasR))

/-- **Shipped `master` `unify_record_schemas` (`unification.rs:633-750`).**
    Marks a field required iff `required_in == schemas.length`. -/
def unifyRecordSchemas (cfg : Config) (schemas : List JSchema)
    (unifyField : Config → String → List JSchema → Option JSchema) : Option JSchema :=
  let n := schemas.length
  if n == 0 then none
  else if !schemas.all (fun s => isRecordSchema s || isEmptyRecordSchema s) then none
  else
    let (fields, counts, reqIn) := schemas.foldl (fun (fs, cs, rs) s =>
      let rs1 := (recordReqList s).foldl (fun r k => incCount k r) rs
      (recordPropsList s).foldl (fun (fs', cs', rs') (k, v) =>
        (addFieldSchema k (nonNullView v) fs', incCount k cs', rs')) (fs, cs, rs1))
      ([], [], [])
    let unifiedOpt := fields.mapM (fun (k, vs) => do
      let u ← unifyField cfg k vs
      pure (k, getCount k counts, getCount k reqIn, u))
    match unifiedOpt with
    | none => none
    | some entries =>
        let (inAll, inSome) := entries.partition (fun (_, c, _, _) => c == n)
        let req := inAll.filterMap (fun (k, _, rc, _) => if rc == n then some k else none)
        let props :=
          inAll.map (fun (k, _, rc, u) => (k, if rc == n then u else makeNullable u)) ++
          inSome.map (fun (k, _, _, u) => (k, makeNullable u))
        let hasP := !props.isEmpty
        let hasR := !req.isEmpty
        some (.record false (if hasP then .some (SchemaProps.ofList props) else .none)
          (if hasR then some req else none) (defaultRecordKwOrder hasP hasR))

/-- Pairwise `unify_record_pair` (`unification.rs:1352-1459`):
    orders `in_both` first (in `a`'s order), then `only_a`, then `only_b`. -/
def unifyRecordPair (cfg : Config) (a b : JSchema)
    (unifyPair : Config → String → JSchema → JSchema → Option JSchema) : Option JSchema :=
  if !(isRecordSchema a || isEmptyRecordSchema a) ||
     !(isRecordSchema b || isEmptyRecordSchema b) then none
  else
    let pa := recordPropsList a
    let pb := recordPropsList b
    let ra := recordReqList a
    let rb := recordReqList b
    let reqBoth (k : String) := ra.contains k && rb.contains k
    let inBoth := pa.filterMap (fun (k, va) =>
      (pb.find? (fun p => p.1 == k)).map (fun (_, vb) => (k, nonNullView va, nonNullView vb)))
    let onlyA := pa.filter (fun (k, _) => !pb.any (fun p => p.1 == k))
    let onlyB := pb.filter (fun (k, _) => !pa.any (fun p => p.1 == k))
    let bothUnified := inBoth.mapM (fun (k, va, vb) => do
      let u ← unifyPair cfg k va vb
      pure (k, u))
    match bothUnified with
    | none => none
    | some bu =>
        let req := bu.filterMap (fun (k, _) => if reqBoth k then some k else none)
        let props :=
          bu.map (fun (k, u) => (k, if reqBoth k then u else makeNullable u)) ++
          onlyA.map (fun (k, va) => (k, makeNullable (nonNullView va))) ++
          onlyB.map (fun (k, vb) => (k, makeNullable (nonNullView vb)))
        let hasP := !props.isEmpty
        let hasR := !req.isEmpty
        some (.record false (if hasP then .some (SchemaProps.ofList props) else .none)
          (if hasR then some req else none) (defaultRecordKwOrder hasP hasR))

def unifyFieldSchemasSeqWith (pairFn : String → JSchema → JSchema → Option JSchema)
    (fieldName : String) (schemas : List JSchema) : Option JSchema :=
  match schemas with
  | [] => none
  | first :: rest =>
      rest.foldlM (fun acc s =>
        if acc == s then some acc else pairFn fieldName acc s) first

/-- Sequential field unification (`unification.rs:513-589`) with `tryMixedScalarPromotion`. -/
def unifyFieldPairSeq (fuel : Nat) (cfg : Config) (fieldName : String)
    (a b : JSchema) : Option JSchema :=
  match fuel with
  | 0 => none
  | f + 1 =>
      let seqFn : Config → String → List JSchema → Option JSchema :=
        match f with
        | 0 => fun _ _ _ => none
        | f' + 1 => fun c fn ss => unifyFieldSchemasSeqWith (unifyFieldPairSeq f' c) fn ss
      match schemasCompatible a b with
      | some u => some u
      | none =>
          if isArraySchema a && isArraySchema b then
            match a, b with
            | .array _ .none _, .array _ .none _ => some (.array false .none (defaultArrayKwOrder false))
            | .array _ (.some ia) _, .array _ .none _ => some (.array false (.some ia) (defaultArrayKwOrder true))
            | .array _ .none _, .array _ (.some ib) _ => some (.array false (.some ib) (defaultArrayKwOrder true))
            | .array _ (.some ia) _, .array _ (.some ib) _ =>
                (unifyFieldPairSeq f cfg "items" ia ib).map (fun u =>
                  .array false (.some u) (defaultArrayKwOrder true))
            | _, _ => none
          else if (isRecordSchema a || isEmptyRecordSchema a) &&
                  (isRecordSchema b || isEmptyRecordSchema b) then
            unifyRecordSchemas cfg [a, b] seqFn
          else if !cfg.wrapScalars then none
          else if isRecordSchema a && isScalarSchema b then
            match baseTypeAtom b with
            | some tb =>
                let wk := Config.promotedScalarKey fieldName tb.name
                let prom := .record false (.some (.cons wk b .nil)) none (defaultRecordKwOrder true false)
                unifyRecordSchemas cfg [a, prom] seqFn
            | none => none
          else if isRecordSchema b && isScalarSchema a then
            match baseTypeAtom a with
            | some ta =>
                let wk := Config.promotedScalarKey fieldName ta.name
                let prom := .record false (.some (.cons wk a .nil)) none (defaultRecordKwOrder true false)
                unifyRecordSchemas cfg [b, prom] seqFn
            | none => none
          else if isScalarSchema a && isScalarSchema b then
            tryMixedScalarPromotion a b fieldName
          else none

def unifyFieldSchemasSeq (fuel : Nat) (cfg : Config) (fieldName : String)
    (schemas : List JSchema) : Option JSchema :=
  match fuel with
  | 0 => none
  | f + 1 => unifyFieldSchemasSeqWith (unifyFieldPairSeq f cfg) fieldName schemas

def unifyFieldSchemasSeqDefault (cfg : Config) (fieldName : String) (schemas : List JSchema) :
    Option JSchema :=
  unifyFieldSchemasSeq 16 cfg fieldName schemas

/-- `unify_field_schemas_parallel` (`unification.rs:592-607`): pairwise halves WITHOUT
    `tryMixedScalarPromotion` across halves. -/
def unifyPairNoPromo (fuel : Nat) (cfg : Config) (_fieldName : String) (a b : JSchema) :
    Option JSchema :=
  match fuel with
  | 0 => none
  | f + 1 =>
      match schemasCompatible a b with
      | some u => some u
      | none =>
          if (isRecordSchema a || isEmptyRecordSchema a) &&
             (isRecordSchema b || isEmptyRecordSchema b) then
            unifyRecordPair cfg a b (unifyPairNoPromo f)
          else none
termination_by fuel

def unifyAnyOfScalars (cfg : Config) (fieldName : String) (schemas : List JSchema) :
    Option JSchema :=
  if !cfg.wrapScalars then none
  else
    let nullable := schemas.any isNullSchema
    let nonNull := schemas.filter (fun s => !isNullSchema s)
    let allNumeric := nonNull.length ≥ 2 && nonNull.all (fun s =>
      match baseTypeAtom s with | some .integer | some .number => true | _ => false)
    if allNumeric then
      let anyNull := nullable || nonNull.any (fun s => (schemaTypes s).contains .null)
      let widened := .typeOnly [.number]
      some (if anyNull then makeNullable widened else widened)
    else
      let hasScalars := nonNull.any isScalarSchema
      let hasObjects := nonNull.any (fun s => isRecordSchema s || isEmptyRecordSchema s)
      let scalarKinds := nonNull.filterMap (fun s =>
        match baseTypeAtom s with | some t => if t.isScalar then some t else none | none => none)
      if !hasScalars || !(hasObjects || kindsClash cfg scalarKinds) then none
      else
        let promoted := nonNull.mapM (fun s =>
          if !isScalarSchema s then some s
          else match baseTypeAtom s with
            | some t =>
                let wk := Config.promotedScalarKey fieldName t.name
                some (.record false (.some (.cons wk s .nil)) none (defaultRecordKwOrder true false))
            | none => none)
        match promoted with
        | none => none
        | some ps =>
            (unifyRecordSchemas cfg ps (unifyFieldSchemasSeq 16)).map (fun u =>
              if nullable then makeNullable u else u)

/-- `map_value_schema` (`map_inference.rs:114-164`). -/
def mapValueSchema (cfg : Config) (fieldName : Option String) (values : List JSchema)
    (noUnify : Bool) : JSchema :=
  let nullable := values.any isNullSchema
  let nonNull := values.filter (fun s => !isNullSchema s)
  match nonNull with
  | [] => .typeOnly [.null]
  | first :: rest =>
      let fv := nonNullView first
      let unified :=
        if rest.all (fun v => nonNullView v == fv) then fv
        else if noUnify then .typeOnly [.string]
        else
          let fname := fieldName.getD ""
          let res :=
            if nonNull.all (fun s => isRecordSchema s || isEmptyRecordSchema s) then
              unifyRecordSchemas cfg nonNull (unifyFieldSchemasSeq 16)
            else if nonNull.all isScalarSchema then
              let bts := nonNull.filterMap baseTypeAtom
              match bts with
              | [] => none
              | b :: bs => if bs.all (· == b) then some (.typeOnly [.null, b]) else none
            else none
          match res.orElse (fun _ => unifyAnyOfScalars cfg fname nonNull) with
          | some u => u
          | none => .typeOnly [.string]
      if nullable then makeNullable unified else unified

/-- `forced_map_value_schema` (`map_inference.rs:59-108`) for object/record/union schemas. -/
def forcedMapValueSchema (cfg : Config) (fieldName : Option String) (s : JSchema) : JSchema :=
  match s with
  | .map _ v _ => v
  | .record _ (.some ps) _ _ =>
      let entries := ps.toList
      let noUnify := entries.any (fun (k, _) => cfg.isNoUnify k)
      mapValueSchema cfg fieldName (entries.map Prod.snd) noUnify
  | .record _ .none _ _ => .typeOnly [.null]
  | .typeOnly [.object] => .typeOnly [.null]
  | .typeOnly ts =>
      let scalars := ts.filter (fun t => t != .null && t != .object) |>.map (fun t => .typeOnly [t])
      mapValueSchema cfg fieldName scalars false
  | .multiType ts props _ _ _ _ =>
      let entries := match props with | .none => [] | .some ps => ps.toList
      let noUnify := entries.any (fun (k, _) => cfg.isNoUnify k)
      let scalars := ts.filter (fun t => t != .null && t != .object) |>.map (fun t => .typeOnly [t])
      mapValueSchema cfg fieldName (entries.map Prod.snd ++ scalars) noUnify
  | .anyOf bs =>
      let branches := bs.toList
      let (vals, noUnify) := branches.foldl (fun (acc, nu) b =>
        match b with
        | .typeOnly [.null] => (acc, nu)
        | .record _ (.some ps) _ _ =>
            let es := ps.toList
            (acc ++ es.map Prod.snd, nu || es.any (fun (k, _) => cfg.isNoUnify k))
        | .map _ v _ => (acc ++ [v], nu)
        | other => (acc ++ [other], nu)) ([], false)
      mapValueSchema cfg fieldName vals noUnify
  | other => mapValueSchema cfg fieldName [other] false

/-- `unified_values` (`map_inference.rs:569-629`).
    Note: mirrors shipped behavior where `non_null_view` strips nullability in the
    homogeneous branch (e.g. `["string", ["null", "string"]]` → `"string"`!). -/
def unifiedValues (cfg : Config) (_fieldName : Option String) (props : List (String × JSchema)) :
    Option JSchema :=
  match props with
  | [] => none
  | (_, first) :: rest =>
      let fv := nonNullView first
      if rest.all (fun (_, v) => nonNullView v == fv) then
        some fv
      else if !cfg.unifyMaps then none
      else if props.any (fun (k, _) => cfg.isNoUnify k) then none
      else
        let children := props.map Prod.snd
        if children.all (fun s => isRecordSchema s || isEmptyRecordSchema s) then
          unifyRecordSchemas cfg children (unifyFieldSchemasSeq 16)
        else none

/-- `identical_record_values` (`map_inference.rs:558-565`):
    returns `some first` when there are `> 1` properties all equal to a non-empty record.
    NOTE: checked BEFORE `map_max_required_keys` in `rewrite_objects` (line 442)! -/
def identicalRecordValues (props : List (String × JSchema)) : Option JSchema :=
  match props with
  | (_, first) :: rest =>
      if !rest.isEmpty && isRecordSchema first && rest.all (fun (_, v) => v == first) then
        some first
      else none
  | [] => none

def rewritePropsWith (rwFn : Option String → Bool → JSchema → JSchema) :
    SchemaProps → SchemaProps
  | .nil => .nil
  | .cons k v t => .cons k (rwFn (some k) false v) (rewritePropsWith rwFn t)

/-- `rewrite_objects` (`map_inference.rs:266-502`) core model. -/
def rewriteObjectsAux (fuel : Nat) (cfg : Config) (fieldName : Option String)
    (isRoot : Bool) (s : JSchema) : JSchema :=
  match fuel with
  | 0 => s
  | f + 1 =>
      let rwProps := rewritePropsWith (rewriteObjectsAux f cfg)
      -- Force scalar promotion
      let promoted : Option JSchema := match fieldName with
        | some name =>
            if cfg.isForcedScalar name && (cfg.lookupForce name).isNone then
              match baseTypeAtom s with
              | some t =>
                  if t.isScalar then
                    let wk := Config.promotedScalarKey name t.name
                    some (JSchema.record false (.some (.cons wk s .nil)) none (defaultRecordKwOrder true false))
                  else none
              | none => none
            else none
        | none => none
      match promoted with
      | some p => p
      | none =>
          -- Forced override by field name
          match fieldName.bind cfg.lookupForce with
          | some .map =>
              let vals := rewriteObjectsAux f cfg none false (forcedMapValueSchema cfg fieldName s)
              let nullable := (schemaTypes s).contains .null
              .map nullable vals defaultMapKwOrder
          | some .record =>
              match s with
              | .record nb (.some ps) req kw =>
                  .record nb (.some (rwProps ps)) req kw
              | .record nb .none req kw => .record nb .none req kw
              | other => other
          | none =>
              match s with
              | .anyOf bs =>
                  let bl := bs.toList
                  match unifyAnyOfScalars cfg (fieldName.getD "") bl with
                  | some u => rewriteObjectsAux f cfg fieldName isRoot u
                  | none =>
                      .anyOf (SchemaList.ofList (bl.map (rewriteObjectsAux f cfg fieldName false)))
              | .record nb .none req kw =>
                  if cfg.mapThreshold == 0 && !(isRoot && cfg.noRootMap) then
                    .map nb (.typeOnly [.null]) defaultMapKwOrder
                  else .record nb .none req kw
              | .record nb (.some .nil) req kw =>
                  if cfg.mapThreshold == 0 && !(isRoot && cfg.noRootMap) then
                    .map nb (.typeOnly [.null]) defaultMapKwOrder
                  else .record nb (.some .nil) req kw
              | .record nb (.some ps) req kw =>
                  let pl := ps.toList
                  let parentForcedRecord := pl.any (fun (k, _) => cfg.lookupForceParent k == some ForceKind.record)
                  let holdsPromoted := pl.any (fun (k, _) => cfg.isForcedScalar k)
                  let isPromoted := fieldName.isSome && cfg.isForcedScalar (fieldName.getD "")
                  if parentForcedRecord || holdsPromoted || isPromoted then
                    .record nb (.some (rwProps ps)) req kw
                  else
                    let mayBeMap := pl.length ≥ cfg.mapThreshold && !(isRoot && cfg.noRootMap)
                    -- Line 442: identical_record_values bypasses map_max_required_keys!
                    match if mayBeMap then identicalRecordValues pl else none with
                    | some v =>
                        .map nb (rewriteObjectsAux f cfg none false v) defaultMapKwOrder
                    | none =>
                        let reqCount := match req with | none => 0 | some rs => rs.length
                        let fewReq := match cfg.mapMaxRequiredKeys with
                          | none => true
                          | some maxR => reqCount ≤ maxR
                        if mayBeMap && fewReq then
                          match unifiedValues cfg fieldName pl with
                          | some v =>
                              -- Line 476: overwrites type to non-nullable "object"!
                              .map false (rewriteObjectsAux f cfg none false v) defaultMapKwOrder
                          | none => .record nb (.some (rwProps ps)) req kw
                        else .record nb (.some (rwProps ps)) req kw
              | .array nb (.some it) kw =>
                  .array nb (.some (rewriteObjectsAux f cfg none false it)) kw
              | .map nb v kw =>
                  .map nb (rewriteObjectsAux f cfg none false v) kw
              | other => other

def rewriteProps (f : Nat) (cfg : Config) : SchemaProps → SchemaProps :=
  rewritePropsWith (rewriteObjectsAux f cfg)

def rewriteObjects (cfg : Config) (fieldName : Option String) (isRoot : Bool) (s : JSchema) :
    JSchema :=
  rewriteObjectsAux 16 cfg fieldName isRoot s

/-- `finalizeShipped`: full Layer-2 pipeline (`rewriteObjects` + `reorderUnions`). -/
def finalizeShipped (cfg : Config) (s : JSchema) : JSchema :=
  reorderUnions (rewriteObjects cfg none true s)

/-! ## 3. Schema Acceptance (`acceptsBase`) & Normalization (`normalise.rs`) -/

def matchesTypeAtom (t : TypeAtom) (v : JVal) : Bool :=
  match t, v with
  | .null, .null => true
  | .boolean, .bool _ => true
  | .integer, .int _ => true
  | .number, .int _ => true
  | .number, .float _ => true
  | .string, .str _ => true
  | .array, .arr _ => true
  | .object, .obj _ => true
  | .map, .obj _ => true
  | _, _ => false

mutual
/-- Strict JSON Schema acceptance predicate for base/finalized schemas. -/
def acceptsBase : JSchema → JVal → Bool
  | .empty, _ => true
  | .typeOnly ts, v => ts.any (fun t => matchesTypeAtom t v)
  | .array nullable items _, v =>
      match v with
      | .null => nullable
      | .arr vs =>
          match items with
          | .none => true
          | .some it => acceptsAllList it vs
      | _ => false
  | .record nullable props req _, v =>
      match v with
      | .null => nullable
      | .obj fs =>
          let reqOk := match req with
            | none => true
            | some rs => rs.all (fun k => fs.hasKey k)
          let propsOk := match props with
            | .none => true
            | .some ps => acceptsObjFields ps fs
          reqOk && propsOk
      | _ => false
  | .map nullable valSchema _, v =>
      match v with
      | .null => nullable
      | .obj fs => acceptsMapValues valSchema fs
      | _ => false
  | .multiType ts props req items addProps _, v =>
      ts.any (fun t => matchesTypeAtom t v) &&
      (match v with
       | .obj fs =>
           (match req with | none => true | some rs => rs.all (fun k => fs.hasKey k)) &&
           (match props with | .none => true | .some ps => acceptsObjFields ps fs) &&
           (match addProps with | .none => true | .some ap => acceptsMapValues ap fs)
       | .arr vs =>
           match items with | .none => true | .some it => acceptsAllList it vs
       | _ => true)
  | .anyOf bs, v => acceptsAnyOf bs v

def acceptsAllList (it : JSchema) : JValList → Bool
  | .nil => true
  | .cons h t => acceptsBase it h && acceptsAllList it t

def acceptsObjFields (ps : SchemaProps) (fs : JFieldList) : Bool :=
  match fs with
  | .nil => true
  | .cons k v t =>
      (match ps.lookup k with
       | none => true
       | some sch => acceptsBase sch v) &&
      acceptsObjFields ps t

def acceptsMapValues (valSchema : JSchema) : JFieldList → Bool
  | .nil => true
  | .cons _ v t => acceptsBase valSchema v && acceptsMapValues valSchema t

def acceptsAnyOf (bs : SchemaList) (v : JVal) : Bool :=
  match bs with
  | .nil => false
  | .cons h t => acceptsBase h v || acceptsAnyOf t v
end

/-- Normalization configuration mirroring `genson-core/src/normalise.rs:NormaliseConfig`. -/
structure NormCfg where
  emptyAsNull : Bool := true
  coerceString : Bool := false
  deriving DecidableEq, Repr

/-- Simplified normalization model demonstrating absence-vs-null semantics (`normalise.rs:125-132`):
    - Missing field against a **non-nullable** record becomes a **struct of nulls**.
    - Missing field against a **nullable** record becomes **`null`**. -/
def normaliseValAux (fuel : Nat) (cfg : NormCfg) (s : JSchema) (v : JVal) : JVal :=
  match fuel with
  | 0 => v
  | f + 1 =>
      match s with
      | .empty => v
      | .typeOnly [.null] => .null
      | .typeOnly [.string] =>
          match v with
          | .null => .null
          | .str st => .str st
          | other => .str other.toJson
      | .typeOnly [.integer] =>
          match v with
          | .null => .null
          | .int n => .int n
          | _ => .null
      | .typeOnly [.number] =>
          match v with
          | .null => .null
          | .int n => .int n
          | .float r => .float r
          | _ => .null
      | .typeOnly [.boolean] =>
          match v with
          | .null => .null
          | .bool b => .bool b
          | _ => .null
      | .typeOnly [.null, t] =>
          match v with
          | .null => .null
          | other => normaliseValAux f cfg (.typeOnly [t]) other
      | .record nullable (.some ps) _ _ =>
          match v with
          | .null =>
              if nullable then .null
              else .obj (normFields f cfg ps .nil)
          | .obj fs => .obj (normFields f cfg ps fs)
          | _ => if nullable then .null else .obj (normFields f cfg ps .nil)
      | .record nullable .none _ _ =>
          match v with
          | .null => .null
          | .obj _ => .obj .nil
          | _ => if nullable then .null else .obj .nil
      | .array _ (.some it) _ =>
          match v with
          | .null => .null
          | .arr .nil => if cfg.emptyAsNull then .null else .arr .nil
          | .arr xs => .arr (normList f cfg it xs)
          | other => .arr (.cons (normaliseValAux f cfg it other) .nil)
      | _ => v
where
  normFields (f : Nat) (cfg : NormCfg) (ps : SchemaProps) (fs : JFieldList) : JFieldList :=
    match ps with
    | .nil => .nil
    | .cons k sch rest =>
        let fv := (fs.lookupFirst k).getD .null
        .cons k (normaliseValAux f cfg sch fv) (normFields f cfg rest fs)
  normList (f : Nat) (cfg : NormCfg) (it : JSchema) (vs : JValList) : JValList :=
    match vs with
    | .nil => .nil
    | .cons h t => .cons (normaliseValAux f cfg it h) (normList f cfg it t)

def normaliseVal (cfg : NormCfg) (s : JSchema) (v : JVal) : JVal :=
  normaliseValAux 16 cfg s v

end Genson.Ref
