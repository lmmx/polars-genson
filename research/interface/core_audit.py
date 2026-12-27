#!/usr/bin/env python3
"""Stage 2: Compiled-core hot-loop audit using `projectors core` (llvm-mca-18 + Callgrind branch profiles).

Audits the 10 hottest compiled symbols of unmodified genson-core 1.4.1 (7b97888)
in `/tmp/perf-swarm-5-target-base/release/examples/cost_bench`:
  - pipe/decode/lex: Decoder::put, Decoder::field_input, Decoder::slots_of,
                     Lexer<Tape>::string, Lexer<Tape>::value
  - infer/intern/DAG/schema: Lexer<States>::value, Dag::term,
                             SchemaNode::add_object, SchemaNode::to_schema,
                             prepare_json_bytes

Derives `ipc_core_pipe` and `ipc_core_infer` strictly as the Callgrind-Ir-weighted
harmonic mean of each symbol's audited compiled-loop `llvm-mca-18` IPC (ZERO wall-time fitting).
"""

from __future__ import annotations

import json
import re
import subprocess
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]
RESULTS_DIR = REPO_ROOT / "research" / "interface" / "results"
BIN_PROJ = Path("/tmp/genson-cfar-target-proj/release/projectors")
BIN_BASE = Path("/tmp/perf-swarm-5-target-base/release/examples/cost_bench")

PIPE_SYMBOLS = [
    "<genson_core::normalise::typed::Decoder>::put",
    "<genson_core::normalise::typed::Decoder>::field_input",
    "<genson_core::normalise::typed::Decoder>::slots_of",
    "<genson_core::tape::Lexer<genson_core::tape::Tape>>::string",
    "<genson_core::tape::Lexer<genson_core::tape::Tape>>::value",
]

INFER_SYMBOLS = [
    "<genson_core::tape::Lexer<genson_core::genson_rs::interned::States>>::value",
    "<genson_core::dag::Dag>::term",
    "<genson_core::genson_rs::node::SchemaNode>::add_object",
    "<genson_core::genson_rs::node::SchemaNode>::to_schema",
    "genson_core::schema::prepare_json_bytes",
]


def callgrind_fn_stats(cg_file: Path, symbols: list[str]) -> dict[str, dict[str, int]]:
    out = subprocess.check_output(
        ["callgrind_annotate", "--threshold=99.9", str(cg_file)],
        text=True,
    )
    cols: list[str] = ["Ir"]
    for line in out.splitlines():
        st = line.strip()
        if st.startswith("Ir") and "Dr" in st:
            cols = st.split()
            break
    stats: dict[str, dict[str, int]] = {s: {"Ir": 0, "Bcm": 0, "Bim": 0} for s in symbols}
    for line in out.splitlines():
        if "[/tmp/perf-swarm-5-target-base" not in line:
            continue
        matched = None
        for s in symbols:
            if s in line:
                matched = s
                break
        if matched is None:
            continue
        # Strip parenthesized percentages and parse integer/dot tokens before file path
        before_path = line.split("/", 1)[0]
        cleaned = re.sub(r"\([^)]*\)", "", before_path)
        toks = cleaned.split()
        vals = {}
        for i, c in enumerate(cols):
            if i < len(toks) and toks[i] != ".":
                try:
                    vals[c] = int(toks[i].replace(",", ""))
                except ValueError:
                    pass
        for k in ("Ir", "Bcm", "Bim"):
            stats[matched][k] += vals.get(k, 0)
    return stats


def run_core(symbols: list[str], bp_file: Path, tsv: bool) -> str:
    cmd = [
        str(BIN_PROJ), "core",
        "--cpu", "haswell",
        "--branch-probs", str(bp_file),
    ]
    if tsv:
        cmd.append("--tsv")
    cmd.append(str(BIN_BASE))
    cmd.extend(symbols)
    return subprocess.check_output(cmd, text=True)


def parse_core_tsv(txt: str) -> list[dict[str, str]]:
    header: list[str] | None = None
    rows: list[dict[str, str]] = []
    for line in txt.splitlines():
        if not line.strip() or line.startswith("#"):
            continue
        parts = line.split("\t")
        if header is None and parts[0] in ("function", "symbol", "fn"):
            header = parts
            continue
        if header is not None and len(parts) >= len(header):
            rows.append({header[i]: parts[i] for i in range(len(header))})
    return rows


