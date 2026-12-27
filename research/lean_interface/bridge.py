#!/usr/bin/env python3
"""
bridge.py — Integrate exact Lean 4 OP-VOCABULARY (69993b0) and Genson.CostInterface
with frozen Stage 2 v2.1.0-cfar empirical measurements.

Reads (read-only):
  - git show 69993b0e5fd0709099bc516da7bea94d6b5db0e0:research/OP-VOCABULARY.json
  - research/interface/frozen_physics.json
  - research/interface/results/core_audit.json
  - research/interface/results/cal_results.json
  - research/interface/results/val_results.json
  - research/interface/results/stage_attribution.tsv
  - research/interface/results/purge_delta.tsv
  - research/interface/results/validation_audit.json
  - research/lean_interface/results/lean_axioms_check.txt

Writes:
  - research/lean_interface/results/op_stage_bridge.{json,tsv}
  - research/lean_interface/results/work_metrics_predictiveness.{json,tsv}
  - research/lean_interface/results/candidate_mechanisms.{json,tsv}
"""

from __future__ import annotations

import csv
import json
import subprocess
from collections import defaultdict
from pathlib import Path
from typing import Any

LEAN_COMMIT = "69993b0e5fd0709099bc516da7bea94d6b5db0e0"
BASE_COMMIT = "7b97888a734f96d6ccd568a9b6c2d59821e59be3"

REPO_ROOT = Path(__file__).resolve().parents[2]
IFACE_DIR = REPO_ROOT / "research" / "interface"
IFACE_RESULTS = IFACE_DIR / "results"
OUT_DIR = Path(__file__).resolve().parent / "results"


def load_op_vocab() -> dict[str, Any]:
    raw = subprocess.check_output(
        ["git", "show", f"{LEAN_COMMIT}:research/OP-VOCABULARY.json"],
        cwd=REPO_ROOT,
        text=True,
    )
    return json.loads(raw)


def load_tsv(path: Path) -> list[dict[str, str]]:
    with path.open(newline="") as f:
        return list(csv.DictReader(f, delimiter="\t"))


def write_tsv(path: Path, rows: list[dict[str, Any]], fieldnames: list[str]) -> None:
    with path.open("w", newline="") as f:
        w = csv.DictWriter(f, fieldnames=fieldnames, delimiter="\t", lineterminator="\n")
        w.writeheader()
        for r in rows:
            w.writerow({k: r.get(k, "") for k in fieldnames})


def load_verified_axioms(path: Path) -> dict[str, list[str]]:
    axioms: dict[str, list[str]] = {}
    if not path.exists():
        return axioms
    for line in path.read_text().splitlines():
        line = line.strip()
        if line.startswith("'") and "' does not depend on any axioms" in line:
            name = line.split("'")[1]
            axioms[name] = []
        elif line.startswith("'") and "' depends on axioms:" in line:
            name = line.split("'")[1]
            rhs = line.split("depends on axioms:", 1)[1].strip().strip("[]")
            axioms[name] = [a.strip() for a in rhs.split(",") if a.strip()]
    return axioms


def aggregate_stage_stats(stage_rows: list[dict[str, str]]) -> dict[str, dict[str, Any]]:
    by_wk_total: dict[str, float] = defaultdict(float)
    by_wk_stage: dict[tuple[str, str], dict[str, float]] = {}
    for r in stage_rows:
        wk = r["workload"]
        st = r["stage"]
        span = float(r["span_4t_ms"])
        by_wk_total[wk] += span
        by_wk_stage[(wk, st)] = {
            "span_4t_ms": span,
            "imbalance": float(r["imbalance"]),
            "allocs": float(r["allocs"]),
            "alloc_MB": float(r["alloc_MB"]),
            "peak_MB": float(r["peak_MB"]),
            "alloc_ratio": float(r["alloc_ratio"]),
            "parallel": 1.0 if r["mode"] == "parallel" else 0.0,
        }

    out: dict[str, dict[str, Any]] = {}
    for (wk, st), d in by_wk_stage.items():
        tot = by_wk_total[wk] or 1.0
        d["share_pct"] = round(100.0 * d["span_4t_ms"] / tot, 2)
        out[f"{wk}::{st}"] = d
    return out


