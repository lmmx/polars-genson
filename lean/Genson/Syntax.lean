module

/-!
# `Genson.Syntax`: Core Types for `genson-core` Schema Inference

Pure core Lean 4 definitions (no Mathlib, no nested inductives inside mutual inductives).
Models:
- `NumKind`: `int | float` with widening join (`float` absorbs `int`).
- `CompoundTag`: `obj | arr` (order-sensitive compound strategy identity).
- `TypeAtom`: JSON Schema / Avro type atoms with `type_string_rank` from
  `genson-core/src/schema.rs:135-157`.
- `JVal`: JSON values preserving document key order and duplicate keys
  (matching `simd_json::tape::Value`).
- `JSchema`: Faithful schema AST including presentation metadata (`kwOrder`,
  `nullable`, `required = none | some [] | some ks`, `anyOf`, `typeUnion`).
- `Config`: Faithful mirror of `genson-core/src/schema/core.rs:SchemaInferenceConfig`.
-/

@[expose] public section

namespace Genson

/-- Numeric kind tracked by `NumberStrategy` (`scalar.rs:125-178`). -/
inductive NumKind where
  | int
  | float
  deriving DecidableEq, Repr, BEq

namespace NumKind

def join : NumKind → NumKind → NumKind
  | .int, .int => .int
  | _, _ => .float

def toTypeAtom : NumKind → String
  | .int => "integer"
  | .float => "number"

@[simp] theorem join_int_left (k : NumKind) : join .int k = k := by
  cases k <;> rfl

@[simp] theorem join_int_right (k : NumKind) : join k .int = k := by
  cases k <;> rfl

theorem join_assoc (a b c : NumKind) : join (join a b) c = join a (join b c) := by
  cases a <;> cases b <;> cases c <;> rfl

theorem join_comm (a b : NumKind) : join a b = join b a := by
  cases a <;> cases b <;> rfl

theorem join_idem (a : NumKind) : join a a = a := by
  cases a <;> rfl

theorem opt_join_assoc (a b c : Option NumKind) :
    (match match a, b with
           | none, y => y
           | x, none => x
           | some x, some y => some (join x y), c with
     | none, y => y
     | x, none => x
     | some x, some y => some (join x y)) =
    (match a, match b, c with
              | none, y => y
              | x, none => x
              | some x, some y => some (join x y) with
     | none, y => y
     | x, none => x
     | some x, some y => some (join x y)) := by
  cases a <;> cases b <;> cases c <;> simp [join_assoc]

end NumKind

def optNumJoin : Option NumKind → Option NumKind → Option NumKind
  | none, y => y
  | x, none => x
  | some x, some y => some (NumKind.join x y)

@[simp] theorem optNumJoin_none_left (a : Option NumKind) : optNumJoin none a = a := rfl
@[simp] theorem optNumJoin_none_right (a : Option NumKind) : optNumJoin a none = a := by
  cases a <;> rfl
theorem optNumJoin_assoc (a b c : Option NumKind) :
    optNumJoin (optNumJoin a b) c = optNumJoin a (optNumJoin b c) := by
  cases a <;> cases b <;> cases c <;> simp [optNumJoin, NumKind.join_assoc]
theorem optNumJoin_comm (a b : Option NumKind) :
    optNumJoin a b = optNumJoin b a := by
  cases a <;> cases b <;> simp [optNumJoin, NumKind.join_comm]
theorem optNumJoin_idem (a : Option NumKind) :
    optNumJoin a a = a := by
  cases a <;> simp [optNumJoin, NumKind.join_idem]

/-- Compound strategy identity used for order-sensitive `anyOf` emission. -/
inductive CompoundTag where
  | obj
  | arr
  deriving DecidableEq, Repr, BEq

/-- Type atoms in `genson-core/src/schema.rs:135-157`. -/
inductive TypeAtom where
  | null
  | map
  | array
  | object
  | boolean
  | integer
  | number
  | string
  deriving DecidableEq, Repr, BEq

namespace TypeAtom

def name : TypeAtom → String
  | .null => "null"
  | .map => "map"
  | .array => "array"
  | .object => "object"
  | .boolean => "boolean"
  | .integer => "integer"
  | .number => "number"
  | .string => "string"

