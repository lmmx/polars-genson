use crate::model::{BinTree, Config, JSchema, JVal, Summary};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// Exact Rust mirror of `Genson.Cost.Stage` (`lean/Genson/CostVocab.lean:34-41`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Stage {
    Validation,
    KeyDiscovery,
    SummaryConstruction,
    Merge,
    Finalization,
    Normalization,
}

impl Stage {
    pub const ALL: [Stage; 6] = [
        Stage::Validation,
        Stage::KeyDiscovery,
        Stage::SummaryConstruction,
        Stage::Merge,
        Stage::Finalization,
        Stage::Normalization,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Stage::Validation => "validation",
            Stage::KeyDiscovery => "keyDiscovery",
            Stage::SummaryConstruction => "summaryConstruction",
            Stage::Merge => "merge",
            Stage::Finalization => "finalization",
            Stage::Normalization => "normalization",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Stage::Validation => "UTF-8 validation, JSON syntax validation, NDJSON splitting, and root wrapping.",
            Stage::KeyDiscovery => "Object key scanning, unescaping, interning, lookup/insert, and duplicate-key merge.",
            Stage::SummaryConstruction => "Scalar/numeric classification, singleton state construction, hash-consing, and row deduplication lookup.",
            Stage::Merge => "Scalar flag join, compound-tag order band merge, required intersection, property merge, list merge, absorbed skip, and binary reduction step.",
            Stage::Finalization => "Base schema emission, forced-map preprocessing, map/record classification, homogeneity check, record/field unification, scalar promotion, union reordering, and Avro fixup.",
            Stage::Normalization => "Row parsing, promoted scalar routing, absent-vs-null filling, scalar coercion, map encoding, and field pruning.",
        }
    }
}

/// Exact Rust mirror of `Genson.Cost.Op` (`lean/Genson/CostVocab.lean:44-90`).
/// 39 atomic, independently priceable operations across the 6 stages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Op {
    // Stage 1: Validation
    Utf8Check,
    JsonValidate,
    NdjsonSplit,
    WrapRoot,
    // Stage 2: Key Discovery
    ScanKey,
    UnescapeKey,
    InternKey,
    KeyLookup,
    KeyInsert,
    DupKeyMerge,
    // Stage 3: Summary Construction
    ClassifyScalar,
    ClassifyInt64VsFloat,
    InitEmpty,
    SingletonObj,
    SingletonArr,
    HashConsState,
    DedupRowLookup,
    // Stage 4: Merge
    MergeScalars,
    MergeCompoundOrder,
    MergeReqIntersect,
    MergeObjProps,
    MergeListItems,
    SkipAbsorbed,
    TreeMergeStep,
    // Stage 5: Finalization
    EmitBaseSchema,
    PreprocessForcedMaps,
    ClassifyMapVsRecord,
    CheckHomogeneity,
    UnifyRecords,
    UnifyFields,
    PromoteScalar,
    ReorderUnions,
    AvroEmptyFixup,
    // Stage 6: Normalization
    NormParseRow,
    NormRoutePromoted,
    NormFillAbsentVsNull,
    NormCoerceScalar,
    NormEncodeMap,
    NormPruneField,
}

impl Op {
    pub const ALL: [Op; 39] = [
        Op::Utf8Check,
        Op::JsonValidate,
        Op::NdjsonSplit,
        Op::WrapRoot,
        Op::ScanKey,
        Op::UnescapeKey,
        Op::InternKey,
        Op::KeyLookup,
        Op::KeyInsert,
        Op::DupKeyMerge,
        Op::ClassifyScalar,
        Op::ClassifyInt64VsFloat,
        Op::InitEmpty,
        Op::SingletonObj,
        Op::SingletonArr,
        Op::HashConsState,
        Op::DedupRowLookup,
        Op::MergeScalars,
        Op::MergeCompoundOrder,
        Op::MergeReqIntersect,
        Op::MergeObjProps,
        Op::MergeListItems,
        Op::SkipAbsorbed,
        Op::TreeMergeStep,
        Op::EmitBaseSchema,
        Op::PreprocessForcedMaps,
        Op::ClassifyMapVsRecord,
        Op::CheckHomogeneity,
        Op::UnifyRecords,
        Op::UnifyFields,
        Op::PromoteScalar,
        Op::ReorderUnions,
        Op::AvroEmptyFixup,
        Op::NormParseRow,
        Op::NormRoutePromoted,
        Op::NormFillAbsentVsNull,
        Op::NormCoerceScalar,
        Op::NormEncodeMap,
        Op::NormPruneField,
    ];