def stage_summary_for(
    stage_rows: list[dict[str, str]],
    target_stages: list[str],
    family_filter: str | None = None,
) -> dict[str, Any]:
    by_wk_total: dict[str, float] = defaultdict(float)
    by_wk_hit: dict[str, float] = defaultdict(float)
    peak_allocs = (0.0, "")
    peak_mb = (0.0, "")
    peak_share = (0.0, "")
    for r in stage_rows:
        wk = r["workload"]
        if family_filter == "infer" and not wk.endswith(("_infer", "_nonstrict")):
            continue
        if family_filter == "pipe" and not wk.endswith(("_pipe", "_nonstrict")):
            continue
        span = float(r["span_4t_ms"])
        by_wk_total[wk] += span
        if r["stage"] in target_stages:
            by_wk_hit[wk] += span
            allocs = float(r["allocs"])
            amb = float(r["alloc_MB"])
            if allocs > peak_allocs[0]:
                peak_allocs = (allocs, f"{wk}:{r['stage']}")
            if amb > peak_mb[0]:
                peak_mb = (amb, f"{wk}:{r['stage']}")
    for wk, tot in by_wk_total.items():
        if tot > 0:
            sh = 100.0 * by_wk_hit[wk] / tot
            if sh > peak_share[0]:
                peak_share = (sh, wk)
    return {
        "max_stage_share_pct": round(peak_share[0], 1),
        "max_stage_share_wk": peak_share[1],
        "max_allocs": int(peak_allocs[0]),
        "max_allocs_wk": peak_allocs[1],
        "max_alloc_MB": round(peak_mb[0], 2),
        "max_alloc_MB_wk": peak_mb[1],
    }


