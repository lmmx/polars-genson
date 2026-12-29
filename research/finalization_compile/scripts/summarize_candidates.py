#!/usr/bin/env python3
"""Compute verified candidate deltas, frozen-prediction reconciliation, gate checks,
and compact journal summary JSON from raw baseline + candidate receipts.
"""

import json
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
DIR = ROOT / "research" / "finalization_compile"
DATA = DIR / "data"


def pct(cand, base):
    return round((cand - base) / base * 100.0, 2) if base else None


def alloc_sum(allocs, stages):
    a, b = 0, 0
    for row in allocs:
        if row["stage"] in stages:
            a += row["allocations"]
            b += row["bytes"]
    return a, b


def ir_sum(stages_ir, stages):
    return sum(stages_ir.get(s, 0) for s in stages)


def main():
    frozen = json.loads((DIR / "frozen_predictions.json").read_text())
    bl_cg = json.loads((DATA / "baseline_ladder_cg.json").read_text())
    bl_al = json.loads((DATA / "baseline_ladder_alloc.json").read_text())
    bl_e2e = json.loads((DATA / "baseline_e2e_and_cold_pipe.json").read_text())

    ca_cg = json.loads((DATA / "candidate_ladder_cg.json").read_text())
    ca_al = json.loads((DATA / "candidate_ladder_alloc.json").read_text())
    ca_e2e = json.loads((DATA / "candidate_e2e_and_cold_pipe.json").read_text())
    ca_abba = json.loads((DATA / "candidate_abba_and_rss.json").read_text())
    ca_fb = json.loads((DATA / "candidate_fallback.json").read_text())

    summary = {"c1": {}, "c2": {}, "c3": {}, "e2e_avro": {}, "cold_pipe": {}, "fallback": ca_fb, "abba_rss": {}}

    # C1: F1 + F2 + drop_dag (+ separate F1 and F2 for S1 reconciliation!)
    c1_stages = ["stage_f1_to_dag", "stage_f2a_preprocess", "stage_f2b_rewrite", "stage_drop_dag"]
    f1_stages = ["stage_f1_to_dag"]
    f2_stages = ["stage_f2a_preprocess", "stage_f2b_rewrite", "stage_drop_dag"]
    for corpus, pred in frozen["candidates"]["C1_compile_typed_dag"]["predictions_isolated"].items():
        b_ir = ir_sum(bl_cg[corpus]["stages_ir"], c1_stages)
        c_ir = ir_sum(ca_cg["c1"][corpus]["stages_ir"], c1_stages)
        b_f1 = ir_sum(bl_cg[corpus]["stages_ir"], f1_stages)
        c_f1 = ir_sum(ca_cg["c1"][corpus]["stages_ir"], f1_stages)
        b_f2 = ir_sum(bl_cg[corpus]["stages_ir"], f2_stages)
        c_f2 = ir_sum(ca_cg["c1"][corpus]["stages_ir"], f2_stages)
        b_al_n, b_al_b = alloc_sum(bl_al[corpus]["allocs"], ["f1_to_dag", "f2a_preprocess", "f2b_rewrite", "drop_dag"])
        c_al_n, c_al_b = alloc_sum(ca_al["c1"][corpus]["allocs"], ["f1_to_dag", "f2a_preprocess", "f2b_rewrite", "drop_dag"])
        d_pct = pct(c_ir, b_ir)
        in_band = pred["band_pct"][0] <= d_pct <= pred["band_pct"][1]
        summary["c1"][corpus] = {
            "base_f1f2dd_ir": b_ir,
            "cand_f1f2dd_ir": c_ir,
            "delta_pct": d_pct,
            "pred_pct": pred["pred_delta_pct"],
            "band_pct": pred["band_pct"],
            "in_band": in_band,
            "base_f1_ir": b_f1,
            "cand_f1_ir": c_f1,
            "f1_delta_pct": pct(c_f1, b_f1),
            "base_f2dd_ir": b_f2,
            "cand_f2dd_ir": c_f2,
            "f2dd_delta_pct": pct(c_f2, b_f2),
            "base_allocs": b_al_n,
            "cand_allocs": c_al_n,
            "alloc_delta_pct": pct(c_al_n, b_al_n),
            "base_bytes": b_al_b,
            "cand_bytes": c_al_b,
            "bytes_delta_pct": pct(c_al_b, b_al_b),
        }

    # C2: F3..F6 (+ drop_json_val + drop_avro_clone) -> c2_dag_to_avro_ir + c2_ir_to_value (and + c2_ir_to_json)
    c2_base_stages = [
        "stage_f3_materialise", "stage_f4_reorder", "stage_f5a_avro_clone",
        "stage_drop_json_val", "stage_f5b_empty_arr", "stage_f5c_empty_obj",
        "stage_f6_avrotize", "stage_drop_avro_clone",
    ]
    c2_cand_stages = ["stage_c2_dag_to_avro_ir", "stage_c2_ir_to_value"]
    c2_cand_json_stages = ["stage_c2_dag_to_avro_ir", "stage_c2_ir_to_json"]
    for corpus, pred in frozen["candidates"]["C2_compile_direct_avro"]["predictions_isolated"].items():
        b_ir = ir_sum(bl_cg[corpus]["stages_ir"], c2_base_stages)
        c_ir = ir_sum(ca_cg["c2"][corpus]["stages_ir"], c2_cand_stages)
        cj_ir = ir_sum(ca_cg["c2"][corpus]["stages_ir"], c2_cand_json_stages)
        b_al_n, b_al_b = alloc_sum(bl_al[corpus]["allocs"], [
            "f3_materialise", "f4_reorder", "f5a_avro_clone", "drop_json_val",
            "f5b_empty_arr", "f5c_empty_obj", "f6_avrotize", "drop_avro_clone",
        ])
        c_al_n, c_al_b = alloc_sum(ca_al["c2"][corpus]["allocs"], ["c2_dag_to_avro_ir", "c2_ir_to_value"])
        d_pct = pct(c_ir, b_ir)
        in_band = pred["band_pct"][0] <= d_pct <= pred["band_pct"][1]
        summary["c2"][corpus] = {
            "base_f3f6_ir": b_ir,
            "cand_ir_to_value": c_ir,
            "cand_ir_to_json": cj_ir,
            "delta_pct": d_pct,
            "delta_json_pct": pct(cj_ir, b_ir),
            "pred_pct": pred["pred_delta_pct"],
            "band_pct": pred["band_pct"],
            "in_band": in_band,
            "base_allocs": b_al_n,
            "cand_allocs": c_al_n,
            "alloc_delta_pct": pct(c_al_n, b_al_n),
            "base_bytes": b_al_b,
            "cand_bytes": c_al_b,
            "bytes_delta_pct": pct(c_al_b, b_al_b),
        }

    # C3: F3..F7b -> c2_dag_to_avro_ir + c3_ir_to_arrow_fields + c3_ir_to_arrow_plan
    c3_base_stages = c2_base_stages + ["stage_f7a_arrow_fields", "stage_f7b_arrow_plan"]
    c3_cand_stages = ["stage_c2_dag_to_avro_ir", "stage_c3_ir_to_arrow_fields", "stage_c3_ir_to_arrow_plan"]
    for corpus, pred in frozen["candidates"]["C3_compile_direct_arrow"]["predictions_isolated"].items():
        b_ir = ir_sum(bl_cg[corpus]["stages_ir"], c3_base_stages)
        c_ir = ir_sum(ca_cg["c3"][corpus]["stages_ir"], c3_cand_stages)
        b_al_n, b_al_b = alloc_sum(bl_al[corpus]["allocs"], [
            "f3_materialise", "f4_reorder", "f5a_avro_clone", "drop_json_val",
            "f5b_empty_arr", "f5c_empty_obj", "f6_avrotize", "drop_avro_clone",
            "f7a_arrow_fields", "f7b_arrow_plan",
        ])
        c_al_n, c_al_b = alloc_sum(ca_al["c3"][corpus]["allocs"], [
            "c2_dag_to_avro_ir", "c3_ir_to_arrow_fields", "c3_ir_to_arrow_plan",
        ])
        d_pct = pct(c_ir, b_ir)
        in_band = pred["band_pct"][0] <= d_pct <= pred["band_pct"][1]
        summary["c3"][corpus] = {
            "base_f3f7b_ir": b_ir,
            "cand_ir": c_ir,
            "delta_pct": d_pct,
            "pred_pct": pred["pred_delta_pct"],
            "band_pct": pred["band_pct"],
            "in_band": in_band,
            "base_allocs": b_al_n,
            "cand_allocs": c_al_n,
            "alloc_delta_pct": pct(c_al_n, b_al_n),
            "base_bytes": b_al_b,
            "cand_bytes": c_al_b,
            "bytes_delta_pct": pct(c_al_b, b_al_b),
        }

    # E2E avro=1 Ir deltas
    for corpus, brow in bl_e2e.items():
        if "e2e_avro_cg" not in brow:
            continue
        b_tot = brow["e2e_avro_cg"]["total_ir"]
        row = {"base_ir": b_tot, "base_front_ir": brow["e2e_avro_cg"]["front_ir"], "base_fin_ir": brow["e2e_avro_cg"]["finalise_ir"]}
        for arm in ("c1", "c2", "c3"):
            if corpus in ca_e2e["e2e"].get(arm, {}):
                c_tot = ca_e2e["e2e"][arm][corpus]["avro1"]["total_ir"]
                row[f"{arm}_ir"] = c_tot
                row[f"{arm}_delta_pct"] = pct(c_tot, b_tot)
        if all(f"{arm}_ir" in row for arm in ("c1", "c2", "c3")):
            summary["e2e_avro"][corpus] = row

    # Cold pipe Ir deltas (incl. exact M5 disjoint composition: M5 cuts 46.8% of decode_ir)
    for corpus, brow in bl_e2e.items():
        if "cold_pipe_cg" not in brow or not brow["cold_pipe_cg"]:
            continue
        cp_b = brow["cold_pipe_cg"]
        b_tot = cp_b["total_ir"]
        b_dec = cp_b["decode_ir"]
        row = {
            "base_ir": b_tot,
            "base_front_ir": cp_b["front_ir"],
            "base_fin_ir": cp_b["finalise_ir"],
            "base_decode_ir": b_dec,
        }
        for arm in ("c1", "c2", "c3"):
            if corpus in ca_e2e["cold_pipe"].get(arm, {}):
                c_tot = ca_e2e["cold_pipe"][arm][corpus]["total_ir"]
                row[f"{arm}_ir"] = c_tot
                row[f"{arm}_delta_pct"] = pct(c_tot, b_tot)
                if arm == "c3":
                    # Non-double-counted C3 + M5 (46.8% median conservative M5 decode saving)
                    m5_save = round(b_dec * 0.4678)
                    row["c3_plus_m5_ir"] = c_tot - m5_save
                    row["c3_plus_m5_delta_pct"] = pct(c_tot - m5_save, b_tot)
                    row["m5_only_delta_pct"] = pct(b_tot - m5_save, b_tot)
        if all(f"{arm}_ir" in row for arm in ("c1", "c2", "c3")):
            summary["cold_pipe"][corpus] = row

    # ABBA wall/RSS deltas
    for corpus, entry in ca_abba.items():
        out_c = {}
        for thr in ("1T", "4T"):
            t = entry[thr]
            b = t["base"]
            out_t = {"base_wall_ms": b["wall_ms_median"], "base_rss_mb": round(b["rss_kb_median"] / 1024.0, 2)}
            for arm in ("c1", "c2", "c3"):
                a = t[arm]
                out_t[f"{arm}_wall_ms"] = a["wall_ms_median"]
                out_t[f"{arm}_wall_pct"] = pct(a["wall_ms_median"], b["wall_ms_median"])
                out_t[f"{arm}_rss_mb"] = round(a["rss_kb_median"] / 1024.0, 2)
                out_t[f"{arm}_rss_pct"] = pct(a["rss_kb_median"], b["rss_kb_median"])
            out_c[thr] = out_t
        summary["abba_rss"][corpus] = out_c

    (DIR / "matched_summary.json").write_text(json.dumps(summary, indent=2))
    print("Wrote", DIR / "matched_summary.json")
    print("\n=== C1 (F1+F2+drop_dag) ===")
    for k, v in summary["c1"].items():
        print(f"  {k:24s} {v['base_f1f2dd_ir']/1e6:7.1f}M -> {v['cand_f1f2dd_ir']/1e6:6.1f}M ({v['delta_pct']:+6.1f}%, pred {v['pred_pct']:+5.1f}%, band {v['in_band']}) | F1:{v['f1_delta_pct']:+5.1f}% F2:{v['f2dd_delta_pct']:+5.1f}% | allocs:{v['alloc_delta_pct']:+6.1f}%")
    print("\n=== C2 (F3..F6) ===")
    for k, v in summary["c2"].items():
        print(f"  {k:24s} {v['base_f3f6_ir']/1e6:7.1f}M -> {v['cand_ir_to_value']/1e6:6.1f}M ({v['delta_pct']:+6.1f}%, json:{v['delta_json_pct']:+6.1f}%, pred {v['pred_pct']:+5.1f}%, band {v['in_band']}) | allocs:{v['alloc_delta_pct']:+6.1f}%")
    print("\n=== C3 (F3..F7b) ===")
    for k, v in summary["c3"].items():
        print(f"  {k:24s} {v['base_f3f7b_ir']/1e6:7.1f}M -> {v['cand_ir']/1e6:6.1f}M ({v['delta_pct']:+6.1f}%, pred {v['pred_pct']:+5.1f}%, band {v['in_band']}) | allocs:{v['alloc_delta_pct']:+6.1f}%")
    print("\n=== FALLBACK ===")
    print(json.dumps(summary["fallback"], indent=2))
    print("\n=== E2E AVRO ===")
    for k, v in summary["e2e_avro"].items():
        print(f"  {k:24s} base={v['base_ir']/1e6:7.1f}M | c1={v.get('c1_delta_pct')}% c2={v.get('c2_delta_pct')}% c3={v.get('c3_delta_pct')}%")
    print("\n=== COLD PIPE ===")
    for k, v in summary["cold_pipe"].items():
        print(f"  {k:24s} base={v['base_ir']/1e6:7.1f}M | c1={v.get('c1_delta_pct')}% c2={v.get('c2_delta_pct')}% c3={v.get('c3_delta_pct')}% | m5={v.get('m5_only_delta_pct')}% c3+m5={v.get('c3_plus_m5_delta_pct')}%")


if __name__ == "__main__":
    main()
