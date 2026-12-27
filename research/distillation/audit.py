#!/usr/bin/env python3
"""Reproducible source-level & elaborated census for lean/Genson."""
from __future__ import annotations

import json
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
GENSON_DIR = ROOT / "lean" / "Genson"
LEAN_DIR = ROOT / "lean"

THM_RE = re.compile(
    r"^(?:@\[[^\]]*\]\s*)*(?:private\s+|protected\s+)?(?:noncomputable\s+)?(theorem|lemma)\b"
)
DEF_RE = re.compile(
    r"^(?:@\[[^\]]*\]\s*)*(?:private\s+|protected\s+)?(?:noncomputable\s+|partial\s+)?(def|abbrev|structure|inductive|class|instance)\b"
)
IMPORT_RE = re.compile(r"^(?:public\s+|meta\s+)*import\s+([A-Za-z0-9_.]+)")


def scan_module(path: Path) -> dict:
    text = path.read_text(encoding="utf-8")
    lines = text.splitlines()
    code_lines = 0
    thms = 0
    defs = 0
    imports = []
    in_block = False
    for line in lines:
        s = line.strip()
        if not in_block and s.startswith("/-"):
            if "-/" not in s[2:]:
                in_block = True
            continue
        if in_block:
            if "-/" in s:
                in_block = False
            continue
        if not s or s.startswith("--"):
            continue
        code_lines += 1
        im = IMPORT_RE.match(s)
        if im:
            imports.append(im.group(1))
        if THM_RE.match(s):
            thms += 1
        elif DEF_RE.match(s):
            defs += 1
    return {
        "module": f"Genson.{path.stem}",
        "file": str(path.relative_to(ROOT)),
        "lines": len(lines),
        "code_lines": code_lines,
        "theorem_or_lemma": thms,
        "def_like": defs,
        "direct_imports": imports,
        "mathlib_imports": [m for m in imports if m.startswith("Mathlib")],
    }


def main() -> None:
    modules = sorted(GENSON_DIR.glob("*.lean"))
    per_mod = [scan_module(p) for p in modules]
    mathlib_direct = sorted({m for mod in per_mod for m in mod["mathlib_imports"]})
    totals = {
        "modules": len(per_mod),
        "lines": sum(m["lines"] for m in per_mod),
        "code_lines": sum(m["code_lines"] for m in per_mod),
        "theorem_or_lemma": sum(m["theorem_or_lemma"] for m in per_mod),
        "def_like": sum(m["def_like"] for m in per_mod),
        "distinct_direct_mathlib_imports": len(mathlib_direct),
        "direct_mathlib_imports": mathlib_direct,
    }

    out_prefix = sys.argv[1] if len(sys.argv) > 1 else None
    report = {"source_totals": totals, "modules": per_mod}

    # Run AuditEnv if built
    try:
        res = subprocess.run(
            ["lake", "env", "lean", "--run", "AuditEnv.lean", "json"],
            cwd=LEAN_DIR,
            capture_output=True,
            text=True,
            check=True,
        )
        elab_json = json.loads(res.stdout.strip().splitlines()[-1])
        report["elaborated"] = elab_json
        if out_prefix:
            ax_res = subprocess.run(
                ["lake", "env", "lean", "--run", "AuditEnv.lean", "axioms"],
                cwd=LEAN_DIR,
                capture_output=True,
                text=True,
                check=True,
            )
            Path(f"{out_prefix}_axioms.txt").write_text(ax_res.stdout, encoding="utf-8")
    except subprocess.CalledProcessError as exc:
        report["elaborated_error"] = (exc.stderr or exc.stdout)[-2000:]

    payload = json.dumps(report, indent=2) + "\n"
    if out_prefix:
        Path(f"{out_prefix}_census.json").write_text(payload, encoding="utf-8")
    else:
        print(payload, end="")


if __name__ == "__main__":
    main()