/-- Exact precedence rank from `genson-core/src/schema.rs:type_string_rank`. -/
def rank : TypeAtom → Nat
  | .null => 0
  | .map => 1
  | .array => 2
  | .object => 3
  | .boolean => 10
  | .integer => 11
  | .number => 12
  | .string => 14

def isScalar : TypeAtom → Bool
  | .boolean | .integer | .number | .string => true
  | _ => false

def isNumeric : TypeAtom → Bool
  | .integer | .number => true
  | _ => false

end TypeAtom

mutual
/-- Mutual inductive JSON value preserving document key order and duplicate keys
    (matching `simd_json::tape::Value`, avoiding `Float` NaN issues). -/
inductive JVal where
  | null
  | bool (b : Bool)
  | int (n : Int)
  | float (repr : String)
  | str (s : String)
  | arr (items : JValList)
  | obj (fields : JFieldList)
  deriving DecidableEq, Repr

inductive JValList where
  | nil
  | cons (head : JVal) (tail : JValList)
  deriving DecidableEq, Repr

inductive JFieldList where
  | nil
  | cons (key : String) (val : JVal) (tail : JFieldList)
  deriving DecidableEq, Repr
end

namespace JValList

def ofList : List JVal → JValList
  | [] => .nil
  | x :: xs => .cons x (ofList xs)

def toList : JValList → List JVal
  | .nil => []
  | .cons x xs => x :: toList xs

def length : JValList → Nat
  | .nil => 0
  | .cons _ xs => 1 + length xs

end JValList

namespace JFieldList

def ofList : List (String × JVal) → JFieldList
  | [] => .nil
  | (k, v) :: xs => .cons k v (ofList xs)

def toList : JFieldList → List (String × JVal)
  | .nil => []
  | .cons k v xs => (k, v) :: toList xs

def keys : JFieldList → List String
  | .nil => []
  | .cons k _ xs => k :: keys xs

def lookupFirst (k : String) : JFieldList → Option JVal
  | .nil => none
  | .cons k' v xs => if k == k' then some v else lookupFirst k xs

def lookupAll (k : String) : JFieldList → List JVal
  | .nil => []
  | .cons k' v xs => if k == k' then v :: lookupAll k xs else lookupAll k xs

def hasKey (k : String) : JFieldList → Bool
  | .nil => false
  | .cons k' _ xs => k == k' || hasKey k xs

end JFieldList

/-- JSON string escaping for deterministic vector serialization. -/
def jsonEscapeChar (c : Char) : String :=
  match c with
  | '"' => "\\\""
  | '\\' => "\\\\"
  | '\n' => "\\n"
  | '\r' => "\\r"
  | '\t' => "\\t"
  | c => String.singleton c

def jsonQuote (s : String) : String :=
  "\"" ++ String.join (s.toList.map jsonEscapeChar) ++ "\""

mutual
def JVal.toJson : JVal → String
  | .null => "null"
  | .bool true => "true"
  | .bool false => "false"
  | .int n => toString n
  | .float r => r
  | .str s => jsonQuote s
  | .arr items => "[" ++ String.intercalate "," (JValList.toJsonList items) ++ "]"
  | .obj fields => "{" ++ String.intercalate "," (JFieldList.toJsonList fields) ++ "}"

def JValList.toJsonList : JValList → List String
  | .nil => []
  | .cons h t => JVal.toJson h :: JValList.toJsonList t

def JFieldList.toJsonList : JFieldList → List String
  | .nil => []
  | .cons k v t => (jsonQuote k ++ ":" ++ JVal.toJson v) :: JFieldList.toJsonList t
end

mutual
/-- Faithful JSON Schema AST preserving presentation metadata (`kwOrder`,
    `required = none | some [] | some ks`, `legacyNullable`, `typeUnion`, `anyOf`). -/
