#!/usr/bin/env python3
"""Peer 1 full-coverage compiled-core IPC auditor for v2.2.

Replaces v2.1's 4.37%-coverage 6-symbol hand-picked audit with automatic
exclusive-Ir top-N profiling covering >= 80-85% of dynamic binary instructions,
using `projectors core --cpu haswell --func-body` (llvm-mca-18) so loop-free
hot functions (`Dag::term`, `SchemaNode::add_object`, etc.) are audited too.

ZERO wall-time fitting; caches llvm-mca-18 outputs by (binary_sha256, symbol).
"""

from __future__ import annotations

import hashlib
import json
import re
import subprocess
import sys
from pathlib import Path

BIN_PROJ = Path("/tmp/genson-cfar-target-proj/release/projectors")
CACHE_PATH = Path("/tmp/genson-cfar-v2-2-logs/mca_cache_v2.json")

# Known hand-vectorized libc SIMD routines (memchr/memcpy/memset/memcmp)
LIBC_SIMD_PATTERNS = ("__memmove", "__memcpy", "__memchr", "__memset", "__memcmp", "memcpy", "memmove", "memchr", "memset")


def file_sha256(p: Path) -> str:
    h = hashlib.sha256()
    with p.open("rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()[:16]


def load_cache() -> dict[str, dict]:
    if CACHE_PATH.exists():
        try:
            return json.loads(CACHE_PATH.read_text(encoding="utf-8"))
        except Exception:
            return {}
    return {}


def save_cache(cache: dict[str, dict]) -> None:
    CACHE_PATH.parent.mkdir(parents=True, exist_ok=True)
    CACHE_PATH.write_text(json.dumps(cache, indent=2) + "\n", encoding="utf-8")


def parse_cg_exclusive_funcs(cg_file: Path) -> tuple[int, list[dict]]:
    """Parse exclusive Ir per function from callgrind_annotate --inclusive=no."""
    out = subprocess.check_output(
        ["callgrind_annotate", "--inclusive=no", "--auto=no", "--threshold=99.5", str(cg_file)],
        text=True,
    )
    cols = ["Ir"]
    for ln in out.splitlines():
        st = ln.strip()
        if st.startswith("Ir") and "Dr" in st:
            cols = st.split()
            break
    total_ir = 0
    funcs: list[dict] = []
    # Example line:
    # 12,345,678 (15.23%)  ...  file:func [/path/to/bin]
    line_re = re.compile(r"^\s*([\d,]+)\s+\([\d.]+%\).*?\s+(\S+:\S.*?|\?\?\?:.+?)\s+\[([^\]]+)\]\s*$")
    for ln in out.splitlines():
        if "PROGRAM TOTALS" in ln:
            cleaned = re.sub(r"\([^)]*\)", "", ln).replace("PROGRAM TOTALS", "")
            toks = [x.replace(",", "") for x in cleaned.split() if re.fullmatch(r"[\d,]+", x)]
            if toks:
                total_ir = int(toks[0])
            continue
        # Extract Ir (first column) and trailing [obj]
        m_obj = re.search(r"\[([^\]]+)\]\s*$", ln)
        if not m_obj:
            continue
        obj = m_obj.group(1)
        prefix = ln[: m_obj.start()].rstrip()
        # Find where numeric columns end and symbol begins
        # Numeric tokens are digits/commas/dots or (xx.xx%)
        toks = prefix.split()
        if not toks or not re.fullmatch(r"[\d,]+", toks[0]):
            continue
        ir = int(toks[0].replace(",", ""))
        if ir <= 0:
            continue
        # Advance past all event columns (each event is number or '.', optionally followed by '(pct%)')
        idx = 0
        ncols_seen = 0
        while idx < len(toks) and ncols_seen < len(cols):
            t = toks[idx]
            if re.fullmatch(r"[\d,]+|\.", t):
                ncols_seen += 1
                idx += 1
                if idx < len(toks) and re.fullmatch(r"\([\d.]+%\)", toks[idx]):
                    idx += 1
            else:
                break
        sym_raw = " ".join(toks[idx:]).strip()
        if not sym_raw:
            continue
        # Strip leading sourcefile: prefix (careful with Rust :: paths!)
        # callgrind_annotate formats as `<filepath>:<func_name>` where filepath has no `::`
        # e.g. `/rustc/.../slice.rs:core::slice::...` or `???:func`
        if ":" in sym_raw:
            # Find first ':' not followed by ':'
            pos = -1
            for i in range(len(sym_raw)):
                if sym_raw[i] == ":" and (i + 1 >= len(sym_raw) or sym_raw[i + 1] != ":") and (i == 0 or sym_raw[i - 1] != ":"):
                    pos = i
                    break
            func = sym_raw[pos + 1 :].strip() if pos >= 0 else sym_raw
        else:
            func = sym_raw
        # Strip callgrind recursion suffix like '2
        func = re.sub(r"'\d+$", "", func).strip()
        funcs.append({"ir": ir, "obj": obj, "func": func})
    funcs.sort(key=lambda x: x["ir"], reverse=True)
    return total_ir, funcs


def parse_core_tsv(txt: str) -> dict[str, list[dict]]:
    by_fn: dict[str, list[dict]] = {}
    header: list[str] | None = None
    for ln in txt.splitlines():
        if not ln.strip() or ln.startswith("#"):
            continue
        parts = ln.split("\t")
        if header is None and parts[0] in ("function", "symbol", "fn"):
            header = parts
            continue
        if header is not None and len(parts) >= len(header):
            row = {header[i]: parts[i] for i in range(len(header))}
            by_fn.setdefault(row["function"], []).append(row)
    return by_fn


def run_mca_batch(binary: Path, funcs: list[str]) -> dict[str, dict]:
    """Run `projectors core --cpu haswell --func-body --tsv` for a list of demangled symbols."""
    uniq = list(dict.fromkeys(f for f in funcs if f and not re.fullmatch(r"0x[0-9a-fA-F]+", f)))
    out: dict[str, dict] = {
        f: {"ok": False, "ipc_mca": 0.0, "n_blocks": 0, "bottleneck": "hex_addr"}
        for f in funcs
        if re.fullmatch(r"0x[0-9a-fA-F]+", f or "")
    }
    if not uniq:
        return out
    cmd = [str(BIN_PROJ), "core", "--cpu", "haswell", "--func-body", "--tsv", str(binary), *uniq]
    p = subprocess.run(cmd, capture_output=True, text=True)
    if (p.returncode != 0 or not p.stdout.strip()) and len(uniq) > 1:
        # Isolate any failing symbol so one bad symbol never poisons the batch cache
        for f in uniq:
            out.update(run_mca_batch(binary, [f]))
        return out
    by_fn = parse_core_tsv(p.stdout)
    for q in uniq:
        # Match exact or substring returned by projectors core
        rows = by_fn.get(q)
        if not rows:
            for k, v in by_fn.items():
                if q in k or k in q:
                    rows = v
                    break
        if not rows:
            out[q] = {"ok": False, "ipc_mca": 0.0, "n_blocks": 0, "bottleneck": "unmatched"}
            continue
        w_sum = 0.0
        c_sum = 0.0
        bns = []
        for r in rows:
            try:
                ipi = float(r.get("insns_per_iter", "0"))
                mc = float(r.get("mca_cycles", "0"))
                bi = float(r.get("body_insns", r.get("insns_per_iter", "0")))
            except ValueError:
                continue
            if bi > 0 and ipi > 0 and mc > 0:
                loop_ipc = ipi / mc
                w_sum += bi
                c_sum += bi / loop_ipc
                bns.append(r.get("bottleneck", ""))
        if c_sum > 0:
            out[q] = {
                "ok": True,
                "ipc_mca": round(w_sum / c_sum, 4),
                "n_blocks": len(rows),
                "insns": round(w_sum, 1),
                "mca_cyc": round(c_sum, 2),
                "bottleneck": bns[0] if bns else "",
            }
        else:
            out[q] = {"ok": False, "ipc_mca": 0.0, "n_blocks": len(rows), "bottleneck": "zero_mca"}
    return out


def audit_binary_profile(
    binary: Path,
    cg_file: Path,
    eff_width: float = 4.0,
    target_coverage: float = 0.85,
    max_funcs: int = 35,
) -> dict:
    total_ir, funcs = parse_cg_exclusive_funcs(cg_file)
    bin_name = binary.name
    bin_sha = file_sha256(binary)

    bin_funcs = [f for f in funcs if bin_name in f["obj"]]
    ext_funcs = [f for f in funcs if bin_name not in f["obj"]]
    bin_ir_total = sum(f["ir"] for f in bin_funcs)
    ext_ir_total = sum(f["ir"] for f in ext_funcs)
    ext_simd_ir = sum(
        f["ir"] for f in ext_funcs if any(p in f["func"] for p in LIBC_SIMD_PATTERNS)
    )

    # Select top functions covering target_coverage of binary Ir
    selected = []
    cum = 0
    for f in bin_funcs:
        if len(selected) >= max_funcs:
            break
        selected.append(f)
        cum += f["ir"]
        if bin_ir_total > 0 and cum / bin_ir_total >= target_coverage:
            break

    cache = load_cache()
    bcache = cache.setdefault(bin_sha, {})
    missing = list(dict.fromkeys(f["func"] for f in selected if f["func"] not in bcache))
    if missing:
        res = run_mca_batch(binary, missing)
        bcache.update(res)
        save_cache(cache)

    audited_ir = 0
    audited_cyc = 0.0
    audited_rows = []
    for f in selected:
        info = bcache.get(f["func"], {"ok": False, "ipc_mca": 0.0})
        if info.get("ok") and info.get("ipc_mca", 0.0) > 0:
            raw_ipc = float(info["ipc_mca"])
            eff_ipc = min(raw_ipc, eff_width)
            audited_ir += f["ir"]
            audited_cyc += f["ir"] / eff_ipc
            audited_rows.append({
                "func": f["func"],
                "ir": f["ir"],
                "ir_pct": round(f["ir"] / max(total_ir, 1) * 100.0, 2),
                "raw_mca_ipc": raw_ipc,
                "eff_mca_ipc": round(eff_ipc, 4),
                "n_blocks": info.get("n_blocks", 0),
                "bottleneck": info.get("bottleneck", ""),
            })

    ipc_audited = (audited_ir / audited_cyc) if audited_cyc > 0 else 2.2
    # Unaudited binary tail uses the workload's audited harmonic mean (NOT 4.0!);
    # libc SIMD routines (memcpy/memchr/memset) run near eff_width; other ext uses ipc_audited.
    un_bin_ir = max(0, bin_ir_total - audited_ir)
    other_ext_ir = max(0, ext_ir_total - ext_simd_ir)
    total_accounted_ir = audited_ir + un_bin_ir + ext_simd_ir + other_ext_ir
    tot_cyc = (
        audited_cyc
        + un_bin_ir / ipc_audited
        + ext_simd_ir / eff_width
        + other_ext_ir / ipc_audited
    )
    ipc_composite = (total_accounted_ir / tot_cyc) if tot_cyc > 0 else ipc_audited

    return {
        "binary": str(binary),
        "binary_sha": bin_sha,
        "cg_file": str(cg_file),
        "total_ir": total_ir,
        "bin_ir_frac": round(bin_ir_total / max(total_ir, 1), 4),
        "audited_ir": audited_ir,
        "f_audit_total": round(audited_ir / max(total_ir, 1), 4),
        "f_audit_binary": round(audited_ir / max(bin_ir_total, 1), 4),
        "ext_simd_frac": round(ext_simd_ir / max(total_ir, 1), 4),
        "eff_width_cap": eff_width,
        "ipc_audited": round(ipc_audited, 4),
        "ipc_composite": round(ipc_composite, 4),
        "n_funcs_audited": len(audited_rows),
        "top_funcs": audited_rows[:20],
    }


def main() -> None:
    if len(sys.argv) < 3:
        print("usage: core_audit_v2_2.py <binary> <cg.out> [out.json]", file=sys.stderr)
        sys.exit(2)
    res = audit_binary_profile(Path(sys.argv[1]), Path(sys.argv[2]))
    if len(sys.argv) >= 4:
        Path(sys.argv[3]).write_text(json.dumps(res, indent=2) + "\n", encoding="utf-8")
    print(
        f"core_audit_v2_2: total_ir={res['total_ir']:,} "
        f"f_audit_total={res['f_audit_total']*100:.1f}% f_audit_bin={res['f_audit_binary']*100:.1f}% "
        f"n_funcs={res['n_funcs_audited']} ipc_audited={res['ipc_audited']:.3f} ipc_composite={res['ipc_composite']:.3f}"
    )


if __name__ == "__main__":
    main()
