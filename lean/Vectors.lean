import Genson

open Genson

namespace GensonVectors

private def jsonArr (xs : List String) : String :=
  "[" ++ String.intercalate "," xs ++ "]"

private def jsonObj (kvs : List (String × String)) : String :=
  "{" ++ String.intercalate "," (kvs.map (fun (k, v) => jsonQuote k ++ ":" ++ v)) ++ "}"

private def optJsonStr : Option String → String
  | none => "null"
  | some s => jsonQuote s

private def stageName : Cost.Stage → String
  | .validation => "validation"
  | .keyDiscovery => "keyDiscovery"
  | .summaryConstruction => "summaryConstruction"
  | .merge => "merge"
  | .finalization => "finalization"
  | .normalization => "normalization"

private def opName : Cost.Op → String
  | .utf8Check => "utf8Check"
  | .jsonValidate => "jsonValidate"
  | .ndjsonSplit => "ndjsonSplit"
  | .wrapRoot => "wrapRoot"
  | .scanKey => "scanKey"
  | .unescapeKey => "unescapeKey"
  | .internKey => "internKey"
  | .keyLookup => "keyLookup"
  | .keyInsert => "keyInsert"
  | .dupKeyMerge => "dupKeyMerge"
  | .classifyScalar => "classifyScalar"
  | .classifyInt64VsFloat => "classifyInt64VsFloat"
  | .initEmpty => "initEmpty"
  | .singletonObj => "singletonObj"
  | .singletonArr => "singletonArr"
  | .hashConsState => "hashConsState"
  | .dedupRowLookup => "dedupRowLookup"
  | .mergeScalars => "mergeScalars"
  | .mergeCompoundOrder => "mergeCompoundOrder"
  | .mergeReqIntersect => "mergeReqIntersect"
  | .mergeObjProps => "mergeObjProps"
  | .mergeListItems => "mergeListItems"
  | .skipAbsorbed => "skipAbsorbed"
  | .treeMergeStep => "treeMergeStep"
  | .emitBaseSchema => "emitBaseSchema"
  | .preprocessForcedMaps => "preprocessForcedMaps"
  | .classifyMapVsRecord => "classifyMapVsRecord"
  | .checkHomogeneity => "checkHomogeneity"
  | .unifyRecords => "unifyRecords"
  | .unifyFields => "unifyFields"
  | .promoteScalar => "promoteScalar"
  | .reorderUnions => "reorderUnions"
  | .avroEmptyFixup => "avroEmptyFixup"
  | .normParseRow => "normParseRow"
  | .normRoutePromoted => "normRoutePromoted"
  | .normFillAbsentVsNull => "normFillAbsentVsNull"
  | .normCoerceScalar => "normCoerceScalar"
  | .normEncodeMap => "normEncodeMap"
  | .normPruneField => "normPruneField"

private structure VectorCase where
  id : String
  docs : List JVal
  finalConfigs : List (String × Config) := []
  includeShipped : Bool := true

private def mkObj (fs : List (String × JVal)) : JVal :=
  .obj (JFieldList.ofList fs)

private def mkArr (xs : List JVal) : JVal :=
  .arr (JValList.ofList xs)

private def cfgDefault : Config := {}
private def cfgThresh2 : Config := { mapThreshold := 2, noRootMap := false }
private def cfgMaxReq1 : Config := { mapThreshold := 2, mapMaxRequiredKeys := some 1, noRootMap := false }
private def cfgForceMap : Config := { forceFieldTypes := [("m", .map)] }
private def cfgForceMapNoUnify : Config := { forceFieldTypes := [("m", .map)], noUnify := ["b"] }
private def cfgUnifyMaps : Config := { mapThreshold := 2, noRootMap := false, unifyMaps := true }