inductive JSchema where
  /-- `{}` (empty / untyped schema, e.g. empty array items or empty builder). -/
  | empty
  /-- `{"type": t}` or `{"type": [t1, t2, ...]}` (no structural keywords). -/
  | typeOnly (types : List TypeAtom)
  /-- `{"type": "array", ...}` or `{"type": ["null", "array"], ...}` (items = `none` means omitted). -/
  | array (nullable : Bool) (items : JSchemaOpt) (kwOrder : List String)
  /-- Object record schema: `props` omitted iff `.none`, `required` omitted iff `none`.
      `bareObj` is represented by `props = .none, required = none`. -/
  | record (nullable : Bool) (props : SchemaPropsOpt) (required : Option (List String))
      (kwOrder : List String)
  /-- Object map schema with `additionalProperties`. -/
  | map (nullable : Bool) (values : JSchema) (kwOrder : List String)
  /-- Combined multi-type object/array/scalar schema emitted by `SchemaNode::to_schema`
      when a bare object merges with scalars (e.g. `{"type": ["object", "string"]}` or
      `{"type": ["null", "object", "string"], "properties": ...}`). -/
  | multiType (types : List TypeAtom) (props : SchemaPropsOpt) (required : Option (List String))
      (items : JSchemaOpt) (additionalProps : JSchemaOpt) (kwOrder : List String)
  /-- `{"anyOf": [...]}`. -/
  | anyOf (branches : SchemaList)
  deriving DecidableEq, Repr

inductive JSchemaOpt where
  | none
  | some (s : JSchema)
  deriving DecidableEq, Repr

inductive SchemaProps where
  | nil
  | cons (key : String) (val : JSchema) (tail : SchemaProps)
  deriving DecidableEq, Repr

inductive SchemaPropsOpt where
  | none
  | some (props : SchemaProps)
  deriving DecidableEq, Repr

inductive SchemaList where
  | nil
  | cons (head : JSchema) (tail : SchemaList)
  deriving DecidableEq, Repr
end

namespace SchemaProps

def ofList : List (String × JSchema) → SchemaProps
  | [] => .nil
  | (k, v) :: xs => .cons k v (ofList xs)

def toList : SchemaProps → List (String × JSchema)
  | .nil => []
  | .cons k v xs => (k, v) :: toList xs

def keys : SchemaProps → List String
  | .nil => []
  | .cons k _ xs => k :: keys xs

def isEmpty : SchemaProps → Bool
  | .nil => true
  | .cons _ _ _ => false

def length : SchemaProps → Nat
  | .nil => 0
  | .cons _ _ xs => 1 + length xs

def lookup (k : String) : SchemaProps → Option JSchema
  | .nil => none
  | .cons k' v xs => if k == k' then some v else lookup k xs

end SchemaProps

namespace SchemaList

def ofList : List JSchema → SchemaList
  | [] => .nil
  | x :: xs => .cons x (ofList xs)

def toList : SchemaList → List JSchema
  | .nil => []
  | .cons x xs => x :: toList xs

def length : SchemaList → Nat
  | .nil => 0
  | .cons _ xs => 1 + length xs

end SchemaList

/-- Canonical keyword ordering emitted by `ObjectStrategy::to_schema` when
    no `extra_keywords` are present. -/
def defaultRecordKwOrder (hasProps : Bool) (hasReq : Bool) : List String :=
  ["type"] ++ (if hasProps then ["properties"] else []) ++ (if hasReq then ["required"] else [])

def defaultMapKwOrder : List String := ["type", "additionalProperties"]

def defaultArrayKwOrder (hasItems : Bool) : List String :=
  ["type"] ++ (if hasItems then ["items"] else [])

def renderTypeField (types : List TypeAtom) : String :=
  match types with
  | [t] => jsonQuote t.name
  | ts => "[" ++ String.intercalate "," (ts.map (fun t => jsonQuote t.name)) ++ "]"

def renderStrArray (xs : List String) : String :=
  "[" ++ String.intercalate "," (xs.map jsonQuote) ++ "]"

def renderObjFields (kwOrder : List String) (kvs : List (String × String)) : String :=
  let ordered := kwOrder.filterMap (fun k =>
    (kvs.find? (fun p => p.1 == k)).map (fun p => jsonQuote p.1 ++ ":" ++ p.2))
  let rest := kvs.filter (fun p => !kwOrder.contains p.1) |>.map (fun p =>
    jsonQuote p.1 ++ ":" ++ p.2)
  "{" ++ String.intercalate "," (ordered ++ rest) ++ "}"

