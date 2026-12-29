"""Recheck the original L1 receipts without running the experiment. Run at repo root."""

import csv
import hashlib
import json
import statistics
from pathlib import Path
import subprocess
from collections import defaultdict

CODE = "c794551d4c54b9da58cde74e8719993f6ea32fd1"
CLOSURE = "c033a83072bc3988013b69c4d5ecc243172501ac"
S1 = "43610e9329c902dcc310bcc578c5e960a3cf8623"
STREAM = "19ca775a22d909da1d0a8bf1003edce237d91b57"
FROZEN = "pr336_summary"
CURRENT = "pr336_head_43610e9"
L1 = "DirectSlot_L1_only"


def git(*args):
    return subprocess.check_output(["git", *args])


def receipt(path, sha):
    raw = git("show", f"{CLOSURE}:research/exact_ir/{path}")
    assert hashlib.sha256(raw).hexdigest() == sha, path
    return raw


def groups(rows, keys, count, arms, arm="arm"):
    table = defaultdict(dict)
    for row in rows:
        key = tuple(row[k] for k in keys)
        assert row[arm] not in table[key], key
        table[key][row[arm]] = row
    assert len(table) == count
    for key, group in table.items():
        assert group.keys() == arms, key
    return table


def parity(group, keys):
    assert len({tuple(row[key] for key in keys) for row in group.values()}) == 1


def audit(data):
    arms = {"baseline_master", FROZEN, L1}
    cg = groups(data["callgrind"], ["slice"], 13, arms)
    for (name,), group in cg.items():
        p, d = group[FROZEN], group[L1]
        # Includes the stricter 13/13 result and the G1 branch guard.
        assert d["Ir"] < p["Ir"] and d["Bm"] < p["Bm"], name
        if name == "churn_giant_16":
            assert d["Ir"] <= 0.95 * p["Ir"], name

    for suite, n, ref in [
        ("closure_panel", 43, FROZEN),
        ("new_blind", 34, FROZEN),
        ("pr336_head_43610e9_churn", 21, CURRENT),
    ]:
        cells = groups(data[suite], ["workload", "threads"], n, arms | {ref})
        ratios = []
        slower = []
        for (name, t), group in cells.items():
            parity(group, ["rows", "bytes", "json_schema_hash", "avro_schema_hash", "arrow_hash"])
            for r in group.values():
                assert r["full_wall_ms"] >= r["return_wall_ms"] > 0, (name, t)
                assert r["phase_medians"]["drop_work_ms"] >= 0
                assert r["phase_medians"]["drop_drain_ms"] >= 0
            p, d = group[ref], group[L1]
            pw, dw = p["full_wall_ms"], d["full_wall_ms"]
            ratios.append(dw / pw)
            if dw > 1.02 * pw:
                slower.append(f"{name}/{t}T")
            if name in {"pr336_mixed", "adv_shuffled_order", "pr336_php_empties"}:
                assert dw <= 1.05 * pw + 0.2, (name, t)
            if name == "churn_giant":
                assert dw <= pw and d["total_alloc_mb"] <= p["total_alloc_mb"], (name, t)
            if t == 2 and name in {"wd_r90_claims", "wd_c0_claims", "blind_r70_claims", "blind_s90_claims"}:
                assert dw <= 1.05 * pw + 0.3, name
            assert d["peak_live_mb"] <= p["peak_live_mb"] + 0.5, (name, t)
            assert d["peak_rss_mb"] <= 1.05 * p["peak_rss_mb"] + 3, (name, t)
            if p["total_alloc_mb"] >= 0.5:
                assert d["total_alloc_mb"] <= p["total_alloc_mb"] + 0.2, (name, t)
            expected = name in {
                "churn_giant", "churn_records", "late_churn", "small_block_churn_500",
                "nb_giant_churn_strings", "nb_giant_churn_mixed_late",
            }
            assert d["phase_medians"]["fell_back"] is expected, (name, t)
            if suite == "new_blind":
                assert dw <= 1.08 * pw + 0.3, (name, t)
        gm = statistics.geometric_mean(ratios)
        if suite == "new_blind":
            assert len({name for name, _ in cells}) == 16 and gm < 1
        print(suite, ref, n, f"full wall {gm - 1:+.2%}", "over +2%", *slower)