private def schemaCases : List VectorCase :=
  [ { id := "empty_corpus", docs := [], includeShipped := false }
  , { id := "single_null", docs := [.null] }
  , { id := "single_bool", docs := [.bool true] }
  , { id := "single_int", docs := [.int 42] }
  , { id := "single_float", docs := [.float "3.5"] }
  , { id := "single_str", docs := [.str "hello"] }
  , { id := "int_then_float", docs := [.int 1, .float "2.5"] }
  , { id := "float_then_int", docs := [.float "2.5", .int 1] }
  , { id := "null_and_int", docs := [.null, .int 1] }
  , { id := "null_and_object", docs := [.null, mkObj [("a", .int 1)]] }
  , { id := "null_and_array", docs := [.null, mkArr [.str "x"]] }
  , { id := "empty_obj_only", docs := [mkObj []] }
  , { id := "empty_obj_then_nonempty", docs := [mkObj [], mkObj [("a", .int 1)]] }
  , { id := "empty_obj_then_arr", docs := [mkObj [], mkArr [.int 1]] }
  , { id := "empty_arr_only", docs := [mkArr []] }
  , { id := "arr_int_then_float", docs := [mkArr [.int 1], mkArr [.float "1.5"]] }
  , { id := "arr_mixed_scalar_obj", docs := [mkArr [.int 1, mkObj [("k", .str "v")]]] }
  , { id := "dup_keys_in_single_doc", docs := [mkObj [("a", .int 1), ("b", .str "x"), ("a", .float "2.5")]] }
  , { id := "absent_vs_null", docs := [mkObj [("a", .int 1)], mkObj [("a", .int 1), ("b", .null)]] }
  , { id := "key_order_ab_ba", docs := [mkObj [("a", .int 1)], mkObj [("b", .int 2)]] }
  , { id := "key_order_ba_ab", docs := [mkObj [("b", .int 2)], mkObj [("a", .int 1)]] }
  , { id := "nested_records", docs :=
        [ mkObj [("id", .int 1), ("meta", mkObj [("x", .int 1), ("y", .str "a")])]
        , mkObj [("id", .int 2), ("meta", mkObj [("y", .str "b"), ("z", .bool true)])] ] }
  , { id := "dedup_first_aba", docs :=
        [ mkObj [("a", .int 1)]
        , mkObj [("b", .int 1)]
        , mkObj [("a", .int 1)] ] }
  , { id := "map_threshold_two_str", docs :=
        [ mkObj [("a", .str "x")]
        , mkObj [("b", .str "y")] ]
      finalConfigs := [("default", cfgDefault), ("thresh2", cfgThresh2), ("maxReq1", cfgMaxReq1)] }
  , { id := "map_max_req_stay_rec", docs :=
        [ mkObj [("a", .str "x"), ("b", .str "y")] ]
      finalConfigs := [("thresh2", cfgThresh2), ("maxReq1", cfgMaxReq1)] }
  , { id := "map_max_req_flip_map", docs :=
        [ mkObj [("a", .str "x"), ("b", .str "y")]
        , mkObj [("a", .str "x")] ]
      finalConfigs := [("thresh2", cfgThresh2), ("maxReq1", cfgMaxReq1)] }
  , { id := "force_map_widening", docs :=
        [ mkObj [("m", mkObj [("a", .int 1)])]
        , mkObj [("m", mkObj [("b", .float "1.5")])] ]
      finalConfigs := [("forceMap", cfgForceMap), ("forceMapNoUnify", cfgForceMapNoUnify)] }
  , { id := "unify_maps_nested", docs :=
        [ mkObj [("a", mkObj [("x", .str "1"), ("y", .str "2")]),
                 ("b", mkObj [("p", .str "3"), ("q", .str "4")])] ]
      finalConfigs := [("thresh2", cfgThresh2), ("unifyMaps", cfgUnifyMaps)] }
  , { id := "scalar_and_obj_and_arr", docs :=
        [ .int 1, mkObj [], mkArr [.int 1], mkObj [("a", .int 1)] ] }
  , { id := "mixed_nullable_and_arr_objs", docs :=
        [ .null
        , mkObj [("arr", mkArr [mkObj [("k", .int 1)]])]
        , mkObj [("arr", mkArr [.null, mkObj [("k", .float "2.5"), ("m", .str "z")]])] ] }
  ]

private def allCatalan4 (a b c d : JVal) : List (String × BinTree JVal) :=
  [ ("(((a,b),c),d)", .node (.node (.node (.leaf a) (.leaf b)) (.leaf c)) (.leaf d))
  , ("((a,(b,c)),d)", .node (.node (.leaf a) (.node (.leaf b) (.leaf c))) (.leaf d))
  , ("((a,b),(c,d))", .node (.node (.leaf a) (.leaf b)) (.node (.leaf c) (.leaf d)))
  , ("(a,((b,c),d))", .node (.leaf a) (.node (.node (.leaf b) (.leaf c)) (.leaf d)))
  , ("(a,(b,(c,d)))", .node (.leaf a) (.node (.leaf b) (.node (.leaf c) (.leaf d))))
  ]

