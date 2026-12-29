"""Validate immutable inputs and recompute the post-audit incremental comparison."""

import argparse
import json
import lzma
import subprocess
from collections import defaultdict
from hashlib import sha256
from pathlib import Path
from statistics import median

from lifetime import CASES, DECLINES, GUARDS, timed_cases

PARENTS = {"base": "base", "c1": "base", "c2": "c1", "c3": "c2", "record": "base"}

ROOT = Path(__file__).resolve().parents[1]


def frozen():
    subprocess.run(
        [
            "git",
            "diff",
            "--exit-code",
            "7658539",
            "--",
            "data",
            "frozen_predictions.json",
            "INDEPENDENT-AUDIT.md",
            "MODEL-VS-ACTUAL.md",
        ],
        cwd=ROOT,
        check=True,
    )
    hashes = json.loads((ROOT / "frozen_predictions.json").read_text())[
        "baseline_receipts_sha256"
    ]
    for name, expected in hashes.items():
        assert sha256((ROOT / "data" / name).read_bytes()).hexdigest() == expected
    old = json.loads((ROOT / "data/candidate_summary.json").read_text())
    for key, count in [("e2e_avro", 15), ("cold_pipe", 11)]:
        extra = {
            k for k, row in old[key].items() if all(x.startswith("base_") for x in row)
        }
        assert extra == {"syn_unify_hetero_200", "syn_many_unions_100"}
        assert len(old[key]) - len(extra) == count


def load(folder, name):
    groups = defaultdict(dict)
    path = folder / (name + ".jsonl")
    raw = (
        path.read_text()
        if path.exists()
        else lzma.decompress(Path(str(path) + ".xz").read_bytes()).decode()
    )
    order = defaultdict(list)
    for line in raw.splitlines():
        r = json.loads(line)
        key = r["consumer"], r["corpus"], r["threads"], r["native"]
        samples = groups[key].setdefault(r["arm"], [])
        assert len(samples) == r.get("round", 0), (name, key, r)
        samples.append(r)
        if name == "wall":
            order[key].append(r["arm"])
    for key, observed in order.items():
        first = list(groups[key])
        assert observed == (first + first[::-1]) * (
            len(observed) // (2 * len(first))
        ), key
    return groups


def load_binaries(folder):
    for line in (folder / "binaries.jsonl").read_text().splitlines():
        r = json.loads(line)
        path = folder / r["arm"]
        if path.exists():
            assert sha256(path.read_bytes()).hexdigest() == r["sha256"]
        yield r["arm"]


def verify_campaign(folder):
    verify = load(folder, "verify")
    corpora = {k[1] for k in verify}
    assert len(corpora) == 26 and set(GUARDS) <= corpora
    assert set(verify) == {
        (consumer, corpus, t, native)
        for consumer in CASES
        for corpus in corpora
        for t in [1, 4]
        for native in ([0, 1] if consumer in ("pipe", "metadata") else [0])
    }
    candidate = "record" in next(iter(verify.values()))
    expected_arms = {"base", "record"} if candidate else {"base", "c1", "c2", "c3"}
    binaries = list(load_binaries(folder))
    assert len(binaries) == 2 * len(expected_arms)
    assert set(binaries) == expected_arms | {arm + "-alloc" for arm in expected_arms}
    hits = errors = rows = 0
    for k, arms in verify.items():
        assert set(arms) == expected_arms
        ref = arms["base"][0]
        assert ref["schema_bytes"] > 0
        for arm, (sample,) in arms.items():
            if candidate:
                assert not sample["direct_arrow"]
                should_hit = (
                    arm == "record"
                    and k[0] != "json"
                    and verify[("avro", k[1], k[2], 0)][arm][0]["hit"]
                )
                assert sample["hit"] == should_hit
            elif arm != "c3" or k[0] not in ("pipe", "metadata"):
                assert not sample["direct_arrow"]
            assert all(
                sample[x] == ref[x]
                for x in ref
                if x not in {"direct_arrow", "arm", "hit"}
            ), (arm, k)
        if candidate and k[0] == "avro":
            assert arms["record"][0]["hit"] == (k[1] not in DECLINES + GUARDS[1:])
        if k[0] in ("pipe", "metadata"):
            direct = (
                arms["record"][0]["hit"] if candidate else arms["c3"][0]["direct_arrow"]
            )
            if k[1].startswith("guard_"):
                assert direct == (k[1] == "guard_clean")
            hits += direct
            assert (
                ref["ipc_sha256"] == verify[("pipe", *k[1:])]["base"][0]["ipc_sha256"]
            )
            if k[0] == "pipe":
                assert (
                    ref["schema_sha256"]
                    == verify[("avro", k[1], k[2], 0)]["base"][0]["schema_sha256"]
                )
            if ref["error"] is None:
                assert ref["decoded"] and ref["decode_bytes"] > 1
                rows += ref["decoded"]
            else:
                assert ref["decoded"] == ref["decode_bytes"] == 0
                errors += 1
    print(
        f"# verified {len(verify)} cells, direct pipeline hits {hits}, pipeline errors {errors}, decoded rows {rows}"
    )
    return verify, candidate


