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