    pub fn stage(self) -> Stage {
        match self {
            Op::Utf8Check | Op::JsonValidate | Op::NdjsonSplit | Op::WrapRoot => Stage::Validation,
            Op::ScanKey
            | Op::UnescapeKey
            | Op::InternKey
            | Op::KeyLookup
            | Op::KeyInsert
            | Op::DupKeyMerge => Stage::KeyDiscovery,
            Op::ClassifyScalar
            | Op::ClassifyInt64VsFloat
            | Op::InitEmpty
            | Op::SingletonObj
            | Op::SingletonArr
            | Op::HashConsState
            | Op::DedupRowLookup => Stage::SummaryConstruction,
            Op::MergeScalars
            | Op::MergeCompoundOrder
            | Op::MergeReqIntersect
            | Op::MergeObjProps
            | Op::MergeListItems
            | Op::SkipAbsorbed
            | Op::TreeMergeStep => Stage::Merge,
            Op::EmitBaseSchema
            | Op::PreprocessForcedMaps
            | Op::ClassifyMapVsRecord
            | Op::CheckHomogeneity
            | Op::UnifyRecords
            | Op::UnifyFields
            | Op::PromoteScalar
            | Op::ReorderUnions
            | Op::AvroEmptyFixup => Stage::Finalization,
            Op::NormParseRow
            | Op::NormRoutePromoted
            | Op::NormFillAbsentVsNull
            | Op::NormCoerceScalar
            | Op::NormEncodeMap
            | Op::NormPruneField => Stage::Normalization,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Op::Utf8Check => "utf8Check",
            Op::JsonValidate => "jsonValidate",
            Op::NdjsonSplit => "ndjsonSplit",
            Op::WrapRoot => "wrapRoot",
            Op::ScanKey => "scanKey",
            Op::UnescapeKey => "unescapeKey",
            Op::InternKey => "internKey",
            Op::KeyLookup => "keyLookup",
            Op::KeyInsert => "keyInsert",
            Op::DupKeyMerge => "dupKeyMerge",
            Op::ClassifyScalar => "classifyScalar",
            Op::ClassifyInt64VsFloat => "classifyInt64VsFloat",
            Op::InitEmpty => "initEmpty",
            Op::SingletonObj => "singletonObj",
            Op::SingletonArr => "singletonArr",
            Op::HashConsState => "hashConsState",
            Op::DedupRowLookup => "dedupRowLookup",
            Op::MergeScalars => "mergeScalars",
            Op::MergeCompoundOrder => "mergeCompoundOrder",
            Op::MergeReqIntersect => "mergeReqIntersect",
            Op::MergeObjProps => "mergeObjProps",
            Op::MergeListItems => "mergeListItems",
            Op::SkipAbsorbed => "skipAbsorbed",
            Op::TreeMergeStep => "treeMergeStep",
            Op::EmitBaseSchema => "emitBaseSchema",
            Op::PreprocessForcedMaps => "preprocessForcedMaps",
            Op::ClassifyMapVsRecord => "classifyMapVsRecord",
            Op::CheckHomogeneity => "checkHomogeneity",
            Op::UnifyRecords => "unifyRecords",
            Op::UnifyFields => "unifyFields",
            Op::PromoteScalar => "promoteScalar",
            Op::ReorderUnions => "reorderUnions",
            Op::AvroEmptyFixup => "avroEmptyFixup",
            Op::NormParseRow => "normParseRow",
            Op::NormRoutePromoted => "normRoutePromoted",
            Op::NormFillAbsentVsNull => "normFillAbsentVsNull",
            Op::NormCoerceScalar => "normCoerceScalar",
            Op::NormEncodeMap => "normEncodeMap",
            Op::NormPruneField => "normPruneField",
        }
    }