def compare(folder):
    frozen()
    verify, candidate = verify_campaign(folder)
    wall = load(folder, "wall")
    alloc = load(folder, "alloc")
    ir = load(folder, "ir")
    assert set(ir) == {
        (c, name, 1, 0) for c in CASES for name in timed_cases(c, candidate)
    }
    assert wall.keys() == alloc.keys()
    assert set(wall) == {(c, n, t, m) for c, n, _, m in ir for t in [1, 4]}
    print(
        "consumer,case,threads,arm,parent,wall_ms,cpu_ms,drain_ms,rss_MiB,allocs,bytes,peak_live,Ir_1T,"
        "wall_parent_pct,cpu_parent_pct,rss_parent_pct,bytes_parent_pct,ir_parent_pct,wall_base_pct,ir_base_pct,wins,n"
    )
    for key, arms in sorted(wall.items()):
        consumer, name, width, native = key
        instr = ir[(consumer, name, 1, native)]
        expected = (
            ["base", "record"]
            if candidate
            else ["base", "c1", "c2", "c3"][: {"json": 2, "avro": 3}.get(consumer, 4)]
        )
        assert list(arms) == expected
        assert arms.keys() == alloc[key].keys() == instr.keys()
        stats = {}
        for arm, samples in arms.items():
            assert len(samples) >= 8 and len(samples) % 2 == 0
            for r in samples + alloc[key][arm] + instr[arm]:
                expected = verify[(consumer, name, r["threads"], native)][arm][0]
                for col in ["processed", "decoded", "direct_arrow"] + (
                    ["hit"] if candidate else []
                ):
                    assert r[col] == expected[col], (key, arm, col)
                assert expected["error"] is None

            def med(col, samples=samples):
                return median(r[col] for r in samples)

            count, size, start, peak, end = alloc[key][arm][0]["heap"]
            assert count > 0 and size > 0 and peak >= max(start, end)
            stats[arm] = [
                med("wall_ns") / 1e6,
                med("cpu_us") / 1e3,
                med("drain_ns") / 1e6,
                med("rss_kib") / 1024,
                count,
                size,
                peak,
                instr[arm][0]["ir"],
            ]
        for arm, s in stats.items():
            parent = PARENTS[arm]

            def delta(i, ref=parent, s=s, stats=stats):
                return round((s[i] / stats[ref][i] - 1) * 100, 2)

            wins = sum(
                a["wall_ns"] < b["wall_ns"]
                for a, b in zip(arms[arm], arms[parent], strict=True)
            )
            print(
                consumer,
                name,
                width,
                arm,
                parent,
                *(round(x, 4) for x in s),
                *(delta(i) for i in (0, 1, 3, 5, 7)),
                delta(0, "base"),
                delta(7, "base"),
                wins,
                len(arms[arm]),
                sep=",",
            )


if __name__ == "__main__":
    p = argparse.ArgumentParser()
    p.add_argument("folder", type=Path, nargs="?")
    p.add_argument("--verify-only", action="store_true")
    p.add_argument(
        "--reference",
        type=Path,
        help="Require the same baseline outputs across campaigns.",
    )
    args = p.parse_args()
    if args.reference:
        ref = load(args.reference, "verify")
        this = load(args.folder, "verify")
        assert ref.keys() == this.keys()
        for key, arms in this.items():
            match = ref[key]["base"][0].copy()
            got = arms["base"][0].copy()
            for r in (match, got):
                assert not r.pop("hit", False)
            assert match == got, key
    if not args.folder:
        frozen()
    elif args.verify_only:
        frozen()
        verify_campaign(args.folder)
    else:
        compare(args.folder)