private def renderVectorCase (vc : VectorCase) : String :=
  let s := Summary.fold vc.docs
  let baseJson := s.toBaseSchema.toJson
  let shippedJson :=
    if vc.includeShipped then some (Ref.shippedNodeToSchema (Ref.shippedSeqBuild vc.docs)).toJson
    else none
  let dedupJson := (Summary.fold (dedupFirst vc.docs)).toBaseSchema.toJson
  let finalized := vc.finalConfigs.map (fun (cname, cfg) =>
    (cname, jsonQuote (Ref.finalizeShipped cfg s.toBaseSchema).toJson))
  jsonObj
    [ ("id", jsonQuote vc.id)
    , ("docs", jsonArr (vc.docs.map (fun d => jsonQuote d.toJson)))
    , ("summary_base_schema", jsonQuote baseJson)
    , ("shipped_base_schema", optJsonStr shippedJson)
    , ("dedup_first_base_schema", jsonQuote dedupJson)
    , ("finalized", jsonObj finalized)
    ]

private def renderCatalan4Section : String :=
  let a := mkObj [("k1", .int 1)]
  let b := mkObj [("k2", .float "1.5"), ("k1", .str "s")]
  let c := mkArr [.int 1]
  let d := mkObj [("k1", .null), ("k3", .bool false)]
  let expected := (Summary.fold [a, b, c, d]).toBaseSchema.toJson
  let trees := (allCatalan4 a b c d).map (fun (shape, t) =>
    jsonObj
      [ ("shape", jsonQuote shape)
      , ("base_schema", jsonQuote (t.reduce .empty Summary.combine Summary.ofVal).toBaseSchema.toJson)
      ])
  jsonObj
    [ ("docs", jsonArr ([a, b, c, d].map (fun x => jsonQuote x.toJson)))
    , ("expected_base_schema", jsonQuote expected)
    , ("trees", jsonArr trees)
    ]