mutual
/-- Deterministic JSON serializer preserving exact keyword order and union order. -/
def JSchema.toJson : JSchema → String
  | .empty => "{}"
  | .typeOnly ts => "{\"type\":" ++ renderTypeField ts ++ "}"
  | .array nullable items kwOrder =>
      let t := if nullable then [.null, .array] else [.array]
      let base := [("type", renderTypeField t)]
      let kvs := match items with
        | .none => base
        | .some s => base ++ [("items", JSchema.toJson s)]
      renderObjFields kwOrder kvs
  | .record nullable props req kwOrder =>
      let t := if nullable then [.null, .object] else [.object]
      let kvs := [("type", renderTypeField t)]
      let kvs := match props with
        | .none => kvs
        | .some ps => kvs ++ [("properties", "{" ++ String.intercalate "," (SchemaProps.toJsonList ps) ++ "}")]
      let kvs := match req with
        | none => kvs
        | some r => kvs ++ [("required", renderStrArray r)]
      renderObjFields kwOrder kvs
  | .map nullable values kwOrder =>
      let t := if nullable then [.null, .object] else [.object]
      let kvs := [("type", renderTypeField t), ("additionalProperties", JSchema.toJson values)]
      renderObjFields kwOrder kvs
  | .multiType ts props req items addProps kwOrder =>
      let kvs := [("type", renderTypeField ts)]
      let kvs := match props with
        | .none => kvs
        | .some ps => kvs ++ [("properties", "{" ++ String.intercalate "," (SchemaProps.toJsonList ps) ++ "}")]
      let kvs := match addProps with
        | .none => kvs
        | .some ap => kvs ++ [("additionalProperties", JSchema.toJson ap)]
      let kvs := match items with
        | .none => kvs
        | .some it => kvs ++ [("items", JSchema.toJson it)]
      let kvs := match req with
        | none => kvs
        | some r => kvs ++ [("required", renderStrArray r)]
      renderObjFields kwOrder kvs
  | .anyOf bs =>
      "{\"anyOf\":[" ++ String.intercalate "," (SchemaList.toJsonList bs) ++ "]}"

def SchemaProps.toJsonList : SchemaProps → List String
  | .nil => []
  | .cons k v t => (jsonQuote k ++ ":" ++ JSchema.toJson v) :: SchemaProps.toJsonList t

def SchemaList.toJsonList : SchemaList → List String
  | .nil => []
  | .cons h t => JSchema.toJson h :: SchemaList.toJsonList t
end

/-- Forced field override kind (`force_field_types` / `force_parent_field_types`). -/
inductive ForceKind where
  | map
  | record
  deriving DecidableEq, Repr, BEq

/-- Configuration mirroring `genson-core/src/schema/core.rs:SchemaInferenceConfig`. -/
structure Config where
  mapThreshold : Nat := 20
  mapMaxRequiredKeys : Option Nat := none
  unifyMaps : Bool := false
  noUnify : List String := []
  forceFieldTypes : List (String × ForceKind) := []
  forceParentFieldTypes : List (String × ForceKind) := []
  forceScalarPromotion : List String := []
  wrapScalars : Bool := true
  coerceStrings : Bool := false
  wrapRoot : Option String := none
  noRootMap : Bool := true
  schemaUriAuto : Bool := false
  deriving DecidableEq, Repr

namespace Config

def lookupForce (cfg : Config) (name : String) : Option ForceKind :=
  (cfg.forceFieldTypes.find? (fun p => p.1 == name)).map Prod.snd

def lookupForceParent (cfg : Config) (name : String) : Option ForceKind :=
  (cfg.forceParentFieldTypes.find? (fun p => p.1 == name)).map Prod.snd

def isForcedScalar (cfg : Config) (name : String) : Bool :=
  cfg.forceScalarPromotion.contains name

def isNoUnify (cfg : Config) (name : String) : Bool :=
  cfg.noUnify.contains name

def promotedScalarKey (fieldPrefix scalarType : String) : String :=
  fieldPrefix ++ "__" ++ scalarType

end Config

end Genson