    pub fn signature(self) -> (&'static str, &'static str) {
        match self {
            Op::Utf8Check => ("&[u8]", "Result<&str, Utf8Error>"),
            Op::JsonValidate => ("&str", "Result<(), JsonError>"),
            Op::NdjsonSplit => ("&str", "Iterator<&str>"),
            Op::WrapRoot => ("(&str, &str)", "Vec<u8>"),
            Op::ScanKey => ("&[u8]", "RawKeySlice"),
            Op::UnescapeKey => ("RawKeySlice", "String"),
            Op::InternKey => ("&str", "KeyId"),
            Op::KeyLookup => ("(&PropList, KeyId)", "Option<usize>"),
            Op::KeyInsert => ("(&mut PropList, KeyId, Summary)", "()"),
            Op::DupKeyMerge => ("(&mut Summary, Summary)", "()"),
            Op::ClassifyScalar => ("&JVal", "ScalarTag"),
            Op::ClassifyInt64VsFloat => ("RawNumSlice", "NumKind"),
            Op::InitEmpty => ("()", "Summary"),
            Op::SingletonObj => ("(PropList, SortedKeys)", "Summary"),
            Op::SingletonArr => ("Summary", "Summary"),
            Op::HashConsState => ("&Summary", "u64"),
            Op::DedupRowLookup => ("(&mut HashSet<Summary>, &Summary)", "bool"),
            Op::MergeScalars => ("(&Summary, &Summary)", "ScalarFlags"),
            Op::MergeCompoundOrder => ("(&[CompoundTag], &[CompoundTag])", "Vec<CompoundTag>"),
            Op::MergeReqIntersect => ("(&[String], &[String])", "Vec<String>"),
            Op::MergeObjProps => ("(&PropList, &PropList)", "PropList"),
            Op::MergeListItems => ("(&Summary, &Summary)", "Summary"),
            Op::SkipAbsorbed => ("(&Summary, &Summary)", "bool"),
            Op::TreeMergeStep => ("(Summary, Summary)", "Summary"),
            Op::EmitBaseSchema => ("&Summary", "JSchema"),
            Op::PreprocessForcedMaps => ("(&Config, &Summary)", "JSchema"),
            Op::ClassifyMapVsRecord => ("(&Config, &JSchema)", "ObjKind"),
            Op::CheckHomogeneity => ("&[(String, JSchema)]", "Option<JSchema>"),
            Op::UnifyRecords => ("(&Config, &[JSchema])", "Option<JSchema>"),
            Op::UnifyFields => ("(&Config, &str, &[JSchema])", "Option<JSchema>"),
            Op::PromoteScalar => ("(&str, &JSchema)", "Option<JSchema>"),
            Op::ReorderUnions => ("&mut JSchema", "()"),
            Op::AvroEmptyFixup => ("&mut JSchema", "()"),
            Op::NormParseRow => ("&str", "JVal"),
            Op::NormRoutePromoted => ("(&JSchema, &JVal)", "JVal"),
            Op::NormFillAbsentVsNull => ("(&JSchema, Option<&JVal>)", "JVal"),
            Op::NormCoerceScalar => ("(&NormCfg, &JSchema, &JVal)", "JVal"),
            Op::NormEncodeMap => ("(MapEncoding, &JVal)", "JVal"),
            Op::NormPruneField => ("(&Path, &JVal)", "Outcome"),
        }
    }

