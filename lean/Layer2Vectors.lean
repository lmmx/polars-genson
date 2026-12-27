import Genson

open Genson
open Genson.Layer2

namespace GensonLayer2Vectors

private def jsonArr (xs : List String) : String :=
  "[" ++ String.intercalate "," xs ++ "]"

private def jsonObj (kvs : List (String × String)) : String :=
  "{" ++ String.intercalate "," (kvs.map (fun (k, v) => jsonQuote k ++ ":" ++ v)) ++ "}"

private def optJsonStr : Option String → String
  | none => "null"
  | some s => jsonQuote s

private def optJsonNat : Option Nat → String
  | none => "null"
  | some n => toString n

private def mkObj (fs : List (String × JVal)) : JVal :=
  .obj (JFieldList.ofList fs)

private def mkArr (xs : List JVal) : JVal :=
  .arr (JValList.ofList xs)

private def forceKindStr : ForceKind → String
  | .map => "map"
  | .record => "record"

private def configToJson (cfg : Config) : String :=
  jsonObj [
    ("map_threshold", toString cfg.mapThreshold),
    ("map_max_required_keys", optJsonNat cfg.mapMaxRequiredKeys),
    ("unify_maps", if cfg.unifyMaps then "true" else "false"),
    ("no_unify", jsonArr (cfg.noUnify.map jsonQuote)),
    ("force_field_types", jsonObj (cfg.forceFieldTypes.map (fun (k, v) => (k, jsonQuote (forceKindStr v))))),
    ("force_parent_field_types", jsonObj (cfg.forceParentFieldTypes.map (fun (k, v) => (k, jsonQuote (forceKindStr v))))),
    ("force_scalar_promotion", jsonArr (cfg.forceScalarPromotion.map jsonQuote)),
    ("wrap_scalars", if cfg.wrapScalars then "true" else "false"),
    ("coerce_strings", if cfg.coerceStrings then "true" else "false"),
    ("wrap_root", optJsonStr cfg.wrapRoot),
    ("no_root_map", if cfg.noRootMap then "true" else "false")
  ]

private structure L2VectorCase where
  id : String
  stage : String
  docs : List JVal
  cfg : Config
  schemaOverride : Option JSchema := none
  cleanNull : Bool := false
  liveExpected : Bool := true

private def d2Cases : List L2VectorCase := [
  { id := "d2_bare_obj_nonroot_t0"
    stage := "D2"
    docs := [mkObj [("labels", mkObj [])]]
    cfg := { mapThreshold := 0, noRootMap := true } },
  { id := "d2_bare_obj_nullable_nonroot_t0"
    stage := "D2"
    docs := [mkObj [("labels", mkObj [])], mkObj [("labels", .null)]]
    cfg := { mapThreshold := 0, noRootMap := true } },
  { id := "d2_bare_obj_root_gated_t0"
    stage := "D2"
    docs := [mkObj []]
    cfg := { mapThreshold := 0, noRootMap := true } },
  { id := "d2_bare_obj_root_ungated_t0"
    stage := "D2"
    docs := [mkObj []]
    cfg := { mapThreshold := 0, noRootMap := false } },
  { id := "d2_bare_obj_force_record_t0"
    stage := "D2"
    docs := [mkObj [("labels", mkObj [])]]
    cfg := { mapThreshold := 0, noRootMap := true, forceFieldTypes := [("labels", .record)] } },
  { id := "d2_bare_obj_threshold_1"
    stage := "D2"
    docs := [mkObj [("labels", mkObj [])]]
    cfg := { mapThreshold := 1, noRootMap := true } },
  -- Note: `genson_rs::trim_to_object`/`is_json_object_array` only ingest top-level objects
  -- (or arrays of objects), so root `anyOf` is tested directly against Lean & Rust twin.
  { id := "d2_bare_obj_root_anyof_bypasses_no_root_map"
    stage := "D2"
    docs := [mkObj [], .str "x"]
    cfg := { mapThreshold := 0, noRootMap := true, wrapScalars := false }
    liveExpected := false },
  { id := "d2_bare_obj_force_scalar_promo_precedence_t0"
    stage := "D2"
    docs := [mkObj [("datavalue", mkObj [])]]
    cfg := { mapThreshold := 0, noRootMap := true, forceScalarPromotion := ["datavalue"] } },
  { id := "d2_wikidata_labels_empty_slice"
    stage := "D2"
    docs := [
      mkObj [("P2959", mkArr [
        mkObj [("mainsnak", mkObj [("datavalue", mkObj [("labels", mkObj [])])])],
        mkObj [("references", mkArr [
          mkObj [("P3452", mkArr [
            mkObj [("datavalue", mkObj [("labels", mkObj [])])]
          ])]
        ])]
      ])]
    ]
    cfg := {
      mapThreshold := 0
      unifyMaps := true
      noRootMap := true
      forceFieldTypes := [("mainsnak", .record)]
      forceScalarPromotion := ["mainsnak", "datavalue", "precision", "latitude", "longitude"]
      noUnify := ["qualifiers"]
    } }
]

def renderCase (c : L2VectorCase) : String :=
  let base := match c.schemaOverride with
    | some s => s
    | none => (Summary.fold c.docs).toBaseSchema
  let finalized := finalizeFull c.cfg base c.cleanNull
  let shipped := Ref.finalizeShipped c.cfg base
  jsonObj [
    ("id", jsonQuote c.id),
    ("stage", jsonQuote c.stage),
    ("docs", jsonArr (c.docs.map JVal.toJson)),
    ("config", configToJson c.cfg),
    ("clean_null", if c.cleanNull then "true" else "false"),
    ("live_expected", if c.liveExpected then "true" else "false"),
    ("base_schema", jsonQuote base.toJson),
    ("shipped_twin_schema", jsonQuote shipped.toJson),
    ("full_schema", jsonQuote finalized.toJson)
  ]

def exportJson : String :=
  let all := d2Cases
  jsonObj [
    ("schema_version", "1"),
    ("vectors", jsonArr (all.map renderCase))
  ]

end GensonLayer2Vectors

def main : IO Unit :=
  IO.println GensonLayer2Vectors.exportJson
