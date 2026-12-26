import Genson

/-!
# Axiom Audit for `gensonSpec`

Prints the transitive axioms of every major proved theorem across
`Genson.OrderBand`, `Genson.Algebra`, `Genson.LowerBounds`,
`Genson.Counterexamples`, and `Genson.CostVocab`.

Expected axioms: strictly a subset of `{propext, Classical.choice, Quot.sound}`
(zero `sorryAx`, zero `Lean.ofReduceBool`, zero custom axioms).
-/

-- Genson.OrderBand
#print axioms Genson.mergeKeys_assoc
#print axioms Genson.mergeKeys_idem
#print axioms Genson.mergeKeys_left_regular
#print axioms Genson.mergeKeys_not_comm
#print axioms Genson.reqInter_assoc
#print axioms Genson.reqInter_comm
#print axioms Genson.reqInter_idem
#print axioms Genson.dedupFirstBy_preserves_band_fold
#print axioms Genson.dedupFirst_preserves_band_fold
#print axioms Genson.BinTree.reduce_eq_foldl
#print axioms Genson.BinTree.mergeCount_add_one_eq_leafCount

-- Genson.Algebra
#print axioms Genson.Summary.combine_empty_left
#print axioms Genson.Summary.combine_empty_right
#print axioms Genson.Summary.combine_assoc
#print axioms Genson.Summary.combine_idem
#print axioms Genson.Summary.combine_left_regular
#print axioms Genson.Summary.combine_comm_semEq
#print axioms Genson.Summary.fold_perm_semEq
#print axioms Genson.Summary.canonical_combine_comm
#print axioms Genson.WFSummary.combine_empty_left
#print axioms Genson.WFSummary.combine_empty_right
#print axioms Genson.WFSummary.combine_assoc
#print axioms Genson.WFSummary.combine_idem
#print axioms Genson.WFSummary.combine_left_regular
#print axioms Genson.Summary.treeReduce_eq_fold
#print axioms Genson.Summary.fold_append
#print axioms Genson.Summary.fold_partition
#print axioms Genson.Summary.fold_dedupFirst_eq
#print axioms Genson.Summary.fold_dedupBySummary_eq
#print axioms Genson.Summary.finalize_partition_exact
#print axioms Genson.Summary.finalize_dedup_exact
#print axioms Genson.Summary.fold_sound
#print axioms Genson.early_map_commit_homogeneous_exact
#print axioms Genson.toBaseSchema_fold_eq_shippedSeq
#print axioms Genson.finalize_treeReduce_eq_shippedSeq
#print axioms Genson.toBaseSchema_fold_eq_shippedSeq_empty

-- Genson.LowerBounds
#print axioms Genson.LowerBounds.toBaseSchema_eq_imp_semEq
#print axioms Genson.LowerBounds.summary_minimal
#print axioms Genson.LowerBounds.canonicalize_wf
#print axioms Genson.LowerBounds.semEq_canonicalize
#print axioms Genson.LowerBounds.sem_minimal
#print axioms Genson.LowerBounds.lb_cannot_compress_keys_to_cardinality
#print axioms Genson.LowerBounds.lb_cannot_compress_required_to_count
#print axioms Genson.LowerBounds.lb_cannot_drop_key_order_for_exact_output
#print axioms Genson.LowerBounds.lb_cannot_conflate_empty_obj_and_no_obj
#print axioms Genson.LowerBounds.lb_cannot_conflate_absent_and_null
#print axioms Genson.LowerBounds.lb_cannot_merge_keys_before_commit_general
#print axioms Genson.LowerBounds.lb_mapMaxRequiredKeys_flip
#print axioms Genson.LowerBounds.lb_noUnify_prevents_map

-- Genson.Counterexamples
#print axioms Genson.Counterexamples.ce_absorb_not_identity_keywords
#print axioms Genson.Counterexamples.ce_absorb_not_assoc_schema_order
#print axioms Genson.Counterexamples.ce_addBuilder_auto_non_assoc_and_unsound
#print axioms Genson.Counterexamples.ce_key_order_not_comm
#print axioms Genson.Counterexamples.ce_drop_first_not_equal
#print axioms Genson.Counterexamples.ce_unify_record_pair_not_assoc_order
#print axioms Genson.Counterexamples.ce_mixed_scalar_promo_not_idempotent
#print axioms Genson.Counterexamples.ce_early_forced_map_diverges
#print axioms Genson.Counterexamples.ce_legacy_required_unsound_5d32c9ab
#print axioms Genson.Counterexamples.ce_normalise_missing_record_vs_null
#print axioms Genson.Counterexamples.ce_unified_values_drops_null
#print axioms Genson.Counterexamples.ce_heuristic_map_drops_outer_null
#print axioms Genson.Counterexamples.ce_map_classification_non_monotone
#print axioms Genson.Counterexamples.ce_absence_vs_null

-- Genson.CostVocab
#print axioms Genson.Cost.evalCost_additive
#print axioms Genson.Cost.tracedCombine_result_eq
#print axioms Genson.Cost.tracedTreeReduce_result_eq
#print axioms Genson.Cost.tracedTreeReduce_merges_eq_mergeCount
#print axioms Genson.Cost.tracedTreeReduce_leaves_eq_leafCount
#print axioms Genson.Cost.tracedTreeReduce_merges_eq
#print axioms Genson.Cost.tracedDedupReduce_result_eq
#print axioms Genson.Cost.tracedDedupReduce_merges_le

-- Genson.EarlyMap
#print axioms Genson.EarlyMap.EarlyMapVal.combine_assoc
#print axioms Genson.EarlyMap.EarlyMapVal.combine_comm
#print axioms Genson.EarlyMap.EarlyMapVal.combine_idem
#print axioms Genson.EarlyMap.earlyMap_tree_partition_exact
#print axioms Genson.EarlyMap.scanFields_empty_iff
#print axioms Genson.EarlyMap.scanFields_homogeneous_head
#print axioms Genson.EarlyMap.earlyMap_wrapped_admitted_homogeneous
#print axioms Genson.EarlyMap.earlyMap_wrapped_admitted_empty
#print axioms Genson.EarlyMap.earlyMap_wrapped_exact
#print axioms Genson.EarlyMap.earlyMap_outerRecord_replace_exact
#print axioms Genson.EarlyMap.ce_forced_map_dup_key_mixed_vs_distinct
#print axioms Genson.EarlyMap.ce_forced_map_null_same_key_vs_distinct
#print axioms Genson.EarlyMap.ce_forced_map_record_fold_loses_nullability
#print axioms Genson.EarlyMap.ce_forced_map_self_nested_key