    pub fn invariant_ref(self) -> &'static str {
        match self {
            Op::Utf8Check | Op::JsonValidate | Op::NdjsonSplit | Op::WrapRoot => {
                "Pre-algebraic framing boundary; preserved verbatim before Summary.ofVal."
            }
            Op::ScanKey | Op::UnescapeKey | Op::InternKey => {
                "Key identity must preserve exact decoded UTF-8 string equality (Summary.WF)."
            }
            Op::KeyLookup | Op::KeyInsert | Op::DupKeyMerge => {
                "mergeKeys_assoc, mergeKeys_left_regular, PropList.merge_assoc; forbids dropping duplicate keys (ce_dup_keys)."
            }
            Op::ClassifyScalar | Op::ClassifyInt64VsFloat => {
                "NumKind.join_assoc/comm/idem; lb_must_keep_num_kind forbids collapsing int and float."
            }
            Op::InitEmpty => "Summary.combine_empty_left, Summary.combine_empty_right.",
            Op::SingletonObj | Op::SingletonArr => {
                "Summary.wf_ofVal_all; lb_must_keep_compound_order, lb_must_keep_req."
            }
            Op::HashConsState | Op::DedupRowLookup => {
                "Summary.fold_dedupBySummary_eq, tracedDedupReduce_merges_le; ce_drop_first_not_equal forbids drop-first."
            }
            Op::MergeScalars => "optNumJoin_assoc/comm/idem, Bool.or associativity.",
            Op::MergeCompoundOrder => {
                "mergeKeys_assoc, mergeKeys_idem, mergeKeys_left_regular, mergeKeys_not_comm (ce_absorb_not_assoc_schema_order)."
            }
            Op::MergeReqIntersect => {
                "SortedLT reqInter semilattice; ce_addBuilder_auto_non_assoc_and_unsound, ce_legacy_required_unsound_5d32c9ab."
            }
            Op::MergeObjProps => {
                "PropList.merge preserves first-seen key order and merges overlapping keys recursively."
            }
            Op::MergeListItems => "ArrOpt.combine is homomorphic over Summary.combine.",
            Op::SkipAbsorbed => {
                "Sound only when RHS is dominated by LHS (Summary.combine_idem, Summary.combine_left_regular)."
            }
            Op::TreeMergeStep => {
                "Summary.treeReduce_eq_fold, tracedTreeReduce_merges_eq (exact k - 1 merges)."
            }
            Op::EmitBaseSchema => {
                "toBaseSchema_fold_eq_shippedSeq (exact structural simulation of shippedSeqBuild)."
            }
            Op::PreprocessForcedMaps => {
                "early_map_commit_homogeneous_exact; ce_early_forced_map_diverges forbids premature commitment with noUnify/heterogeneous values."
            }
            Op::ClassifyMapVsRecord => {
                "Layer-2 only; lb_must_keep_obj_keys forbids committing during Layer-1 evidence collection."
            }
            Op::CheckHomogeneity => {
                "ce_unified_values_drops_null, ce_heuristic_map_drops_outer_null."
            }
            Op::UnifyRecords => {
                "ce_unify_record_pair_not_assoc_order, ce_legacy_required_unsound_5d32c9ab."
            }
            Op::UnifyFields | Op::PromoteScalar => {
                "ce_mixed_scalar_promo_not_idempotent; non-idempotent rewrite boundary."
            }
            Op::ReorderUnions => "Layer-2 rank-sorting preserving 2-element ['null', T].",
            Op::AvroEmptyFixup => "Post-finalization Avro target adaptation (out of JSON Schema Layer-1).",
            Op::NormParseRow
            | Op::NormRoutePromoted
            | Op::NormFillAbsentVsNull
            | Op::NormCoerceScalar
            | Op::NormEncodeMap
            | Op::NormPruneField => "ce_normalise_missing_record_vs_null; absence != null.",
        }
    }
}

/// Exact Rust mirror of `Genson.Cost.WorkMetrics` (`lean/Genson/CostVocab.lean:117-148`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkMetrics {
    pub docs: u64,
    pub non_empty_docs: u64,
    pub unique_row_summaries: u64,
    pub leaf_constructions: u64,
    pub tree_merges: u64,
    pub prop_lookups: u64,
    pub prop_inserts: u64,
    pub req_intersections: u64,
    pub num_widens: u64,
    pub list_merges: u64,
    pub map_candidates: u64,
    pub unifications: u64,
    pub scalar_promotions: u64,
    pub output_nodes: u64,
}