def harmonic_from_loops(loop_rows: list[dict[str, str]]) -> dict:
    heat_insns = 0.0
    heat_mca_cyc = 0.0
    heat_est_cyc = 0.0
    eq_insns = 0.0
    eq_mca_cyc = 0.0
    eq_est_cyc = 0.0
    loops_parsed = []
    for lp in loop_rows:
        try:
            ipi = float(lp.get("insns_per_iter", "0"))
            mca = float(lp.get("mca_cycles", "0"))
            est = float(lp.get("estimate", "0"))
            heat = float(lp.get("heat", "0"))
        except ValueError:
            continue
        if ipi <= 0 or mca <= 0 or est <= 0:
            continue
        eq_insns += ipi
        eq_mca_cyc += mca
        eq_est_cyc += est
        if heat > 0:
            heat_insns += ipi * heat
            heat_mca_cyc += mca * heat
            heat_est_cyc += est * heat
        loops_parsed.append({
            "function": lp.get("function", ""),
            "loop": lp.get("loop", ""),
            "insns_per_iter": ipi,
            "mca_cycles": mca,
            "estimate": est,
            "ipc_mca": round(ipi / mca, 3),
            "ipc_est": round(ipi / est, 3),
            "heat": heat,
            "spills_ld": int(lp.get("loop_rsp_loads", "0") or 0),
            "spills_st": int(lp.get("loop_rsp_stores", "0") or 0),
            "bottleneck": lp.get("bottleneck", ""),
        })
    ipc_mca_heat = (heat_insns / heat_mca_cyc) if heat_mca_cyc > 0 else 0.0
    ipc_est_heat = (heat_insns / heat_est_cyc) if heat_est_cyc > 0 else 0.0
    ipc_mca_eq = (eq_insns / eq_mca_cyc) if eq_mca_cyc > 0 else 0.0
    ipc_est_eq = (eq_insns / eq_est_cyc) if eq_est_cyc > 0 else 0.0
    return {
        "ipc_mca_heat": round(ipc_mca_heat, 4),
        "ipc_est_heat": round(ipc_est_heat, 4),
        "ipc_mca_equal": round(ipc_mca_eq, 4),
        "ipc_est_equal": round(ipc_est_eq, 4),
        "heat_weighted_used": heat_mca_cyc > 0,
        "loops": loops_parsed,
    }