private def renderCounterexamples : String :=
  let dInt := JVal.int 1
  let dEmpty := mkObj []
  let dArr1 := mkArr [.int 1]
  let dA := mkObj [("a", .int 1)]
  let dAB := mkObj [("a", .int 1), ("b", .int 2)]
  let dB2 := mkObj [("b", .int 2)]
  let a2 := Ref.shippedSeqBuild [dInt]
  let b2 := Ref.shippedSeqBuild [dEmpty, dArr1]
  let c2 := Ref.shippedSeqBuild [dA]
  let bEmpty : Ref.ShippedBuilder := { uriSet := false, root := .empty }
  let b1 : Ref.ShippedBuilder := { uriSet := false, root := Ref.shippedSeqBuild [dAB] }
  let b2' : Ref.ShippedBuilder := { uriSet := false, root := Ref.shippedSeqBuild [dA] }
  let b3' : Ref.ShippedBuilder := { uriSet := false, root := Ref.shippedSeqBuild [dB2] }
  let b1' := Ref.shippedAddBuilderAuto bEmpty b1
  let ce3L := Ref.shippedAddBuilderAuto (Ref.shippedAddBuilderAuto b1' b2') b3'
  let ce3R := Ref.shippedAddBuilderAuto b1' (Ref.shippedAddBuilderAuto b2' b3')
  let ti := JSchema.typeOnly [.integer]
  let ts := JSchema.typeOnly [.string]
  let rAB := JSchema.record false (.some (.cons "a" ti (.cons "b" ti .nil))) (some ["a", "b"]) (defaultRecordKwOrder true true)
  let rAC := JSchema.record false (.some (.cons "a" ti (.cons "c" ti .nil))) (some ["a", "c"]) (defaultRecordKwOrder true true)
  let rBC := JSchema.record false (.some (.cons "b" ti (.cons "c" ti .nil))) (some ["b", "c"]) (defaultRecordKwOrder true true)
  let step := Ref.unifyPairNoPromo 16
  let ce6L := (Ref.unifyRecordPair {} rAB rAC step).bind (fun ab => Ref.unifyRecordPair {} ab rBC step)
  let ce6R := (Ref.unifyRecordPair {} rAC rBC step).bind (fun bc => Ref.unifyRecordPair {} rAB bc step)
  let ce7_2 := Ref.unifyFieldSchemasSeqDefault {} "x" [ti, ts]
  let ce7_3 := Ref.unifyFieldSchemasSeqDefault {} "x" [ti, ts, ti]
  let row1 := mkObj [("m", mkObj [("a", .int 1)])]
  let row2 := mkObj [("m", mkObj [("b", .float "1.5")])]
  let sReqX := JSchema.record false (.some (.cons "x" ti .nil)) (some ["x"]) (defaultRecordKwOrder true true)
  let sOptX := JSchema.record false (.some (.cons "x" ti .nil)) none (defaultRecordKwOrder true false)
  let ce9Leg := Ref.unifyRecordSchemas5d32 16 {} [sReqX, sOptX] Ref.unifyFieldSchemasSeq
  let ce9Mas := Ref.unifyRecordSchemas {} [sReqX, sOptX] Ref.unifyFieldSchemasSeqDefault
  let innerNN := JSchema.record false (.some (.cons "x" ts .nil)) none (defaultRecordKwOrder true false)
  let innerNull := JSchema.record true (.some (.cons "x" ts .nil)) none (defaultRecordKwOrder true false)
  let outerNN := JSchema.record false (.some (.cons "sub" innerNN .nil)) none (defaultRecordKwOrder true false)
  let outerNull := JSchema.record false (.some (.cons "sub" innerNull .nil)) none (defaultRecordKwOrder true false)
  let uv := Ref.unifiedValues {} none [("a", ts), ("b", .typeOnly [.null, .string])]
  let nullRec := JSchema.record true (.some (.cons "a" ts (.cons "b" ts .nil))) none (defaultRecordKwOrder true false)
  jsonArr
    [ jsonObj
        [ ("id", jsonQuote "ce_absorb_not_identity_keywords")
        , ("absorbed_empty_docA", jsonQuote (Ref.shippedNodeToSchema (Ref.shippedAbsorb .empty (Ref.shippedSeqBuild [dA]))).toJson)
        , ("direct_docA", jsonQuote (Ref.shippedNodeToSchema (Ref.shippedSeqBuild [dA])).toJson) ]
    , jsonObj
        [ ("id", jsonQuote "ce_absorb_not_assoc_schema_order")
        , ("left", jsonQuote (Ref.shippedNodeToSchema (Ref.shippedAbsorb (Ref.shippedAbsorb a2 b2) c2)).toJson)
        , ("right", jsonQuote (Ref.shippedNodeToSchema (Ref.shippedAbsorb a2 (Ref.shippedAbsorb b2 c2))).toJson) ]
    , jsonObj
        [ ("id", jsonQuote "ce_addBuilder_auto_non_assoc_and_unsound")
        , ("left_after_uri", jsonQuote (Ref.shippedNodeToSchema ce3L.root).toJson)
        , ("right_after_uri", jsonQuote (Ref.shippedNodeToSchema ce3R.root).toJson)
        , ("summary_base", jsonQuote (Summary.fold [dAB, dA, dB2]).toBaseSchema.toJson) ]
    , jsonObj
        [ ("id", jsonQuote "ce_key_order_not_comm")
        , ("ab", jsonQuote (Summary.combine (Summary.ofVal dA) (Summary.ofVal dB2)).toBaseSchema.toJson)
        , ("ba", jsonQuote (Summary.combine (Summary.ofVal dB2) (Summary.ofVal dA)).toBaseSchema.toJson) ]
    , jsonObj
        [ ("id", jsonQuote "ce_drop_first_not_equal")
        , ("drop_first", jsonQuote (Summary.fold [dB2, dA]).toBaseSchema.toJson)
        , ("dedup_first", jsonQuote (Summary.fold (dedupFirst [dA, dB2, dA])).toBaseSchema.toJson) ]
    , jsonObj
        [ ("id", jsonQuote "ce_unify_record_pair_not_assoc_order")
        , ("left", optJsonStr (ce6L.map JSchema.toJson))
        , ("right", optJsonStr (ce6R.map JSchema.toJson)) ]
    , jsonObj
        [ ("id", jsonQuote "ce_mixed_scalar_promo_not_idempotent")
        , ("int_str", optJsonStr (ce7_2.map JSchema.toJson))
        , ("int_str_int", optJsonStr (ce7_3.map JSchema.toJson))
        , ("no_promo_int_str", optJsonStr ((Ref.unifyPairNoPromo 16 {} "x" ti ts).map JSchema.toJson)) ]
    , jsonObj
        [ ("id", jsonQuote "ce_early_forced_map_diverges")
        , ("early_row1", jsonQuote (Ref.rewriteObjects cfgForceMapNoUnify none true (Summary.ofVal row1).toBaseSchema).toJson)
        , ("early_row2", jsonQuote (Ref.rewriteObjects cfgForceMapNoUnify none true (Summary.ofVal row2).toBaseSchema).toJson)
        , ("post_no_unify", jsonQuote (Ref.finalizeShipped cfgForceMapNoUnify (Summary.fold [row1, row2]).toBaseSchema).toJson)
        , ("post_plain", jsonQuote (Ref.finalizeShipped cfgForceMap (Summary.fold [row1, row2]).toBaseSchema).toJson) ]
    , jsonObj
        [ ("id", jsonQuote "ce_legacy_required_unsound_5d32c9ab")
        , ("legacy_5d32c9ab", optJsonStr (ce9Leg.map JSchema.toJson))
        , ("master", optJsonStr (ce9Mas.map JSchema.toJson)) ]
    , jsonObj
        [ ("id", jsonQuote "ce_normalise_missing_record_vs_null")
        , ("non_null_inner", jsonQuote (Ref.normaliseVal {} outerNN (mkObj [])).toJson)
        , ("nullable_inner", jsonQuote (Ref.normaliseVal {} outerNull (mkObj [])).toJson) ]
    , jsonObj
        [ ("id", jsonQuote "ce_unified_values_drops_null")
        , ("unified", optJsonStr (uv.map JSchema.toJson)) ]
    , jsonObj
        [ ("id", jsonQuote "ce_heuristic_map_drops_outer_null")
        , ("rewritten", jsonQuote (Ref.rewriteObjects cfgThresh2 none true nullRec).toJson) ]
    ]