impl WorkMetrics {
    pub fn add(&self, other: &WorkMetrics) -> WorkMetrics {
        WorkMetrics {
            docs: self.docs + other.docs,
            non_empty_docs: self.non_empty_docs + other.non_empty_docs,
            unique_row_summaries: self.unique_row_summaries + other.unique_row_summaries,
            leaf_constructions: self.leaf_constructions + other.leaf_constructions,
            tree_merges: self.tree_merges + other.tree_merges,
            prop_lookups: self.prop_lookups + other.prop_lookups,
            prop_inserts: self.prop_inserts + other.prop_inserts,
            req_intersections: self.req_intersections + other.req_intersections,
            num_widens: self.num_widens + other.num_widens,
            list_merges: self.list_merges + other.list_merges,
            map_candidates: self.map_candidates + other.map_candidates,
            unifications: self.unifications + other.unifications,
            scalar_promotions: self.scalar_promotions + other.scalar_promotions,
            output_nodes: self.output_nodes + other.output_nodes,
        }
    }
}

/// Abstract additive cost model (`lean/Genson/CostVocab.lean:151-155`).
#[derive(Debug, Clone, Default)]
pub struct CostModel {
    pub weights: BTreeMap<Op, u64>,
}

impl CostModel {
    pub fn eval_cost(&self, ops: &[Op]) -> u64 {
        ops.iter()
            .map(|op| self.weights.get(op).copied().unwrap_or(0))
            .sum()
    }

    pub fn eval_counts(&self, counts: &BTreeMap<Op, u64>) -> u64 {
        counts
            .iter()
            .map(|(op, c)| self.weights.get(op).copied().unwrap_or(0) * c)
            .sum()
    }
}

/// Per-`Op` counter companion to `WorkMetrics`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct OpCounts {
    pub counts: BTreeMap<Op, u64>,
}

impl OpCounts {
    pub fn inc(&mut self, op: Op, n: u64) {
        if n > 0 {
            *self.counts.entry(op).or_insert(0) += n;
        }
    }

    pub fn merge(&mut self, other: &OpCounts) {
        for (op, n) in &other.counts {
            *self.counts.entry(*op).or_insert(0) += n;
        }
    }

    pub fn by_name(&self) -> BTreeMap<String, u64> {
        self.counts
            .iter()
            .map(|(k, v)| (k.name().to_string(), *v))
            .collect()
    }
}

/// Typed interface for a separate cost-model investigator to plug in alternative
/// implementations while preserving exact `Summary` semantics and per-stage accounting.
pub trait TracedSummaryEngine {
    fn validate_and_parse(&self, raw: &str, ops: &mut OpCounts) -> Result<JVal, String>;
    fn build_leaf(&self, val: &JVal, ops: &mut OpCounts) -> (Summary, WorkMetrics);
    fn combine_traced(&self, a: &Summary, b: &Summary, ops: &mut OpCounts) -> (Summary, WorkMetrics);
    fn reduce_tree_traced(&self, tree: &BinTree<JVal>, ops: &mut OpCounts) -> (Summary, WorkMetrics);
    fn dedup_first_traced(&self, docs: &[JVal], ops: &mut OpCounts) -> (Summary, WorkMetrics);
    fn finalize_traced(&self, cfg: &Config, s: &Summary, ops: &mut OpCounts) -> (JSchema, WorkMetrics);
}

#[derive(Debug, Default, Clone, Copy)]
pub struct ReferenceTracedEngine;

impl ReferenceTracedEngine {
    fn count_val_ops(val: &JVal, ops: &mut OpCounts) {
        match val {
            JVal::Null | JVal::Bool(_) | JVal::Str(_) => ops.inc(Op::ClassifyScalar, 1),
            JVal::Int(_) | JVal::Float(_) => {
                ops.inc(Op::ClassifyScalar, 1);
                ops.inc(Op::ClassifyInt64VsFloat, 1);
            }
            JVal::Arr(items) => {
                ops.inc(Op::SingletonArr, 1);
                for it in items {
                    Self::count_val_ops(it, ops);
                }
            }
            JVal::Obj(fields) => {
                ops.inc(Op::SingletonObj, 1);
                let mut seen = std::collections::HashSet::with_capacity(fields.len());
                for (k, v) in fields {
                    ops.inc(Op::ScanKey, 1);
                    if seen.insert(k.as_str()) {
                        ops.inc(Op::KeyInsert, 1);
                    } else {
                        ops.inc(Op::KeyLookup, 1);
                        ops.inc(Op::DupKeyMerge, 1);
                    }
                    Self::count_val_ops(v, ops);
                }
            }
        }
    }
}

