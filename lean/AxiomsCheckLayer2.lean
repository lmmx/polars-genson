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