private def earlyMapPolicyName : EarlyMap.EarlyMapPolicy → String
  | .strictNonEmpty => "strictNonEmpty"
  | .allowEmptyObjects => "allowEmptyObjects"

private def earlyMapValName : EarlyMap.EarlyMapVal → String
  | .unseen => "unseen"
  | .emptyObj => "emptyObj"
  | .homogeneous .bool => "homogeneous:boolean"
  | .homogeneous .int => "homogeneous:integer"
  | .homogeneous .float => "homogeneous:number"
  | .homogeneous .str => "homogeneous:string"
  | .rejected => "rejected"

private structure EarlyMapVectorCase where
  id : String
  fieldName : String
  docs : List JVal

private def earlyMapCases : List EarlyMapVectorCase :=
  [ { id := "homog_str", fieldName := "m",
      docs := [mkObj [("en", .str "a"), ("fr", .str "b")], mkObj [("de", .str "c")]] }
  , { id := "homog_int", fieldName := "m",
      docs := [mkObj [("a", .int 1), ("b", .int 2)], mkObj [("c", .int 3)]] }
  , { id := "homog_float", fieldName := "m",
      docs := [mkObj [("a", .float "1.5")], mkObj [("b", .float "2.5")]] }
  , { id := "homog_bool", fieldName := "m",
      docs := [mkObj [("a", .bool true)], mkObj [("b", .bool false)]] }
  , { id := "all_empty", fieldName := "m",
      docs := [mkObj [], mkObj []] }
  , { id := "mixed_empty_first", fieldName := "m",
      docs := [mkObj [], mkObj [("k", .str "v")]] }
  , { id := "mixed_nonempty_first", fieldName := "m",
      docs := [mkObj [("k", .str "v")], mkObj []] }
  , { id := "dup_same_scalar", fieldName := "m",
      docs := [mkObj [("a", .int 1), ("a", .int 2)]] }
  , { id := "ce13_dup_mixed", fieldName := "m",
      docs := [mkObj [("a", .int 1), ("a", .str "x")]] }
  , { id := "ce13_distinct_mixed", fieldName := "m",
      docs := [mkObj [("a", .int 1), ("b", .str "x")]] }
  , { id := "ce14_null_same_key", fieldName := "m",
      docs := [mkObj [("a", .int 1)], mkObj [("a", .null)]] }
  , { id := "ce14_null_distinct_key", fieldName := "m",
      docs := [mkObj [("a", .int 1)], mkObj [("b", .null)]] }
  , { id := "ce16_self_nested_key", fieldName := "a",
      docs := [mkObj [("a", .int 0)]] }
  , { id := "late_incompatible_int_after_str", fieldName := "m",
      docs := [mkObj [("a", .str "x")], mkObj [("b", .int 1)]] }
  , { id := "late_incompatible_float_after_int", fieldName := "m",
      docs := [mkObj [("a", .int 1)], mkObj [("b", .float "1.5")]] }
  , { id := "outer_null", fieldName := "m",
      docs := [mkObj [("a", .str "x")], .null] }
  , { id := "nested_obj_value", fieldName := "m",
      docs := [mkObj [("a", mkObj [("k", .str "v")])]] }
  , { id := "array_value", fieldName := "m",
      docs := [mkObj [("a", mkArr [.str "v"])]] }
  ]

