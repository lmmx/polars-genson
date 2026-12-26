#!/usr/bin/env python3
"""Reusable pricing engine for Lean operation interfaces.

Prices any abstract operation specification JSON against the frozen primitive price table
(frozen_model.json) without assuming current algorithmic performance. Explicitly adds
intermediate-construction, operation, drop, and page-fault costs.

Input spec schema:
{
  "name": "...",
  "pipelines": [
    {
      "id": "...",
      "description": "...",
      "ops": {"<op_id>": <count>, ...},
      "intermediates": [
        {"name": "...", "build_ops": {...}, "drop_allocs": 0, "peak_live_bytes": 0}
      ],
      "parallel_threads": 4,
      "batch_skew": 1.0
    }
  ]
}
"""

from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path


def price_op_map(op_counts: dict[str, float], prices: dict[str, dict[str, float]]) -> dict[str, float]:
    totals = {"ir": 0.0, "dlm": 0.0, "allocs": 0.0, "alloc_bytes": 0.0, "ns_1t": 0.0}
    unknown = []
    for op, count in op_counts.items():
        if op not in prices:
            unknown.append(op)
            continue
        p = prices[op]
        for k in totals:
            totals[k] += count * float(p.get(k, 0.0))
    return {"totals": totals, "unknown_ops": unknown}


def price_pipeline(pipe: dict, model: dict) -> dict:
    prices = model["primitive_prices"]
    serial_classes = set(model.get("serial_ops", []))
    base = price_op_map(pipe.get("ops", {}), prices)

    inter_totals = {"ir": 0.0, "dlm": 0.0, "allocs": 0.0, "alloc_bytes": 0.0, "ns_1t": 0.0, "peak_live_bytes": 0.0}
    inter_breakdown = []
    for it in pipe.get("intermediates", []):
        bp = price_op_map(it.get("build_ops", {}), prices)
        t = dict(bp["totals"])
        t["allocs"] += float(it.get("drop_allocs", 0.0))
        t["peak_live_bytes"] = float(it.get("peak_live_bytes", 0.0))
        for k in inter_totals:
            inter_totals[k] += t.get(k, 0.0)
        inter_breakdown.append({"name": it.get("name", "intermediate"), "cost": t, "unknown_ops": bp["unknown_ops"]})

    all_ops = dict(pipe.get("ops", {}))
    for it in pipe.get("intermediates", []):
        for k, v in it.get("build_ops", {}).items():
            all_ops[k] = all_ops.get(k, 0.0) + v

    ser_ns = 0.0
    par_ns = 0.0
    for op, count in all_ops.items():
        if op not in prices:
            continue
        ns = count * float(prices[op].get("ns_1t", 0.0))
        if op in serial_classes:
            ser_ns += ns
        else:
            par_ns += ns

    p_threads = max(1, int(pipe.get("parallel_threads", 4)))
    skew = max(1.0, float(pipe.get("batch_skew", 1.0)))
    sync_eff = float(model.get("parallel_model", {}).get(f"eta_sync_{p_threads}t", 0.85))
    pf_ns_per_mb = float(model.get("parallel_model", {}).get("pf_ns_per_alloc_mb", 0.0))
    total_alloc_bytes = base["totals"]["alloc_bytes"] + inter_totals["alloc_bytes"]
    pf_ns = (total_alloc_bytes / (1024 * 1024)) * pf_ns_per_mb
    wall_p_ns = (par_ns / (p_threads * sync_eff)) * min(skew, float(p_threads)) + ser_ns + pf_ns

    return {
        "id": pipe["id"],
        "description": pipe.get("description", ""),
        "direct_cost": base["totals"],
        "intermediate_cost": inter_totals,
        "intermediates": inter_breakdown,
        "net_cost": {
            "ir": base["totals"]["ir"] + inter_totals["ir"],
            "dlm": base["totals"]["dlm"] + inter_totals["dlm"],
            "allocs": base["totals"]["allocs"] + inter_totals["allocs"],
            "alloc_bytes": total_alloc_bytes,
            "ns_1t": base["totals"]["ns_1t"] + inter_totals["ns_1t"],
            "ser_ns_1t": ser_ns,
            "par_ns_1t": par_ns,
            "pf_tax_ns": pf_ns,
            "predicted_wall_ms": wall_p_ns / 1e6,
            "threads": p_threads,
        },
        "unknown_ops": base["unknown_ops"],
    }


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--ops-spec", type=Path, required=True)
    ap.add_argument("--prices", type=Path, required=True)
    ap.add_argument("--out", type=Path)
    args = ap.parse_args()

    spec = json.loads(args.ops_spec.read_text(encoding="utf-8"))
    model = json.loads(args.prices.read_text(encoding="utf-8"))
    results = {
        "spec_name": spec.get("name", "unnamed"),
        "model_version": model.get("version", "unknown"),
        "pipelines": [price_pipeline(p, model) for p in spec.get("pipelines", [])],
    }
    text = json.dumps(results, indent=2) + "\n"
    if args.out:
        args.out.write_text(text, encoding="utf-8")
        print(f"Wrote {args.out}")
    else:
        sys.stdout.write(text)


if __name__ == "__main__":
    main()
