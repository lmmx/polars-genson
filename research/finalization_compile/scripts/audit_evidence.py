"""Recompute both lifetime summaries, release replay and incremental screens."""

import argparse
import contextlib
import hashlib
import io
import json
from collections import defaultdict
from pathlib import Path
from statistics import median

from check_lifetime import PARENTS, compare, load, load_binaries
from lifetime import DECLINES, GUARDS
from order_check import check as check_order
from prune_control import audit as check_pruning
from public_release import check
from timing_blocks import summarize as summarize_blocks

ROOT = Path(__file__).resolve().parents[3]
ARCHIVE = ROOT / "docs/journal/2026-12-29-finalization-direct-compile"


def validate_csv(folder, func, *args):
    with contextlib.redirect_stdout(io.StringIO()) as buf:
        func(folder, *args)
    assert (folder / "summary.csv").read_text() == buf.getvalue(), folder
    print(
        folder.name,
        buf.getvalue().splitlines()[0]
        if not args
        else "verified all public release samples",
    )


def change(value, ref):
    return (value / ref - 1) * 100


def summarize(folder):
    wall, ir, alloc = [load(folder, name) for name in ("wall", "ir", "alloc")]
    winners = defaultdict(lambda: defaultdict(list))
    regressions = defaultdict(list)
    for key, arms in sorted(ir.items()):
        consumer, case, _, native = key
        for arm, samples in arms.items():
            if arm == "base":
                continue
            ref = PARENTS[arm]
            instruction = change(samples[0]["ir"], arms[ref][0]["ir"])
            elapsed, rss, size = [], [], []
            for width in [1, 4]:
                at = (consumer, case, width, native)
                a, b = wall[at][arm], wall[at][ref]
                for results, column in [(elapsed, "wall_ns"), (rss, "rss_kib")]:
                    results.append(
                        change(
                            median(x[column] for x in a), median(x[column] for x in b)
                        )
                    )
                size.append(
                    change(alloc[at][arm][0]["heap"][1], alloc[at][ref][0]["heap"][1])
                )
            if (
                case not in GUARDS
                and not (arm == "record" and case in DECLINES)
                and max(instruction, *elapsed) <= -10
                and max(rss) <= 5
            ):
                winners[arm][case].append(consumer)
            for metric, values in [("wall", elapsed), ("bytes", size)]:
                if min(values) > 5:
                    regressions[arm].append(
                        f"{metric} {consumer}/{case} {values[0]:+.2f}% {values[1]:+.2f}%"
                    )
    for arm in sorted(
        set(winners)
        | set(regressions)
        | set(next(iter(load(folder, "verify").values()))) - {"base"}
    ):
        print(
            f"{arm} cleared all thresholds on {len(winners[arm])} distinct non-guard inputs"
        )
        for case, consumers in sorted(winners[arm].items()):
            print(f"  {case} ({', '.join(consumers)})")
        for item in regressions[arm]:
            print(f"  >5% at both widths, {item}")


def bin_hashes(folder):
    return {
        x["sha256"]
        for x in map(json.loads, (folder / "binaries.jsonl").read_text().splitlines())
    }


def check_trial(trial, research):
    assert bin_hashes(trial).isdisjoint(bin_hashes(research))
    assert sorted(load_binaries(trial)) == ["c1", "c1-alloc"]
    cases = {}
    for line in (trial / "f1.jsonl").read_text().splitlines():
        r = json.loads(line)
        assert r["f1_ir"] > 10000
        d = cases.setdefault(r["case"], {})
        assert r["arm"] not in d
        d[r["arm"]] = r
    assert set(cases) == {"real_x1818_l26_def", "real_claims_pq", "syn_sc_claims"}
    for d in cases.values():
        assert set(d) == {"base", "c1", "scratch"}
        assert d["base"]["hashes"] == d["c1"]["hashes"] == d["scratch"]["hashes"]
    expected = load(research, "verify")
    for mode in ("verify", "alloc", "ir"):
        samples = load(trial, mode)
        widths = [1] if mode == "ir" else [1, 4]
        assert set(samples) == {("avro", case, t, 0) for case in cases for t in widths}
        for k, arms in samples.items():
            assert set(arms) == ({"base", "c1"} if mode == "verify" else {"c1"})
            for arm, (row,) in arms.items():
                ref = expected[k][arm][0]
                assert row["processed"] == ref["processed"]
                if mode == "verify":
                    assert row == ref, (k, arm)
    print(
        "scratch verified ordered output, F1 and lifetime coverage for all three cases"
    )


def check_alloc_repeat(folder):
    samples = list(
        map(json.loads, (folder / "alloc4-repeat.jsonl").read_text().splitlines())
    )
    assert [s["arm"] for s in samples] == ["base", "c1", "c1", "base"] * 4
    for r in samples:
        assert (
            r["consumer"],
            r["corpus"],
            r["threads"],
            r["native"],
            r["processed"],
        ) == ("avro", "real_x1818_l26_def", 4, 0, 1)
    for arm in ["base", "c1"]:
        sizes = [s["heap"][1] for s in samples if s["arm"] == arm]
        print(
            f"L26 4T {arm} bytes {min(sizes)} to {max(sizes)}, median {median(sizes)}"
        )


def main(folder):
    previous = json.loads(
        (ROOT / "research/finalization_compile/data/candidate_summary.json").read_text()
    )
    for table in ("e2e_avro", "cold_pipe"):
        for case in ("syn_many_unions_100", "syn_unify_hetero_200"):
            removed = previous[table].pop(case)
            assert removed and all(k.startswith("base_") for k in removed)
    assert previous == json.loads((folder / "matched_summary.json").read_text())
    q = folder / "research"
    r = folder / "isolated"
    for line in (folder / "provenance.txt").read_text().splitlines():
        if len(line) > 66 and line[64:66] == "  " and "record-cases" not in line:
            assert (
                hashlib.sha256((ROOT / line[66:]).read_bytes()).hexdigest() == line[:64]
            ), line
    assert len(bin_hashes(q) | bin_hashes(r)) == 12
    check_alloc_repeat(q)
    validate_csv(q, compare)
    validate_csv(r, compare)
    validate_csv(folder / "public", check, r)
    with contextlib.redirect_stdout(io.StringIO()) as buf:
        check_pruning(folder / "pruning")
    assert (folder / "pruning/summary.csv").read_text() == buf.getvalue()
    print("pruning verified side output and real metadata removals")
    with contextlib.redirect_stdout(io.StringIO()) as buf:
        summarize_blocks(folder)
    assert (folder / "blocks.csv").read_text() == buf.getvalue()
    with contextlib.redirect_stdout(io.StringIO()) as buf:
        check_order(folder)
    assert (folder / "order.csv").read_text() == buf.getvalue()
    check_trial(folder / "scratch", q)
    first, second = load(q, "verify"), load(r, "verify")
    assert first.keys() == second.keys()
    for key, arms in first.items():
        assert arms["base"][0] | {"hit": False} == second[key]["base"][0], key
    for campaign in (q, r):
        summarize(campaign)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("folder", type=Path, nargs="?", default=ARCHIVE)
    main(parser.parse_args().folder)