def smoke():
    """Check observed dispatch and complete lifetimes independently of the timing thresholds."""
    with Path(__file__).with_name("lifetime.tsv").open() as f:
        cells = groups(csv.DictReader(f, delimiter="\t"), ["workload", "threads"],
                       43, {STREAM[:8], S1[:8], CODE[:8]}, arm="commit")
    refusals = {"churn_giant", "churn_records", "late_churn", "small_block_churn_500",
                "nb_giant_churn_strings", "nb_giant_churn_mixed_late"}
    for (name, threads), group in cells.items():
        parity(group, ["avro_hash"])
        for rev, r in group.items():
            expected = rev != STREAM[:8] and name not in refusals
            assert r["in_place"] == str(expected).lower(), (rev, name, threads)
            assert float(r["full_wall_ms"]) >= float(r["return_wall_ms"]) > 0
            for metric in ("total_allocs", "total_alloc_mb", "peak_live_mb", "peak_rss_mb"):
                assert float(r[metric]) > 0, (metric, name, threads)
            assert float(r["drop_work_ms"]) > 0 and float(r["drop_drain_ms"]) >= 0
    print("Lifetime samples and routing checked for", len(cells), "cells at three revisions")


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Run with Python assertions enabled")
    head = git("rev-parse", "HEAD").decode().strip()
    git("merge-base", "--is-ancestor", STREAM, S1)
    git("merge-base", "--is-ancestor", S1, head)
    git("merge-base", "--is-ancestor", CODE, head)
    git("diff", "--exit-code", CODE, head, "--", ".", ":(exclude)docs/journal/*")
    git("diff", "--exit-code", head, "--", ".", ":(exclude)docs/journal/*")
    print("Checking scope at", head)
    assert set(git("diff", "--name-only", S1, head, "--", "genson-core").decode().splitlines()) == {
        "genson-core/src/genson_rs/summary.rs", "genson-core/src/schema.rs", "genson-core/src/tests/in_place.rs"
    }
    git("diff", "--exit-code", S1, head, "--", ".", ":(exclude)docs/journal/*", ":(exclude)genson-core/*")
    # The only allowed change to dispatch is the single-worker drop.
    schema = ":genson-core/src/schema.rs"
    before = git("show", S1 + schema)
    after = git("show", head + schema)
    assert after == before.replace(b"        rayon::spawn(move || drop(summary));", b"""        // With one worker there is no other thread to overlap the drop with.
        if rayon::current_num_threads() == 1 {
            drop(summary);
        } else {
            rayon::spawn(move || drop(summary));
        }""")
    smoke()
    receipt("PR336-L1-CLOSURE-FREEZE.md", "11df7169d4b151b80e0cf8460ffa7d54f0a6dda16d263793e6b7eaa3731923a7")
    receipt("data/l1_ablation.json", "ef5100fd2349db8db03e58c04d3e7898396e53f56218bd468fc64602b7f84d19")
    old = receipt("data/pr336_blind.tsv", "89b0ccb7b3815381a848963d5a98bece5a194d4bc1a99afd5e5c779bc36fe564")
    previous = groups(csv.DictReader(old.decode().splitlines(), delimiter="\t"), ["workload", "threads"],
                      42, {"baseline_master", FROZEN, L1})
    for cell in previous.values():
        parity(cell, ["rows", "bytes", "json_hash", "avro_hash", "arrow_hash"])
    print("Original qualification blind cells", len(previous))
    print("Replaying historical guards at", CLOSURE)
    audit(json.loads(receipt("data/l1_closure_verify.json", "88f521dce19a737cb781b766f9dfdc17233609e857c0458da8d30c8c0fac99df")))