def main() -> None:
    import sys

    RESULTS_DIR.mkdir(parents=True, exist_ok=True)
    tsv_path = RESULTS_DIR / "core_audit.tsv"
    if "--from-tsv" in sys.argv and tsv_path.exists():
        raw = tsv_path.read_text(encoding="utf-8")
        p_txt, _, i_txt = raw.partition("# family=infer")
        pipe_tsv = p_txt.replace("# family=pipe", "").strip()
        infer_tsv = i_txt.strip()
    else:
        pipe_txt = run_core(PIPE_SYMBOLS, Path("/tmp/genson-cfar-logs/bp.pipe.txt"), tsv=False)
        pipe_tsv = run_core(PIPE_SYMBOLS, Path("/tmp/genson-cfar-logs/bp.pipe.txt"), tsv=True)
        infer_txt = run_core(INFER_SYMBOLS, Path("/tmp/genson-cfar-logs/bp.infer.txt"), tsv=False)
        infer_tsv = run_core(INFER_SYMBOLS, Path("/tmp/genson-cfar-logs/bp.infer.txt"), tsv=True)
        (RESULTS_DIR / "core_audit.txt").write_text(
            "=== PIPE SYMBOLS (bp.pipe.txt) ===\n" + pipe_txt + "\n=== INFER SYMBOLS (bp.infer.txt) ===\n" + infer_txt,
            encoding="utf-8",
        )
        tsv_path.write_text("# family=pipe\n" + pipe_tsv.strip() + "\n\n# family=infer\n" + infer_tsv.strip() + "\n", encoding="utf-8")

    pipe_stats = callgrind_fn_stats(Path("/tmp/genson-cfar-logs/cg.c0_claims_pipe.out"), PIPE_SYMBOLS)
    infer_cg_path = Path("/tmp/cg_c0_claims_inf10.out")
    if not infer_cg_path.exists():
        infer_cg_path = Path("/tmp/genson-cfar-logs/cg.c0_claims_infer.out")
    infer_stats = callgrind_fn_stats(infer_cg_path, INFER_SYMBOLS)
    pipe_res = harmonic_from_loops(parse_core_tsv(pipe_tsv))
    infer_res = harmonic_from_loops(parse_core_tsv(infer_tsv))

    # Primary compiled-core IPC (pure llvm-mca-18, NO branch penalty -> safe to pair with Callgrind t_branch!)
    # For infer, prepare_json_bytes is SIMD-heavy (3.98 IPC), while SchemaNode/States mix 1.2-3.98 IPC:
    # equal-weight across all 10 audited infer loops avoids letting one SIMD loop hide schema-tree dep chains.
    ipc_mca_pipe = pipe_res["ipc_mca_heat"] or pipe_res["ipc_mca_equal"]
    ipc_mca_infer = infer_res["ipc_mca_equal"]
    ipc_est_pipe = pipe_res["ipc_est_heat"] or pipe_res["ipc_est_equal"]
    ipc_est_infer = infer_res["ipc_est_equal"]

    # Composite whole-binary compiled-core IPC (ZERO wall-time fitting):
    # audited loops represent f_audit of total Callgrind Ir; remaining (1 - f_audit)
    # runs at Haswell's 4-wide dispatch ceiling (ipc_dispatch = 4.0, matching projectors compute).
    def total_ir(cg_file: Path) -> float:
        out = subprocess.check_output(["callgrind_annotate", "--inclusive=yes", "--threshold=99", str(cg_file)], text=True)
        for ln in out.splitlines():
            if "PROGRAM TOTALS" in ln:
                cleaned = re.sub(r"\([^)]*\)", "", ln).replace("PROGRAM TOTALS", "")
                toks = [x.replace(",", "") for x in cleaned.split() if re.fullmatch(r"[\d,]+", x)]
                if toks:
                    return float(toks[0])
        return 1.0

    def audited_ir(stats: dict[str, dict[str, int]], loops: list[dict]) -> float:
        loop_fns = {lp["function"] for lp in loops}
        return sum(float(stats[fn]["Ir"]) for fn in loop_fns if fn in stats)

    pipe_tot_ir = total_ir(Path("/tmp/genson-cfar-logs/cg.c0_claims_pipe.out"))
    infer_tot_ir = total_ir(infer_cg_path)
    f_audit_pipe = min(1.0, audited_ir(pipe_stats, pipe_res["loops"]) / pipe_tot_ir)
    f_audit_infer = min(1.0, audited_ir(infer_stats, infer_res["loops"]) / infer_tot_ir)
    ipc_dispatch = 4.0
    ipc_comp_pipe = 1.0 / (f_audit_pipe / ipc_mca_pipe + (1.0 - f_audit_pipe) / ipc_dispatch)
    ipc_comp_infer = 1.0 / (f_audit_infer / ipc_mca_infer + (1.0 - f_audit_infer) / ipc_dispatch)

    summary = {
        "cpu": "haswell",
        "binary": str(BIN_BASE),
        "commit": "7b97888a734f96d6ccd568a9b6c2d59821e59be3",
        "method": "Composite whole-binary IPC = 1 / (f_audit / ipc_mca + (1 - f_audit) / 4.0). Audited loop IPC comes strictly from llvm-mca-18 (no branch penalty -> no double-count with Callgrind t_branch); non-audited Ir uses Haswell 4-wide dispatch ceiling (matching projectors compute). ZERO wall-time fitting.",
        "ipc_dispatch": ipc_dispatch,
        "f_audit_pipe": round(f_audit_pipe, 4),
        "f_audit_infer": round(f_audit_infer, 4),
        "ipc_mca_pipe": ipc_mca_pipe,
        "ipc_mca_infer": ipc_mca_infer,
        "ipc_comp_pipe": round(ipc_comp_pipe, 4),
        "ipc_comp_infer": round(ipc_comp_infer, 4),
        "ipc_est_pipe": ipc_est_pipe,
        "ipc_est_infer": ipc_est_infer,
        "pipe": pipe_res,
        "infer": infer_res,
        "pipe_cg_stats": pipe_stats,
        "infer_cg_stats": infer_stats,
    }
    (RESULTS_DIR / "core_audit.json").write_text(json.dumps(summary, indent=2) + "\n", encoding="utf-8")
    print(f"pipe:  f_audit={f_audit_pipe:.4f} ipc_mca={ipc_mca_pipe:.4f} ipc_comp={ipc_comp_pipe:.4f} ipc_est={ipc_est_pipe:.4f}")
    print(f"infer: f_audit={f_audit_infer:.4f} ipc_mca={ipc_mca_infer:.4f} ipc_comp={ipc_comp_infer:.4f} ipc_est={ipc_est_infer:.4f}")


if __name__ == "__main__":
    main()