def main() -> None:
    OUT_DIR.mkdir(parents=True, exist_ok=True)
    vocab = load_op_vocab()
    frozen = json.loads((IFACE_DIR / "frozen_physics.json").read_text())
    core_audit = json.loads((IFACE_RESULTS / "core_audit.json").read_text())
    cal = json.loads((IFACE_RESULTS / "cal_results.json").read_text())
    val = json.loads((IFACE_RESULTS / "val_results.json").read_text())
    stage_rows = load_tsv(IFACE_RESULTS / "stage_attribution.tsv")
    purge_rows = {r["id"]: r for r in load_tsv(IFACE_RESULTS / "purge_delta.tsv")}
    val_audit = json.loads((IFACE_RESULTS / "validation_audit.json").read_text())
    axioms = load_verified_axioms(OUT_DIR / "lean_axioms_check.txt")

    wk_by_id = {w["id"]: w for w in (cal["workloads"] + val["workloads"])}
    st_idx = aggregate_stage_stats(stage_rows)

    # Convenience lookups from stage_attribution.tsv
    def get_st(wk: str, st: str) -> dict[str, Any]:
        return st_idx.get(f"{wk}::{st}", {})

    # Parse core_audit.tsv (contains full branch_cycles, mca_alias_cycles, rsp counts)
    def load_core_audit_tsv(path: Path) -> tuple[dict[tuple[str, str], dict[str, str]], dict[tuple[str, str], dict[str, str]]]:
        pipe_map: dict[tuple[str, str], dict[str, str]] = {}
        infer_map: dict[tuple[str, str], dict[str, str]] = {}
        cur_fam: str | None = None
        headers: list[str] = []
        for raw in path.read_text().splitlines():
            line = raw.strip()
            if not line:
                continue
            if line.startswith("# family="):
                cur_fam = line.split("=", 1)[1].strip()
                headers = []
                continue
            cols = raw.split("\t")
            if not headers:
                headers = cols
                continue
            row = dict(zip(headers, cols))
            key = (row["function"], row["loop"])
            if cur_fam == "pipe":
                pipe_map[key] = row
            elif cur_fam == "infer":
                infer_map[key] = row
        return pipe_map, infer_map

    pipe_loops, infer_loops = load_core_audit_tsv(IFACE_RESULTS / "core_audit.tsv")
    decoder_put_l0 = pipe_loops[("<genson_core::normalise::typed::Decoder>::put", "0")]
    decoder_slots_l0 = pipe_loops[("<genson_core::normalise::typed::Decoder>::slots_of", "0")]
    lexer_str_l0 = pipe_loops[("<genson_core::tape::Lexer<genson_core::tape::Tape>>::string", "0")]
    to_schema_l0 = infer_loops[("<genson_core::genson_rs::node::SchemaNode>::to_schema", "0")]
    prep_bytes_l0 = infer_loops[("genson_core::schema::prepare_json_bytes", "0")]
    put_cg = core_audit["pipe_cg_stats"]["<genson_core::normalise::typed::Decoder>::put"]
    total_pipe_bim = sum(v["Bim"] for v in core_audit["pipe_cg_stats"].values())
    put_bim_share = round(100.0 * put_cg["Bim"] / max(total_pipe_bim, 1), 1)

    # Map Lean 6 stages -> shipped genson-core distillate stages & CFAR observables
    stage_mapping: dict[str, dict[str, Any]] = {
        "validation": {
            "genson_core_stages": ["extract", "rows", "parquet_read"],
            "cfar_observables": (
                "Ir/D1m/DLm in prepare_json_bytes & Parquet decode; "
                f"prepare_json_bytes loop0={prep_bytes_l0['insns_per_iter']} insns/iter, "
                f"mca={prep_bytes_l0['mca_cycles']} cyc (dispatch-bound)"
            ),
            "layer_a_proven_refs": "Genson.CostInterface.evalCost_stage_partition; pre-algebraic framing boundary before Summary.ofVal",
            "layer_b_empirical_limits": "SIMD/UTF-8 branch mispredicts vs Callgrind toy BTB; Parquet Arrow buffer allocation & page faults",
        },
        "keyDiscovery": {
            "genson_core_stages": ["rows"],
            "cfar_observables": (
                "Lexer::value/string Ir + Bcm/Bim; Dag::term Ir; "
                f"Lexer<Tape>::string loop0={lexer_str_l0['insns_per_iter']} insns/iter, "
                f"branch={lexer_str_l0['branch_cycles']} cyc; rows allocs (3.03M on cal_c0_claims_infer)"
            ),
            "layer_a_proven_refs": "mergeKeys_assoc/left_regular, PropList.merge_assoc, Summary.WF (forbids dropping dup keys)",
            "layer_b_empirical_limits": "Hash-table cache misses when live key set > L3; Callgrind toy predictor over-penalizes string-escape loops",
        },
        "summaryConstruction": {
            "genson_core_stages": ["rows"],
            "cfar_observables": (
                "rows parallel span_4t_ms & imbalance; allocs & peak_MB; "
                "c0_claims_infer rows=588.4 ms (72.4% of 4T span), s30_claims_infer rows=268.6 ms (96.8%)"
            ),
            "layer_a_proven_refs": "Genson.CostInterface.dedup_leafConstructions_le, tracedDedup_exact_refinement, Summary.wf_ofVal_all",
            "layer_b_empirical_limits": "MiMalloc small-alloc overhead (17.55 ns 1T / 19.24 ns 4T); dedup hash/table cost is NOT in leafConstructions",
        },
        "merge": {
            "genson_core_stages": ["merge"],
            "cfar_observables": (
                f"merge span_4t_ms, mode, imbalance, allocs, alloc_ratio; "
                f"cal_c0_sitelinks_infer merge={get_st('cal_c0_sitelinks_infer','merge')['span_4t_ms']:.1f} ms "
                f"({get_st('cal_c0_sitelinks_infer','merge')['share_pct']:.1f}% of 4T, "
                f"{int(get_st('cal_c0_sitelinks_infer','merge')['allocs']):,} allocs, "
                f"{get_st('cal_c0_sitelinks_infer','merge')['alloc_MB']:.1f} MB = "
                f"{get_st('cal_c0_sitelinks_infer','merge')['alloc_ratio']:.1f}x raw)"
            ),
            "layer_a_proven_refs": "tracedTreeReduce_merges_eq (k-1), propInserts_not_shape_invariant (1<2), dedup_dominates_leaves_and_merges, reqInter semilattice",
            "layer_b_empirical_limits": "Massive allocator churn (141x raw on sitelinks) & working-set >45 MiB L3 on pp_claims_infer (324.8 MB peak)",
        },
        "finalization": {
            "genson_core_stages": ["write_schema", "rewrite", "materialise", "reorder", "avro"],
            "cfar_observables": (
                f"SchemaNode::to_schema loop0={to_schema_l0['insns_per_iter']} insns/iter, "
                f"mca={to_schema_l0['mca_cycles']} cyc, {to_schema_l0['loop_rsp_loads']} rsp loads / {to_schema_l0['loop_rsp_stores']} rsp stores; "
                f"val_pp_claims_infer write_schema+rewrite={get_st('val_pp_claims_infer','write_schema')['span_4t_ms'] + get_st('val_pp_claims_infer','rewrite')['span_4t_ms']:.1f} ms "
                f"({get_st('val_pp_claims_infer','write_schema')['share_pct'] + get_st('val_pp_claims_infer','rewrite')['share_pct']:.1f}% of 4T)"
            ),
            "layer_a_proven_refs": "exactRefinement_preserves_finalize, early_map_commit_homogeneous_exact, ce_early_forced_map_diverges, ce_unify_record_pair_not_assoc_order",
            "layer_b_empirical_limits": "Serial Amdahl tail (f_ser=0.566 on val_pp_claims_infer); register-spill stack traffic in to_schema",
        },
        "normalization": {
            "genson_core_stages": ["decode", "conform", "drop"],
            "cfar_observables": (
                f"Decoder::put loop0={decoder_put_l0['insns_per_iter']} insns/iter, mca={decoder_put_l0['mca_cycles']} cyc, "
                f"br={decoder_put_l0['branch_cycles']} cyc, {put_cg['Bim']:,} Bim ({put_bim_share}% of audited pipe_cg_stats Bim); "
                f"Decoder::slots_of loop0={decoder_slots_l0['insns_per_iter']} insns/iter, mca={decoder_slots_l0['mca_cycles']} "
                f"(alias={decoder_slots_l0['mca_alias_cycles']}), {decoder_slots_l0['loop_rsp_loads']} rsp loads; "
                f"purge tax +{purge_rows['cal_c0_claims_pipe']['purge_delta_pct']}% (c0_pipe) / +{purge_rows['val_s30_claims_pipe']['purge_delta_pct']}% (s30_pipe)"
            ),
            "layer_a_proven_refs": "evalCost_stage_partition, ce_normalise_missing_record_vs_null (absence != null), intermediate_kills_saving",
            "layer_b_empirical_limits": "MiMalloc purge delay (+268 to +321 ms on claims_pipe); indirect branch predictor mismatch vs real Haswell ITTAGE",
        },
    }

    # 1. op_stage_bridge.{json,tsv} — all 39 ops across 6 stages
    op_bridge_rows: list[dict[str, Any]] = []
    for entry in vocab["operations"]:
        st = entry["stage"]
        sm = stage_mapping[st]
        op_bridge_rows.append(
            {
                "op": entry["op"],
                "lean_stage": st,
                "genson_core_stages": ",".join(sm["genson_core_stages"]),
                "input_type": entry["input_type"],
                "output_type": entry["output_type"],
                "layer_a_proven_refs": f"{entry['invariant_and_counterexample_ref']} | {sm['layer_a_proven_refs']}",
                "cfar_observables": sm["cfar_observables"],
                "layer_b_empirical_limits": sm["layer_b_empirical_limits"],
            }
        )

    assert len(op_bridge_rows) == 39, f"Expected 39 ops, got {len(op_bridge_rows)}"
    assert len({r["lean_stage"] for r in op_bridge_rows}) == 6

    write_tsv(
        OUT_DIR / "op_stage_bridge.tsv",
        op_bridge_rows,
        [
            "op",
            "lean_stage",
            "genson_core_stages",
            "input_type",
            "output_type",
            "layer_a_proven_refs",
            "cfar_observables",
            "layer_b_empirical_limits",
        ],
    )
    (OUT_DIR / "op_stage_bridge.json").write_text(
        json.dumps(
            {
                "lean_foundation_commit": LEAN_COMMIT,
                "genson_core_base_commit": BASE_COMMIT,
                "cfar_freeze_version": frozen["version"],
                "stage_count": 6,
                "op_count": len(op_bridge_rows),
                "verified_lean_theorems": len(axioms),
                "stage_summary": stage_mapping,
                "operations": op_bridge_rows,
            },
            indent=2,
        )
        + "\n"
    )

    # 2. work_metrics_predictiveness.{json,tsv} — all 14 WorkMetrics fields + outside-WorkMetrics physics
    wm_classifications: list[dict[str, Any]] = [
        {
            "metric": "docs",
            "layer": "WorkMetrics",
            "classification": "scale_denominator",
            "lean_status": "exact_row_count",
            "empirical_predictive_power": "moderate_alone",
            "evidence": "Row count scales linear work only at matched B/row; blind r50_desc_* (0.48x B/row) blew up +285%/+395% and r90_sitelinks (3.10x B/row) skewed -31%/-40%.",
        },
        {
            "metric": "non_empty_docs",
            "layer": "WorkMetrics",
            "classification": "constrained_predictive",
            "lean_status": "exact_filter_count",
            "empirical_predictive_power": "low_to_moderate",
            "evidence": "Separates empty/whitespace rows from active Summary.ofVal work; NDJSON row framing cost still scales with docs.",
        },
        {
            "metric": "unique_row_summaries",
            "layer": "WorkMetrics",
            "classification": "constrained_predictive_target",
            "lean_status": "proved_upper_bound (dedup_dominates_leaves_and_merges)",
            "empirical_predictive_power": "high_when_high_dup",
            "evidence": "Bounds minimum distinct summary constructions & merges (u <= n); requires pricing dedupRowLookup/hashConsState separately via IntermediateOverhead.",
        },
        {
            "metric": "leaf_constructions",
            "layer": "WorkMetrics",
            "classification": "constrained_predictive",
            "lean_status": "proved_bound (dedup_leafConstructions_le)",
            "empirical_predictive_power": "high_for_infer_rows",
            "evidence": "Tracks rows-stage singleton build work (cal_c0_claims_infer rows=588.4 ms, 3.03M allocs); blind per-leaf cost varies strongly with row width/depth.",
        },
        {
            "metric": "tree_merges",
            "layer": "WorkMetrics",
            "classification": "shape_invariant_non_predictive_alone",
            "lean_status": "proved_shape_invariant (tracedTreeReduce_merges_eq: k-1)",
            "empirical_predictive_power": "non_predictive_alone",
            "evidence": "Exact k-1 independent of tree shape, yet propInserts_not_shape_invariant proves left=1 vs balanced=2 inserts on identical 4-doc input; sitelinks merge costs 759 ms via 29.7M allocs.",
        },
        {
            "metric": "prop_lookups",
            "layer": "WorkMetrics",
            "classification": "constrained_predictive",
            "lean_status": "exact_structural_counter",
            "empirical_predictive_power": "high_for_merge_stage",
            "evidence": "Tracks object-property hash/lookup frequency during merge; dominant driver on wide/map-heavy corpora (c0_sitelinks_infer, pp_claims_infer).",
        },
        {
            "metric": "prop_inserts",
            "layer": "WorkMetrics",
            "classification": "constrained_predictive_key",
            "lean_status": "proved_shape_sensitive (propInserts_not_shape_invariant)",
            "empirical_predictive_power": "high_for_merge_alloc",
            "evidence": "Strictly distinguishes tree shapes (1 vs 2 inserts on 4-doc witness) and tracks property-table growth/allocations driving merge churn.",
        },
        {
            "metric": "req_intersections",
            "layer": "WorkMetrics",
            "classification": "constrained_predictive",
            "lean_status": "exact_structural_counter (reqInter semilattice)",
            "empirical_predictive_power": "moderate_for_merge_stage",
            "evidence": "Counts required-set intersections (one per object-object merge); actual cost depends on |req| cardinality and sorting/allocation overhead.",
        },
        {
            "metric": "num_widens",
            "layer": "WorkMetrics",
            "classification": "rare_diagnostic",
            "lean_status": "exact_structural_counter (optNumJoin)",
            "empirical_predictive_power": "low_wall_share",
            "evidence": "Counts int->float widenings; negligible wall-time share on measured corpora compared to key/property allocations and branch/cache effects.",
        },
        {
            "metric": "list_merges",
            "layer": "WorkMetrics",
            "classification": "constrained_predictive",
            "lean_status": "exact_structural_counter (ArrOpt.combine)",
            "empirical_predictive_power": "moderate_for_nested_arrays",
            "evidence": "Captures recursive array-item merges in nested claims workloads; per-merge cost scales with inner summary size.",
        },
        {
            "metric": "map_candidates",
            "layer": "WorkMetrics",
            "classification": "constrained_predictive",
            "lean_status": "layer2_finalization_counter",
            "empirical_predictive_power": "high_for_pp_finalization",
            "evidence": "Predicts Layer-2 map/record classification work; val_pp_claims_infer spends 360.5 ms (58.4% of 4T) serially in write_schema+rewrite.",
        },
        {
            "metric": "unifications",
            "layer": "WorkMetrics",
            "classification": "constrained_predictive",
            "lean_status": "layer2_non_assoc_boundary",
            "empirical_predictive_power": "high_for_pp_rewrite",
            "evidence": "Tracks record/field unifications in rewrite; val_pp_claims_infer rewrite=261.5 ms, 878k allocs, 138.0 MB churn (serial bottleneck).",
        },
        {
            "metric": "scalar_promotions",
            "layer": "WorkMetrics",
            "classification": "rare_diagnostic",
            "lean_status": "layer2_non_idempotent_boundary",
            "empirical_predictive_power": "low_wall_share",
            "evidence": "Relevant to semantic correctness (ce_mixed_scalar_promo_not_idempotent) and normalization routing; small share of total runtime.",
        },
        {
            "metric": "output_nodes",
            "layer": "WorkMetrics",
            "classification": "constrained_predictive",
            "lean_status": "exact_final_size",
            "empirical_predictive_power": "moderate_for_emit_and_decode",
            "evidence": "Drives write_schema/materialise size (to_schema loop0 has 18 rsp loads/3 stores) and typed Decoder slot fan-out in pipe workloads.",
        },
        # Empirical Layer-B hardware effects strictly outside WorkMetrics:
        {
            "metric": "bytes_per_row_and_slice_skew",
            "layer": "LayerB_CFAR_Only",
            "classification": "empirical_only_outside_WorkMetrics",
            "lean_status": "not_in_WorkMetrics",
            "empirical_predictive_power": "critical",
            "evidence": "cg B/row vs full B/row ratio was 0.47x on val_r50_desc_* (+285%/+395% err) and 3.10x on val_r90_sitelinks_infer (-31%/-40% scale err).",
        },
        {
            "metric": "branch_mispredict_predictor_gap",
            "layer": "LayerB_CFAR_Only",
            "classification": "empirical_only_outside_WorkMetrics",
            "lean_status": "not_in_WorkMetrics",
            "empirical_predictive_power": "critical",
            "evidence": "Callgrind toy BTB charges 50-55% of core on s30_claims_* & b1_compact_pipe; core-only err is +12.7%/+0.8%/-12.1% vs +68.7%/+56.5%/+33.8% with br.",
        },
        {
            "metric": "allocator_churn_and_purge_delay",
            "layer": "LayerB_CFAR_Only",
            "classification": "empirical_only_outside_WorkMetrics",
            "lean_status": "not_in_WorkMetrics",
            "empirical_predictive_power": "critical",
            "evidence": f"Default mimalloc purge adds +{purge_rows['val_s30_claims_pipe']['purge_delta_ms']} ms (+{purge_rows['val_s30_claims_pipe']['purge_delta_pct']}%) on val_s30_claims_pipe, +{purge_rows['cal_c0_claims_pipe']['purge_delta_ms']} ms (+{purge_rows['cal_c0_claims_pipe']['purge_delta_pct']}%) on cal_c0_claims_pipe; sitelinks merge churns 3.86 GB (141x raw).",
        },
        {
            "metric": "working_set_gt_L3_bandwidth",
            "layer": "LayerB_CFAR_Only",
            "classification": "empirical_only_outside_WorkMetrics",
            "lean_status": "not_in_WorkMetrics",
            "empirical_predictive_power": "high_on_large_infer",
            "evidence": "val_pp_claims_infer peaks at 324.8 MB live (~7.2x 45 MiB L3) with -29.3% 1T (-44.1% core-only) underestimation by unloaded latency model.",
        },
        {
            "metric": "rayon_serial_fraction_and_imbalance",
            "layer": "LayerB_CFAR_Only",
            "classification": "empirical_only_outside_WorkMetrics",
            "lean_status": "bounded_by_amdahl_makespan_lower_bound",
            "empirical_predictive_power": "high_for_4t_scaling",
            "evidence": "Pure ALU scales 3.91x at 4T (smt_eff_4t=0.9781); actual speedup is bounded by f_ser (0.566 on pp_claims_infer -> 1.73x) and imb_4t (1.424 on r50_desc_pipe), plus sub-15 ms startup floor.",
        },
        {
            "metric": "register_spill_stack_traffic",
            "layer": "LayerB_CFAR_Only",
            "classification": "empirical_only_outside_WorkMetrics",
            "lean_status": "not_in_WorkMetrics",
            "empirical_predictive_power": "high_for_compiled_core",
            "evidence": f"Decoder::slots_of loop0 has {decoder_slots_l0['loop_rsp_loads']} rsp loads / {decoder_slots_l0['loop_rsp_stores']} rsp stores (mca={decoder_slots_l0['mca_cycles']}, alias={decoder_slots_l0['mca_alias_cycles']}); to_schema loop0 has {to_schema_l0['loop_rsp_loads']} rsp loads / {to_schema_l0['loop_rsp_stores']} rsp stores.",
        },
    ]

    assert sum(1 for r in wm_classifications if r["layer"] == "WorkMetrics") == 14
    write_tsv(
        OUT_DIR / "work_metrics_predictiveness.tsv",
        wm_classifications,
        ["metric", "layer", "classification", "lean_status", "empirical_predictive_power", "evidence"],
    )
    (OUT_DIR / "work_metrics_predictiveness.json").write_text(
        json.dumps(
            {
                "lean_work_metrics_count": 14,
                "layer_b_outside_count": len(wm_classifications) - 14,
                "metrics": wm_classifications,
            },
            indent=2,
        )
        + "\n"
    )

    # 3. candidate_mechanisms.{json,tsv} — 10 Pareto-ranked targets & refuted shortcuts
    # Pull dynamic shares from stage_attribution.tsv and purge_delta.tsv
    sl_merge = get_st("cal_c0_sitelinks_infer", "merge")
    pp_ws = get_st("val_pp_claims_infer", "write_schema")
    pp_rw = get_st("val_pp_claims_infer", "rewrite")
    pp_merge = get_st("val_pp_claims_infer", "merge")
    c0_pipe_dec = get_st("cal_c0_claims_pipe", "decode")
    s30_pipe_dec = get_st("val_s30_claims_pipe", "decode")
    c0_inf_rows = get_st("cal_c0_claims_infer", "rows")
    s30_inf_rows = get_st("val_s30_claims_infer", "rows")

    mechanisms: list[dict[str, Any]] = [
        {
            "rank": 1,
            "mechanism_id": "M1_in_place_merge_no_clone_churn",
            "target_stages": "merge",
            "gate1_lean_admissibility": "ADMISSIBLE (Summary.combine / PropList.merge left-regular band; exactRefinement_preserves_finalize)",
            "gate2_cfar_share": f"cal_c0_sitelinks_infer merge={sl_merge['span_4t_ms']:.1f} ms ({sl_merge['share_pct']:.1f}% 4T, {int(sl_merge['allocs']):,} allocs, {sl_merge['alloc_MB']:.1f} MB = {sl_merge['alloc_ratio']:.1f}x raw); val_pp_claims_infer merge={pp_merge['span_4t_ms']:.1f} ms ({pp_merge['share_pct']:.1f}% 4T)",
            "intermediate_overhead_charge": "Low: reuse owned HashMap/Vec buffers in place; zero new IR; watch propInserts (shape-sensitive).",
            "purge_or_hw_note": "Directly slashes 29.7M small allocs (~570 ms pure MiMalloc floor at 19.24 ns/alloc) on sitelinks.",
            "verdict": "TOP_ADMISSIBLE_TARGET",
        },
        {
            "rank": 2,
            "mechanism_id": "M2_decoder_put_indirect_branch_and_slots_spill",
            "target_stages": "normalization (decode)",
            "gate1_lean_admissibility": "ADMISSIBLE (preserves exact absence != null semantics; ce_normalise_missing_record_vs_null)",
            "gate2_cfar_share": f"decode is {c0_pipe_dec['share_pct']:.1f}% 4T on cal_c0_claims_pipe ({c0_pipe_dec['span_4t_ms']:.1f} ms) and {s30_pipe_dec['share_pct']:.1f}% on val_s30_claims_pipe ({s30_pipe_dec['span_4t_ms']:.1f} ms); Decoder::put={put_bim_share}% of audited pipe_cg_stats Bim ({put_cg['Bim']:,}); slots_of={decoder_slots_l0['loop_rsp_loads']} rsp loads",
            "intermediate_overhead_charge": "Low-Moderate: precomputed flat transition/slot table; must charge build + admit + drop per schema via IntermediateOverhead.",
            "purge_or_hw_note": "Core-loop IPC/spill win; independent of Callgrind BTB artifact — validate with real VM wall-time A/B.",
            "verdict": "TOP_ADMISSIBLE_TARGET",
        },
        {
            "rank": 3,
            "mechanism_id": "M3_mimalloc_purge_policy_tuning",
            "target_stages": "normalization (decode/conform/drop) & large infer",
            "gate1_lean_admissibility": "ADMISSIBLE (pure runtime/allocator config; bit-exact output unchanged)",
            "gate2_cfar_share": f"val_s30_claims_pipe +{purge_rows['val_s30_claims_pipe']['purge_delta_ms']} ms (+{purge_rows['val_s30_claims_pipe']['purge_delta_pct']}%); cal_c0_claims_pipe +{purge_rows['cal_c0_claims_pipe']['purge_delta_ms']} ms (+{purge_rows['cal_c0_claims_pipe']['purge_delta_pct']}%); cal_c0_claims_nonstrict +{purge_rows['cal_c0_claims_nonstrict']['purge_delta_ms']} ms (+{purge_rows['cal_c0_claims_nonstrict']['purge_delta_pct']}%); val_pp_claims_infer +{purge_rows['val_pp_claims_infer']['purge_delta_ms']} ms (+{purge_rows['val_pp_claims_infer']['purge_delta_pct']}%)",
            "intermediate_overhead_charge": "Zero CPU build overhead; trade-off is higher RSS retention until process/phase teardown (must measure peak RSS).",
            "purge_or_hw_note": "Largest single zero-code wall-time lever on pipe workloads; negligible on c0/s30 infer (-3.4% to +1.2%).",
            "verdict": "TOP_ADMISSIBLE_TARGET",
        },
        {
            "rank": 4,
            "mechanism_id": "M4_finalization_rewrite_parallel_and_spill",
            "target_stages": "finalization (write_schema/rewrite)",
            "gate1_lean_admissibility": "CONDITIONAL (Layer-2 rewrite is non-assoc/non-idempotent in general: ce_unify_record_pair_not_assoc_order; must preserve sequential order or prove commutativity for disjoint subtrees)",
            "gate2_cfar_share": f"val_pp_claims_infer write_schema={pp_ws['span_4t_ms']:.1f} ms + rewrite={pp_rw['span_4t_ms']:.1f} ms ({pp_ws['share_pct']+pp_rw['share_pct']:.1f}% 4T, f_ser=0.566); to_schema loop0={to_schema_l0['loop_rsp_loads']} rsp loads / {to_schema_l0['loop_rsp_stores']} stores",
            "intermediate_overhead_charge": "Low for spill elimination / arena allocation; Moderate if cloning sub-schemas for parallel subtree rewrite.",
            "purge_or_hw_note": "Amdahl serial floor caps val_pp_claims_infer at 1.73x actual speedup despite 4T execution.",
            "verdict": "ADMISSIBLE_CONDITIONAL",
        },
        {
            "rank": 5,
            "mechanism_id": "M5_compact_dedup_first_summary",
            "target_stages": "summaryConstruction & merge",
            "gate1_lean_admissibility": "ADMISSIBLE (tracedDedup_exact_refinement, dedup_dominates_leaves_and_merges)",
            "gate2_cfar_share": f"cal_c0_claims_infer rows={c0_inf_rows['span_4t_ms']:.1f} ms ({c0_inf_rows['share_pct']:.1f}% 4T); val_s30_claims_infer rows={s30_inf_rows['span_4t_ms']:.1f} ms ({s30_inf_rows['share_pct']:.1f}% 4T)",
            "intermediate_overhead_charge": "HIGH RISK: hashConsState + dedupRowLookup must be priced via net_rewrite_saving_iff; intermediate_kills_saving if unique ratio u/n is near 1.",
            "purge_or_hw_note": "Strong only on high-duplicate row shapes (low u/n); measure u/n on claims/sitelinks before building.",
            "verdict": "CONDITIONAL_ON_DEDUP_RATIO",
        },
        {
            "rank": 6,
            "mechanism_id": "M6_ordinal_key_interning_and_merge_order",
            "target_stages": "keyDiscovery & merge",
            "gate1_lean_admissibility": "ADMISSIBLE (if bijective on decoded UTF-8 key identity & preserving first-seen order; Summary.WF)",
            "gate2_cfar_share": f"cal_c0_claims_infer rows+merge={c0_inf_rows['span_4t_ms']+get_st('cal_c0_claims_infer','merge')['span_4t_ms']:.1f} ms; cal_c0_sitelinks_infer merge={sl_merge['span_4t_ms']:.1f} ms",
            "intermediate_overhead_charge": "Moderate: string->u32 table build + final u32->String emission (drop/fallback for unescaped rare keys).",
            "purge_or_hw_note": "Promising where repeated string hashing/cloning dominates; pair with M1.",
            "verdict": "ADMISSIBLE_PROMISING",
        },
        {
            "rank": 7,
            "mechanism_id": "M7_early_forced_map_commit_general",
            "target_stages": "keyDiscovery & finalization",
            "gate1_lean_admissibility": "REFUTED_IN_GENERAL (ce_early_forced_map_diverges; lb_cannot_merge_keys_before_commit_general; safe ONLY when homogeneous per early_map_commit_homogeneous_exact)",
            "gate2_cfar_share": "Would target sitelinks/pp merge, but general soundness fails on heterogeneous values or noUnify.",
            "intermediate_overhead_charge": "Requires runtime homogeneity guard + full fallback rebuild on mismatch (intermediate_kills_saving on mixed corpora).",
            "purge_or_hw_note": "Only explore under explicit homogeneity contract, never as a general rewrite.",
            "verdict": "REFUTED_GENERAL_SHORTCUT",
        },
        {
            "rank": 8,
            "mechanism_id": "M8_drop_first_seen_key_order_or_dup_keys",
            "target_stages": "keyDiscovery & merge",
            "gate1_lean_admissibility": "REFUTED (ce_key_order_not_comm, ce_drop_first_not_equal, lb_cannot_drop_key_order_for_exact_output)",
            "gate2_cfar_share": "N/A — violates exact output semantics.",
            "intermediate_overhead_charge": "N/A",
            "purge_or_hw_note": "Even semantic-equivalence mode (SemEq) changes emitted key order.",
            "verdict": "REFUTED_BY_LEAN",
        },
        {
            "rank": 9,
            "mechanism_id": "M9_compress_keys_or_required_to_cardinality",
            "target_stages": "summaryConstruction & merge",
            "gate1_lean_admissibility": "REFUTED (lb_cannot_compress_keys_to_cardinality, lb_cannot_compress_required_to_count)",
            "gate2_cfar_share": "N/A — information-theoretically impossible by Myhill-Nerode minimality (summary_minimal).",
            "intermediate_overhead_charge": "N/A",
            "purge_or_hw_note": "Zero valid approximation without changing output semantics.",
            "verdict": "REFUTED_BY_LEAN",
        },
        {
            "rank": 10,
            "mechanism_id": "M10_conflate_absent_and_null_or_tree_rebalance_only",
            "target_stages": "merge & normalization",
            "gate1_lean_admissibility": "REFUTED (lb_cannot_conflate_absent_and_null, ce_normalise_missing_record_vs_null; tree rebalance preserves exact treeMerges=k-1 and can INCREASE propInserts per propInserts_not_shape_invariant)",
            "gate2_cfar_share": "Rebalancing alone does not remove merge allocations; conflating absent/null breaks parity.",
            "intermediate_overhead_charge": "Rebalance adds scheduling/synchronization cost for no guaranteed reduction in propInserts.",
            "purge_or_hw_note": "Use tree reduction for parallelism (Amdahl), NOT expecting fewer treeMerges.",
            "verdict": "REFUTED_AS_WORK_REDUCTION",
        },
    ]

    assert len(mechanisms) == 10
    write_tsv(
        OUT_DIR / "candidate_mechanisms.tsv",
        mechanisms,
        [
            "rank",
            "mechanism_id",
            "target_stages",
            "gate1_lean_admissibility",
            "gate2_cfar_share",
            "intermediate_overhead_charge",
            "purge_or_hw_note",
            "verdict",
        ],
    )
    (OUT_DIR / "candidate_mechanisms.json").write_text(
        json.dumps(
            {
                "lean_foundation_commit": LEAN_COMMIT,
                "cfar_freeze_version": frozen["version"],
                "validation_audit_freeze_checks_5_of_5": all(
                    val_audit["freeze_sha_checks_pass"].values()
                ),
                "mechanisms": mechanisms,
            },
            indent=2,
        )
        + "\n"
    )

    print(
        f"BRIDGE_OK ops={len(op_bridge_rows)} stages=6 "
        f"work_metrics=14 layer_b_extra={len(wm_classifications)-14} "
        f"mechanisms={len(mechanisms)} verified_theorems={len(axioms)}"
    )


if __name__ == "__main__":
    main()