impl TracedSummaryEngine for ReferenceTracedEngine {
    fn validate_and_parse(&self, raw: &str, ops: &mut OpCounts) -> Result<JVal, String> {
        ops.inc(Op::Utf8Check, 1);
        ops.inc(Op::JsonValidate, 1);
        crate::model::parse_jval(raw)
    }

    fn build_leaf(&self, val: &JVal, ops: &mut OpCounts) -> (Summary, WorkMetrics) {
        Self::count_val_ops(val, ops);
        ops.inc(Op::HashConsState, 1);
        (
            Summary::of_val(val),
            WorkMetrics {
                docs: 1,
                non_empty_docs: 1,
                leaf_constructions: 1,
                ..Default::default()
            },
        )
    }

    fn combine_traced(
        &self,
        a: &Summary,
        b: &Summary,
        ops: &mut OpCounts,
    ) -> (Summary, WorkMetrics) {
        let mut metrics = WorkMetrics {
            tree_merges: 1,
            ..Default::default()
        };
        ops.inc(Op::TreeMergeStep, 1);
        ops.inc(Op::MergeScalars, 1);
        ops.inc(Op::MergeCompoundOrder, 1);

        if let (Some(ka), Some(kb)) = (a.seen_num, b.seen_num) {
            if ka != kb {
                metrics.num_widens = 1;
            }
        }
        if a.arr.is_some() && b.arr.is_some() {
            metrics.list_merges = 1;
            ops.inc(Op::MergeListItems, 1);
        }
        if let (Some((p1, _)), Some((p2, _))) = (&a.obj, &b.obj) {
            ops.inc(Op::MergeObjProps, 1);
            ops.inc(Op::MergeReqIntersect, 1);
            metrics.req_intersections = 1;
            let keys1: std::collections::HashSet<&str> = p1.iter().map(|(k, _)| k.as_str()).collect();
            metrics.prop_lookups = p2.len() as u64;
            let inserts = p2.iter().filter(|(k, _)| !keys1.contains(k.as_str())).count() as u64;
            metrics.prop_inserts = inserts;
            ops.inc(Op::KeyLookup, metrics.prop_lookups);
            ops.inc(Op::KeyInsert, inserts);
        }

        if a == b {
            ops.inc(Op::SkipAbsorbed, 1);
        }

        (Summary::combine(a, b), metrics)
    }

    fn reduce_tree_traced(&self, tree: &BinTree<JVal>, ops: &mut OpCounts) -> (Summary, WorkMetrics) {
        match tree {
            BinTree::Empty => {
                ops.inc(Op::InitEmpty, 1);
                (Summary::empty(), WorkMetrics::default())
            }
            BinTree::Leaf(v) => self.build_leaf(v, ops),
            BinTree::Node(l, r) => {
                let (sl, ml) = self.reduce_tree_traced(l, ops);
                let (sr, mr) = self.reduce_tree_traced(r, ops);
                let (s, mm) = self.combine_traced(&sl, &sr, ops);
                (s, ml.add(&mr).add(&mm))
            }
        }
    }

