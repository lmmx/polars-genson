"""Validate immutable inputs and recompute the post-audit incremental comparison."""
from collections import defaultdict
from hashlib import sha256
from pathlib import Path
from statistics import median
import argparse
import json
import subprocess

ROOT = Path(__file__).resolve().parents[1]


def frozen():
    subprocess.run(["git", "diff", "--exit-code", "7658539", "--", "data",
                    "frozen_predictions.json", "INDEPENDENT-AUDIT.md", "MODEL-VS-ACTUAL.md"],
                   cwd=ROOT, check=True)
    hashes = json.loads((ROOT / "frozen_predictions.json").read_text())["baseline_receipts_sha256"]
    for name, expected in hashes.items():
        assert sha256((ROOT / "data" / name).read_bytes()).hexdigest() == expected
    old = json.loads((ROOT / "data/candidate_summary.json").read_text())
    for key, count in [("e2e_avro", 15), ("cold_pipe", 11)]:
        extra = {k for k, row in old[key].items() if all(x.startswith("base_") for x in row)}
        assert extra == {"syn_unify_hetero_200", "syn_many_unions_100"}
        assert len(old[key]) - len(extra) == count


def load(folder, name):
    groups = defaultdict(dict)
    for line in (folder / (name + ".jsonl")).read_text().splitlines():
        r = json.loads(line)
        key = r["consumer"], r["corpus"], r["threads"], r["native"]
        samples = groups[key].setdefault(r["arm"], [])
        assert len(samples) == r.get("round", 0), (name, key, r)
        samples.append(r)
    return groups


def compare(folder):
    frozen()
    verify = load(folder, "verify")
    assert len(verify) == 26 * 6 * 2
    hits = errors = rows = 0
    for k, arms in verify.items():
        assert set(arms) == {"base", "c1", "c2", "c3"}
        ref = arms["base"][0]
        assert ref["schema_bytes"] > 0
        for arm, (sample,) in arms.items():
            assert all(sample[x] == ref[x] for x in ref if x not in {"direct_arrow", "arm"}), (arm, k)
        if k[0] in ("pipe", "metadata"):
            if k[1].startswith("guard_"):
                assert arms["c3"][0]["direct_arrow"] == (k[1] == "guard_clean")
            hits += arms["c3"][0]["direct_arrow"]
            if ref["error"] is None:
                assert ref["decoded"] and ref["decode_bytes"] > 1
                rows += ref["decoded"]
            else:
                errors += 1
    print(f"# verified {len(verify)} cells, direct Arrow {hits}, pipeline errors {errors}, decoded rows {rows}")
    wall = load(folder, "wall")
    alloc = load(folder, "alloc")
    ir = load(folder, "ir")
    assert wall.keys() == alloc.keys()
    print("consumer,case,threads,arm,parent,wall_ms,cpu_ms,drain_ms,rss_MiB,allocs,bytes,peak_live,Ir_1T,"
          "wall_parent_pct,cpu_parent_pct,rss_parent_pct,bytes_parent_pct,ir_parent_pct,wall_base_pct,ir_base_pct,wins,n")
    for key, arms in sorted(wall.items()):
        consumer, name, width, native = key
        instr = ir[(consumer, name, 1, native)]
        assert arms.keys() == alloc[key].keys() == instr.keys()
        stats = {}
        for arm, samples in arms.items():
            assert len(samples) >= 8 and len(samples) % 2 == 0
            for r in samples + alloc[key][arm] + instr[arm]:
                expected = verify[(consumer, name, r["threads"], native)][arm][0]
                for col in ["processed", "decoded", "direct_arrow"]:
                    assert r[col] == expected[col], (key, arm, col)
                assert expected["error"] is None
            def med(col):
                return median(r[col] for r in samples)
            count, size, start, peak, end = alloc[key][arm][0]["heap"]
            assert count > 0 and size > 0 and peak >= max(start, end)
            stats[arm] = [med("wall_ns") / 1e6, med("cpu_us") / 1e3,
                          med("drain_ns") / 1e6, med("rss_kib") / 1024,
                          count, size, peak, instr[arm][0]["ir"]]
        for arm, s in stats.items():
            parent = dict(base="base", c1="base", c2="c1", c3="c2")[arm]
            def delta(i, ref=parent):
                return round((s[i] / stats[ref][i] - 1) * 100, 2)
            wins = sum(a["wall_ns"] < b["wall_ns"] for a, b in zip(arms[arm], arms[parent], strict=True))
            print(consumer, name, width, arm, parent, *(round(x, 4) for x in s),
                  *(delta(i) for i in (0, 1, 3, 5, 7)), delta(0, "base"), delta(7, "base"),
                  wins, len(arms[arm]), sep=",")


if __name__ == "__main__":
    p = argparse.ArgumentParser()
    p.add_argument("folder", type=Path, nargs="?")
    args = p.parse_args()
    compare(args.folder) if args.folder else frozen()