private def renderEarlyMapVectors : String :=
  let policies : List EarlyMap.EarlyMapPolicy := [.strictNonEmpty, .allowEmptyObjects]
  let rows := earlyMapCases.flatMap (fun ec =>
    let cfg : Config := { forceFieldTypes := [(ec.fieldName, .map)] }
    policies.map (fun pol =>
      let folded := EarlyMap.earlyMapFold pol ec.docs
      let wrapped := EarlyMap.earlyMapWrappedFinalize pol cfg ec.fieldName ec.docs
      let refFin := Summary.finalize cfg (Summary.fold (ec.docs.map (EarlyMap.wrapDoc ec.fieldName)))
      jsonObj
        [ ("id", jsonQuote ec.id)
        , ("policy", jsonQuote (earlyMapPolicyName pol))
        , ("field", jsonQuote ec.fieldName)
        , ("docs", jsonArr (ec.docs.map (fun d => jsonQuote d.toJson)))
        , ("early_map_val", jsonQuote (earlyMapValName folded))
        , ("early_map_schema", jsonQuote wrapped.toJson)
        , ("reference_schema", jsonQuote refFin.toJson)
        ]))
  jsonArr rows

private def renderEarlyMapCe15 : String :=
  let cfg : Config := { forceFieldTypes := [("m", .map)] }
  let r1 := mkObj [("a", .int 1), ("b", .str "x")]
  let r2 := mkObj [("a", .int 2)]
  let naiveFold := (Summary.fold [r1, r2]).toBaseSchema.toJson
  let forcedVal := (Ref.forcedMapValueSchema cfg (some "m")
    (Summary.ofVal (mkObj [("k1", r1), ("k2", r2)])).toBaseSchema).toJson
  jsonObj
    [ ("id", jsonQuote "ce_forced_map_record_fold_loses_nullability")
    , ("naive_fold_schema", jsonQuote naiveFold)
    , ("forced_map_value_schema", jsonQuote forcedVal)
    ]

private def renderOpVocabulary : String :=
  jsonArr (Cost.Op.all.map (fun op =>
    jsonObj
      [ ("op", jsonQuote (opName op))
      , ("stage", jsonQuote (stageName op.stage))
      ]))

end GensonVectors

def main : IO Unit := do
  let payload := GensonVectors.jsonObj
    [ ("lean_version", Genson.jsonQuote "4.37.1")
    , ("schema_vectors", GensonVectors.jsonArr (GensonVectors.schemaCases.map GensonVectors.renderVectorCase))
    , ("catalan4", GensonVectors.renderCatalan4Section)
    , ("counterexamples", GensonVectors.renderCounterexamples)
    , ("early_map_vectors", GensonVectors.renderEarlyMapVectors)
    , ("early_map_ce15", GensonVectors.renderEarlyMapCe15)
    , ("op_vocabulary", GensonVectors.renderOpVocabulary)
    ]
  IO.println payload
