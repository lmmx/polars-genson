use crate::cost_vocab::{Op, OpCounts, ReferenceTracedEngine, TracedSummaryEngine, WorkMetrics};
use crate::model::{
    accepts_base, balanced_tree, chunked_tree, infer_with_raw_config, left_fold_tree,
    normalize_schema_kw_order, right_fold_tree, shipped_seq_base_schema_from_strs, BinTree,
    Config, ForceKind, JVal, Summary,
};
use genson_core::parquet::read_string_column;
use genson_core::SchemaInferenceConfig;
use serde::Serialize;
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Debug, Clone, Serialize)]
pub struct PartitionCensus {
    pub partition: &'static str,
    pub base_schema_eq_left_fold: bool,
    pub metrics: WorkMetrics,
    pub op_counts: BTreeMap<String, u64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Layer2ConfigCheck {
    pub config_name: String,
    pub seq_ok: bool,
    pub par_ok: bool,
    pub seq_bytes: usize,
    pub par_bytes: usize,
    pub summary_fin_bytes: usize,
    pub par_eq_seq_exact: bool,
    pub par_eq_seq_kw_norm: bool,
    pub summary_fin_eq_seq_exact: bool,
    pub summary_fin_eq_seq_kw_norm: bool,
    pub note: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct DatasetReport {
    pub id: String,
    pub path: String,
    pub source_kind: &'static str,
    pub rows: usize,
    pub unique_row_summaries: usize,
    pub dedup_ratio: f64,
    pub total_input_bytes: usize,
    pub base_schema_bytes: usize,
    pub base_schema_nodes: usize,
    pub all_6_partitions_byte_identical: bool,
    pub summary_eq_shipped_seq_builder_exact: bool,
    pub all_rows_accepted_by_base_schema: bool,
    pub rejected_rows: usize,
    pub partitions: Vec<PartitionCensus>,
    pub layer2_checks: Vec<Layer2ConfigCheck>,
    pub error: Option<String>,
}

struct DatasetSpec {
    id: &'static str,
    path: &'static str,
    kind: SourceKind,
    is_claims: bool,
    is_labels: bool,
}

enum SourceKind {
    Parquet(&'static str),
    SingleJson,
    Jsonl,
}

fn dataset_specs() -> Vec<DatasetSpec> {
    vec![
        DatasetSpec {
            id: "claims_parquet",
            path: "../../bench/data/claims.parquet",
            kind: SourceKind::Parquet("claims"),
            is_claims: true,
            is_labels: false,
        },
        DatasetSpec {
            id: "labels_parquet",
            path: "../../bench/data/labels.parquet",
            kind: SourceKind::Parquet("labels"),
            is_claims: false,
            is_labels: true,
        },
        DatasetSpec {
            id: "claims_fixture_json",
            path: "../../genson-cli/tests/data/claims_fixture.json",
            kind: SourceKind::SingleJson,
            is_claims: true,
            is_labels: false,
        },
        DatasetSpec {
            id: "claims_fixture_x4_jsonl",
            path: "../../genson-cli/tests/data/claims_fixture_x4.jsonl",
            kind: SourceKind::Jsonl,
            is_claims: true,
            is_labels: false,
        },
        DatasetSpec {
            id: "prune_sensors_jsonl",
            path: "../../genson-cli/tests/data/prune_sensors.jsonl",
            kind: SourceKind::Jsonl,
            is_claims: false,
            is_labels: false,
        },
        DatasetSpec {
            id: "chunk_ddminv2_reduced_jsonl",
            path: "../../genson-cli/tests/data/claims/chunk_0-00024-of-00546_ddminv2_REDUCED.jsonl",
            kind: SourceKind::Jsonl,
            is_claims: true,
            is_labels: false,
        },
        DatasetSpec {
            id: "chunk_x750_t30_rewritten_jsonl",
            path: "../../genson-cli/tests/data/claims/chunk_0-00024-of-00546_x750_t30_REDUCED_REWRITTEN.jsonl",
            kind: SourceKind::Jsonl,
            is_claims: true,
            is_labels: false,
        },
        DatasetSpec {
            id: "x1818_L12_jsonl",
            path: "../../genson-cli/tests/data/claims/x1818_L12.jsonl",
            kind: SourceKind::Jsonl,
            is_claims: true,
            is_labels: false,
        },
    ]
}

fn load_docs(spec: &DatasetSpec) -> Result<Vec<String>, String> {
    match spec.kind {
        SourceKind::Parquet(col) => read_string_column(spec.path, col),
        SourceKind::SingleJson => {
            let s = std::fs::read_to_string(spec.path)
                .map_err(|e| format!("read {}: {}", spec.path, e))?;
            Ok(vec![s])
        }
        SourceKind::Jsonl => {
            let s = std::fs::read_to_string(spec.path)
                .map_err(|e| format!("read {}: {}", spec.path, e))?;
            Ok(s.lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .map(str::to_string)
                .collect())
        }
    }
}

/// Iterative post-order reduction over `BinTree<JVal>` to prevent stack overflow on large corpora
/// while producing the exact same `Summary`, `WorkMetrics`, and `OpCounts` as recursive reduction.
fn reduce_tree_iterative(
    engine: &ReferenceTracedEngine,
    tree: &BinTree<JVal>,
    ops: &mut OpCounts,
) -> (Summary, WorkMetrics) {
    enum Frame<'a> {
        Enter(&'a BinTree<JVal>),
        Combine,
    }
    let mut stack = vec![Frame::Enter(tree)];
    let mut values: Vec<(Summary, WorkMetrics)> = Vec::new();
    while let Some(frame) = stack.pop() {
        match frame {
            Frame::Enter(BinTree::Empty) => {
                ops.inc(Op::InitEmpty, 1);
                values.push((Summary::empty(), WorkMetrics::default()));
            }
            Frame::Enter(BinTree::Leaf(v)) => {
                values.push(engine.build_leaf(v, ops));
            }
            Frame::Enter(BinTree::Node(l, r)) => {
                stack.push(Frame::Combine);
                stack.push(Frame::Enter(r));
                stack.push(Frame::Enter(l));
            }
            Frame::Combine => {
                let (sr, mr) = values.pop().unwrap();
                let (sl, ml) = values.pop().unwrap();
                let (s, mm) = engine.combine_traced(&sl, &sr, ops);
                values.push((s, ml.add(&mr).add(&mm)));
            }
        }
    }
    values.pop().unwrap()
}

/// Iterative `left_fold`, `right_fold`, `balanced`, `chunk_4`, `chunk_7` index trees.
fn eval_left_fold_iter(
    engine: &ReferenceTracedEngine,
    docs: &[JVal],
    ops: &mut OpCounts,
) -> (Summary, WorkMetrics) {
    if docs.is_empty() {
        ops.inc(Op::InitEmpty, 1);
        return (Summary::empty(), WorkMetrics::default());
    }
    let (mut acc, mut metrics) = engine.build_leaf(&docs[0], ops);
    for d in &docs[1..] {
        let (sd, md) = engine.build_leaf(d, ops);
        let (c, mm) = engine.combine_traced(&acc, &sd, ops);
        acc = c;
        metrics = metrics.add(&md).add(&mm);
    }
    (acc, metrics)
}

fn eval_right_fold_iter(
    engine: &ReferenceTracedEngine,
    docs: &[JVal],
    ops: &mut OpCounts,
) -> (Summary, WorkMetrics) {
    if docs.is_empty() {
        ops.inc(Op::InitEmpty, 1);
        return (Summary::empty(), WorkMetrics::default());
    }
    let last = docs.len() - 1;
    let (mut acc, mut metrics) = engine.build_leaf(&docs[last], ops);
    for d in docs[..last].iter().rev() {
        let (sd, md) = engine.build_leaf(d, ops);
        let (c, mm) = engine.combine_traced(&sd, &acc, ops);
        acc = c;
        metrics = metrics.add(&md).add(&mm);
    }
    (acc, metrics)
}

fn eval_chunked_iter(
    engine: &ReferenceTracedEngine,
    docs: &[JVal],
    chunk_size: usize,
    ops: &mut OpCounts,
) -> (Summary, WorkMetrics) {
    if docs.is_empty() {
        ops.inc(Op::InitEmpty, 1);
        return (Summary::empty(), WorkMetrics::default());
    }
    let mut chunks = docs.chunks(chunk_size);
    let (mut acc, mut metrics) = eval_left_fold_iter(engine, chunks.next().unwrap(), ops);
    for ch in chunks {
        let (sc, mc) = eval_left_fold_iter(engine, ch, ops);
        let (c, mm) = engine.combine_traced(&acc, &sc, ops);
        acc = c;
        metrics = metrics.add(&mc).add(&mm);
    }
    (acc, metrics)
}

fn wikidata_claims_config() -> Config {
    Config {
        map_threshold: 0,
        unify_maps: true,
        force_field_types: vec![("mainsnak".to_string(), ForceKind::Record)],
        force_scalar_promotion: vec![
            "mainsnak".to_string(),
            "datavalue".to_string(),
            "precision".to_string(),
            "latitude".to_string(),
            "longitude".to_string(),
        ],
        no_unify: vec!["qualifiers".to_string()],
        ..Default::default()
    }
}

fn wikidata_claims_raw_config() -> SchemaInferenceConfig {
    let mut force_field_types = HashMap::new();
    force_field_types.insert("mainsnak".to_string(), "record".to_string());
    let force_scalar_promotion: HashSet<String> = [
        "mainsnak",
        "datavalue",
        "precision",
        "latitude",
        "longitude",
    ]
    .into_iter()
    .map(str::to_string)
    .collect();
    let no_unify: HashSet<String> = ["qualifiers"].into_iter().map(str::to_string).collect();
    SchemaInferenceConfig {
        ignore_outer_array: false,
        delimiter: None,
        schema_uri: None,
        map_threshold: 0,
        unify_maps: true,
        force_field_types,
        force_scalar_promotion,
        no_unify,
        ..Default::default()
    }
}

fn wikidata_labels_raw_config() -> SchemaInferenceConfig {
    SchemaInferenceConfig {
        ignore_outer_array: false,
        delimiter: None,
        schema_uri: None,
        wrap_root: Some("labels".to_string()),
        ..Default::default()
    }
}

fn first_diff_offset(a: &str, b: &str) -> String {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    let lim = ab.len().min(bb.len());
    let mut pos = 0;
    while pos < lim && ab[pos] == bb[pos] {
        pos += 1;
    }
    let start = pos.saturating_sub(24);
    let aend = (pos + 40).min(a.len());
    let bend = (pos + 40).min(b.len());
    let sa = &a[a.floor_char_boundary(start)..a.ceil_char_boundary(aend)];
    let sb = &b[b.floor_char_boundary(start)..b.ceil_char_boundary(bend)];
    format!("first diff @byte {}: a=`{}` vs b=`{}`", pos, sa, sb)
}

fn check_layer2(
    config_name: &str,
    doc_refs: &[&str],
    summary_base: &Summary,
    twin_cfg: Option<&Config>,
    raw_cfg: SchemaInferenceConfig,
    summary_override_base: Option<&Summary>,
) -> Layer2ConfigCheck {
    let seq_res = infer_with_raw_config(doc_refs, raw_cfg.clone(), "0");
    let par_res = infer_with_raw_config(doc_refs, raw_cfg, "1");
    let (seq_ok, seq_s) = match seq_res {
        Ok(s) => (true, s),
        Err(e) => (false, e),
    };
    let (par_ok, par_s) = match par_res {
        Ok(s) => (true, s),
        Err(e) => (false, e),
    };

    let sum_s = if let Some(cfg) = twin_cfg {
        let b = summary_override_base.unwrap_or(summary_base);
        b.finalize(cfg).to_json_string()
    } else {
        summary_base.to_base_schema().to_json_string()
    };

    let par_eq_seq_exact = seq_ok && par_ok && seq_s == par_s;
    let par_eq_seq_kw_norm = seq_ok
        && par_ok
        && normalize_schema_kw_order(&seq_s) == normalize_schema_kw_order(&par_s);
    let sum_eq_exact = seq_ok && twin_cfg.is_some() && sum_s == seq_s;
    let sum_eq_kw_norm = seq_ok
        && twin_cfg.is_some()
        && normalize_schema_kw_order(&sum_s) == normalize_schema_kw_order(&seq_s);

    let mut notes = Vec::new();
    if !seq_ok {
        notes.push(format!("seq_err={}", seq_s));
    }
    if !par_ok {
        notes.push(format!("par_err={}", par_s));
    }
    if seq_ok && par_ok && !par_eq_seq_exact {
        if par_eq_seq_kw_norm {
            notes.push("par_vs_seq: kw_order_only (CE1)".to_string());
        } else {
            notes.push(format!(
                "par_vs_seq: {}",
                first_diff_offset(
                    &normalize_schema_kw_order(&seq_s),
                    &normalize_schema_kw_order(&par_s)
                )
            ));
        }
    }
    if seq_ok && twin_cfg.is_some() && !sum_eq_exact {
        if sum_eq_kw_norm {
            notes.push("twin_vs_seq: kw_order_only (CE1)".to_string());
        } else {
            notes.push(format!(
                "twin_vs_seq: {}",
                first_diff_offset(
                    &normalize_schema_kw_order(&sum_s),
                    &normalize_schema_kw_order(&seq_s)
                )
            ));
        }
    }

    Layer2ConfigCheck {
        config_name: config_name.to_string(),
        seq_ok,
        par_ok,
        seq_bytes: if seq_ok { seq_s.len() } else { 0 },
        par_bytes: if par_ok { par_s.len() } else { 0 },
        summary_fin_bytes: if twin_cfg.is_some() { sum_s.len() } else { 0 },
        par_eq_seq_exact,
        par_eq_seq_kw_norm,
        summary_fin_eq_seq_exact: sum_eq_exact,
        summary_fin_eq_seq_kw_norm: sum_eq_kw_norm,
        note: if notes.is_empty() {
            "exact match".to_string()
        } else {
            notes.join("; ")
        },
    }
}

pub fn run_heldout_suite() -> Vec<DatasetReport> {
    let engine = ReferenceTracedEngine;
    let mut reports = Vec::new();

    for spec in dataset_specs() {
        let source_kind = match spec.kind {
            SourceKind::Parquet(_) => "parquet",
            SourceKind::SingleJson => "json",
            SourceKind::Jsonl => "jsonl",
        };
        let raw_docs = match load_docs(&spec) {
            Ok(d) => d,
            Err(e) => {
                reports.push(DatasetReport {
                    id: spec.id.to_string(),
                    path: spec.path.to_string(),
                    source_kind,
                    rows: 0,
                    unique_row_summaries: 0,
                    dedup_ratio: 0.0,
                    total_input_bytes: 0,
                    base_schema_bytes: 0,
                    base_schema_nodes: 0,
                    all_6_partitions_byte_identical: false,
                    summary_eq_shipped_seq_builder_exact: false,
                    all_rows_accepted_by_base_schema: false,
                    rejected_rows: 0,
                    partitions: vec![],
                    layer2_checks: vec![],
                    error: Some(e),
                });
                continue;
            }
        };

        let total_input_bytes: usize = raw_docs.iter().map(|s| s.len()).sum();
        let mut parse_ops = OpCounts::default();
        let mut parsed_docs = Vec::with_capacity(raw_docs.len());
        let mut parse_err = None;
        for (i, r) in raw_docs.iter().enumerate() {
            match engine.validate_and_parse(r, &mut parse_ops) {
                Ok(v) => parsed_docs.push(v),
                Err(e) => {
                    parse_err = Some(format!("row {}: {}", i, e));
                    break;
                }
            }
        }
        if let Some(e) = parse_err {
            reports.push(DatasetReport {
                id: spec.id.to_string(),
                path: spec.path.to_string(),
                source_kind,
                rows: raw_docs.len(),
                unique_row_summaries: 0,
                dedup_ratio: 0.0,
                total_input_bytes,
                base_schema_bytes: 0,
                base_schema_nodes: 0,
                all_6_partitions_byte_identical: false,
                summary_eq_shipped_seq_builder_exact: false,
                all_rows_accepted_by_base_schema: false,
                rejected_rows: 0,
                partitions: vec![],
                layer2_checks: vec![],
                error: Some(e),
            });
            continue;
        }

        // Evaluate 5 partition shapes + dedup_first
        let mut ops_lf = parse_ops.clone();
        let (s_lf, m_lf) = eval_left_fold_iter(&engine, &parsed_docs, &mut ops_lf);
        let base_lf_ast = s_lf.to_base_schema();
        let base_lf = base_lf_ast.to_json_string();

        let mut ops_rf = parse_ops.clone();
        let (s_rf, m_rf) = eval_right_fold_iter(&engine, &parsed_docs, &mut ops_rf);
        let base_rf = s_rf.to_base_schema().to_json_string();

        let mut ops_bal = parse_ops.clone();
        let bal_tree = balanced_tree(&parsed_docs);
        let (s_bal, m_bal) = reduce_tree_iterative(&engine, &bal_tree, &mut ops_bal);
        let base_bal = s_bal.to_base_schema().to_json_string();

        let mut ops_c4 = parse_ops.clone();
        let (s_c4, m_c4) = eval_chunked_iter(&engine, &parsed_docs, 4, &mut ops_c4);
        let base_c4 = s_c4.to_base_schema().to_json_string();

        let mut ops_c7 = parse_ops.clone();
        let (s_c7, m_c7) = eval_chunked_iter(&engine, &parsed_docs, 7, &mut ops_c7);
        let base_c7 = s_c7.to_base_schema().to_json_string();

        let mut ops_dedup = parse_ops.clone();
        let (s_dedup, m_dedup) = engine.dedup_first_traced(&parsed_docs, &mut ops_dedup);
        let base_dedup = s_dedup.to_base_schema().to_json_string();

        // Sanity-check small trees use exact helper imports too
        let _ = (&left_fold_tree::<JVal>, &right_fold_tree::<JVal>, &chunked_tree::<JVal>);

        let mut fin_ops = OpCounts::default();
        let (_, m_fin) = engine.finalize_traced(&Config::default(), &s_lf, &mut fin_ops);
        let mut m_lf_full = m_lf;
        m_lf_full.output_nodes = m_fin.output_nodes;
        let mut m_bal_full = m_bal;
        m_bal_full.output_nodes = m_fin.output_nodes;
        let mut m_dedup_full = m_dedup;
        m_dedup_full.output_nodes = m_fin.output_nodes;

        let unique_rows = m_dedup_full.unique_row_summaries as usize;
        let dedup_ratio = if parsed_docs.is_empty() {
            0.0
        } else {
            unique_rows as f64 / parsed_docs.len() as f64
        };

        let partitions = vec![
            PartitionCensus {
                partition: "left_fold",
                base_schema_eq_left_fold: true,
                metrics: m_lf_full,
                op_counts: ops_lf.by_name(),
            },
            PartitionCensus {
                partition: "right_fold",
                base_schema_eq_left_fold: base_rf == base_lf,
                metrics: m_rf,
                op_counts: ops_rf.by_name(),
            },
            PartitionCensus {
                partition: "balanced_tree",
                base_schema_eq_left_fold: base_bal == base_lf,
                metrics: m_bal_full,
                op_counts: ops_bal.by_name(),
            },
            PartitionCensus {
                partition: "chunk_4",
                base_schema_eq_left_fold: base_c4 == base_lf,
                metrics: m_c4,
                op_counts: ops_c4.by_name(),
            },
            PartitionCensus {
                partition: "chunk_7",
                base_schema_eq_left_fold: base_c7 == base_lf,
                metrics: m_c7,
                op_counts: ops_c7.by_name(),
            },
            PartitionCensus {
                partition: "dedup_first",
                base_schema_eq_left_fold: base_dedup == base_lf,
                metrics: m_dedup_full,
                op_counts: ops_dedup.by_name(),
            },
        ];

        let all_6_ok = partitions.iter().all(|p| p.base_schema_eq_left_fold);

        let doc_refs: Vec<&str> = raw_docs.iter().map(String::as_str).collect();
        let shipped_seq = shipped_seq_base_schema_from_strs(&doc_refs);
        let eq_shipped = shipped_seq == base_lf;

        let rejected_rows = parsed_docs
            .iter()
            .filter(|d| !accepts_base(&base_lf_ast, d))
            .count();

        // Layer-2 checks via live infer_json_schema_from_strings
        let mut layer2_checks = Vec::new();
        layer2_checks.push(check_layer2(
            "default",
            &doc_refs,
            &s_lf,
            Some(&Config::default()),
            Config::default().to_genson_core(),
            None,
        ));
        if spec.is_claims {
            layer2_checks.push(check_layer2(
                "wikidata_claims",
                &doc_refs,
                &s_lf,
                Some(&wikidata_claims_config()),
                wikidata_claims_raw_config(),
                None,
            ));
        }
        if spec.is_labels {
            let wrapped_docs: Vec<JVal> = parsed_docs
                .iter()
                .map(|d| JVal::Obj(vec![("labels".to_string(), d.clone())]))
                .collect();
            let wrapped_summary = Summary::fold(&wrapped_docs);
            layer2_checks.push(check_layer2(
                "wikidata_labels",
                &doc_refs,
                &s_lf,
                Some(&Config::default()),
                wikidata_labels_raw_config(),
                Some(&wrapped_summary),
            ));
        }

        reports.push(DatasetReport {
            id: spec.id.to_string(),
            path: spec.path.to_string(),
            source_kind,
            rows: parsed_docs.len(),
            unique_row_summaries: unique_rows,
            dedup_ratio,
            total_input_bytes,
            base_schema_bytes: base_lf.len(),
            base_schema_nodes: base_lf_ast.node_count(),
            all_6_partitions_byte_identical: all_6_ok,
            summary_eq_shipped_seq_builder_exact: eq_shipped,
            all_rows_accepted_by_base_schema: rejected_rows == 0,
            rejected_rows,
            partitions,
            layer2_checks,
            error: None,
        });
    }

    reports
}
