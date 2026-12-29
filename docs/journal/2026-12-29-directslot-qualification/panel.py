"""Resolve the published workload definitions and preserve all suite aliases."""

from collections import defaultdict
import csv
from pathlib import Path
from textwrap import dedent

from build import git, IR

SUITES = ("l1_closure_panel", "l1_new_blind", "l1_pr336_head_churn", "pr336_blind")
WATCH = {
    ("pr336_mixed", 1),
    ("pr336_mixed", 4),
    ("pr336_php_empties", 4),
    ("nb_giant_churn_strings", 4),
    ("late_churn", 4),
    ("small_block_churn_500", 16),
    ("blind_pr336_nested", 1),
}


def archived(name):
    return git("show", f"{IR}:research/exact_ir/{name}").decode()


def panels():
    text = archived("scripts/run_l1_closure_verify.py")
    old = archived("scripts/run_pr336_qualify.py")
    ctx = {"DATA": "."}

    class Paths(dict):
        def __missing__(self, key):
            return key + ".ndjson"

    ctx["nb_paths"] = Paths()
    # Only the two pinned blocks of tuple declarations, never the old benchmarks.
    exec(
        dedent(
            text[text.index("    closure_workloads = [") : text.index("    closure_rows = run_interleaved")]
        ),
        ctx,
    )
    exec(old[old.index("BLIND_WORKLOADS = [") : old.index("CG_SLICES:")], ctx)
    cells = {}
    aliases = defaultdict(list)
    for suite, var, count in zip(
        SUITES,
        ("closure_workloads", "new_blind_workloads", "pr336_head_churn_workloads", "BLIND_WORKLOADS"),
        (43, 34, 21, 42),
        strict=True,
    ):
        records = csv.DictReader(archived("data/" + suite + ".tsv").splitlines(), delimiter="\t")
        hist = {(r["workload"], int(r["threads"])): r for r in records if r["arm"] == "baseline_master"}
        assert len(hist) == count
        for name, path, col, mode, rounds, threads in ctx[var]:
            for t in threads:
                row = hist.pop((name, t))
                ref = [row[k] for k in ("json_hash", "avro_hash", "arrow_hash")]
                key = (Path(path).name, col, mode, t)
                cell = cells.setdefault(
                    key,
                    dict(
                        name=name,
                        file=key[0],
                        col=col,
                        mode=mode,
                        t=t,
                        rounds=3 if var == "BLIND_WORKLOADS" else rounds,
                        rows=int(row["rows"]),
                        bytes=int(row["bytes"]),
                        hashes=ref,
                    ),
                )
                assert [cell[k] for k in ("rows", "bytes", "hashes")] == [
                    int(row["rows"]),
                    int(row["bytes"]),
                    ref,
                ]
                aliases[cell["name"], t].append((suite, name))
        assert not hist
    cg = [
        dict(name=n, file=Path(p).name, col=c, mode=m, limit=l, t=1) for n, p, c, m, l in ctx["cg_slices"]
    ]
    assert len(cells) == 109 and len(cg) == 13
    return list(cells.values()), aliases, cg


def locate(base, cell):
    name = cell["file"]
    if name == "pp_claims_200.ndjson":
        return Path("genson-cli/tests/data/claims_fixture_x30.jsonl").resolve()
    if name == "c0_claims_20.ndjson":
        name = "c0.parquet"  # same load_rows, take first 20 non-null rows
    return base / ("bench-data" if name.endswith(".parquet") else "inputs") / name
