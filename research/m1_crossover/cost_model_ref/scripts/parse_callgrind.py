#!/usr/bin/env python3
"""Parse valgrind callgrind --cache-sim=yes --branch-sim=yes output into structured JSON."""

from __future__ import annotations

import json
import re
import subprocess
import sys
from pathlib import Path

STAGES = [
    "rows", "merge", "write_schema", "rewrite", "materialise", "reorder", "avro", "normalise",
    "stage_parquet_read", "stage_extract", "stage_decode", "stage_conform",
]

# Event columns reported by callgrind_annotate --inclusive=yes
# Example header: Ir Dr Dw I1mr D1mr D1mw ILmr DLmr DLmw Bc Bcm Bi Bim
def parse_callgrind(cg_file: Path, top_n: int = 40) -> dict:
    # Inclusive for stage totals
    inc_out = subprocess.check_output(
        ["callgrind_annotate", "--inclusive=yes", "--threshold=99", str(cg_file)],
        text=True,
    )
    exc_out = subprocess.check_output(
        ["callgrind_annotate", "--inclusive=no", "--threshold=99", str(cg_file)],
        text=True,
    )

    def parse_header(text: str) -> list[str]:
        for line in text.splitlines():
            if line.strip().startswith("Ir") and "Dr" in line:
                return line.strip().split()
        return ["Ir"]

    def parse_totals(text: str, cols: list[str]) -> dict[str, int]:
        for line in text.splitlines():
            if "PROGRAM TOTALS" in line:
                cleaned = re.sub(r"\([^)]*\)", "", line).replace("PROGRAM TOTALS", "")
                vals = [int(x.replace(",", "")) for x in cleaned.split() if re.fullmatch(r"[\d,]+", x)]
                return {c: vals[i] for i, c in enumerate(cols) if i < len(vals)}
        return {}

    def parse_rows(text: str, cols: list[str]) -> list[tuple[dict[str, int], str]]:
        rows = []
        for line in text.splitlines():
            if not re.match(r"^\s*[\d,.]", line) or "PROGRAM TOTALS" in line or "file:function" in line:
                continue
            cleaned = re.sub(r"\([^)]*\)", "", line)
            parts = cleaned.split()
            if len(parts) <= len(cols):
                continue
            try:
                vals = [int(parts[i].replace(",", "")) for i in range(len(cols))]
            except ValueError:
                continue
            func = " ".join(parts[len(cols):])
            rows.append(({cols[i]: vals[i] for i in range(len(cols))}, func))
        return rows

    cols = parse_header(inc_out)
    totals = parse_totals(inc_out, cols)
    inc_rows = parse_rows(inc_out, cols)
    exc_rows = parse_rows(exc_out, cols)

    stage_costs = {}
    for st in STAGES:
        pat = (
            rf"genson_core::phase::{st}(::<|$)"
            if not st.startswith("stage_")
            else rf"cost_bench::{st}(::<|$)"
        )
        best = None
        for ev, fn in inc_rows:
            fn_name = fn.split(":", 1)[-1] if ":" in fn and not fn.startswith("<") else fn
            # Strip trailing [binary]
            fn_name = re.sub(r"\s+\[.*\]$", "", fn_name)
            if "'2" in fn_name:
                continue
            if re.search(pat, fn_name):
                if best is None or ev["Ir"] > best["Ir"]:
                    best = ev
        if best is not None:
            stage_costs[st] = best

    top_exclusive = [
        {"fn": re.sub(r"\s+\[.*\]$", "", fn), "events": ev}
        for ev, fn in exc_rows[:top_n]
    ]
    return {
        "columns": cols,
        "totals": totals,
        "stages": stage_costs,
        "top_exclusive": top_exclusive,
    }


def main() -> None:
    res = parse_callgrind(Path(sys.argv[1]))
    print(json.dumps(res, indent=2))


if __name__ == "__main__":
    main()
