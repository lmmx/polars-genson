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

private def d3Cases : List L2VectorCase := [
  -- V1: Real genson-cli/tests/data/prune_sensors.jsonl
  { id := "d3_v1_prune_sensors"
    stage := "D3"
    docs := [
      mkObj [("sensor", .str "a"), ("readings", mkArr [
        mkObj [("t", .int 1), ("value", .float "3.2"),
               ("calibration", mkObj [("offset", .float "0.1")])],
        mkObj [("t", .int 2), ("error", .str "timeout")]])],
      mkObj [("sensor", .str "b"), ("readings", mkArr [
        mkObj [("t", .int 1), ("value", .float "2.8"), ("calibration", .str "pending")],
        .str "offline"])],
      mkObj [("sensor", .str "c"), ("readings", mkArr [
        mkObj [("t", .int 1), ("value", .float "1.5")]])]
    ]
    cfg := {} },
  -- V2: Basic anonymous __string array-item promotion
  { id := "d3_v2_array_record_and_string"
    stage := "D3"
    docs := [mkObj [("r", mkArr [mkObj [("a", .int 1)], .str "x"])]]
    cfg := {} },
  -- V3: Multiple scalar kinds in array alongside record
  { id := "d3_v3_array_record_int_bool"
    stage := "D3"
    docs := [mkObj [("r", mkArr [mkObj [("a", .int 1)], .int 2, .bool true])]]
    cfg := {} },
  -- V4: coerce_strings=true residual promotion (bool+int+string still clashes)
  { id := "d3_v4_coerce_strings_residual_promo"
    stage := "D3"
    docs := [mkObj [("r", mkArr [.bool true, .int 1, .str "x"])]]
    cfg := { coerceStrings := true } },
  -- V4b: coerce_strings=true non-clashing (int+string stays unpromoted)
  { id := "d3_v4b_coerce_strings_int_str"
    stage := "D3"
    docs := [mkObj [("x", .int 1)], mkObj [("x", .str "2")]]
    cfg := { coerceStrings := true } },
  -- V5: Nested anyOf flattening inside unify_anyof_schemas
  { id := "d3_v5_nested_anyof_flattening"
    stage := "D3"
    docs := []
    schemaOverride := some (.record false (.some (.cons "x"
      (.anyOf (.cons (.anyOf (.cons (.record false (.some (.cons "a" (.typeOnly [.integer]) .nil))
                                      (some ["a"]) (defaultRecordKwOrder true true))
                                     (.cons (.typeOnly [.string]) .nil)))
                     (.cons (.typeOnly [.boolean]) .nil))) .nil))
      (some ["x"]) (defaultRecordKwOrder true true))
    cfg := {}
    liveExpected := false },
  -- V6: Nullable unify_into_array wraps as anyOf([array, null])
  { id := "d3_v6_unify_into_array_nullable_order"
    stage := "D3"
    docs := [mkObj [("x", mkArr [.int 1])], mkObj [("x", .str "a")], mkObj [("x", .null)]]
    cfg := {} },
  -- V7: wrap_scalars=false disables unify_into_array / promotion
  { id := "d3_v7_wrap_scalars_false"
    stage := "D3"
    docs := [mkObj [("r", mkArr [mkObj [("a", .int 1)], .str "x"])]]
    cfg := { wrapScalars := false } },
  -- V8: Unify rewritten into array (array of empty-obj + string)
  { id := "d3_v8_unify_rewritten_into_array"
    stage := "D3"
    docs := [mkObj [("x", mkArr [mkObj []])], mkObj [("x", .str "s")]]
    cfg := { mapThreshold := 0, noRootMap := true } },
  -- V9: type_union_clashes rank order
  { id := "d3_v9_type_union_clashes_rank_order"
    stage := "D3"
    docs := [mkObj [("x", .str "s")], mkObj [("x", .int 1)]]
    cfg := {} },
  -- V10: Shipped make_nullable bug on multi-type scalar inside array+string
  { id := "d3_v10_ce_make_nullable_multitype_bug"
    stage := "D3"
    docs := [
      mkObj [("r", mkArr [mkObj [("a", .int 1)], mkObj [("a", .str "x")]])],
      mkObj [("r", mkArr [.str "offline"])]
    ]
    cfg := {} },
  -- V11: process_anyof_unions field-name leak across additionalProperties
  { id := "d3_v11_ce_process_anyof_unions_leak"
    stage := "D3"
    docs := [mkObj [("m", mkObj [
      ("k1", mkArr [mkObj [("a", .int 1)], .str "x"]),
      ("k2", mkArr [mkObj [("a", .int 2)], .str "y"])
    ])]]
    cfg := { mapThreshold := 2, unifyMaps := true, noRootMap := true } },
  -- V12: unified_anyofs deferral order (anyOf field seen first, plain field second)
  { id := "d3_v12_unified_anyofs_deferral_order"
    stage := "D3"
    docs := [
      mkObj [("r", mkArr [
        mkObj [("cal", mkObj [("o", .int 1)]), ("t", .int 1)],
        mkObj [("cal", .str "pending"), ("t", .int 2)]
      ])],
      mkObj [("r", mkArr [mkObj [("t", .int 3), ("err", .str "e")]])]
    ]
    cfg := {} },
  -- V13: single-type gate rejects non-clashing multi-type ["integer","number"]
  { id := "d3_v13_single_type_gate_multitype"
    stage := "D3"
    docs := []
    schemaOverride := some (.record false (.some (.cons "x"
      (.anyOf (.cons (.array false (.some (.typeOnly [.integer])) (defaultArrayKwOrder true))
                     (.cons (.typeOnly [.integer, .number]) .nil))) .nil))
      (some ["x"]) (defaultRecordKwOrder true true))
    cfg := {}
    liveExpected := false },
  -- V14: unify_anyof_schemas non-monotonicity in null
  { id := "d3_v14_ce_unify_anyof_non_monotone_null"
    stage := "D3"
    docs := []
    schemaOverride := some (.record false (.some (.cons "x"
      (.anyOf (.cons (.array false (.some (.typeOnly [.integer])) (defaultArrayKwOrder true))
              (.cons (.array false (.some (.typeOnly [.string])) (defaultArrayKwOrder true))
              (.cons (.typeOnly [.null]) .nil)))) .nil))
      (some ["x"]) (defaultRecordKwOrder true true))
    cfg := {}
    liveExpected := false }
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
  let all := d2Cases ++ d3Cases
  jsonObj [
    ("schema_version", "1"),
    ("vectors", jsonArr (all.map renderCase))
  ]

end GensonLayer2Vectors

def main : IO Unit :=
  IO.println GensonLayer2Vectors.exportJson
