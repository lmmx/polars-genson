import Genson

/-!
# Axiom Audit for D2–D5 Layer-2 & Avro Theorems

Prints the transitive axioms of every theorem added in `Genson.Layer2`
(and later `Genson.Avro`). Expected axioms: strictly a subset of
`{propext, Classical.choice, Quot.sound}`.
-/

-- D2: Bare-object map conversion at map_threshold == 0
#print axioms Genson.Layer2.bareObject_map_accepts_empty_and_null
#print axioms Genson.Layer2.bareObject_map_strict_narrowing
#print axioms Genson.Layer2.rewriteObjectsFull_bareObject_preserves_null
#print axioms Genson.Layer2.rewriteObjectsFull_bareObject_root_gated
#print axioms Genson.Layer2.rewriteObjectsFull_bareObject_forceRecord_blocks
#print axioms Genson.Layer2.rewriteObjectsFull_bareObject_threshold_pos_invariant
#print axioms Genson.Layer2.rewriteObjectsFull_bareObject_anyOf_bypasses_noRootMap
#print axioms Genson.Layer2.rewriteObjectsFull_bareObject_forceScalarPromotion_precedence
#print axioms Genson.Layer2.rewriteObjectsFull_bareObject_idempotent

-- D3: Anonymous __string array-item promotion & union unification
#print axioms Genson.Layer2.kindsClash_int_num_false
#print axioms Genson.Layer2.kindsClash_coerceStrings_int_str
#print axioms Genson.Layer2.kindsClash_coerceStrings_obj_str
#print axioms Genson.Layer2.unifyAnyOfFull_wrapScalars_false
#print axioms Genson.Layer2.unifyRewrittenIntoArray_wrapScalars_false
#print axioms Genson.Layer2.anonymous_promoted_key_prefix
#print axioms Genson.Layer2.unifyIntoArray_uses_anonymous_prefix
#print axioms Genson.Layer2.normaliseValFull_promoted_scalar_sound_and_lossless
#print axioms Genson.Layer2.normaliseValFull_array_wrap_sound
#print axioms Genson.Layer2.prune_sensors_finalizeFull_exact
#print axioms Genson.Layer2.ce_makeNullable_shipped_drops_null_on_multitype
#print axioms Genson.Layer2.ce_processAnyOfUnions_leaks_field_name
#print axioms Genson.Layer2.ce_unifyAnyOf_non_monotone_in_null
#print axioms Genson.Layer2.ce_coerceStrings_residual_string_promotion

-- D4: All-array map-value unification
#print axioms Genson.Layer2.promotionFieldName_ignores_items
#print axioms Genson.Layer2.promotionFieldName_ignores_addProps
#print axioms Genson.Layer2.promotionFieldName_empty
#print axioms Genson.Layer2.unifiedValuesFull_noUnify_blocks_heterogeneous
#print axioms Genson.Layer2.unifiedValuesFull_unifyMaps_false_blocks_heterogeneous
#print axioms Genson.Layer2.unifiedValuesFull_allArray_missing_items_fails
#print axioms Genson.Layer2.unifyArraySchemasFull_empty_array_identity
#print axioms Genson.Layer2.checkUnifiableItemSchemasFull_extends_checkUnifiable
#print axioms Genson.Layer2.checkUnifiableItemSchemasFull_wrapScalars_false_eq
#print axioms Genson.Layer2.unifyFieldSchemasFull_eq_seq_below_50
#print axioms Genson.Layer2.unifyArraySchemasFull_sound_of_item_sound
#print axioms Genson.Layer2.ce_unifyArraySchemas_drops_outer_null
#print axioms Genson.Layer2.ce_unifiedValues_missing_items_vs_nullable_asymmetry
#print axioms Genson.Layer2.ce_unifyFieldSchemas_seq_vs_halves_mixed_scalars
#print axioms Genson.Layer2.ce_unifyFieldSchemas_seq_vs_halves_maps
#print axioms Genson.Layer2.ce_checkUnifiableSchemas_all_empty_records_map_string

-- D5: Avro conversion boundary (Layer A, Layer B, Layer C — ZERO Lean axioms for avrotize)
#print axioms Genson.Avro.typeEmptyArrayItemsAsNull_ne_empty
#print axioms Genson.Avro.noUntypedArray_typeEmptyArrayItemsAsNull
#print axioms Genson.Avro.noUntypedArrayProps_typeEmptyProps
#print axioms Genson.Avro.keepEmptyObjectsAsRecords_ne_empty
#print axioms Genson.Avro.noUntypedArray_keepEmptyObjectsAsRecords
#print axioms Genson.Avro.noUntypedArrayProps_keepEmptyProps
#print axioms Genson.Avro.noUntypedArrayList_keepEmptyList
#print axioms Genson.Avro.noUntypedArray_prepareForAvro
#print axioms Genson.Avro.noEmptyObject_keepEmptyObjectsAsRecords
#print axioms Genson.Avro.noEmptyObjectProps_keepEmptyProps
#print axioms Genson.Avro.noEmptyObjectList_keepEmptyList
#print axioms Genson.Avro.noEmptyObject_prepareForAvro
#print axioms Genson.Avro.typeEmptyArrayItemsAsNull_eq_self_of_noUntypedArray
#print axioms Genson.Avro.typeEmptyProps_eq_self_of_noUntypedArray
#print axioms Genson.Avro.keepEmptyObjectsAsRecords_eq_self_of_noEmptyObject
#print axioms Genson.Avro.keepEmptyProps_eq_self_of_noEmptyObject
#print axioms Genson.Avro.keepEmptyList_eq_self_of_noEmptyObject
#print axioms Genson.Avro.keepEmptyObjectsAsRecords_idempotent
#print axioms Genson.Avro.prepareForAvro_idempotent
#print axioms Genson.Avro.prepareForAvro_eliminates_empty_object
#print axioms Genson.Avro.prepareForAvro_preserves_empty_array_and_empty_obj_accepts
#print axioms Genson.Avro.typeEmptyArrayItems_scalar_wrap_sound
#print axioms Genson.Avro.ce_prepareForAvro_misses_nullable_empty_array
#print axioms Genson.Avro.ce_prepareForAvro_passes_non_commutative
#print axioms Genson.Avro.toAvroCore_prim_int_and_float
#print axioms Genson.Avro.avroGenericType_first_non_null_boolean
#print axioms Genson.Avro.toAvroCore_clean_of_prepared_examples
#print axioms Genson.Avro.avroToArrowType_none_of_ref
#print axioms Genson.Avro.avroToArrowType_union_picks_first_non_null
#print axioms Genson.Avro.avroToArrowType_isSome_of_clean
#print axioms Genson.Avro.avroToArrowTypeUnion_isSome_of_clean
#print axioms Genson.Avro.avroToArrowTypeFields_isSome_of_clean
#print axioms Genson.Avro.avroToArrowType_polars_agree
#print axioms Genson.Avro.avroToArrowTypeUnion_polars_agree
#print axioms Genson.Avro.avroToArrowTypeFields_polars_agree
#print axioms Genson.Avro.toAvroCore_accepts_sound_scalars
#print axioms Genson.Avro.avroToArrowType_eq_of_sameShape
#print axioms Genson.Avro.avroToArrowTypeUnion_eq_of_sameShape
#print axioms Genson.Avro.avroToArrowTypeFields_eq_of_sameShape
#print axioms Genson.Avro.endToEnd_avro_arrow_total_under_contract