    fn dedup_first_traced(&self, docs: &[JVal], ops: &mut OpCounts) -> (Summary, WorkMetrics) {
        let mut seen: std::collections::HashMap<u64, Vec<Summary>> = std::collections::HashMap::new();
        let mut unique: Vec<Summary> = Vec::new();
        let mut leaf_metrics = WorkMetrics::default();
        for doc in docs {
            let (s, m) = self.build_leaf(doc, ops);
            leaf_metrics = leaf_metrics.add(&m);
            ops.inc(Op::DedupRowLookup, 1);
            let h = s.hash64();
            let bucket = seen.entry(h).or_default();
            if !bucket.iter().any(|existing| existing == &s) {
                bucket.push(s.clone());
                unique.push(s);
            }
        }
        let (acc, mut merge_metrics) = if unique.is_empty() {
            ops.inc(Op::InitEmpty, 1);
            (Summary::empty(), WorkMetrics::default())
        } else {
            let mut it = unique.iter();
            let mut cur = it.next().unwrap().clone();
            let mut mm = WorkMetrics::default();
            for next in it {
                let (c, m) = self.combine_traced(&cur, next, ops);
                cur = c;
                mm = mm.add(&m);
            }
            (cur, mm)
        };
        merge_metrics.docs = docs.len() as u64;
        merge_metrics.non_empty_docs = leaf_metrics.non_empty_docs;
        merge_metrics.leaf_constructions = leaf_metrics.leaf_constructions;
        merge_metrics.unique_row_summaries = unique.len() as u64;
        (acc, merge_metrics)
    }

    fn finalize_traced(
        &self,
        cfg: &Config,
        s: &Summary,
        ops: &mut OpCounts,
    ) -> (JSchema, WorkMetrics) {
        ops.inc(Op::EmitBaseSchema, 1);
        let base = s.to_base_schema();
        if !cfg.force_field_types.is_empty() {
            ops.inc(Op::PreprocessForcedMaps, 1);
        }
        ops.inc(Op::ClassifyMapVsRecord, 1);
        ops.inc(Op::ReorderUnions, 1);
        let out = crate::model::finalize_shipped(cfg, &base);
        let out_nodes = out.node_count() as u64;
        (
            out,
            WorkMetrics {
                output_nodes: out_nodes,
                ..Default::default()
            },
        )
    }
}

/// Emit structured JSON for `research/OP-VOCABULARY.json`.
pub fn op_vocabulary_json() -> Value {
    let stages: Vec<Value> = Stage::ALL
        .iter()
        .map(|st| {
            let stage_ops: Vec<&str> = Op::ALL
                .iter()
                .filter(|op| op.stage() == *st)
                .map(|op| op.name())
                .collect();
            json!({
                "stage": st.name(),
                "description": st.description(),
                "ops": stage_ops,
            })
        })
        .collect();

    let ops: Vec<Value> = Op::ALL
        .iter()
        .map(|op| {
            let (input, output) = op.signature();
            json!({
                "op": op.name(),
                "stage": op.stage().name(),
                "input_type": input,
                "output_type": output,
                "invariant_and_counterexample_ref": op.invariant_ref(),
            })
        })
        .collect();

    json!({
        "schema_version": 1,
        "baselines": {
            "master": "7b97888a734f96d6ccd568a9b6c2d59821e59be3",
            "perf_archaeology": "5d32c9ab970462992be551eefe953068c4bda643"
        },
        "lean_source": "lean/Genson/CostVocab.lean",
        "rust_source": "research/semantics_check/src/cost_vocab.rs",
        "work_metrics_fields": [
            "docs",
            "non_empty_docs",
            "unique_row_summaries",
            "leaf_constructions",
            "tree_merges",
            "prop_lookups",
            "prop_inserts",
            "req_intersections",
            "num_widens",
            "list_merges",
            "map_candidates",
            "unifications",
            "scalar_promotions",
            "output_nodes"
        ],
        "proved_cost_identities": [
            "Genson.Cost.evalCost_additive",
            "Genson.Cost.tracedCombine_result_eq",
            "Genson.Cost.tracedTreeReduce_result_eq",
            "Genson.Cost.tracedTreeReduce_merges_eq",
            "Genson.Cost.tracedDedupReduce_result_eq",
            "Genson.Cost.tracedDedupReduce_merges_le"
        ],
        "stages": stages,
        "operations": ops,
        "stage_count": stages.len(),
        "op_count": ops.len()
    })
}
