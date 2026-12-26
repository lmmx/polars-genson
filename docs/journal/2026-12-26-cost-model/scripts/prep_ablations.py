#!/usr/bin/env python3
"""Prepare isolated ablation corpora into /tmp/perf-swarm-5-data/ablations/ (never edits source data):
- M1 map-path key collapse on c0 claims (200 rows), s30 claims (200 rows), pp_claims (30 rows)
  by rewriting keys at Wikidata's 11 map paths to "*" (matching 5d32c9a collapse.py methodology).
- M2 outer JSON array blob checks.
"""

from __future__ import annotations

import json
from pathlib import Path

import polars as pl

DATA_ROOT = Path("/tmp/perf-swarm-5-data")
BENCH_DATA = DATA_ROOT / "bench-data"
SYNTH_DIR = DATA_ROOT / "synth"
ABL_DIR = DATA_ROOT / "ablations"


def collapse_snaks_obj(snaks: object) -> object:
    if not isinstance(snaks, dict):
        return snaks
    return {"*": [collapse_snak(s) for st_list in snaks.values() if isinstance(st_list, list) for s in st_list]}


def collapse_dv(dv: object) -> object:
    if not isinstance(dv, dict):
        return dv
    # Note: labels / property-labels / unit-labels are map paths in philippesaade format
    out = dict(dv)
    for k in ("labels", "property-labels", "unit-labels"):
        if k in out and isinstance(out[k], dict):
            out[k] = {"*": v for v in out[k].values()}
    return out


def collapse_snak(snak: object) -> object:
    if not isinstance(snak, dict):
        return snak
    out = dict(snak)
    if "datavalue" in out:
        out["datavalue"] = collapse_dv(out["datavalue"])
    return out


def collapse_claims_row(text: str) -> str:
    obj = json.loads(text)
    if not isinstance(obj, dict):
        return text
    # Top-level claims object is a map of property -> list[statement]
    collapsed_stmts = []
    for st_list in obj.values():
        if not isinstance(st_list, list):
            continue
        for st in st_list:
            if not isinstance(st, dict):
                continue
            nst = dict(st)
            if "mainsnak" in nst:
                nst["mainsnak"] = collapse_snak(nst["mainsnak"])
            if "qualifiers" in nst and isinstance(nst["qualifiers"], dict):
                nst["qualifiers"] = collapse_snaks_obj(nst["qualifiers"])
            if "references" in nst and isinstance(nst["references"], list):
                nrefs = []
                for ref in nst["references"]:
                    if isinstance(ref, dict):
                        nr = dict(ref)
                        if "snaks" in nr and isinstance(nr["snaks"], dict):
                            nr["snaks"] = collapse_snaks_obj(nr["snaks"])
                        nrefs.append(nr)
                nst["references"] = nrefs
            collapsed_stmts.append(nst)
    return json.dumps({"*": collapsed_stmts}, separators=(",", ":"))


def collapse_parquet_slice(src: Path, dst: Path, col: str, limit: int) -> dict:
    rows = pl.read_parquet(src, columns=[col])[col].drop_nulls().head(limit).to_list()
    orig_bytes = sum(len(r.encode("utf-8")) for r in rows)
    c_rows = [collapse_claims_row(r) for r in rows]
    c_bytes = sum(len(r.encode("utf-8")) for r in c_rows)
    dst.write_text("\n".join(c_rows) + "\n", encoding="utf-8")
    return {"rows": len(rows), "orig_bytes": orig_bytes, "collapsed_bytes": c_bytes, "dst": str(dst)}


def main() -> None:
    ABL_DIR.mkdir(parents=True, exist_ok=True)
    info = {
        "c0_200_collapsed": collapse_parquet_slice(BENCH_DATA / "c0.parquet", ABL_DIR / "c0_200_collapsed.ndjson", "claims", 200),
        "s30_200_collapsed": collapse_parquet_slice(BENCH_DATA / "s30.parquet", ABL_DIR / "s30_200_collapsed.ndjson", "claims", 200),
        "pp_30_collapsed": collapse_parquet_slice(SYNTH_DIR / "pp_claims_200.parquet", ABL_DIR / "pp_30_collapsed.ndjson", "claims", 30),
    }
    print(json.dumps(info, indent=2))


if __name__ == "__main__":
    main()
